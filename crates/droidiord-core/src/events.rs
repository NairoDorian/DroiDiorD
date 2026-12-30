//! Everything the backend tells the UI without being asked.

use crate::adb::Device;
use crate::discovery::PairingEvent;

#[derive(Debug, Clone)]
pub enum CoreEvent {
    /// The adb device list changed (plug, unplug, authorize, wireless connect).
    DevicesUpdated(Vec<Device>),
    /// One line of scrcpy output. `source` is a device serial for a mirror
    /// session, or a DeX window id (`dex-3`).
    Log { source: String, line: String },
    /// A mirror session started or stopped.
    MirrorStatus { serial: String, running: bool },
    /// A mirror session ended on its own. `code`: 0 closed by the user,
    /// 1 failed to start, 2 device disconnected, `None` killed.
    MirrorExit { serial: String, code: Option<i32> },
    /// A DeX window opened or closed.
    DexChanged,
    /// Progress of the QR pairing flow.
    Pairing(PairingEvent),
    /// Progress of the scrcpy installer: stage name and percent.
    BinaryDownload { stage: String, percent: u8 },
    /// Progress of the bundled SAR virtual microphone driver installer: stage name and percent.
    SarInstall { stage: String, percent: u8 },
    /// A system-wide shortcut was pressed (see [`crate::hotkeys`]).
    Hotkey(crate::hotkeys::Hotkey),
    /// The phone's notifications changed (pushed by the companion app, see [`crate::companion::watch`]).
    PhoneChanged { serial: String },
    /// "Send to PC" on the phone left something to take (see [`crate::companion::take_shared`]).
    PhoneShared { serial: String },
    /// Batched live `adb logcat` lines (kept separate from app logs).
    LogcatBatch { serial: String, entries: Vec<crate::logcat::LogcatEntry> },
    /// A live `adb logcat` stream exited.
    LogcatStopped { serial: String, reason: Option<String> },
    /// The dedicated phone microphone stream started or stopped.
    MicStatus { running: bool, pid: Option<u32>, serial: Option<String> },
    /// The SAR virtual microphone bridge changed state or name.
    VirtualMicChanged(crate::mic::sar::VirtualMicStatus),
}
