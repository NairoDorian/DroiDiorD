//! Download a lane's build and unpack it into a staging folder, while the
//! running app keeps working.

use crate::{Asset, Error, Manifest, Result, Source, verify};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A verified build, unpacked and waiting for a restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staged {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

/// `<data>/updates`.
pub fn updates_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("updates")
}

/// `<updates>/<lane>/<commit9>`.
pub fn staging_dir(updates: &Path, manifest: &Manifest) -> PathBuf {
    updates.join(&manifest.lane).join(manifest.short_commit())
}

const MAX_SIGNATURE_BYTES: usize = 64 * 1024;
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

async fn get_with_404_retry(client: &reqwest::Client, url: &str) -> Result<Option<reqwest::Response>> {
    let mut delays = [2u64, 4].into_iter();
    loop {
        let response = tokio::time::timeout(REQUEST_TIMEOUT, client.get(url).send())
            .await
            .map_err(|_| Error::Http("timed out".into()))?
            .map_err(|e| Error::Http(e.to_string()))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            match delays.next() {
                Some(seconds) => {
                    tokio::time::sleep(std::time::Duration::from_secs(seconds)).await;
                    continue;
                }
                None => return Ok(None),
            }
        }
        return response.error_for_status().map(Some).map_err(|e| Error::Http(e.to_string()));
    }
}

/// Download `asset` and its signature. `progress(done, total)` is called about
/// every 256 KiB. Runs on a tokio runtime.
pub async fn download(
    source: &Source,
    manifest: &Manifest,
    asset: &Asset,
    mut progress: impl FnMut(u64, u64) + Send,
) -> Result<(Vec<u8>, Option<String>)> {
    let client = crate::http_for(source)?;
    let url = source.url(&manifest.lane, &asset.file);
    if !source.allows(&url) {
        return Err(Error::Http(format!("refusing a non-HTTPS URL: {url}")));
    }
    let mut response = get_with_404_retry(&client, &url)
        .await?
        .ok_or_else(|| Error::Http(format!("{} was not found on the server", asset.file)))?;
    let total = asset.size.max(1);
    let mut bytes = Vec::with_capacity((asset.size as usize).min(1024 * 1024));
    let mut reported = 0u64;
    while let Some(chunk) = tokio::time::timeout(REQUEST_TIMEOUT, response.chunk())
        .await
        .map_err(|_| Error::Http("download timed out".into()))?
        .map_err(|e| Error::Http(e.to_string()))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() as u64 > crate::MAX_ASSET_BYTES || bytes.len() as u64 > asset.size {
            return Err(Error::Untrusted("the download is larger than the manifest says".into()));
        }
        if bytes.len() as u64 - reported >= 256 * 1024 {
            reported = bytes.len() as u64;
            progress(reported, total);
        }
    }
    progress(bytes.len() as u64, total);

    let signature_url = source.url(&manifest.lane, &asset.signature);
    if !source.allows(&signature_url) {
        return Err(Error::Http(format!("refusing a non-HTTPS URL: {signature_url}")));
    }
    let signature = match get_with_404_retry(&client, &signature_url).await? {
        Some(response) => {
            let sig_bytes =
                tokio::time::timeout(REQUEST_TIMEOUT, crate::read_body_capped(response, MAX_SIGNATURE_BYTES))
                    .await
                    .map_err(|_| Error::Http("signature download timed out".into()))??;
            Some(String::from_utf8(sig_bytes).map_err(|e| Error::Untrusted(format!("invalid signature text: {e}")))?)
        }
        None => None,
    };
    Ok((bytes, signature))
}

/// Verify the download, then unpack it into the staging folder (replacing an
/// earlier attempt). Blocking.
pub fn stage(
    bytes: &[u8],
    signature: Option<&str>,
    manifest: &Manifest,
    expected_lane: &str,
    target: &str,
    updates: &Path,
) -> Result<Staged> {
    let asset = manifest.asset_for(target).ok_or_else(|| Error::Manifest(format!("no build for {target}")))?;
    verify::check_download(bytes, signature, asset, manifest, expected_lane, &verify::public_keys())?;

    let dir = staging_dir(updates, manifest);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    extract_zip(bytes, &dir)?;
    let staged = Staged { dir: dir.clone(), manifest: manifest.clone() };
    std::fs::write(dir.join("staged.json"), serde_json::to_vec_pretty(&staged).unwrap_or_default())?;
    Ok(staged)
}

/// The staged build left by an earlier session, if it is still complete.
pub fn find_staged(updates: &Path, lane: &str) -> Option<Staged> {
    let lane_dir = updates.join(lane);
    let mut newest: Option<Staged> = None;
    for entry in std::fs::read_dir(lane_dir).ok()?.flatten() {
        let dir = entry.path();
        if !dir.join(brand::exe_file()).is_file() {
            continue;
        }
        let Ok(json) = std::fs::read_to_string(dir.join("staged.json")) else { continue };
        let Ok(mut staged) = serde_json::from_str::<Staged>(&json) else { continue };
        // Always resolve against the entry's actual location (supports moved portable folders).
        staged.dir = dir;
        if staged.manifest.lane != lane {
            continue;
        }
        if newest.as_ref().is_none_or(|n| staged.manifest.time > n.manifest.time) {
            newest = Some(staged);
        }
    }
    newest
}

/// Unpack a release zip. Refuses entries that leave the folder and archives
/// that unpack to more than 1 GiB; skips symlinks.
pub fn extract_zip(bytes: &[u8], dest: &Path) -> Result<()> {
    use std::io::Read;
    const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| Error::Archive(e.to_string()))?;
    let mut unpacked = 0u64;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| Error::Archive(e.to_string()))?;
        if file.is_symlink() {
            continue;
        }
        let Some(relative) = file.enclosed_name() else {
            return Err(Error::Archive(format!("entry {i} leaves the folder")));
        };
        let out = dest.join(&relative);
        if file.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        #[cfg(unix)]
        let unix_mode = file.unix_mode();
        let remaining = MAX_UNPACKED.saturating_sub(unpacked);
        let mut target = std::fs::File::create(&out)?;
        let written = std::io::copy(&mut (&mut file).take(remaining.saturating_add(1)), &mut target)?;
        unpacked = unpacked.checked_add(written).ok_or_else(|| Error::Archive("unpacks to more than 1 GiB".into()))?;
        if unpacked > MAX_UNPACKED {
            let _ = std::fs::remove_file(&out);
            return Err(Error::Archive("unpacks to more than 1 GiB".into()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let is_exe = relative == Path::new(&brand::exe_file()) || unix_mode.is_some_and(|m| m & 0o111 != 0);
            if is_exe {
                let mut perms = std::fs::metadata(&out)?.permissions();
                perms.set_mode(0o755);
                let _ = std::fs::set_permissions(&out, perms);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buffer = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut buffer);
            for (name, data) in entries {
                zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(data).unwrap();
            }
            zip.finish().unwrap();
        }
        buffer.into_inner()
    }

    #[test]
    fn extracts_and_refuses_traversal() {
        let dir = std::env::temp_dir().join(format!("{}-stage-{}", brand::SLUG, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = brand::exe_file();
        extract_zip(&zip_with(&[(&exe, b"exe"), ("docs/README.md", b"hi")]), &dir).unwrap();
        assert_eq!(std::fs::read(dir.join(&exe)).unwrap(), b"exe");
        assert!(dir.join("docs").join("README.md").exists());
        assert!(extract_zip(&zip_with(&[("../evil.exe", b"x")]), &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
