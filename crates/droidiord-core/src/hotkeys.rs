//! System-wide shortcuts: Ctrl+Alt+Shift plus a letter, which work while another program has the
//! focus. Windows `RegisterHotKey` on a thread with its own message loop (AGENTS.md rule 6: no
//! Win32 calls on the UI thread). Each press arrives as [`CoreEvent::Hotkey`].

use crate::{Core, CoreEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hotkey {
    /// Bring the main window to the front.
    ShowApp,
    /// Start or stop mirroring the selected phone.
    ToggleMirror,
    /// Save a screenshot of the selected phone.
    Screenshot,
}

impl Hotkey {
    pub const ALL: [Hotkey; 3] = [Hotkey::ShowApp, Hotkey::ToggleMirror, Hotkey::Screenshot];

    /// The letter pressed with Ctrl+Alt+Shift (Ctrl+Alt alone is AltGr on many layouts).
    pub fn letter(self) -> char {
        match self {
            Hotkey::ShowApp => 'D',
            Hotkey::ToggleMirror => 'M',
            Hotkey::Screenshot => 'S',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Hotkey::ShowApp => "Show this window",
            Hotkey::ToggleMirror => "Start or stop mirroring the selected phone",
            Hotkey::Screenshot => "Screenshot of the selected phone",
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
    win::start(core.clone());
    #[cfg(not(windows))]
    let _ = core;
}

#[cfg(windows)]
mod win {
    use super::Hotkey;
    use crate::{Core, CoreEvent};
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey};
    use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

    pub fn start(core: Core) {
        let thread_core = core.clone();
        let spawned = std::thread::Builder::new().name("hotkeys".into()).spawn(move || {
            let core = thread_core;
            for (ix, key) in Hotkey::ALL.iter().enumerate() {
                let modifiers = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
                // The virtual-key code of an upper-case letter is its ASCII code. Ids start at 1.
                if unsafe { RegisterHotKey(None, ix as i32 + 1, modifiers, key.letter() as u32) }.is_err() {
                    super::log(&core, format!("{} is taken by another program; that shortcut is off", key.keys()));
                }
            }
            let mut msg = MSG::default();
            // 0 = WM_QUIT, -1 = error: both end the loop. Hotkeys go to the thread's queue (no window).
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                if msg.message == WM_HOTKEY
                    && let Some(key) = Hotkey::ALL.get(msg.wParam.0.wrapping_sub(1))
                {
                    core.emit(CoreEvent::Hotkey(*key));
                }
            }
        });
        if let Err(e) = spawned {
            super::log(&core, format!("global shortcuts are off: {e}"));
        }
    }
}

#[cfg(windows)]
fn log(core: &Core, line: String) {
    core.emit(CoreEvent::Log { source: "shortcuts".into(), line });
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
