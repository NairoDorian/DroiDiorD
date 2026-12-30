//! Tool checks and diagnostics.

use crate::error::{Error, Result};
use crate::process::tokio_command;
use crate::scrcpy::{BinarySource, resolve_binary, resolve_binary_with_source};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub found: bool,
    pub version: Option<String>,
    /// Second line of `adb version` (e.g. `Version 37.0.1-15733141`), when present.
    #[serde(default)]
    pub detail: Option<String>,
    pub path: Option<String>,
    #[serde(default)]
    pub source: Option<BinarySource>,
}

async fn tool_info(name: &str, version_args: &[&str]) -> ToolInfo {
    let Some((path, source)) = resolve_binary_with_source(name, None) else {
        return ToolInfo::default();
    };
    let (version, detail) = tokio_command(&path.display().to_string())
        .args(version_args)
        .output()
        .await
        .ok()
        .map(|o| {
            let text = String::from_utf8_lossy(&o.stdout);
            let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
            let first = lines.next().map(str::to_string);
            let second = lines.next().filter(|l| l.starts_with("Version ")).map(str::to_string);
            (first, second)
        })
        .unwrap_or((None, None));
    ToolInfo { found: true, version, detail, path: Some(path.display().to_string()), source: Some(source) }
}

/// `scrcpy --version`, first line (`scrcpy 5.0.1 <https://…>`).
pub async fn check_scrcpy() -> ToolInfo {
    tool_info("scrcpy", &["--version"]).await
}

pub async fn check_adb() -> ToolInfo {
    tool_info("adb", &["version"]).await
}

/// scrcpy older than this lets a device overflow a buffer on the computer
/// through UHID_OUTPUT (CVE-2025-34449); the floor Droidsmith enforces.
pub const SECURITY_FLOOR: (u32, u32, u32) = (3, 3, 4);

/// The first `x.y[.z]` in `text` (`"scrcpy 5.0.1 <https://…>"` → `(5, 0, 1)`).
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    text.split_whitespace().find_map(|token| {
        let token = token.trim_start_matches('v');
        let mut parts = token.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts
            .next()
            .and_then(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok())
            .unwrap_or(0);
        Some((major, minor, patch))
    })
}

/// Whether a `scrcpy --version` line is below [`SECURITY_FLOOR`].
pub fn below_security_floor(version_line: &str) -> bool {
    parse_version(version_line).is_some_and(|v| v < SECURITY_FLOOR)
}

/// Platform-Tools reliability floor (36.0.2 fixes Samsung/legacy USB detection
/// and Windows push/pull truncation seen in 36.0.1; Droidsmith policy).
pub const PLATFORM_TOOLS_FLOOR: (u32, u32, u32) = (36, 0, 2);

/// Known-bad Platform-Tools versions (36.0.1 truncates push/pull on Windows).
pub const PLATFORM_TOOLS_BLOCKED: &[(u32, u32, u32)] = &[(36, 0, 1)];

/// Parses `"Version 37.0.1-15733141"` from `adb version` output into `(37, 0, 1)`.
pub fn parse_platform_tools_version(text: &str) -> Option<(u32, u32, u32)> {
    text.split_whitespace().find_map(|token| {
        let token = token.trim_start_matches('v').split('-').next()?;
        let mut parts = token.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts
            .next()
            .and_then(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok())
            .unwrap_or(0);
        Some((major, minor, patch))
    })
}

pub fn is_known_bad_platform_tools(text: &str) -> bool {
    parse_platform_tools_version(text).is_some_and(|v| PLATFORM_TOOLS_BLOCKED.contains(&v))
}

pub fn below_platform_tools_floor(text: &str) -> bool {
    parse_platform_tools_version(text).is_some_and(|v| v < PLATFORM_TOOLS_FLOOR)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DoctorLevel {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorCheck {
    pub level: DoctorLevel,
    pub title: String,
    pub hint: Option<String>,
}

fn doctor_check(level: DoctorLevel, title: impl Into<String>, hint: Option<&str>) -> DoctorCheck {
    DoctorCheck { level, title: title.into(), hint: hint.map(str::to_string) }
}

/// Pure evaluator for `--doctor` and the Diagnostics panel.
pub fn evaluate_doctor(
    scrcpy: &ToolInfo,
    adb: &ToolInfo,
    adb_port_open: bool,
    data_dir_writable: bool,
    portable: bool,
    devices: &[crate::adb::Device],
) -> Vec<DoctorCheck> {
    let mut out = Vec::new();
    match scrcpy {
        i if !i.found => out.push(doctor_check(
            DoctorLevel::Fail,
            "scrcpy not found",
            Some("Use Settings › scrcpy and adb › Install / update scrcpy + adb, or set a custom tool folder."),
        )),
        i => {
            let ver = i.version.as_deref().unwrap_or("version unknown");
            if i.version.as_deref().is_some_and(below_security_floor) {
                out.push(doctor_check(
                    DoctorLevel::Fail,
                    format!("{ver} is below the 3.3.4 security floor (CVE-2025-34449)"),
                    Some("Update scrcpy in Settings › scrcpy and adb."),
                ));
            } else {
                let short = ver.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
                out.push(doctor_check(DoctorLevel::Ok, format!("{short} ready"), i.path.as_deref()));
            }
        }
    }

    match adb {
        i if !i.found => out.push(doctor_check(
            DoctorLevel::Fail,
            "adb not found",
            Some("Install scrcpy + adb in Settings, or place platform-tools on PATH."),
        )),
        i => {
            let pt = i.detail.as_deref().unwrap_or("");
            if is_known_bad_platform_tools(pt) {
                out.push(doctor_check(
                    DoctorLevel::Fail,
                    format!("Platform Tools {pt} has a Windows push/pull truncation bug"),
                    Some("Update to Platform Tools 36.0.2 or newer (37.0.1 recommended)."),
                ));
            } else if below_platform_tools_floor(pt) {
                out.push(doctor_check(
                    DoctorLevel::Warn,
                    format!("Platform Tools {pt} is older than 36.0.2"),
                    Some("Updating improves Samsung/legacy USB detection and file transfer reliability."),
                ));
            } else if !pt.is_empty() {
                out.push(doctor_check(DoctorLevel::Ok, format!("adb ({pt}) ready"), i.path.as_deref()));
            } else {
                out.push(doctor_check(DoctorLevel::Ok, i.version.as_deref().unwrap_or("adb ready"), i.path.as_deref()));
            }
        }
    }

    if adb_port_open {
        out.push(doctor_check(DoctorLevel::Ok, "adb server listening on 127.0.0.1:5037", None));
    } else {
        out.push(doctor_check(
            DoctorLevel::Warn,
            "adb server is not listening on 127.0.0.1:5037 yet",
            Some("It starts automatically on the first adb command or device refresh."),
        ));
    }

    let mode = if portable { "portable mode" } else { "standard user data" };
    if data_dir_writable {
        out.push(doctor_check(DoctorLevel::Ok, format!("Data folder writable ({mode})"), None));
    } else {
        out.push(doctor_check(
            DoctorLevel::Fail,
            format!("Data folder is not writable ({mode})"),
            Some("Check permissions on the app data folder."),
        ));
    }

    if devices.is_empty() {
        out.push(doctor_check(
            DoctorLevel::Warn,
            "No Android device connected",
            Some("Plug in a phone with USB debugging enabled, start an AVD, or pair over Wi-Fi."),
        ));
    } else {
        let online = devices.iter().filter(|d| d.is_online()).count();
        if online > 0 {
            let noun = if online == 1 { "device" } else { "devices" };
            out.push(doctor_check(DoctorLevel::Ok, format!("{online} online {noun}"), None));
        }
        for d in devices.iter().filter(|d| !d.is_online()) {
            let (title, hint) = match d.state.as_str() {
                "unauthorized" => {
                    (format!("{} is unauthorized", d.serial), "Unlock the phone and tap Allow USB debugging.")
                }
                "offline" => (
                    format!("{} is offline", d.serial),
                    "Reconnect the USB cable or re-establish the Wi-Fi adb connection.",
                ),
                "no permissions" => (
                    format!("{} has no USB permissions", d.serial),
                    "On Linux, install android-udev-rules and replug the device.",
                ),
                other => (format!("{} is in state \"{other}\"", d.serial), "Check `adb devices` for details."),
            };
            out.push(doctor_check(DoctorLevel::Fail, title, Some(hint)));
        }
    }
    out
}

/// Runs read-only environment and device checks (never kills the shared adb server).
pub async fn run_doctor(devices: &[crate::adb::Device]) -> Vec<DoctorCheck> {
    let (scrcpy, adb, adb_port_open) = tokio::join!(check_scrcpy(), check_adb(), async {
        tokio::time::timeout(std::time::Duration::from_millis(400), tokio::net::TcpStream::connect("127.0.0.1:5037"))
            .await
            .is_ok_and(|r| r.is_ok())
    });
    let data_dir = crate::paths::data_dir();
    let probe = data_dir.join(".doctor-write-probe");
    let data_dir_writable = std::fs::create_dir_all(&data_dir).is_ok()
        && std::fs::OpenOptions::new().write(true).create_new(true).open(&probe).is_ok();
    if data_dir_writable {
        let _ = std::fs::remove_file(&probe);
    }
    #[allow(unused_mut)]
    let mut checks =
        evaluate_doctor(&scrcpy, &adb, adb_port_open, data_dir_writable, crate::portable::is_portable(), devices);
    #[cfg(windows)]
    {
        let (sar_ok, sar_ver) = tokio::task::spawn_blocking(|| {
            (crate::mic::sar::sar_available(), crate::mic::sar_installer::detect_installed_sar_version())
        })
        .await
        .unwrap_or((false, None));
        if sar_ok {
            let title = match sar_ver {
                Some(v) => format!("Synchronous Audio Router (SAR v{v}) virtual mic driver ready"),
                None => "Synchronous Audio Router (SAR) virtual mic driver ready".to_string(),
            };
            checks.push(doctor_check(DoctorLevel::Ok, title, None));
        } else {
            let hint = format!(
                "Install bundled SAR v{} from the Audio / Mic tab or Settings.",
                crate::mic::sar_installer::PINNED_SAR_VERSION
            );
            checks.push(doctor_check(
                DoctorLevel::Warn,
                "Synchronous Audio Router (SAR) driver not installed (optional for Windows virtual mic)",
                Some(&hint),
            ));
        }
    }
    checks
}

pub fn format_doctor_report(checks: &[DoctorCheck]) -> String {
    let mut s = String::new();
    for c in checks {
        let mark = match c.level {
            DoctorLevel::Ok => "[ok]",
            DoctorLevel::Warn => "[!!]",
            DoctorLevel::Fail => "[xx]",
        };
        s.push_str(&format!("{mark} {}\n", c.title));
        if let Some(h) = &c.hint {
            s.push_str(&format!("     -> {h}\n"));
        }
    }
    let fails = checks.iter().filter(|c| c.level == DoctorLevel::Fail).count();
    let warns = checks.iter().filter(|c| c.level == DoctorLevel::Warn).count();
    s.push_str(&match (fails, warns) {
        (0, 0) => "\nAll checks passed.\n".to_string(),
        (0, w) => format!("\nReady with {w} warning{}.\n", if w == 1 { "" } else { "s" }),
        (f, _) => format!("\n{f} problem{} found.\n", if f == 1 { "" } else { "s" }),
    });
    s
}

/// Scrubs personal paths, non-loopback IPv4 addresses, and explicit device
/// serials from diagnostics text before sharing in bug reports (pattern learned
/// from `Derrors/iphone-control` and `HyunSeob/iphone-cli`).
pub fn redact_diagnostics(text: &str, serials: &[String]) -> String {
    let mut out = text.to_string();
    // Explicit device serials first (longest first so substrings don't break longer IDs).
    let mut sorted: Vec<&str> = serials.iter().map(String::as_str).filter(|s| s.len() >= 4).collect();
    sorted.sort_by_key(|s| std::cmp::Reverse(s.len()));
    for serial in sorted {
        out = out.replace(serial, "<serial>");
    }
    out = redact_home_prefix(&out, "C:\\Users\\", '\\', "<user>");
    out = redact_home_prefix(&out, "C:/Users/", '/', "<user>");
    out = redact_home_prefix(&out, "/home/", '/', "<user>");
    out = redact_home_prefix(&out, "/Users/", '/', "<user>");
    redact_ipv4(&out)
}

fn redact_home_prefix(input: &str, prefix: &str, sep: char, replacement: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = prefix.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find(&needle) {
        let start = pos + rel;
        out.push_str(&input[pos..start + prefix.len()]);
        let name_start = start + prefix.len();
        let name_end = input[name_start..]
            .find(|c: char| c == sep || c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ',' | ';'))
            .map_or(input.len(), |i| name_start + i);
        if name_end > name_start {
            out.push_str(replacement);
        }
        pos = name_end;
    }
    out.push_str(&input[pos..]);
    out
}

fn redact_ipv4(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            let token = &input[start..i];
            let valid_ip = {
                let parts: Vec<&str> = token.split('.').collect();
                parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.parse::<u8>().is_ok())
            };
            if valid_ip && token != "127.0.0.1" {
                out.push_str("<ip>");
            } else {
                out.push_str(token);
            }
        } else {
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    pub os: String,
    pub arch: String,
    pub portable: bool,
    pub data_dir: String,
    pub scrcpy: ToolInfo,
    pub adb: ToolInfo,
}

pub async fn diagnostics() -> Diagnostics {
    let (scrcpy, adb) = tokio::join!(check_scrcpy(), check_adb());
    Diagnostics {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        portable: crate::portable::is_portable(),
        data_dir: crate::paths::data_dir().display().to_string(),
        scrcpy,
        adb,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Run `adb` or `scrcpy` from the diagnostics console. Only those two managed
/// tools: never an arbitrary executable.
pub async fn run_command(program: &str, args: &[String]) -> Result<CommandOutput> {
    let bin = match program {
        "adb" | "scrcpy" => resolve_binary(program, None),
        other => {
            return Err(Error::Other(format!("unsupported program '{other}': only adb and scrcpy are allowed")));
        }
    }
    .ok_or(Error::BinaryNotFound)?;

    let output = tokio_command(&bin.display().to_string()).args(args).output().await?;
    Ok(CommandOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_from_tool_output() {
        assert_eq!(parse_version("scrcpy 5.0.1 <https://github.com/Genymobile/scrcpy>"), Some((5, 0, 1)));
        assert_eq!(parse_version("v3.3"), Some((3, 3, 0)));
        assert_eq!(parse_version("Android Debug Bridge version 1.0.41"), Some((1, 0, 41)));
        assert_eq!(parse_version("no version here"), None);
    }

    #[test]
    fn the_security_floor_is_3_3_4() {
        assert!(below_security_floor("scrcpy 3.3.3"));
        assert!(!below_security_floor("scrcpy 3.3.4"));
        assert!(!below_security_floor("scrcpy 5.0.1"));
        assert!(!below_security_floor("garbage"));
    }

    #[test]
    fn enforces_platform_tools_policy() {
        assert_eq!(parse_platform_tools_version("Version 37.0.1-15733141"), Some((37, 0, 1)));
        assert_eq!(parse_platform_tools_version("Version 36.0.1-13811061"), Some((36, 0, 1)));
        assert!(is_known_bad_platform_tools("Version 36.0.1-13811061"));
        assert!(!is_known_bad_platform_tools("Version 36.0.2-14100000"));
        assert!(below_platform_tools_floor("Version 35.0.2-12147458"));
        assert!(!below_platform_tools_floor("Version 36.0.2-14100000"));
    }

    #[test]
    fn evaluates_doctor_for_clean_and_broken_states() {
        let scrcpy = ToolInfo {
            found: true,
            version: Some("scrcpy 5.0.1 <https://github.com/Genymobile/scrcpy>".into()),
            detail: None,
            path: Some("scrcpy.exe".into()),
            source: Some(BinarySource::Managed),
        };
        let adb = ToolInfo {
            found: true,
            version: Some("Android Debug Bridge version 1.0.41".into()),
            detail: Some("Version 37.0.1-15733141".into()),
            path: Some("adb.exe".into()),
            source: Some(BinarySource::Managed),
        };
        let online = crate::adb::Device {
            serial: "emulator-5554".into(),
            state: "device".into(),
            connection: "usb".into(),
            model: Some("Pixel 7".into()),
        };
        let ok = evaluate_doctor(&scrcpy, &adb, true, true, false, &[online]);
        assert!(ok.iter().all(|c| c.level == DoctorLevel::Ok));
        assert!(format_doctor_report(&ok).contains("All checks passed."));

        let bad_scrcpy = ToolInfo { version: Some("scrcpy 3.3.3".into()), ..scrcpy };
        let bad_adb = ToolInfo { detail: Some("Version 36.0.1-13811061".into()), ..adb };
        let unauth = crate::adb::Device {
            serial: "R58M".into(),
            state: "unauthorized".into(),
            connection: "usb".into(),
            model: None,
        };
        let bad = evaluate_doctor(&bad_scrcpy, &bad_adb, false, false, true, &[unauth]);
        assert_eq!(bad.iter().filter(|c| c.level == DoctorLevel::Fail).count(), 4);
        assert_eq!(bad.iter().filter(|c| c.level == DoctorLevel::Warn).count(), 1);
    }

    #[test]
    fn redacts_homes_ips_and_serials_while_keeping_loopback() {
        let raw = r#"path=C:\Users\Alice\AppData\Local\x unix=/home/bob/data adb=127.0.0.1:5037 wifi=192.168.1.44:5555 serial=R58M123456"#;
        let out = redact_diagnostics(raw, &["R58M123456".into()]);
        assert!(!out.contains("Alice"));
        assert!(!out.contains("bob"));
        assert!(!out.contains("192.168.1.44"));
        assert!(!out.contains("R58M123456"));
        assert!(out.contains("127.0.0.1:5037"));
        assert!(out.contains("C:\\Users\\<user>"));
        assert!(out.contains("/home/<user>"));
        assert!(out.contains("<ip>:5555"));
        assert!(out.contains("<serial>"));
    }
}
