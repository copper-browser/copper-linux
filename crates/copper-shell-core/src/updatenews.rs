//! What's New after an update (Mac `Fork/UpdateNews.swift`,
//! copper-browser/Copper#223).
//!
//! The first launch of a newer Copper than the one that ran last shows a
//! card: the release's own words (the feed's notes, once the update check
//! has them), the release page a click away, and ✕. It is shown that
//! launch only; a first install, a downgrade or a relaunch of the same
//! version shows nothing. The last version that ran is `whatsnew.seen`,
//! the Mac's key. The app draws the card ([`showing`], [`notes`]).

use crate::Platform;
use crate::shell::Shell;
use crate::updates;
use crate::view::{Refresh, ShellView};
use std::cell::RefCell;

/// The version that ran last (the Mac's key).
pub const KEY: &str = "whatsnew.seen";

#[derive(Default)]
struct State {
    started: bool,
    /// The version the card is up for; `None` is no card.
    version: Option<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Whether `current` is worth the card after `seen` ran last.
pub fn due(seen: Option<&str>, current: &str) -> bool {
    match seen {
        Some(seen) if !seen.is_empty() && !current.is_empty() && current != "dev" => {
            updates::is_newer(current, seen)
        }
        _ => false,
    }
}

/// Once a process, at start-up with the running version: remember it, and
/// put the card up when it is newer than the one that ran last.
pub fn launched<P: Platform>(shell: &Shell<P>, current: &str) {
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().started, true)) {
        return;
    }
    let seen = shell.settings().string(KEY).map(str::to_string);
    shell.update_settings(|s| s.set(KEY, current));
    if due(seen.as_deref(), current) {
        STATE.with(|s| s.borrow_mut().version = Some(current.to_string()));
    }
}

/// The version the card is up for, while it is.
pub fn showing() -> Option<String> {
    STATE.with(|s| s.borrow().version.clone())
}

/// ✕ (or the link followed): the card goes.
pub fn close<P: Platform>(shell: &Shell<P>) {
    if STATE.with(|s| s.borrow_mut().version.take()).is_some() {
        shell.view().refresh(shell, &Refresh::default());
    }
}

/// The feed's notes, when the feed's latest is the version the card is for.
pub fn notes<P: Platform>() -> Option<String> {
    let version = showing()?;
    updates::status::<P>()
        .latest
        .filter(|l| l.version == version)
        .and_then(|l| l.notes)
        .filter(|n| !n.trim().is_empty())
}

/// The card's words under its title: the notes, else the version.
pub fn words(notes: Option<&str>, version: &str) -> String {
    notes.map_or_else(|| format!("You're on {version} now."), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_new_only_after_an_update() {
        assert!(due(Some("1.0.20261120.120"), "1.0.20261125.130"));
        assert!(!due(None, "1.0.20261125.130")); // first install
        assert!(!due(Some(""), "1.0.20261125.130"));
        assert!(!due(Some("1.0.20261125.130"), "1.0.20261125.130")); // a relaunch
        assert!(!due(Some("1.0.20261125.130"), "1.0.20261120.120")); // a downgrade
        assert!(!due(Some("1.0"), "dev"));
        assert!(due(Some("0.6.0"), "0.7.0"));
    }

    #[test]
    fn the_card_says_the_notes_or_the_version() {
        assert_eq!(words(None, "0.7.0"), "You're on 0.7.0 now.");
        assert_eq!(words(Some("Faster tabs."), "0.7.0"), "Faster tabs.");
    }
}
