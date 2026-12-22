//! Device capabilities from `scrcpy --list-*`, so the option dropdowns offer
//! only what the selected device supports (the escrcpy approach).

use crate::error::{Error, Result};
use crate::scrcpy::parse::{self, AppInfo, CameraInfo, CodecList};
use crate::scrcpy::resolve_binary;
use serde::{Deserialize, Serialize};

/// Run `scrcpy [-s serial] <list_flag>` and return stdout and stderr joined:
/// scrcpy prints these lists to stdout, but some versions log them to stderr.
async fn run_list(serial: &str, list_flag: &str) -> Result<String> {
    let bin = resolve_binary("scrcpy", None).ok_or(Error::BinaryNotFound)?;
    let mut cmd = crate::process::scrcpy_command(&bin.display().to_string());
    if !serial.is_empty() {
        cmd.args(["-s", serial]);
    }
    let output = cmd.arg(list_flag).output().await?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(text)
}

pub async fn list_encoders(serial: &str) -> Result<CodecList> {
    Ok(parse::parse_codec_list(&run_list(serial, "--list-encoders").await?))
}

pub async fn list_displays(serial: &str) -> Result<Vec<u32>> {
    Ok(parse::parse_display_ids(&run_list(serial, "--list-displays").await?))
}

pub async fn list_cameras(serial: &str) -> Result<Vec<CameraInfo>> {
    Ok(parse::parse_camera_list(&run_list(serial, "--list-cameras").await?))
}

pub async fn list_apps(serial: &str) -> Result<Vec<AppInfo>> {
    Ok(parse::parse_app_list(&run_list(serial, "--list-apps").await?))
}

/// Everything probed for one device. A probe that failed is `None`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCapabilities {
    pub encoders: Option<CodecList>,
    pub displays: Option<Vec<u32>>,
    pub cameras: Option<Vec<CameraInfo>>,
    pub apps: Option<Vec<AppInfo>>,
}

/// Run the four probes concurrently.
pub async fn detect_all(serial: &str) -> DeviceCapabilities {
    let (encoders, displays, cameras, apps) =
        tokio::join!(list_encoders(serial), list_displays(serial), list_cameras(serial), list_apps(serial));
    DeviceCapabilities { encoders: encoders.ok(), displays: displays.ok(), cameras: cameras.ok(), apps: apps.ok() }
}
