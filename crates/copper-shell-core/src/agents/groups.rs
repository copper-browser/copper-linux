//! `browser_groups`: tab groups as `groups.json` keeps them (Mac:
//! `Fork/Groups.swift`), membership on each tab (`Tab::group`, saved in the
//! session). The file and the membership round-trip with the Mac's; the
//! column draws them as folders ([`crate::folders`], [`crate::sidedrop`]).

use crate::Platform;
use crate::folders::{MARK, below};
use crate::main_loop::MainLoop;
use crate::shell::Shell;
use copper_core::TabId;
use copper_core::groups::{GroupsFile, TabGroup};
use copper_mcp::GroupInfo;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

fn load<P: Platform>(shell: &Shell<P>) -> GroupsFile {
    shell
        .store()
        .load::<GroupsFile>()
        .map(|l| l.value)
        .unwrap_or_default()
}

/// Every group in `groups.json`, read again only when the file changed.
pub fn all<P: Platform>(shell: &Shell<P>) -> Vec<TabGroup> {
    thread_local! {
        static ALL: RefCell<Option<(Option<SystemTime>, Vec<TabGroup>)>> = const { RefCell::new(None) };
    }
    let path = shell.store().path(copper_core::DataFile::Groups);
    let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if let Some(hit) = ALL.with(|a| {
        a.borrow()
            .as_ref()
            .filter(|(at, _)| at.is_some() && *at == stamp)
            .map(|(_, g)| g.clone())
    }) {
        return hit;
    }
    let groups = load(shell).groups;
    ALL.with(|a| *a.borrow_mut() = Some((stamp, groups.clone())));
    groups
}

/// Change `groups.json` in one go (written only when `f` changed it).
/// False when it could not be written.
pub fn edit<P: Platform>(shell: &Shell<P>, f: impl FnOnce(&mut GroupsFile)) -> bool {
    let mut file = load(shell);
    let before = file.clone();
    f(&mut file);
    if file == before {
        return true;
    }
    if let Err(e) = shell.store().save(&file) {
        tracing::warn!(error = %e, "could not write groups.json");
        return false;
    }
    NAMES.with(|n| n.borrow_mut().take());
    true
}

/// Open a folder or shut it (each device's own; never synced).
pub fn toggle<P: Platform>(shell: &Shell<P>, id: &str) {
    let mut file = load(shell);
    let Some(g) = file
        .groups
        .iter_mut()
        .find(|g| g.id.eq_ignore_ascii_case(id))
    else {
        return;
    };
    g.collapsed = !g.collapsed;
    if let Err(e) = shell.store().save(&file) {
        tracing::warn!(error = %e, "could not write groups.json");
        return;
    }
    crate::view::ShellView::refresh(
        shell.view(),
        shell,
        &crate::view::Refresh {
            tabs: true,
            ..Default::default()
        },
    );
}

/// `groups.json`'s names, and the file's modification time they are from.
type Names = (Option<SystemTime>, HashMap<String, String>);

thread_local! {
    /// Cached: the tab list asks several times per tool call.
    static NAMES: RefCell<Option<Names>> = const { RefCell::new(None) };
}

/// Group id → name.
pub fn names<P: Platform>(shell: &Shell<P>) -> HashMap<String, String> {
    let path = shell.store().path(copper_core::DataFile::Groups);
    let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    if let Some(names) = NAMES.with(|n| {
        n.borrow()
            .as_ref()
            .filter(|(at, _)| *at == stamp)
            .map(|(_, names)| names.clone())
    }) {
        return names;
    }
    let names: HashMap<String, String> = load(shell)
        .groups
        .into_iter()
        .map(|g| (g.id, g.name))
        .collect();
    NAMES.with(|n| *n.borrow_mut() = Some((stamp, names.clone())));
    names
}

/// Every group with the titles of its tabs, in the order the window has them.
pub fn list<P: Platform>(shell: &Shell<P>) -> Vec<GroupInfo> {
    let file = load(shell);
    let browser = shell.browser();
    let mut order: Vec<&copper_core::Tab> = browser.visible();
    let shown: Vec<TabId> = order.iter().map(|t| t.id.clone()).collect();
    order.extend(browser.all_tabs().filter(|t| !shown.contains(&t.id)));
    file.groups
        .iter()
        .map(|g| GroupInfo {
            name: g.name.clone(),
            members: order
                .iter()
                .filter(|t| t.group.as_deref() == Some(g.id.as_str()))
                .map(|t| t.label())
                .collect(),
        })
        .collect()
}

/// Put the tab in the group called `name` (any case), made if new with the
/// next of eight hues, as the Mac does (`Groups.create`, `assign`).
pub fn assign<P: Platform>(shell: &Shell<P>, id: &TabId, name: &str) {
    let clean = name.trim();
    if clean.is_empty() {
        return;
    }
    let wanted = clean.to_lowercase();
    let mut gid = String::new();
    let wrote = edit(shell, |file| {
        gid = match file.groups.iter().find(|g| g.name.to_lowercase() == wanted) {
            Some(g) => g.id.clone(),
            None => {
                let hue = (file.groups.len() % 8) as f64 / 8.0;
                let g = TabGroup::new(clean, Some(hue));
                let gid = g.id.clone();
                file.groups.push(g);
                gid
            }
        };
    });
    if wrote {
        assign_to(shell, id, &gid);
    }
}

/// Move to Folder (`Groups.assign`): into folder `gid`, opened, and next to
/// the rest of it — the tab moves to the end of the folder's run in its
/// block, so the folder is drawn once. A pin is only labelled.
pub fn assign_to<P: Platform>(shell: &Shell<P>, id: &TabId, gid: &str) {
    let mut known = false;
    edit(shell, |file| {
        if let Some(g) = file
            .groups
            .iter_mut()
            .find(|g| g.id.eq_ignore_ascii_case(gid))
        {
            g.collapsed = false;
            known = true;
        }
    });
    if !known {
        return;
    }
    shell.with_browser(|b| {
        b.set_group(id, Some(gid));
        let Some(tab) = b.tab(id).cloned() else {
            return;
        };
        if tab.is_pinned() {
            return;
        }
        let row = b.row(&tab.space);
        let Some(here) = row.iter().position(|t| t.id == *id) else {
            return;
        };
        let last = row.iter().rposition(|t| {
            t.id != *id
                && t.saved == tab.saved
                && t.group
                    .as_deref()
                    .is_some_and(|g| g.eq_ignore_ascii_case(gid))
        });
        if let Some(last) = last {
            let to = if last < here { last + 1 } else { last };
            if to != here {
                b.move_tab(id, to);
            }
        }
    });
}

/// New Folder from Tab (Alt+Shift+G; Mac `GroupCommands` "New Group from
/// This Tab"): a folder named by the tab's site (that folder, if there is
/// one by that name), the tab in it. Nothing for a blank tab.
pub fn new_from_tab<P: Platform>(shell: &Shell<P>, id: &TabId) -> bool {
    let Some(url) = shell.browser().tab(id).map(|t| t.url.clone()) else {
        return false;
    };
    if crate::clear::is_blank(&url) {
        return false;
    }
    assign(shell, id, &crate::tidy::brand(&crate::tidy::host(&url)));
    true
}

/// The name a dropped pair's folder starts with (`Groups.dropName`): their
/// site's when they share one (`mail.google.com` + `calendar.google.com` is
/// Google), both sites' when not, "New Folder" when neither has one.
pub fn drop_name(hosts: &[String]) -> String {
    let mut brands: Vec<String> = Vec::new();
    for host in hosts.iter().filter(|h| !h.is_empty()) {
        let brand = crate::tidy::brand(host);
        if !brands.contains(&brand) {
            brands.push(brand);
        }
    }
    if brands.is_empty() {
        return "New Folder".into();
    }
    crate::tidy::clean(&brands[..brands.len().min(2)].join(" & "))
}

/// What the model is told when it names a dropped pair's folder
/// (`Groups.nameInstructions`).
pub const NAME_INSTRUCTIONS: &str = "You name one browser sidebar folder. You get JSON: \"tabs\" (each with \"i\", \"title\", \"host\"), the tabs in it. Answer with JSON only, no prose: {\"name\":\"Folder name\"}. The name is 1 to 3 plain words in Title Case, no emoji, saying what the tabs are for together (a project, a topic, a task), not only their sites.";

/// A tab let go onto another (`Groups.fold`, [`crate::sidedrop::Anchor::Onto`]):
/// a new folder of the two, plain so it wears the space's colour, named by
/// their site. Two sites with a model set up, the model names it as Tidy
/// names its folders (titles and hosts only), unless it was renamed first.
/// Answers the folder's id. The caller has moved `tab` beside `other`.
pub fn fold<P: Platform>(shell: &Shell<P>, tab: &TabId, other: &TabId) -> Option<String> {
    let (titles, hosts): (Vec<String>, Vec<String>) = {
        let b = shell.browser();
        [other, tab]
            .iter()
            .map(|id| {
                b.tab(id)
                    .map(|t| (t.title.clone(), crate::tidy::host(&t.url)))
            })
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .unzip()
    };
    let name = drop_name(&hosts);
    let group = TabGroup::new(name.as_str(), None);
    let gid = group.id.clone();
    if !edit(shell, |file| file.groups.push(group)) {
        return None;
    }
    shell.with_browser(|b| {
        b.set_group(other, Some(&gid));
        b.set_group(tab, Some(&gid));
    });
    let brands: HashSet<String> = hosts
        .iter()
        .filter(|h| !h.is_empty())
        .map(|h| crate::tidy::brand(h))
        .collect();
    if brands.len() > 1 {
        let shell = shell.clone();
        let (id, was) = (gid.clone(), name);
        P::Loop::spawn_local(async move {
            let user = crate::tidy::question(&titles, &hosts, &[]);
            let Some(text) = shell.ask(NAME_INSTRUCTIONS, user, false).await else {
                return;
            };
            let json = copper_mcp::intelligence::json_in(&text);
            let named = crate::tidy::clean(json.get("name").and_then(|v| v.as_str()).unwrap_or(""));
            let still = all(&shell).iter().any(|g| g.id == id && g.name == was);
            if !named.is_empty() && still {
                rename(&shell, &id, &named);
            }
        });
    }
    Some(gid)
}

/// Rename… (`Groups.rename`): the folders inside it go with it, since the
/// nesting lives in the names (`Misc` → `Odds` takes `Misc › lula`). Not
/// when two folders share the old name: then there is no telling whose
/// children they are, and only the one is renamed.
pub fn rename<P: Platform>(shell: &Shell<P>, id: &str, name: &str) {
    let clean = name.trim().to_string();
    if clean.is_empty() {
        return;
    }
    edit(shell, |file| renamed(&mut file.groups, id, &clean));
    refresh(shell);
}

fn renamed(groups: &mut [TabGroup], id: &str, clean: &str) {
    let Some(i) = groups.iter().position(|g| g.id.eq_ignore_ascii_case(id)) else {
        return;
    };
    let was = groups[i].name.clone();
    let home = groups[i].space.clone();
    groups[i].name = clean.to_string();
    // Another space's folder of the same name is no rival.
    let mine = |g: &TabGroup| home.is_none() || g.space.is_none() || g.space == home;
    if groups.iter().any(|g| g.name == was && mine(g)) {
        return;
    }
    for g in groups.iter_mut() {
        if below(&g.name, &was) && mine(g) {
            g.name = format!("{clean}{MARK}{}", &g.name[was.len() + MARK.len()..]);
        }
    }
}

/// Colour (`Groups.tint`): a hue 0…1, or `None` for the space's own.
pub fn tint<P: Platform>(shell: &Shell<P>, id: &str, hue: Option<f64>) {
    edit(shell, |file| {
        if let Some(g) = file
            .groups
            .iter_mut()
            .find(|g| g.id.eq_ignore_ascii_case(id))
        {
            g.hue = hue;
        }
    });
    refresh(shell);
}

/// Ungroup (`Groups.dissolve`): the folder goes, its tabs stay where they
/// are, unfiled. Asked for in so many words, so the cloud's brake lets it
/// through.
pub fn dissolve<P: Platform>(shell: &Shell<P>, id: &str) {
    let filed: Vec<TabId> = shell
        .browser()
        .all_tabs()
        .filter(|t| {
            t.group
                .as_deref()
                .is_some_and(|g| g.eq_ignore_ascii_case(id))
        })
        .map(|t| t.id.clone())
        .collect();
    edit(shell, |file| {
        file.groups.retain(|g| !g.id.eq_ignore_ascii_case(id))
    });
    shell.with_browser(|b| {
        for t in &filed {
            b.set_group(t, None);
        }
    });
    crate::cloud::confirmed();
    refresh(shell);
}

/// Close Tabs in Folder (`Groups.closeAll`): every tab in it closes for
/// good — they leave Saved rather than being put down — then the folder.
pub fn close_all<P: Platform>(shell: &Shell<P>, id: &str) {
    let filed: Vec<TabId> = shell
        .browser()
        .all_tabs()
        .filter(|t| {
            t.group
                .as_deref()
                .is_some_and(|g| g.eq_ignore_ascii_case(id))
        })
        .map(|t| t.id.clone())
        .collect();
    for t in &filed {
        shell.close_force(t);
    }
    dissolve(shell, id);
}

fn refresh<P: Platform>(shell: &Shell<P>) {
    crate::view::ShellView::refresh(
        shell.view(),
        shell,
        &crate::view::Refresh {
            tabs: true,
            ..Default::default()
        },
    );
}

/// Take the tab out of its group.
pub fn remove<P: Platform>(shell: &Shell<P>, id: &TabId) {
    shell.with_browser(|b| b.set_group(id, None));
}

/// Remove from Folder (`Groups.takeOut`): out of every folder, onto the
/// line just under the outermost one it was in, in its own block. Left
/// where it stood, it would split that folder in two around it.
pub fn take_out<P: Platform>(shell: &Shell<P>, id: &TabId) {
    let groups = all(shell);
    let name = |g: Option<&str>| {
        g.and_then(|g| groups.iter().find(|x| x.id.eq_ignore_ascii_case(g)))
            .map(|x| x.name.as_str())
    };
    let to = {
        let b = shell.browser();
        let Some(tab) = b.tab(id) else { return };
        let row = b.row(&tab.space);
        let filed: Vec<(bool, Option<&str>)> = row
            .iter()
            .map(|t| (t.saved, name(t.group.as_deref())))
            .collect();
        row.iter()
            .position(|t| t.id == *id)
            .and_then(|here| under_folder(&filed, here))
    };
    shell.with_browser(|b| {
        b.set_group(id, None);
        if let Some(to) = to {
            b.move_tab(id, to);
        }
    });
}

/// Where Remove from Folder moves row `here` of `row` (each tab's block
/// and folder name): onto the last place of the outermost folder it is in,
/// in its block, when that is further down.
fn under_folder(row: &[(bool, Option<&str>)], here: usize) -> Option<usize> {
    let (saved, Some(name)) = row[here] else {
        return None;
    };
    let root = name.split(MARK).next().unwrap_or(name);
    row.iter()
        .rposition(|(s, n)| *s == saved && n.is_some_and(|n| n == root || below(n, root)))
        .filter(|last| *last > here)
}

/// Is a tab filed in `group` in `folder`, or in a folder inside it?
pub fn in_folder(groups: &[TabGroup], group: Option<&str>, folder: &str) -> bool {
    let name = |id: &str| {
        groups
            .iter()
            .find(|g| g.id.eq_ignore_ascii_case(id))
            .map(|g| g.name.as_str())
    };
    let Some(mine) = group else { return false };
    mine.eq_ignore_ascii_case(folder)
        || matches!((name(mine), name(folder)), (Some(a), Some(b)) if below(a, b))
}

/// The folders as Copper Cloud carries them (`CloudDocs.Folder`): every
/// group but whether it is open.
pub fn folders<P: Platform>(shell: &Shell<P>) -> Vec<copper_core::cloud::CloudFolder> {
    load(shell)
        .groups
        .into_iter()
        .map(|g| copper_core::cloud::CloudFolder {
            id: g.id,
            name: g.name,
            hue: g.hue,
            space: g.space,
            slot: g.slot,
            extra: Default::default(),
        })
        .collect()
}

/// Another device's folders (`Groups.cloudAdopt`): each added or edited by
/// id, those `removed` taken away (their tabs stay, unfiled), folders only
/// this device has kept after. A folder new here arrives shut, as the Mac's
/// imported ones are; open or shut otherwise stays as it was here.
pub fn adopt<P: Platform>(
    shell: &Shell<P>,
    folders: &[copper_core::cloud::CloudFolder],
    removed: &[String],
) {
    let mut file = load(shell);
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let gone = |id: &str| removed.iter().any(|r| same(r, id));
    let mut next: Vec<TabGroup> = folders
        .iter()
        .map(|f| {
            let mut g = file
                .groups
                .iter()
                .find(|g| same(&g.id, &f.id))
                .cloned()
                .unwrap_or_else(|| TabGroup {
                    id: f.id.clone(),
                    collapsed: true,
                    ..Default::default()
                });
            g.name = f.name.clone();
            g.hue = f.hue;
            g.space = f.space.clone();
            g.slot = f.slot;
            g
        })
        .collect();
    next.extend(
        file.groups
            .iter()
            .filter(|g| !gone(&g.id) && !folders.iter().any(|f| same(&f.id, &g.id)))
            .cloned(),
    );
    if next != file.groups {
        file.groups = next;
        if let Err(e) = shell.store().save(&file) {
            tracing::warn!(error = %e, "could not write groups.json");
            return;
        }
        NAMES.with(|n| n.borrow_mut().take());
    }
    if !removed.is_empty() {
        let filed: Vec<TabId> = shell
            .browser()
            .all_tabs()
            .filter(|t| t.group.as_deref().is_some_and(gone))
            .map(|t| t.id.clone())
            .collect();
        shell.with_browser(|b| {
            for id in &filed {
                b.set_group(id, None);
            }
        });
    }
    crate::view::ShellView::refresh(shell.view(), shell, &crate::view::Refresh::spaces());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taken_out_it_goes_under_the_outermost_folder_in_its_block() {
        let w = Some("Work");
        let docs = Some("Work › Docs");
        // a, then Work: b, Work › Docs: c, Work: d; Today: e in Work.
        let row = [(true, None), (true, w), (true, docs), (true, w), (false, w)];
        // c, in the inner folder, goes under d: out of both.
        assert_eq!(under_folder(&row, 2), Some(3));
        // d is already the folder's last: it stays.
        assert_eq!(under_folder(&row, 3), None);
        // e's Work in Today is its own run.
        assert_eq!(under_folder(&row, 4), None);
        // A loose tab has no folder to leave.
        assert_eq!(under_folder(&row, 0), None);
    }

    #[test]
    fn a_dropped_pairs_folder_is_named_by_their_site() {
        let n = |a: &str, b: &str| drop_name(&[a.to_string(), b.to_string()]);
        assert_eq!(n("mail.google.com", "calendar.google.com"), "Google");
        assert_eq!(n("github.com", "linear.app"), "Github & Linear");
        assert_eq!(n("www.github.com", ""), "Github");
        assert_eq!(n("", ""), "New Folder");
    }

    #[test]
    fn renaming_takes_the_folders_inside_along() {
        let g = |id: &str, name: &str| TabGroup {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        };
        let mut groups = vec![g("M", "Misc"), g("L", "Misc › lula"), g("X", "Miscellany")];
        renamed(&mut groups, "m", "Odds");
        let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Odds", "Odds › lula", "Miscellany"]);
        // Two of one name: only the one renamed.
        let mut twins = vec![g("A", "Work"), g("B", "Work"), g("C", "Work › Docs")];
        renamed(&mut twins, "A", "Job");
        let names: Vec<&str> = twins.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Job", "Work", "Work › Docs"]);
    }

    #[test]
    fn in_a_folder_or_one_inside_it() {
        let groups = [
            TabGroup {
                id: "W".into(),
                name: "Work".into(),
                ..Default::default()
            },
            TabGroup {
                id: "D".into(),
                name: "Work › Docs".into(),
                ..Default::default()
            },
        ];
        assert!(in_folder(&groups, Some("d"), "W"));
        assert!(in_folder(&groups, Some("W"), "w"));
        assert!(!in_folder(&groups, Some("W"), "D"));
        assert!(!in_folder(&groups, None, "W"));
    }
}
