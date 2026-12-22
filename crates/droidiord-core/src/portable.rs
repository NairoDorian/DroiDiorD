//! Portable mode: keep the database, logs and managed binaries in `./Data/`
//! beside the executable, so the whole app can live on a removable drive.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MARKER_FILE_NAME: &str = "portable";
const DATA_DIR_NAME: &str = "Data";

static PORTABLE_DATA_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

fn resolve_data_dir(exe_dir: &Path) -> Option<PathBuf> {
    if !exe_dir.join(MARKER_FILE_NAME).exists() && !exe_dir.join(DATA_DIR_NAME).exists() {
        return None;
    }

    let data_dir = exe_dir.join(DATA_DIR_NAME);
    match std::fs::create_dir_all(&data_dir) {
        Ok(()) => Some(data_dir),
        Err(err) => {
            eprintln!(
                "[portable] '{}' marker found but {} is not writable ({err}); falling back to OS directories.",
                MARKER_FILE_NAME,
                data_dir.display()
            );
            None
        }
    }
}

/// Detects portable mode once at process start.
pub fn init() {
    PORTABLE_DATA_DIR.get_or_init(|| {
        let exe_path = std::env::current_exe().ok()?;
        let exe_dir = exe_path.parent()?;
        resolve_data_dir(exe_dir)
    });
}

/// The portable data directory, when portable mode is active.
pub fn data_dir() -> Option<PathBuf> {
    PORTABLE_DATA_DIR.get().and_then(|opt| opt.clone())
}

pub fn is_portable() -> bool {
    data_dir().is_some()
}
