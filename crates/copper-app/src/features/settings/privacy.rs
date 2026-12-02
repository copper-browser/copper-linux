//! Settings › Privacy (Mac: `Settings.swift` `privacy`,
//! `Fork/PrivacySettings.swift`): the ad blocker (everywhere, and for the
//! site in front; each kind of list and your own filters, Mac #211), the
//! camera and microphone answers sites were given, the anonymous daily ping
//! (Mac #222), and clearing browsing data — history and sign-ins ask
//! first; the cache is harmless and goes at once. Cookies and caches go
//! from every jar: the shared one and each space profile's.

use super::{button, confirm, group, line, switch};
use crate::features::{curtain, shield};
use crate::platform::Gtk;
use crate::shell::Shell;
use crate::shell::pages::profile_id;
use copper_engine::{Engine, Profile, WebsiteDataKinds};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

pub fn page(shell: &Shell) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();

    let blocker = group(Some("Ad blocker"));
    let trouble = shield::trouble::<Gtk>();
    blocker.add(&switch(
        shell,
        "Block ads and trackers",
        trouble
            .as_deref()
            .unwrap_or("Third parties whose only job is to watch"),
        shield::enabled(shell),
        shield::set_enabled,
    ));
    if let Some(t) = &trouble {
        let r = line(
            t,
            "Nothing is being blocked until this clears — try again, or restart Copper",
        );
        let again = button("Try again", false);
        let weak = shell.downgrade();
        again.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                shield::retry(&s);
            }
        });
        r.add_suffix(&again);
        blocker.add(&r);
    }
    if let Some(site) = curtain::here(shell)
        && shield::enabled(shell)
        && trouble.is_none()
    {
        let s2 = site.clone();
        blocker.add(&switch(
            shell,
            &format!("Block on {site}"),
            "Turn off here if the site breaks — the page reloads",
            !shield::paused_on(shell, &site),
            move |s, on| shield::set_paused(s, &s2, !on),
        ));
    }
    let paused = shell.settings().shield_paused();
    if !paused.is_empty() {
        let r = line("Off for", &paused.join(", "));
        blocker.add(&r);
    }
    if shield::enabled(shell) {
        lists(shell, &blocker);
    }
    page.add(&blocker);

    let permissions = group(Some("Permissions"));
    let capture = line(
        "Camera and microphone",
        "What each site was allowed or refused",
    );
    let b = button("Forget choices", false);
    let weak = shell.downgrade();
    b.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.forget_capture_choices();
        }
    });
    capture.add_suffix(&b);
    permissions.add(&capture);
    page.add(&permissions);

    let usage = group(Some("Usage"));
    usage.add(&switch(
        shell,
        "Send an anonymous daily ping",
        "Once a day: Copper version, system, processor. No ID, no addresses",
        shell.settings().pings(),
        |s, on| s.update_settings(|st| st.set_pings(on)),
    ));
    page.add(&usage);

    let clear = group(Some("Clear browsing data"));
    let history = line("History", "Every address you have been to");
    let b = button("Clear…", false);
    b.update_property(&[gtk4::accessible::Property::Label("Clear history")]);
    let weak = shell.downgrade();
    b.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            confirm(
                &s,
                "Clear all history?",
                if history_syncs() {
                    "Every address you have been to goes from this computer and from Copper Cloud, for every computer signed in as you. This can’t be undone."
                } else {
                    "Every address you have been to goes from this computer. Tabs, bookmarks and passwords stay. This can’t be undone."
                },
                "Clear History",
                clear_history,
            );
        }
    });
    history.add_suffix(&b);
    clear.add(&history);

    let cookies = line(
        "Cookies and sign-ins",
        "Signs you out of every site, in every space",
    );
    let b = button("Sign out of everything…", false);
    let weak = shell.downgrade();
    b.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            let spaces = if s.browser().profiles().is_empty() {
                ""
            } else {
                " — in every space and profile"
            };
            confirm(
                &s,
                "Sign out of every site?",
                &format!(
                    "Cookies and site data are deleted{spaces}, so every site asks you to sign in again. Saved passwords stay."
                ),
                "Sign Out of Everything",
                clear_sites,
            );
        }
    });
    cookies.add_suffix(&b);
    clear.add(&cookies);

    let cache = line("Cache", "Only what was fetched to draw pages");
    let b = button("Clear", false);
    b.update_property(&[gtk4::accessible::Property::Label("Clear cache")]);
    let weak = shell.downgrade();
    b.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            clear_cache(&s);
        }
    });
    cache.add_suffix(&b);
    clear.add(&cache);
    page.add(&clear);
    page
}

/// History syncs to Copper Cloud now: clearing it here clears it there.
fn history_syncs() -> bool {
    crate::cloud::get().is_some_and(|c| c.sync.active(copper_cloud::Domain::History))
}

/// Every address, here and — while history syncs — on Copper Cloud.
pub fn clear_history(shell: &Shell) {
    shell.history_mut().clear();
    shell.history_changed();
    crate::cloud::history_cleared();
    shell.toast("History cleared");
    crate::features::panels::refresh(shell, "history");
}

/// Cookies and site data, in every jar.
pub fn clear_sites(shell: &Shell) {
    remove(shell, WebsiteDataKinds::ALL, "Signed out of everything");
}

/// Only what was fetched to draw pages.
pub fn clear_cache(shell: &Shell) {
    let kinds = WebsiteDataKinds::CACHES | WebsiteDataKinds::OFFLINE_APP_CACHE;
    remove(shell, kinds, "Cache cleared");
}

/// The shared jar and each space profile's.
fn remove(shell: &Shell, kinds: WebsiteDataKinds, said: &'static str) {
    // Pages' kept pictures go with whatever is cleared (Mac `Covers.clear`).
    shell.cover_store().remove_all();
    let mut names: Vec<Option<String>> = vec![None];
    names.extend(shell.browser().profiles().into_iter().map(Some));
    let engine = shell.engine().clone();
    let weak = shell.downgrade();
    glib::spawn_future_local(async move {
        let mut failed = false;
        for n in names {
            let Ok(p) = engine.profile(&profile_id(n.as_deref()), false) else {
                continue;
            };
            if let Err(e) = p.clear_website_data(None, kinds).await {
                tracing::warn!(error = %e, "clear website data");
                failed = true;
            }
        }
        if let Some(s) = weak.upgrade() {
            s.toast(if failed {
                "Some of it couldn’t be cleared"
            } else {
                said
            });
        }
    });
}

/// The lists under the main switch, and your own (Mac `ShieldListLines`).
/// The rules box is one line: rules are separated by spaces.
fn lists(shell: &Shell, blocker: &adw::PreferencesGroup) {
    use copper_shield::lists::{Kind, rules_from_line};
    for kind in [Kind::Ads, Kind::Trackers, Kind::Cookies, Kind::Regional] {
        blocker.add(&switch(
            shell,
            kind.title(),
            &shield::kind_detail::<Gtk>(kind),
            shield::kind_on(shell, kind),
            move |s, on| shield::set_kind(s, kind, on),
        ));
    }
    let own = line(Kind::Custom.title(), &shield::custom_detail(shell));
    let save = button("Save", false);
    own.add_suffix(&save);
    blocker.add(&own);
    let (rules, url) = {
        let s = shell.settings();
        (
            s.shield_custom_rules()
                .split('\n')
                .collect::<Vec<_>>()
                .join(" "),
            s.shield_custom_url().to_string(),
        )
    };
    let address = adw::EntryRow::new();
    address.set_title("A filter list's address (https://…)");
    address.set_text(&url);
    blocker.add(&address);
    let typed = adw::EntryRow::new();
    typed.set_title("||ads.example.com^   ##.banner   example.com##.popup");
    typed.set_text(&rules);
    blocker.add(&typed);
    let weak = shell.downgrade();
    let (row, typed, address) = (own.downgrade(), typed.downgrade(), address.downgrade());
    save.connect_clicked(move |_| {
        let (Some(s), Some(own), Some(typed), Some(address)) = (
            weak.upgrade(),
            row.upgrade(),
            typed.upgrade(),
            address.upgrade(),
        ) else {
            return;
        };
        let rules = rules_from_line(&typed.text());
        let shown = own.downgrade();
        let note = shield::save_custom(&s, &rules, &address.text(), move |_, trouble| {
            if let (Some(t), Some(own)) = (trouble, shown.upgrade()) {
                own.set_subtitle(&t);
            }
        });
        own.set_subtitle(&note.unwrap_or_else(|| "Saved — loading…".into()));
    });
}
