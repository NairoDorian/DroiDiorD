//! Where DroiDiorD keeps its files.
//!
//! Portable mode (a `portable` marker file or a `Data` folder next to the
//! executable) keeps everything beside the executable. Otherwise the OS
//! per-user data directory is used, so the app works from a read-only install
//! location such as `Program Files`.

use std::path::{Path, PathBuf};

/// Folder name of the managed scrcpy + adb install, inside [`data_dir`].
pub const BIN_DIR_NAME: &str = "scrcpy-bin";

/// The settings database inside [`data_dir`]. Internal and fixed on purpose: it
/// does not follow the product name, so a rename never orphans the database.
pub const DATABASE_FILE: &str = "droidiord.db";

/// Per-user data directory (database, logs, managed binaries, staged updates).
pub fn data_dir() -> PathBuf {
    if let Some(dir) = crate::portable::data_dir() {
        return dir;
    }
    let named =
        |name: &str| directories::ProjectDirs::from("", "", name).map(|dirs| dirs.data_local_dir().to_path_buf());
    let Some(dir) = named(brand::NAME) else { return PathBuf::from(".") };
    if !dir.exists() {
        adopt_previous_data(&dir, brand::PREVIOUS_NAMES.iter().filter_map(|name| named(name)));
    }
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// After a product rename, move the newest previous data folder (database,
/// managed binaries, settings) to the new location so nothing is lost. The
/// database file name is fixed ([`DATABASE_FILE`]), so it is found as is.
fn adopt_previous_data(dir: &Path, previous: impl Iterator<Item = PathBuf>) {
    let Some(old) = previous.into_iter().find(|old| old.is_dir()) else { return };
    if let Some(parent) = dir.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::rename(&old, dir) {
        Ok(()) => tracing::info!(from = %old.display(), to = %dir.display(), "moved the data folder after a rename"),
        Err(e) => tracing::warn!(from = %old.display(), "could not move the previous data folder: {e}"),
    }
}

/// Where the in-app installer puts scrcpy and adb.
pub fn managed_bin_dir() -> PathBuf {
    data_dir().join(BIN_DIR_NAME)
}

/// Cached, SHA-256-verified Synchronous Audio Router (SAR) installer downloads.
pub fn sar_downloads_dir() -> PathBuf {
    let dir = data_dir().join("downloads").join("sar");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn database_path() -> PathBuf {
    data_dir().join(DATABASE_FILE)
}

/// Session logs (one file per run, see `init_logging`).
pub fn logs_dir() -> PathBuf {
    let dir = data_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// A per-device cache folder inside [`data_dir`] (`<data>/<kind>/<serial>`); not created here.
pub fn device_dir(kind: &str, serial: &str) -> PathBuf {
    // Wireless serials are `ip:port`; `:` is not allowed in Windows file names.
    // Also reject `.`, `..`, trailing dots, empty names, and Windows reserved device names.
    let raw: String =
        serial.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    let trimmed = raw.trim_matches(['.', ' ']);
    let safe = if trimmed.is_empty() {
        "device".to_string()
    } else {
        let stem = trimmed.split('.').next().unwrap_or(trimmed).to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        );
        if reserved { format!("_{trimmed}") } else { trimmed.to_string() }
    };
    data_dir().join(kind).join(safe)
}

pub fn crash_log_path() -> PathBuf {
    data_dir().join("crash.log")
}

fn user_dir(pick: impl Fn(&directories::UserDirs) -> Option<PathBuf>, fallback: &str) -> PathBuf {
    let base = directories::UserDirs::new();
    let dir = base
        .as_ref()
        .and_then(&pick)
        .or_else(|| base.as_ref().map(|dirs| dirs.home_dir().join(fallback)))
        .unwrap_or_else(|| PathBuf::from("."))
        .join(brand::NAME);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `Pictures/DroiDiorD`: screenshots.
pub fn pictures_dir() -> PathBuf {
    user_dir(|dirs| dirs.picture_dir().map(PathBuf::from), "Pictures")
}

/// `Downloads/<app name>`: files copied from the phone in the Files tab.
pub fn downloads_dir() -> PathBuf {
    user_dir(|dirs| dirs.download_dir().map(PathBuf::from), "Downloads")
}

/// `Videos/DroiDiorD`: recordings made with the Record quick toggle.
pub fn videos_dir() -> PathBuf {
    user_dir(|dirs| dirs.video_dir().map(PathBuf::from), "Videos")
}
