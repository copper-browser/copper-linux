//! Settings, keyed exactly like the Mac's `UserDefaults` (Mac: `Prefs.swift`,
//! `Shield.swift`, `Sleep.swift`, `Fork/Sections.swift`,
//! `Fork/Cloud/CloudMerge.swift` `CloudSettingsKeys`).
//!
//! Linux and Windows have no `UserDefaults`, so the same keys live in one
//! flat JSON object, `$XDG_CONFIG_HOME/copper/settings.json` (Windows:
//! `%LOCALAPPDATA%\Copper\Data\settings.json`;
//! [`crate::store::DataFile::Settings`]).
//! Keys this build does not know survive untouched. Typed accessors apply
//! the Mac's defaults; the cloud `settings` document carries the
//! [`CLOUD_SETTINGS_KEYS`] subset as strings.
//!
//! Linux-only keys (ignored by a Mac): `search.engine`.

use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Mac setting keys.
pub mod keys {
    /// `light` | `dark` | `system`. Default `light`.
    pub const LOOK: &str = "look";
    /// Tabs down the left (true) or across the top (false). Default false;
    /// legacy `manner == "side"` means true.
    pub const SIDEBAR: &str = "sidebar";
    /// Legacy layout key read when `sidebar` is absent.
    pub const MANNER: &str = "manner";
    /// Column width in points.
    pub const SIDEBAR_WIDTH: &str = "sidebar.width";
    /// The column down the right edge instead of the left. Default false;
    /// synced (Mac `Preferences.sideRight`, copper-browser/Copper#228).
    pub const SIDEBAR_RIGHT: &str = "sidebar.right";
    /// `small` | `standard` | `large`: how big the chrome is drawn
    /// ([`super::InterfaceSize`]). Default `standard`.
    pub const INTERFACE_SIZE: &str = "interface.size";
    /// `none` | `thin` | `standard`: the margin round the page
    /// ([`super::PageFrameSize`]). Default `standard`.
    pub const PAGE_FRAME: &str = "page.frame";
    /// Your own keys for commands: an object of command id (the Mac's
    /// `MenuCommand` ids, `newTab`) → the key (`Ctrl+Shift+T` here, `⇧⌘T`
    /// on the Mac), or `""` for none. Only what differs from the defaults
    /// is written (Mac `Fork/Shortcuts.swift`, copper-browser/Copper#224).
    /// Not synced: each platform writes its own keys.
    pub const SHORTCUTS: &str = "shortcuts";
    /// Retired: tabs always wear the site's own icon (a globe until it
    /// lands), as on the Mac (copper-browser/Copper#181). A stored value is
    /// not read, but the key still marks an install older than `welcomed`.
    pub const GLYPH: &str = "glyph";
    /// `row` | `recent`. Default `row`.
    pub const TABS_SWITCHING: &str = "tabs.switching";
    /// `system` | `natural` | `inverted`. Default `system`.
    pub const SPACES_SWIPE: &str = "spaces.swipe";
    /// Put idle tabs to sleep. Default true.
    pub const TABS_SLEEP: &str = "tabs.sleep";
    /// Seconds before an idle tab sleeps (0/absent = 1800).
    pub const SLEEP_AFTER: &str = "sleep.after";
    /// How many pages stay loaded however long they are left (0/absent:
    /// from the computer's memory). For measurements, as on the Mac.
    pub const SLEEP_KEEP: &str = "sleep.keep";
    /// Megabytes over which a page left half an hour sleeps whatever the
    /// budget says (0/absent: a thirty-second of memory, at least 500).
    pub const SLEEP_HEAVY: &str = "sleep.heavy";
    /// Megabytes the pages that may sleep keep between them (0/absent: a
    /// sixteenth of memory, at least 1024).
    pub const SLEEP_BUDGET: &str = "sleep.budget";
    /// Let big pins sleep. Default true (Mac `PinsAwake.bigPinsSleep`).
    pub const PINS_SLEEP: &str = "pins.sleep";
    /// Seconds a big pin is left before it may sleep (0/absent = 7200).
    pub const PINS_SLEEP_AFTER: &str = "pins.sleep.after";
    /// Megabytes over which a pin is big (0/absent = 300).
    pub const PINS_SLEEP_MB: &str = "pins.sleep.mb";
    /// Ad blocker on. Default true.
    pub const SHIELD: &str = "shield";
    /// Hosts the ad blocker is off for, sorted.
    pub const SHIELD_PAUSED: &str = "shield.paused";
    /// `shield.<kind>`: one kind of block list on (`ads`, `trackers`,
    /// `cookies`, `regional`, `custom`). Default true (Mac
    /// `ShieldLists.isOn`).
    pub const SHIELD_KIND_PREFIX: &str = "shield.";
    /// Your own filters, as typed (Mac `ShieldLists.rulesKey`).
    pub const SHIELD_CUSTOM_RULES: &str = "shield.custom.rules";
    /// Your own filter list's address (Mac `ShieldLists.urlKey`).
    pub const SHIELD_CUSTOM_URL: &str = "shield.custom.url";
    /// The anonymous daily ping. Default true (Mac `Preferences.pings`).
    pub const PING: &str = "ping";
    /// `yyyy-MM-dd` (UTC) of the last ping the server took.
    pub const PING_LAST: &str = "ping.last";
    /// The Mac's own keychain passkeys (not on Linux or Windows; never
    /// synced). Bitwarden passkeys are `bitwarden.passkeys`
    /// (copper-shell-core `forms::keys::BW_PASSKEYS`).
    pub const PASSKEYS: &str = "passkeys";
    /// Download folder path.
    pub const DOWNLOADS: &str = "downloads";
    /// Ask where to save each download. Default false.
    pub const DOWNLOADS_ASK: &str = "downloads.ask";
    /// Offer to save passwords. Default true.
    pub const PASSWORDS_SAVE: &str = "passwords.save";
    /// Fill saved passwords. Default true.
    pub const PASSWORDS_FILL: &str = "passwords.fill";
    /// Fill a two-step code on its own, right after a picked sign-in.
    /// Default true.
    pub const PASSWORDS_CODES: &str = "passwords.codes";
    /// Fill identities, cards, fields too. Default true.
    pub const AUTOFILL_EVERYTHING: &str = "autofill.everything";
    /// Where new passwords go.
    pub const PASSWORDS_BACKEND: &str = "passwords.backend";
    /// The welcome has been shown.
    pub const WELCOMED: &str = "welcomed";
    /// Spelling correction in pages. Default false.
    pub const AUTOCORRECT: &str = "autocorrect";
    /// `h12` | `h24` | `h48` | `never`. Default `h24`.
    pub const SECTIONS_ARCHIVE: &str = "sections.archive";
    /// `zoom.<host>`: a site's zoom (number; absent = 100%; Mac
    /// `Tab.rememberZoom`, host as `URL.host()` gives it, `www.` and all).
    /// Not synced (not in `CloudSettingsKeys` on the Mac).
    pub const ZOOM_PREFIX: &str = "zoom.";
    /// Last open settings page.
    pub const SETTINGS_PAGE: &str = "settings.page";
    /// The morning page's address (Mac `Fork/DailyPage.swift`); empty or
    /// absent is off, the default.
    pub const DAILY_URL: &str = "daily.url";
    /// The hour (0–23, local) the morning page's day turns over. Default 3.
    pub const DAILY_HOUR: &str = "daily.hour";
    /// When the morning page last opened (Unix seconds).
    pub const DAILY_SHOWN: &str = "daily.shown";
    /// The search engine's id (`SearchEngines.key`; see
    /// [`crate::search::ENGINES`], or `custom`).
    pub const SEARCH_ENGINE: &str = "search.engine";
    /// The custom engine's address, `%s` where the words go
    /// (`SearchEngines.customKey`).
    pub const SEARCH_CUSTOM: &str = "search.custom";
    /// Search suggestions while typing in `Ctrl+T`; on unless turned off
    /// (`SearchEngines.suggestKey`).
    pub const SEARCH_SUGGEST: &str = "search.suggest";
}

/// The keys the cloud `settings` document may carry (`CloudSettingsKeys.allowed`).
pub const CLOUD_SETTINGS_KEYS: [&str; 9] = [
    keys::LOOK,
    keys::SIDEBAR,
    keys::SIDEBAR_RIGHT,
    keys::TABS_SWITCHING,
    keys::TABS_SLEEP,
    keys::SPACES_SWIPE,
    keys::SHIELD,
    keys::AUTOCORRECT,
    keys::SECTIONS_ARCHIVE,
];

/// Light, dark, or follow the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    #[default]
    Light,
    Dark,
    System,
}

/// What Ctrl+Tab chooses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabSwitching {
    #[default]
    Row,
    Recent,
}

/// When Today tabs are archived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArchiveAfter {
    H12,
    #[default]
    H24,
    H48,
    Never,
}

/// Settings › General › Interface size (Mac `InterfaceSize`): the column's
/// rows, titles and marks and the tab strip, drawn smaller or larger. Pages
/// keep their own zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InterfaceSize {
    Small,
    #[default]
    Standard,
    Large,
}

impl InterfaceSize {
    pub const ALL: [InterfaceSize; 3] = [Self::Small, Self::Standard, Self::Large];

    /// The chrome's scale: a 14 pt title is 12.25, 14 or 16.1.
    pub fn scale(self) -> f64 {
        match self {
            Self::Small => 0.875,
            Self::Standard => 1.0,
            Self::Large => 1.15,
        }
    }

    /// The word Settings shows.
    pub fn title(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Standard => "Default",
            Self::Large => "Large",
        }
    }
}

/// Settings › General › Page frame (Mac `PageFrameSize`): how much of the
/// space's ground shows round the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageFrameSize {
    /// Edge to edge, square corners.
    Off,
    Thin,
    #[default]
    Standard,
}

impl PageFrameSize {
    pub const ALL: [PageFrameSize; 3] = [Self::Off, Self::Thin, Self::Standard];

    /// The margin round the page, in points: 0, 3 or 7.
    pub fn margin(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Thin => 3.0,
            Self::Standard => 7.0,
        }
    }

    /// The page card's corner: 0, 8 or 11.
    pub fn corner(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Thin => 8.0,
            Self::Standard => 11.0,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Off => "None",
            Self::Thin => "Thin",
            Self::Standard => "Default",
        }
    }
}

/// The column's width: 232 points unless dragged, kept within 176…440
/// (Mac `Metrics.side`, `sideMin`, `sideMax`).
pub const SIDEBAR_WIDTH_DEFAULT: f64 = 232.0;
pub const SIDEBAR_WIDTH_MIN: f64 = 176.0;
pub const SIDEBAR_WIDTH_MAX: f64 = 440.0;

/// Where the tabs are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TabsPosition {
    /// Across the top (Mac `sidebar == false`).
    #[default]
    Top,
    /// Down the left (Mac `sidebar == true`).
    Left,
}

macro_rules! string_enum {
    ($t:ty { $($v:ident = $s:literal),* $(,)? }) => {
        impl $t {
            /// The stored string.
            pub fn as_str(self) -> &'static str {
                match self { $(<$t>::$v => $s),* }
            }
            /// From the stored string.
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some(<$t>::$v),)* _ => None }
            }
        }
    };
}
string_enum!(Look { Light = "light", Dark = "dark", System = "system" });
string_enum!(TabSwitching { Row = "row", Recent = "recent" });
string_enum!(ArchiveAfter { H12 = "h12", H24 = "h24", H48 = "h48", Never = "never" });
string_enum!(InterfaceSize { Small = "small", Standard = "standard", Large = "large" });
string_enum!(PageFrameSize { Off = "none", Thin = "thin", Standard = "standard" });

impl ArchiveAfter {
    /// The window in hours; `None` for never (`Sections.Archive.hours`).
    pub fn hours(self) -> Option<f64> {
        match self {
            ArchiveAfter::H12 => Some(12.0),
            ArchiveAfter::H24 => Some(24.0),
            ArchiveAfter::H48 => Some(48.0),
            ArchiveAfter::Never => None,
        }
    }
}

/// The settings object. Mutations bump [`Settings::generation`]; persist
/// [`Settings::values`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    values: Map<String, Value>,
    generation: u64,
}

impl Settings {
    /// From the file's object.
    pub fn new(values: Map<String, Value>) -> Self {
        Settings {
            values,
            generation: 0,
        }
    }

    /// Every stored key, as written to the file.
    pub fn values(&self) -> &Map<String, Value> {
        &self.values
    }

    /// Bumped on every change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// A raw value.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }

    /// Set a raw value (no-op if unchanged).
    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        let value = value.into();
        if self.values.get(key) != Some(&value) {
            self.values.insert(key.to_string(), value);
            self.generation += 1;
        }
    }

    /// Remove a key.
    pub fn remove(&mut self, key: &str) {
        if self.values.remove(key).is_some() {
            self.generation += 1;
        }
    }

    /// A bool, or `default`. Accepts `"true"`/`"false"` strings and 0/1 too.
    pub fn bool_or(&self, key: &str, default: bool) -> bool {
        match self.values.get(key) {
            Some(Value::Bool(b)) => *b,
            Some(Value::String(s)) if s == "true" || s == "false" => s == "true",
            Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(default),
            _ => default,
        }
    }

    /// A string, if stored as one.
    pub fn string(&self, key: &str) -> Option<&str> {
        self.values.get(key).and_then(Value::as_str)
    }

    /// A number, if stored as one.
    pub fn number(&self, key: &str) -> Option<f64> {
        self.values.get(key).and_then(Value::as_f64)
    }

    /// Light/dark/system (default light).
    pub fn look(&self) -> Look {
        self.string(keys::LOOK)
            .and_then(Look::parse)
            .unwrap_or_default()
    }
    pub fn set_look(&mut self, v: Look) {
        self.set(keys::LOOK, v.as_str());
    }

    /// Tabs on top or on the left.
    pub fn tabs_position(&self) -> TabsPosition {
        let left = match self.values.get(keys::SIDEBAR) {
            Some(_) => self.bool_or(keys::SIDEBAR, false),
            None => self.string(keys::MANNER) == Some("side"),
        };
        if left {
            TabsPosition::Left
        } else {
            TabsPosition::Top
        }
    }
    pub fn set_tabs_position(&mut self, p: TabsPosition) {
        self.set(keys::SIDEBAR, p == TabsPosition::Left);
    }

    /// Column width, if one was dragged.
    pub fn sidebar_width(&self) -> Option<f64> {
        self.number(keys::SIDEBAR_WIDTH)
    }
    pub fn set_sidebar_width(&mut self, w: f64) {
        self.set(keys::SIDEBAR_WIDTH, w);
    }

    /// The column's width, the default or the dragged one, kept in
    /// bounds (`Preferences.sideWidth`).
    pub fn sidebar_width_or_default(&self) -> f64 {
        self.sidebar_width()
            .filter(|w| w.is_finite())
            .unwrap_or(SIDEBAR_WIDTH_DEFAULT)
            .clamp(SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX)
    }

    /// The column down the right edge (default false).
    pub fn sidebar_right(&self) -> bool {
        self.bool_or(keys::SIDEBAR_RIGHT, false)
    }
    pub fn set_sidebar_right(&mut self, on: bool) {
        self.set(keys::SIDEBAR_RIGHT, on);
    }

    /// How big the chrome is drawn (default `standard`).
    pub fn interface_size(&self) -> InterfaceSize {
        self.string(keys::INTERFACE_SIZE)
            .and_then(InterfaceSize::parse)
            .unwrap_or_default()
    }
    pub fn set_interface_size(&mut self, v: InterfaceSize) {
        self.set(keys::INTERFACE_SIZE, v.as_str());
    }

    /// The margin round the page (default `standard`).
    pub fn page_frame(&self) -> PageFrameSize {
        self.string(keys::PAGE_FRAME)
            .and_then(PageFrameSize::parse)
            .unwrap_or_default()
    }
    pub fn set_page_frame(&mut self, v: PageFrameSize) {
        self.set(keys::PAGE_FRAME, v.as_str());
    }

    /// Your own command keys ([`keys::SHORTCUTS`]): id → key or `""`.
    pub fn shortcuts(&self) -> BTreeMap<String, String> {
        match self.values.get(keys::SHORTCUTS) {
            Some(Value::Object(m)) => m
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect(),
            _ => BTreeMap::new(),
        }
    }
    /// Keep them; none at all removes the key (`Shortcuts.keep`).
    pub fn set_shortcuts(&mut self, overrides: &BTreeMap<String, String>) {
        if overrides.is_empty() {
            self.remove(keys::SHORTCUTS);
        } else {
            let m: Map<String, Value> = overrides
                .iter()
                .map(|(k, v)| (k.clone(), Value::from(v.as_str())))
                .collect();
            self.set(keys::SHORTCUTS, Value::Object(m));
        }
    }

    pub fn tab_switching(&self) -> TabSwitching {
        self.string(keys::TABS_SWITCHING)
            .and_then(TabSwitching::parse)
            .unwrap_or_default()
    }
    pub fn set_tab_switching(&mut self, v: TabSwitching) {
        self.set(keys::TABS_SWITCHING, v.as_str());
    }

    /// Idle tabs sleep (default true).
    pub fn sleeps_tabs(&self) -> bool {
        self.bool_or(keys::TABS_SLEEP, true)
    }
    pub fn set_sleeps_tabs(&mut self, on: bool) {
        self.set(keys::TABS_SLEEP, on);
    }

    /// Seconds before an idle tab sleeps (default 30 minutes).
    pub fn sleep_after_secs(&self) -> f64 {
        self.number(keys::SLEEP_AFTER)
            .filter(|s| *s > 0.0)
            .unwrap_or(1800.0)
    }

    /// `sleep.after` was set by hand (measurements): every tab past it
    /// sleeps, whatever the memory budget says (Mac `sleepIdle`).
    pub fn sleep_after_set(&self) -> bool {
        self.number(keys::SLEEP_AFTER).is_some_and(|s| s > 0.0)
    }

    /// `sleep.keep`, when set: how many pages stay loaded.
    pub fn sleep_keep(&self) -> Option<usize> {
        self.number(keys::SLEEP_KEEP)
            .filter(|n| *n >= 1.0)
            .map(|n| n as usize)
    }

    /// `sleep.heavy`, when set: megabytes that make a page heavy.
    pub fn sleep_heavy_mb(&self) -> Option<u64> {
        self.number(keys::SLEEP_HEAVY)
            .filter(|n| *n >= 1.0)
            .map(|n| n as u64)
    }

    /// `sleep.budget`, when set: megabytes the pages that may sleep keep.
    pub fn sleep_budget_mb(&self) -> Option<u64> {
        self.number(keys::SLEEP_BUDGET)
            .filter(|n| *n >= 1.0)
            .map(|n| n as u64)
    }

    /// Big pins may sleep (default true; off, pins never sleep).
    pub fn big_pins_sleep(&self) -> bool {
        self.bool_or(keys::PINS_SLEEP, true)
    }

    /// Seconds a big pin is left before it may sleep (default two hours).
    pub fn pins_sleep_after_secs(&self) -> f64 {
        self.number(keys::PINS_SLEEP_AFTER)
            .filter(|s| *s > 0.0)
            .unwrap_or(7200.0)
    }

    /// Megabytes over which a pin is big (default 300).
    pub fn pins_sleep_mb(&self) -> u64 {
        self.number(keys::PINS_SLEEP_MB)
            .filter(|n| *n >= 1.0)
            .map_or(300, |n| n as u64)
    }

    /// The ad blocker (default on).
    pub fn shield(&self) -> bool {
        self.bool_or(keys::SHIELD, true)
    }
    pub fn set_shield(&mut self, on: bool) {
        self.set(keys::SHIELD, on);
    }

    /// Hosts the ad blocker is off for.
    pub fn shield_paused(&self) -> Vec<String> {
        match self.values.get(keys::SHIELD_PAUSED) {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        }
    }
    /// Whether the ad blocker is off on `host`.
    pub fn shield_paused_on(&self, host: &str) -> bool {
        self.shield_paused().iter().any(|h| h == host)
    }
    /// Turn the ad blocker off (or back on) for one host; stored sorted.
    pub fn set_shield_paused(&mut self, host: &str, off: bool) {
        let mut hosts = self.shield_paused();
        hosts.retain(|h| h != host);
        if off {
            hosts.push(host.to_string());
        }
        hosts.sort();
        hosts.dedup();
        self.set(keys::SHIELD_PAUSED, Value::from(hosts));
    }
    /// One kind of block list (`ads`, `trackers`, `cookies`, `regional`,
    /// `custom`) on, as `shield.<kind>` keeps it (default on).
    pub fn shield_kind(&self, kind: &str) -> bool {
        self.bool_or(&format!("{}{kind}", keys::SHIELD_KIND_PREFIX), true)
    }
    pub fn set_shield_kind(&mut self, kind: &str, on: bool) {
        self.set(&format!("{}{kind}", keys::SHIELD_KIND_PREFIX), on);
    }
    /// Your own filters, as typed (empty when none).
    pub fn shield_custom_rules(&self) -> &str {
        self.string(keys::SHIELD_CUSTOM_RULES).unwrap_or_default()
    }
    /// Your own filter list's address, trimmed (empty when none).
    pub fn shield_custom_url(&self) -> &str {
        self.string(keys::SHIELD_CUSTOM_URL)
            .unwrap_or_default()
            .trim()
    }

    /// The anonymous daily ping (default on).
    pub fn pings(&self) -> bool {
        self.bool_or(keys::PING, true)
    }
    pub fn set_pings(&mut self, on: bool) {
        self.set(keys::PING, on);
    }

    /// Whether the shield applies to `host`.
    pub fn shield_active_on(&self, host: &str) -> bool {
        self.shield() && !self.shield_paused_on(host)
    }

    /// The download folder, if chosen.
    pub fn downloads_dir(&self) -> Option<&str> {
        self.string(keys::DOWNLOADS)
    }
    pub fn set_downloads_dir(&mut self, path: &str) {
        self.set(keys::DOWNLOADS, path);
    }
    pub fn downloads_ask(&self) -> bool {
        self.bool_or(keys::DOWNLOADS_ASK, false)
    }
    pub fn saves_passwords(&self) -> bool {
        self.bool_or(keys::PASSWORDS_SAVE, true)
    }
    pub fn fills_passwords(&self) -> bool {
        self.bool_or(keys::PASSWORDS_FILL, true)
    }
    pub fn fills_codes(&self) -> bool {
        self.bool_or(keys::PASSWORDS_CODES, true)
    }
    pub fn fills_everything(&self) -> bool {
        self.bool_or(keys::AUTOFILL_EVERYTHING, true)
    }
    pub fn welcomed(&self) -> bool {
        self.bool_or(keys::WELCOMED, false) || self.values.contains_key(keys::GLYPH)
    }
    pub fn autocorrect(&self) -> bool {
        self.bool_or(keys::AUTOCORRECT, false)
    }
    pub fn archive_after(&self) -> ArchiveAfter {
        self.string(keys::SECTIONS_ARCHIVE)
            .and_then(ArchiveAfter::parse)
            .unwrap_or_default()
    }
    pub fn set_archive_after(&mut self, v: ArchiveAfter) {
        self.set(keys::SECTIONS_ARCHIVE, v.as_str());
    }

    /// The zoom kept for `host` (1.0 when none).
    pub fn zoom_for(&self, host: &str) -> f64 {
        self.number(&format!("{}{host}", keys::ZOOM_PREFIX))
            .unwrap_or(1.0)
    }
    /// Keep `zoom` for `host`; 100% forgets it (Mac `Tab.rememberZoom`).
    pub fn set_zoom_for(&mut self, host: &str, zoom: f64) {
        let key = format!("{}{host}", keys::ZOOM_PREFIX);
        if (zoom - 1.0).abs() < 0.01 {
            self.remove(&key);
        } else {
            self.set(&key, zoom);
        }
    }

    /// The morning page: an `http(s)` address with a host, else off
    /// (`DailyPage.address`).
    pub fn daily_url(&self) -> Option<url::Url> {
        let typed = self.string(keys::DAILY_URL)?.trim();
        let url = url::Url::parse(typed).ok()?;
        (url.scheme().starts_with("http") && url.host_str().is_some_and(|h| !h.is_empty()))
            .then_some(url)
    }
    /// The hour the morning page's day turns over: `daily.hour` when it is
    /// a whole 0–23, else 3 (`DailyPage.hour`).
    pub fn daily_hour(&self) -> u32 {
        self.number(keys::DAILY_HOUR)
            .filter(|h| h.fract() == 0.0 && (0.0..=23.0).contains(h))
            .map_or(3, |h| h as u32)
    }
    /// When the morning page last opened (Unix seconds).
    pub fn daily_shown(&self) -> Option<f64> {
        self.number(keys::DAILY_SHOWN)
    }

    /// The search engine words go to (`SearchEngines.current`): Google
    /// unless another, or a usable custom address, is picked.
    pub fn search_engine(&self) -> crate::search::SearchEngine {
        crate::search::SearchEngine::current(
            self.string(keys::SEARCH_ENGINE),
            self.string(keys::SEARCH_CUSTOM),
        )
    }
    /// Search suggestions (`SearchEngines.suggests`): on unless turned off.
    pub fn search_suggest(&self) -> bool {
        self.bool_or(keys::SEARCH_SUGGEST, true)
    }
    pub fn set_search_engine(&mut self, id: &str) {
        self.set(keys::SEARCH_ENGINE, id);
    }

    /// The cloud `settings` document's values for this device: the allowed
    /// keys that are set, as strings (`CloudApply`).
    pub fn cloud_values(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        out.insert(keys::LOOK.into(), self.look().as_str().into());
        out.insert(
            keys::SIDEBAR.into(),
            (self.tabs_position() == TabsPosition::Left).to_string(),
        );
        out.insert(keys::SIDEBAR_RIGHT.into(), self.sidebar_right().to_string());
        out.insert(
            keys::TABS_SWITCHING.into(),
            self.tab_switching().as_str().into(),
        );
        out.insert(keys::TABS_SLEEP.into(), self.sleeps_tabs().to_string());
        out.insert(
            keys::SPACES_SWIPE.into(),
            self.string(keys::SPACES_SWIPE)
                .unwrap_or("system")
                .to_string(),
        );
        out.insert(keys::SHIELD.into(), self.shield().to_string());
        out.insert(keys::AUTOCORRECT.into(), self.autocorrect().to_string());
        out.insert(
            keys::SECTIONS_ARCHIVE.into(),
            self.archive_after().as_str().into(),
        );
        filter_cloud_values(&out)
    }

    /// Apply a cloud document's values (filtered first). Booleans are stored
    /// as booleans, enums as strings.
    pub fn apply_cloud_values(&mut self, values: &BTreeMap<String, String>) {
        for (k, v) in filter_cloud_values(values) {
            match k.as_str() {
                keys::SIDEBAR
                | keys::SIDEBAR_RIGHT
                | keys::TABS_SLEEP
                | keys::SHIELD
                | keys::AUTOCORRECT => self.set(&k, v == "true"),
                _ => self.set(&k, v),
            }
        }
    }
}

/// Only the allowed keys, and only values of the expected shape
/// (`CloudSettingsKeys.filter`).
pub fn filter_cloud_values(values: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    values
        .iter()
        .filter(|(k, v)| {
            CLOUD_SETTINGS_KEYS.contains(&k.as_str())
                && match k.as_str() {
                    keys::LOOK => ["light", "dark", "system"].contains(&v.as_str()),
                    keys::TABS_SWITCHING => ["row", "recent"].contains(&v.as_str()),
                    keys::SPACES_SWIPE => ["system", "natural", "inverted"].contains(&v.as_str()),
                    keys::SECTIONS_ARCHIVE => ["h12", "h24", "h48", "never"].contains(&v.as_str()),
                    _ => v.as_str() == "true" || v.as_str() == "false",
                }
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_round_trip() {
        let mut s = Settings::default();
        assert_eq!(s.look(), Look::Light);
        assert!(s.shield());
        assert_eq!(s.tabs_position(), TabsPosition::Top);
        s.set(keys::MANNER, "side");
        assert_eq!(s.tabs_position(), TabsPosition::Left);
        s.set_tabs_position(TabsPosition::Top);
        assert_eq!(s.tabs_position(), TabsPosition::Top);
        s.set_shield_paused("b.test", true);
        s.set_shield_paused("a.test", true);
        assert_eq!(s.shield_paused(), vec!["a.test", "b.test"]);
        assert!(!s.shield_active_on("a.test"));
        s.set_shield_paused("a.test", false);
        assert!(s.shield_active_on("a.test"));
        assert!(s.shield_kind("cookies") && s.pings());
        s.set_shield_kind("cookies", false);
        s.set_pings(false);
        assert_eq!(s.get("shield.cookies"), Some(&Value::Bool(false)));
        assert_eq!(s.get("ping"), Some(&Value::Bool(false)));
        assert!(!s.shield_kind("cookies") && s.shield_kind("ads") && !s.pings());
        s.set(keys::SHIELD_CUSTOM_URL, " https://x.test/list.txt ");
        assert_eq!(s.shield_custom_url(), "https://x.test/list.txt");
        assert_eq!(s.shield_custom_rules(), "");
        assert_eq!(s.search_engine().id, "google");
        let mut cloud = BTreeMap::new();
        cloud.insert("look".to_string(), "dark".to_string());
        cloud.insert("glyph".to_string(), "weird".to_string());
        cloud.insert("passkeys".to_string(), "true".to_string());
        cloud.insert("shield".to_string(), "false".to_string());
        s.apply_cloud_values(&cloud);
        assert_eq!(s.look(), Look::Dark);
        assert!(!s.shield());
        assert!(s.get("passkeys").is_none());
        assert_eq!(s.cloud_values()["look"], "dark");
    }

    #[test]
    fn zoom_is_kept_per_host_and_forgotten_at_100() {
        let mut s = Settings::default();
        assert_eq!(s.zoom_for("www.example.com"), 1.0);
        s.set_zoom_for("www.example.com", 1.25);
        assert_eq!(s.number("zoom.www.example.com"), Some(1.25));
        assert_eq!(s.zoom_for("www.example.com"), 1.25);
        assert_eq!(s.zoom_for("example.com"), 1.0);
        assert!(!s.cloud_values().contains_key("zoom.www.example.com"));
        s.set_zoom_for("www.example.com", 1.0);
        assert!(s.get("zoom.www.example.com").is_none());
        assert_eq!(ArchiveAfter::H48.hours(), Some(48.0));
        assert_eq!(ArchiveAfter::Never.hours(), None);
    }

    #[test]
    fn morning_page_settings() {
        let mut s = Settings::default();
        assert_eq!(s.daily_url(), None, "off by default");
        assert_eq!(s.daily_hour(), 3);
        assert_eq!(s.daily_shown(), None);
        for off in [
            "",
            "  ",
            "example.com",
            "ftp://example.com/",
            "file:///tmp/x",
        ] {
            s.set(keys::DAILY_URL, off);
            assert_eq!(s.daily_url(), None, "{off:?}");
        }
        s.set(keys::DAILY_URL, " https://paper.example/today ");
        assert_eq!(
            s.daily_url().map(String::from).as_deref(),
            Some("https://paper.example/today")
        );
        for (stored, hour) in [
            (4.0, 4),
            (0.0, 0),
            (23.0, 23),
            (24.0, 3),
            (-1.0, 3),
            (4.5, 3),
        ] {
            s.set(keys::DAILY_HOUR, stored);
            assert_eq!(s.daily_hour(), hour, "{stored}");
        }
        s.set(keys::DAILY_HOUR, "4");
        assert_eq!(
            s.daily_hour(),
            3,
            "a string is not an Int on the Mac either"
        );
        s.set(keys::DAILY_SHOWN, 1_763_700_000.0);
        assert_eq!(s.daily_shown(), Some(1_763_700_000.0));
        assert!(!s.cloud_values().contains_key(keys::DAILY_URL));
    }

    /// Mac `SiteIconsOnlyTests`: the Letters choice is gone and no longer
    /// syncs; an old stored `letters` is read without error and ignored.
    #[test]
    fn the_letters_choice_no_longer_syncs() {
        let m = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        assert_eq!(
            filter_cloud_values(&m(&[("glyph", "letters"), ("look", "dark")])),
            m(&[("look", "dark")])
        );
        assert!(!CLOUD_SETTINGS_KEYS.contains(&"glyph"));
        let mut s = Settings::default();
        s.set(keys::GLYPH, "letters");
        assert!(s.welcomed(), "the old key still marks an older install");
        assert!(!s.cloud_values().contains_key("glyph"));
        s.apply_cloud_values(&m(&[("glyph", "icons")]));
        assert_eq!(s.string(keys::GLYPH), Some("letters"));
    }

    /// Mac copper-browser/Copper#228: sidebar on the right syncs; interface
    /// size and page frame keep the Mac's words, scales and margins.
    #[test]
    fn layout_settings() {
        let mut s = Settings::default();
        assert!(!s.sidebar_right());
        assert_eq!(s.interface_size(), InterfaceSize::Standard);
        assert_eq!(s.page_frame(), PageFrameSize::Standard);
        assert_eq!(s.sidebar_width_or_default(), 232.0);
        s.set_sidebar_width(1000.0);
        assert_eq!(s.sidebar_width_or_default(), 440.0);
        s.set_sidebar_width(10.0);
        assert_eq!(s.sidebar_width_or_default(), 176.0);
        s.set_sidebar_right(true);
        assert_eq!(s.get(keys::SIDEBAR_RIGHT), Some(&Value::Bool(true)));
        assert_eq!(s.cloud_values()["sidebar.right"], "true");
        let mut other = Settings::default();
        other.apply_cloud_values(&s.cloud_values());
        assert!(other.sidebar_right());
        s.set_interface_size(InterfaceSize::Large);
        assert_eq!(s.string(keys::INTERFACE_SIZE), Some("large"));
        s.set_page_frame(PageFrameSize::Off);
        assert_eq!(s.string(keys::PAGE_FRAME), Some("none"));
        assert_eq!(s.page_frame(), PageFrameSize::Off);
        s.set(keys::PAGE_FRAME, "weird");
        assert_eq!(s.page_frame(), PageFrameSize::Standard);
        assert_eq!(
            InterfaceSize::ALL.map(InterfaceSize::scale),
            [0.875, 1.0, 1.15]
        );
        assert_eq!(
            PageFrameSize::ALL.map(|f| (f.margin(), f.corner())),
            [(0.0, 0.0), (3.0, 8.0), (7.0, 11.0)]
        );
        assert_eq!(
            InterfaceSize::ALL.map(InterfaceSize::title),
            ["Small", "Default", "Large"]
        );
        assert_eq!(
            PageFrameSize::ALL.map(PageFrameSize::title),
            ["None", "Thin", "Default"]
        );
        // Neither size nor frame syncs (Mac `CloudSettingsKeys`).
        assert!(!s.cloud_values().contains_key(keys::INTERFACE_SIZE));
        assert!(!s.cloud_values().contains_key(keys::PAGE_FRAME));
    }

    #[test]
    fn shortcuts_are_kept_as_an_object_and_none_removes_the_key() {
        let mut s = Settings::default();
        assert!(s.shortcuts().is_empty());
        let mut keys_ = BTreeMap::new();
        keys_.insert("duplicateTab".to_string(), "Ctrl+Alt+U".to_string());
        keys_.insert("closeTab".to_string(), String::new());
        s.set_shortcuts(&keys_);
        assert_eq!(s.shortcuts(), keys_);
        assert!(s.get(keys::SHORTCUTS).is_some_and(Value::is_object));
        s.set_shortcuts(&BTreeMap::new());
        assert!(s.get(keys::SHORTCUTS).is_none());
        assert!(!s.cloud_values().contains_key(keys::SHORTCUTS));
    }
}
