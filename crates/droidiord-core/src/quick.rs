//! Quick settings over adb (`settings`, `svc`, `cmd`), no app on the phone needed.
//!
//! Every command here was run on an Android 15 emulator (2026-12-22): each setter changed the value
//! the reader shows, and back.

use serde::{Deserialize, Serialize};

use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Toggle {
    Wifi,
    Bluetooth,
    MobileData,
    Airplane,
    Location,
    DoNotDisturb,
    AutoRotate,
    AutoBrightness,
}

impl Toggle {
    pub const ALL: [Toggle; 8] = [
        Toggle::Wifi,
        Toggle::Bluetooth,
        Toggle::MobileData,
        Toggle::Airplane,
        Toggle::Location,
        Toggle::DoNotDisturb,
        Toggle::AutoRotate,
        Toggle::AutoBrightness,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Toggle::Wifi => "Wi-Fi",
            Toggle::Bluetooth => "Bluetooth",
            Toggle::MobileData => "Mobile data",
            Toggle::Airplane => "Airplane mode",
            Toggle::Location => "Location",
            Toggle::DoNotDisturb => "Do not disturb",
            Toggle::AutoRotate => "Auto-rotate",
            Toggle::AutoBrightness => "Auto brightness",
        }
    }

    /// The `settings` namespace and key that hold the state.
    fn key(self) -> (&'static str, &'static str) {
        match self {
            Toggle::Wifi => ("global", "wifi_on"),
            Toggle::Bluetooth => ("global", "bluetooth_on"),
            Toggle::MobileData => ("global", "mobile_data"),
            Toggle::Airplane => ("global", "airplane_mode_on"),
            Toggle::Location => ("secure", "location_mode"),
            Toggle::DoNotDisturb => ("global", "zen_mode"),
            Toggle::AutoRotate => ("system", "accelerometer_rotation"),
            Toggle::AutoBrightness => ("system", "screen_brightness_mode"),
        }
    }

    /// The shell command that switches it on or off.
    // shortcut: `cmd connectivity airplane-mode` and `cmd location` need Android 11+; older phones
    // report an error. Add `settings put` fallbacks if users on Android 10 or older ask.
    pub fn command(self, on: bool) -> String {
        let (enable, disable) = match self {
            Toggle::Wifi => ("svc wifi enable", "svc wifi disable"),
            Toggle::Bluetooth => ("svc bluetooth enable", "svc bluetooth disable"),
            Toggle::MobileData => ("svc data enable", "svc data disable"),
            Toggle::Airplane => ("cmd connectivity airplane-mode enable", "cmd connectivity airplane-mode disable"),
            Toggle::Location => ("cmd location set-location-enabled true", "cmd location set-location-enabled false"),
            Toggle::DoNotDisturb => ("cmd notification set_dnd priority", "cmd notification set_dnd off"),
            Toggle::AutoRotate => {
                ("settings put system accelerometer_rotation 1", "settings put system accelerometer_rotation 0")
            }
            Toggle::AutoBrightness => {
                ("settings put system screen_brightness_mode 1", "settings put system screen_brightness_mode 0")
            }
        };
        (if on { enable } else { disable }).to_string()
    }
}

/// Android audio streams exposed by `cmd media_session volume`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VolumeStream {
    Media,
    Ring,
    Notification,
    Alarm,
}

impl VolumeStream {
    pub const ALL: [VolumeStream; 4] =
        [VolumeStream::Media, VolumeStream::Ring, VolumeStream::Notification, VolumeStream::Alarm];

    /// Android `AudioManager.STREAM_*` numeric identifier.
    pub fn stream_id(self) -> u32 {
        match self {
            VolumeStream::Media => 3,
            VolumeStream::Ring => 2,
            VolumeStream::Notification => 5,
            VolumeStream::Alarm => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            VolumeStream::Media => "Media",
            VolumeStream::Ring => "Ring",
            VolumeStream::Notification => "Notification",
            VolumeStream::Alarm => "Alarm",
        }
    }

    fn key(self) -> &'static str {
        match self {
            VolumeStream::Media => "vol_music",
            VolumeStream::Ring => "vol_ring",
            VolumeStream::Notification => "vol_notif",
            VolumeStream::Alarm => "vol_alarm",
        }
    }
}

/// What the phone's quick settings show.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickState {
    /// Each toggle the phone reported; a missing one means the phone has no such setting.
    pub toggles: Vec<(Toggle, bool)>,
    /// Screen brightness, 0..=255.
    pub brightness: Option<u32>,
    /// Media volume and its maximum.
    pub volume: Option<(u32, u32)>,
    /// Per-stream volumes reported by `cmd media_session volume`.
    #[serde(default)]
    pub volumes: Vec<(VolumeStream, u32, u32)>,
}

impl QuickState {
    pub fn get(&self, toggle: Toggle) -> Option<bool> {
        self.toggles.iter().find(|(t, _)| *t == toggle).map(|(_, on)| *on)
    }

    pub fn volume_of(&self, stream: VolumeStream) -> Option<(u32, u32)> {
        self.volumes
            .iter()
            .find(|(s, _, _)| *s == stream)
            .map(|(_, cur, max)| (*cur, *max))
            .or_else(|| (stream == VolumeStream::Media).then_some(self.volume).flatten())
    }
}

/// Reads every toggle, the brightness and the media volume in one adb call.
pub async fn read(serial: &str) -> Result<QuickState> {
    Ok(parse(&crate::device::run_shell(serial, &read_script()).await?))
}

pub async fn set(serial: &str, toggle: Toggle, on: bool) -> Result<()> {
    crate::device::run_shell(serial, &toggle.command(on)).await.map(drop)
}

/// Sets the screen brightness (0..=255) and turns auto brightness off, as the phone's slider does.
pub async fn set_brightness(serial: &str, level: u32) -> Result<()> {
    let level = level.min(255);
    let script = format!("settings put system screen_brightness_mode 0; settings put system screen_brightness {level}");
    crate::device::run_shell(serial, &script).await.map(drop)
}

pub async fn set_stream_volume(serial: &str, stream: VolumeStream, level: u32) -> Result<()> {
    let id = stream.stream_id();
    crate::device::run_shell(serial, &format!("cmd media_session volume --stream {id} --set {level}")).await.map(drop)
}

pub async fn set_volume(serial: &str, level: u32) -> Result<()> {
    set_stream_volume(serial, VolumeStream::Media, level).await
}

fn read_script() -> String {
    let mut script: Vec<String> = Toggle::ALL
        .iter()
        .map(|t| {
            let (ns, key) = t.key();
            format!("echo {key}=$(settings get {ns} {key})")
        })
        .collect();
    script.push("echo screen_brightness=$(settings get system screen_brightness)".into());
    for stream in VolumeStream::ALL {
        let key = stream.key();
        let id = stream.stream_id();
        script
            .push(format!("echo {key}=$(cmd media_session volume --stream {id} --get 2>/dev/null | grep 'volume is')"));
    }
    script.join("; ")
}

fn parse_volume_line(v: &str) -> Option<(u32, u32)> {
    // `[V] volume is 5 in range [0..15]`
    let rest = v.split("volume is ").nth(1)?;
    let (level, range) = rest.split_once(" in range [")?;
    let max = range.split(']').next()?.split("..").nth(1)?;
    Some((level.trim().parse().ok()?, max.trim().parse().ok()?))
}

pub fn parse(output: &str) -> QuickState {
    let value = |key: &str| {
        output
            .lines()
            .find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='))
            .map(str::trim)
            .filter(|v| !v.is_empty() && *v != "null")
    };
    let toggles = Toggle::ALL
        .iter()
        .filter_map(|&t| {
            let n: u32 = value(t.key().1)?.parse().ok()?;
            // wifi_on 2 and bluetooth_on 2 mean "on, kept on in airplane mode", wifi_on 3 "off because of
            // airplane mode"; location_mode 3 is on; zen_mode 1..3 are the do-not-disturb levels.
            Some((t, n != 0 && !(t == Toggle::Wifi && n == 3)))
        })
        .collect();
    let brightness = value("screen_brightness").and_then(|v| v.parse().ok());
    let mut volumes = Vec::new();
    for stream in VolumeStream::ALL {
        let raw = value(stream.key()).or_else(|| (stream == VolumeStream::Media).then(|| value("music")).flatten());
        if let Some((cur, max)) = raw.and_then(parse_volume_line) {
            volumes.push((stream, cur, max));
        }
    }
    let volume = volumes.iter().find(|(s, _, _)| *s == VolumeStream::Media).map(|(_, cur, max)| (*cur, *max));
    QuickState { toggles, brightness, volume, volumes }
}

#[cfg(test)]
mod tests {
    use super::*;

    // From the Android 15 emulator, after switching some toggles.
    const OUT: &str = "wifi_on=0
bluetooth_on=2
mobile_data=null
airplane_mode_on=1
location_mode=3
zen_mode=1
accelerometer_rotation=0
screen_brightness_mode=1
screen_brightness=102
music=[V] volume is 5 in range [0..15]
";

    #[test]
    fn parses_toggles_brightness_and_volume() {
        let state = parse(OUT);
        assert_eq!(state.get(Toggle::Wifi), Some(false));
        assert_eq!(state.get(Toggle::Bluetooth), Some(true));
        assert_eq!(state.get(Toggle::MobileData), None);
        assert_eq!(state.get(Toggle::Airplane), Some(true));
        assert_eq!(state.get(Toggle::Location), Some(true));
        assert_eq!(state.get(Toggle::DoNotDisturb), Some(true));
        assert_eq!(state.get(Toggle::AutoRotate), Some(false));
        assert_eq!(state.get(Toggle::AutoBrightness), Some(true));
        assert_eq!(state.brightness, Some(102));
        assert_eq!(state.volume, Some((5, 15)));
        assert_eq!(state.volume_of(VolumeStream::Media), Some((5, 15)));
        assert_eq!(state.volume_of(VolumeStream::Ring), None);
        // `screen_brightness_mode` must not be read as `screen_brightness`.
        assert_eq!(parse("screen_brightness_mode=1\n").brightness, None);
    }

    #[test]
    fn parses_all_four_volume_streams_and_skips_missing() {
        let out = "vol_music=[V] volume is 8 in range [0..15]
vol_ring=[V] volume is 4 in range [0..7]
vol_notif=
vol_alarm=[V] volume is 6 in range [0..7]
";
        let state = parse(out);
        assert_eq!(state.volume, Some((8, 15)));
        assert_eq!(state.volume_of(VolumeStream::Media), Some((8, 15)));
        assert_eq!(state.volume_of(VolumeStream::Ring), Some((4, 7)));
        assert_eq!(state.volume_of(VolumeStream::Notification), None);
        assert_eq!(state.volume_of(VolumeStream::Alarm), Some((6, 7)));
        assert_eq!(state.volumes.len(), 3);
    }

    #[test]
    fn script_reads_every_toggle_and_stream() {
        let script = read_script();
        for t in Toggle::ALL {
            assert!(script.contains(&format!("settings get {} {}", t.key().0, t.key().1)), "{t:?}");
        }
        for s in VolumeStream::ALL {
            assert!(script.contains(&format!("--stream {} --get", s.stream_id())), "{s:?}");
        }
        assert_eq!(Toggle::Wifi.command(false), "svc wifi disable");
    }
}
