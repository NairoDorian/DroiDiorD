//! Per-device tools over adb: screenshot, install, telemetry, clipboard, input.
//! Copying files to the phone lives in [`crate::files::push_tracked`].

use crate::adb::{combined_output, require_adb};
use crate::error::{Error, Result};
use crate::process::tokio_command;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Android key codes used by the toolbar and the DeX taskbar (`input keyevent`).
pub mod keycode {
    pub const HOME: u32 = 3;
    pub const BACK: u32 = 4;
    pub const VOLUME_UP: u32 = 24;
    pub const VOLUME_DOWN: u32 = 25;
    pub const POWER: u32 = 26;
    pub const MENU: u32 = 82;
    pub const MEDIA_PLAY_PAUSE: u32 = 85;
    pub const MEDIA_NEXT: u32 = 87;
    pub const MEDIA_PREVIOUS: u32 = 88;
    pub const VOLUME_MUTE: u32 = 164;
    pub const APP_SWITCH: u32 = 187;
    pub const BRIGHTNESS_DOWN: u32 = 220;
    pub const BRIGHTNESS_UP: u32 = 221;
    pub const SLEEP: u32 = 223;
    pub const WAKEUP: u32 = 224;
}

const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Capture the screen as PNG bytes (`adb exec-out screencap -p`).
pub async fn capture_png(serial: &str) -> Result<Vec<u8>> {
    let adb = require_adb()?;
    let output = tokio_command(&adb).args(["-s", serial, "exec-out", "screencap", "-p"]).output().await?;

    if !output.status.success() || !output.stdout.starts_with(PNG_MAGIC) {
        return Err(Error::other("screencap failed: the device may be locked or offline"));
    }
    Ok(output.stdout)
}

/// Take a screenshot and save it to `Pictures/DroiDiorD/`. Returns the file path.
pub async fn take_screenshot(serial: &str) -> Result<PathBuf> {
    let png = capture_png(serial).await?;
    let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let safe_serial = crate::files::sanitize_local_filename(serial);
    let name = format!("screenshot_{safe_serial}_{timestamp}.png");
    let path = crate::files::free_path(&crate::paths::pictures_dir(), &name);
    tokio::fs::write(&path, png).await?;
    Ok(path)
}

/// A timestamped path in `Videos/DroiDiorD/` for the Record quick toggle.
pub fn new_recording_path(format: &str) -> PathBuf {
    let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let ext = if format.trim().is_empty() { "mp4" } else { format.trim() };
    crate::paths::videos_dir().join(format!("recording_{timestamp}.{ext}"))
}

pub(crate) async fn adb_checked(serial: &str, args: &[&str]) -> Result<String> {
    let adb = require_adb()?;
    let output = tokio_command(&adb).args(["-s", serial]).args(args).output().await?;
    let combined = combined_output(&output);
    if output.status.success() { Ok(combined) } else { Err(Error::Other(combined)) }
}

/// `adb install -r <apk>`. Returns the command output.
pub async fn install_apk(serial: &str, apk_path: &str) -> Result<String> {
    adb_checked(serial, &["install", "-r", apk_path]).await
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTelemetry {
    pub battery_level: Option<u32>,
    pub battery_status: Option<String>,
    pub battery_temp: Option<f32>,
    pub is_charging: Option<bool>,
    #[serde(default)]
    pub battery_voltage_mv: Option<u32>,
    #[serde(default)]
    pub battery_health: Option<String>,
    #[serde(default)]
    pub battery_technology: Option<String>,
    #[serde(default)]
    pub battery_plugged: Option<String>,
    pub model: Option<String>,
    pub android_version: Option<String>,
    pub sdk_version: Option<u32>,
    pub screen_resolution: Option<String>,
    pub oneui_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BatteryInfo {
    pub level: Option<u32>,
    pub status: Option<String>,
    pub temp_c: Option<f32>,
    pub voltage_mv: Option<u32>,
    pub health: Option<String>,
    pub technology: Option<String>,
    pub plugged: Option<String>,
}

async fn adb_lossy(adb: &str, serial: &str, args: &[&str]) -> String {
    tokio_command(adb)
        .args(["-s", serial])
        .args(args)
        .output()
        .await
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Value of `[key]: [value]` in `getprop` output.
fn get_prop(props: &str, key: &str) -> Option<String> {
    let prefix = format!("[{key}]:");
    props.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(&prefix)?;
        let value = rest.trim().trim_start_matches('[').trim_end_matches(']').to_string();
        (!value.is_empty()).then_some(value)
    })
}

pub(crate) fn parse_battery(dump: &str) -> BatteryInfo {
    let field = |name: &str| dump.lines().find_map(|l| l.trim().strip_prefix(name)).map(str::trim);
    let level = field("level:").and_then(|v| v.parse::<u32>().ok());
    let status = field("status:").map(|v| {
        match v {
            "2" => "Charging",
            "3" => "Discharging",
            "4" => "Not charging",
            "5" => "Full",
            _ => "Unknown",
        }
        .to_string()
    });
    let temp_c = field("temperature:").and_then(|v| v.parse::<f32>().ok()).map(|t| t / 10.0);
    let voltage_mv = field("voltage:")
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&v| v > 0)
        .map(|v| if v > 100_000 { v / 1000 } else { v });
    let health = field("health:").and_then(|v| match v {
        "2" => Some("Good"),
        "3" => Some("Overheat"),
        "4" => Some("Dead"),
        "5" => Some("Over voltage"),
        "6" => Some("Failure"),
        "7" => Some("Cold"),
        "1" => Some("Unknown"),
        _ => None,
    });
    let technology = field("technology:").filter(|s| !s.is_empty()).map(str::to_string);
    let is_true = |key: &str| field(key).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let plugged = if is_true("AC powered:") {
        Some("AC".to_string())
    } else if is_true("USB powered:") {
        Some("USB".to_string())
    } else if is_true("Wireless powered:") {
        Some("Wireless".to_string())
    } else if dump.contains("AC powered:") || dump.contains("USB powered:") || dump.contains("Wireless powered:") {
        Some("Battery".to_string())
    } else {
        None
    };
    BatteryInfo { level, status, temp_c, voltage_mv, health: health.map(str::to_string), technology, plugged }
}

/// Battery, model, Android version and screen size, read over adb.
pub async fn get_telemetry(serial: &str) -> Result<DeviceTelemetry> {
    let adb = require_adb()?;

    let (battery, props, size) = tokio::join!(
        adb_lossy(&adb, serial, &["shell", "dumpsys", "battery"]),
        adb_lossy(&adb, serial, &["shell", "getprop"]),
        adb_lossy(&adb, serial, &["shell", "wm", "size"]),
    );
    let b = parse_battery(&battery);
    let is_charging = b.status.as_deref().map(|s| s == "Charging" || s == "Full");
    let screen_resolution =
        size.lines().find_map(|l| l.trim().strip_prefix("Physical size:").map(|s| s.trim().to_string()));

    Ok(DeviceTelemetry {
        battery_level: b.level,
        battery_status: b.status,
        battery_temp: b.temp_c,
        is_charging,
        battery_voltage_mv: b.voltage_mv,
        battery_health: b.health,
        battery_technology: b.technology,
        battery_plugged: b.plugged,
        model: get_prop(&props, "ro.product.model"),
        android_version: get_prop(&props, "ro.build.version.release"),
        sdk_version: get_prop(&props, "ro.build.version.sdk").and_then(|s| s.parse().ok()),
        screen_resolution,
        oneui_version: get_prop(&props, "ro.build.version.oneui"),
    })
}

/// Parse `"1080x2400"` into `(1080, 2400)`.
pub fn parse_resolution(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once('x')?;
    let w: u32 = w.trim().parse().ok()?;
    let h: u32 = h.trim().parse().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

/// Parses `wm size` output, preferring `Override size:` over `Physical size:`.
pub fn parse_wm_size(text: &str) -> Option<(u32, u32)> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("Override size:"))
        .and_then(parse_resolution)
        .or_else(|| text.lines().find_map(|l| l.trim().strip_prefix("Physical size:")).and_then(parse_resolution))
}

/// Effective screen size in pixels (`wm size`), preferring any active override.
pub async fn screen_size(serial: &str) -> Result<Option<(u32, u32)>> {
    let adb = require_adb()?;
    let size = adb_lossy(&adb, serial, &["shell", "wm", "size"]).await;
    Ok(parse_wm_size(&size))
}

/// Maps normalized `(0.0..=1.0, 0.0..=1.0)` coordinates onto each device's actual screen size and taps.
pub async fn send_tap_normalized(serial: &str, nx: f32, ny: f32, known_res: Option<(u32, u32)>) -> Result<()> {
    if !nx.is_finite() || !ny.is_finite() {
        return Err(Error::other("tap coordinates must be finite numbers"));
    }
    let (w, h) = match known_res {
        Some((w, h)) if w > 0 && h > 0 => (w, h),
        _ => screen_size(serial)
            .await?
            .ok_or_else(|| Error::other(format!("could not read screen size for {serial}")))?,
    };
    let x = (nx.clamp(0.0, 1.0) * (w.saturating_sub(1)) as f32).round() as u32;
    let y = (ny.clamp(0.0, 1.0) * (h.saturating_sub(1)) as f32).round() as u32;
    send_tap(serial, x, y).await
}

/// Read the device clipboard. Empty when the device refuses (Android 10+
/// restricts clipboard access to the focused app).
pub async fn get_clipboard(serial: &str) -> Result<String> {
    let adb = require_adb()?;
    let output = adb_lossy(&adb, serial, &["shell", "content", "read", "--uri", "content://clipboard"]).await;

    let text = output
        .lines()
        .find_map(|l| {
            let t = l.trim();
            if t.starts_with("Row:") {
                t.split(',').find_map(|part| part.trim().strip_prefix("text=").map(|s| s.to_string()))
            } else if t.starts_with("No result")
                || t.contains("Error")
                || t.contains("Exception")
                || t.starts_with("Result: Parcel(")
            {
                None
            } else if !t.is_empty() && t != "null" {
                Some(t.to_string())
            } else {
                None
            }
        })
        .unwrap_or_default();

    Ok(text)
}

/// Set the device clipboard. Uses `cmd clipboard set-text` when available,
/// falling back to typing into the focused field on older Android builds.
pub async fn set_clipboard(serial: &str, text: &str) -> Result<()> {
    if text.contains('\0') {
        return Err(Error::other("text cannot contain NUL bytes"));
    }
    let command = format!("cmd clipboard set-text {}", crate::files::sh_quote(text));
    if run_shell(serial, &command).await.is_ok() {
        return Ok(());
    }
    send_text(serial, text).await
}

async fn input(serial: &str, what: &str, args: &[String]) -> Result<()> {
    let adb = require_adb()?;
    let output = tokio_command(&adb).args(["-s", serial, "shell", "input", what]).args(args).output().await?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(Error::Other(format!("input {what} failed: {err}")));
    }
    Ok(())
}

/// Send an Android key code (see [`keycode`]).
pub async fn send_keyevent(serial: &str, keycode: u32) -> Result<()> {
    input(serial, "keyevent", &[keycode.to_string()]).await
}

/// Tap at device pixel coordinates.
pub async fn send_tap(serial: &str, x: u32, y: u32) -> Result<()> {
    input(serial, "tap", &[x.to_string(), y.to_string()]).await
}

/// Swipe between two device pixel coordinates over `duration_ms`.
pub async fn send_swipe(serial: &str, x1: u32, y1: u32, x2: u32, y2: u32, duration_ms: u32) -> Result<()> {
    input(serial, "swipe", &[x1.to_string(), y1.to_string(), x2.to_string(), y2.to_string(), duration_ms.to_string()])
        .await
}

/// Type text into the focused field (`input text`).
pub async fn send_text(serial: &str, text: &str) -> Result<()> {
    if text.contains('\0') {
        return Err(Error::other("text cannot contain NUL bytes"));
    }
    let command = format!("input text {}", crate::files::sh_quote(&text.replace(' ', "%s")));
    run_shell(serial, &command).await.map(drop)
}

/// `adb -s <serial> shell <command>`; stdout and stderr joined.
pub async fn run_shell(serial: &str, command: &str) -> Result<String> {
    let adb = require_adb()?;
    let output = tokio_command(&adb).args(["-s", serial, "shell", command]).output().await?;
    let combined = combined_output(&output);
    if output.status.success() {
        Ok(combined)
    } else {
        Err(Error::Other(if combined.is_empty() {
            "the adb shell command exited with a non-zero status".into()
        } else {
            combined
        }))
    }
}

/// `adb -s <serial> reboot [mode]`; mode: "" | "recovery" | "bootloader".
pub async fn reboot(serial: &str, mode: &str) -> Result<String> {
    if mode.is_empty() { adb_checked(serial, &["reboot"]).await } else { adb_checked(serial, &["reboot", mode]).await }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_getprop_values() {
        let props = "[ro.product.model]: [Pixel 8 Pro]\n[ro.build.version.sdk]: [35]\n[ro.empty]: []\n";
        assert_eq!(get_prop(props, "ro.product.model").as_deref(), Some("Pixel 8 Pro"));
        assert_eq!(get_prop(props, "ro.build.version.sdk").as_deref(), Some("35"));
        assert_eq!(get_prop(props, "ro.empty"), None);
        assert_eq!(get_prop(props, "ro.missing"), None);
    }

    #[test]
    fn parses_battery_dump() {
        let dump = "\
Current Battery Service state:
  AC powered: false
  USB powered: true
  Wireless powered: false
  status: 2
  health: 2
  level: 87
  voltage: 4182
  temperature: 312
  technology: Li-ion
";
        let b = parse_battery(dump);
        assert_eq!(b.level, Some(87));
        assert_eq!(b.status.as_deref(), Some("Charging"));
        assert_eq!(b.temp_c, Some(31.2));
        assert_eq!(b.voltage_mv, Some(4182));
        assert_eq!(b.health.as_deref(), Some("Good"));
        assert_eq!(b.technology.as_deref(), Some("Li-ion"));
        assert_eq!(b.plugged.as_deref(), Some("USB"));
    }

    #[test]
    fn normalizes_microvolt_battery_and_reports_health_and_unplugged() {
        let dump = "\
  AC powered: false
  USB powered: false
  Wireless powered: false
  health: 3
  voltage: 3850000
";
        let b = parse_battery(dump);
        assert_eq!(b.voltage_mv, Some(3850));
        assert_eq!(b.health.as_deref(), Some("Overheat"));
        assert_eq!(b.plugged.as_deref(), Some("Battery"));
    }

    #[test]
    fn parses_screen_resolution() {
        assert_eq!(parse_resolution("1080x2400"), Some((1080, 2400)));
        assert_eq!(parse_resolution(" 1440x3120 "), Some((1440, 3120)));
        assert_eq!(parse_resolution("0x100"), None);
        assert_eq!(parse_resolution("bad"), None);
        assert_eq!(parse_wm_size("Physical size: 1080x2400\n"), Some((1080, 2400)));
        assert_eq!(parse_wm_size("Physical size: 1080x2400\nOverride size: 720x1600\n"), Some((720, 1600)));
    }
}
