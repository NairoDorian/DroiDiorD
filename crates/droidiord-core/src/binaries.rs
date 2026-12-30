//! In-app scrcpy + adb installer and updater (the "auto install" of the tools
//! DroiDiorD drives).
//!
//! scrcpy 5.0+ publishes static builds for Windows (`.zip`), macOS and Linux
//! (`.tar.gz`) on GitHub Releases, each bundling a matching `adb`. The archive
//! must match the release's `SHA256SUMS.txt` (fails closed when absent),
//! then unpacks into the per-user data directory ([`crate::paths::managed_bin_dir`]),
//! which [`crate::scrcpy::resolve_binary`] searches second. Nothing is written
//! next to the executable, so an install under `Program Files` keeps working.
//!
//! The approach follows scrcpy-gui's installer (MIT).

use crate::error::{Error, Result};
use crate::process::tokio_command;
use crate::scrcpy::resolve_binary;
use crate::{Core, CoreEvent};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const GH_LATEST: &str = "https://api.github.com/repos/Genymobile/scrcpy/releases/latest";
/// Refuse archives above this size: the real ones are about 10 MB.
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsUpdate {
    pub current: Option<String>,
    pub latest: String,
    pub update_available: bool,
    pub asset_name: Option<String>,
    /// `false` when GitHub has no build for this OS and architecture.
    pub downloadable: bool,
    #[serde(default)]
    pub release_url: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

pub(crate) fn http() -> Result<reqwest::Client> {
    // GitHub requires a User-Agent.
    reqwest::Client::builder()
        .user_agent(brand::user_agent())
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| Error::Other(format!("http client: {e}")))
}

async fn fetch_latest() -> Result<GhRelease> {
    http()?
        .get(GH_LATEST)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| Error::Other(format!("GitHub request: {e}")))?
        .json::<GhRelease>()
        .await
        .map_err(|e| Error::Other(format!("GitHub reply: {e}")))
}

/// The release asset for this platform.
fn pick_asset(assets: &[GhAsset]) -> Option<&GhAsset> {
    let (tokens, extension): (&[&str], &str) = if cfg!(target_os = "windows") {
        if cfg!(target_arch = "aarch64") { (&["winarm64", "win-arm64"], ".zip") } else { (&["win64"], ".zip") }
    } else if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") { (&["macos-aarch64"], ".tar.gz") } else { (&["macos-x86_64"], ".tar.gz") }
    } else if cfg!(target_os = "linux") && cfg!(target_arch = "x86_64") {
        (&["linux-x86_64"], ".tar.gz")
    } else {
        return None;
    };
    assets.iter().find(|a| tokens.iter().any(|t| a.name.contains(t)) && a.name.ends_with(extension))
}

/// The installed scrcpy version (`"5.2"`), if any.
pub async fn local_version() -> Option<String> {
    let bin = resolve_binary("scrcpy", None)?;
    let out = tokio_command(&bin.display().to_string()).arg("--version").output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout).lines().next().and_then(|l| l.split_whitespace().nth(1)).map(|v| v.to_string())
}

/// Semver-aware check whether `latest` is strictly newer than `current`.
pub fn is_newer_version(current: Option<&str>, latest: &str) -> bool {
    let Some(cur) = current.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let latest_trimmed = latest.trim();
    match (crate::system::parse_version(cur), crate::system::parse_version(latest_trimmed)) {
        (Some(c), Some(l)) => l > c,
        _ => cur != latest_trimmed,
    }
}

/// Compare the installed scrcpy with the latest GitHub release.
pub async fn check_update() -> Result<ToolsUpdate> {
    let release = fetch_latest().await?;
    let latest = release.tag_name.trim_start_matches('v').to_string();
    let current = local_version().await;
    let asset = pick_asset(&release.assets);
    Ok(ToolsUpdate {
        update_available: is_newer_version(current.as_deref(), &latest),
        downloadable: asset.is_some(),
        asset_name: asset.map(|a| a.name.clone()),
        release_url: format!("https://github.com/Genymobile/scrcpy/releases/tag/{}", release.tag_name),
        current,
        latest,
    })
}

/// `<hex>  <name>` lines of a `SHA256SUMS.txt`, looked up by file name.
pub fn expected_sha256(sums: &str, file_name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        (name == file_name && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Download, verify and unpack the latest scrcpy (with its adb) into the
/// managed folder. Emits [`CoreEvent::BinaryDownload`] progress. Returns the
/// folder. Must run on the core runtime.
pub async fn install_latest(core: &Core) -> Result<PathBuf> {
    let emit = |stage: &str, percent: u8| {
        core.emit(CoreEvent::BinaryDownload { stage: stage.to_string(), percent });
    };

    emit("contacting GitHub", 2);
    let release = fetch_latest().await?;
    let asset = pick_asset(&release.assets).ok_or_else(|| {
        Error::other(
            "GitHub has no scrcpy build for this OS and architecture. Install it with your package \
             manager (brew install scrcpy / apt install scrcpy / pacman -S scrcpy).",
        )
    })?;
    if asset.size > MAX_ARCHIVE_BYTES {
        return Err(Error::Other(format!("{} is unexpectedly large ({} bytes)", asset.name, asset.size)));
    }

    let client = http()?;
    let expected = match release.assets.iter().find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt")) {
        Some(sums) => {
            let text = client
                .get(&sums.browser_download_url)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|e| Error::Other(format!("checksum list: {e}")))?
                .text()
                .await
                .map_err(|e| Error::Other(format!("checksum list: {e}")))?;
            expected_sha256(&text, &asset.name).ok_or_else(|| {
                Error::Other(format!("SHA256SUMS.txt does not list {}; nothing was installed", asset.name))
            })?
        }
        // Fail closed: an archive that cannot be checked is never installed.
        None => return Err(Error::other("the release has no SHA256SUMS.txt; nothing was installed")),
    };

    emit("downloading", 5);
    let mut response = client
        .get(&asset.browser_download_url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| Error::Other(format!("download: {e}")))?;
    let total = match response.content_length() {
        Some(len) if len > MAX_ARCHIVE_BYTES => {
            return Err(Error::Other(format!("{} is unexpectedly large ({len} bytes)", asset.name)));
        }
        Some(len) => len.max(1),
        None => asset.size.max(1),
    };
    let mut bytes: Vec<u8> = Vec::with_capacity((total as usize).min(16 * 1024 * 1024));
    let mut last_percent = 0u8;
    while let Some(chunk) = tokio::time::timeout(std::time::Duration::from_secs(30), response.chunk())
        .await
        .map_err(|_| Error::other("download timed out"))?
        .map_err(|e| Error::Other(format!("download: {e}")))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
            return Err(Error::other("download exceeded the size limit"));
        }
        let percent = (5 + (bytes.len() as u64 * 80 / total)).min(85) as u8;
        if percent != last_percent {
            last_percent = percent;
            emit("downloading", percent);
        }
    }

    emit("verifying", 87);
    let actual = sha256_hex(&bytes);
    if actual != expected {
        return Err(Error::Other(format!(
            "{} failed its checksum (expected {expected}, got {actual}); nothing was installed",
            asset.name
        )));
    }

    emit("extracting", 90);
    let dir = crate::paths::managed_bin_dir();
    let staging = dir.with_extension("staging");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let is_targz = asset.name.ends_with(".tar.gz");
    let staging_for_task = staging.clone();
    // Swap the new folder in only once it is complete. Only stop adb when replacing an
    // existing managed install (avoid killing a shared adb server on first-time setup).
    if let Err(e) = tokio::task::spawn_blocking(move || {
        if is_targz {
            extract_targz_flattened(&bytes, &staging_for_task)
        } else {
            extract_zip_flattened(&bytes, &staging_for_task)
        }
    })
    .await
    .map_err(|e| Error::Other(format!("extract task: {e}")))?
    {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }

    let previous = dir.with_extension("previous");
    let _ = std::fs::remove_dir_all(&previous);
    if dir.exists() {
        crate::adb::kill_server().await.ok();
        let mut last_err = None;
        for attempt in 0..8 {
            match std::fs::rename(&dir, &previous) {
                Ok(()) => {
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt + 1 < 8 {
                        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    }
                }
            }
        }
        if let Some(e) = last_err {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e.into());
        }
    }
    if let Err(e) = std::fs::rename(&staging, &dir) {
        let _ = std::fs::rename(&previous, &dir);
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&previous);
    make_executable(&dir);

    emit("ready", 100);
    Ok(dir)
}

#[cfg(unix)]
fn make_executable(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    for name in ["scrcpy", "adb"] {
        let path = dir.join(name);
        if let Ok(meta) = std::fs::metadata(&path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = std::fs::set_permissions(&path, perms);
        }
    }
}

#[cfg(not(unix))]
fn make_executable(_dir: &Path) {}

/// Relative path inside an archive with its single top folder dropped
/// (`scrcpy-win64-v5.0.1/adb.exe` → `adb.exe`). `None` for the top folder
/// itself and for any path that tries to leave the destination.
pub fn flattened_relative(raw: &str) -> Option<String> {
    let raw = raw.replace('\\', "/");
    let parts: Vec<&str> = raw.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if parts.contains(&"..") || parts.iter().any(|p| p.contains(':')) || parts.len() <= 1 {
        return None;
    }
    Some(parts[1..].join("/"))
}

const MAX_UNPACKED_BYTES: u64 = 512 * 1024 * 1024;

fn extract_zip_flattened(bytes: &[u8], dest: &Path) -> Result<()> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    let mut unpacked = 0u64;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        if file.is_symlink() {
            continue;
        }
        let raw = file.name()?.to_string();
        let Some(relative) = flattened_relative(&raw) else { continue };
        let out = dest.join(&relative);
        if file.is_dir() || raw.ends_with('/') {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let remaining = MAX_UNPACKED_BYTES.saturating_sub(unpacked);
            let mut outfile = std::fs::File::create(&out)?;
            let written = std::io::copy(&mut (&mut file).take(remaining.saturating_add(1)), &mut outfile)?;
            unpacked = unpacked.checked_add(written).ok_or_else(|| Error::other("archive exceeded the size limit"))?;
            if unpacked > MAX_UNPACKED_BYTES {
                return Err(Error::other("archive exceeded the size limit"));
            }
        }
    }
    Ok(())
}

fn extract_targz_flattened(bytes: &[u8], dest: &Path) -> Result<()> {
    use std::io::Read;
    let gz = flate2::read::GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = tar::Archive::new(gz);
    let mut unpacked = 0u64;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let entry_type = entry.header().entry_type();
        let raw = entry.path()?.to_string_lossy().into_owned();
        let Some(relative) = flattened_relative(&raw) else { continue };
        let out = dest.join(&relative);
        if entry_type.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else if entry_type.is_file() {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let remaining = MAX_UNPACKED_BYTES.saturating_sub(unpacked);
            let mut outfile = std::fs::File::create(&out)?;
            let written = std::io::copy(&mut (&mut entry).take(remaining.saturating_add(1)), &mut outfile)?;
            unpacked = unpacked.checked_add(written).ok_or_else(|| Error::other("archive exceeded the size limit"))?;
            if unpacked > MAX_UNPACKED_BYTES {
                return Err(Error::other("archive exceeded the size limit"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flattens_and_guards_paths() {
        assert_eq!(flattened_relative("scrcpy-win64-v5.0.1/adb.exe").as_deref(), Some("adb.exe"));
        assert_eq!(flattened_relative("scrcpy-win64-v5.0.1\\sub\\x.dll").as_deref(), Some("sub/x.dll"));
        assert_eq!(flattened_relative("scrcpy-win64-v5.0.1/"), None);
        assert_eq!(flattened_relative("top/../../evil.exe"), None);
        assert_eq!(flattened_relative("top/C:/evil.exe"), None);
    }

    #[test]
    fn finds_checksum_lines() {
        let sums = "aa  other.zip\n\
                    0123456789abcdef0123456789abcdef0123456789abcdef0123456789ABCDEF  scrcpy-win64-v5.0.1.zip\n";
        assert_eq!(
            expected_sha256(sums, "scrcpy-win64-v5.0.1.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(expected_sha256(sums, "missing.zip"), None);
    }

    #[test]
    fn hashes_bytes() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn compares_tool_versions_semantically() {
        assert!(is_newer_version(None, "5.2"));
        assert!(is_newer_version(Some("5.0.1"), "5.2"));
        assert!(!is_newer_version(Some("5.2"), "5.2.0"));
        assert!(!is_newer_version(Some("5.3"), "5.2"));
        assert!(is_newer_version(Some("0.13.2"), "0.14.0"));
        assert!(!is_newer_version(Some("0.14.0.433"), "0.14.0"));
    }
}
