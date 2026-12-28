//! The application: one `adw::Application` (`com.copperbrowser.Copper`), one
//! window. A second `copper example.com` hands its addresses to the running
//! one. Scripted runs (`--screenshot`, `--selftest-ui`) and test worlds
//! (`COPPER_WORLD`) never join a running Copper.
//!
//! `copper://cloud/join?code=…` (the instance's Open in Copper, the
//! desktop's `x-scheme-handler/copper`) never opens as a tab: it opens
//! Settings › Cloud with the code ([`crate::cloud::open_join`]), whether it
//! came on this command line, from a second `copper`, or through
//! `GApplication.Open`.

use crate::control;
use crate::options::Options;
use crate::shell::GtkShell;
use crate::shell::{OpenTab, Shell};
use copper_shell_core::{Question, ShellView};
use gtk4::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::process::ExitCode;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    /// The wake signal the morning page listens for ([`morning_page`]).
    static WAKE: RefCell<Option<gio::SignalSubscription>> = const { RefCell::new(None) };
    /// The question before quitting is on screen ([`asks_to_quit`]).
    static ASKING: Cell<bool> = const { Cell::new(false) };
}

/// The process exit code a scripted run sets.
static EXIT: AtomicI32 = AtomicI32::new(0);

/// Set the exit code (the self-test's verdict).
pub fn set_exit(code: i32) {
    EXIT.store(code, Ordering::SeqCst);
}

pub fn run(opts: Options) -> ExitCode {
    let world = std::env::var("COPPER_WORLD").is_ok_and(|w| !w.trim().is_empty());
    let mut flags =
        gio::ApplicationFlags::HANDLES_COMMAND_LINE | gio::ApplicationFlags::HANDLES_OPEN;
    if opts.scripted() || world {
        flags |= gio::ApplicationFlags::NON_UNIQUE;
    }
    let app = adw::Application::new(Some(crate::APP_ID), flags);
    // Logging out of a desktop that speaks the session protocol asks the app
    // to quit, which runs `shutdown` (and the session is written).
    app.set_register_session(true);
    app.connect_startup(|_| quit_on_signals());
    app.connect_command_line(|app, cmd| {
        let args: Vec<String> = cmd
            .arguments()
            .iter()
            .skip(1)
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let opts = Options::parse(args).unwrap_or_default();
        activate(app, opts);
        glib::ExitCode::SUCCESS
    });
    // `GApplication.Open` (a launcher that activates over D-Bus): the same
    // as addresses on the command line.
    app.connect_open(|app, files, _hint| {
        let open: Vec<String> = files.iter().map(|f| f.uri().to_string()).collect();
        activate(
            app,
            Options {
                open,
                ..Default::default()
            },
        );
    });
    app.connect_shutdown(|_| {
        SHELL.with(|s| {
            if let Some(shell) = s.borrow_mut().take() {
                shell.shutdown();
            }
        });
    });
    let args: Vec<String> = std::env::args().collect();
    let code = app.run_with_args(&args);
    let scripted = EXIT.load(Ordering::SeqCst);
    if scripted != 0 {
        return ExitCode::from(scripted.clamp(1, 255) as u8);
    }
    if code == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn activate(app: &adw::Application, opts: Options) {
    let existing = SHELL.with(|s| s.borrow().clone());
    let shell = match existing {
        Some(s) => {
            s.window().present();
            s
        }
        None => {
            let shell = crate::shell::build(app, opts.clone());
            control::install(&shell);
            SHELL.with(|s| *s.borrow_mut() = Some(shell.clone()));
            hooks(&shell, &opts);
            morning_page(&shell);
            shell
        }
    };
    let mut first = true;
    let mut joined = false;
    for address in &opts.open {
        // Copper Cloud's own links before anything reads it as an address.
        if copper_shell_core::cloud::join::is_cloud_link(address) {
            join_when_shown(&shell, address.clone());
            joined = true;
            continue;
        }
        if let Some(url) = command_line_url(address).or_else(|| shell.destination(address)) {
            shell.open(
                &url,
                OpenTab {
                    foreground: first,
                    ..Default::default()
                },
            );
            first = false;
        }
    }
    if !joined
        && shell.active_id().is_some()
        && let Some(p) = shell.active_page()
    {
        crate::palette::p_focus(&p);
    }
}

/// [`crate::cloud::open_join`] once the window is on screen (a first launch
/// with the link builds the window just now; Settings opens over it).
fn join_when_shown(shell: &Shell, link: String) {
    let window = shell.window().clone();
    if window.is_mapped() {
        crate::cloud::open_join(shell, &link);
        return;
    }
    let weak = shell.downgrade();
    let pending = std::rc::Rc::new(std::cell::Cell::new(Some(link)));
    window.connect_map(move |_| {
        let Some(link) = pending.take() else { return };
        let weak = weak.clone();
        glib::idle_add_local_once(move || {
            if let Some(shell) = weak.upgrade() {
                crate::cloud::open_join(&shell, &link);
            }
        });
    });
}

/// The morning page ([`copper_shell_core::daily`]): now (the session is
/// back, before the command line's addresses, which stay in front), each
/// time the window comes to the front, and when the computer wakes
/// (logind's `PrepareForSleep(false)`) with the window in front.
fn morning_page(shell: &Shell) {
    use copper_shell_core::daily;
    type Calendar = crate::platform::Glib;
    daily::check::<Calendar, _>(shell);
    let weak = shell.downgrade();
    shell.window().connect_is_active_notify(move |w| {
        if w.is_active()
            && let Some(s) = weak.upgrade()
        {
            daily::check::<Calendar, _>(&s);
        }
    });
    let weak = shell.downgrade();
    gio::bus_get(gio::BusType::System, gio::Cancellable::NONE, move |bus| {
        let Ok(bus) = bus else { return };
        let woke = bus.subscribe_to_signal(
            Some("org.freedesktop.login1"),
            Some("org.freedesktop.login1.Manager"),
            Some("PrepareForSleep"),
            Some("/org/freedesktop/login1"),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let woke = signal.parameters.get::<(bool,)>() == Some((false,));
                if let Some(s) = weak.upgrade().filter(|s| woke && s.window().is_active()) {
                    daily::check::<Calendar, _>(&s);
                }
            },
        );
        WAKE.with(|w| w.replace(Some(woke)));
    });
}

/// Quit (Ctrl+Q), once [`asks_to_quit`] has nothing to ask.
pub fn quit(shell: &Shell) {
    if !asks_to_quit(shell) {
        shell.shutdown();
        shell.app().quit();
    }
}

/// While something downloads, quitting asks first: WebKit deletes the part
/// that arrived and nothing remembers the address. True when it asked (or
/// is still asking); saying yes quits. Signals ([`quit_on_signals`]) never
/// ask, so a logout is not held up.
pub fn asks_to_quit(shell: &Shell) -> bool {
    if ASKING.get() {
        return true;
    }
    let title = match shell.downloads().model(shell).active_count() {
        0 => return false,
        1 => "Quit while a download is running?".to_owned(),
        n => format!("Quit while {n} downloads are running?"),
    };
    ASKING.set(true);
    let weak = shell.downgrade();
    shell.view().ask(
        shell,
        Question {
            title,
            detail: Some("What has arrived so far is deleted.".into()),
            deny: "Keep Downloading".into(),
            allow: "Quit".into(),
        },
        Box::new(move |leave| {
            ASKING.set(false);
            if leave && let Some(s) = weak.upgrade() {
                s.shutdown();
                s.app().quit();
            }
        }),
    );
    true
}

// GLib's Unix signal source (glib-rs 0.22 moved its wrapper to the
// `glib-unix` crate; the function is in libglib, already linked).
#[link(name = "glib-2.0")]
unsafe extern "C" {
    fn g_unix_signal_add_full(
        priority: i32,
        signum: i32,
        handler: glib::ffi::GSourceFunc,
        user_data: glib::ffi::gpointer,
        notify: glib::ffi::GDestroyNotify,
    ) -> u32;
}

const SIGHUP: i32 = 1;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

/// How many quit signals have arrived.
static SIGNALS: AtomicI32 = AtomicI32::new(0);

/// SIGTERM (logout, shutdown, `systemctl --user stop`, `kill`), SIGINT
/// (Ctrl+C in a terminal) and SIGHUP (the terminal went away) quit the way
/// Quit does: the main loop stops, `shutdown` writes the session, history
/// and settings, then the process exits. Without this a tab closed in the
/// last half second (the saver's debounce) came back after a logout. A
/// second signal while that is under way exits at once.
fn quit_on_signals() {
    for signum in [SIGHUP, SIGINT, SIGTERM] {
        // SAFETY: GLib owns the source on the default main context; the
        // callback is a plain function and its data is the signal number
        // carried in the pointer (never dereferenced).
        unsafe {
            g_unix_signal_add_full(
                glib::ffi::G_PRIORITY_HIGH,
                signum,
                Some(on_signal),
                signum as usize as glib::ffi::gpointer,
                None,
            );
        }
    }
}

unsafe extern "C" fn on_signal(data: glib::ffi::gpointer) -> glib::ffi::gboolean {
    let signum = data as usize as i32;
    if SIGNALS.fetch_add(1, Ordering::SeqCst) > 0 {
        eprintln!("copper: signal {signum} again, exiting now");
        std::process::exit(128 + signum);
    }
    tracing::info!(signal = signum, "quitting on signal");
    match gio::Application::default() {
        Some(app) => app.quit(),
        None => std::process::exit(128 + signum),
    }
    glib::ffi::GTRUE
}

/// An argument that is already a whole address (`data:` with spaces
/// included) or a file that exists.
pub fn command_line_url(arg: &str) -> Option<String> {
    if let Ok(u) = url::Url::parse(arg)
        && matches!(u.scheme(), "http" | "https" | "file" | "data" | "about")
    {
        return Some(u.to_string());
    }
    let path = std::path::Path::new(arg);
    if (arg.starts_with('/') || arg.starts_with('.')) && path.exists() {
        let abs = std::fs::canonicalize(path).ok()?;
        return url::Url::from_file_path(abs).ok().map(|u| u.to_string());
    }
    None
}

/// The debug hooks: `--screenshot`, `--selftest-ui`.
fn hooks(shell: &Shell, opts: &Options) {
    if let Some(path) = opts.screenshot.clone() {
        let weak = shell.downgrade();
        glib::spawn_future_local(async move {
            settle(&weak, Duration::from_secs(10)).await;
            let Some(s) = weak.upgrade() else { return };
            match crate::screenshot::save(s.window().upcast_ref(), &path) {
                Ok(()) => println!("copper: saved {}", path.display()),
                Err(e) => {
                    eprintln!("copper: screenshot failed: {e}");
                    set_exit(1);
                }
            }
            s.shutdown();
            s.app().quit();
        });
    }
    #[cfg(debug_assertions)]
    if let Some(phase) = opts.selftest.clone() {
        let out = opts
            .selftest_out
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("copper-selftest"));
        crate::selftest::start(shell, phase, out);
    }
}

/// Wait until the window is drawn and the selected page has loaded (or
/// `limit` passes), then a beat more for the last paint.
pub async fn settle(weak: &crate::shell::WeakShell, limit: Duration) {
    use copper_engine::PageView;
    let start = Instant::now();
    loop {
        glib::timeout_future(Duration::from_millis(100)).await;
        let Some(s) = weak.upgrade() else { return };
        let drawn = s.window().width() > 0;
        let loaded = match s.active_page() {
            Some(p) => !p.is_loading() && p.url().is_some(),
            None => true,
        };
        if (drawn && loaded) || start.elapsed() > limit {
            break;
        }
    }
    glib::timeout_future(Duration::from_millis(600)).await;
}

#[cfg(test)]
mod tests {
    use super::command_line_url;

    #[test]
    fn command_line_addresses() {
        assert_eq!(
            command_line_url("data:text/html,<b>a b</b>").as_deref(),
            Some("data:text/html,<b>a b</b>")
        );
        assert_eq!(
            command_line_url("https://example.com").as_deref(),
            Some("https://example.com/")
        );
        assert_eq!(
            command_line_url("example.com"),
            None,
            "left to the field's rules"
        );
        assert_eq!(command_line_url("rust lifetimes"), None);
        assert!(command_line_url("/").unwrap().starts_with("file:///"));
    }
}
