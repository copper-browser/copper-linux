//! `air-traffic.json` (Mac: `Fork/AirTraffic.swift`): Air Traffic Control,
//! where a link from another app lands.
//!
//! An ordered list of rules. Each names who sent the link (an app, or any
//! app) and where it points (any site, a host and its subdomains, a host
//! and a path under it, or a pattern with `*`), and sends it to a space and
//! into a tab, a new window or Little Copper. The first rule that fits
//! wins; "Everything else" takes the rest, and left as it comes (the space
//! in front, a tab) it is what Copper always did. A click inside Copper is
//! never routed: only links from other apps ask here.
//!
//! The app is the Mac's bundle id (`com.tinyspeck.slackmacgap`) or, on
//! Windows, the sending program's file name (`slack.exe`); either compares
//! without case. [`Book::adopt`] is the door for a move-in from Arc, whose
//! rules have the same shape.

use crate::store::{self, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;

/// The file's name, beside the session.
pub const FILE: &str = "air-traffic.json";

/// How a routed link opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Opening {
    #[default]
    Tab,
    Window,
    Little,
}

impl Opening {
    pub const ALL: [Opening; 3] = [Opening::Tab, Opening::Window, Opening::Little];

    /// The picker's words.
    pub fn title(self) -> &'static str {
        match self {
            Opening::Tab => "Tab",
            Opening::Window => "New Window",
            Opening::Little => "Little Copper",
        }
    }

    /// The raw value in the file (`tab`, `window`, `little`).
    pub fn as_str(self) -> &'static str {
        match self {
            Opening::Tab => "tab",
            Opening::Window => "window",
            Opening::Little => "little",
        }
    }

    pub fn parse(s: &str) -> Option<Opening> {
        Opening::ALL.into_iter().find(|o| o.as_str() == s)
    }

    /// How [`trial`] says it.
    fn words(self) -> &'static str {
        match self {
            Opening::Tab => "a tab",
            Opening::Window => "a new window",
            Opening::Little => "Little Copper",
        }
    }
}

/// Where a link goes: a space (`None`: whichever is in front) and how.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Target {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    #[serde(default)]
    pub open: Opening,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Target {
    /// The space in front, a tab: what Copper always did.
    pub fn is_default(&self) -> bool {
        self.space.is_none() && self.open == Opening::Tab
    }
}

/// One rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    #[serde(default = "crate::ids::new_uuid")]
    pub id: String,
    /// The sending app; `None` for any app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// That app's name as shown — it may not be on this machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    /// Empty for any site; `github.com` for it and its subdomains;
    /// `github.com/copper-browser` for addresses under that path; with `*`
    /// a pattern over host and path (`*.google.com`, `*/pull/*`).
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub to: Target,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Rule {
    fn default() -> Rule {
        Rule {
            id: crate::ids::new_uuid(),
            app: None,
            app_name: None,
            site: String::new(),
            to: Target::default(),
            extra: Map::new(),
        }
    }
}

/// The whole file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Book {
    #[serde(default)]
    pub rules: Vec<Rule>,
    /// Everything else.
    #[serde(default)]
    pub otherwise: Target,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Book {
    /// Read `path`: an empty book when there is none; one that does not
    /// parse is set aside (the Mac's quarantine) and an empty one used.
    pub fn load(path: &Path) -> Book {
        let Ok(bytes) = std::fs::read(path) else {
            return Book::default();
        };
        match serde_json::from_slice(&bytes) {
            Ok(book) => book,
            Err(e) => {
                tracing::warn!(error = %e, "air-traffic.json is unreadable; set aside");
                let _ = store::quarantine(path);
                Book::default()
            }
        }
    }

    /// Write it to `path` (atomically).
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        store::write_atomic(path, &bytes, false, false)
    }

    /// Rules from elsewhere (Arc's, on a move in), after the ones already
    /// here; one already kept (same app and site) is not added twice.
    pub fn adopt(&mut self, rules: Vec<Rule>) {
        let key = |r: &Rule| {
            format!(
                "{}|{}",
                r.app.as_deref().unwrap_or(""),
                r.site.to_lowercase()
            )
        };
        let mut known: std::collections::HashSet<String> = self.rules.iter().map(key).collect();
        for rule in rules {
            if known.insert(key(&rule)) {
                self.rules.push(rule);
            }
        }
    }

    /// The rule that takes `url` from `app` (its index; `None` for
    /// Everything else) and where it goes. A space `exists` no longer
    /// knows means the one in front.
    pub fn decide(
        &self,
        url: &url::Url,
        app: Option<&str>,
        exists: impl Fn(&str) -> bool,
    ) -> (Option<usize>, Target) {
        let index = self.rules.iter().position(|r| matches(r, url, app));
        let mut to = index.map_or(&self.otherwise, |i| &self.rules[i].to).clone();
        if to.space.as_deref().is_some_and(|s| !exists(s)) {
            to.space = None;
        }
        (index, to)
    }
}

/// Whether `rule` takes `url` sent by `app`.
pub fn matches(rule: &Rule, url: &url::Url, app: Option<&str>) -> bool {
    if let Some(want) = rule.app.as_deref().filter(|a| !a.is_empty())
        && !want.eq_ignore_ascii_case(app.unwrap_or(""))
    {
        return false;
    }
    site_matches(&rule.site, url)
}

/// Whether a rule's site (see [`Rule::site`]) takes `url`. `www.` is
/// ignored on both sides, a leading `http(s)://` on the pattern too.
pub fn site_matches(pattern: &str, url: &url::Url) -> bool {
    let mut want = pattern.trim().to_lowercase();
    if want.is_empty() {
        return true;
    }
    for scheme in ["https://", "http://"] {
        if let Some(rest) = want.strip_prefix(scheme) {
            want = rest.to_string();
        }
    }
    let Some(host) = url
        .host_str()
        .map(str::to_lowercase)
        .filter(|h| !h.is_empty())
    else {
        return false;
    };
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let want = want.strip_prefix("www.").unwrap_or(&want);
    let path = decode(url.path()).to_lowercase();
    if want.contains('*') {
        // Over the host alone, or host and path once the pattern has a slash.
        let text = if want.contains('/') {
            format!("{host}{path}")
        } else {
            host.to_string()
        };
        return glob(want, &text);
    }
    let under_host = |place: &str| host == place || host.ends_with(&format!(".{place}"));
    let Some(slash) = want.find('/') else {
        return under_host(want);
    };
    let (place, under) = want.split_at(slash);
    if !under_host(place) {
        return false;
    }
    let under = under.strip_suffix('/').unwrap_or(under);
    under.is_empty() || path == under || path.starts_with(&format!("{under}/"))
}

/// `*` stands for any run of characters, none included; everything else
/// is itself. Anchored at both ends.
pub fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// A path as the Mac reads it (`path(percentEncoded: false)`).
fn decode(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// How the Try a link line says where a link goes (`AirTrafficTargetPicker.words`):
/// `space` is the target space's title, if it still exists.
pub fn words(to: &Target, space: Option<&str>) -> String {
    let how = to.open.words();
    match space {
        Some(space) => format!("{how} in {space}"),
        None => format!("{how}, in the space in front"),
    }
}

/// The Try a link line's detail for `text` typed and `app` picked:
/// `title` names a space by id (`None`: gone).
pub fn trial(
    book: &Book,
    text: &str,
    app: Option<&str>,
    title: impl Fn(&str) -> Option<String>,
) -> String {
    let text = text.trim();
    if text.is_empty() {
        return "Where a link from an app would go".into();
    }
    let typed = if text.contains("://") {
        text.to_string()
    } else {
        format!("https://{text}")
    };
    let Some(url) = url::Url::parse(&typed)
        .ok()
        .filter(|u| u.host_str().is_some_and(|h| !h.is_empty()))
    else {
        return "Not a link".into();
    };
    let (rule, to) = book.decide(&url, app, |s| title(s).is_some());
    let which = rule.map_or("Everything else".to_string(), |i| format!("Rule {}", i + 1));
    let space = to.space.as_deref().and_then(&title);
    format!("{which}: {}", words(&to, space.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> url::Url {
        url::Url::parse(text).unwrap()
    }

    // Mirrors the Mac's Tests/SearchTests/AirTrafficTests.swift.

    #[test]
    fn a_host_takes_its_subdomains_and_www() {
        assert!(site_matches("github.com", &url("https://github.com/x")));
        assert!(site_matches("github.com", &url("https://www.github.com/")));
        assert!(site_matches(
            "github.com",
            &url("https://gist.github.com/a")
        ));
        assert!(site_matches(
            "https://GitHub.com",
            &url("https://github.com/x")
        ));
        assert!(!site_matches("github.com", &url("https://notgithub.com/")));
        assert!(!site_matches(
            "github.com",
            &url("https://github.com.evil.io/")
        ));
    }

    #[test]
    fn a_path_takes_what_is_under_it() {
        assert!(site_matches(
            "github.com/copper-browser",
            &url("https://github.com/copper-browser/Copper/pulls")
        ));
        assert!(site_matches(
            "github.com/copper-browser/",
            &url("https://github.com/copper-browser")
        ));
        assert!(!site_matches(
            "github.com/copper",
            &url("https://github.com/copper-browser")
        ));
    }

    #[test]
    fn stars_match_any_run() {
        assert!(site_matches(
            "*.google.com",
            &url("https://maps.google.com/x")
        ));
        assert!(!site_matches("*.google.com", &url("https://google.com/")));
        assert!(site_matches(
            "*google.com/maps*",
            &url("https://www.google.com/maps/place/x")
        ));
        assert!(site_matches(
            "*/pull/*",
            &url("https://github.com/a/b/pull/12")
        ));
        assert!(!site_matches(
            "*/pull/*",
            &url("https://github.com/a/b/issues/12")
        ));
        assert!(glob("a*b*c", "aXXbYYc"));
        assert!(!glob("a*b*c", "aXXbYY"));
        assert!(glob("*", ""));
    }

    #[test]
    fn any_or_one_app() {
        let any = Rule {
            site: "github.com".into(),
            ..Default::default()
        };
        let slack = Rule {
            app: Some("com.tinyspeck.slackmacgap".into()),
            ..Default::default()
        };
        assert!(matches(&any, &url("https://github.com/x"), None));
        assert!(matches(
            &slack,
            &url("https://example.com/"),
            Some("com.tinyspeck.slackmacgap")
        ));
        assert!(!matches(
            &slack,
            &url("https://example.com/"),
            Some("com.apple.mail")
        ));
        assert!(!matches(&slack, &url("https://example.com/"), None));
        assert!(site_matches("", &url("https://anything.dev/")));
        // Windows' program names compare without case.
        let win = Rule {
            app: Some("slack.exe".into()),
            ..Default::default()
        };
        assert!(matches(
            &win,
            &url("https://example.com/"),
            Some("Slack.EXE")
        ));
    }

    #[test]
    fn a_book_reads_back_as_written() {
        let book = Book {
            rules: vec![Rule {
                app: Some("com.apple.Terminal".into()),
                app_name: Some("Terminal".into()),
                site: "github.com".into(),
                to: Target {
                    space: Some(crate::ids::new_uuid()),
                    open: Opening::Little,
                    ..Default::default()
                },
                ..Default::default()
            }],
            otherwise: Target {
                space: None,
                open: Opening::Window,
                ..Default::default()
            },
            ..Default::default()
        };
        let back: Book = serde_json::from_slice(&serde_json::to_vec(&book).unwrap()).unwrap();
        assert_eq!(back, book);
    }

    #[test]
    fn reads_the_macs_file() {
        // What the Mac's JSONEncoder writes (optionals left out when nil).
        let mac = r#"{"rules":[{"id":"6F1D7C3E-2B9A-4C1D-9E0F-1A2B3C4D5E6F","app":"com.tinyspeck.slackmacgap","appName":"Slack","site":"github.com","to":{"space":"0A1B2C3D-4E5F-6A7B-8C9D-0E1F2A3B4C5D","open":"little"}},{"id":"7F1D7C3E-2B9A-4C1D-9E0F-1A2B3C4D5E6F","site":"","to":{"open":"window"}}],"otherwise":{"open":"tab"}}"#;
        let book: Book = serde_json::from_str(mac).unwrap();
        assert_eq!(book.rules.len(), 2);
        assert_eq!(book.rules[0].app_name.as_deref(), Some("Slack"));
        assert_eq!(book.rules[0].to.open, Opening::Little);
        assert_eq!(book.rules[1].app, None);
        assert!(book.otherwise.is_default());
        let written = serde_json::to_value(&book).unwrap();
        assert_eq!(written, serde_json::from_str::<Value>(mac).unwrap());
    }

    #[test]
    fn decide_first_rule_wins_and_a_lost_space_is_the_one_in_front() {
        let book = Book {
            rules: vec![
                Rule {
                    site: "github.com".into(),
                    to: Target {
                        space: Some("GONE".into()),
                        open: Opening::Little,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Rule {
                    site: "*".into(),
                    to: Target {
                        space: Some("WORK".into()),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let exists = |s: &str| s == "WORK";
        let (i, to) = book.decide(&url("https://github.com/a"), None, exists);
        assert_eq!(i, Some(0));
        assert_eq!(to.open, Opening::Little);
        assert_eq!(to.space, None);
        let (i, to) = book.decide(&url("https://example.com/"), None, exists);
        assert_eq!(i, Some(1));
        assert_eq!(to.space.as_deref(), Some("WORK"));
        let (i, to) = Book::default().decide(&url("https://example.com/"), None, exists);
        assert_eq!(i, None);
        assert!(to.is_default());
    }

    #[test]
    fn adopt_skips_what_is_kept() {
        let mut book = Book {
            rules: vec![Rule {
                site: "GitHub.com".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        book.adopt(vec![
            Rule {
                site: "github.com".into(),
                ..Default::default()
            },
            Rule {
                site: "linear.app".into(),
                ..Default::default()
            },
            Rule {
                app: Some("slack.exe".into()),
                site: "github.com".into(),
                ..Default::default()
            },
        ]);
        let sites: Vec<_> = book.rules.iter().map(|r| r.site.as_str()).collect();
        assert_eq!(sites, ["GitHub.com", "linear.app", "github.com"]);
    }

    #[test]
    fn try_a_link_says_where_it_goes() {
        let book = Book {
            rules: vec![Rule {
                site: "github.com".into(),
                to: Target {
                    space: Some("WORK".into()),
                    open: Opening::Tab,
                    ..Default::default()
                },
                ..Default::default()
            }],
            otherwise: Target {
                open: Opening::Little,
                ..Default::default()
            },
            ..Default::default()
        };
        let title = |s: &str| (s == "WORK").then(|| "Work".to_string());
        assert_eq!(
            trial(&book, "", None, title),
            "Where a link from an app would go"
        );
        assert_eq!(trial(&book, "not a link at all", None, title), "Not a link");
        assert_eq!(
            trial(&book, "github.com/x", None, title),
            "Rule 1: a tab in Work"
        );
        assert_eq!(
            trial(&book, "https://example.com", None, title),
            "Everything else: Little Copper, in the space in front"
        );
    }

    #[test]
    fn a_bad_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        assert_eq!(Book::load(&path), Book::default());
        std::fs::write(&path, b"{ not json").unwrap();
        assert_eq!(Book::load(&path), Book::default());
        assert!(!path.exists());
        let book = Book {
            rules: vec![Rule::default()],
            ..Default::default()
        };
        book.save(&path).unwrap();
        assert_eq!(Book::load(&path), book);
    }

    #[test]
    fn percent_encoded_paths_match_as_read() {
        assert!(site_matches(
            "example.com/a b",
            &url("https://example.com/a%20b/c")
        ));
    }
}
