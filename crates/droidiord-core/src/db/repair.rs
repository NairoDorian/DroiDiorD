//! Database integrity check before opening.

use std::path::Path;

/// `true` when `db_path` is absent or starts with the SQLite header. A file
/// that is not a database is moved aside as `<name>.corrupt.<timestamp>` so a
/// fresh one can be created, and `false` is returned.
pub fn verify_or_repair_db(db_path: &Path) -> bool {
    if !db_path.exists() {
        return true;
    }
    match std::fs::read(db_path) {
        Ok(bytes) if bytes.is_empty() || (bytes.len() >= 16 && &bytes[0..16] == b"SQLite format 3\0") => true,
        Ok(_) => {
            let backup_name =
                format!("{}.corrupt.{}", db_path.to_string_lossy(), chrono::Utc::now().format("%Y%m%d_%H%M%S"));
            tracing::warn!(path = %db_path.display(), backup = backup_name, "database is corrupt; moved aside");
            let _ = std::fs::rename(db_path, &backup_name);
            false
        }
        Err(err) => {
            tracing::warn!(path = %db_path.display(), %err, "cannot read database");
            false
        }
    }
}
