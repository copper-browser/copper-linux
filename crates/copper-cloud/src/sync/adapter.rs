//! Reading this browser's state into Cloud documents and writing merged ones
//! back — through the objects the rest of the app edits, never behind their
//! backs into their files (Mac: `CloudApply.swift`).
//!
//! The engine calls these from its tokio tasks. Implementations must be
//! thread-safe and quick; a GTK app marshals each call onto its main loop
//! (e.g. `glib::MainContext::invoke` + a oneshot channel) and waits for the
//! answer. Everything is in `copper_core` types so the same adapter can back
//! the GTK app, the MCP server and tests ([`MemoryBrowser`]).

use crate::error::Failure;
use copper_core::bookmarks::Bookmark;
use copper_core::cloud::{CloudFolder, OpenTab};
use copper_core::session::Space;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// A pinned or Saved tab as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LiveKept {
    /// Stable for this run (the tab's own id), so a tab that navigates keeps
    /// its sync key.
    pub tab_id: String,
    /// The sync key the tab carries from an earlier run — kept on the tab
    /// itself, in the session ([`BrowserState::keep_keys`]) — so a kept tab
    /// that was restored somewhere else than where it was kept (a redirect
    /// at launch, browsing before the quit) is still the same entry.
    pub key: Option<String>,
    /// The space's id (uppercase UUID).
    pub space: String,
    pub pinned: bool,
    /// `http(s)` only; the pending address if the tab is asleep.
    pub url: String,
    pub title: String,
    /// The pin's letter, as the column draws it.
    pub pin: Option<String>,
    /// The folder it is filed in (`groups.json` id), if any.
    pub group: Option<String>,
    /// A pin: the address it was pinned at, if the browser kept it
    /// (`copper_core::browser::PINNED_AT`); `None` for a pin from an older
    /// session, and for a Saved tab.
    pub home: Option<String>,
}

/// A place as history keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalVisit {
    pub url: String,
    /// `copper_core::address::history_key`.
    pub key: String,
    pub title: String,
    pub count: u32,
    /// The last visit, Unix seconds.
    pub last: f64,
}

/// The browser did not answer: its window is frozen, or closing. Nothing is
/// known then, which is not the same as nothing being there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoAnswer;

/// What a read of the browser gives.
pub type Answer<T> = Result<T, NoAnswer>;

/// [`Failure::code`] of a [`NoAnswer`].
pub(crate) const NO_ANSWER: &str = "no_answer";

impl From<NoAnswer> for Failure {
    fn from(_: NoAnswer) -> Self {
        Failure::new(0, NO_ANSWER, "Copper's window isn't answering — will retry")
    }
}

/// The browser, as the sync engine sees it. Writes run in the order they
/// were asked for, before any later read is answered: a read answered after
/// a write means the write was made.
pub trait BrowserState: Send + Sync {
    // spaces

    /// Every space, in the column's order.
    fn spaces(&self) -> Answer<Vec<Space>>;
    /// The pinned and Saved `http(s)` tabs of every space, in row order (not
    /// private, not blank, not the agent's own tabs).
    fn kept_tabs(&self) -> Answer<Vec<LiveKept>>;
    /// Make the spaces these: added, edited, ordered (Mac:
    /// `Spaces.cloudAdopt`). Spaces not listed are not removed here.
    fn adopt_spaces(&self, spaces: &[Space]);
    /// A space made here and never synced is the same as a server one with the
    /// same name: it takes that id, its tabs and all.
    fn rekey_space(&self, old: &str, new: &str);
    /// Close a kept tab the document no longer has.
    fn close_kept(&self, tab_id: &str);
    /// Open a kept tab, asleep, in `space`: pinned with `pin` as its letter,
    /// or Saved when `pin` is `None`. Returns the new tab's id.
    fn open_kept(&self, url: &str, title: &str, pin: Option<&str>, space: &str) -> Option<String>;
    /// Remove a space the document no longer has, moving its Today tabs to a
    /// neighbour. Never called for the last space.
    fn remove_space(&self, id: &str);
    /// Keep each tab's sync key on the tab (`(tab id, key)`), where it lasts
    /// across launches (the app: the tab's `session.json` entry), and hand it
    /// back as [`LiveKept::key`]. Not a change to push.
    fn keep_keys(&self, keys: &[(String, String)]);
    /// Keep each pin's canonical address (`(tab id, url)`) as where it was
    /// pinned (`copper_core::browser::PINNED_AT`), handed back as
    /// [`LiveKept::home`]. Doesn't re-pin or move it; not a change to push.
    fn keep_homes(&self, homes: &[(String, String)]);
    /// The folders kept tabs are filed in, in order (`groups.json`); `None`
    /// for a browser that keeps none, which then sends no `groups`.
    fn groups(&self) -> Answer<Option<Vec<CloudFolder>>> {
        Ok(None)
    }
    /// Make the folders these: added or edited by id, `removed` ones (sent
    /// before, gone from the document) taken away — their tabs stay,
    /// unfiled. Whether a folder is open stays this device's own.
    fn adopt_groups(&self, _folders: &[CloudFolder], _removed: &[String]) {}
    /// File a kept tab in a folder (`None`: in none).
    fn file_kept(&self, _tab_id: &str, _group: Option<&str>) {}

    // settings

    /// The cloud settings values (`copper_core::settings::Settings::cloud_values`).
    fn settings(&self) -> Answer<BTreeMap<String, String>>;
    /// Apply filtered cloud settings values.
    fn apply_settings(&self, values: &BTreeMap<String, String>);

    // bookmarks

    /// The whole bookmarks tree.
    fn bookmarks(&self) -> Answer<Vec<Bookmark>>;
    /// Replace the whole tree, ids kept, in one write.
    fn replace_bookmarks(&self, roots: &[Bookmark]);

    // open tabs

    /// Every window's ordinary tabs and the parked rows' — not pins, not
    /// private, not blank — at most 500.
    fn open_tabs(&self) -> Answer<Vec<OpenTab>>;

    // history

    /// Every place in history.
    fn visits(&self) -> Answer<Vec<LocalVisit>>;
    /// A visit from another device (Mac: `History.take`).
    fn take_visit(&self, url: &str, title: &str, count: u32, last: f64);
    /// A batch of `take_visit` is over (save once).
    fn settle_history(&self) {}
}

/// An in-memory browser: for tests, and as the reference for what each
/// method means.
#[derive(Debug, Default)]
pub struct MemoryBrowser {
    pub state: Mutex<MemoryState>,
}

/// What a [`MemoryBrowser`] holds.
#[derive(Debug, Default, Clone)]
pub struct MemoryState {
    pub spaces: Vec<Space>,
    pub kept: Vec<LiveKept>,
    pub settings: BTreeMap<String, String>,
    pub bookmarks: Vec<Bookmark>,
    pub open: Vec<OpenTab>,
    pub visits: Vec<LocalVisit>,
    /// `None`: a browser without folders.
    pub groups: Option<Vec<CloudFolder>>,
    pub next_id: u64,
    /// How many more reads are answered (`None`: all of them).
    pub answers: Option<u32>,
}

impl MemoryBrowser {
    pub fn new(state: MemoryState) -> Self {
        MemoryBrowser {
            state: Mutex::new(state),
        }
    }

    /// A copy of what it holds now.
    pub fn snapshot(&self) -> MemoryState {
        self.lock().clone()
    }

    /// Change what it holds.
    pub fn edit(&self, f: impl FnOnce(&mut MemoryState)) {
        f(&mut self.lock());
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemoryState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn read<T>(&self, f: impl FnOnce(&MemoryState) -> T) -> Answer<T> {
        let mut s = self.lock();
        if let Some(left) = &mut s.answers {
            *left = left.checked_sub(1).ok_or(NoAnswer)?;
        }
        Ok(f(&s))
    }
}

impl BrowserState for MemoryBrowser {
    fn spaces(&self) -> Answer<Vec<Space>> {
        self.read(|s| s.spaces.clone())
    }

    fn kept_tabs(&self) -> Answer<Vec<LiveKept>> {
        self.read(|s| s.kept.clone())
    }

    fn adopt_spaces(&self, spaces: &[Space]) {
        let mut s = self.lock();
        let mut out: Vec<Space> = spaces.to_vec();
        // Spaces not in the document stay, after the others.
        for old in &s.spaces {
            if !out.iter().any(|n| n.id.eq_ignore_ascii_case(&old.id)) {
                out.push(old.clone());
            }
        }
        s.spaces = out;
    }

    fn rekey_space(&self, old: &str, new: &str) {
        let mut s = self.lock();
        for space in &mut s.spaces {
            if space.id.eq_ignore_ascii_case(old) {
                space.id = new.to_string();
            }
        }
        for tab in &mut s.kept {
            if tab.space.eq_ignore_ascii_case(old) {
                tab.space = new.to_string();
            }
        }
    }

    fn close_kept(&self, tab_id: &str) {
        self.lock().kept.retain(|t| t.tab_id != tab_id);
    }

    fn open_kept(&self, url: &str, title: &str, pin: Option<&str>, space: &str) -> Option<String> {
        let mut s = self.lock();
        s.next_id += 1;
        let id = format!("cloud-{}", s.next_id);
        s.kept.push(LiveKept {
            tab_id: id.clone(),
            key: None,
            space: space.to_string(),
            pinned: pin.is_some(),
            url: url.to_string(),
            title: title.to_string(),
            pin: pin.map(str::to_string),
            group: None,
            home: pin.is_some().then(|| url.to_string()),
        });
        Some(id)
    }

    fn remove_space(&self, id: &str) {
        let mut s = self.lock();
        s.spaces.retain(|x| !x.id.eq_ignore_ascii_case(id));
        s.kept.retain(|t| !t.space.eq_ignore_ascii_case(id));
    }

    fn keep_keys(&self, keys: &[(String, String)]) {
        let mut s = self.lock();
        for (tab, key) in keys {
            if let Some(t) = s.kept.iter_mut().find(|t| &t.tab_id == tab) {
                t.key = Some(key.clone());
            }
        }
    }

    fn keep_homes(&self, homes: &[(String, String)]) {
        let mut s = self.lock();
        for (tab, url) in homes {
            if let Some(t) = s.kept.iter_mut().find(|t| &t.tab_id == tab && t.pinned) {
                t.home = Some(url.clone());
            }
        }
    }

    fn groups(&self) -> Answer<Option<Vec<CloudFolder>>> {
        self.read(|s| s.groups.clone())
    }

    fn adopt_groups(&self, folders: &[CloudFolder], removed: &[String]) {
        let mut s = self.lock();
        let gone = |id: &str| removed.iter().any(|r| r.eq_ignore_ascii_case(id));
        let mut out = folders.to_vec();
        for old in s.groups.iter().flatten() {
            if !gone(&old.id) && !out.iter().any(|f| f.id.eq_ignore_ascii_case(&old.id)) {
                out.push(old.clone());
            }
        }
        for t in &mut s.kept {
            if t.group.as_deref().is_some_and(gone) {
                t.group = None;
            }
        }
        s.groups = Some(out);
    }

    fn file_kept(&self, tab_id: &str, group: Option<&str>) {
        if let Some(t) = self.lock().kept.iter_mut().find(|t| t.tab_id == tab_id) {
            t.group = group.map(str::to_string);
        }
    }

    fn settings(&self) -> Answer<BTreeMap<String, String>> {
        self.read(|s| copper_core::settings::filter_cloud_values(&s.settings))
    }

    fn apply_settings(&self, values: &BTreeMap<String, String>) {
        let mut s = self.lock();
        for (k, v) in copper_core::settings::filter_cloud_values(values) {
            s.settings.insert(k, v);
        }
    }

    fn bookmarks(&self) -> Answer<Vec<Bookmark>> {
        self.read(|s| s.bookmarks.clone())
    }

    fn replace_bookmarks(&self, roots: &[Bookmark]) {
        self.lock().bookmarks = roots.to_vec();
    }

    fn open_tabs(&self) -> Answer<Vec<OpenTab>> {
        self.read(|s| s.open.iter().take(500).cloned().collect())
    }

    fn visits(&self) -> Answer<Vec<LocalVisit>> {
        self.read(|s| s.visits.clone())
    }

    fn take_visit(&self, url: &str, title: &str, count: u32, last: f64) {
        let Ok(parsed) = url::Url::parse(url) else {
            return;
        };
        let key = copper_core::address::history_key(&parsed);
        let mut s = self.lock();
        if let Some(v) = s.visits.iter_mut().find(|v| v.key == key) {
            v.count = count.max(v.count);
            if last >= v.last {
                v.last = last;
                v.url = url.to_string();
                if !title.is_empty() {
                    v.title = title.to_string();
                }
            }
        } else {
            s.visits.push(LocalVisit {
                url: url.to_string(),
                key,
                title: title.to_string(),
                count,
                last,
            });
        }
    }
}
