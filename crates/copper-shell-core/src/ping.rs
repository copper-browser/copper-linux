//! The anonymous daily ping (Mac `Fork/Ping.swift`, `docs/telemetry.md`),
//! so we know how many people use Copper: at most one GET a day (UTC) to
//! `copper.exowatt.com/ping` with the version, the system, the CPU and the
//! day/week/month flags ([`copper_core::ping`]). No ID of any kind: the only
//! thing kept is `ping.last`, the day of the last ping the server took.
//! Settings › Privacy › Usage turns it off (`ping`). Never sent from a test
//! world (`COPPER_WORLD`) or a debug build; the app doesn't start it when
//! headless.

use crate::Platform;
use crate::main_loop::{MainLoop, spawn_blocking};
use crate::shell::Shell;
use copper_core::ping;
use copper_core::settings::keys;
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static STARTED: Cell<bool> = const { Cell::new(false) };
    static SENDING: Cell<bool> = const { Cell::new(false) };
}

/// Whether this build and world may ping at all.
pub fn allowed() -> bool {
    !cfg!(debug_assertions) && copper_core::platform::world().is_none()
}

/// Once the shell exists: ten seconds after launch, then hourly so a Copper
/// left open sends the next day's (and retries one that failed). `os` is
/// the system as the ping names it (`windows-10.0.26100`, `linux`).
pub fn start<P: Platform>(shell: &Shell<P>, os: String) {
    if !allowed() || STARTED.with(|s| s.replace(true)) {
        return;
    }
    let weak = shell.downgrade();
    P::Loop::spawn_local(async move {
        P::Loop::sleep(Duration::from_secs(10)).await;
        loop {
            let Some(shell) = weak.upgrade() else { return };
            send_if_due(&shell, &os);
            drop(shell);
            P::Loop::sleep(Duration::from_secs(3600)).await;
        }
    });
}

/// Send today's ping if it is on and hasn't gone yet.
pub fn send_if_due<P: Platform>(shell: &Shell<P>, os: &str) {
    let now = copper_core::date::now_unix().floor() as i64;
    let flags = {
        let s = shell.settings();
        if !s.pings() {
            return;
        }
        ping::flags(now, s.string(keys::PING_LAST))
    };
    let Some(flags) = flags else { return };
    if SENDING.with(|s| s.replace(true)) {
        return;
    }
    let address = ping::url(copper_core::version::app(), os, ping::chip(), &flags);
    let weak = shell.downgrade();
    P::Loop::spawn_local(async move {
        let ok = spawn_blocking(move || get(&address)).await.unwrap_or(false);
        SENDING.with(|s| s.set(false));
        if ok && let Some(shell) = weak.upgrade() {
            shell.update_settings(|s| s.set(keys::PING_LAST, ping::day(now)));
        }
    });
}

/// One GET, no cookies, on a thread of its own: whether the server took it.
fn get(address: &str) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    rt.block_on(async {
        let Ok(client) = reqwest::Client::builder()
            .user_agent(copper_core::version::user_agent())
            .timeout(Duration::from_secs(10))
            .build()
        else {
            return false;
        };
        client
            .get(address)
            .header("Cache-Control", "no-cache")
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
    })
}
