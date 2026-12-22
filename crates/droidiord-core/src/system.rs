//! Tool checks and diagnostics.

use crate::error::{Error, Result};
use crate::process::tokio_command;
use crate::scrcpy::resolve_binary;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub found: bool,
    pub version: Option<String>,
    pub path: Option<String>,
}

async fn tool_info(name: &str, version_args: &[&str]) -> ToolInfo {
    let Some(path) = resolve_binary(name, None) else {
        return ToolInfo::default();
    };
    let version = tokio_command(&path.display().to_string())
        .args(version_args)
        .output()
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").trim().to_string())
        .filter(|v| !v.is_empty());
    ToolInfo { found: true, version, path: Some(path.display().to_string()) }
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
}
