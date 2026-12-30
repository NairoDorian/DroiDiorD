//! Auto-download, SHA-256 verification, version detection, and MSI installation
//! for the official WHCP-signed Synchronous Audio Router (`SAR`) Windows driver.
//!
//! Zero GPL code is bundled: downloads strictly from upstream GitHub Releases
//! (`eiz/SynchronousAudioRouter`), fails closed if `SHA256SUMS.txt` is missing or
//! mismatched, stops any active `SarBridge` before upgrading, and invokes the
//! standard `msiexec.exe` installer (normal Windows UAC prompt).

use crate::binaries::{expected_sha256, http, is_newer_version, sha256_hex};
use crate::error::{Error, Result};
use crate::mic::sar::{SAR_RELEASE_URL, sar_available};
use crate::{Core, CoreEvent};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const SAR_GH_LATEST: &str = "https://api.github.com/repos/eiz/SynchronousAudioRouter/releases/latest";
/// Refuse unexpectedly large MSI downloads: SAR v0.14.0 x64 is ~2.6 MB.
const MAX_SAR_MSI_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarUpdate {
    pub installed: bool,
    pub installed_version: Option<String>,
    pub latest_version: String,
    pub update_available: bool,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub release_url: String,
    /// `true` for v0.14.0+ (WHCP-signed, Secure Boot compatible, MIT Rust kernel driver).
    pub whcp_signed: bool,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SarReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

impl From<&GhAsset> for SarReleaseAsset {
    fn from(a: &GhAsset) -> Self {
        Self { name: a.name.clone(), browser_download_url: a.browser_download_url.clone(), size: a.size }
    }
}

/// Picks the matching `.msi` asset for the current Windows architecture.
pub fn pick_sar_asset(assets: &[SarReleaseAsset]) -> Option<&SarReleaseAsset> {
    let msis: Vec<&SarReleaseAsset> = assets.iter().filter(|a| a.name.to_ascii_lowercase().ends_with(".msi")).collect();
    if cfg!(target_arch = "x86") {
        msis.iter()
            .copied()
            .find(|a| a.name.to_ascii_lowercase().contains("x86"))
            .or_else(|| (msis.len() == 1).then_some(msis[0]))
    } else {
        msis.iter()
            .copied()
            .find(|a| a.name.to_ascii_lowercase().contains("x64"))
            .or_else(|| (msis.len() == 1).then_some(msis[0]))
    }
}

#[cfg(windows)]
mod reg_imp {
    use crate::mic::com::to_wide;
    use std::ffi::c_void;
    use std::ptr;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: *mut c_void,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut *mut c_void,
        ) -> i32;
        fn RegEnumKeyExW(
            hkey: *mut c_void,
            dw_index: u32,
            lp_name: *mut u16,
            lpcch_name: *mut u32,
            lp_reserved: *mut u32,
            lp_class: *mut u16,
            lpcch_class: *mut u32,
            lpft_last_write_time: *mut c_void,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: *mut c_void,
            lp_value_name: *const u16,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: *mut c_void) -> i32;
    }

    const HKEY_LOCAL_MACHINE: *mut c_void = (-2_147_483_646isize) as *mut c_void;
    const KEY_READ: u32 = 0x20019;
    const ERROR_SUCCESS: i32 = 0;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;

    fn read_reg_string(key: *mut c_void, value_name: &str) -> Option<String> {
        let name_w = to_wide(value_name);
        let mut kind = 0u32;
        let mut bytes = 0u32;
        // SAFETY: Queries required buffer size for the string value.
        let rc =
            unsafe { RegQueryValueExW(key, name_w.as_ptr(), ptr::null_mut(), &mut kind, ptr::null_mut(), &mut bytes) };
        if rc != ERROR_SUCCESS || (kind != REG_SZ && kind != REG_EXPAND_SZ) || !(2..=16_384).contains(&bytes) {
            return None;
        }
        let units = (bytes as usize).div_ceil(2);
        let mut buf = vec![0u16; units];
        let mut out_bytes = (buf.len() * 2) as u32;
        // SAFETY: `buf` is 2-byte aligned and holds `out_bytes` bytes.
        let rc = unsafe {
            RegQueryValueExW(key, name_w.as_ptr(), ptr::null_mut(), &mut kind, buf.as_mut_ptr().cast(), &mut out_bytes)
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..len]).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    fn scan_uninstall_root(root_path: &str) -> Option<String> {
        let root_w = to_wide(root_path);
        let mut root_key: *mut c_void = ptr::null_mut();
        // SAFETY: Read-only open of standard Windows Uninstall registry key.
        if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, root_w.as_ptr(), 0, KEY_READ, &mut root_key) } != ERROR_SUCCESS {
            return None;
        }
        let mut name_buf = [0u16; 256];
        let mut found = None;
        for index in 0..4096u32 {
            let mut name_len = name_buf.len() as u32;
            // SAFETY: Valid open key handle and bounded output buffer.
            let rc = unsafe {
                RegEnumKeyExW(
                    root_key,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            if rc != ERROR_SUCCESS {
                break;
            }
            let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let full_sub = format!("{root_path}\\{sub_name}");
            let sub_w = to_wide(&full_sub);
            let mut sub_key: *mut c_void = ptr::null_mut();
            if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub_w.as_ptr(), 0, KEY_READ, &mut sub_key) } != ERROR_SUCCESS
            {
                continue;
            }
            let display = read_reg_string(sub_key, "DisplayName");
            if display.as_deref().is_some_and(|d| d.to_ascii_lowercase().starts_with("synchronous audio router")) {
                found = read_reg_string(sub_key, "DisplayVersion");
                unsafe {
                    RegCloseKey(sub_key);
                }
                if found.is_some() {
                    break;
                }
                continue;
            }
            unsafe {
                RegCloseKey(sub_key);
            }
        }
        unsafe {
            RegCloseKey(root_key);
        }
        found
    }

    /// Reads the installed Synchronous Audio Router version from the Windows Uninstall registry.
    pub fn detect_installed_sar_version() -> Option<String> {
        scan_uninstall_root("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall")
            .or_else(|| scan_uninstall_root("SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"))
    }
}

#[cfg(not(windows))]
mod reg_imp {
    pub fn detect_installed_sar_version() -> Option<String> {
        None
    }
}

pub use reg_imp::detect_installed_sar_version;

async fn fetch_latest() -> Result<GhRelease> {
    http()?
        .get(SAR_GH_LATEST)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| Error::Other(format!("SAR GitHub request: {e}")))?
        .json::<GhRelease>()
        .await
        .map_err(|e| Error::Other(format!("SAR GitHub reply: {e}")))
}

/// Checks installed SAR driver status and compares against the latest upstream GitHub release.
pub async fn check_sar_update() -> Result<SarUpdate> {
    let release = fetch_latest().await?;
    let latest_version = release.tag_name.trim_start_matches('v').to_string();
    let (installed, installed_version) =
        tokio::task::spawn_blocking(|| (sar_available(), detect_installed_sar_version()))
            .await
            .map_err(|e| Error::Other(format!("SAR probe task failed: {e}")))?;
    let assets: Vec<SarReleaseAsset> = release.assets.iter().map(SarReleaseAsset::from).collect();
    let asset = pick_sar_asset(&assets);
    let update_available = !installed || is_newer_version(installed_version.as_deref(), &latest_version);
    let whcp_signed = crate::system::parse_version(&latest_version).is_some_and(|v| v >= (0, 14, 0));
    let release_url = if release.html_url.is_empty() { SAR_RELEASE_URL.to_string() } else { release.html_url };
    Ok(SarUpdate {
        installed,
        installed_version,
        latest_version,
        update_available,
        asset_name: asset.map(|a| a.name.clone()),
        download_url: asset.map(|a| a.browser_download_url.clone()),
        release_url,
        whcp_signed,
    })
}

fn verify_cached_msi(path: &PathBuf, expected_hash: &str) -> bool {
    std::fs::read(path).ok().is_some_and(|bytes| sha256_hex(&bytes) == expected_hash)
}

/// Downloads the latest official WHCP-signed SAR `.msi`, verifies `SHA256SUMS.txt`
/// (fail closed), stops any active `SarBridge`, and launches `msiexec.exe` with the
/// standard Windows UAC prompt (`REQUIREADMINUSER=Any`).
pub async fn download_and_install_sar(core: &Core) -> Result<SarUpdate> {
    #[cfg(not(windows))]
    {
        let _ = core;
        return Err(Error::other("Synchronous Audio Router driver installation is Windows-only."));
    }
    #[cfg(windows)]
    {
        let emit = |stage: &str, percent: u8| {
            core.emit(CoreEvent::SarDownload { stage: stage.to_string(), percent });
        };

        emit("contacting GitHub", 2);
        let release = fetch_latest().await?;
        let assets: Vec<SarReleaseAsset> = release.assets.iter().map(SarReleaseAsset::from).collect();
        let asset = pick_sar_asset(&assets)
            .ok_or_else(|| Error::other("No matching Windows MSI installer found in the latest SAR release."))?;
        if asset.size > MAX_SAR_MSI_BYTES {
            return Err(Error::Other(format!("{} is unexpectedly large ({} bytes)", asset.name, asset.size)));
        }

        let client = http()?;
        let expected = match release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt") || a.name.eq_ignore_ascii_case("SHA256SUMS"))
        {
            Some(sums) => {
                let text = client
                    .get(&sums.browser_download_url)
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status)
                    .map_err(|e| Error::Other(format!("SAR checksum list: {e}")))?
                    .text()
                    .await
                    .map_err(|e| Error::Other(format!("SAR checksum list: {e}")))?;
                expected_sha256(&text, &asset.name).ok_or_else(|| {
                    Error::Other(format!("SHA256SUMS.txt does not list {}; nothing was installed", asset.name))
                })?
            }
            None => return Err(Error::other("SAR release has no SHA256SUMS.txt; nothing was installed")),
        };

        let dest_dir = crate::paths::sar_downloads_dir();
        let msi_path = dest_dir.join(&asset.name);
        let expected_c = expected.clone();
        let msi_c = msi_path.clone();
        let cached = tokio::task::spawn_blocking(move || msi_c.is_file() && verify_cached_msi(&msi_c, &expected_c))
            .await
            .unwrap_or(false);

        if !cached {
            emit("downloading", 8);
            let mut response = client
                .get(&asset.browser_download_url)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|e| Error::Other(format!("SAR download: {e}")))?;
            let total = match response.content_length() {
                Some(len) if len > MAX_SAR_MSI_BYTES => {
                    return Err(Error::Other(format!("{} is unexpectedly large ({len} bytes)", asset.name)));
                }
                Some(len) => len.max(1),
                None => asset.size.max(1),
            };
            let mut bytes = Vec::with_capacity((total as usize).min(4 * 1024 * 1024));
            let mut last_percent = 0u8;
            while let Some(chunk) = response.chunk().await.map_err(|e| Error::Other(format!("SAR download: {e}")))? {
                bytes.extend_from_slice(&chunk);
                if bytes.len() as u64 > MAX_SAR_MSI_BYTES {
                    return Err(Error::other("SAR download exceeded the size limit"));
                }
                let percent = (8 + (bytes.len() as u64 * 72 / total)).min(80) as u8;
                if percent != last_percent {
                    last_percent = percent;
                    emit("downloading", percent);
                }
            }

            emit("verifying", 84);
            let actual = sha256_hex(&bytes);
            if actual != expected {
                return Err(Error::Other(format!(
                    "{} failed SHA-256 verification (expected {expected}, got {actual}); nothing was installed",
                    asset.name
                )));
            }

            let part = msi_path.with_extension("msi.part");
            std::fs::write(&part, &bytes)?;
            std::fs::rename(&part, &msi_path)?;
        }

        // Release any active SAR control handle so upgrades never contend with an open driver handle.
        emit("closing active virtual mic", 88);
        let core_stop = core.clone();
        let _ = core.spawn_blocking(move || crate::mic::stop_virtual_mic(&core_stop)).await;

        emit("launching installer", 92);
        // Intentionally do NOT set CREATE_NO_WINDOW: msiexec displays the signed installer wizard + UAC prompt.
        let status = tokio::process::Command::new("msiexec")
            .arg("/i")
            .arg(&msi_path)
            .arg("REQUIREADMINUSER=Any")
            .status()
            .await
            .map_err(|e| Error::other(format!("could not launch msiexec: {e}")))?;

        match status.code() {
            Some(0) | Some(3010) => {
                emit("ready", 100);
                let latest_version = release.tag_name.trim_start_matches('v').to_string();
                let (installed, installed_version) =
                    tokio::task::spawn_blocking(|| (sar_available(), detect_installed_sar_version()))
                        .await
                        .unwrap_or((false, None));
                let update_available = !installed || is_newer_version(installed_version.as_deref(), &latest_version);
                let whcp_signed = crate::system::parse_version(&latest_version).is_some_and(|v| v >= (0, 14, 0));
                let release_url =
                    if release.html_url.is_empty() { SAR_RELEASE_URL.to_string() } else { release.html_url };
                Ok(SarUpdate {
                    installed,
                    installed_version,
                    latest_version,
                    update_available,
                    asset_name: Some(asset.name.clone()),
                    download_url: Some(asset.browser_download_url.clone()),
                    release_url,
                    whcp_signed,
                })
            }
            Some(1602) => Err(Error::other("SAR installation was cancelled.")),
            other => Err(Error::other(format!("SAR installer exited with code {other:?}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_matching_sar_msi_asset() {
        let assets = vec![
            SarReleaseAsset {
                name: "SHA256SUMS.txt".into(),
                browser_download_url: "https://example/sums".into(),
                size: 109,
            },
            SarReleaseAsset {
                name: "SynchronousAudioRouter-0.14.0.433-x64.msi".into(),
                browser_download_url: "https://example/x64.msi".into(),
                size: 2_617_344,
            },
            SarReleaseAsset {
                name: "SynchronousAudioRouter_x86.msi".into(),
                browser_download_url: "https://example/x86.msi".into(),
                size: 1_519_616,
            },
        ];
        let picked = pick_sar_asset(&assets).unwrap();
        if cfg!(target_arch = "x86") {
            assert!(picked.name.contains("x86"));
        } else {
            assert!(picked.name.contains("x64"));
        }
    }

    #[test]
    fn compares_sar_versions_accurately() {
        assert!(is_newer_version(Some("0.13.2"), "0.14.0"));
        assert!(!is_newer_version(Some("0.14.0.433"), "0.14.0"));
        assert!(is_newer_version(Some("0.14.0.433"), "0.14.1"));
        assert!(is_newer_version(None, "0.14.0"));
    }

    #[test]
    fn registry_version_probe_never_panics() {
        let _ = detect_installed_sar_version();
    }
}
