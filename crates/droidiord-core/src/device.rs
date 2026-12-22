//! Per-device tools over adb: screenshot, install, push, telemetry, clipboard, input.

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

/// Capture the screen as PNG bytes (`adb exec-out screencap -p`).
pub async fn capture_png(serial: &str) -> Result<Vec<u8>> {
    let adb = require_adb()?;
    let output = tokio_command(&adb).args(["-s", serial, "exec-out", "screencap", "-p"]).output().await?;

    if !output.status.success() || output.stdout.len() < 8 {
        return Err(Error::other("screencap failed: the device may be locked or offline"));
    }
    Ok(output.stdout)
}

/// Take a screenshot and save it to `Pictures/DroiDiorD/`. Returns the file path.
pub async fn take_screenshot(serial: &str) -> Result<PathBuf> {
    let png = capture_png(serial).await?;
    let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
    let path = crate::paths::pictures_dir().join(format!("screenshot_{timestamp}.png"));
    std::fs::write(&path, png)?;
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

/// `adb push <local> <remote>`; the remote defaults to `/sdcard/Download/`.
pub async fn push_file(serial: &str, local_path: &str, remote_path: Option<&str>) -> Result<String> {
    let dest = remote_path.filter(|p| !p.trim().is_empty()).unwrap_or("/sdcard/Download/");
    adb_checked(serial, &["push", local_path, dest]).await
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTelemetry {
    pub battery_level: Option<u32>,
    pub battery_status: Option<String>,
    pub battery_temp: Option<f32>,
    pub is_charging: Option<bool>,
    pub model: Option<String>,
    pub android_version: Option<String>,
    pub sdk_version: Option<u32>,
    pub screen_resolution: Option<String>,
    pub oneui_version: Option<String>,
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

pub(crate) fn parse_battery(dump: &str) -> (Option<u32>, Option<String>, Option<f32>) {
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
    let temp = field("temperature:").and_then(|v| v.parse::<f32>().ok()).map(|t| t / 10.0);
    (level, status, temp)
}

/// Battery, model, Android version and screen size, read over adb.
pub async fn get_telemetry(serial: &str) -> Result<DeviceTelemetry> {
    let adb = require_adb()?;

    let battery = adb_lossy(&adb, serial, &["shell", "dumpsys", "battery"]).await;
    let (battery_level, battery_status, battery_temp) = parse_battery(&battery);
    let is_charging = battery_status.as_deref().map(|s| s == "Charging" || s == "Full");

    let props = adb_lossy(&adb, serial, &["shell", "getprop"]).await;
    let size = adb_lossy(&adb, serial, &["shell", "wm", "size"]).await;
    let screen_resolution =
        size.lines().find_map(|l| l.trim().strip_prefix("Physical size:").map(|s| s.trim().to_string()));

    Ok(DeviceTelemetry {
        battery_level,
        battery_status,
        battery_temp,
        is_charging,
        model: get_prop(&props, "ro.product.model"),
        android_version: get_prop(&props, "ro.build.version.release"),
        sdk_version: get_prop(&props, "ro.build.version.sdk").and_then(|s| s.parse().ok()),
        screen_resolution,
        oneui_version: get_prop(&props, "ro.build.version.oneui"),
    })
}

/// Physical screen size in pixels (`wm size`), when the device reports it.
pub async fn screen_size(serial: &str) -> Result<Option<(u32, u32)>> {
    let adb = require_adb()?;
    let size = adb_lossy(&adb, serial, &["shell", "wm", "size"]).await;
    Ok(size
        .lines()
        .find_map(|l| l.trim().strip_prefix("Physical size:"))
        .and_then(|s| s.trim().split_once('x'))
        .and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?))))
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

/// Set the device clipboard. When the clipboard service refuses, the text is
/// typed into the focused field instead.
pub async fn set_clipboard(serial: &str, text: &str) -> Result<()> {
    let adb = require_adb()?;
    let output = tokio_command(&adb)
        .args(["-s", serial, "shell", "service", "call", "clipboard", "2", "i32", "1", "s16", text])
        .output()
        .await?;

    if combined_output(&output).contains("Exception") {
        let escaped = text.replace(' ', "%s").replace('\'', "\\'");
        let _ = tokio_command(&adb).args(["-s", serial, "shell", "input", "text", &escaped]).output().await;
    }
    Ok(())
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
    let escaped = text.replace(' ', "%s").replace('\'', "\\'");
    input(serial, "text", &[escaped]).await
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
        let dump = "Current Battery Service state:\n  level: 87\n  status: 2\n  temperature: 312\n";
        let (level, status, temp) = parse_battery(dump);
        assert_eq!(level, Some(87));
        assert_eq!(status.as_deref(), Some("Charging"));
        assert_eq!(temp, Some(31.2));
    }
}
