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
            let mut backup_os = db_path.as_os_str().to_os_string();
            backup_os.push(format!(".corrupt.{stamp}"));
            let backup_path = std::path::PathBuf::from(&backup_os);
            tracing::warn!(path = %db_path.display(), backup = %backup_path.display(), "database is corrupt; moved aside");
            let _ = std::fs::rename(db_path, &backup_path);
            for suffix in ["-wal", "-shm"] {
                let sc = sidecar(db_path, suffix);
                if sc.exists() {
                    let mut sc_backup = backup_os.clone();
                    sc_backup.push(suffix);
                    let _ = std::fs::rename(&sc, sc_backup);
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
