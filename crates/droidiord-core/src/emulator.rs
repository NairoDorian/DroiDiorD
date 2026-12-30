//! Android Virtual Devices (AVDs) of an Android SDK already on this PC: list them, start one
//! without a window (the app shows it through its own mirror engine) and shut one down.
//! Nothing here downloads or installs the SDK.

use crate::adb;
use crate::error::{Error, Result};
use crate::process::tokio_command;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// SDK folders to look in: `ANDROID_HOME`, `ANDROID_SDK_ROOT`, then Android Studio's default.
fn sdk_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> =
        ["ANDROID_HOME", "ANDROID_SDK_ROOT"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join("Android").join("Sdk"));
    }
    #[cfg(not(windows))]
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(if cfg!(target_os = "macos") { "Library/Android/sdk" } else { "Android/Sdk" }));
    }
    roots
}

/// The SDK's `emulator` program, if an SDK with the emulator package is on this PC.
pub fn emulator_bin() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "emulator.exe" } else { "emulator" };
    sdk_roots()
        .into_iter()
        .map(|root| root.join("emulator").join(exe))
        .find(|path| path.is_file())
        .or_else(|| crate::scrcpy::resolve_binary("emulator", None))
}

fn is_valid_avd_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// AVD names from `emulator -list-avds`, which can also print log lines (those hold spaces or `|`).
fn parse_avds(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|line| is_valid_avd_name(line)).map(String::from).collect()
}

/// Every AVD the SDK knows, running or not. Empty without an SDK.
pub async fn list_avds() -> Vec<String> {
    let Some(bin) = emulator_bin() else { return Vec::new() };
    match tokio_command(&bin.to_string_lossy()).arg("-list-avds").output().await {
        Ok(output) => parse_avds(&String::from_utf8_lossy(&output.stdout)),
        Err(e) => {
            tracing::warn!("emulator -list-avds: {e}");
            Vec::new()
        }
    }
}

/// The AVD an SDK emulator runs (`adb emu avd name`, answered by its console even while booting).
pub async fn avd_name(serial: &str) -> Option<String> {
    if !serial.starts_with("emulator-") {
        return None;
    }
    let output = tokio_command(&adb::adb_bin()).args(["-s", serial, "emu", "avd", "name"]).output().await.ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .map(str::trim)
        .next()
        .filter(|name| !name.is_empty() && *name != "OK" && !name.starts_with("KO:") && !name.starts_with("error:"))
        .map(String::from)
}

/// The last line the emulator wrote, for an error message.
fn last_line(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("no output").to_string()
}

/// Start `avd` without a window; adb lists it as `emulator-<port>` within seconds and it turns
/// "device" once booted. It is tied to the app like a mirror, so closing the app stops it (a hard
/// stop); [`shut_down`] stops it cleanly and saves its quick-boot state.
pub async fn start(avd: &str) -> Result<()> {
    if !is_valid_avd_name(avd) {
        return Err(Error::Other(format!("Invalid AVD name: {avd:?}")));
    }
    let bin = emulator_bin().ok_or_else(|| Error::other("No Android SDK emulator was found on this PC."))?;
    let log_path = crate::paths::logs_dir().join(format!("emulator-{avd}.log"));
    let log = std::fs::File::create(&log_path)?;
    let mut child = tokio_command(&bin.to_string_lossy())
        .args(["-avd", avd, "-no-window", "-no-audio", "-no-boot-anim"])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    crate::session::tie_child(&child);
    // A broken AVD or a missing hypervisor ends within seconds: report it with the emulator's words.
    match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
        Ok(status) => Err(Error::Other(format!(
            "The emulator stopped ({}): {} (full log: {})",
            status.map(|s| s.to_string()).unwrap_or_else(|e| e.to_string()),
            last_line(&log_path),
            log_path.display()
        ))),
        Err(_) => Ok(()),
    }
}

/// Stop the emulator behind `serial` cleanly (`adb emu kill`).
pub async fn shut_down(serial: &str) -> Result<()> {
    let output = tokio_command(&adb::adb_bin())
        .args(["-s", serial, "emu", "kill"])
        .output()
        .await
        .map_err(|_| Error::AdbNotFound)?;
    if output.status.success() { Ok(()) } else { Err(Error::Other(adb::combined_output(&output))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avd_list_skips_log_lines() {
        let text = "INFO    | Storing crashdata in: C:\\tmp\r\nPixel_8_API_35\r\ndroid.test-35\r\n\r\n";
        assert_eq!(parse_avds(text), ["Pixel_8_API_35", "droid.test-35"]);
    }
}
