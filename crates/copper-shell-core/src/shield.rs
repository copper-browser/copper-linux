//! The ad blocker in the app (Mac: `Shield.swift`, `Fork/ShieldLists.swift`,
//! `Browser.swift` launch, Settings › Privacy › Blocking).
//!
//! The blocker is the bundled lists (EasyList, EasyPrivacy, uBlock's
//! filters, cookie notices, the regional lists for the languages the person
//! reads) and your own filters, each one compiled filter
//! ([`copper_shield::lists`]): compiled the first time this version is seen,
//! then only looked up in the engine's filter store. They are compiled one
//! after another, off the main thread where the engine allows (the ads list
//! is 16 MB of JSON), and every tab's page gets each list the moment it is
//! ready.
//!
//! Settings keys are the Mac's: `shield` (on, default), `shield.paused`
//! (the sites it is off for, as `hidden.json` keys them — host, no `www.`),
//! `shield.ads|trackers|cookies|regional|custom` (each kind, on by default),
//! `shield.custom.rules` and `shield.custom.url` (your own filters; the
//! list at the address is fetched again once a day into
//! `shield-custom.txt`). The Mac takes the lists off a tab at each
//! navigation to a paused site; WebKitGTK gives no hook early enough for
//! that and WebView2 filters a whole profile, so the paused sites are baked
//! into every list instead ([`copper_shield::List::of`], an
//! `ignore-previous-rules` for those main documents). Pausing a site
//! compiles the new lists, swaps them into every page and reloads the page
//! in front — the same "the page reloads" the Mac's switch promises.
//!
//! The palette's per-site switches are the app's (they are commands); this
//! is the state, the compiling and the settings they act on.

use crate::main_loop::{MainLoop, spawn_blocking};
use crate::shell::Shell;
use crate::{PageOf, Platform};
use copper_engine::{ContentFilter, Engine, PageView};
use copper_shield::lists::{self, Kind, Piece};
use copper_shield::{List, Shield, variant_id};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// Where your list's last copy is kept (Mac `ShieldLists.fetchedFile`).
const FETCHED: &str = "shield-custom.txt";
/// The most of your list that is read (Mac: 20 MB).
const MAX_FETCH: usize = 20_000_000;

/// How a list stands (Mac `Shield.Stat.state`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Loading,
    Cached,
    Compiled,
    Failed,
}

/// One wanted list, for Settings and the logs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListStat {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    pub rules: usize,
    pub standing: Standing,
    pub error: Option<String>,
}

struct Slot<P: Platform> {
    piece: Piece,
    /// The id wanted now (the piece's, with the paused sites' hash).
    target: String,
    stat: ListStat,
    shield: Shield<PageOf<P>>,
}

struct State<P: Platform> {
    enabled: bool,
    /// By piece id, in the order they are wanted.
    slots: BTreeMap<String, Slot<P>>,
    /// The settings generation the shield last matched.
    seen: u64,
}

thread_local! {
    /// The `State<P>` (one platform per process).
    static STATE: RefCell<Option<Box<dyn Any>>> = const { RefCell::new(None) };
    static WATCH: Cell<bool> = const { Cell::new(false) };
}

fn with<P: Platform, R>(f: impl FnOnce(&mut State<P>) -> R) -> Option<R> {
    STATE.with(|s| s.borrow_mut().as_mut()?.downcast_mut::<State<P>>().map(f))
}

/// The paused sites as lists exempt them: each one with and without
/// `www.`, so a pause on `example.com` covers `www.example.com` (Mac keys
/// drop `www.`).
pub fn paused_hosts(paused: &[String]) -> Vec<String> {
    let mut hosts = Vec::new();
    for h in paused {
        let h = h.trim().to_ascii_lowercase();
        if h.is_empty() {
            continue;
        }
        hosts.push(format!("www.{h}"));
        hosts.push(h);
    }
    hosts
}

/// The pieces the settings want now, by the languages the person reads.
pub fn wanted<P: Platform>(shell: &Shell<P>) -> Vec<Piece> {
    let languages = lists::languages(&P::preferred_languages());
    let s = shell.settings();
    let custom = if s.shield_kind(Kind::Custom.key()) {
        let fetched = if s.shield_custom_url().is_empty() {
            String::new()
        } else {
            std::fs::read_to_string(fetched_file(shell)).unwrap_or_default()
        };
        lists::custom(s.shield_custom_rules(), &fetched)
    } else {
        None
    };
    lists::wanted(|k| s.shield_kind(k.key()), &languages, custom)
}

fn fetched_file<P: Platform>(shell: &Shell<P>) -> PathBuf {
    shell.store().paths().data.join(FETCHED)
}

/// At launch: compile (or load) the lists, fetch your list again if its
/// copy is a day old, and keep watching the settings — a cloud sync or
/// another window may switch it.
pub fn start<P: Platform>(shell: &Shell<P>) {
    let (enabled, generation) = {
        let s = shell.settings();
        (s.shield(), s.generation())
    };
    STATE.with(|s| {
        *s.borrow_mut() = Some(Box::new(State::<P> {
            enabled,
            slots: BTreeMap::new(),
            seen: generation,
        }))
    });
    load(shell);
    fetch(shell, false, |_, _| {});
    if !WATCH.with(|w| w.replace(true)) {
        let weak = shell.downgrade();
        P::Loop::spawn_local(async move {
            loop {
                P::Loop::sleep(Duration::from_secs(2)).await;
                let Some(shell) = weak.upgrade() else { break };
                follow_settings(&shell);
            }
        });
    }
}

/// Off (or on) for the site in front, saying so (the palette's per-site
/// switch; the Mac's is in Settings › Privacy, which has it too).
pub fn toggle_here<P: Platform>(shell: &Shell<P>, site: &str, off: bool) {
    set_paused(shell, site, off);
    shell.toast(&if off {
        format!("Ad blocker off on {site} — reloading")
    } else {
        format!("Ad blocker on for {site} — reloading")
    });
}

/// What is wanted now against what the pages have: lists no longer wanted
/// come off every page; new ones (and failed ones: they try again) are
/// looked up or compiled, one after another. A list already on its way is
/// left to the run that has it.
fn load<P: Platform>(shell: &Shell<P>) {
    let pieces = wanted(shell);
    let hosts = paused_hosts(&shell.settings().shield_paused());
    let pages = live_pages(shell);
    let Some(jobs) = with::<P, _>(|st| {
        st.slots.retain(|id, slot| {
            let keep = pieces.iter().any(|p| &p.id == id);
            if !keep && let Some(list) = slot.shield.list() {
                for page in &pages {
                    page.remove_content_filter(list.id());
                }
            }
            keep
        });
        let mut jobs = Vec::new();
        for piece in &pieces {
            let target = variant_id(&piece.id, hosts.iter().map(String::as_str));
            let slot = st.slots.entry(piece.id.clone()).or_insert_with(|| Slot {
                piece: piece.clone(),
                target: String::new(),
                stat: ListStat {
                    id: piece.id.clone(),
                    title: piece.title.clone(),
                    kind: piece.kind,
                    rules: piece.rules,
                    standing: Standing::Loading,
                    error: None,
                },
                shield: Shield::new(st.enabled, Vec::new()),
            });
            let done = slot.target == target && slot.stat.standing != Standing::Failed;
            if !done {
                slot.target = target.clone();
                slot.stat.standing = Standing::Loading;
                slot.stat.error = None;
                jobs.push((piece.clone(), target));
            }
        }
        jobs
    }) else {
        return;
    };
    if jobs.is_empty() {
        return;
    }
    let engine = shell.engine().clone();
    let weak = shell.downgrade();
    P::Loop::spawn_local(async move {
        for (piece, target) in jobs {
            // Still what that piece wants? A later load may have moved on
            // (and queued the new one itself).
            let current = || {
                with::<P, _>(|st| st.slots.get(&piece.id).is_some_and(|s| s.target == target))
                    .unwrap_or(false)
            };
            if !current() {
                continue;
            }
            let started = std::time::Instant::now();
            // Your own filters are built every time: they are few, and
            // their count is shown.
            let mut cached = None;
            if piece.kind != Kind::Custom {
                cached = engine.load_content_filter(&target).await.ok().flatten();
            }
            let standing = if cached.is_some() {
                Standing::Cached
            } else {
                Standing::Compiled
            };
            let result = match cached {
                Some(f) => Ok((f, piece.rules)),
                None => {
                    let reading = piece.clone();
                    let hosts = hosts.clone();
                    let made = spawn_blocking(move || {
                        let (json, rules) = reading.read()?;
                        Some((
                            List::of(&reading.id, json, hosts.iter().map(String::as_str)),
                            rules,
                        ))
                    })
                    .await
                    .flatten();
                    match made {
                        None if piece.kind == Kind::Custom => {
                            Err("None of these are in a form Copper reads".to_string())
                        }
                        None => Err(format!("Couldn't read {}", piece.title)),
                        Some((list, rules)) => engine
                            .compile_content_filter(&list.id, &list.json)
                            .await
                            .map(|f| (f, rules))
                            .map_err(|e| {
                                let e = e.to_string();
                                if e.is_empty() {
                                    format!("Compiling {} failed", piece.title)
                                } else {
                                    e
                                }
                            }),
                    }
                }
            };
            let Some(shell) = weak.upgrade() else { return };
            if !current() {
                // A paused-sites variant nobody wants any more; the plain
                // list stays stored for next time.
                if result.is_ok() && target != piece.id {
                    let _ = engine.remove_content_filter(&target).await;
                }
                continue;
            }
            let ms = started.elapsed().as_millis() as u64;
            match &result {
                Ok((_, rules)) => {
                    tracing::info!(id = %target, rules, ms, ?standing, "shield list ready")
                }
                Err(e) => tracing::error!(id = %target, error = %e, "shield list"),
            }
            let previous = ready(&shell, &piece.id, standing, result);
            // The store keeps the plain list and one paused-sites variant.
            if let Some(old) = previous.filter(|old| *old != target && *old != piece.id) {
                let _ = engine.remove_content_filter(&old).await;
            }
        }
    });
}

/// A list arrived: the piece's old one comes off every page and this one
/// goes on. Answers the old one's id.
fn ready<P: Platform>(
    shell: &Shell<P>,
    piece: &str,
    standing: Standing,
    result: Result<(<P::Engine as Engine>::Filter, usize), String>,
) -> Option<String> {
    let pages = live_pages(shell);
    with::<P, _>(|st| {
        let slot = st.slots.get_mut(piece)?;
        // A page that closed while it waited has nothing to protect.
        slot.shield
            .forget(|p| !pages.iter().any(|q| p.page_id() == q.page_id()));
        let previous = slot.shield.list().map(|l| l.id().to_string());
        match result {
            Ok((filter, rules)) => {
                if let Some(old) = &previous {
                    for p in &pages {
                        p.remove_content_filter(old);
                    }
                }
                slot.stat.standing = standing;
                slot.stat.rules = rules;
                slot.shield.ready(Ok(filter));
                // Every open page, not only those that asked meanwhile.
                slot.shield.apply(pages.iter());
                previous
            }
            Err(why) => {
                slot.stat.standing = Standing::Failed;
                slot.stat.error = Some(why.clone());
                slot.shield.ready(Err(why));
                None
            }
        }
    })
    .flatten()
}

/// Every tab's live page.
fn live_pages<P: Platform>(shell: &Shell<P>) -> Vec<PageOf<P>> {
    shell
        .pages_map()
        .borrow()
        .values()
        .map(|s| s.page.clone())
        .collect()
}

/// A new page asks for the lists (now, or each when it is ready).
pub fn protect<P: Platform>(_shell: &Shell<P>, page: &PageOf<P>) {
    with::<P, _>(|st| {
        for slot in st.slots.values_mut() {
            slot.shield.protect(page);
        }
    });
}

/// Settings changed elsewhere (Settings › Privacy, Copper Cloud): follow.
fn follow_settings<P: Platform>(shell: &Shell<P>) {
    let (generation, enabled) = {
        let s = shell.settings();
        (s.generation(), s.shield())
    };
    let Some((was_enabled, seen)) = with::<P, _>(|st| (st.enabled, st.seen)) else {
        return;
    };
    if generation == seen {
        return;
    }
    with::<P, _>(|st| st.seen = generation);
    if enabled != was_enabled {
        let pages = live_pages(shell);
        with::<P, _>(|st| {
            st.enabled = enabled;
            for slot in st.slots.values_mut() {
                slot.shield.enabled = enabled;
                slot.shield.apply(pages.iter());
            }
        });
    }
    load(shell);
}

/// Whether the blocker is on (the setting).
pub fn enabled<P: Platform>(shell: &Shell<P>) -> bool {
    shell.settings().shield()
}

/// Switch the blocker on or off everywhere; it takes effect with the next
/// request (Mac: every tab's controller is told).
pub fn set_enabled<P: Platform>(shell: &Shell<P>, on: bool) {
    shell.update_settings(|s| s.set_shield(on));
    follow_settings(shell);
}

/// Whether one kind of list is on (`shield.<kind>`).
pub fn kind_on<P: Platform>(shell: &Shell<P>, kind: Kind) -> bool {
    shell.settings().shield_kind(kind.key())
}

/// One kind of list on or off (Mac `ShieldLists.set`).
pub fn set_kind<P: Platform>(shell: &Shell<P>, kind: Kind, on: bool) {
    shell.update_settings(|s| s.set_shield_kind(kind.key(), on));
    follow_settings(shell);
}

/// Settings' line under a kind (Mac `ShieldListLines.detail`).
pub fn kind_detail<P: Platform>(kind: Kind) -> String {
    lists::detail(kind, &lists::languages(&P::preferred_languages()))
}

/// Whether the blocker is off on `site` (a `hidden.json`-style key).
pub fn paused_on<P: Platform>(shell: &Shell<P>, site: &str) -> bool {
    shell.settings().shield_paused_on(site)
}

/// Off (or back on) for one site; the page in front reloads once the new
/// lists are on it.
pub fn set_paused<P: Platform>(shell: &Shell<P>, site: &str, off: bool) {
    shell.update_settings(|s| s.set_shield_paused(site, off));
    follow_settings(shell);
    reload_when_ready(shell);
}

/// Reload the page in front once the lists being compiled have arrived.
fn reload_when_ready<P: Platform>(shell: &Shell<P>) {
    let weak = shell.downgrade();
    P::Loop::spawn_local(async move {
        for _ in 0..600 {
            if !busy::<P>() {
                break;
            }
            P::Loop::sleep(Duration::from_millis(50)).await;
        }
        if let Some(s) = weak.upgrade() {
            s.reload_active();
        }
    });
}

/// Why something isn't blocked, when a bundled list failed (your own
/// filters say so on their own line).
pub fn trouble<P: Platform>() -> Option<String> {
    with::<P, _>(|st| {
        st.slots
            .values()
            .filter(|s| s.piece.kind != Kind::Custom)
            .find_map(|s| s.stat.error.clone())
    })
    .flatten()
}

/// Try again (Settings › Privacy › Try again): failed lists compile again,
/// your list's address is fetched again.
pub fn retry<P: Platform>(shell: &Shell<P>) {
    load(shell);
    fetch(shell, true, |_, _| {});
}

/// Each wanted list and how it stands (Mac `bench shield stats`).
pub fn stats<P: Platform>() -> Vec<ListStat> {
    with::<P, _>(|st| st.slots.values().map(|s| s.stat.clone()).collect()).unwrap_or_default()
}

/// Your own filters' line in Settings: what they came to.
pub fn custom_detail<P: Platform>(shell: &Shell<P>) -> String {
    let stat = stats::<P>().into_iter().find(|s| s.kind == Kind::Custom);
    match stat {
        _ if !kind_on(shell, Kind::Custom) => "Off".into(),
        None => "Rules, or a list's address — fetched again once a day".into(),
        Some(s) => match (s.standing, s.error) {
            (_, Some(e)) => e,
            (Standing::Loading, _) => "Loading…".into(),
            _ => format!("{} rules on every page", lists::thousands(s.rules)),
        },
    }
}

/// Save your own filters and your list's address (Mac `ShieldListLines.save`).
/// Answers the note for the line when some lines were skipped; `done` hears
/// what fetching the address came to (`None`: fine, or nothing to fetch).
pub fn save_custom<P: Platform>(
    shell: &Shell<P>,
    rules: &str,
    url: &str,
    done: impl FnOnce(&Shell<P>, Option<String>) + 'static,
) -> Option<String> {
    let url = url.trim().to_string();
    shell.update_settings(|s| {
        s.set(copper_core::settings::keys::SHIELD_CUSTOM_RULES, rules);
        s.set(copper_core::settings::keys::SHIELD_CUSTOM_URL, url.as_str());
    });
    let skipped = lists::convert(rules).skipped;
    if url.is_empty() {
        let _ = std::fs::remove_file(fetched_file(shell));
    }
    follow_settings(shell);
    if !url.is_empty() {
        fetch(shell, true, done);
    }
    (skipped > 0).then(|| {
        format!(
            "{skipped} line{} skipped: Copper reads ||host^, hosts and ##selector",
            if skipped == 1 { "" } else { "s" }
        )
    })
}

/// Your list's address, fetched again: when it is set (`force`), and at
/// launch once a day. `done` hears the trouble, if any.
pub fn fetch<P: Platform>(
    shell: &Shell<P>,
    force: bool,
    done: impl FnOnce(&Shell<P>, Option<String>) + 'static,
) {
    let address = shell.settings().shield_custom_url().to_string();
    let ok = url::Url::parse(&address).is_ok_and(|u| matches!(u.scheme(), "https" | "http"));
    if !ok {
        let why = (!address.is_empty()).then(|| "Not a web address".to_string());
        done(shell, why);
        return;
    }
    let file = fetched_file(shell);
    let age = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok());
    if !force && age.is_some_and(|a| a.as_secs() <= 86_400) {
        done(shell, None);
        return;
    }
    let weak = shell.downgrade();
    P::Loop::spawn_local(async move {
        let got = spawn_blocking(move || download(&address))
            .await
            .unwrap_or_else(|| Err("The list didn't download".into()));
        let trouble = match got {
            Ok(text) => std::fs::write(&file, text).err().map(|e| e.to_string()),
            Err(e) => Some(e),
        };
        let Some(shell) = weak.upgrade() else { return };
        if trouble.is_none() {
            load(&shell);
        }
        done(&shell, trouble);
    });
}

/// One GET, on a thread of its own.
fn download(address: &str) -> Result<String, String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let client = reqwest::Client::builder()
            .user_agent(copper_core::version::user_agent())
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(address)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err("The list didn't download".into());
        }
        let body = resp.bytes().await.map_err(|e| e.to_string())?;
        if body.len() > MAX_FETCH {
            return Err("The list is over 20 MB".into());
        }
        String::from_utf8(body.to_vec()).map_err(|_| "The list isn't text".into())
    })
}

/// The ids of the lists on pages right now, once at least one is (tests).
pub fn current_list<P: Platform>() -> Option<String> {
    let ids: Vec<String> = with::<P, _>(|st| {
        st.slots
            .values()
            .filter_map(|s| s.shield.list().map(|l| l.id().to_string()))
            .collect()
    })
    .unwrap_or_default();
    (!ids.is_empty()).then(|| ids.join(" "))
}

/// Whether a list is being compiled (tests).
pub fn busy<P: Platform>() -> bool {
    with::<P, _>(|st| {
        st.slots
            .values()
            .any(|s| s.stat.standing == Standing::Loading)
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_cover_www() {
        assert!(paused_hosts(&[]).is_empty());
        assert_eq!(
            paused_hosts(&["Example.com".into(), " ".into()]),
            ["www.example.com", "example.com"]
        );
        let id = variant_id(
            "shield-ads-1",
            paused_hosts(&["example.com".into()])
                .iter()
                .map(String::as_str),
        );
        let l = List::of(
            "shield-ads-1",
            "[]".into(),
            paused_hosts(&["example.com".into()])
                .iter()
                .map(String::as_str),
        );
        assert_eq!(l.id, id);
        let v: serde_json::Value = serde_json::from_str(&l.json).unwrap();
        let last = v.as_array().unwrap().last().unwrap();
        assert_eq!(
            last["trigger"]["if-domain"],
            serde_json::json!(["example.com", "www.example.com"])
        );
        assert_eq!(last["action"]["type"], "ignore-previous-rules");
    }
}
