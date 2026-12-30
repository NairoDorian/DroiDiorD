//! Database integrity check before opening.

use std::io::Read;
use std::path::{Path, PathBuf};

fn sidecar(db_path: &Path, suffix: &str) -> PathBuf {
    let mut s = db_path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

/// `true` when `db_path` is absent, empty, or starts with the SQLite header. A file
/// that is not a database (and any `-wal`/`-shm` sidecars) is moved aside as
/// `<name>.corrupt.<timestamp>` so a fresh one can be created, and `false` is returned.
pub fn verify_or_repair_db(db_path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(db_path) else {
        return !db_path.exists();
    };
    let mut header = [0u8; 16];
    let read = file.read(&mut header);
    drop(file);
    match read {
        Ok(0) => true,
        Ok(16) if &header == b"SQLite format 3\0" => true,
        Ok(_) => {
            let stamp = chrono::Utc::now().format("%Y%m%d_%H%M%S");
            let backup_name = format!("{}.corrupt.{stamp}", db_path.to_string_lossy());
            tracing::warn!(path = %db_path.display(), backup = backup_name, "database is corrupt; moved aside");
            let _ = std::fs::rename(db_path, &backup_name);
            for suffix in ["-wal", "-shm"] {
                let sc = sidecar(db_path, suffix);
                if sc.exists() {
                    let _ = std::fs::rename(&sc, format!("{backup_name}{suffix}"));
                }
            }
            false
        }
        Err(err) => {
            tracing::warn!(path = %db_path.display(), %err, "cannot read database");
            false
        }
    }
}
