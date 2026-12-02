//! A share's folder in the sidebar, as records and back, and one cycle's
//! merge (Mac: `SharedFolders.local`, `apply`, `cycle`). Works on the
//! window's tabs ([`Browser`]) and `groups.json`'s folders, so it runs the
//! same in the shell ([`super::engine`]) and in a test with two of each.

use super::crypto::{self, SyncKeys};
use super::replica::{self, SyncFile, SyncOp};
use super::{Binding, Change, Health, Pulled, SharedLink, name_record};
use crate::folders::{MARK, below};
use copper_core::TabId;
use copper_core::browser::{Browser, Closing, OpenOptions};
use copper_core::groups::TabGroup;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

/// The tabs and folders a cycle reads and changes.
pub struct Sidebar<'a> {
    pub browser: &'a mut Browser,
    pub groups: &'a mut Vec<TabGroup>,
}

/// Per share, which link each tab here is, for this run; none before the
/// first look.
pub type TabKeys = Option<HashMap<TabId, String>>;

/// A folder's name below its parent's (`Folders.leaf`).
pub fn leaf(name: &str) -> &str {
    name.rsplit(MARK).next().unwrap_or(name)
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn group<'g>(groups: &'g [TabGroup], id: &str) -> Option<&'g TabGroup> {
    groups.iter().find(|g| same(&g.id, id))
}

/// The folder and the folders inside it, by lower-case id → path below it.
fn family(groups: &[TabGroup], top: &TabGroup) -> HashMap<String, String> {
    // shortcut: a nested folder is matched by name, as the Mac does; key subfolders by id if two spaces' folders share a nested name.
    groups
        .iter()
        .filter(|g| same(&g.id, &top.id) || below(&g.name, &top.name))
        .map(|g| {
            let path = if same(&g.id, &top.id) {
                String::new()
            } else {
                g.name[top.name.len() + MARK.len()..].to_string()
            };
            (g.id.to_lowercase(), path)
        })
        .collect()
}

fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_lowercase)
}

fn is_web(url: &str) -> bool {
    url.starts_with("http")
}

/// This side's folder: a record per link and the name, and which tab each
/// link is (`SharedFolders.local`). A tab keeps its link across a run; on
/// the first look it finds it by address, then by site in the same
/// subfolder. A link keeps the address and name it was shared with.
pub fn local(
    b: &Binding,
    top: &TabGroup,
    browser: &Browser,
    groups: &[TabGroup],
    tab_keys: &mut TabKeys,
) -> (BTreeMap<String, String>, HashMap<String, TabId>) {
    let paths = family(groups, top);
    let candidates: Vec<(TabId, String, String, String)> = browser
        .rows()
        .iter()
        .flat_map(|row| row.tabs.iter())
        .filter_map(|id| browser.tab(id))
        .filter(|t| t.pin.is_none() && !t.private && is_web(&t.url))
        .filter_map(|t| {
            let f = paths.get(&t.group.as_deref()?.to_lowercase())?;
            Some((t.id.clone(), t.url.clone(), f.clone(), t.title.clone()))
        })
        .collect();
    let shared: BTreeMap<&String, SharedLink> = b
        .base
        .iter()
        .filter(|(k, _)| k.starts_with("ln:"))
        .filter_map(|(k, v)| Some((k, replica::decode::<SharedLink>(v)?)))
        .collect();
    let first_look = tab_keys.is_none();
    let known = tab_keys.take().unwrap_or_default();
    let mut used = BTreeSet::new();
    let mut key_for: HashMap<TabId, String> = HashMap::new();
    for (id, ..) in &candidates {
        if let Some(key) = known.get(id).filter(|k| !used.contains(*k)) {
            key_for.insert(id.clone(), key.clone());
            used.insert(key.clone());
        }
    }
    // By site only on the first look: later, a link closed and another added
    // on the same site at once would otherwise swap identities.
    for exact in if first_look {
        &[true, false][..]
    } else {
        &[true][..]
    } {
        for (id, url, f, _) in &candidates {
            if key_for.contains_key(id) {
                continue;
            }
            let found = shared.iter().find(|(key, link)| {
                !used.contains(**key)
                    && if *exact {
                        link.u == *url
                    } else {
                        link.f == *f && host(&link.u) == host(url)
                    }
            });
            if let Some((key, _)) = found {
                key_for.insert(id.clone(), (*key).clone());
                used.insert((*key).clone());
            }
        }
    }
    let mut next = shared.values().map(|l| l.i).fold(0.0, f64::max);
    let mut records = BTreeMap::from([("name".to_string(), name_record(leaf(&top.name)))]);
    let mut tabs = HashMap::new();
    for (id, url, f, title) in &candidates {
        let key = key_for
            .entry(id.clone())
            .or_insert_with(|| format!("ln:{}", &crypto::fresh_name()[..16]))
            .clone();
        tabs.insert(key.clone(), id.clone());
        let link = match shared.get(&key) {
            Some(was) => SharedLink::new(&was.u, &was.t, f, was.i),
            None => {
                next += 1.0;
                let title = if title.is_empty() {
                    host(url).unwrap_or_else(|| url.clone())
                } else {
                    title.clone()
                };
                SharedLink::new(url, &title, f, next)
            }
        };
        records.insert(key, replica::encode(&link));
    }
    *tab_keys = Some(key_for);
    (records, tabs)
}

/// The space a share's new links open in: its first tab's, its folder's,
/// or the one on screen.
fn space_here(side: &Sidebar, group_id: &str) -> String {
    let b = &*side.browser;
    let first = b
        .rows()
        .iter()
        .flat_map(|r| r.tabs.iter())
        .filter_map(|id| b.tab(id))
        .find(|t| t.group.as_deref().is_some_and(|g| same(g, group_id)));
    if let Some(t) = first {
        return t.space.clone();
    }
    group(side.groups, group_id)
        .and_then(|g| g.space.clone())
        .filter(|s| b.space(s).is_some())
        .unwrap_or_else(|| b.current_space_id().to_string())
}

/// The subfolder at `path` below `top`, made if it isn't there.
fn folder(side: &mut Sidebar, path: &str, top_id: &str) -> Option<String> {
    let mut parent = group(side.groups, top_id)?.clone();
    for part in path.split(MARK).filter(|p| !p.is_empty()) {
        let name = format!("{}{MARK}{part}", parent.name);
        parent = match side.groups.iter().find(|g| g.name == name) {
            Some(g) => g.clone(),
            None => {
                let mut made = TabGroup::new(name, parent.hue);
                made.space = parent.space.clone();
                side.groups.push(made.clone());
                made
            }
        };
    }
    Some(parent.id)
}

/// Filed, and moved beside the rest of its folder in its row.
fn place(side: &mut Sidebar, tab: &TabId, group_id: &str, top_id: &str) {
    side.browser.set_group(tab, Some(group_id));
    let Some(top) = group(side.groups, top_id) else {
        return;
    };
    let kin = family(side.groups, top);
    let Some(space) = side.browser.tab(tab).map(|t| t.space.clone()) else {
        return;
    };
    let row: Vec<(TabId, Option<String>)> = side
        .browser
        .row(&space)
        .iter()
        .map(|t| (t.id.clone(), t.group.clone()))
        .collect();
    let Some(here) = row.iter().position(|(id, _)| id == tab) else {
        return;
    };
    let last = |hit: &dyn Fn(&str) -> bool| {
        row.iter()
            .rposition(|(id, g)| id != tab && g.as_deref().is_some_and(hit))
    };
    let anchor =
        last(&|g| same(g, group_id)).or_else(|| last(&|g| kin.contains_key(&g.to_lowercase())));
    let Some(anchor) = anchor else { return };
    let target = if anchor < here { anchor + 1 } else { anchor };
    if target != here {
        side.browser.move_tab(tab, target);
    }
}

/// Renamed, the folders inside it going with it.
fn rename(groups: &mut [TabGroup], id: &str, name: &str) {
    let Some(was) = group(groups, id).map(|g| g.name.clone()) else {
        return;
    };
    for g in groups.iter_mut() {
        if same(&g.id, id) {
            g.name = name.to_string();
        } else if below(&g.name, &was) {
            g.name = format!("{name}{}", &g.name[was.len()..]);
        }
    }
}

/// What applying the other side's changes did.
#[derive(Debug, Default)]
pub struct Applied {
    /// Keys it couldn't apply, tried again next cycle.
    pub failed: BTreeSet<String>,
    /// Awake tabs whose link moved: to be loaded there.
    pub go: Vec<(TabId, String)>,
}

/// The other side's changes, here (`SharedFolders.apply`): the name, links
/// added (asleep, Saved, in their subfolder), moved, re-addressed, deleted.
pub fn apply(
    changes: &[Change],
    old: &BTreeMap<String, String>,
    b: &Binding,
    tabs: &HashMap<String, TabId>,
    side: &mut Sidebar,
    tab_keys: &mut HashMap<TabId, String>,
) -> Applied {
    let mut out = Applied::default();
    let mut creates: Vec<(&str, SharedLink)> = Vec::new();
    for change in changes {
        if change.key == "name" {
            let name = change
                .value
                .as_deref()
                .and_then(replica::decode::<BTreeMap<String, String>>)
                .and_then(|m| m.get("n").cloned())
                .filter(|n| !n.is_empty());
            let Some(now) = group(side.groups, &b.group).map(|g| g.name.clone()) else {
                continue;
            };
            if let Some(name) = name.filter(|n| n != leaf(&now)) {
                let parent = &now[..now.len() - leaf(&now).len()];
                rename(side.groups, &b.group, &format!("{parent}{name}"));
            }
            continue;
        }
        let tab = tabs.get(&change.key);
        let Some(link) = change
            .value
            .as_deref()
            .and_then(replica::decode::<SharedLink>)
        else {
            // Deleted there: its tab goes, unless it is on screen — then it stays, out of the folder.
            if let Some(tab) = tab {
                if side.browser.active_id().as_ref() == Some(tab) {
                    side.browser.set_group(tab, None);
                } else {
                    side.browser.close_with(tab, Closing::REMOVE);
                }
            }
            continue;
        };
        let Some(tab) = tab else {
            creates.push((&change.key, link));
            continue;
        };
        let was = old
            .get(&change.key)
            .and_then(|v| replica::decode::<SharedLink>(v));
        if was.as_ref().map(|w| &w.u) != Some(&link.u) && is_web(&link.u) {
            if side.browser.tab(tab).is_some_and(|t| t.sleeping) {
                side.browser.update_tab(tab, |t| {
                    t.url = link.u.clone();
                    t.title = link.t.clone();
                });
            } else {
                out.go.push((tab.clone(), link.u.clone()));
            }
        }
        if was.as_ref().map(|w| &w.f) != Some(&link.f)
            && let Some(sub) = folder(side, &link.f, &b.group)
        {
            place(side, tab, &sub, &b.group);
        }
    }
    creates.sort_by(|a, b| a.1.i.total_cmp(&b.1.i).then(a.0.cmp(b.0)));
    for (key, link) in creates {
        if !is_web(&link.u) || group(side.groups, &b.group).is_none() {
            out.failed.insert(key.to_string());
            continue;
        }
        let space = space_here(side, &b.group);
        let id = side.browser.open_tab(
            &link.u,
            OpenOptions {
                title: link.t.clone(),
                space: Some(space),
                foreground: false,
                at_end: true,
                ..Default::default()
            },
        );
        side.browser.set_sleeping(&id, true);
        side.browser.update_tab(&id, |t| t.saved = true);
        tab_keys.insert(id.clone(), key.to_string());
        match folder(side, &link.f, &b.group) {
            Some(sub) => place(side, &id, &sub, &b.group),
            None => {
                side.browser.set_group(&id, Some(&b.group));
            }
        }
    }
    out
}

/// The directory's side of a cycle (`SharedFolders.cycle` steps 1–3): read
/// off the main thread.
#[derive(Debug, Default)]
pub struct Read {
    /// The chain folder is there.
    pub exists: bool,
    /// The batch saved but not written, written now (or why not).
    pub pending: Option<Result<(), String>>,
    pub pulled: Pulled,
}

/// Steps 1–3: the directory still there, the pending batch out, what is new
/// read. File IO only.
pub fn read(b: &Binding, keys: &SyncKeys) -> Read {
    if !Path::new(&b.path).join(&b.id).is_dir() {
        return Read::default();
    }
    let scope = b.scope_dir(keys);
    let mut known: BTreeSet<String> = b.files.iter().cloned().collect();
    let pending = match (&b.pending, &b.pending_name) {
        (Some(file), Some(name)) => {
            let done = super::write(&scope, keys, &b.id, file, name);
            if done.is_err() {
                return Read {
                    exists: true,
                    pending: Some(done),
                    pulled: Pulled::default(),
                };
            }
            known.insert(name.clone());
            Some(done)
        }
        _ => None,
    };
    Read {
        exists: true,
        pending,
        pulled: super::pull(&scope, keys, &b.id, &known),
    }
}

/// What the main thread's half of a cycle decided.
#[derive(Debug, Default)]
pub struct Step {
    /// Where things stand (once [`Step::write`] is out).
    pub health: Health,
    /// The folder left the sidebar: the share is to be unbound.
    pub unbound: bool,
    /// This side's batch, saved as pending, to be written.
    pub write: Option<(SyncFile, String)>,
    /// Files that wouldn't open.
    pub damaged: usize,
    pub go: Vec<(TabId, String)>,
    /// For the log.
    pub notes: Vec<String>,
}

/// Step 4–5's main-thread half (`SharedFolders.cycle`): the files read into
/// the replica, three ways, the other side's changes applied here and this
/// side's stamped as one log, saved as `pending` for [`finish`].
pub fn merge(
    b: &mut Binding,
    read: Read,
    side: &mut Sidebar,
    tab_keys: &mut TabKeys,
    let_through: bool,
    now_ms: i64,
) -> Step {
    let mut step = Step::default();
    if !read.exists {
        step.health = Health::Missing;
        return step;
    }
    match read.pending {
        Some(Err(why)) => {
            step.health = Health::Failed(why);
            return step;
        }
        Some(Ok(())) => {
            b.pending = None;
            if let Some(name) = b.pending_name.take() {
                b.files.push(name);
            }
        }
        None => {}
    }
    let pulled = read.pulled;
    if let Some(why) = pulled.offline {
        step.health = Health::Failed(why);
        return step;
    }
    // Read again after the wait: a folder gone meanwhile must not read as every link deleted.
    let Some(top) = group(side.groups, &b.group).cloned() else {
        step.unbound = true;
        return step;
    };
    // Snapshots first.
    let mut files = pulled.files;
    files.sort_by_key(|(_, f)| f.kind != "snapshot");
    let mut changed = 0;
    let count = files.len();
    for (name, file) in files {
        for op in file.ops.iter().flatten() {
            b.clock.observe(&op.h);
        }
        for record in file.records.iter().flat_map(|r| r.values()) {
            b.clock.observe(&record.h);
        }
        changed += if file.kind == "snapshot" {
            b.replica.ingest_snapshot(&file).len()
        } else {
            b.replica.ingest_log(&file).len()
        };
        b.files.push(name);
    }
    // Gone from the directory: forgotten, so the list stays the folder's.
    b.files.retain(|n| pulled.listed.contains(n));
    step.damaged = pulled.damaged.len();
    if count > 0 {
        step.notes.push(format!(
            "Read {count} file{}, {changed} change{}",
            if count == 1 { "" } else { "s" },
            if changed == 1 { "" } else { "s" }
        ));
    }

    let (here, tabs) = local(b, &top, side.browser, side.groups, tab_keys);
    let remote = b.replica.live(|k| k == "name" || k.starts_with("ln:"));
    let mut plan = super::plan(&here, &b.base, &remote, let_through);
    let mut keys = tab_keys.take().unwrap_or_default();
    let applied = apply(&plan.apply, &b.base, b, &tabs, side, &mut keys);
    *tab_keys = Some(keys);
    for key in &applied.failed {
        // Tried again next cycle, never read as deleted here.
        match b.base.get(key) {
            Some(v) => plan.base.insert(key.clone(), v.clone()),
            None => plan.base.remove(key),
        };
    }
    if !plan.apply.is_empty() {
        let n = plan.apply.len();
        step.notes.push(format!(
            "Applied {n} change{} from the folder",
            if n == 1 { "" } else { "s" }
        ));
    }
    b.base = plan.base;
    step.go = applied.go;
    if !plan.held.is_empty() {
        step.notes.push(format!(
            "Held {} links that left this computer at once",
            plan.held.len()
        ));
    }
    let health = if !plan.held.is_empty() {
        Health::Held(plan.held.len())
    } else if pulled.waiting.is_empty() {
        Health::Updated
    } else {
        Health::Waiting(pulled.waiting.len())
    };
    if plan.ops.is_empty() {
        step.health = health;
        return step;
    }
    // shortcut: one sealed log per change and no snapshots, as the Mac; add compaction when a folder passes ~500 files.
    b.seq += 1;
    let stamped: Vec<SyncOp> = plan
        .ops
        .iter()
        .map(|o| SyncOp {
            k: o.k.clone(),
            h: b.clock.tick(now_ms),
            v: o.v.clone(),
        })
        .collect();
    let file = SyncFile::log(&b.device, b.seq, stamped, now_ms as f64);
    b.replica.ingest_log(&file);
    let name = crypto::fresh_name();
    b.pending = Some(file.clone());
    b.pending_name = Some(name.clone());
    step.write = Some((file, name));
    step.health = health;
    step
}

/// The batch written (step 5's end): no longer pending, or why not.
pub fn finish(b: &mut Binding, step: &mut Step, written: Result<(), String>) {
    match written {
        Ok(()) => {
            b.pending = None;
            if let Some(name) = b.pending_name.take() {
                b.files.push(name);
            }
            let n = step
                .write
                .as_ref()
                .and_then(|(f, _)| f.ops.as_ref())
                .map_or(0, Vec::len);
            step.notes
                .push(format!("Wrote {n} change{}", if n == 1 { "" } else { "s" }));
        }
        Err(why) => {
            step.notes.push(format!("Couldn't write: {why}"));
            step.health = Health::Failed(why);
        }
    }
}

/// A whole cycle in one go, IO and all, on the calling thread.
pub fn cycle_blocking(
    b: &mut Binding,
    keys: &SyncKeys,
    side: &mut Sidebar,
    tab_keys: &mut TabKeys,
    let_through: bool,
) -> Step {
    let got = read(b, keys);
    let mut step = merge(b, got, side, tab_keys, let_through, replica::now_ms());
    if let Some((file, name)) = step.write.clone() {
        let written = super::write(&b.scope_dir(keys), keys, &b.id, &file, &name);
        finish(b, &mut step, written);
    }
    step
}

#[cfg(test)]
mod tests {
    use super::super::{DIRECTORY, SCOPE_ID, find, make_directory};
    use super::*;

    /// One side: a window, its folders, its binding and its tab keys.
    struct Side {
        browser: Browser,
        groups: Vec<TabGroup>,
        binding: Binding,
        tab_keys: TabKeys,
    }

    impl Side {
        fn cycle(&mut self, keys: &SyncKeys) -> Step {
            let mut sidebar = Sidebar {
                browser: &mut self.browser,
                groups: &mut self.groups,
            };
            cycle_blocking(
                &mut self.binding,
                keys,
                &mut sidebar,
                &mut self.tab_keys,
                false,
            )
        }

        fn group_named(&self, name: &str) -> Option<&TabGroup> {
            self.groups.iter().find(|g| g.name == name)
        }

        /// (url, folder name, asleep, saved) of every tab, sorted.
        fn tabs(&self) -> Vec<(String, String, bool, bool)> {
            let mut out: Vec<_> = self
                .browser
                .all_tabs()
                .map(|t| {
                    let folder = t
                        .group
                        .as_deref()
                        .and_then(|g| group(&self.groups, g))
                        .map(|g| g.name.clone())
                        .unwrap_or_default();
                    (t.url.clone(), folder, t.sleeping, t.saved)
                })
                .collect();
            out.sort();
            out
        }
    }

    fn open(b: &mut Browser, url: &str, group: &str) -> TabId {
        let id = b.open_tab(
            url,
            OpenOptions {
                title: url.trim_start_matches("https://").into(),
                at_end: true,
                ..Default::default()
            },
        );
        b.update_tab(&id, |t| t.saved = true);
        b.set_group(&id, Some(group));
        id
    }

    /// Two sides, one directory, one key: A shares a folder with a subfolder,
    /// B joins it, and an add, a rename and a close on either side reach the
    /// other.
    #[test]
    fn two_sides_round_trip_through_a_directory() {
        let root = tempfile::tempdir().unwrap();
        let key = crypto::random::<32>();
        let keys = SyncKeys::new(&key);

        // A: "Trip" with two links, and "Trip › Deep" with one.
        let mut browser = Browser::new();
        let trip = TabGroup::new("Trip", Some(0.25));
        let deep = TabGroup::new(format!("Trip{MARK}Deep"), Some(0.25));
        let one = open(&mut browser, "https://one.test/", &trip.id);
        open(&mut browser, "https://two.test/", &trip.id);
        open(&mut browser, "https://deep.test/", &deep.id);
        let dir = make_directory(
            &root.path().join(DIRECTORY),
            "Trip",
            &keys.chain(),
            &keys.scope(SCOPE_ID),
        )
        .unwrap();
        let space = browser.current_space_id().to_string();
        let mut a = Side {
            binding: Binding::new(&keys, &trip.id, &space, &dir, true),
            groups: vec![trip.clone(), deep],
            browser,
            tab_keys: None,
        };
        let step = a.cycle(&keys);
        assert_eq!(step.health, Health::Updated);
        assert!(a.binding.pending.is_none() && a.binding.files.len() == 1);

        // B joins: the directory is found under the root, and everything comes in.
        let found = find(&keys.chain(), Some("Trip"), root.path()).unwrap();
        let groups = vec![TabGroup::new("Trip", None)];
        let joined = groups[0].id.clone();
        let browser = Browser::new();
        let space = browser.current_space_id().to_string();
        let mut binding = Binding::new(&keys, &joined, &space, &found, false);
        binding.base.insert("name".into(), name_record("Trip"));
        let mut b = Side {
            browser,
            groups,
            binding,
            tab_keys: None,
        };
        let step = b.cycle(&keys);
        assert_eq!(step.health, Health::Updated);
        assert!(step.write.is_none(), "nothing of B's own to send");
        let deep_b = format!("Trip{MARK}Deep");
        assert_eq!(
            b.tabs(),
            vec![
                ("https://deep.test/".into(), deep_b.clone(), true, true),
                ("https://one.test/".into(), "Trip".into(), true, true),
                ("https://two.test/".into(), "Trip".into(), true, true),
            ]
        );
        // A quiet cycle writes nothing.
        assert!(b.cycle(&keys).write.is_none() && a.cycle(&keys).write.is_none());

        // A: one added, the folder renamed, one closed.
        open(&mut a.browser, "https://three.test/", &trip.id);
        rename(&mut a.groups, &trip.id, "Holiday");
        a.browser.close_with(&one, Closing::REMOVE);
        let step = a.cycle(&keys);
        assert!(step.write.is_some() && step.health == Health::Updated);
        b.cycle(&keys);
        assert!(b.group_named("Holiday").is_some(), "{:?}", b.groups);
        let deep_b = format!("Holiday{MARK}Deep");
        assert!(b.group_named(&deep_b).is_some());
        assert_eq!(
            b.tabs(),
            vec![
                ("https://deep.test/".into(), deep_b, true, true),
                ("https://three.test/".into(), "Holiday".into(), true, true),
                ("https://two.test/".into(), "Holiday".into(), true, true),
            ]
        );

        // And back: B closes one, A loses it.
        let two = b
            .browser
            .all_tabs()
            .find(|t| t.url == "https://two.test/")
            .unwrap()
            .id
            .clone();
        b.browser.close_with(&two, Closing::REMOVE);
        assert!(b.cycle(&keys).write.is_some());
        a.cycle(&keys);
        let urls: Vec<String> = a.tabs().into_iter().map(|t| t.0).collect();
        assert_eq!(urls, ["https://deep.test/", "https://three.test/"]);
        // Both sides agree, and a second look changes nothing.
        assert!(a.cycle(&keys).write.is_none() && b.cycle(&keys).write.is_none());
        assert_eq!(a.binding.base, b.binding.base);
    }

    /// A batch saved but not written (the app quit, the disk said no) goes
    /// out first on the next cycle, unchanged.
    #[test]
    fn a_pending_batch_goes_out_first() {
        let root = tempfile::tempdir().unwrap();
        let keys = SyncKeys::new(&crypto::random::<32>());
        let mut browser = Browser::new();
        let trip = TabGroup::new("Trip", None);
        open(&mut browser, "https://one.test/", &trip.id);
        let dir =
            make_directory(root.path(), "Trip", &keys.chain(), &keys.scope(SCOPE_ID)).unwrap();
        let space = browser.current_space_id().to_string();
        let mut groups = vec![trip.clone()];
        let mut b = Binding::new(&keys, &trip.id, &space, &dir, true);
        let mut tab_keys = None;
        let mut side = Sidebar {
            browser: &mut browser,
            groups: &mut groups,
        };
        let got = read(&b, &keys);
        let step = merge(&mut b, got, &mut side, &mut tab_keys, false, 1_000);
        let (_, name) = step.write.unwrap();
        assert_eq!(b.pending_name.as_deref(), Some(name.as_str()));
        // Not written: the next cycle writes it before reading.
        let step = cycle_blocking(&mut b, &keys, &mut side, &mut tab_keys, false);
        assert!(step.write.is_none() && b.pending.is_none());
        assert_eq!(b.files, vec![name.clone()]);
        assert!(b.scope_dir(&keys).join(&name).is_file());
    }

    /// The folder gone from the sidebar unbinds; the directory gone says so.
    #[test]
    fn missing_folder_or_directory() {
        let root = tempfile::tempdir().unwrap();
        let keys = SyncKeys::new(&crypto::random::<32>());
        let mut browser = Browser::new();
        let mut groups = Vec::new();
        let dir =
            make_directory(root.path(), "Trip", &keys.chain(), &keys.scope(SCOPE_ID)).unwrap();
        let mut b = Binding::new(&keys, "GONE", "x", &dir, true);
        let mut side = Sidebar {
            browser: &mut browser,
            groups: &mut groups,
        };
        assert!(cycle_blocking(&mut b, &keys, &mut side, &mut None, false).unbound);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            cycle_blocking(&mut b, &keys, &mut side, &mut None, false).health,
            Health::Missing
        );
    }
}
