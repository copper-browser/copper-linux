//! Recently Cleaned (Mac: `Fork/Cleaned.swift`, copper-browser/Copper#210):
//! what the Today sweep ([`crate::archive`]), Clean Up (Ctrl+Alt+K) and
//! Clear ([`crate::clear`]) took out of a space, kept a week and at most
//! 100 a space, so any of it comes back with a click.
//!
//! Only what a row needs to come back: its address, title, space and when.
//! One file, `cleaned.json`, the Mac's shape; private tabs never reach it.
//! The closes themselves still go the ordinary way, so Reopen Closed Tab
//! knows the last few as it always did.

use crate::main_loop::MainLoop;
use crate::{Platform, Shell};
use copper_core::date::SwiftDate;
use copper_core::{DataFile, TabId, UnixTime};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// A week, then an entry goes (`Cleaned.keep`).
pub const KEEP: f64 = 7.0 * 24.0 * 3600.0;
/// The newest this many a space are kept (`Cleaned.most`).
pub const MOST: usize = 100;
/// Clean Up's window while "Archive Today after" is Never (Ardia's 12 hours).
pub const CLEAN_UP_HOURS: f64 = 12.0;

/// One closed row (`CleanedEntry`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CleanedEntry {
    /// UUID, uppercase.
    pub id: String,
    pub url: String,
    pub title: String,
    /// The space it was cleaned out of.
    pub space: String,
    pub when: SwiftDate,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl CleanedEntry {
    pub fn new(url: &str, title: &str, space: &str, when: SwiftDate) -> CleanedEntry {
        CleanedEntry {
            id: copper_core::ids::new_uuid(),
            url: url.to_string(),
            title: title.to_string(),
            space: space.to_string(),
            when,
            extra: Map::new(),
        }
    }

    /// Its title, or its address made readable.
    pub fn label(&self) -> String {
        if self.title.is_empty() {
            copper_core::address::pretty_str(&self.url)
        } else {
            self.title.clone()
        }
    }

    fn fresh(&self, now: f64) -> bool {
        now - self.when.unix() < KEEP
    }
}

/// `cleaned.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CleanedFile {
    #[serde(default)]
    pub entries: Vec<CleanedEntry>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl copper_core::store::FileModel for CleanedFile {
    const FILE: DataFile = DataFile::Cleaned;
}

/// The rules, pure (`Cleaned.pruned`): nothing older than a week; one entry
/// a page per space (the newest); the newest [`MOST`] a space. Oldest first.
pub fn pruned(entries: Vec<CleanedEntry>, now: f64) -> Vec<CleanedEntry> {
    let mut newest = entries;
    // Stable: of two at the same moment, the later one added counts as newer.
    newest.reverse();
    newest.sort_by(|a, b| b.when.0.total_cmp(&a.when.0));
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut count: HashMap<String, usize> = HashMap::new();
    let mut kept = Vec::new();
    for e in newest {
        if !e.fresh(now) || !seen.insert((e.space.clone(), e.url.clone())) {
            continue;
        }
        let n = count.entry(e.space.clone()).or_default();
        if *n >= MOST {
            continue;
        }
        *n += 1;
        kept.push(e);
    }
    kept.reverse();
    kept
}

/// A space's entries, newest first, past-their-week ones left out
/// (`Cleaned.list`).
pub fn list(all: &[CleanedEntry], space: &str, now: f64) -> Vec<CleanedEntry> {
    all.iter()
        .rev()
        .filter(|e| e.space == space && e.fresh(now))
        .cloned()
        .collect()
}

/// What a sweep keeps of the rows it closes: those with an address, never a
/// private one. `(url, title, private)` each.
pub fn entries_for(
    rows: &[(String, String, bool)],
    space: &str,
    when: SwiftDate,
) -> Vec<CleanedEntry> {
    rows.iter()
        .filter(|(url, _, private)| !*private && !crate::clear::is_blank(url))
        .map(|(url, title, _)| CleanedEntry::new(url, title, space, when))
        .collect()
}

/// Clean Up's announcement (`Cleaned.cleanUp`).
pub fn clean_up_words(n: usize) -> String {
    if n == 0 {
        "Nothing to clean up".to_string()
    } else {
        format!(
            "Cleaned up {n} tab{} into Recently Cleaned",
            if n == 1 { "" } else { "s" }
        )
    }
}

thread_local! {
    /// `cleaned.json` as read once (one profile per process).
    static ALL: RefCell<Option<Vec<CleanedEntry>>> = const { RefCell::new(None) };
}

impl<P: Platform> Shell<P> {
    fn cleaned_all(&self) -> Vec<CleanedEntry> {
        if let Some(all) = ALL.with(|a| a.borrow().clone()) {
            return all;
        }
        let saved = self
            .store()
            .load::<CleanedFile>()
            .map(|l| l.value.entries)
            .unwrap_or_default();
        let all = pruned(saved, UnixTime::now().0);
        ALL.with(|a| *a.borrow_mut() = Some(all.clone()));
        all
    }

    fn cleaned_set(&self, all: Vec<CleanedEntry>) {
        ALL.with(|a| *a.borrow_mut() = Some(all.clone()));
        if let Err(e) = self.store().save(&CleanedFile {
            entries: all,
            extra: Map::new(),
        }) {
            tracing::warn!(error = %e, "could not write cleaned.json");
        }
    }

    /// The space's Recently Cleaned, newest first.
    pub fn cleaned(&self, space: &str) -> Vec<CleanedEntry> {
        list(&self.cleaned_all(), space, UnixTime::now().0)
    }

    /// The space on screen's Recently Cleaned, newest first.
    pub fn cleaned_here(&self) -> Vec<CleanedEntry> {
        let space = self.browser().current_space_id().to_string();
        self.cleaned(&space)
    }

    /// Rows about to be closed, kept as entries of `space`. Answers the ids
    /// it made, so Clear's Undo can take them back out.
    pub fn add_cleaned(&self, tabs: &[TabId], space: &str) -> Vec<String> {
        let rows: Vec<(String, String, bool)> = {
            let b = self.browser();
            tabs.iter()
                .filter_map(|id| b.tab(id))
                .map(|t| (t.url.clone(), t.title.clone(), t.private))
                .collect()
        };
        let made = entries_for(&rows, space, SwiftDate::now());
        if made.is_empty() {
            return Vec::new();
        }
        let ids = made.iter().map(|e| e.id.clone()).collect();
        let mut all = self.cleaned_all();
        all.extend(made);
        self.cleaned_set(pruned(all, UnixTime::now().0));
        ids
    }

    /// Take entries out (Clear's Undo, and those restored).
    pub fn drop_cleaned(&self, ids: &[String]) {
        let mut all = self.cleaned_all();
        let before = all.len();
        all.retain(|e| !ids.contains(&e.id));
        if all.len() != before {
            self.cleaned_set(all);
        }
    }

    /// Back as Today rows at the top of Today, newest first, asleep until
    /// looked at, in their own space (switched to first) if it is still
    /// there, else in the one on screen. `select` goes to the first.
    pub fn restore_cleaned(&self, entries: &[CleanedEntry], select: bool) -> Vec<TabId> {
        let Some(first) = entries.first() else {
            return Vec::new();
        };
        let space = first.space.clone();
        if self.browser().current_space_id() != space && self.browser().space(&space).is_some() {
            self.switch_space(&space);
        }
        let back: Vec<&CleanedEntry> = entries.iter().filter(|e| e.space == space).collect();
        let made = self.with_browser(|b| {
            let here = b.current_space_id().to_string();
            let top = b.row(&here).iter().filter(|t| t.saved).count();
            let made: Vec<TabId> = back
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    b.open_tab(
                        &e.url,
                        copper_core::browser::OpenOptions {
                            title: e.title.clone(),
                            space: Some(here.clone()),
                            index: Some(top + i),
                            ..Default::default()
                        },
                    )
                })
                .collect();
            for (i, id) in made.iter().enumerate() {
                if !(select && i == 0) {
                    b.set_sleeping(id, true);
                }
            }
            if select && let Some(id) = made.first() {
                b.select(id);
            }
            made
        });
        let ids: Vec<String> = back.iter().map(|e| e.id.clone()).collect();
        self.drop_cleaned(&ids);
        made
    }

    /// Ctrl+Alt+K, Clean Up (Ardia's key): the Today sweep now, against the
    /// archive window, or 12 hours while that is Never. Announces how many
    /// went.
    pub fn clean_up(&self) {
        let hours = self
            .settings()
            .archive_after()
            .hours()
            .unwrap_or(CLEAN_UP_HOURS);
        let weak = self.downgrade();
        P::Loop::spawn_local(async move {
            let n = crate::shell::sweep_today(&weak, hours).await;
            if let Some(s) = weak.upgrade() {
                s.toast(&clean_up_words(n));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    //! Mac `ArdiaTabsTests` › Recently Cleaned, case for case.
    use super::*;

    const NOW: f64 = 1_800_000_000.0;
    const HOME: &str = "HOME";
    const WORK: &str = "WORK";

    fn entry(path: &str, hours_ago: f64, space: &str) -> CleanedEntry {
        CleanedEntry::new(
            &format!("https://example.com/{path}"),
            path,
            space,
            SwiftDate::from_unix(NOW - hours_ago * 3600.0),
        )
    }

    fn titles(v: &[CleanedEntry]) -> Vec<&str> {
        v.iter().map(|e| e.title.as_str()).collect()
    }

    #[test]
    fn a_week_then_it_goes_oldest_first() {
        let kept = pruned(
            vec![
                entry("new", 1.0, HOME),
                entry("old", 24.0 * 7.0 + 1.0, HOME),
                entry("mid", 24.0 * 6.0, HOME),
            ],
            NOW,
        );
        assert_eq!(titles(&kept), ["mid", "new"]);
    }

    #[test]
    fn one_entry_a_page_a_space_the_newest() {
        let kept = pruned(
            vec![
                entry("a", 5.0, HOME),
                entry("a", 1.0, HOME),
                entry("a", 3.0, WORK),
            ],
            NOW,
        );
        assert_eq!(kept.len(), 2);
        let home = kept.iter().find(|e| e.space == HOME).unwrap();
        assert_eq!(home.when, SwiftDate::from_unix(NOW - 3600.0));
    }

    #[test]
    fn at_most_100_a_space_another_keeps_its_own() {
        let mut many: Vec<CleanedEntry> = (0..130)
            .map(|i| entry(&format!("p{i}"), f64::from(i) / 10.0, HOME))
            .collect();
        many.push(entry("w", 50.0, WORK));
        let kept = pruned(many, NOW);
        assert_eq!(kept.iter().filter(|e| e.space == HOME).count(), MOST);
        assert!(kept.iter().any(|e| e.title == "p0"));
        assert!(!kept.iter().any(|e| e.title == "p100"));
        assert!(kept.iter().any(|e| e.space == WORK));
    }

    #[test]
    fn a_private_tab_never_goes_in_and_drop_takes_entries_out() {
        let rows = [
            (
                "https://example.com/open".to_string(),
                "Open".to_string(),
                false,
            ),
            (
                "https://example.com/shy".to_string(),
                "Shy".to_string(),
                true,
            ),
            (String::new(), "Blank".to_string(), false),
        ];
        let made = entries_for(&rows, HOME, SwiftDate::from_unix(NOW));
        assert_eq!(titles(&made), ["Open"]);
        let ids: Vec<String> = made.iter().map(|e| e.id.clone()).collect();
        let mut all = pruned(made, NOW);
        assert_eq!(titles(&list(&all, HOME, NOW)), ["Open"]);
        all.retain(|e| !ids.contains(&e.id));
        assert!(list(&all, HOME, NOW).is_empty());
    }

    #[test]
    fn a_list_is_newest_first_and_one_space() {
        let all = pruned(
            vec![
                entry("b", 2.0, HOME),
                entry("a", 3.0, HOME),
                entry("w", 1.0, WORK),
                entry("c", 1.0, HOME),
            ],
            NOW,
        );
        assert_eq!(titles(&list(&all, HOME, NOW)), ["c", "b", "a"]);
        // A list left open past a week drops the stale one.
        assert_eq!(
            titles(&list(&all, HOME, NOW + KEEP - 2.5 * 3600.0)),
            ["c", "b"]
        );
    }

    #[test]
    fn reads_and_writes_the_macs_file() {
        let mac = r#"{"entries":[{"id":"6F9619FF-8B86-D011-B42D-00C04FC964FF","url":"https:\/\/example.com\/a","title":"","space":"0E2E5C55-8B86-D011-B42D-00C04FC964FF","when":786000000.5}]}"#;
        let file: CleanedFile = serde_json::from_str(mac).unwrap();
        let e = &file.entries[0];
        assert_eq!(e.label(), "example.com/a");
        assert_eq!(e.when, SwiftDate(786_000_000.5));
        let back: CleanedFile =
            serde_json::from_str(&serde_json::to_string(&file).unwrap()).unwrap();
        assert_eq!(back, file);
    }

    #[test]
    fn words() {
        assert_eq!(clean_up_words(0), "Nothing to clean up");
        assert_eq!(clean_up_words(1), "Cleaned up 1 tab into Recently Cleaned");
        assert_eq!(clean_up_words(3), "Cleaned up 3 tabs into Recently Cleaned");
    }
}
