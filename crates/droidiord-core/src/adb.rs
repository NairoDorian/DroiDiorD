//! Thin async wrapper around the `adb` CLI.

use crate::error::{Error, Result};
use crate::process::tokio_command;
use crate::{Core, CoreEvent};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub serial: String,
    /// "device" | "offline" | "unauthorized" | "emulator"
    pub state: String,
    /// "usb" | "tcpip"
    pub connection: String,
    pub model: Option<String>,
}

impl Device {
    /// Ready to mirror and to receive adb commands.
    pub fn is_online(&self) -> bool {
        self.state == "device"
    }

    pub fn is_wireless(&self) -> bool {
        self.connection == "tcpip"
    }

    /// An emulator or WSA running on this PC (SDK emulator serial or a loopback address).
    pub fn is_on_this_pc(&self) -> bool {
        ["emulator-", "127.0.0.1:", "localhost:"].iter().any(|prefix| self.serial.starts_with(prefix))
    }
}

/// Resolve the adb binary, falling back to `adb` on `PATH`.
pub fn adb_bin() -> String {
    crate::scrcpy::resolve_binary("adb", None).map(|p| p.display().to_string()).unwrap_or_else(|| "adb".to_string())
}

/// The resolved adb binary, or [`Error::AdbNotFound`].
pub fn require_adb() -> Result<String> {
    crate::scrcpy::resolve_binary("adb", None).map(|p| p.display().to_string()).ok_or(Error::AdbNotFound)
}

/// stdout and stderr of a finished command, joined and trimmed.
pub fn combined_output(output: &std::process::Output) -> String {
    let out = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if err.is_empty() {
        out
    } else if out.is_empty() {
        err
    } else {
        format!("{out}\n{err}")
    }
}

/// Parse `adb devices -l` stdout text into structured [`Device`] entries.
pub fn parse_devices_output(text: &str) -> Vec<Device> {
    let mut devices = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("List of devices") || line.starts_with("* daemon") {
            continue;
        }
        let mut parts = line.split_whitespace();
        let serial = match parts.next() {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => continue,
        };
        let state = match parts.next() {
            Some("no") if parts.next() == Some("permissions") => "no permissions".to_string(),
            Some(s @ ("device" | "offline" | "unauthorized" | "emulator" | "recovery" | "sideload" | "bootloader")) => {
                s.to_string()
            }
            Some(_) => continue,
            None => continue,
        };
        let is_wireless =
            serial.contains(':') || serial.contains("._adb-tls-connect._tcp") || serial.contains("._adb._tcp");
        let connection = if is_wireless { "tcpip" } else { "usb" }.to_string();
        let model = line.split_whitespace().find_map(|t| t.strip_prefix("model:")).map(|m| m.replace('_', " "));

        devices.push(Device { serial, state, connection, model });
    }
    devices
}

/// `adb devices -l`, parsed.
pub async fn list_devices() -> Result<Vec<Device>> {
    let output = tokio_command(&adb_bin()).args(["devices", "-l"]).output().await.map_err(|_| Error::AdbNotFound)?;

    let text = String::from_utf8_lossy(&output.stdout);
    Ok(parse_devices_output(&text))
}

/// Formats `host:port`, bracketing raw IPv6 literals.
pub fn format_host_port(host: &str, port: u16) -> String {
    let host = host.trim();
    if host.contains(':') && !host.starts_with('[') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// `adb connect <ip>:<port>` for wireless debugging.
pub async fn connect(ip: &str, port: u16) -> Result<String> {
    let address = format_host_port(ip, port);
    let output =
        tokio_command(&adb_bin()).args(["connect", &address]).output().await.map_err(|_| Error::AdbNotFound)?;

    let combined = combined_output(&output);
    let lower = combined.to_lowercase();
    if (lower.contains("connected to") || lower.contains("already connected"))
        && !lower.contains("cannot connect")
        && !lower.contains("failed to connect")
        && !lower.contains("unable to connect")
    {
        Ok(combined)
    } else {
        Err(Error::Other(if combined.is_empty() {
            format!("Failed to connect to {address}: connection timed out or refused")
        } else {
            combined
        }))
    }
}

/// `adb pair <address> <code>` for Android 11+ wireless debugging.
pub async fn pair(address: &str, code: &str) -> Result<String> {
    let output =
        tokio_command(&adb_bin()).args(["pair", address, code]).output().await.map_err(|_| Error::AdbNotFound)?;

    let combined = combined_output(&output);
    if combined.to_lowercase().contains("successfully paired") {
        Ok(combined)
    } else {
        Err(Error::Other(if combined.is_empty() {
            format!("Pairing with {address} failed: incorrect code or pairing expired")
        } else {
            combined
        }))
    }
}

/// `adb -s <serial> tcpip <port>`: switch a USB device to TCP/IP mode.
pub async fn enable_tcpip(serial: &str, port: u16) -> Result<String> {
    let output = tokio_command(&adb_bin())
        .args(["-s", serial, "tcpip", &port.to_string()])
        .output()
        .await
        .map_err(|_| Error::AdbNotFound)?;

    let combined = combined_output(&output);
    if output.status.success() && combined.to_lowercase().contains("restarting in tcp mode") {
        Ok(combined)
    } else {
        Err(Error::Other(if combined.is_empty() {
            format!("Failed to switch {serial} to TCP/IP mode")
        } else {
            combined
        }))
    }
}

/// The device's WLAN IP address, if it has one.
pub async fn get_device_wlan_ip(serial: &str) -> Result<Option<String>> {
    let output = tokio_command(&adb_bin())
        .args(["-s", serial, "shell", "ip", "route"])
        .output()
        .await
        .map_err(|_| Error::AdbNotFound)?;

    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let has_wlan = line.split_whitespace().any(|tok| tok.starts_with("wlan") || tok.starts_with("swlan"));
        if has_wlan
            && let Some(src_part) = line.split("src ").nth(1)
            && let Some(ip) = src_part.split_whitespace().next()
        {
            return Ok(Some(ip.to_string()));
        }
    }

    // Fallback for old Android versions.
    let output = tokio_command(&adb_bin())
        .args(["-s", serial, "shell", "getprop", "dhcp.wlan0.ipaddress"])
        .output()
        .await
        .map_err(|_| Error::AdbNotFound)?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok((!text.is_empty()).then_some(text))
}

/// One step "go wireless": read the WLAN IP, switch to TCP/IP, connect.
/// Returns the new `ip:port` serial.
pub async fn usb_to_wireless(serial: &str, port: u16) -> Result<String> {
    let ip = get_device_wlan_ip(serial).await?.ok_or_else(|| {
        Error::other("The device has no Wi-Fi address. Connect it to the same network as this computer.")
    })?;
    enable_tcpip(serial, port).await?;
    // adbd restarts in TCP mode; give it a moment before connecting.
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    connect(&ip, port).await?;
    Ok(format_host_port(&ip, port))
}

/// `adb disconnect <address>`.
pub async fn disconnect(address: &str) -> Result<String> {
    let output =
        tokio_command(&adb_bin()).args(["disconnect", address]).output().await.map_err(|_| Error::AdbNotFound)?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

async fn has_package(adb: &str, serial: &str, package: &str) -> bool {
    if crate::apps::validate_package(package).is_err() {
        return false;
    }
    let mut cmd = tokio_command(adb);
    if !serial.is_empty() {
        cmd.args(["-s", serial]);
    }
    let command = format!("pm path {}", crate::files::sh_quote(package));
    cmd.args(["shell", &command]);
    match cmd.output().await {
        Ok(out) => String::from_utf8_lossy(&out.stdout).contains("package:"),
        Err(_) => false,
    }
}

/// The package to open for "Desktop mode": a vendor desktop launcher when the
/// device has one, else the active home launcher.
pub async fn default_launcher(serial: &str) -> Result<Option<String>> {
    let adb = adb_bin();

    // Samsung DeX, then Motorola Ready For.
    for vendor in ["com.sec.android.app.desktoplauncher", "com.motorola.mobiledesktop"] {
        if has_package(&adb, serial, vendor).await {
            return Ok(Some(vendor.to_string()));
        }
    }

    let mut cmd = tokio_command(&adb);
    if !serial.is_empty() {
        cmd.args(["-s", serial]);
    }
    cmd.args([
        "shell",
        "cmd",
        "package",
        "resolve-activity",
        "--brief",
        "-a",
        "android.intent.action.MAIN",
        "-c",
        "android.intent.category.HOME",
    ]);
    let output = cmd.output().await.map_err(|_| Error::AdbNotFound)?;
    let text = String::from_utf8_lossy(&output.stdout);
    let package = text
        .lines()
        .rev()
        .find(|l| l.contains('/'))
        .and_then(|l| l.trim().split('/').next())
        .filter(|p| !p.is_empty())
        .map(|p| p.to_string());

    Ok(package.or_else(|| Some("com.android.launcher3".to_string())))
}

/// Kill the adb server.
pub async fn kill_server() -> Result<()> {
    let _ = tokio_command(&adb_bin()).arg("kill-server").output().await;
    Ok(())
}

/// Run `adb track-devices` forever and emit [`CoreEvent::DevicesUpdated`] on
/// every change, so the UI never polls.
///
/// The adb protocol prefixes every device-list frame with a 4-byte ASCII hex
/// length. The frame itself lacks the `-l` metadata (model), so each frame
/// only triggers a full `adb devices -l`.
pub fn spawn_device_tracker(core: Core) {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;

    let weak = core.downgrade();
    core.spawn(async move {
        let mut backoff_ms: u64 = 1000;
        loop {
            if weak.is_shutting_down() {
                break;
            }
            let Some(bin_path) = crate::scrcpy::resolve_binary("adb", None) else {
                // Not installed yet: report "no devices" and look again shortly.
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                continue;
            };
            let bin = bin_path.display().to_string();

            let mut cmd = tokio_command(&bin);
            cmd.arg("track-devices").stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);

            let Ok(mut child) = cmd.spawn() else {
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms * 2).min(5000);
                continue;
            };
            backoff_ms = 1000;

            let mut receiver_closed = false;
            if let Some(mut stdout) = child.stdout.take() {
                let mut len_buf = [0u8; 4];
                while stdout.read_exact(&mut len_buf).await.is_ok() {
                    if weak.is_shutting_down() {
                        break;
                    }
                    let Ok(hex_str) = std::str::from_utf8(&len_buf) else { break };
                    let Ok(frame_len) = usize::from_str_radix(hex_str, 16) else { break };
                    if frame_len > 65536 {
                        break;
                    }
                    if frame_len > 0 {
                        let mut payload = vec![0u8; frame_len];
                        if stdout.read_exact(&mut payload).await.is_err() {
                            break;
                        }
                    }
                    if let Ok(devices) = list_devices().await
                        && !weak.emit(CoreEvent::DevicesUpdated(devices))
                    {
                        receiver_closed = true;
                        break;
                    }
                }
            }

            let _ = child.kill().await;
            if receiver_closed || weak.is_shutting_down() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adb_devices_list_accurately() {
        let sample = "\
* daemon not running; starting now at tcp:5037
* daemon started successfully
List of devices attached
R5CW123456A            device usb:1-2 product:dm3qxxx model:SM_S918B device:dm3q transport_id:1
192.168.1.42:5555      device product:husky model:Pixel_8_Pro device:husky transport_id:2
emulator-5554          unauthorized transport_id:3
";
        let list = parse_devices_output(sample);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].serial, "R5CW123456A");
        assert_eq!(list[0].state, "device");
        assert_eq!(list[0].connection, "usb");
        assert_eq!(list[0].model.as_deref(), Some("SM S918B"));
        assert!(list[0].is_online());

        assert_eq!(list[1].serial, "192.168.1.42:5555");
        assert_eq!(list[1].connection, "tcpip");
        assert_eq!(list[1].model.as_deref(), Some("Pixel 8 Pro"));
        assert!(list[1].is_wireless());
        assert!(!list[1].is_on_this_pc());

        assert_eq!(list[2].serial, "emulator-5554");
        assert_eq!(list[2].state, "unauthorized");
        assert!(!list[2].is_online());
        assert!(list[2].is_on_this_pc());
    }
}
