use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::process::Child;

/// One mirror session: the scrcpy child plus a generation counter so the exit
/// watcher spawned for it can tell "my process ended" apart from "the user
/// stopped and restarted this serial while I was sleeping".
pub struct MirrorSession {
    pub child: Child,
    pub generation: u64,
}

/// A DeX app-window: one Android app running on its own virtual display
/// (`--new-display … --start-app=+<package> --hwdec=auto`). Many can run per device.
pub struct DexSession {
    pub serial: String,
    pub package: String,
    pub app_name: String,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub hwdec: String,
    pub pid: Option<u32>,
    pub started_at: i64,
    pub child: Child,
}

/// An in-progress Android 11+ QR pairing flow (see `discovery.rs`).
pub struct PairingSession {
    pub id: u64,
    pub name: String,
    pub cancel: Arc<AtomicBool>,
}

/// Shared backend state.
///
/// The lock on each map is only ever held for a synchronous insert, remove or
/// iterate, never across an `.await`.
#[derive(Default)]
pub struct AppState {
    /// Mirror sessions, keyed by device serial (one mirror per device).
    pub sessions: Mutex<HashMap<String, MirrorSession>>,
    /// Desktop-mode (DeX) app-windows, keyed by a unique id (many per device).
    pub dex: Mutex<HashMap<String, DexSession>>,
    /// Cached Samsung One UI detection per device serial (Android-Dex #153 fix).
    pub oneui_cache: Mutex<HashMap<String, bool>>,
    /// The active QR pairing flow, if any (only one at a time).
    pub pairing: Mutex<Option<PairingSession>>,
    /// Dedicated phone microphone stream and SAR virtual microphone bridge.
    pub mic: Mutex<crate::mic::MicRuntimeState>,
    next_id: AtomicU64,
}

impl AppState {
    /// Monotonic unique id for a DeX window (`dex-0`, `dex-1`, …).
    pub fn new_id(&self) -> String {
        format!("dex-{}", self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    /// Monotonic generation number for mirror sessions.
    pub fn next_generation(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Cancel and clear the active pairing flow, if any.
    pub fn cancel_pairing(&self) {
        if let Ok(mut pairing) = self.pairing.lock()
            && let Some(session) = pairing.take()
        {
            session.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// True if pairing flow `id` is still the active one.
    pub fn is_pairing_active(&self, id: u64) -> bool {
        self.pairing.lock().ok().and_then(|p| p.as_ref().map(|s| s.id == id)).unwrap_or(false)
    }

    /// Clears the active pairing slot only if it still holds flow `id`.
    pub fn finish_pairing(&self, id: u64) {
        if let Ok(mut pairing) = self.pairing.lock()
            && pairing.as_ref().is_some_and(|s| s.id == id)
        {
            *pairing = None;
        }
    }

    /// Serials with a running mirror session.
    pub fn running_serials(&self) -> Vec<String> {
        self.sessions.lock().map(|map| map.keys().cloned().collect()).unwrap_or_default()
    }
}
