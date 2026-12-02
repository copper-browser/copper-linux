//! The sidebar's mini player (Mac `Fork/MiniPlayer.swift`,
//! copper-browser/Copper#223).
//!
//! A tab you have left that plays — music in a pin, a video in another tab
//! or another space — gets a card above the column's foot: its artwork,
//! what is playing (the page's own Now Playing, `navigator.mediaSession`,
//! else the tab's title and site), play/pause and ±15 s. A click on the
//! words goes to the tab; ✕ puts the card away until the tab plays again.
//! It goes while the tab is the one in front, sleeps or closes.
//!
//! The tab's sound (the engine's audio state) is what puts it here, so a
//! muted background video never does. The page is read in Copper's own
//! world ([`WORLD`]), once a second and only while a card would show. The
//! app starts it ([`start`]) and draws [`shown`].

use crate::Platform;
use crate::main_loop::MainLoop;
use crate::shell::Shell;
use crate::view::{Refresh, ShellView};
use copper_core::TabId;
use copper_engine::{JsonMap, JsonValue, PageView, World};
use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Duration;

/// The world the page is read in (the Mac's `.copper` content world).
pub const WORLD: &str = "copper";
/// How far the skip buttons go (seconds).
pub const SKIP: f64 = 15.0;
/// How often a shown card is read again.
const EVERY: Duration = Duration::from_secs(1);

/// What is playing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub title: String,
    pub artist: String,
    pub artwork: Option<String>,
    pub playing: bool,
    pub at: f64,
    pub length: f64,
    pub video: bool,
    /// A `<video>` or `<audio>` in the page's main frame to drive; without
    /// one (a player in a frame) only pausing works.
    pub found: bool,
}

impl Now {
    /// What the card draws (the time moves every second; the card doesn't
    /// show it).
    fn drawn(&self) -> (&str, &str, Option<&str>, bool) {
        (
            &self.title,
            &self.artist,
            self.artwork.as_deref(),
            self.playing,
        )
    }
}

/// The page's media, in Copper's world: the one playing, else the one
/// played last; the page's own Now Playing; `op` (`toggle`, `skip` by
/// `by` seconds) done first. A `call_async` body.
pub const SCRIPT: &str = r#"var all = Array.prototype.slice.call(document.querySelectorAll('video, audio')), v = null, i;
for (i = 0; i < all.length && !v; i++) if (!all[i].paused && !all[i].ended) v = all[i];
for (i = 0; i < all.length && !v; i++) if (all[i].currentTime > 0) v = all[i];
if (v && op === 'toggle') { if (v.paused) { var p = v.play(); if (p && p.catch) p.catch(function () {}); } else v.pause(); }
if (v && op === 'skip') v.currentTime = Math.max(0, Math.min(isFinite(v.duration) ? v.duration : Infinity, v.currentTime + by));
var m = navigator.mediaSession && navigator.mediaSession.metadata, art = '';
if (m && m.artwork && m.artwork.length) { try { art = new URL(m.artwork[m.artwork.length - 1].src, location.href).href; } catch (e) {} }
if (!art && v && v.poster) art = v.poster;
return { found: !!v, playing: !!v && !v.paused, at: v ? v.currentTime : 0, length: v && isFinite(v.duration) ? v.duration : 0,
         video: !!v && v.tagName === 'VIDEO', title: m && m.title || '', artist: m && (m.artist || m.album) || '', art: art };"#;

/// [`SCRIPT`]'s answer, with the tab's `title` and `host` standing in for
/// a page with no Now Playing; `noisy` (the tab's sound) says whether it
/// plays when no player was found.
pub fn parse(got: &JsonValue, title: &str, host: &str, noisy: bool) -> Now {
    let text = |k: &str| {
        got.get(k)
            .and_then(JsonValue::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let number = |k: &str| got.get(k).and_then(JsonValue::as_f64).unwrap_or(0.0);
    let flag = |k: &str| got.get(k).and_then(JsonValue::as_bool).unwrap_or(false);
    let found = flag("found");
    Now {
        title: text("title").unwrap_or_else(|| title.to_string()),
        artist: text("artist").unwrap_or_else(|| host.to_string()),
        artwork: text("art"),
        playing: if found { flag("playing") } else { noisy },
        at: number("at"),
        length: number("length"),
        video: flag("video"),
        found,
    }
}

/// Which tab the card is for.
#[derive(Debug, Default)]
pub struct Player {
    /// The last tab that started playing, until it closes.
    pub tab: Option<TabId>,
    pub now: Now,
    /// Put away with ✕, until the tab plays again.
    hidden: HashSet<TabId>,
}

impl Player {
    /// A tab's sound came on or went; `true` when the page is worth reading.
    pub fn heard(&mut self, id: &TabId, on: bool) -> bool {
        if !on {
            if self.tab.as_ref() != Some(id) {
                return false;
            }
            self.now.playing = false;
            return true;
        }
        if self.tab.as_ref() != Some(id) {
            self.now = Now::default();
        }
        self.tab = Some(id.clone());
        self.hidden.remove(id);
        true
    }

    /// The tab whose card shows: not the one in front, not one without a
    /// page (asleep or closed: `awake` says), not put away.
    pub fn shown(&self, active: Option<&TabId>, awake: impl Fn(&TabId) -> bool) -> Option<&TabId> {
        let tab = self.tab.as_ref()?;
        (awake(tab) && !self.hidden.contains(tab) && Some(tab) != active).then_some(tab)
    }

    /// ✕: away until the tab plays again.
    pub fn hide(&mut self) {
        if let Some(tab) = &self.tab {
            self.hidden.insert(tab.clone());
        }
    }

    /// The tab closed or slept.
    pub fn gone(&mut self) {
        self.tab = None;
        self.now = Now::default();
    }
}

#[derive(Default)]
struct State {
    on: bool,
    ticking: bool,
    player: Player,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// The app draws the card: listen from now on.
pub fn start() {
    STATE.with(|s| s.borrow_mut().on = true);
}

/// A tab's sound came on or went (the shell's `AudioPlaying`).
pub fn heard<P: Platform>(shell: &Shell<P>, id: &TabId, on: bool) {
    let read_it = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.on && s.player.heard(id, on)
    });
    if !read_it {
        return;
    }
    read(shell, "", 0.0);
    if on && !STATE.with(|s| std::mem::replace(&mut s.borrow_mut().ticking, true)) {
        let weak = shell.downgrade();
        P::Loop::spawn_local(async move {
            loop {
                P::Loop::sleep(EVERY).await;
                let Some(shell) = weak.upgrade() else { break };
                if !tick(&shell) {
                    break;
                }
            }
            STATE.with(|s| s.borrow_mut().ticking = false);
        });
    }
}

/// Once a second: read a card on show; `false` when the tab went.
fn tick<P: Platform>(shell: &Shell<P>) -> bool {
    let tab = STATE.with(|s| s.borrow().player.tab.clone());
    if !tab.is_some_and(|t| shell.slot(&t).is_some()) {
        STATE.with(|s| s.borrow_mut().player.gone());
        shell.view().refresh(shell, &Refresh::default());
        return false;
    }
    if shown(shell).is_some() {
        read(shell, "", 0.0);
    }
    true
}

/// The card to draw: its tab and what plays in it.
pub fn shown<P: Platform>(shell: &Shell<P>) -> Option<(TabId, Now)> {
    let active = shell.active_id();
    STATE.with(|s| {
        let s = s.borrow();
        let tab = s
            .player
            .shown(active.as_ref(), |t| shell.slot(t).is_some())?;
        Some((tab.clone(), s.player.now.clone()))
    })
}

/// Play or pause.
pub fn toggle<P: Platform>(shell: &Shell<P>) {
    read(shell, "toggle", 0.0);
}

/// Back or on `by` seconds.
pub fn skip<P: Platform>(shell: &Shell<P>, by: f64) {
    read(shell, "skip", by);
}

/// ✕.
pub fn hide<P: Platform>(shell: &Shell<P>) {
    STATE.with(|s| s.borrow_mut().player.hide());
    shell.view().refresh(shell, &Refresh::default());
}

/// Read what is playing, after doing `op` to it.
fn read<P: Platform>(shell: &Shell<P>, op: &str, by: f64) {
    let Some(id) = STATE.with(|s| s.borrow().player.tab.clone()) else {
        return;
    };
    let (Some(slot), Some(view)) = (shell.slot(&id), shell.tab_view(&id)) else {
        return;
    };
    let mut args = JsonMap::new();
    args.insert("op".into(), op.into());
    args.insert("by".into(), by.into());
    let answer = slot.page.call_async(SCRIPT, &args, &World::isolated(WORLD));
    let toggling = op == "toggle";
    let weak = shell.downgrade();
    P::Loop::spawn_local(async move {
        let got = answer.await.unwrap_or(JsonValue::Null);
        let Some(shell) = weak.upgrade() else { return };
        let noisy = slot.audio.get();
        let mut now = parse(&got, &view.label, &view.host, noisy);
        // A player out of reach (in a frame): pause what can be reached.
        if toggling && !now.found && noisy {
            let done = slot
                .page
                .eval(crate::shell::PAUSE_MEDIA, &World::isolated("copper-media"));
            P::Loop::spawn_local(async move {
                let _ = done.await;
            });
            now.playing = false;
        }
        let changed = STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.player.tab.as_ref() != Some(&id) {
                return false;
            }
            let changed = s.player.now.drawn() != now.drawn();
            s.player.now = now;
            changed
        });
        if changed {
            shell.view().refresh(&shell, &Refresh::tab(&id));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_page_s_now_playing_or_the_tab_s_words() {
        let got = json!({"found": true, "playing": true, "at": 12.5, "length": 200.0,
            "video": false, "title": "Song", "artist": "Band", "art": "https://x.test/a.jpg"});
        let now = parse(&got, "Tab title", "x.test", false);
        assert_eq!(
            now,
            Now {
                title: "Song".into(),
                artist: "Band".into(),
                artwork: Some("https://x.test/a.jpg".into()),
                playing: true,
                at: 12.5,
                length: 200.0,
                video: false,
                found: true,
            }
        );
        // No Now Playing: the tab's title and its site; no player in reach:
        // the tab's sound says whether it plays.
        let bare = json!({"found": false, "title": "", "artist": "", "art": ""});
        let now = parse(&bare, "Tab title", "x.test", true);
        assert_eq!(
            (now.title.as_str(), now.artist.as_str()),
            ("Tab title", "x.test")
        );
        assert_eq!((now.artwork, now.playing, now.found), (None, true, false));
        // A failed read is the same as nothing found.
        let now = parse(&JsonValue::Null, "T", "h", false);
        assert_eq!((now.title.as_str(), now.playing), ("T", false));
        // A found player that is paused is paused, whatever the sound says.
        let paused = json!({"found": true, "playing": false});
        assert!(!parse(&paused, "T", "h", true).playing);
    }

    #[test]
    fn the_last_tab_that_played_until_put_away() {
        let (a, b) = (TabId::new(), TabId::new());
        let awake = |_: &TabId| true;
        let mut p = Player::default();
        assert!(!p.heard(&a, false), "a tab never heard stops: nothing");
        assert!(p.heard(&a, true));
        assert_eq!(p.shown(None, awake), Some(&a));
        assert_eq!(p.shown(Some(&a), awake), None, "the tab in front");
        assert_eq!(p.shown(Some(&b), |_| false), None, "asleep or closed");
        p.now.title = "A song".into();
        assert!(p.heard(&b, true));
        assert_eq!(p.shown(Some(&a), awake), Some(&b), "the last to play");
        assert_eq!(p.now, Now::default(), "a new tab starts afresh");
        p.hide();
        assert_eq!(p.shown(Some(&a), awake), None, "put away");
        assert!(p.heard(&b, false));
        assert_eq!(p.shown(Some(&a), awake), None, "still away");
        assert!(p.heard(&b, true));
        assert_eq!(p.shown(Some(&a), awake), Some(&b), "back when it plays");
        assert!(!p.heard(&a, false), "another tab's sound going: nothing");
        assert!(p.heard(&b, false));
        assert!(!p.now.playing);
        assert_eq!(p.shown(Some(&a), awake), Some(&b), "paused, still shown");
        p.gone();
        assert_eq!(p.shown(None, awake), None);
    }

    #[test]
    fn the_script_reads_and_drives_the_page() {
        for needed in [
            "op === 'toggle'",
            "op === 'skip'",
            "navigator.mediaSession",
            "return {",
        ] {
            assert!(SCRIPT.contains(needed), "{needed}");
        }
    }
}
