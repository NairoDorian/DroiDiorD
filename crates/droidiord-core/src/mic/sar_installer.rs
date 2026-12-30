//! Pinned Synchronous Audio Router (`SAR`) Windows driver installer & maintainer check.
//!
//! One WHCP-signed MIT Rust kernel driver release (`v0.14.0`, Secure Boot compatible)
//! is pinned and packed beside Windows release builds at
//! `drivers/SynchronousAudioRouter-0.14.0.433-x64.msi`. End users never get separate
//! SAR update checks: the app installs the bundled copy (offline, SHA-256 verified)
//! and falls back to downloading the exact pinned MSI if running from a dev build
//! without `drivers/`. Maintainers track newer upstream releases via
//! `cargo xtask deps` and `.github/workflows/deps-check.yml`.

use crate::binaries::{expected_sha256, http, is_newer_version, sha256_hex};
use crate::error::{Error, Result};
use crate::mic::sar::sar_available;
use crate::{Core, CoreEvent};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const SAR_GH_LATEST: &str = "https://api.github.com/repos/eiz/SynchronousAudioRouter/releases/latest";
/// Refuse unexpectedly large MSI downloads: SAR v0.14.0 x64 is ~2.6 MB.
const MAX_SAR_MSI_BYTES: u64 = 64 * 1024 * 1024;

/// Single pinned SAR driver release bundled with this build.
pub const PINNED_SAR_VERSION: &str = "0.14.0";
pub const PINNED_SAR_TAG: &str = "v0.14.0";
pub const PINNED_SAR_MSI_NAME: &str = "SynchronousAudioRouter-0.14.0.433-x64.msi";
pub const PINNED_SAR_SHA256: &str = "cc3a22c972927ce7c0773118d79ef2e0369b700d12607aebc77959c552255de6";
pub const PINNED_SAR_MSI_URL: &str =
    "https://github.com/eiz/SynchronousAudioRouter/releases/download/v0.14.0/SynchronousAudioRouter-0.14.0.433-x64.msi";
pub const PINNED_SAR_RELEASE_URL: &str = "https://github.com/eiz/SynchronousAudioRouter/releases/tag/v0.14.0";
/// Folder name beside the executable where release builds pack the pinned MSI.
pub const BUNDLED_SAR_DIR_NAME: &str = "drivers";
/// Archive-relative path inside Windows release zips and `target/release/`.
pub const BUNDLED_SAR_REL_PATH: &str = "drivers/SynchronousAudioRouter-0.14.0.433-x64.msi";

/// Local, offline SAR status shown to end users (no network calls).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarInstallStatus {
    pub installed: bool,
    pub installed_version: Option<String>,
    pub bundled_version: String,
    pub bundled_msi_present: bool,
    pub release_url: String,
}

/// Maintainer-only view of the latest upstream GitHub release (`cargo xtask deps`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamSarRelease {
    pub pinned_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub update_available: bool,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub release_url: String,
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

/// Locates the bundled pinned SAR MSI inside an executable folder, if present.
pub fn bundled_sar_msi_in(exe_dir: &Path) -> Option<PathBuf> {
    let path = exe_dir.join(BUNDLED_SAR_DIR_NAME).join(PINNED_SAR_MSI_NAME);
    path.is_file().then_some(path)
}

/// Locates the bundled pinned SAR MSI beside the currently running executable.
pub fn bundled_sar_msi_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    bundled_sar_msi_in(dir)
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

/// Inspects local SAR driver installation and bundled MSI availability (zero network).
pub fn local_sar_status() -> SarInstallStatus {
    SarInstallStatus {
        installed: sar_available(),
        installed_version: detect_installed_sar_version(),
        bundled_version: PINNED_SAR_VERSION.to_string(),
        bundled_msi_present: bundled_sar_msi_path().is_some(),
        release_url: PINNED_SAR_RELEASE_URL.to_string(),
    }
}

fn verify_file_sha256(path: &Path, expected_hash: &str) -> bool {
    std::fs::read(path).ok().is_some_and(|bytes| sha256_hex(&bytes) == expected_hash)
}

/// Ensures the pinned SAR `.msi` exists inside `dest_dir` and matches [`PINNED_SAR_SHA256`].
/// Reuses a valid file already in `dest_dir` or the per-user SAR download cache before
/// falling back to downloading from [`PINNED_SAR_MSI_URL`].
pub async fn ensure_pinned_sar_msi(dest_dir: &Path, on_progress: impl Fn(&str, u8)) -> Result<PathBuf> {
    std::fs::create_dir_all(dest_dir)?;
    let dest = dest_dir.join(PINNED_SAR_MSI_NAME);
    let dest_check = dest.clone();
    if tokio::task::spawn_blocking(move || dest_check.is_file() && verify_file_sha256(&dest_check, PINNED_SAR_SHA256))
        .await
        .unwrap_or(false)
    {
        return Ok(dest);
    }

    let cached = crate::paths::sar_downloads_dir().join(PINNED_SAR_MSI_NAME);
    if cached != dest {
        let cached_check = cached.clone();
        let cached_ok = tokio::task::spawn_blocking(move || {
            cached_check.is_file() && verify_file_sha256(&cached_check, PINNED_SAR_SHA256)
        })
        .await
        .unwrap_or(false);
        if cached_ok {
            let src = cached.clone();
            let dst = dest.clone();
            tokio::task::spawn_blocking(move || std::fs::copy(&src, &dst))
                .await
                .map_err(|e| Error::Other(format!("SAR cache copy failed: {e}")))??;
            return Ok(dest);
        }
    }

    on_progress("downloading pinned driver", 8);
    let client = http()?;
    let mut response = client
        .get(PINNED_SAR_MSI_URL)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| Error::Other(format!("SAR download: {e}")))?;
    let total = match response.content_length() {
        Some(len) if len > MAX_SAR_MSI_BYTES => {
            return Err(Error::Other(format!("{PINNED_SAR_MSI_NAME} is unexpectedly large ({len} bytes)")));
        }
        Some(len) => len.max(1),
        None => 2_617_344,
    };
    let mut bytes = Vec::with_capacity((total as usize).min(4 * 1024 * 1024));
    let mut last_percent = 0u8;
    while let Some(chunk) = tokio::time::timeout(std::time::Duration::from_secs(30), response.chunk())
        .await
        .map_err(|_| Error::other("SAR download timed out"))?
        .map_err(|e| Error::Other(format!("SAR download: {e}")))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_SAR_MSI_BYTES {
            return Err(Error::other("SAR download exceeded the size limit"));
        }
        let percent = (8 + (bytes.len() as u64 * 72 / total)).min(80) as u8;
        if percent != last_percent {
            last_percent = percent;
            on_progress("downloading pinned driver", percent);
        }
    }

    on_progress("verifying", 84);
    let actual = sha256_hex(&bytes);
    if actual != PINNED_SAR_SHA256 {
        return Err(Error::Other(format!(
            "{PINNED_SAR_MSI_NAME} failed SHA-256 verification (expected {PINNED_SAR_SHA256}, got {actual}); nothing was installed"
        )));
    }

    let part = dest.with_extension("msi.part");
    std::fs::write(&part, &bytes)?;
    std::fs::rename(&part, &dest)?;
    Ok(dest)
}

/// Installs the pinned WHCP-signed SAR `.msi`. Uses the bundled copy beside the executable
/// when present (fully offline, SHA-256 verified); falls back to downloading the exact
/// pinned release into the per-user cache for dev builds without `drivers/`.
pub async fn install_pinned_sar(core: &Core) -> Result<SarInstallStatus> {
    #[cfg(not(windows))]
    {
        let _ = core;
        return Err(Error::other("Synchronous Audio Router driver installation is Windows-only."));
    }
    #[cfg(windows)]
    {
        let emit = |stage: &str, percent: u8| {
            core.emit(CoreEvent::SarInstall { stage: stage.to_string(), percent });
        };

        let msi_path = if let Some(bundled) = bundled_sar_msi_path() {
            emit("verifying bundled driver", 25);
            let check_path = bundled.clone();
            let valid = tokio::task::spawn_blocking(move || verify_file_sha256(&check_path, PINNED_SAR_SHA256))
                .await
                .unwrap_or(false);
            if !valid {
                return Err(Error::Other(format!(
                    "Bundled {PINNED_SAR_MSI_NAME} failed SHA-256 verification; nothing was installed"
                )));
            }
            bundled
        } else {
            ensure_pinned_sar_msi(&crate::paths::sar_downloads_dir(), emit).await?
        };

        // Release any active SAR control handle so reinstall/upgrade never contends with an open handle.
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
                let local = tokio::task::spawn_blocking(local_sar_status).await.unwrap_or_else(|_| SarInstallStatus {
                    installed: false,
                    installed_version: None,
                    bundled_version: PINNED_SAR_VERSION.to_string(),
                    bundled_msi_present: bundled_sar_msi_path().is_some(),
                    release_url: PINNED_SAR_RELEASE_URL.to_string(),
                });
                Ok(local)
            }
            Some(1602) => Err(Error::other("SAR installation was cancelled.")),
            other => Err(Error::other(format!("SAR installer exited with code {other:?}"))),
        }
    }
}

async fn fetch_latest_release() -> Result<GhRelease> {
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

/// Maintainer-only upstream check (`cargo xtask deps`): compares [`PINNED_SAR_VERSION`]
/// against the latest GitHub release of `eiz/SynchronousAudioRouter`. Never called from
/// the end-user UI.
pub async fn check_upstream_sar_release() -> Result<UpstreamSarRelease> {
    let release = fetch_latest_release().await?;
    let latest_version = release.tag_name.trim_start_matches('v').to_string();
    let assets: Vec<SarReleaseAsset> = release.assets.iter().map(SarReleaseAsset::from).collect();
    let asset = pick_sar_asset(&assets);
    let sha256 = match (
        asset,
        release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt") || a.name.eq_ignore_ascii_case("SHA256SUMS")),
    ) {
        (Some(msi), Some(sums)) => {
            if let Ok(client) = http()
                && let Ok(resp) = client.get(&sums.browser_download_url).send().await
                && let Ok(resp) = resp.error_for_status()
                && let Ok(text) = resp.text().await
            {
                expected_sha256(&text, &msi.name)
            } else {
                None
            }
        }
        _ => None,
    };
    let update_available = is_newer_version(Some(PINNED_SAR_VERSION), &latest_version);
    let release_url = if release.html_url.is_empty() { PINNED_SAR_RELEASE_URL.to_string() } else { release.html_url };
    Ok(UpstreamSarRelease {
        pinned_version: PINNED_SAR_VERSION.to_string(),
        latest_version,
        tag_name: release.tag_name,
        update_available,
        asset_name: asset.map(|a| a.name.clone()),
        download_url: asset.map(|a| a.browser_download_url.clone()),
        sha256,
        release_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_sar_sha256_is_valid_lowercase_hex() {
        assert_eq!(PINNED_SAR_SHA256.len(), 64);
        assert!(PINNED_SAR_SHA256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert_eq!(BUNDLED_SAR_REL_PATH, format!("{BUNDLED_SAR_DIR_NAME}/{PINNED_SAR_MSI_NAME}"));
    }

    #[test]
    fn finds_bundled_sar_msi_next_to_exe() {
        let dir = std::env::temp_dir().join(format!("{}-sar-bundle-test-{}", brand::SLUG, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(BUNDLED_SAR_DIR_NAME)).unwrap();
        assert!(bundled_sar_msi_in(&dir).is_none());
        let msi = dir.join(BUNDLED_SAR_REL_PATH);
        std::fs::write(&msi, b"msi-placeholder").unwrap();
        assert_eq!(bundled_sar_msi_in(&dir), Some(msi));
        let _ = std::fs::remove_dir_all(&dir);
    }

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
    fn local_sar_status_never_panics() {
        let status = local_sar_status();
        assert_eq!(status.bundled_version, PINNED_SAR_VERSION);
        assert_eq!(status.release_url, PINNED_SAR_RELEASE_URL);
    }
}
