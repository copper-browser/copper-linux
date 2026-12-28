//! How two copies of one document become one again (Mac: `CloudMerge.swift`).
//! Pure: no browser, no network.
//!
//! Every whole-document domain merges three ways: the copy last known to be
//! on the server and applied here (the base), this device's copy now, and the
//! server's copy now. Something changed on one side only takes that side;
//! something changed on both takes the server's ("server wins"). Something
//! missing from one side that the base had was deleted there, and stays
//! deleted; something the base never had is new, and is kept. With no base —
//! the first sync of a domain — it is a plain union, the server winning where
//! both have the same thing. Nothing is lost on a first sync.

use copper_core::bookmarks::Bookmark;
use copper_core::cloud::{BookmarksDoc, CloudFolder, KeptTab, SettingsDoc, SpacesDoc};
use copper_core::session::Space;
use std::collections::{BTreeMap, HashMap, HashSet};

/// UUIDs compare as UUIDs (any case); strings that aren't one compare as
/// they are.
fn uuid_key(id: &str) -> String {
    id.to_ascii_uppercase()
}

/// The key for each kept tab: space, section, host, and which of that host's
/// tabs in the section it is (Mac: `CloudDocs.keys(for:)`).
pub fn kept_keys(tabs: &[(String, bool, String)]) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    tabs.iter()
        .map(|(space, pinned, url)| {
            let host = url::Url::parse(url)
                .ok()
                .and_then(|u| {
                    u.host_str().map(|h| {
                        h.trim_start_matches('[')
                            .trim_end_matches(']')
                            .to_lowercase()
                    })
                })
                .unwrap_or_else(|| url.to_lowercase());
            let stem = format!(
                "{}|{}|{host}",
                space.to_lowercase(),
                if *pinned { "pin" } else { "saved" }
            );
            let n = seen.entry(stem.clone()).or_insert(0);
            let key = format!("{stem}|{n}");
            *n += 1;
            key
        })
        .collect()
}

/// Three-way merge of keyed lists. Order: the server's, unless only this
/// device reordered since the base; things new here go after.
pub fn list<T: PartialEq + Clone>(
    base: Option<&[T]>,
    local: &[T],
    server: &[T],
    id: impl Fn(&T) -> String,
) -> Vec<T> {
    fn index<'a, T>(items: &'a [T], id: &impl Fn(&T) -> String) -> HashMap<String, &'a T> {
        let mut out = HashMap::new();
        for item in items {
            out.entry(id(item)).or_insert(item);
        }
        out
    }
    let base_by = base.map(|b| index(b, &id));
    let local_by = index(local, &id);
    let server_by = index(server, &id);

    let mut chosen: HashMap<String, T> = HashMap::new();
    let keys: HashSet<&String> = local_by.keys().chain(server_by.keys()).collect();
    for key in keys {
        let mine = local_by.get(key).copied();
        let theirs = server_by.get(key).copied();
        let was = base_by.as_ref().and_then(|b| b.get(key).copied());
        match (mine, theirs) {
            (Some(mine), Some(theirs)) => {
                // Both have it: mine only if the server's is still the base's.
                let pick = match was {
                    Some(was) if theirs == was && mine != was => mine,
                    _ => theirs,
                };
                chosen.insert(key.clone(), pick.clone());
            }
            (Some(mine), None) => {
                // Only here: new here, or deleted there — kept if edited here.
                if was.is_none_or(|was| mine != was) {
                    chosen.insert(key.clone(), mine.clone());
                }
            }
            (None, Some(theirs)) => {
                if was.is_none_or(|was| theirs != was) {
                    chosen.insert(key.clone(), theirs.clone());
                }
            }
            (None, None) => {}
        }
    }

    let base_order: Vec<String> = base
        .map(|b| b.iter().map(&id).collect())
        .unwrap_or_default();
    let local_order: Vec<String> = local.iter().map(&id).collect();
    let server_order: Vec<String> = server.iter().map(&id).collect();
    let in_base = |k: &String| base_by.as_ref().is_some_and(|b| b.contains_key(k));
    let local_moved = base.is_some()
        && local_order
            .iter()
            .filter(|k| in_base(k))
            .collect::<Vec<_>>()
            != base_order
                .iter()
                .filter(|k| local_by.contains_key(*k))
                .collect::<Vec<_>>();
    let server_moved = base.is_none()
        || server_order
            .iter()
            .filter(|k| in_base(k))
            .collect::<Vec<_>>()
            != base_order
                .iter()
                .filter(|k| server_by.contains_key(*k))
                .collect::<Vec<_>>();
    let local_first = local_moved && !server_moved;
    let (first, second) = if local_first {
        (&local_order, &server_order)
    } else {
        (&server_order, &local_order)
    };
    let mut out = Vec::new();
    let mut placed = HashSet::new();
    for key in first.iter().chain(second.iter()) {
        if placed.contains(key) {
            continue;
        }
        if let Some(item) = chosen.get(key) {
            placed.insert(key.clone());
            out.push(item.clone());
        }
    }
    out
}

/// The site a kept tab is on: its host, lowercased (the whole address when
/// it has none).
pub fn site(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_lowercase))
        .unwrap_or_else(|| url.to_lowercase())
}

/// One pin per site: of the pinned entries on one host, the one with the
/// lowest key stays — the same choice on every device. Older Macs sent every
/// copy of a pin round again (Mac: Copper#109), and a merge must not carry
/// them on. A site's other pins (two Google accounts) travel in
/// [`SpacesDoc::other_pins`], which older builds neither read nor drop
/// ([`extras`]). `prefer`: keys that keep their site whatever they sort as
/// (the server's, so a device's first sync never swaps the account's pin
/// for its own).
pub fn one_pin_per_site(tabs: Vec<KeptTab>, prefer: &HashSet<String>) -> Vec<KeptTab> {
    let rank = |key: &str| (!prefer.contains(key), key.to_string());
    let mut keep: HashMap<String, String> = HashMap::new();
    for t in tabs.iter().filter(|t| t.pinned) {
        let lowest = keep.entry(site(&t.url)).or_insert_with(|| t.key.clone());
        if rank(&t.key) < rank(lowest) {
            *lowest = t.key.clone();
        }
    }
    tabs.into_iter()
        .filter(|t| !t.pinned || keep.get(&site(&t.url)) == Some(&t.key))
        .collect()
}

/// A site's other pins, after [`one_pin_per_site`] kept one: `extra`, plus
/// any pin it folded away (`folded`: the list before folding), less real
/// copies (an address `kept` already pins) — sorted by key. Of two at one
/// address, a `prefer` key (the server's) stays, as in [`one_pin_per_site`]:
/// a joining copy keyed under another first space never replaces the
/// account's, folder and all.
pub fn extras(
    extra: Vec<KeptTab>,
    folded: &[KeptTab],
    kept: &[KeptTab],
    prefer: &HashSet<String>,
) -> Vec<KeptTab> {
    let keys: HashSet<&str> = kept.iter().map(|t| t.key.as_str()).collect();
    let mut seen: HashSet<String> = kept
        .iter()
        .filter(|t| t.pinned)
        .map(|t| t.url.clone())
        .collect();
    let mut all: Vec<KeptTab> = extra.into_iter().chain(folded.iter().cloned()).collect();
    all.sort_by_key(|t| (!prefer.contains(&t.key), t.key.clone()));
    let mut taken: HashSet<String> = HashSet::new();
    let mut out: Vec<KeptTab> = all
        .into_iter()
        .filter(|t| {
            t.pinned
                && !keys.contains(t.key.as_str())
                && taken.insert(t.key.clone())
                && seen.insert(t.url.clone())
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// `Some(extra)`, or `None` when it is empty and every document it came from
/// said nothing of other pins (an older build's, or none to say).
pub fn other_pins(extra: Vec<KeptTab>, from: &[Option<&Vec<KeptTab>>]) -> Option<Vec<KeptTab>> {
    (!extra.is_empty() || from.iter().any(Option::is_some)).then_some(extra)
}

/// A Saved tab's address in its space, for [`one_saved_per_address`].
pub(crate) fn address(t: &KeptTab) -> String {
    format!("{}|{}", uuid_key(&t.space), t.url)
}

/// One Saved tab per address in a space, unless it is filed: an unfiled copy
/// of a tab kept in a folder goes, and of several unfiled copies the lowest
/// key stays (the same choice on every device). Filed tabs and pins all
/// stay. Heals the copies a Mac's loop left (Mac `CloudMerge.oneSavedPerAddress`,
/// Copper#237: every Saved tab of a space ~90 times over, unfiled).
pub fn one_saved_per_address(tabs: Vec<KeptTab>) -> Vec<KeptTab> {
    let mut filed: HashSet<String> = HashSet::new();
    let mut loose: HashMap<String, String> = HashMap::new();
    for t in tabs.iter().filter(|t| !t.pinned) {
        if t.group.is_some() {
            filed.insert(address(t));
        } else {
            let lowest = loose.entry(address(t)).or_insert_with(|| t.key.clone());
            if t.key < *lowest {
                *lowest = t.key.clone();
            }
        }
    }
    tabs.into_iter()
        .filter(|t| {
            t.pinned
                || t.group.is_some()
                || (!filed.contains(&address(t)) && loose.get(&address(t)) == Some(&t.key))
        })
        .collect()
}

/// `doc` with each pin filed under a space that isn't in `spaces` filed under
/// the first one that is: pins belong to no space, so none goes with one.
/// Keyed by its address, as a pin made there is, so every device files it
/// under the same key.
pub fn pins_filed(doc: &SpacesDoc, spaces: &[Space]) -> SpacesDoc {
    let mut doc = doc.clone();
    let Some(first) = spaces.first() else {
        return doc;
    };
    for t in doc
        .tabs
        .iter_mut()
        .chain(doc.other_pins.iter_mut().flatten())
        .filter(|t| t.pinned && !spaces.iter().any(|s| s.id.eq_ignore_ascii_case(&t.space)))
    {
        t.space = first.id.clone();
        t.key = format!("{}|pin|{}|{}", first.id.to_lowercase(), site(&t.url), t.url);
    }
    doc
}

/// Spaces and their kept tabs.
pub fn spaces(base: Option<&SpacesDoc>, local: &SpacesDoc, server: &SpacesDoc) -> SpacesDoc {
    // The first sync of a second device: both have a "Home" (each made its own
    // on first launch). Same name, never synced here — the same space.
    let rekeyed_local;
    let local = if base.is_none() {
        rekeyed_local = rekeyed(local, server);
        &rekeyed_local
    } else {
        local
    };
    let spaces = list(
        base.map(|b| b.spaces.as_slice()),
        &local.spaces,
        &server.spaces,
        |s: &Space| uuid_key(&s.id),
    );
    let filed = |doc: &SpacesDoc| pins_filed(doc, &spaces);
    let (base, local, server) = (base.map(filed), &filed(local), &filed(server));
    let base = base.as_ref();
    let alive: HashSet<String> = spaces.iter().map(|s| uuid_key(&s.id)).collect();
    let merged: Vec<KeptTab> = list(
        base.map(|b| b.tabs.as_slice()),
        &local.tabs,
        &server.tabs,
        |t: &KeptTab| t.key.clone(),
    )
    .into_iter()
    .filter(|t| t.pinned || alive.contains(&uuid_key(&t.space)))
    .collect();
    // A server document without folders is an older build's: it knows
    // nothing of filing, so its blank `group`s are not unfilings.
    let merged = refiled(merged, local, server);
    let prefer: HashSet<String> = server
        .tabs
        .iter()
        .filter(|t| t.pinned)
        .map(|t| t.key.clone())
        .collect();
    let tabs = one_saved_per_address(one_pin_per_site(merged.clone(), &prefer));
    // Other pins: an older build's document has none to say (None), so this
    // device's stand; a pin the one-pin rule folded away joins them.
    // shortcut: an older build's write turns a removed last other pin ([]) back into None, so a device offline across it sends that pin again; gone once every device (Mac, Windows, Linux) reads `extra`.
    let no_extra = vec![];
    let mine = local.other_pins.as_ref().unwrap_or(&no_extra);
    let extra = list(
        base.and_then(|b| b.other_pins.as_deref()),
        mine,
        server.other_pins.as_ref().unwrap_or(mine),
        |t: &KeptTab| t.key.clone(),
    );
    let server_extra: HashSet<String> = server
        .other_pins
        .iter()
        .flatten()
        .map(|t| t.key.clone())
        .collect();
    let extra = extras(extra, &merged, &tabs, &server_extra);
    SpacesDoc {
        v: 1,
        spaces,
        tabs,
        groups: groups(
            base.and_then(|b| b.groups.as_deref()),
            local.groups.as_deref(),
            server.groups.as_deref(),
        ),
        other_pins: other_pins(
            extra,
            &[
                base.and_then(|b| b.other_pins.as_ref()),
                local.other_pins.as_ref(),
                server.other_pins.as_ref(),
            ],
        ),
        extra: Default::default(),
    }
}

/// Where the server said nothing about folders, each kept tab keeps the
/// folder this device had it in.
fn refiled(mut tabs: Vec<KeptTab>, local: &SpacesDoc, server: &SpacesDoc) -> Vec<KeptTab> {
    if server.groups.is_some() || local.groups.is_none() {
        return tabs;
    }
    let mine: HashMap<&str, &Option<String>> = local
        .tabs
        .iter()
        .map(|t| (t.key.as_str(), &t.group))
        .collect();
    for t in &mut tabs {
        if t.group.is_none()
            && let Some(g) = mine.get(t.key.as_str())
        {
            t.group = (*g).clone();
        }
    }
    tabs
}

/// The folders, merged like the spaces. A side that sent none (a build from
/// before folders travelled) has said nothing about them: the other side's
/// stand, rather than every folder reading as deleted (`CloudMerge.groups`).
pub fn groups(
    base: Option<&[CloudFolder]>,
    local: Option<&[CloudFolder]>,
    server: Option<&[CloudFolder]>,
) -> Option<Vec<CloudFolder>> {
    let Some(server) = server else {
        return local.map(<[CloudFolder]>::to_vec);
    };
    let Some(local) = local else {
        return Some(server.to_vec());
    };
    Some(list(base, local, server, |f: &CloudFolder| uuid_key(&f.id)))
}

/// Local spaces the server doesn't know, matched by name (ignoring case) to
/// server spaces this device doesn't have: old id → server id.
pub fn same_named(local: &[Space], server: &[Space]) -> BTreeMap<String, String> {
    let local_ids: HashSet<String> = local.iter().map(|s| uuid_key(&s.id)).collect();
    let server_ids: HashSet<String> = server.iter().map(|s| uuid_key(&s.id)).collect();
    let mut out = BTreeMap::new();
    let mut taken = HashSet::new();
    let norm = |name: &str| name.trim_matches(' ').to_lowercase();
    for space in local {
        if server_ids.contains(&uuid_key(&space.id)) {
            continue;
        }
        let name = norm(&space.name);
        if let Some(found) = server.iter().find(|s| {
            !local_ids.contains(&uuid_key(&s.id))
                && !taken.contains(&uuid_key(&s.id))
                && norm(&s.name) == name
        }) {
            out.insert(uuid_key(&space.id), found.id.clone());
            taken.insert(uuid_key(&found.id));
        }
    }
    out
}

/// `doc` with its same-named spaces taking the server's ids.
pub fn rekeyed(doc: &SpacesDoc, server: &SpacesDoc) -> SpacesDoc {
    let map = same_named(&doc.spaces, &server.spaces);
    let mut doc = doc.clone();
    if map.is_empty() {
        return doc;
    }
    for space in &mut doc.spaces {
        if let Some(to) = map.get(&uuid_key(&space.id)) {
            space.id = to.clone();
        }
    }
    for tab in doc
        .tabs
        .iter_mut()
        .chain(doc.other_pins.iter_mut().flatten())
    {
        let Some(to) = map.get(&uuid_key(&tab.space)) else {
            continue;
        };
        let old = tab.space.to_lowercase();
        tab.space = to.clone();
        if let Some(rest) = tab.key.strip_prefix(&old) {
            tab.key = format!("{}{rest}", to.to_lowercase());
        }
    }
    doc
}

/// The safe settings: server wins, except where only this device changed it
/// since the base.
pub fn settings(
    base: Option<&SettingsDoc>,
    local: &SettingsDoc,
    server: &SettingsDoc,
) -> SettingsDoc {
    let mut out = local.values.clone();
    for (key, value) in &server.values {
        if let Some(base) = base
            && base.values.get(key) == Some(value)
            && let Some(mine) = local.values.get(key)
            && mine != value
        {
            continue;
        }
        out.insert(key.clone(), value.clone());
    }
    SettingsDoc {
        v: 1,
        values: out,
        extra: Default::default(),
    }
}

/// A bookmark without its children, and where it hangs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub parent: Option<String>,
    pub title: String,
    pub url: Option<String>,
}

/// The tree as a list, parents first.
pub fn flatten(roots: &[Bookmark]) -> Vec<Node> {
    fn walk(nodes: &[Bookmark], parent: Option<&str>, out: &mut Vec<Node>) {
        for node in nodes {
            out.push(Node {
                id: uuid_key(&node.id),
                parent: parent.map(uuid_key),
                title: node.title.clone(),
                url: node.url.clone(),
            });
            if let Some(kids) = &node.children {
                walk(kids, Some(&node.id), out);
            }
        }
    }
    let mut out = vec![];
    walk(roots, None, &mut out);
    out
}

/// The tree again: each node under its parent, in list order. A node whose
/// parent is gone, or not a folder, or would make a loop, goes to the top
/// level rather than disappearing.
pub fn tree(nodes: &[Node]) -> Vec<Bookmark> {
    let mut by: HashMap<&str, &Node> = HashMap::new();
    for n in nodes {
        by.entry(n.id.as_str()).or_insert(n);
    }
    let homed = |node: &Node| -> Option<String> {
        let parent = node.parent.as_deref()?;
        let folder = by.get(parent)?;
        if folder.url.is_some() {
            return None;
        }
        let mut seen: HashSet<&str> = HashSet::from([node.id.as_str()]);
        let mut at = Some(parent);
        while let Some(here) = at {
            if !seen.insert(here) {
                return None;
            }
            at = by.get(here).and_then(|n| n.parent.as_deref());
        }
        Some(parent.to_string())
    };
    let mut kids: HashMap<Option<String>, Vec<&Node>> = HashMap::new();
    for node in nodes {
        kids.entry(homed(node)).or_default().push(node);
    }
    fn build(
        parent: Option<String>,
        depth: usize,
        kids: &HashMap<Option<String>, Vec<&Node>>,
    ) -> Vec<Bookmark> {
        if depth >= 64 {
            return vec![];
        }
        kids.get(&parent)
            .map(|list| {
                list.iter()
                    .map(|node| Bookmark {
                        id: node.id.clone(),
                        title: node.title.clone(),
                        url: node.url.clone(),
                        children: node
                            .url
                            .is_none()
                            .then(|| build(Some(node.id.clone()), depth + 1, kids)),
                        extra: Default::default(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    build(None, 0, &kids)
}

/// The bookmarks tree. A folder deleted on one side takes the things filed in
/// it along, unless they were changed on the other side — then they surface
/// at the top level.
pub fn bookmarks(
    base: Option<&BookmarksDoc>,
    local: &BookmarksDoc,
    server: &BookmarksDoc,
) -> BookmarksDoc {
    let base_nodes = base.map(|b| flatten(&b.roots));
    let merged = list(
        base_nodes.as_deref(),
        &flatten(&local.roots),
        &flatten(&server.roots),
        |n: &Node| n.id.clone(),
    );
    BookmarksDoc {
        v: 1,
        roots: tree(&merged),
        extra: Default::default(),
    }
}

/// Whether a visit from elsewhere is one this device already has: the same
/// place within a second.
pub fn same_visit(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(id: &str, name: &str) -> Space {
        Space {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    fn kept(space: &str, url: &str, title: &str, n: usize) -> KeptTab {
        let host = url::Url::parse(url)
            .unwrap()
            .host_str()
            .unwrap()
            .to_string();
        KeptTab {
            group: None,
            key: format!("{}|pin|{host}|{n}", space.to_lowercase()),
            space: space.into(),
            url: url.into(),
            title: title.into(),
            pinned: true,
            pin: None,
            extra: Default::default(),
        }
    }

    fn saved(space: &str, url: &str) -> KeptTab {
        KeptTab {
            key: format!("{}|saved|{}|{url}", space.to_lowercase(), site(url)),
            pinned: false,
            ..kept(space, url, "Saved", 0)
        }
    }

    fn doc(spaces: Vec<Space>, tabs: Vec<KeptTab>) -> SpacesDoc {
        SpacesDoc {
            groups: None,
            other_pins: None,
            v: 1,
            spaces,
            tabs,
            extra: Default::default(),
        }
    }

    #[test]
    fn keys_number_the_same_site() {
        let keys = kept_keys(&[
            ("AAAA".into(), true, "https://Mail.Example.com/a".into()),
            ("AAAA".into(), true, "https://mail.example.com/b".into()),
            ("AAAA".into(), false, "https://mail.example.com/c".into()),
            ("AAAA".into(), true, "not a url".into()),
        ]);
        assert_eq!(
            keys,
            vec![
                "aaaa|pin|mail.example.com|0",
                "aaaa|pin|mail.example.com|1",
                "aaaa|saved|mail.example.com|0",
                "aaaa|pin|not a url|0",
            ]
        );
    }

    #[test]
    fn first_sync_is_a_union_with_homes_matched() {
        let local = doc(
            vec![space("L-HOME", "Home"), space("L-WORK", "Work")],
            vec![
                kept("L-HOME", "https://a.test/", "A", 0),
                kept("L-WORK", "https://w.test/", "W", 0),
            ],
        );
        let server = doc(
            vec![space("S-HOME", "home "), space("S-PLAY", "Play")],
            vec![
                kept("S-HOME", "https://b.test/", "B", 0),
                kept("S-PLAY", "https://p.test/", "P", 0),
            ],
        );
        let merged = spaces(None, &local, &server);
        let ids: Vec<&str> = merged.spaces.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["S-HOME", "S-PLAY", "L-WORK"]);
        // Nothing lost: every tab from both sides, local Home's tab moved to the server's Home.
        let mut urls: Vec<(&str, &str)> = merged
            .tabs
            .iter()
            .map(|t| (t.space.as_str(), t.url.as_str()))
            .collect();
        urls.sort();
        assert_eq!(
            urls,
            vec![
                ("L-WORK", "https://w.test/"),
                ("S-HOME", "https://a.test/"),
                ("S-HOME", "https://b.test/"),
                ("S-PLAY", "https://p.test/"),
            ]
        );
        let a = merged
            .tabs
            .iter()
            .find(|t| t.url == "https://a.test/")
            .unwrap();
        assert!(a.key.starts_with("s-home|"));
    }

    #[test]
    fn deletions_stay_deleted_and_edits_win() {
        let base = doc(
            vec![space("A", "A"), space("B", "B"), space("C", "C")],
            vec![],
        );
        // Here: B deleted, C renamed. There: A renamed, D added.
        let local = doc(vec![space("A", "A"), space("C", "C2")], vec![]);
        let server = doc(
            vec![
                space("A", "A2"),
                space("B", "B"),
                space("C", "C"),
                space("D", "D"),
            ],
            vec![],
        );
        let merged = spaces(Some(&base), &local, &server);
        let names: Vec<&str> = merged.spaces.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["A2", "C2", "D"]);
        // Both changed the same thing: the server's.
        let local = doc(vec![space("A", "mine")], vec![]);
        let server = doc(vec![space("A", "theirs")], vec![]);
        let base = doc(vec![space("A", "was")], vec![]);
        assert_eq!(
            spaces(Some(&base), &local, &server).spaces[0].name,
            "theirs"
        );
        // Deleted there but edited here: the edit stays.
        let local = doc(vec![space("A", "edited")], vec![]);
        let server = doc(vec![], vec![]);
        assert_eq!(
            spaces(Some(&base), &local, &server).spaces[0].name,
            "edited"
        );
    }

    #[test]
    fn order_follows_whoever_moved() {
        let base = vec!["a", "b", "c"];
        let local = vec!["c", "a", "b"];
        let server = vec!["a", "b", "c", "d"];
        let id = |s: &&str| s.to_string();
        assert_eq!(
            list(Some(&base), &local, &server, id),
            vec!["c", "a", "b", "d"]
        );
        let server = vec!["b", "a", "c"];
        assert_eq!(list(Some(&base), &local, &server, id), vec!["b", "a", "c"]);
        assert_eq!(
            list(None, &["x", "a"], &["a", "y"], id),
            vec!["a", "y", "x"]
        );
    }

    #[test]
    fn tabs_of_deleted_spaces_go() {
        let base = doc(
            vec![space("A", "A"), space("B", "B")],
            vec![saved("B", "https://b.test/")],
        );
        let local = doc(vec![space("A", "A")], vec![saved("B", "https://b.test/")]);
        let server = base.clone();
        let merged = spaces(Some(&base), &local, &server);
        assert_eq!(merged.spaces.len(), 1);
        assert!(merged.tabs.is_empty());
    }

    #[test]
    fn settings_server_wins_unless_only_here_changed() {
        let m = |pairs: &[(&str, &str)]| SettingsDoc {
            v: 1,
            values: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            extra: Default::default(),
        };
        let base = m(&[("look", "light"), ("shield", "true")]);
        let local = m(&[("look", "dark"), ("shield", "true"), ("glyph", "icons")]);
        let server = m(&[("look", "light"), ("shield", "false")]);
        let out = settings(Some(&base), &local, &server);
        assert_eq!(out.values["look"], "dark");
        assert_eq!(out.values["shield"], "false");
        assert_eq!(out.values["glyph"], "icons");
        let out = settings(None, &local, &server);
        assert_eq!(out.values["look"], "light");
    }

    fn bm(id: &str, title: &str, url: Option<&str>, kids: Option<Vec<Bookmark>>) -> Bookmark {
        Bookmark {
            id: id.into(),
            title: title.into(),
            url: url.map(str::to_string),
            children: kids,
            extra: Default::default(),
        }
    }

    #[test]
    fn bookmarks_merge_and_rehome() {
        let base = BookmarksDoc {
            v: 1,
            roots: vec![bm(
                "F",
                "Folder",
                None,
                Some(vec![bm("X", "x", Some("https://x.test/"), None)]),
            )],
            extra: Default::default(),
        };
        // Here: the folder deleted. There: X edited — it surfaces at the top.
        let local = BookmarksDoc {
            v: 1,
            roots: vec![],
            extra: Default::default(),
        };
        let server = BookmarksDoc {
            v: 1,
            roots: vec![bm(
                "F",
                "Folder",
                None,
                Some(vec![bm("X", "x2", Some("https://x.test/"), None)]),
            )],
            extra: Default::default(),
        };
        let out = bookmarks(Some(&base), &local, &server);
        assert_eq!(out.roots.len(), 1);
        assert_eq!(out.roots[0].id, "X");
        assert_eq!(out.roots[0].title, "x2");
        // First sync: union, folders keep their children.
        let local = BookmarksDoc {
            v: 1,
            roots: vec![bm("L", "mine", Some("https://l.test/"), None)],
            extra: Default::default(),
        };
        let out = bookmarks(None, &local, &server);
        assert_eq!(out.roots.len(), 2);
        assert_eq!(out.roots[0].children.as_ref().unwrap()[0].id, "X");
        assert_eq!(out.roots[1].id, "L");
        // A loop goes to the top level.
        let nodes = vec![
            Node {
                id: "A".into(),
                parent: Some("B".into()),
                title: "a".into(),
                url: None,
            },
            Node {
                id: "B".into(),
                parent: Some("A".into()),
                title: "b".into(),
                url: None,
            },
        ];
        let t = tree(&nodes);
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn pins_merge_to_one_per_site() {
        const WORK: &str = "B0000000-0000-4000-8000-000000000002";
        let home = "A0000000-0000-4000-8000-000000000001";
        let saved = KeptTab {
            pinned: false,
            key: format!("{}|saved|x.test|0", home.to_lowercase()),
            ..kept(home, "https://x.test/a", "saved", 0)
        };
        let tabs = vec![
            kept(WORK, "https://x.test/", "work copy", 0),
            kept(home, "https://x.test/", "home", 0),
            kept(home, "https://x.test/other", "home copy", 1),
            kept(home, "https://y.test/", "y", 0),
            saved.clone(),
        ];
        let doc = SpacesDoc {
            v: 1,
            spaces: vec![space(home, "Home"), space(WORK, "Work")],
            tabs: tabs.clone(),
            groups: None,
            other_pins: None,
            extra: Default::default(),
        };
        let merged = spaces(None, &doc, &doc);
        let titles: Vec<&str> = merged.tabs.iter().map(|t| t.title.as_str()).collect();
        // The lowest key per site (home's space id sorts first), the other
        // site's pin, and a Saved row on a pinned site all stay.
        assert_eq!(titles, vec!["home", "y", "saved"]);
    }

    #[test]
    fn an_old_format_doc_has_no_extra_and_says_nothing_of_other_pins() {
        let old = br#"{"v":1,"spaces":[{"id":"H","name":"Home"}],"tabs":[]}"#;
        let old: SpacesDoc = serde_json::from_slice(old).unwrap();
        assert_eq!(old.other_pins, None);
        assert!(old.extra.is_empty());
        // None is not written; an empty list is, and reads back as one.
        let bytes = serde_json::to_vec(&old).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("extra"));
        let none_left = SpacesDoc {
            other_pins: Some(vec![]),
            ..old.clone()
        };
        let back: SpacesDoc =
            serde_json::from_slice(&serde_json::to_vec(&none_left).unwrap()).unwrap();
        assert_eq!(back.other_pins, Some(vec![]));
        // A merge with it keeps this device's other pins.
        let mut tabs = vec![kept("H", "https://x.test/p", "p", 0)];
        let mine = SpacesDoc {
            other_pins: Some(vec![kept("H", "https://x.test/a", "a", 1)]),
            ..doc(vec![space("H", "Home")], tabs.clone())
        };
        let server = SpacesDoc {
            tabs: tabs.clone(),
            ..old
        };
        let merged = spaces(Some(&mine), &mine, &server);
        assert_eq!(merged.other_pins, mine.other_pins);
        // Nobody said anything of other pins: still None.
        tabs.push(kept("H", "https://y.test/", "y", 0));
        let plain = doc(vec![space("H", "Home")], tabs);
        assert_eq!(spaces(Some(&plain), &plain, &plain).other_pins, None);
    }

    #[test]
    fn a_pin_the_one_pin_rule_folds_joins_extra_and_the_server_keeps_its_site() {
        let s = "H";
        // The server's /p under a key that sorts after this device's /a.
        let theirs = KeptTab {
            key: "h|pin|x.test|z".into(),
            ..kept(s, "https://x.test/p", "p", 0)
        };
        let a = kept(s, "https://x.test/a", "a", 0);
        let copy = KeptTab {
            key: "h|pin|x.test|1".into(),
            ..kept(s, "https://x.test/p", "copy", 1)
        };
        let local = doc(vec![space(s, "Home")], vec![a.clone(), copy]);
        let server = doc(vec![space(s, "Home")], vec![theirs.clone()]);
        let merged = spaces(None, &local, &server);
        assert_eq!(merged.tabs, vec![theirs]);
        // /a joins the other pins; the copy of /p (same address) folds.
        assert_eq!(merged.other_pins, Some(vec![a]));
    }

    #[test]
    fn mac_fixture_documents_merge_with_themselves() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/mac/");
        let read = |name: &str| std::fs::read(format!("{root}{name}")).ok();
        if let Some(bytes) = read("cloud-spaces.json") {
            let d: SpacesDoc = serde_json::from_slice(&bytes).unwrap();
            let merged = spaces(Some(&d), &d, &d);
            assert_eq!(merged.spaces, d.spaces);
            // A key seen twice is one tab (the first), as on the Mac.
            let mut seen = HashSet::new();
            let unique: Vec<KeptTab> = d
                .tabs
                .iter()
                .filter(|t| seen.insert(t.key.clone()))
                .cloned()
                .collect();
            // And one pin per site: this fixture is a real document from
            // when older Macs sent pins round twice; and one unfiled Saved
            // tab per address (Copper#237).
            assert_eq!(
                merged.tabs,
                one_saved_per_address(one_pin_per_site(unique, &HashSet::new()))
            );
            let mut sites = HashSet::new();
            assert!(
                merged
                    .tabs
                    .iter()
                    .filter(|t| t.pinned)
                    .all(|t| sites.insert(site(&t.url)))
            );
        }
        if let Some(bytes) = read("cloud-bookmarks.json") {
            let d: BookmarksDoc = serde_json::from_slice(&bytes).unwrap();
            let merged = bookmarks(None, &d, &d);
            assert_eq!(flatten(&merged.roots), flatten(&d.roots));
        }
    }
}
