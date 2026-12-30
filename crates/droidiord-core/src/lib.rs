//! DroiDiorD backend. No UI code lives here.
//!
//! * [`Core`]      : the handle the UI holds: async runtime, shared state, event channel.
//! * [`scrcpy`]    : typed session config, CLI argument builder, binary resolution, `--list-*` parsers.
//! * [`schema`]    : every scrcpy flag as a descriptor, so the UI renders the options generically.
//! * [`adb`]       : adb wrapper: device listing, wireless connect and pair, device tracker.
//! * [`session`]   : mirror sessions (one scrcpy process per device) and their exit watcher.
//! * [`dex`]       : desktop mode: one scrcpy window per Android app on its own virtual display.
//! * [`dex_wm`]    : focus, minimize and tile those windows through the OS.
//! * [`hotkeys`]   : system-wide shortcuts (Ctrl+Alt+Shift+letter).
//! * [`device`]    : per-device tools: screenshot, install, push, telemetry, clipboard, input.
//! * [`apps`]      : installed packages: list, force-stop, uninstall, clear data.
//! * [`detect`]    : device capabilities from `scrcpy --list-*`.
//! * [`discovery`] : mDNS discovery and Android 11+ QR pairing.
//! * [`binaries`]  : in-app scrcpy + adb installer and updater.
//! * [`desktop`]   : the desktop-mode shell layout (wallpaper, shortcuts, folders, pins).
//! * [`presets`]   : presets, device profiles and per-device overrides.
//! * [`store`]     : SQLite storage: presets, device profiles, history, shells, settings.
//! * [`backup`]    : settings backup file (compatible with OMEGUI's).
//! * [`logbook`]   : the log dock's ring buffer.
//! * [`friendly`]  : turn raw scrcpy and adb errors into a sentence with a next step.
//! * [`fallback`]  : the safer settings to retry with after scrcpy fails to start.
//! * [`reconnect`] : the schedule used to bring back a device that dropped.
//! * [`tasks`]     : which app runs on which display (`dumpsys activity activities`).
//! * [`files`], [`notifications`], [`media`], [`quick`]: the phone's storage, notifications, now
//!   playing and quick settings over plain adb (no app on the phone).
//! * [`helper`]    : a small jar run with `app_process` for what adb cannot do (app icons, app names).
//! * [`companion`] : the optional companion app (notification buttons, replies, dismiss).

pub mod adb;
pub mod apps;
pub mod backup;
pub mod binaries;
pub mod companion;
pub mod desktop;
pub mod detect;
pub mod device;
pub mod dex;
pub mod dex_wm;
pub mod discovery;
pub mod emulator;
pub mod error;
pub mod events;
pub mod fallback;
pub mod files;
pub mod friendly;
pub mod helper;
pub mod hotkeys;
pub mod keymap;
pub mod logbook;
pub mod logcat;
pub mod macros;
pub mod mcp;
pub mod media;
pub mod mic;
pub mod notifications;
pub mod ocr;
pub mod panic_log;
pub mod paths;
pub mod perf;
pub mod portable;
pub mod presets;
pub mod process;
pub mod quick;
pub mod reconnect;
pub mod schema;
pub mod scrcpy;
pub mod scroll_shot;
pub mod session;
pub mod state;
pub mod store;
pub mod system;
pub mod tasks;

mod db;

pub use error::{Error, Result};
pub use events::CoreEvent;

use state::AppState;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

/// The backend handle. Cheap to clone; every clone shares one runtime, one
/// state and one event channel.
///
/// GPUI runs its own executor, and `tokio::process` needs a tokio reactor, so
/// the core owns a small tokio runtime. The UI calls [`Core::spawn`] and awaits
/// the returned handle from a GPUI task: a `JoinHandle` can be awaited from any
/// executor.
#[derive(Clone)]
pub struct Core {
    inner: Arc<Inner>,
}

/// Non-owning handle for background loops (like `adb track-devices`) so they
/// do not keep the tokio runtime alive in an `Arc` cycle.
#[derive(Clone)]
pub struct WeakCore {
    inner: Weak<Inner>,
}

impl WeakCore {
    pub fn is_shutting_down(&self) -> bool {
        self.inner.upgrade().is_none_or(|inner| inner.shutting_down.load(Ordering::Acquire))
    }

    pub fn emit(&self, event: CoreEvent) -> bool {
        let Some(inner) = self.inner.upgrade() else { return false };
        inner.events.send(event).is_ok()
    }
}

struct Inner {
    runtime: tokio::runtime::Runtime,
    state: AppState,
    events: UnboundedSender<CoreEvent>,
    shutting_down: AtomicBool,
}

impl Core {
    /// Build the backend. The receiver yields every [`CoreEvent`]; the UI
    /// drains it from one task for the lifetime of the app.
    pub fn new() -> Result<(Self, UnboundedReceiver<CoreEvent>)> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name(format!("{}-core", brand::SLUG))
            .enable_all()
            .build()?;
        let (events, receiver) = unbounded_channel();
        let core = Self {
            inner: Arc::new(Inner {
                runtime,
                state: AppState::default(),
                events,
                shutting_down: AtomicBool::new(false),
            }),
        };
        Ok((core, receiver))
    }

    pub fn downgrade(&self) -> WeakCore {
        WeakCore { inner: Arc::downgrade(&self.inner) }
    }

    pub fn event_sender(&self) -> UnboundedSender<CoreEvent> {
        self.inner.events.clone()
    }

    pub fn is_shutting_down(&self) -> bool {
        self.inner.shutting_down.load(Ordering::Acquire)
    }

    /// Run `future` on the core runtime.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.inner.runtime.spawn(future)
    }

    /// Run blocking work (mDNS browsing, archive extraction) off the async workers.
    pub fn spawn_blocking<F, T>(&self, work: F) -> JoinHandle<T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        self.inner.runtime.spawn_blocking(work)
    }

    pub fn state(&self) -> &AppState {
        &self.inner.state
    }

    /// Send an event to the UI. Never blocks; a closed channel (UI gone) is ignored.
    pub fn emit(&self, event: CoreEvent) {
        let _ = self.inner.events.send(event);
    }

    /// Start the `adb track-devices` watcher. Call once after [`Core::new`].
    pub fn start_device_tracker(&self) {
        adb::spawn_device_tracker(self.clone());
    }

    /// Stop everything the app started: mirror sessions, DeX windows, the
    /// pairing flow. Blocking; call it on quit.
    ///
    /// The adb server is shared with other tools (Android Studio, other
    /// scrcpy front ends), so it is left running; Settings › Diagnostics has
    /// "Restart adb" for when it misbehaves.
    pub fn shutdown(&self) {
        self.inner.shutting_down.store(true, Ordering::Release);
        let state = self.state();
        if let Ok(mut sessions) = state.sessions.lock() {
            for (_serial, mut session) in sessions.drain() {
                let _ = session.child.start_kill();
            }
        }
        state.cancel_pairing();
        if let Ok(mut dex) = state.dex.lock() {
            for (_id, mut session) in dex.drain() {
                let _ = session.child.start_kill();
            }
        }
        mic::shutdown(self);
    }
}

/// Install structured logging to stderr and to a new session file in
/// [`paths::logs_dir`] (release builds have no console, so the file is the
/// only record). Keeps the newest [`KEPT_SESSION_LOGS`] files. Honors
/// `RUST_LOG`. Returns the session file, if it could be created.
pub fn init_logging() -> Option<std::path::PathBuf> {
    use tracing_subscriber::fmt::writer::MakeWriterExt;
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "droidiord=info,droidiord_core=info,droidiord_update=info,droidiord_mirror=info".into())
    };
    let dir = paths::logs_dir();
    prune_session_logs(&dir, KEPT_SESSION_LOGS - 1);
    let name = format!("session-{}-{}.log", chrono::Local::now().format("%Y%m%d-%H%M%S"), std::process::id());
    let path = dir.join(name);
    match std::fs::File::create(&path) {
        Ok(file) => {
            let writer = std::io::stderr.and(std::sync::Mutex::new(file));
            let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(writer).with_env_filter(filter()).try_init();
            Some(path)
        }
        Err(_) => {
            let _ = tracing_subscriber::fmt().with_env_filter(filter()).try_init();
            None
        }
    }
}

/// How many session logs stay in the logs folder.
pub const KEPT_SESSION_LOGS: usize = 10;

/// Delete the oldest `session-*.log` files so at most `keep` remain.
fn prune_session_logs(dir: &std::path::Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut logs: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("session-") && n.ends_with(".log"))
        })
        .collect();
    // The names start with a sortable timestamp.
    logs.sort();
    let excess = logs.len().saturating_sub(keep);
    for old in &logs[..excess] {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(test)]
mod log_tests {
    #[test]
    fn prune_keeps_the_newest_session_logs() {
        let dir = std::env::temp_dir().join(format!("{}-logs-{}", brand::SLUG, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for day in 1..=5 {
            std::fs::write(dir.join(format!("session-2026120{day}-000000-1.log")), "x").unwrap();
        }
        std::fs::write(dir.join("crash.log"), "keep").unwrap();
        super::prune_session_logs(&dir, 2);
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, ["crash.log", "session-20261204-000000-1.log", "session-20261205-000000-1.log"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
