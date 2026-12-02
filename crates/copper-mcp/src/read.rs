//! `browser_read`: many pages in one call (Mac `Tools.Read`, Copper#231).
//!
//! A planner reading ten pages used to spend 2.6 calls on each (navigate,
//! wait, evaluate or extract, tabs), and a navigate could answer before its
//! page was there, so the next read landed on the old one. Here every
//! address opens at once in a background tab of its own (never the user's),
//! each is read only once it has really loaded (its own document, complete,
//! titled, quiet a moment), and what comes back is the asked values (`want`,
//! through jev_extract's model) or the page's text, short, with its main
//! part's links. The tabs close after. A human check is reported, never
//! answered. `search` runs 1-4 web searches on a no-script results page and
//! reads their top results; a blocked or empty results page is run again on
//! the next engine.

use std::collections::HashSet;
use std::future::Future;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use url::Url;

use crate::agent_tabs::{fence, one_line, page_words};
use crate::host::{Content, Host, Page, TabId};
use crate::tools::number;
use crate::{CallCtx, Failure, Mcp};

pub const NAME: &str = "browser_read";
/// Pages per call, and read tabs open at once across calls.
pub const MOST: usize = 12;
/// No DOM change for this long after the load: the page has drawn its content.
pub const QUIET: f64 = 0.4;
/// A loaded page that never goes quiet (a ticker, a carousel) is read after this.
pub const RESTLESS: f64 = 2.5;
/// A page that has not loaded by now is reported (Mac `Arrival.cap`).
pub const CAP: f64 = 12.0;
/// A page that never names itself is there once it has kept still this long
/// (Mac `Arrival.untitled`).
pub const UNTITLED: f64 = 1.0;
/// A human check that may clear itself is waited out this long (Mac
/// `Ultrafast.humanCheckGrace`).
pub const HUMAN_CHECK_GRACE: f64 = 4.0;
pub const DEFAULT_CHARS: usize = 3000;
pub const CHAR_RANGE: (usize, usize) = (200, 20_000);
/// What the model is shown of a page for `want`: its head and its tail.
pub const WANT_CHARS: usize = 10_000;
/// Links shown with a page's text: a search or list page answers with where
/// to go next, no click chain.
pub const LINKS: usize = 20;
/// `search`: queries per call, results read per query (`top`), results
/// listed per query, and per read result its text and links.
pub const SEARCH_MOST: usize = 4;
pub const TOP_RANGE: (usize, usize) = (0, 6);
pub const DEFAULT_TOP: usize = 3;
pub const LISTED: usize = 6;
pub const SEARCH_CHARS: usize = 2000;
pub const SEARCH_LINKS: usize = 6;
/// Longest destination listed: longer ones are opaque tracking wrappers.
pub const LINK_CHARS: usize = 200;
/// How long a call waits for free read tabs (parallel calls queue).
pub const POOL_WAIT: f64 = 60.0;
/// Engines a search runs on, in order: results pages with no script whose
/// links carry their real targets.
pub const FALLBACKS: [(&str, &str); 2] = [
    ("duckduckgo", "https://html.duckduckgo.com/html/"),
    ("bing", "https://www.bing.com/search"),
];
/// Less text than this on a results page: no results in it.
pub const THIN: usize = 500;
pub const UNUSABLE: &str = "If results are unusable, open the official site's own URL directly";

// MARK: - the ask

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub urls: Vec<String>,
    pub want: Option<String>,
    pub max_chars: usize,
    pub search: Vec<String>,
    pub top: usize,
    /// Links shown under each page's text.
    pub links: usize,
}

fn err(text: impl Into<String>) -> Failure {
    Failure(text.into())
}

/// A web address as typed (`example.org/x` too), or why not.
fn web_address(item: &Value) -> Result<String, Failure> {
    item.as_str()
        .and_then(copper_core::url_from_typed)
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(|u| u.to_string())
        .ok_or_else(|| {
            let shown = item
                .as_str()
                .map_or_else(|| item.to_string(), str::to_string);
            err(format!(
                "not a web address: {shown} — pass full URLs such as https://example.com/page"
            ))
        })
}

impl Ask {
    pub fn parse(args: &Map<String, Value>) -> Result<Ask, Failure> {
        let queries: Vec<Value> = match args.get("search") {
            Some(Value::Array(list)) => list.clone(),
            Some(Value::String(one)) => vec![json!(one)],
            _ => Vec::new(),
        };
        let search: Vec<String> = queries
            .iter()
            .filter_map(|q| q.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
        if search.len() != queries.len()
            || search.len() > SEARCH_MOST
            || (args.get("search").is_some() && search.is_empty())
        {
            return Err(err(format!(
                "search: 1 to {SEARCH_MOST} queries (words, not addresses) per call"
            )));
        }
        let raw: Vec<Value> = match args.get("urls") {
            Some(Value::Array(list)) => list.clone(),
            Some(Value::String(one)) => vec![json!(one)],
            _ if !search.is_empty() => Vec::new(),
            _ => {
                return Err(err(format!(
                    "urls required: a list of 1 to {MOST} full addresses (or search: 1 to {SEARCH_MOST} queries)"
                )));
            }
        };
        let least = usize::from(search.is_empty());
        if raw.len() < least || raw.len() > MOST {
            return Err(err(format!(
                "urls: 1 to {MOST} addresses per call; got {}. Split them over several calls.",
                raw.len()
            )));
        }
        let urls = raw.iter().map(web_address).collect::<Result<Vec<_>, _>>()?;
        let want = args
            .get("want")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .map(str::to_string);
        let default_chars = if search.is_empty() {
            DEFAULT_CHARS
        } else {
            SEARCH_CHARS
        };
        let chars = number(args, "max_chars", 1e9)?.map_or(default_chars, |n| n.max(0.0) as usize);
        let top = number(args, "top", 1e9)?.map_or(DEFAULT_TOP, |n| n.max(0.0) as usize);
        let links = if search.is_empty() {
            LINKS
        } else {
            SEARCH_LINKS
        };
        Ok(Ask {
            urls,
            want,
            max_chars: chars.clamp(CHAR_RANGE.0, CHAR_RANGE.1),
            search,
            top: top.clamp(TOP_RANGE.0, TOP_RANGE.1),
            links,
        })
    }
}

// MARK: - when a page is ready

/// What one look at a page says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    pub href: String,
    pub state: String,
    pub title: String,
    /// An HTML document (JSON and plain text have no title to wait for).
    pub html: bool,
    /// Milliseconds since the DOM last changed.
    pub quiet_ms: f64,
    /// This document's own mark (set by the first look at it).
    pub doc: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Wait,
    Ready,
    Timeout,
}

/// Its own document (a fresh tab's first is about:blank), loaded, titled; a
/// page that never names itself is loaded once it has kept still a while.
pub fn loaded(p: &Probe, loading: bool) -> bool {
    !loading
        && p.state == "complete"
        && !p.href.is_empty()
        && p.href != "about:blank"
        && (!p.title.trim().is_empty() || !p.html || p.quiet_ms >= UNTITLED * 1000.0)
}

/// `loaded_for`: how long the page has looked [`loaded`]; `elapsed`: since
/// it was opened.
pub fn verdict(p: Option<&Probe>, loading: bool, loaded_for: f64, elapsed: f64) -> Verdict {
    if let Some(p) = p
        && loaded(p, loading)
        && (p.quiet_ms >= QUIET * 1000.0 || loaded_for >= RESTLESS)
    {
        return Verdict::Ready;
    }
    if elapsed >= CAP {
        Verdict::Timeout
    } else {
        Verdict::Wait
    }
}

/// At the cap: worth reading only when its own document has its content in.
pub fn partial(p: Option<&Probe>) -> bool {
    p.is_some_and(|p| !p.href.is_empty() && p.href != "about:blank" && p.state != "loading")
}

/// A page that is a human check (Cloudflare's "Just a moment...", a
/// CAPTCHA): its title says so, or its text does and it is short — an
/// article that talks about CAPTCHAs is not one.
pub fn human_check(title: &str, text: &str) -> Option<String> {
    let low = title.to_lowercase();
    for words in [
        "just a moment",
        "attention required",
        "client challenge",
        "checking your browser",
        "ddos-guard",
    ] {
        if low.contains(words) {
            return Some(words.to_string());
        }
    }
    let check = crate::ultrafast::strategies::human_check;
    check(title).or_else(|| (text.chars().count() < 1500).then(|| check(text)).flatten())
}

/// One evaluation's view of the page: address, title and text all from the
/// same document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capture {
    pub doc: String,
    pub href: String,
    pub title: String,
    pub text: String,
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub text: String,
    pub url: String,
    /// On a results page: the words of the result's block around the link.
    pub snippet: String,
}

impl Link {
    pub fn new(text: &str, url: &str) -> Link {
        Link {
            text: text.into(),
            url: url.into(),
            snippet: String::new(),
        }
    }
}

fn host_of(url: &str) -> Option<String> {
    Url::parse(url)
        .ok()?
        .host_str()
        .map(str::to_lowercase)
        .filter(|h| !h.is_empty())
}

/// The query's values, decoded, `+` kept as it is (as `URLComponents` does).
fn query_values(url: &Url) -> Vec<String> {
    url.query()
        .unwrap_or("")
        .split('&')
        .filter_map(|pair| {
            let value = pair.split_once('=').map_or("", |(_, v)| v);
            percent_encoding::percent_decode_str(value)
                .decode_utf8()
                .ok()
                .map(|v| v.into_owned())
        })
        .collect()
}

/// The query's `name=value` pairs as written (for [`variant`]).
fn query_pairs(url: &Url) -> HashSet<String> {
    url.query()
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (n, v) = p.split_once('=').unwrap_or((p, ""));
            let d = |s: &str| {
                percent_encoding::percent_decode_str(s)
                    .decode_utf8_lossy()
                    .into_owned()
            };
            format!("{}={}", d(n), d(v))
        })
        .collect()
}

/// base64url (no padding) as text; `None` when it isn't.
pub fn unbase64(text: &str) -> Option<String> {
    use base64::Engine as _;
    let plain: String = text
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    let pad = "=".repeat((4 - plain.len() % 4) % 4);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(plain + &pad)
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// Where a link on the page's own site seems to lead when one other site's
/// address rides in its query (a search result's redirect: `/url?q=https://…`,
/// or the address base64url-encoded, maybe behind a two-letter tag): only a
/// hint beside the link's real address. `None` for any other link.
pub fn target(link: &str, page: &str) -> Option<String> {
    let parts = Url::parse(link).ok()?;
    let host = parts.host_str()?.to_lowercase();
    if Some(&host) != host_of(page).as_ref() {
        return None;
    }
    let away = |value: &str| -> Option<String> {
        let to = Url::parse(value).ok()?;
        let there = to.host_str()?.to_lowercase();
        (matches!(to.scheme(), "http" | "https") && !there.is_empty() && there != host)
            .then(|| value.to_string())
    };
    let found: HashSet<String> = query_values(&parts)
        .iter()
        .filter_map(|value| {
            away(value).or_else(|| {
                let tagged: String = value.chars().skip(2).collect();
                [value.as_str(), tagged.as_str()]
                    .into_iter()
                    .find_map(|v| away(&unbase64(v).unwrap_or_default()))
            })
        })
        .collect();
    // Two or more (a comparison, a share of several pages): no one place.
    if found.len() == 1 {
        found.into_iter().next()
    } else {
        None
    }
}

/// A link back to this same page with more parameters (its sorting,
/// filters, next pages): every one of the page's own parameters kept.
pub fn variant(link: &str, page: &str) -> bool {
    let (Ok(link), Ok(page)) = (Url::parse(link), Url::parse(page)) else {
        return false;
    };
    if link.host_str().map(str::to_lowercase) != page.host_str().map(str::to_lowercase)
        || link.path() != page.path()
    {
        return false;
    }
    let has = query_pairs(&link);
    query_pairs(&page).iter().all(|p| has.contains(p))
}

/// The links block under a page's text: at most `most`, each at its real
/// address, a redirect's destination as a hint after it, one per address,
/// none back to this same page with more parameters.
pub fn link_lines(links: &[Link], page: &str, most: usize) -> String {
    let mut seen = HashSet::new();
    let mut lines: Vec<String> = Vec::new();
    for link in links {
        if lines.len() >= most {
            break;
        }
        let hint = target(&link.url, page);
        let to = hint.as_deref().unwrap_or(&link.url);
        let bare = link.url.split('#').next().unwrap_or(&link.url).to_string();
        if to.chars().count() > LINK_CHARS || variant(&link.url, page) || !seen.insert(bare) {
            continue;
        }
        let mut line = format!("- [{}]({})", one_line(&link.text, 80), link.url);
        if let Some(h) = &hint {
            line.push_str(&format!(" → {h}"));
        }
        lines.push(line);
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("\n\nLinks:\n{}", lines.join("\n"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Taken {
    Page(Capture),
    Again,
    Failed(Status, String),
}

/// A capture is read only when it is the document the probe found ready
/// (`doc`): a redirect or a new document between the two is waited out, and
/// at the cap reported, never read with the other one's address. `moved`: a
/// navigation started since the probe.
pub fn taken(capture: Option<&Capture>, doc: Option<&str>, elapsed: f64, moved: bool) -> Taken {
    let late = elapsed >= CAP;
    let cap = CAP as u64;
    let fail = |why: String| {
        if late {
            Taken::Failed(Status::Timeout, why)
        } else {
            Taken::Again
        }
    };
    if moved {
        return fail(format!(
            "the page was still navigating at {cap} s; nothing read"
        ));
    }
    let Some(capture) = capture else {
        return fail(format!(
            "the page did not answer a read by {cap} s; nothing read"
        ));
    };
    match doc {
        Some(d) if !d.is_empty() && capture.doc == d => Taken::Page(capture.clone()),
        _ => fail("the page changed documents as it was read; nothing read".into()),
    }
}

/// A human check seen for `checking` s: keep waiting for it to clear itself?
pub fn wait_out(checking: f64, elapsed: f64) -> bool {
    checking < HUMAN_CHECK_GRACE && elapsed < CAP
}

// MARK: - the answer

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    Ok,
    Timeout,
    Blocked,
    #[default]
    Error,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Timeout => "timeout",
            Status::Blocked => "blocked",
            Status::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadResult {
    pub asked: String,
    pub url: String,
    pub title: String,
    pub status: Status,
    /// The asked values (JSON) or the page's text.
    pub body: String,
    pub note: String,
    /// `want` was asked but the reader gave no values: the body is text.
    pub extract_failed: bool,
    /// A search's results page: its result links.
    pub links: Vec<Link>,
}

impl ReadResult {
    pub fn asked(url: &str) -> ReadResult {
        ReadResult {
            asked: url.into(),
            ..ReadResult::default()
        }
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One block per page, in the order asked, inside one fence.
pub fn format(results: &[ReadResult], seconds: f64) -> String {
    let head = format!(
        "browser_read: {} in {seconds:.1} s ({}); tabs closed.",
        plural(results.len(), "page", "pages"),
        counts(results)
    );
    format!("{head}\n{}", fence(&blocks(results).join("\n")))
}

/// "2 ok, 1 timeout; 1 extract failed, text instead"
pub fn counts(results: &[ReadResult]) -> String {
    let mut out: Vec<String> = Vec::new();
    for status in [Status::Ok, Status::Timeout, Status::Blocked, Status::Error] {
        let n = results.iter().filter(|r| r.status == status).count();
        if n > 0 {
            out.push(format!("{n} {}", status.word()));
        }
    }
    let failed = results.iter().filter(|r| r.extract_failed).count();
    let tail = if failed > 0 {
        format!("; {failed} extract failed, text instead")
    } else {
        String::new()
    };
    out.join(", ") + &tail
}

pub fn blocks(results: &[ReadResult]) -> Vec<String> {
    results
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let at = if r.url.is_empty() || r.url == r.asked {
                r.asked.clone()
            } else {
                format!("{} → {}", r.asked, r.url)
            };
            let mut line = format!("[{}] {} · {at}", i + 1, r.status.word());
            if !r.title.is_empty() {
                line.push_str(&format!(" · {}", page_words(&r.title)));
            }
            if !r.note.is_empty() {
                line.push_str(&format!(" — {}", r.note));
            }
            if r.body.is_empty() {
                line
            } else {
                format!("{line}\n{}", r.body)
            }
        })
        .collect()
}

// MARK: - the pool

/// A waiting call's turn: first in line and its pages fit.
pub fn admitted(me: u64, line: &[u64], in_use: usize, count: usize) -> bool {
    line.first() == Some(&me) && in_use + count <= MOST
}

/// The pool stayed full for the whole wait: every page a timeout.
pub fn pool_full(waited: f64, urls: &[String]) -> Option<Vec<ReadResult>> {
    (waited >= POOL_WAIT).then(|| {
        urls.iter()
            .map(|u| ReadResult {
                asked: u.clone(),
                status: Status::Timeout,
                note: format!(
                    "waited {} s for a free read tab ({MOST} in use by other calls); nothing read",
                    POOL_WAIT as u64
                ),
                ..ReadResult::default()
            })
            .collect()
    })
}

// MARK: - search

/// Where a query's results are read: an engine whose results page needs no
/// script and links each result's real address.
/// shortcut: fixed engines, no setting; make it a preference if users ask.
pub fn engine(query: &str, base: &str) -> Option<String> {
    let q = copper_core::address::query_escape(query.trim());
    (!q.is_empty()).then(|| format!("{base}?q={q}"))
}

/// A search engine's results address: the engine and the words searched.
pub fn search_query(url: &str) -> Option<(String, String)> {
    let parts = Url::parse(url).ok()?;
    let host = parts.host_str()?.to_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let path = parts.path();
    let path = if path.len() > 1 && path.ends_with('/') {
        &path[..path.len() - 1]
    } else {
        path
    };
    let engine = if labels.contains(&"google") && path == "/search" {
        "google"
    } else if labels.contains(&"bing") && path == "/search" {
        "bing"
    } else if labels.contains(&"duckduckgo") && ["", "/", "/html", "/lite"].contains(&path) {
        "duckduckgo"
    } else {
        return None;
    };
    // A query's `+` is a space; `%2B` is the plus sign.
    let raw = parts
        .query()?
        .split('&')
        .find_map(|p| p.strip_prefix("q="))?;
    let words = percent_encoding::percent_decode_str(&raw.replace('+', " "))
        .decode_utf8()
        .ok()?
        .trim()
        .to_string();
    (!words.is_empty()).then(|| (engine.to_string(), words))
}

/// Why a results page holds no results: a human check, an error page, or
/// (`text`: its body is the page's text, at most `chars`) too few words.
pub fn trouble(r: &ReadResult, text: bool, chars: usize) -> Option<&'static str> {
    if r.status == Status::Blocked || r.url.contains("/sorry/") {
        return Some("blocked");
    }
    if r.status == Status::Error {
        return Some("failed");
    }
    let words = r.body.split("\n\nLinks:").next().unwrap_or("");
    (text && r.status == Status::Ok && words.chars().count() < THIN.min(chars / 2))
        .then_some("gave no usable results")
}

/// The engines to try after `engine` gave nothing, in order.
pub fn chain(after: &str) -> Vec<(&'static str, &'static str)> {
    FALLBACKS.into_iter().filter(|(n, _)| *n != after).collect()
}

/// "search blocked on google and duckduckgo; results from bing. …"
pub fn label(why: &str, failed: &[String], engine: &str) -> String {
    format!(
        "search {why} on {}; results from {engine}. {UNUSABLE}",
        failed.join(" and ")
    )
}

/// Results listed in a page's slot: title, real address, snippet.
pub fn listing(hits: &[Link]) -> String {
    hits.iter()
        .enumerate()
        .map(|(n, hit)| {
            let line = format!("{}. {} {}", n + 1, page_words(&hit.text), hit.url);
            if hit.snippet.is_empty() {
                line
            } else {
                format!("{line}\n   {}", hit.snippet)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// One query's results from a fallback engine; `failed`: the engines that
/// gave none first.
#[derive(Clone, Debug, PartialEq)]
pub struct Rescued {
    pub page: ReadResult,
    pub hits: Vec<Link>,
    pub engine: String,
    pub failed: Vec<String>,
}

/// Each query (`from`: the engine that gave nothing) run again on the engines
/// after it until one lists results (`load`: reads results pages).
pub async fn retry<F, Fut>(queries: &[String], from: &[String], mut load: F) -> Vec<Option<Rescued>>
where
    F: FnMut(Vec<String>) -> Fut,
    Fut: Future<Output = Vec<ReadResult>>,
{
    let mut out: Vec<Option<Rescued>> = vec![None; queries.len()];
    let mut failed: Vec<Vec<String>> = from.iter().map(|e| vec![e.clone()]).collect();
    for (name, base) in FALLBACKS {
        let now: Vec<usize> = (0..queries.len())
            .filter(|&i| {
                out[i].is_none()
                    && chain(&from[i]).iter().any(|(n, _)| *n == name)
                    && engine(&queries[i], base).is_some()
            })
            .collect();
        if now.is_empty() {
            continue;
        }
        let found = load(
            now.iter()
                .filter_map(|&i| engine(&queries[i], base))
                .collect(),
        )
        .await;
        for (&i, page) in now.iter().zip(found) {
            let at = if page.url.is_empty() {
                &page.asked
            } else {
                &page.url
            };
            let got = hits(&page.links, at, LISTED);
            if page.status == Status::Ok && !got.is_empty() {
                out[i] = Some(Rescued {
                    page,
                    hits: got,
                    engine: name.into(),
                    failed: failed[i].clone(),
                });
            } else {
                failed[i].push(name.into());
            }
        }
    }
    out
}

/// A read search page that holds no results ([`trouble`]): the same words on
/// the next engine, and the next; the first that lists results takes its slot.
pub async fn rescue<F, Fut>(results: &mut [ReadResult], ask: &Ask, load: F)
where
    F: FnMut(Vec<String>) -> Fut,
    Fut: Future<Output = Vec<ReadResult>>,
{
    let stuck: Vec<(usize, String, String, &'static str)> = results
        .iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let (engine, query) = search_query(&r.asked)?;
            let why = trouble(r, ask.want.is_none(), ask.max_chars)?;
            Some((i, engine, query, why))
        })
        .collect();
    if stuck.is_empty() {
        return;
    }
    let queries: Vec<String> = stuck.iter().map(|s| s.2.clone()).collect();
    let from: Vec<String> = stuck.iter().map(|s| s.1.clone()).collect();
    let again = retry(&queries, &from, load).await;
    for ((slot, engine, _, why), got) in stuck.into_iter().zip(again) {
        let r = &mut results[slot];
        let Some(got) = got else {
            let tried: Vec<&str> = chain(&engine).iter().map(|(n, _)| *n).collect();
            if !r.note.is_empty() {
                r.note.push_str("; ");
            }
            r.note.push_str(&format!(
                "search {why} on {engine}; no results from {} either. {UNUSABLE}",
                tried.join(", ")
            ));
            continue;
        };
        *r = ReadResult {
            asked: r.asked.clone(),
            url: got.page.url.clone(),
            title: got.page.title.clone(),
            status: Status::Ok,
            body: listing(&got.hits),
            note: label(why, &got.failed, &got.engine),
            ..ReadResult::default()
        };
    }
}

/// The engine's site: its host's last two labels.
fn site(url: &str) -> String {
    let host = host_of(url).unwrap_or_default();
    let labels: Vec<&str> = host.split('.').collect();
    labels[labels.len().saturating_sub(2)..].join(".")
}

/// A results page's first `count` results: each redirect seen through, once;
/// none on the engine's own site or too long to be an address (an ad's link).
pub fn hits(links: &[Link], page: &str, count: usize) -> Vec<Link> {
    let engine = site(page);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for link in links {
        if out.len() >= count {
            break;
        }
        let url = if site(&link.url) == engine {
            target(&link.url, &link.url).unwrap_or_else(|| link.url.clone())
        } else {
            link.url.clone()
        };
        let web = Url::parse(&url).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())
        });
        if !web
            || site(&url) == engine
            || url.chars().count() > LINK_CHARS
            || !seen.insert(url.clone())
        {
            continue;
        }
        out.push(Link {
            text: link.text.clone(),
            snippet: snippet(&link.snippet, &link.text),
            url,
        });
    }
    out
}

/// A result block's words without its title and its address line.
pub fn snippet(text: &str, title: &str) -> String {
    let lines: Vec<&str> = text
        .split('\n')
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && *l != title
                && !l.contains("://")
                && !l.contains(" › ")
                && (l.contains(' ') || !l.contains('.'))
        })
        .collect();
    one_line(&lines.join(" "), 200)
}

/// What to read: rank by rank across the searches, up to `top` each, each
/// page once, within `room`.
pub fn picked(lists: &[Vec<Link>], top: usize, room: usize, skip: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = skip.iter().cloned().collect();
    for rank in 0..top {
        for list in lists {
            if rank < list.len() && out.len() < room && seen.insert(list[rank].url.clone()) {
                out.push(list[rank].url.clone());
            }
        }
    }
    out
}

/// Each search's results (a read one points at its page block), then the
/// read pages as [`format`] shows them, all in one fence.
pub fn search_format(
    queries: &[String],
    found: &[ReadResult],
    lists: &[Vec<Link>],
    read: &[ReadResult],
    seconds: f64,
) -> String {
    let mut block: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (i, r) in read.iter().enumerate() {
        block.entry(r.asked.as_str()).or_insert(i + 1);
    }
    let mut lines: Vec<String> = Vec::new();
    let none: Vec<Link> = Vec::new();
    for (i, query) in queries.iter().enumerate() {
        let missing = ReadResult {
            note: "not a query".into(),
            ..ReadResult::default()
        };
        let page = found.get(i).unwrap_or(&missing);
        let list = lists.get(i).unwrap_or(&none);
        let mut head = format!("search {}: {}", i + 1, page_words(query));
        if list.is_empty() {
            if page.status == Status::Ok {
                head.push_str(" — no results found");
            } else {
                head.push_str(&format!(" — {}: {}", page.status.word(), page.note));
            }
        } else if !page.note.is_empty() {
            head.push_str(&format!(" — {}", page.note));
        }
        lines.push(head);
        for (n, hit) in list.iter().enumerate() {
            let mut line = format!("{}. {} {}", n + 1, page_words(&hit.text), hit.url);
            if let Some(k) = block.get(hit.url.as_str()) {
                line.push_str(&format!(" → [{k}]"));
            }
            lines.push(if hit.snippet.is_empty() {
                line
            } else {
                format!("{line}\n   {}", hit.snippet)
            });
        }
    }
    let searches = if queries.len() == 1 {
        "1 search".to_string()
    } else {
        format!("{} searches", queries.len())
    };
    let tally = if read.is_empty() {
        String::new()
    } else {
        format!(" ({})", counts(read))
    };
    let head = format!(
        "browser_read: {searches}, {} read in {seconds:.1} s{tally}; tabs closed. A result without → [n] was not read: pass its URL in urls.",
        plural(read.len(), "page", "pages")
    );
    lines.extend(blocks(read));
    format!("{head}\n{}", fence(&lines.join("\n")))
}

// MARK: - the run

fn text_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Where the page stands, in one round trip; `None` while it can't answer.
async fn look<P: Page>(page: &P) -> Option<Probe> {
    let said = crate::tools::js_value(page, &copper_pagejs::page::read_look())
        .await
        .ok()?;
    said.is_object().then(|| Probe {
        href: text_of(&said, "href"),
        state: text_of(&said, "state"),
        title: text_of(&said, "title"),
        html: said.get("html").and_then(Value::as_bool).unwrap_or(true),
        quiet_ms: said.get("quiet").and_then(Value::as_f64).unwrap_or(0.0),
        doc: text_of(&said, "doc"),
    })
}

/// The page's address, title and readable text in one evaluation, with its
/// document's mark (`page/read_capture.js`); `None` when it didn't answer.
async fn capture<P: Page>(
    page: &P,
    cap: usize,
    main: bool,
    links: usize,
    results: bool,
) -> Option<Capture> {
    let call = copper_pagejs::page::read_capture(cap, main, links, results);
    let said = crate::tools::js_value(page, &call).await.ok()?;
    let text = said.get("text")?.as_str()?.to_string();
    let links = said
        .get("links")
        .and_then(Value::as_array)
        .map(|all| {
            all.iter()
                .filter_map(|l| {
                    let l = l.as_array()?;
                    let at = |i: usize| l.get(i).and_then(Value::as_str).unwrap_or("").to_string();
                    (l.len() >= 2).then(|| Link {
                        text: at(0),
                        url: at(1),
                        snippet: at(2),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Capture {
        doc: text_of(&said, "doc"),
        href: text_of(&said, "href"),
        title: text_of(&said, "title"),
        text,
        links,
    })
}

/// The read-tab pool shared by parallel calls ([`admitted`]).
#[derive(Debug, Default)]
pub(crate) struct Pool {
    in_use: usize,
    line: Vec<u64>,
    next: u64,
}

impl<H: Host> Mcp<H> {
    /// `browser_read`.
    pub(crate) async fn read_tool(
        &self,
        args: &Map<String, Value>,
        ctx: &mut CallCtx,
    ) -> Result<Vec<Content>, Failure> {
        let ask = Ask::parse(args)?;
        if ask.want.is_some() && !self.effective().model_ready() {
            return Err(err(
                "want needs a model (Settings › Intelligence › Model access) to read for you; call again without want for each page's text",
            ));
        }
        let started = Instant::now();
        if !ask.search.is_empty() {
            return Ok(vec![Content::text(self.search(&ask, ctx, started).await)]);
        }
        let mut results = self.pages(&ask.urls, &ask, false).await;
        let asked = &ask;
        rescue(&mut results, asked, |urls| async move {
            self.pages(&urls, asked, true).await
        })
        .await;
        let seconds = started.elapsed().as_secs_f64();
        let ok = results.iter().filter(|r| r.status == Status::Ok).count();
        ctx.set_summary(format!("read {} · {ok} ok · {seconds:.1} s", results.len()));
        Ok(vec![Content::text(format(&results, seconds))])
    }

    /// One search round: each query's results page gives its result links;
    /// the first `top` of each are read like `urls`, with them.
    async fn search(&self, ask: &Ask, ctx: &mut CallCtx, started: Instant) -> String {
        let first = FALLBACKS[0];
        let engines: Vec<String> = ask
            .search
            .iter()
            .filter_map(|q| engine(q, first.1))
            .collect();
        let mut found = self.pages(&engines, ask, true).await;
        let mut lists: Vec<Vec<Link>> = found
            .iter()
            .map(|r| {
                let at = if r.url.is_empty() { &r.asked } else { &r.url };
                hits(&r.links, at, LISTED.max(ask.top))
            })
            .collect();
        let empty: Vec<usize> = (0..lists.len()).filter(|&i| lists[i].is_empty()).collect();
        if !empty.is_empty() {
            let queries: Vec<String> = empty.iter().map(|&i| ask.search[i].clone()).collect();
            let from = vec![first.0.to_string(); empty.len()];
            let again = retry(&queries, &from, |urls| async move {
                self.pages(&urls, ask, true).await
            })
            .await;
            for (i, got) in empty.into_iter().zip(again) {
                let why = if found[i].status == Status::Ok {
                    "gave no usable results"
                } else {
                    "blocked"
                };
                match got {
                    Some(got) => {
                        found[i] = got.page;
                        found[i].note = label(why, &got.failed, &got.engine);
                        lists[i] = got.hits;
                    }
                    None if found[i].status != Status::Ok => {
                        let tried: Vec<&str> = chain(first.0).iter().map(|(n, _)| *n).collect();
                        found[i].note.push_str(&format!(
                            "; no results from {} either. {UNUSABLE}",
                            tried.join(", ")
                        ));
                    }
                    None => {}
                }
            }
        }
        let mut urls = ask.urls.clone();
        urls.extend(picked(&lists, ask.top, MOST - ask.urls.len(), &ask.urls));
        let read = self.pages(&urls, ask, false).await;
        let seconds = started.elapsed().as_secs_f64();
        let ok = read.iter().filter(|r| r.status == Status::Ok).count();
        ctx.set_summary(format!(
            "search {} · read {} · {ok} ok · {seconds:.1} s",
            found.len(),
            read.len()
        ));
        search_format(&ask.search, &found, &lists, &read, seconds)
    }

    /// Each address in a read tab of its own, all at once (`results`: a
    /// search's results pages, read for their result links). Parallel calls
    /// share one pool of [`MOST`] read tabs, first come first served.
    async fn pages(&self, urls: &[String], ask: &Ask, results: bool) -> Vec<ReadResult> {
        if urls.is_empty() {
            return Vec::new();
        }
        let queued = Instant::now();
        let me = {
            let mut s = self.state.borrow_mut();
            s.read.next += 1;
            let me = s.read.next;
            s.read.line.push(me);
            me
        };
        loop {
            let ok = {
                let s = self.state.borrow();
                admitted(me, &s.read.line, s.read.in_use, urls.len())
            };
            if ok {
                break;
            }
            if let Some(full) = pool_full(queued.elapsed().as_secs_f64(), urls) {
                self.state.borrow_mut().read.line.retain(|&n| n != me);
                return full;
            }
            self.host.sleep(Duration::from_millis(100)).await;
        }
        {
            let mut s = self.state.borrow_mut();
            s.read.line.retain(|&n| n != me);
            s.read.in_use += urls.len();
        }
        let started = Instant::now();
        // Behind the user's tab; each staged so it paints.
        let tabs: Vec<TabId> = urls
            .iter()
            .map(|url| {
                let id = self.host.open_read_tab(url);
                self.prepare(&id);
                id
            })
            .collect();
        let reads = tabs
            .iter()
            .zip(urls)
            .map(|(tab, url)| self.read_one(tab, url, ask, started, results));
        let out = futures_util::future::join_all(reads).await;
        for tab in &tabs {
            self.close_tab(tab);
        }
        self.state.borrow_mut().read.in_use -= urls.len();
        out
    }

    /// One page: wait until it is ready (or the cap), then read it.
    async fn read_one(
        &self,
        tab: &TabId,
        asked: &str,
        ask: &Ask,
        started: Instant,
        results: bool,
    ) -> ReadResult {
        let mut result = ReadResult::asked(asked);
        let mut last: Option<Probe> = None;
        let mut loaded_at: Option<Instant> = None;
        let mut check_seen: Option<Instant> = None;
        let pause = |ms| self.host.sleep(Duration::from_millis(ms));
        loop {
            let Some(page) = self.host.page(tab) else {
                result.note = "the read tab closed before it was read".into();
                return result;
            };
            let probe = look(&page).await;
            if probe.is_some() {
                last = probe.clone();
            }
            let loading = self.host.is_loading(tab);
            if probe.as_ref().is_some_and(|p| loaded(p, loading)) {
                loaded_at.get_or_insert_with(Instant::now);
            } else {
                loaded_at = None;
            }
            let elapsed = started.elapsed().as_secs_f64();
            let loaded_for = loaded_at.map_or(0.0, |t| t.elapsed().as_secs_f64());
            let seen = verdict(probe.as_ref(), loading, loaded_for, elapsed);
            if seen == Verdict::Wait {
                pause(100).await;
                continue;
            }
            result.url = last.as_ref().map(|p| p.href.clone()).unwrap_or_default();
            result.title = last.as_ref().map(|p| p.title.clone()).unwrap_or_default();
            if seen == Verdict::Timeout && !partial(last.as_ref()) {
                result.status = Status::Timeout;
                let state = last
                    .as_ref()
                    .map_or("nothing committed", |p| p.state.as_str());
                result.note = format!(
                    "still loading after {} s ({state}); nothing read",
                    CAP as u64
                );
                return result;
            }
            let cap = if results {
                DEFAULT_CHARS
            } else if ask.want.is_none() {
                ask.max_chars
            } else {
                WANT_CHARS
            };
            let links = if results { 0 } else { ask.links * 2 };
            let read = capture(&page, cap, ask.want.is_none() && !results, links, results).await;
            // A load that started since the look: the page read may be the one being left.
            let moved = !loading && self.host.is_loading(tab);
            let elapsed = started.elapsed().as_secs_f64();
            let doc = last.as_ref().map(|p| p.doc.as_str());
            let page = match taken(read.as_ref(), doc, elapsed, moved) {
                Taken::Again => {
                    loaded_at = None;
                    pause(100).await;
                    continue;
                }
                Taken::Failed(status, note) => {
                    result.status = status;
                    result.note = note;
                    return result;
                }
                Taken::Page(one) => one,
            };
            result.url = page.href.clone();
            result.title = page.title.clone();
            if let Some(check) = human_check(&page.title, &page.text) {
                // A challenge often clears itself: a short while, then reported.
                let since = *check_seen.get_or_insert_with(Instant::now);
                if seen == Verdict::Ready
                    && wait_out(
                        since.elapsed().as_secs_f64(),
                        started.elapsed().as_secs_f64(),
                    )
                {
                    loaded_at = None;
                    pause(300).await;
                    continue;
                }
                result.status = Status::Blocked;
                result.note = format!(
                    "a human check ({check}); not clicked. Hand it to the user (browser_handoff) or use another source"
                );
                result.body = page.text.chars().take(ask.max_chars).collect();
                return result;
            }
            result.status = if seen == Verdict::Ready {
                Status::Ok
            } else {
                result.note = format!("partial: still loading after {} s", CAP as u64);
                Status::Timeout
            };
            if results {
                result.links = page.links;
                return result;
            }
            let lines = link_lines(&page.links, &page.href, ask.links);
            let Some(want) = ask.want.as_deref().filter(|_| !page.text.is_empty()) else {
                let text = if page.text.is_empty() {
                    "(empty page: it has no text)"
                } else {
                    &page.text
                };
                result.body = format!("{text}{lines}");
                return result;
            };
            match self
                .values(
                    want,
                    &result.url,
                    &result.title,
                    &format!("{}{lines}", page.text),
                )
                .await
            {
                Ok(values) => result.body = values,
                Err(e) => {
                    result.extract_failed = true;
                    let why: String = e.0.chars().take(120).collect();
                    let failed = format!("extract failed ({why}); text instead");
                    result.note = if result.note.is_empty() {
                        failed
                    } else {
                        format!("{}; {failed}", result.note)
                    };
                    result.body = page.text.chars().take(ask.max_chars).collect();
                }
            }
            return result;
        }
    }

    /// The asked values, as jev_extract asks for them, in one line of JSON.
    async fn values(
        &self,
        want: &str,
        url: &str,
        title: &str,
        text: &str,
    ) -> Result<String, Failure> {
        let eff = self.effective();
        let user =
            json!({ "instruction": want, "page": { "url": url, "title": title, "text": text } });
        let model = eff.keys.text_model.clone();
        let reply = self
            .ask_model(
                &eff,
                crate::ultrafast::EXTRACT_VALUE,
                &crate::tools::sorted_compact(&user),
                Duration::from_secs(30),
                2000,
                Some(&model),
                true,
            )
            .await?;
        if reply.json.is_empty() {
            return Err(err("the model answered without JSON"));
        }
        Ok(crate::tools::sorted_compact(&Value::Object(reply.json)))
    }
}

#[cfg(test)]
mod tests {
    //! Mac `BrowserReadTests`: the pure parts — what browser_read accepts,
    //! when a page counts as ready, human checks, the answer, links, search.
    use super::*;

    fn args(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn parse(v: Value) -> Result<Ask, Failure> {
        Ask::parse(&args(v))
    }

    #[test]
    fn read_takes_one_to_twelve_web_addresses() {
        let ask = parse(json!({"urls": ["https://example.com/docs/widget/", "example.org/item/42"], "want": "  license  "})).unwrap();
        assert_eq!(
            ask.urls,
            [
                "https://example.com/docs/widget/",
                "https://example.org/item/42"
            ]
        );
        assert_eq!(ask.want.as_deref(), Some("license"));
        assert_eq!(ask.max_chars, DEFAULT_CHARS);
        assert_eq!(
            parse(json!({"urls": "https://example.com"}))
                .unwrap()
                .urls
                .len(),
            1
        );
        assert_eq!(
            parse(json!({"urls": ["https://a.com"], "max_chars": 5}))
                .unwrap()
                .max_chars,
            CHAR_RANGE.0
        );
        assert_eq!(
            parse(json!({"urls": ["https://a.com"], "max_chars": 1e8}))
                .unwrap()
                .max_chars,
            CHAR_RANGE.1
        );
        assert_eq!(
            parse(json!({"urls": ["https://a.com"], "want": " "}))
                .unwrap()
                .want,
            None
        );
        for bad in [
            json!({}),
            json!({"urls": []}),
            json!({"urls": vec!["https://a.com"; 13]}),
            json!({"urls": ["hello world"]}),
            json!({"urls": ["about:blank"]}),
            json!({"urls": ["copper://canvas"]}),
            json!({"urls": [42]}),
            json!({"urls": ["https://a.com"], "max_chars": "lots"}),
            json!({"search": []}),
            json!({"search": ["  "]}),
            json!({"search": ["a", "b", "c", "d", "e"]}),
            json!({"search": [42]}),
            json!({"search": ["a"], "top": "many"}),
        ] {
            assert!(parse(bad.clone()).is_err(), "{bad}");
        }
    }

    fn good() -> Probe {
        Probe {
            href: "https://example.com/x/".into(),
            state: "complete".into(),
            title: "x · Example".into(),
            html: true,
            quiet_ms: 500.0,
            doc: String::new(),
        }
    }

    #[test]
    fn a_page_is_ready_only_when_its_own_document_has_loaded_and_gone_quiet() {
        let good = good();
        assert_eq!(verdict(Some(&good), false, 0.5, 1.0), Verdict::Ready);
        let blank = Probe {
            href: "about:blank".into(),
            ..good.clone()
        };
        let interactive = Probe {
            state: "interactive".into(),
            ..good.clone()
        };
        let untitled = Probe {
            title: "  ".into(),
            ..good.clone()
        };
        for p in [&blank, &interactive, &untitled] {
            assert_eq!(verdict(Some(p), false, 0.0, 1.0), Verdict::Wait);
        }
        assert_eq!(verdict(Some(&good), true, 0.0, 1.0), Verdict::Wait);
        assert_eq!(verdict(None, true, 0.0, 1.0), Verdict::Wait);
        let json = Probe {
            html: false,
            ..untitled.clone()
        };
        assert_eq!(verdict(Some(&json), false, 0.5, 1.0), Verdict::Ready);
        let mut still = Probe {
            quiet_ms: UNTITLED * 1000.0,
            ..untitled.clone()
        };
        assert_eq!(verdict(Some(&still), false, 0.0, 1.5), Verdict::Ready);
        still.state = "interactive".into();
        assert_eq!(verdict(Some(&still), false, 0.0, 1.5), Verdict::Wait);
        let busy = Probe {
            quiet_ms: 50.0,
            ..good.clone()
        };
        assert_eq!(verdict(Some(&busy), false, 1.0, 2.0), Verdict::Wait);
        assert_eq!(verdict(Some(&busy), false, RESTLESS, 4.0), Verdict::Ready);
    }

    #[test]
    fn a_page_that_never_loads_times_out_at_the_cap() {
        let slow = Probe {
            href: "https://slow.example/".into(),
            state: "interactive".into(),
            title: "Slow".into(),
            html: true,
            quiet_ms: 0.0,
            doc: String::new(),
        };
        assert_eq!(verdict(Some(&slow), true, 0.0, CAP - 0.1), Verdict::Wait);
        assert_eq!(verdict(Some(&slow), true, 0.0, CAP), Verdict::Timeout);
        assert_eq!(verdict(None, true, 0.0, CAP + 1.0), Verdict::Timeout);
        assert!(partial(Some(&slow)));
        let loading = Probe {
            state: "loading".into(),
            ..slow.clone()
        };
        let blank = Probe {
            href: "about:blank".into(),
            ..slow.clone()
        };
        assert!(!partial(Some(&loading)) && !partial(Some(&blank)) && !partial(None));
    }

    #[test]
    fn read_spots_human_checks_but_not_articles_about_them() {
        assert!(
            human_check(
                "Just a moment...",
                "Verifying you are human. This may take a few seconds."
            )
            .is_some()
        );
        assert!(human_check("Client Challenge", "").is_some());
        assert!(human_check("shop.example", "Please verify you are human. Press & hold").is_some());
        let article = "Garden tools compared. ".repeat(80) + "Some sites show a CAPTCHA at login.";
        assert!(human_check("Garden tools reviewed", &article).is_none());
        assert!(human_check("widget · Example", "widget 1.0.0 License: MIT").is_none());
    }

    fn result(
        asked: &str,
        url: &str,
        title: &str,
        status: Status,
        body: &str,
        note: &str,
    ) -> ReadResult {
        ReadResult {
            asked: asked.into(),
            url: url.into(),
            title: title.into(),
            status,
            body: body.into(),
            note: note.into(),
            ..ReadResult::default()
        }
    }

    #[test]
    fn read_answers_one_fenced_block_per_page_in_order() {
        let results = [
            result(
                "https://example.com/widget/",
                "https://example.com/widget/",
                "widget · Example",
                Status::Ok,
                r#"{"license":"MIT","version":"1.0.0"}"#,
                "",
            ),
            result(
                "http://a.com",
                "https://www.a.com/",
                "A",
                Status::Ok,
                "Hello",
                "",
            ),
            result(
                "https://slow.example/",
                "",
                "",
                Status::Timeout,
                "",
                "still loading after 12 s (loading); nothing read",
            ),
            result(
                "https://shop.example/",
                "https://shop.example/",
                "Just a moment...",
                Status::Blocked,
                "",
                "a human check (just a moment); not clicked",
            ),
        ];
        let out = format(&results, 4.23);
        assert!(out.starts_with("browser_read: 4 pages in 4.2 s (2 ok, 1 timeout, 1 blocked); tabs closed.\n[page content "), "{out}");
        assert!(out.contains("[1] ok · https://example.com/widget/ · \"widget · Example\"\n{\"license\":\"MIT\",\"version\":\"1.0.0\"}"));
        assert!(out.contains("[2] ok · http://a.com → https://www.a.com/ · \"A\"\nHello"));
        assert!(out.contains("[3] timeout · https://slow.example/ — still loading after 12 s"));
        assert!(out.contains(
            "[4] blocked · https://shop.example/ · \"Just a moment...\" — a human check"
        ));
        assert!(out.ends_with(']'));
        assert_eq!(out.matches("[1]").count(), 1);
    }

    #[test]
    fn read_is_listed_with_its_own_tabs_and_no_tab_argument() {
        let listed = crate::catalogue::catalogue(true, false, false);
        let tool = listed.iter().find(|t| t["name"] == NAME).unwrap();
        let props = &tool["inputSchema"]["properties"];
        assert!(
            props.get("tab").is_none()
                && props.get("urls").is_some()
                && props.get("want").is_some()
        );
        assert!(
            crate::catalogue::catalogue(false, false, false)
                .iter()
                .any(|t| t["name"] == NAME)
        );
        assert!(crate::agent_tabs::opens_behind(NAME, &Map::new()));
    }

    #[test]
    fn read_takes_text_only_from_the_document_it_found_ready() {
        let page = Capture {
            doc: "d1".into(),
            href: "https://example.com/a".into(),
            title: "A".into(),
            text: "Hello".into(),
            links: vec![],
        };
        assert_eq!(
            taken(Some(&page), Some("d1"), 1.0, false),
            Taken::Page(page.clone())
        );
        let next = Capture {
            doc: "d2".into(),
            href: "https://example.com/b".into(),
            ..page.clone()
        };
        assert_eq!(taken(Some(&next), Some("d1"), 1.0, false), Taken::Again);
        assert_eq!(taken(Some(&page), None, 1.0, false), Taken::Again);
        assert_eq!(taken(Some(&page), Some(""), 1.0, false), Taken::Again);
        assert_eq!(taken(None, Some("d1"), 1.0, false), Taken::Again);
        assert!(matches!(
            taken(None, Some("d1"), CAP, false),
            Taken::Failed(Status::Timeout, _)
        ));
        assert!(matches!(
            taken(Some(&next), Some("d1"), CAP + 1.0, false),
            Taken::Failed(Status::Timeout, _)
        ));
        let empty = Capture {
            text: String::new(),
            ..page.clone()
        };
        assert_eq!(
            taken(Some(&empty), Some("d1"), 1.0, false),
            Taken::Page(empty.clone())
        );
        assert_eq!(taken(Some(&page), Some("d1"), 1.0, true), Taken::Again);
        assert!(matches!(
            taken(Some(&page), Some("d1"), CAP, true),
            Taken::Failed(Status::Timeout, _)
        ));
    }

    #[test]
    fn read_reports_a_human_check_within_its_grace_not_at_the_cap() {
        const { assert!(HUMAN_CHECK_GRACE <= 4.0) };
        assert!(wait_out(0.0, 1.0));
        assert!(wait_out(HUMAN_CHECK_GRACE - 0.1, 2.0));
        assert!(!wait_out(HUMAN_CHECK_GRACE, 2.0));
        assert!(!wait_out(0.5, CAP));
    }

    #[test]
    fn read_counts_failed_extractions_in_its_header() {
        let mut failed = result(
            "https://a.example/",
            "https://a.example/",
            "A",
            Status::Ok,
            "text",
            "extract failed (x); text instead",
        );
        failed.extract_failed = true;
        let b = result(
            "https://b.example/",
            "https://b.example/",
            "B",
            Status::Ok,
            "{}",
            "",
        );
        let out = format(&[failed.clone(), b], 1.0);
        assert!(out.starts_with(
            "browser_read: 2 pages in 1.0 s (2 ok; 1 extract failed, text instead); tabs closed."
        ));
        failed.extract_failed = false;
        assert!(!format(&[failed], 1.0).contains("extract failed,"));
    }

    #[test]
    fn the_extract_model_sees_a_short_page() {
        const { assert!(WANT_CHARS <= 10_000) };
    }

    #[test]
    fn read_queues_for_a_full_pool_then_reports_timeouts() {
        let urls = [
            "https://example.com/a".to_string(),
            "https://example.com/b".to_string(),
        ];
        const { assert!(POOL_WAIT >= 60.0 && POOL_WAIT > CAP) };
        assert!(pool_full(CAP, &urls).is_none());
        assert!(pool_full(POOL_WAIT - 0.1, &urls).is_none());
        let said = format(&pool_full(POOL_WAIT, &urls).unwrap(), POOL_WAIT);
        assert!(
            said.starts_with("browser_read: 2 pages in 60.0 s (2 timeout)")
                && said.contains("free read tab")
        );
    }

    #[test]
    fn read_calls_take_their_turn_for_read_tabs() {
        assert!(admitted(1, &[1, 2], 0, MOST));
        assert!(!admitted(1, &[1, 2], 1, MOST));
        // A small call behind a waiting big one waits too.
        assert!(!admitted(2, &[1, 2], 0, 1));
        assert!(admitted(2, &[2], MOST - 1, 1));
    }

    #[test]
    fn link_lines_list_a_pages_main_links() {
        let page = "https://read.test/";
        let links = [
            Link::new("First result", "https://site.example/one"),
            Link::new("First again", "https://site.example/one#top"),
            Link::new(
                "Wrapped",
                "https://read.test/url?q=https%3A%2F%2Fother.example%2Fdeep%3Fa%3D1&sa=U",
            ),
            Link::new("Third", "https://site.example/three"),
        ];
        assert_eq!(
            link_lines(&links, page, LINKS),
            "\n\nLinks:\n- [First result](https://site.example/one)\n- [Wrapped](https://read.test/url?q=https%3A%2F%2Fother.example%2Fdeep%3Fa%3D1&sa=U) → https://other.example/deep?a=1\n- [Third](https://site.example/three)"
        );
        assert!(link_lines(&[], page, LINKS).is_empty());
    }

    #[test]
    fn a_redirect_through_the_pages_own_site_is_hinted_never_replaced() {
        let page = "https://search.example/search?q=widgets";
        assert_eq!(
            target(
                "https://search.example/url?q=https%3A%2F%2Fshop.example%2Fw&sa=U",
                page
            )
            .as_deref(),
            Some("https://shop.example/w")
        );
        assert_eq!(
            target(
                "https://search.example/l/?uddg=http%3A%2F%2Fa.example%2F",
                page
            )
            .as_deref(),
            Some("http://a.example/")
        );
        assert_eq!(target("https://search.example/ck/a?p=9f3e&u=a1aHR0cHM6Ly9zaG9wLmV4YW1wbGUvdy9pdGVtP2lkPTc", page).as_deref(), Some("https://shop.example/w/item?id=7"));
        assert_eq!(
            target(
                "https://search.example/r?to=aHR0cHM6Ly9zaG9wLmV4YW1wbGUvdy9pdGVtP2lkPTc",
                page
            )
            .as_deref(),
            Some("https://shop.example/w/item?id=7")
        );
        assert_eq!(
            target("https://search.example/search?q=more+widgets", page),
            None
        );
        assert_eq!(
            target(
                "https://search.example/login?next=https%3A%2F%2Fsearch.example%2Fme",
                page
            ),
            None
        );
        assert_eq!(
            target(
                "https://social.example/share?u=https%3A%2F%2Fshop.example%2F",
                page
            ),
            None
        );
        assert_eq!(target("https://shop.example/w?ref=x", page), None);
        assert_eq!(
            target(
                "https://search.example/compare?left=https://a.example&right=https://b.example",
                page
            ),
            None
        );
        let gated = [
            Link::new(
                "Compare",
                "https://search.example/compare?left=https://a.example&right=https://b.example",
            ),
            Link::new(
                "Sign in",
                "https://search.example/login?continue=https://shop.example/cart",
            ),
        ];
        assert_eq!(
            link_lines(&gated, page, LINKS),
            "\n\nLinks:\n- [Compare](https://search.example/compare?left=https://a.example&right=https://b.example)\n- [Sign in](https://search.example/login?continue=https://shop.example/cart) → https://shop.example/cart"
        );
        let twice = [
            Link::new("A", "https://shop.example/w"),
            Link::new("A again", "https://shop.example/w#top"),
        ];
        assert_eq!(
            link_lines(&twice, page, LINKS),
            "\n\nLinks:\n- [A](https://shop.example/w)"
        );
        let to_cart = [
            Link::new(
                "Share",
                "https://search.example/share?u=https://shop.example/cart",
            ),
            Link::new(
                "Sign in",
                "https://search.example/login?continue=https://shop.example/cart",
            ),
        ];
        assert_eq!(
            link_lines(&to_cart, page, LINKS),
            "\n\nLinks:\n- [Share](https://search.example/share?u=https://shop.example/cart) → https://shop.example/cart\n- [Sign in](https://search.example/login?continue=https://shop.example/cart) → https://shop.example/cart"
        );
        let opaque = format!("https://search.example/goto?url={}", "Zx9".repeat(70));
        let noise = [
            Link::new("Next", "https://search.example/search?q=widgets&page=2"),
            Link::new("Sorted", "https://search.example/search?sort=new&q=widgets"),
            Link::new("Opaque", &opaque),
            Link::new("Kept", "https://search.example/help"),
        ];
        assert_eq!(
            link_lines(&noise, page, LINKS),
            "\n\nLinks:\n- [Kept](https://search.example/help)"
        );
        let many: Vec<Link> = (0..50)
            .map(|n| Link::new(&format!("L{n}"), &format!("https://a.example/{n}")))
            .collect();
        assert_eq!(
            link_lines(&many, page, LINKS).matches("\n- ").count(),
            LINKS
        );
    }

    #[test]
    fn a_site_that_routes_by_query_keeps_its_other_pages() {
        let page = "https://video.example/watch?v=abc";
        let links = [
            Link::new("Other video", "https://video.example/watch?v=xyz"),
            Link::new("Same, later", "https://video.example/watch?v=abc&t=60"),
            Link::new("Item 7", "https://video.example/watch?id=7"),
        ];
        assert_eq!(
            link_lines(&links, page, LINKS),
            "\n\nLinks:\n- [Other video](https://video.example/watch?v=xyz)\n- [Item 7](https://video.example/watch?id=7)"
        );
        assert!(variant(
            "https://a.example/list?page=2",
            "https://a.example/list"
        ));
        assert!(!variant(
            "https://a.example/other?page=2",
            "https://a.example/list"
        ));
    }

    #[test]
    fn read_searches_one_to_four_queries_and_reads_their_top_results() {
        let ask = parse(json!({"search": [" widget license ", "widget changelog"]})).unwrap();
        assert_eq!(ask.search, ["widget license", "widget changelog"]);
        assert!(ask.urls.is_empty());
        assert!(
            ask.top == DEFAULT_TOP && ask.max_chars == SEARCH_CHARS && ask.links == SEARCH_LINKS
        );
        assert_eq!(
            parse(json!({"search": "one query", "top": 99}))
                .unwrap()
                .top,
            TOP_RANGE.1
        );
        assert_eq!(
            parse(json!({"search": ["q"], "top": 0, "urls": ["https://a.com"]}))
                .unwrap()
                .urls
                .len(),
            1
        );
        let plain = parse(json!({"urls": ["https://a.com"]})).unwrap();
        assert!(
            plain.search.is_empty() && plain.links == LINKS && plain.max_chars == DEFAULT_CHARS
        );
        assert_eq!(
            engine("c++ \"a&b\"", FALLBACKS[0].1).as_deref(),
            Some("https://html.duckduckgo.com/html/?q=c%2B%2B%20%22a%26b%22")
        );
    }

    fn with_snippet(text: &str, url: &str, snippet: &str) -> Link {
        Link {
            text: text.into(),
            url: url.into(),
            snippet: snippet.into(),
        }
    }

    #[test]
    fn search_sees_through_the_engines_redirects_and_skips_its_own_pages() {
        let page = "https://html.engine.example/html/?q=widget";
        let ad = format!(
            "https://engine.example/y.js?u3=https%3A%2F%2Fads.example%2Fclick%3F{}",
            "x".repeat(250)
        );
        let links = [
            with_snippet(
                "Widget docs",
                "https://engine.example/l/?uddg=https%3A%2F%2Fdocs.example%2Fwidget&rut=abc",
                "Widget docs\ndocs.example/widget\nThe widget manual.",
            ),
            Link::new("Widget docs again", "https://docs.example/widget"),
            Link::new(
                "More results",
                "https://html.engine.example/html/?q=widget&s=10",
            ),
            Link::new("An ad", &ad),
            with_snippet(
                "Direct",
                "https://other.example/w",
                "Direct\nhttps://other.example › w\nSecond result words.",
            ),
            Link::new("Third", "https://third.example/"),
        ];
        let got = hits(&links, page, 2);
        assert_eq!(
            got.iter().map(|l| l.url.as_str()).collect::<Vec<_>>(),
            ["https://docs.example/widget", "https://other.example/w"]
        );
        assert_eq!(
            got.iter().map(|l| l.snippet.as_str()).collect::<Vec<_>>(),
            ["The widget manual.", "Second result words."]
        );
        assert_eq!(hits(&links, page, 6).len(), 3);
    }

    #[test]
    fn search_reads_rank_by_rank_each_page_once_within_room() {
        let hit = |s: &str| Link::new(s, &format!("https://{s}.example/"));
        let lists = vec![
            vec![hit("a"), hit("b"), hit("c")],
            vec![hit("a"), hit("d")],
            vec![],
        ];
        let hosts = |v: Vec<String>| v.iter().map(|u| host_of(u).unwrap()).collect::<Vec<_>>();
        assert_eq!(
            hosts(picked(&lists, 2, 12, &[])),
            ["a.example", "b.example", "d.example"]
        );
        assert_eq!(hosts(picked(&lists, 3, 2, &[])), ["a.example", "b.example"]);
        assert!(picked(&lists, 0, 12, &[]).is_empty());
        assert!(picked(&lists, 1, 12, &["https://a.example/".into()]).is_empty());
    }

    #[test]
    fn search_answer_lists_results_pointing_at_their_read_pages() {
        let lists = vec![
            vec![
                with_snippet("A page", "https://a.example/x", "about a"),
                Link::new("B page", "https://b.example/y"),
            ],
            vec![],
        ];
        let found = [
            result(
                "https://html.engine.example/html/?q=a",
                "",
                "",
                Status::Ok,
                "",
                "",
            ),
            result(
                "https://html.engine.example/html/?q=b",
                "",
                "",
                Status::Blocked,
                "",
                "a human check",
            ),
        ];
        let read = [result(
            "https://a.example/x",
            "https://a.example/x",
            "A page",
            Status::Ok,
            "A text",
            "",
        )];
        let out = search_format(&["a".into(), "b".into()], &found, &lists, &read, 3.0);
        assert!(
            out.starts_with("browser_read: 2 searches, 1 page read in 3.0 s (1 ok); tabs closed."),
            "{out}"
        );
        assert!(out.contains("search 1: \"a\"\n1. \"A page\" https://a.example/x → [1]\n   about a\n2. \"B page\" https://b.example/y\n"));
        assert!(out.contains("search 2: \"b\" — blocked: a human check"));
        assert!(out.contains("[1] ok · https://a.example/x · \"A page\"\nA text"));
    }

    #[test]
    fn search_urls_give_their_engine_and_words() {
        let q = |s: &str| search_query(s).map(|(e, w)| format!("{e}: {w}"));
        assert_eq!(
            q("https://www.google.com/search?q=widget+license+terms&hl=en").as_deref(),
            Some("google: widget license terms")
        );
        assert_eq!(
            q("https://www.google.co.uk/search?client=x&q=c%2B%2B+%22a%26b%22").as_deref(),
            Some("google: c++ \"a&b\"")
        );
        assert_eq!(
            q("https://www.google.com/search?q=Caf%C3%A9+hours").as_deref(),
            Some("google: Café hours")
        );
        assert_eq!(
            q("https://www.bing.com/search?q=site%3Aexample.org+widget").as_deref(),
            Some("bing: site:example.org widget")
        );
        assert_eq!(
            q("https://html.duckduckgo.com/html/?q=widget").as_deref(),
            Some("duckduckgo: widget")
        );
        assert_eq!(
            q("https://duckduckgo.com/?q=widget&ia=web").as_deref(),
            Some("duckduckgo: widget")
        );
        for other in [
            "https://www.google.com/maps?q=widget",
            "https://www.google.com/search?q=+",
            "https://www.google.com/search?tbm=isch",
            "https://example.com/search?q=widget",
            "https://docs.google.com/document/d/1",
            "https://www.bing.com/maps?q=widget",
        ] {
            assert_eq!(q(other), None, "{other}");
        }
    }

    #[test]
    fn search_pages_without_results_are_seen() {
        let google = "https://www.google.com/search?q=widget";
        let check = result(
            google,
            "https://www.google.com/sorry/index?continue=x",
            "x",
            Status::Blocked,
            "Our systems have detected unusual traffic",
            "",
        );
        assert_eq!(trouble(&check, true, 3000), Some("blocked"));
        let sorry = result(
            google,
            "https://www.google.com/sorry/index",
            "",
            Status::Ok,
            &"w ".repeat(400),
            "",
        );
        assert_eq!(trouble(&sorry, true, 3000), Some("blocked"));
        assert_eq!(
            trouble(
                &result(google, "", "", Status::Error, "", "HTTP 429"),
                true,
                3000
            ),
            Some("failed")
        );
        let body = format!(
            "Skip to content\nImages Videos Maps\n\nLinks:\n{}",
            "- [a](https://a.example/)\n".repeat(40)
        );
        let thin = result(google, google, "", Status::Ok, &body, "");
        assert_eq!(trouble(&thin, true, 3000), Some("gave no usable results"));
        assert_eq!(trouble(&thin, false, 3000), None);
        let full = result(
            google,
            google,
            "",
            Status::Ok,
            &"A result title and its snippet. ".repeat(40),
            "",
        );
        assert_eq!(trouble(&full, true, 3000), None);
        assert_eq!(
            trouble(&result(google, "", "", Status::Timeout, "", ""), true, 3000),
            None
        );
    }

    /// Drive a future made only of ready ones (the fixtures never wait).
    fn now<F: Future>(f: F) -> F::Output {
        futures_util::FutureExt::now_or_never(f).expect("the fixture never waits")
    }

    #[test]
    fn a_blocked_search_is_run_again_on_the_next_engines() {
        assert_eq!(
            chain("google").iter().map(|e| e.0).collect::<Vec<_>>(),
            ["duckduckgo", "bing"]
        );
        assert_eq!(
            chain("duckduckgo").iter().map(|e| e.0).collect::<Vec<_>>(),
            ["bing"]
        );
        assert_eq!(
            chain("bing").iter().map(|e| e.0).collect::<Vec<_>>(),
            ["duckduckgo"]
        );
        let hit = |s: &str| {
            with_snippet(
                &format!("{s} title"),
                &format!("https://{s}.example/page"),
                &format!("{s} title\n{s} snippet words"),
            )
        };
        // duckduckgo answers "alpha" and blocks "beta"; bing answers "beta"; nobody answers "gamma".
        let loaded = std::cell::RefCell::new(Vec::<String>::new());
        let load = |urls: Vec<String>| {
            loaded.borrow_mut().extend(urls.iter().cloned());
            let out: Vec<ReadResult> = urls
                .iter()
                .map(|words| {
                    let mut r = result(words, words, "results", Status::Ok, "", "");
                    if words.contains("duckduckgo") && words.contains("alpha") {
                        r.links = vec![hit("a1"), hit("a2")];
                    } else if words.contains("duckduckgo") {
                        r.status = Status::Blocked;
                    } else if words.contains("bing") && words.contains("beta") {
                        r.links = vec![hit("b1")];
                    }
                    r
                })
                .collect();
            std::future::ready(out)
        };
        let google = |q: &str| format!("https://www.google.com/search?q={q}+widget");
        let mut results = vec![
            result(
                &google("alpha"),
                "https://www.google.com/sorry/index",
                "",
                Status::Blocked,
                "unusual traffic",
                "a human check (unusual traffic); not clicked",
            ),
            result(
                "https://plain.example/",
                "https://plain.example/",
                "Plain",
                Status::Ok,
                "short",
                "",
            ),
            result(
                &google("beta"),
                "https://www.google.com/sorry/index",
                "",
                Status::Blocked,
                "",
                "",
            ),
            result(
                &google("gamma"),
                &google("gamma"),
                "",
                Status::Ok,
                "Images Videos",
                "",
            ),
            result(
                &google("delta"),
                &google("delta"),
                "",
                Status::Ok,
                &"Real results here. ".repeat(60),
                "",
            ),
        ];
        let (plain, fine) = (results[1].clone(), results[4].clone());
        let ask = parse(json!({"urls": ["https://a.com"]})).unwrap();
        now(rescue(&mut results, &ask, load));
        assert_eq!(
            *loaded.borrow(),
            [
                "https://html.duckduckgo.com/html/?q=alpha%20widget",
                "https://html.duckduckgo.com/html/?q=beta%20widget",
                "https://html.duckduckgo.com/html/?q=gamma%20widget",
                "https://www.bing.com/search?q=beta%20widget",
                "https://www.bing.com/search?q=gamma%20widget",
            ]
        );
        assert!(
            results[0].status == Status::Ok
                && results[0].url == "https://html.duckduckgo.com/html/?q=alpha%20widget"
        );
        assert_eq!(
            results[0].note,
            format!("search blocked on google; results from duckduckgo. {UNUSABLE}")
        );
        assert_eq!(
            results[0].body,
            "1. \"a1 title\" https://a1.example/page\n   a1 snippet words\n2. \"a2 title\" https://a2.example/page\n   a2 snippet words"
        );
        assert!(results[1] == plain && results[4] == fine);
        assert_eq!(
            results[2].note,
            format!("search blocked on google and duckduckgo; results from bing. {UNUSABLE}")
        );
        assert!(results[2].body.contains("https://b1.example/page"));
        assert!(results[3].status == Status::Ok && results[3].body == "Images Videos");
        assert_eq!(
            results[3].note,
            format!(
                "search gave no usable results on google; no results from duckduckgo, bing either. {UNUSABLE}"
            )
        );
        let said = format(&results, 4.0);
        assert!(said.contains(&format!("[1] ok · {} → https://html.duckduckgo.com/html/?q=alpha%20widget · \"results\" — search blocked on google; results from duckduckgo.", google("alpha"))));

        // The search parameter's engine is duckduckgo: a blocked query goes to bing only.
        loaded.borrow_mut().clear();
        let again = now(retry(
            &["beta widget".into(), "alpha widget".into()],
            &["duckduckgo".into(), "duckduckgo".into()],
            load,
        ));
        assert_eq!(
            *loaded.borrow(),
            [
                "https://www.bing.com/search?q=beta%20widget",
                "https://www.bing.com/search?q=alpha%20widget"
            ]
        );
        let first = again[0].as_ref().unwrap();
        assert!(first.engine == "bing" && first.failed == ["duckduckgo"] && again[1].is_none());
    }
}
