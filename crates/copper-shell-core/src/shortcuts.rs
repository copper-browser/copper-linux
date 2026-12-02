//! Every command's key in one table you can change (Mac
//! `Fork/Shortcuts.swift`, copper-browser/Copper#224).
//!
//! The platform names its commands and their default keys ([`Keymap`]);
//! your own keys ride over them in the `shortcuts` setting (command id →
//! `Ctrl+Alt+U`, or `""` for none; only what differs from the defaults,
//! [`copper_core::settings::keys::SHORTCUTS`]). Command ids are the Mac's
//! `MenuCommand` ids (`newTab`, `split`), its titles and menus are the
//! Mac's ([`COMMANDS`]). The keys are written the way Windows and Linux
//! write them: `Ctrl`, `Alt`, `Shift`, then the key.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

/// A key and the modifiers held with it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Combo {
    /// One character, uppercased (`T`, `,`, `[`), or a named key (`Left`,
    /// `PgDn`, `F5`, `Space`).
    pub key: String,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// Keys with a name rather than a character.
const NAMED: [&str; 16] = [
    "Left",
    "Right",
    "Up",
    "Down",
    "Home",
    "End",
    "PgUp",
    "PgDn",
    "Backspace",
    "Del",
    "Ins",
    "Enter",
    "Esc",
    "Tab",
    "Space",
    "Menu",
];

impl Combo {
    pub fn new(key: &str, ctrl: bool, alt: bool, shift: bool) -> Combo {
        let key = if key.chars().count() == 1 {
            key.to_uppercase()
        } else {
            key.to_string()
        };
        Combo {
            key,
            ctrl,
            alt,
            shift,
        }
    }

    /// `Ctrl+Alt+Shift+K` back to a combo; `None` for `""` or anything that
    /// isn't one. The modifiers may come in any order and case.
    pub fn parse(text: &str) -> Option<Combo> {
        let (mut ctrl, mut alt, mut shift) = (false, false, false);
        let mut rest = text.trim();
        loop {
            let lower = rest.to_ascii_lowercase();
            let cut = if lower.starts_with("ctrl+") {
                ctrl = true;
                5
            } else if lower.starts_with("alt+") {
                alt = true;
                4
            } else if lower.starts_with("shift+") {
                shift = true;
                6
            } else {
                break;
            };
            rest = &rest[cut..];
        }
        let key = Self::key_name(rest)?;
        Some(Combo::new(&key, ctrl, alt, shift))
    }

    /// The table's word for a key, or `None` when it isn't one.
    fn key_name(text: &str) -> Option<String> {
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if !c.is_whitespace() && !c.is_control() => {
                return Some(c.to_uppercase().collect());
            }
            (None, _) => return None,
            _ => {}
        }
        if let Some(n) = NAMED.iter().find(|n| n.eq_ignore_ascii_case(text)) {
            return Some((*n).to_string());
        }
        let f = text.strip_prefix(['F', 'f'])?;
        let n: u8 = f.parse().ok()?;
        ((1..=24).contains(&n) && f == n.to_string()).then(|| format!("F{n}"))
    }

    /// A function key (`F5`), which may stand without a modifier.
    pub fn is_function_key(&self) -> bool {
        self.key.len() > 1 && self.key.starts_with('F') && self.key[1..].parse::<u8>().is_ok()
    }
}

impl fmt::Display for Combo {
    /// `Ctrl+Alt+Shift+K`: the order Windows' own menus use.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        f.write_str(&self.key)
    }
}

/// One of the Mac's menu commands: its id, words and menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    /// The Mac's `MenuCommand` raw value (`newTab`).
    pub id: &'static str,
    pub title: &'static str,
    /// The menu it lives in, as Settings › Shortcuts groups them.
    pub menu: &'static str,
    /// Other words Settings search finds it by.
    pub words: &'static [&'static str],
}

const fn cmd(id: &'static str, title: &'static str, menu: &'static str) -> Command {
    Command {
        id,
        title,
        menu,
        words: &[],
    }
}

const fn cmdw(
    id: &'static str,
    title: &'static str,
    menu: &'static str,
    words: &'static [&'static str],
) -> Command {
    Command {
        id,
        title,
        menu,
        words,
    }
}

/// The menus, in order (`MenuCommand.menus`).
pub const MENUS: [&str; 9] = [
    "File",
    "Edit",
    "View",
    "Tabs",
    "Bookmarks",
    "History",
    "Spaces",
    "Groups",
    "Copper",
];

/// Every Mac menu command that can have a key, in menu order
/// (`MenuCommand.allCases`, `title`, `menu`, `words`).
pub const COMMANDS: &[Command] = &[
    // File
    cmd("newTab", "New Tab", "File"),
    cmd("newWindow", "New Window", "File"),
    cmdw(
        "newLittle",
        "New Little Copper Window",
        "File",
        &["little arc", "small window", "mini window"],
    ),
    cmdw(
        "newPrivateTab",
        "New Private Tab",
        "File",
        &["private browsing", "incognito"],
    ),
    cmdw("newCanvas", "New Canvas", "File", &["whiteboard", "board"]),
    cmd("reopenTab", "Reopen Closed Tab", "File"),
    cmdw(
        "openAddress",
        "Open Address…",
        "File",
        &["address", "location", "url bar", "omnibox"],
    ),
    cmd("closeTab", "Close Tab", "File"),
    cmd("share", "Share…", "File"),
    cmd("print", "Print…", "File"),
    // Edit
    cmd("find", "Find on Page…", "Edit"),
    cmd("findNext", "Find Next", "Edit"),
    cmd("findPrevious", "Find Previous", "Edit"),
    // View
    cmdw(
        "tabsInSidebar",
        "Show Tabs in Sidebar",
        "View",
        &["toggle sidebar", "vertical tabs"],
    ),
    cmdw(
        "foldSidebar",
        "Hide Sidebar",
        "View",
        &["collapse", "focus mode"],
    ),
    cmdw(
        "sidebarRight",
        "Sidebar on the Right",
        "View",
        &["sidebar position", "right side", "flip sidebar"],
    ),
    cmd("reload", "Reload Page", "View"),
    cmdw(
        "hardReload",
        "Hard Reload",
        "View",
        &["refresh", "clear cache reload"],
    ),
    cmdw(
        "readingMode",
        "Reading Mode",
        "View",
        &["reader", "reader mode"],
    ),
    cmd("translate", "Translate Page", "View"),
    cmd("neverTranslate", "Never Translate This Site", "View"),
    cmdw(
        "inspect",
        "Inspect Element",
        "View",
        &["web inspector", "devtools", "developer tools"],
    ),
    cmdw(
        "floatVideo",
        "Float Video",
        "View",
        &["picture in picture", "pip"],
    ),
    cmdw(
        "hideElements",
        "Hide Elements…",
        "View",
        &["zap", "hide element", "block element"],
    ),
    cmd("hiddenOnSite", "Hidden on This Site…", "View"),
    cmd("zoomIn", "Zoom In", "View"),
    cmd("zoomOut", "Zoom Out", "View"),
    cmd("actualSize", "Actual Size", "View"),
    cmd("moveIn", "Move in from Another Browser…", "View"),
    cmdw(
        "split",
        "Split View",
        "View",
        &["split screen", "side by side"],
    ),
    cmd("flipPanes", "Flip Panes", "View"),
    cmd("rotatePanes", "Stack Panes", "View"),
    cmd("evenPanes", "Make Panes Even", "View"),
    cmd("separatePanes", "Separate All Panes", "View"),
    cmd("agent", "Agent", "View"),
    cmd("askPage", "Ask About This Page", "View"),
    cmdw("canvas", "Canvas", "View", &["whiteboard", "board"]),
    cmd("driverTimeline", "Driver Timeline", "View"),
    cmd("closePanes", "Close All Panes", "View"),
    // Tabs
    cmd("back", "Back", "Tabs"),
    cmd("forward", "Forward", "Tabs"),
    cmd("nextTab", "Next Tab", "Tabs"),
    cmd("previousTab", "Previous Tab", "Tabs"),
    cmdw(
        "searchTabs",
        "Search Tabs…",
        "Tabs",
        &["command bar", "tab search", "palette", "switch tab"],
    ),
    cmd("pinTab", "Pin or Unpin Tab", "Tabs"),
    cmdw("duplicateTab", "Duplicate Tab", "Tabs", &["copy tab"]),
    cmdw(
        "copyAddress",
        "Copy Address",
        "Tabs",
        &["copy url", "copy link"],
    ),
    cmd("copyMarkdown", "Copy as Markdown", "Tabs"),
    cmd("copyHighlight", "Copy Link to Highlight", "Tabs"),
    cmd("pasteAndGo", "Paste and Go", "Tabs"),
    cmd("closeOtherTabs", "Close Other Tabs", "Tabs"),
    cmdw("clearTabs", "Clear Tabs", "Tabs", &["close tabs", "tidy"]),
    cmdw("cleanUp", "Clean Up Tabs", "Tabs", &["close tabs", "tidy"]),
    cmd("stopSound", "Stop Sound in Tab", "Tabs"),
    // Bookmarks
    cmdw(
        "addBookmark",
        "Add This Page",
        "Bookmarks",
        &["bookmark this page"],
    ),
    cmd("showBookmarks", "Show Bookmarks…", "Bookmarks"),
    // History
    cmd("history", "Show History…", "History"),
    cmd("downloads", "Downloads…", "History"),
    cmd("downloadsFolder", "Open Downloads Folder", "History"),
    cmd("clearHistory", "Clear History", "History"),
    // Spaces
    cmd("newSpace", "New Space", "Spaces"),
    cmd("previousSpace", "Previous Space", "Spaces"),
    cmd("nextSpace", "Next Space", "Spaces"),
    // Groups
    cmd("newGroup", "New Group from This Tab", "Groups"),
    cmd("removeFromGroup", "Remove from Group", "Groups"),
    // Copper
    cmdw("settings", "Settings…", "Copper", &["preferences"]),
    cmd("welcome", "Welcome…", "Copper"),
    cmd("passwords", "Passwords…", "Copper"),
    cmd("searchAccounts", "Search Accounts…", "Copper"),
    cmd("feedback", "Send Feedback…", "Copper"),
];

/// The Mac's command `id`, if there is one.
pub fn command(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// What a platform can rebind: the commands it runs, each with its
/// default key (or none), in [`COMMANDS`] order, and the keys no command
/// may have (the system's, Copper's fixed ones) with whose they are.
#[derive(Clone, Debug, Default)]
pub struct Keymap {
    pub commands: Vec<(&'static Command, Option<Combo>)>,
    pub reserved: Vec<(Combo, &'static str)>,
}

impl Keymap {
    /// From `(id, default key)` pairs (`""`: none) and `(key, whose)`
    /// pairs. Ids that aren't the Mac's are left out, and the commands are
    /// put in the Mac's menu order.
    pub fn new(defaults: &[(&str, &str)], reserved: &[(&str, &'static str)]) -> Keymap {
        let mut commands: Vec<(&'static Command, Option<Combo>)> = defaults
            .iter()
            .filter_map(|(id, key)| Some((command(id)?, Combo::parse(key))))
            .collect();
        commands.sort_by_key(|(c, _)| COMMANDS.iter().position(|x| x.id == c.id));
        commands.dedup_by_key(|(c, _)| c.id);
        let reserved = reserved
            .iter()
            .filter_map(|(k, what)| Some((Combo::parse(k)?, *what)))
            .collect();
        Keymap { commands, reserved }
    }

    /// The default key of `id`.
    pub fn standard(&self, id: &str) -> Option<&Combo> {
        self.commands
            .iter()
            .find(|(c, _)| c.id == id)
            .and_then(|(_, k)| k.as_ref())
    }

    fn reserved_for(&self, combo: &Combo) -> Option<&'static str> {
        self.reserved
            .iter()
            .find(|(k, _)| k == combo)
            .map(|(_, w)| *w)
    }
}

/// What stands in the way of a key (`ShortcutTable.Problem`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// A plain key would be taken from every text field.
    NeedsModifier,
    /// The system's, or one of Copper's keys that isn't a command here.
    Reserved(&'static str),
    /// Another command's.
    Taken(&'static str),
}

/// The table at one moment: the defaults with your own keys over them.
#[derive(Clone, Debug)]
pub struct Table {
    overrides: BTreeMap<String, String>,
    bound: HashMap<&'static str, Combo>,
    holders: HashMap<Combo, &'static str>,
    standard: HashMap<&'static str, Option<Combo>>,
}

impl Table {
    pub fn new(map: &Keymap, overrides: BTreeMap<String, String>) -> Table {
        let mut bound = HashMap::new();
        let mut holders = HashMap::new();
        // Yours first; then each default nobody has taken with a key of
        // their own.
        for (c, _) in &map.commands {
            let Some(combo) = overrides.get(c.id).and_then(|t| Combo::parse(t)) else {
                continue;
            };
            if holders.contains_key(&combo) {
                continue;
            }
            holders.insert(combo.clone(), c.id);
            bound.insert(c.id, combo);
        }
        for (c, std) in &map.commands {
            if overrides.contains_key(c.id) {
                continue;
            }
            let Some(combo) = std else { continue };
            if holders.contains_key(combo) {
                continue;
            }
            holders.insert(combo.clone(), c.id);
            bound.insert(c.id, combo.clone());
        }
        let standard = map
            .commands
            .iter()
            .map(|(c, k)| (c.id, k.clone()))
            .collect();
        Table {
            overrides,
            bound,
            holders,
            standard,
        }
    }

    /// Only what differs from the defaults, as kept in the setting.
    pub fn overrides(&self) -> &BTreeMap<String, String> {
        &self.overrides
    }

    /// The key `id` has now.
    pub fn combo(&self, id: &str) -> Option<&Combo> {
        self.bound.get(id)
    }

    /// The command holding `combo`.
    pub fn command(&self, combo: &Combo) -> Option<&'static str> {
        self.holders.get(combo).copied()
    }

    /// Whether `id` is off its default.
    pub fn is_changed(&self, id: &str) -> bool {
        self.standard
            .get(id)
            .is_some_and(|s| s.as_ref() != self.bound.get(id))
    }

    /// Whether `id` was given no key at all (`""`).
    pub fn is_cleared(&self, id: &str) -> bool {
        self.overrides.get(id).is_some_and(String::is_empty)
    }

    /// What stands in the way of giving `id` the key `combo`; `None` when
    /// nothing does (or `combo` is none).
    pub fn check(&self, map: &Keymap, combo: Option<&Combo>, id: &str) -> Option<Problem> {
        let combo = combo?;
        if !combo.ctrl && !combo.alt && !combo.is_function_key() {
            return Some(Problem::NeedsModifier);
        }
        if let Some(what) = map.reserved_for(combo) {
            return Some(Problem::Reserved(what));
        }
        match self.holders.get(combo) {
            Some(holder) if *holder != id => Some(Problem::Taken(holder)),
            _ => None,
        }
    }

    /// The overrides once `id` has `combo` (`None`: no key). Whoever held
    /// that key loses it; a command back on its own default isn't written
    /// down.
    pub fn setting(&self, id: &str, combo: Option<&Combo>) -> BTreeMap<String, String> {
        let mut next = self.overrides.clone();
        if let Some(c) = combo
            && let Some(holder) = self.holders.get(c)
            && *holder != id
        {
            next.insert(holder.to_string(), String::new());
        }
        let standard = self.standard.get(id).cloned().flatten();
        if combo == standard.as_ref() {
            next.remove(id);
        } else {
            next.insert(
                id.to_string(),
                combo.map(ToString::to_string).unwrap_or_default(),
            );
        }
        next
    }
}

/// What the last keys ran into, on the row they were for (`Shortcuts.Note`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: &'static str,
    pub combo: Option<Combo>,
    pub problem: Problem,
}

impl Note {
    /// The line under the row.
    pub fn text(&self) -> String {
        let keys = self.combo.as_ref().map(ToString::to_string);
        match &self.problem {
            Problem::NeedsModifier => format!(
                "Add Ctrl or Alt to {}",
                keys.as_deref().unwrap_or("the key")
            ),
            Problem::Reserved(what) => {
                format!("{} is {what} — try another", keys.unwrap_or_default())
            }
            Problem::Taken(holder) => format!(
                "{} is {}’s. Replace it?",
                keys.unwrap_or_default(),
                command(holder).map_or(*holder, |c| c.title)
            ),
        }
    }
}

/// Settings › Shortcuts' recorder: the row waiting for keys, and what the
/// last keys ran into (`Shortcuts.recording`, `note`). Each change that
/// moves a key hands back the overrides to keep.
#[derive(Clone, Debug, Default)]
pub struct Recorder {
    pub recording: Option<&'static str>,
    pub note: Option<Note>,
}

impl Recorder {
    /// Listen for `id`'s new keys.
    pub fn record(&mut self, id: &str) {
        self.note = None;
        self.recording = command(id).map(|c| c.id);
    }

    /// Stop listening, forget the question.
    pub fn dismiss(&mut self) {
        self.note = None;
        self.recording = None;
    }

    /// Give `id` the key `combo` (`None`: none), unless something stands
    /// in the way: another command's key asks first ([`Recorder::replace`]),
    /// a key no command may have keeps the row listening for a better one.
    pub fn propose(
        &mut self,
        map: &Keymap,
        table: &Table,
        combo: Option<Combo>,
        id: &str,
    ) -> Option<BTreeMap<String, String>> {
        let id = command(id)?.id;
        if let Some(problem) = table.check(map, combo.as_ref(), id) {
            if matches!(problem, Problem::Taken(_)) {
                self.recording = None;
            }
            self.note = Some(Note { id, combo, problem });
            return None;
        }
        self.dismiss();
        Some(table.setting(id, combo.as_ref()))
    }

    /// The asked-about key goes to the row that asked; its holder has none.
    pub fn replace(&mut self, table: &Table) -> Option<BTreeMap<String, String>> {
        let note = self.note.take()?;
        if !matches!(note.problem, Problem::Taken(_)) {
            self.note = Some(note);
            return None;
        }
        Some(table.setting(note.id, note.combo.as_ref()))
    }

    /// `id` back on its default (asking, if another command took it).
    pub fn reset(
        &mut self,
        map: &Keymap,
        table: &Table,
        id: &str,
    ) -> Option<BTreeMap<String, String>> {
        self.propose(map, table, map.standard(id).cloned(), id)
    }

    /// Every key back on its default.
    pub fn reset_all(&mut self) -> BTreeMap<String, String> {
        self.dismiss();
        BTreeMap::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows' defaults (a sample in the shape `copper-win`'s keymap uses).
    fn keymap() -> Keymap {
        Keymap::new(
            &[
                ("newTab", "Ctrl+T"),
                ("closeTab", "Ctrl+W"),
                ("duplicateTab", ""),
                ("reload", "Ctrl+R"),
                ("agent", "Ctrl+E"),
                ("split", "Ctrl+Shift+D"),
                ("findPrevious", "Ctrl+Shift+G"),
                ("previousSpace", "Ctrl+Alt+Left"),
                ("zoomIn", "Ctrl+="),
                ("pinTab", ""),
                ("notAMacCommand", "Ctrl+J"),
            ],
            &[
                ("Ctrl+C", "Copy"),
                ("Ctrl+3", "tab 3"),
                ("Ctrl+Tab", "the next tab"),
                ("Alt+F4", "Close Window"),
            ],
        )
    }

    #[test]
    fn every_default_is_unique_legal_and_bound() {
        let map = keymap();
        let table = Table::new(&map, BTreeMap::new());
        let mut seen: HashMap<Combo, &str> = HashMap::new();
        for (c, std) in &map.commands {
            let Some(combo) = std else { continue };
            assert!(seen.insert(combo.clone(), c.id).is_none(), "{combo}");
            assert_eq!(table.check(&map, Some(combo), c.id), None, "{}", c.id);
            assert_eq!(table.combo(c.id), Some(combo));
            assert_eq!(table.command(combo), Some(c.id));
            assert!(!table.is_changed(c.id));
        }
        // Only the Mac's commands, in its menu order.
        assert!(map.commands.iter().all(|(c, _)| c.id != "notAMacCommand"));
        let order: Vec<&str> = map.commands.iter().map(|(c, _)| c.id).collect();
        assert_eq!(order[..3], ["newTab", "closeTab", "findPrevious"]);
        assert!(
            COMMANDS
                .iter()
                .all(|c| MENUS.contains(&c.menu) && !c.title.is_empty())
        );
        let mut ids: Vec<&str> = COMMANDS.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len(), "ids are unique");
        assert_eq!(command("split").map(|c| c.title), Some("Split View"));
        assert_eq!(
            command("sidebarRight").map(|c| c.title),
            Some("Sidebar on the Right")
        );
    }

    #[test]
    fn text_round_trips_in_windows_order() {
        let combo = Combo::parse("shift+alt+ctrl+c").unwrap();
        assert_eq!(combo.key, "C");
        assert!(combo.ctrl && combo.alt && combo.shift);
        assert_eq!(combo.to_string(), "Ctrl+Alt+Shift+C");
        for text in [
            "Ctrl+Shift+D",
            "Ctrl+Alt+Left",
            "Ctrl+=",
            "Ctrl+,",
            "Alt+F5",
            "Ctrl+Space",
            "Ctrl+Shift+]",
            "F11",
            "Ctrl++",
        ] {
            assert_eq!(
                Combo::parse(text).map(|c| c.to_string()).as_deref(),
                Some(text)
            );
        }
        assert_eq!(Combo::parse(""), None);
        assert_eq!(Combo::parse("Ctrl+"), None);
        assert_eq!(Combo::parse("Ctrl+AB"), None);
        assert_eq!(Combo::parse("Ctrl+F25"), None);
        assert_eq!(Combo::parse("Ctrl+F05"), None);
        assert_eq!(Combo::parse("ctrl+pgdn").unwrap().key, "PgDn");
        assert!(Combo::parse("F12").unwrap().is_function_key());
        assert!(!Combo::parse("Ctrl+F").unwrap().is_function_key());
    }

    #[test]
    fn a_rebinding_moves_the_key_and_frees_the_old_one() {
        let map = keymap();
        let table = Table::new(&map, BTreeMap::new());
        let new = Combo::parse("Ctrl+Alt+U").unwrap();
        assert_eq!(table.check(&map, Some(&new), "newTab"), None);
        let moved = Table::new(&map, table.setting("newTab", Some(&new)));
        assert_eq!(
            moved.overrides(),
            &BTreeMap::from([("newTab".to_string(), "Ctrl+Alt+U".to_string())])
        );
        assert_eq!(moved.command(&new), Some("newTab"));
        assert_eq!(moved.command(&Combo::parse("Ctrl+T").unwrap()), None);
        assert!(moved.is_changed("newTab"));
        // Back on its own key, nothing is written down.
        let back = moved.setting("newTab", Combo::parse("Ctrl+T").as_ref());
        assert!(Table::new(&map, back).overrides().is_empty());
        // No key at all.
        let none = Table::new(&map, table.setting("closeTab", None));
        assert_eq!(none.overrides()["closeTab"], "");
        assert_eq!(none.combo("closeTab"), None);
        assert!(none.is_cleared("closeTab"));
        assert_eq!(none.command(&Combo::parse("Ctrl+W").unwrap()), None);
        // A command with no key can get one.
        let dup = Table::new(&map, table.setting("duplicateTab", Some(&new)));
        assert_eq!(dup.combo("duplicateTab"), Some(&new));
        assert!(dup.is_changed("duplicateTab"));
    }

    #[test]
    fn a_key_another_command_holds_asks_then_moves() {
        let map = keymap();
        let table = Table::new(&map, BTreeMap::new());
        let agent = Combo::parse("Ctrl+E").unwrap();
        assert_eq!(
            table.check(&map, Some(&agent), "reload"),
            Some(Problem::Taken("agent"))
        );
        let taken = Table::new(&map, table.setting("reload", Some(&agent)));
        assert_eq!(taken.command(&agent), Some("reload"));
        assert_eq!(taken.combo("agent"), None);
        assert_eq!(
            taken.overrides(),
            &BTreeMap::from([
                ("agent".to_string(), String::new()),
                ("reload".to_string(), "Ctrl+E".to_string()),
            ])
        );
        // Resetting the agent asks for Ctrl+E back from Reload.
        assert_eq!(
            taken.check(&map, map.standard("agent"), "agent"),
            Some(Problem::Taken("reload"))
        );
        // A key of yours wins over a default nobody moved.
        let shadow = Table::new(
            &map,
            BTreeMap::from([("reload".to_string(), "Ctrl+T".to_string())]),
        );
        assert_eq!(
            shadow.command(&Combo::parse("Ctrl+T").unwrap()),
            Some("reload")
        );
        assert_eq!(shadow.combo("newTab"), None);
    }

    #[test]
    fn plain_and_reserved_keys_are_refused() {
        let map = keymap();
        let table = Table::new(&map, BTreeMap::new());
        let check = |t: &str| table.check(&map, Combo::parse(t).as_ref(), "reload");
        assert_eq!(check("X"), Some(Problem::NeedsModifier));
        assert_eq!(check("Shift+X"), Some(Problem::NeedsModifier));
        assert_eq!(check("F5"), None);
        assert_eq!(check("Alt+C"), None, "Alt alone, as Ardia allows ⌥");
        assert_eq!(check("Ctrl+C"), Some(Problem::Reserved("Copy")));
        assert_eq!(check("Ctrl+3"), Some(Problem::Reserved("tab 3")));
        assert_eq!(check("Ctrl+Tab"), Some(Problem::Reserved("the next tab")));
        assert_eq!(check("Alt+F4"), Some(Problem::Reserved("Close Window")));
        assert_eq!(table.check(&map, None, "reload"), None);
    }

    #[test]
    fn the_recorder_asks_replaces_and_resets() {
        let map = keymap();
        let mut table = Table::new(&map, BTreeMap::new());
        let mut rec = Recorder::default();
        rec.record("reload");
        assert_eq!(rec.recording, Some("reload"));
        // A plain key: the row keeps listening, and says why.
        assert!(
            rec.propose(&map, &table, Combo::parse("X"), "reload")
                .is_none()
        );
        assert_eq!(rec.recording, Some("reload"));
        assert_eq!(
            rec.note.as_ref().map(Note::text).as_deref(),
            Some("Add Ctrl or Alt to X")
        );
        // A reserved key: still listening.
        assert!(
            rec.propose(&map, &table, Combo::parse("Ctrl+C"), "reload")
                .is_none()
        );
        assert_eq!(
            rec.note.as_ref().map(Note::text).as_deref(),
            Some("Ctrl+C is Copy — try another")
        );
        // Another command's key: stops to ask.
        assert!(
            rec.propose(&map, &table, Combo::parse("Ctrl+E"), "reload")
                .is_none()
        );
        assert_eq!(rec.recording, None);
        assert_eq!(
            rec.note.as_ref().map(Note::text).as_deref(),
            Some("Ctrl+E is Agent’s. Replace it?")
        );
        let next = rec.replace(&table).expect("replaced");
        table = Table::new(&map, next);
        assert_eq!(
            table.combo("reload").map(ToString::to_string).as_deref(),
            Some("Ctrl+E")
        );
        assert_eq!(table.combo("agent"), None);
        assert!(rec.note.is_none());
        // Reset Reload: Ctrl+R is free, so it goes straight back.
        let next = rec.reset(&map, &table, "reload").expect("reset");
        table = Table::new(&map, next);
        assert_eq!(
            table.combo("reload").map(ToString::to_string).as_deref(),
            Some("Ctrl+R")
        );
        // Reset All.
        assert!(rec.reset_all().is_empty());
        // A good key goes straight in.
        rec.record("duplicateTab");
        let next = rec
            .propose(&map, &table, Combo::parse("Ctrl+Alt+U"), "duplicateTab")
            .unwrap();
        assert_eq!(next["duplicateTab"], "Ctrl+Alt+U");
        assert_eq!(rec.recording, None);
        // Unknown ids are nobody's.
        rec.record("nope");
        assert_eq!(rec.recording, None);
    }
}
