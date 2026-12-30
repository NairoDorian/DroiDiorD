//! System-wide shortcuts: Ctrl+Alt+Shift plus a letter, which work while another program has the
//! focus. Windows `RegisterHotKey` on a thread with its own message loop (AGENTS.md rule 6: no
//! Win32 calls on the UI thread). Each press arrives as [`crate::CoreEvent::Hotkey`].

use crate::Core;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hotkey {
    /// Bring the main window to the front.
    ShowApp,
    /// Start or stop mirroring the selected phone.
    ToggleMirror,
    /// Save a screenshot of the selected phone.
    Screenshot,
    /// Exit Ghost click-through mode on all standalone phone windows.
    ExitGhost,
    /// Switch to the next connected Android device.
    NextDevice,
}

impl Hotkey {
    pub const ALL: [Hotkey; 5] =
        [Hotkey::ShowApp, Hotkey::ToggleMirror, Hotkey::Screenshot, Hotkey::ExitGhost, Hotkey::NextDevice];

    /// The letter pressed with Ctrl+Alt+Shift (Ctrl+Alt alone is AltGr on many layouts).
    pub fn letter(self) -> char {
        match self {
            Hotkey::ShowApp => 'D',
            Hotkey::ToggleMirror => 'M',
            Hotkey::Screenshot => 'S',
            Hotkey::ExitGhost => 'G',
            Hotkey::NextDevice => 'N',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Hotkey::ShowApp => "Show this window",
            Hotkey::ToggleMirror => "Start or stop mirroring the selected phone",
            Hotkey::Screenshot => "Screenshot of the selected phone",
            Hotkey::ExitGhost => "Exit Ghost click-through mode on phone windows",
            Hotkey::NextDevice => "Switch to the next connected Android device",
        }
    }

    /// `Ctrl+Alt+Shift+D`
    pub fn keys(self) -> String {
        format!("Ctrl+Alt+Shift+{}", self.letter())
    }
}

/// Registers every [`Hotkey`] for this process. A combination another program already holds is
/// skipped with a log line. Does nothing off Windows.
pub fn start(core: &Core) {
    #[cfg(windows)]
    win::start(core.event_sender());
    #[cfg(not(windows))]
    let _ = core;
}

#[cfg(windows)]
mod win {
    use super::Hotkey;
    use crate::CoreEvent;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::mpsc::UnboundedSender;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

    static STARTED: AtomicBool = AtomicBool::new(false);

    pub fn start(events: UnboundedSender<CoreEvent>) {
        if STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        let log_events = events.clone();
        let spawned = std::thread::Builder::new().name("hotkeys".into()).spawn(move || {
            let mut registered = Vec::new();
            for (ix, key) in Hotkey::ALL.iter().enumerate() {
                let id = ix as i32 + 1;
                let modifiers = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
                // The virtual-key code of an upper-case letter is its ASCII code. Ids start at 1.
                if unsafe { RegisterHotKey(None, id, modifiers, key.letter() as u32) }.is_ok() {
                    registered.push(id);
                } else {
                    let _ = events.send(CoreEvent::Log {
                        source: "shortcuts".into(),
                        line: format!("{} is taken by another program; that shortcut is off", key.keys()),
                    });
                }
            }
            if registered.is_empty() {
                return;
            }
            let mut msg = MSG::default();
            // 0 = WM_QUIT, -1 = error: both end the loop. Hotkeys go to the thread's queue (no window).
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                if msg.message == WM_HOTKEY
                    && let Some(key) = Hotkey::ALL.get(msg.wParam.0.wrapping_sub(1))
                    && events.send(CoreEvent::Hotkey(*key)).is_err()
                {
                    break;
                }
            }
            for id in registered {
                let _ = unsafe { UnregisterHotKey(None, id) };
            }
        });
        if let Err(e) = spawned {
            STARTED.store(false, Ordering::Release);
            let _ = log_events
                .send(CoreEvent::Log { source: "shortcuts".into(), line: format!("global shortcuts are off: {e}") });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_distinct_upper_case() {
        let letters: std::collections::HashSet<char> = Hotkey::ALL.iter().map(|k| k.letter()).collect();
        assert_eq!(letters.len(), Hotkey::ALL.len());
        assert!(letters.iter().all(char::is_ascii_uppercase), "virtual-key codes are upper-case ASCII");
        assert_eq!(Hotkey::ShowApp.keys(), "Ctrl+Alt+Shift+D");
    }
}
