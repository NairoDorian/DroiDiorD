//! Schema migrations, tracked with SQLite's `user_version`.

pub mod repair;

use rusqlite::Connection;

/// Ordered migrations. Never edit a released one: add the next file instead.
pub const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (2, include_str!("../../migrations/0002_history_config.sql")),
    (3, include_str!("../../migrations/0003_dex_shell.sql")),
    (4, include_str!("../../migrations/0004_droidiord.sql")),
];

/// The schema version this build migrates to.
pub fn latest_version() -> u32 {
    MIGRATIONS.last().map_or(0, |(number, _)| *number)
}

/// The schema version stored in the file (0 for a new database).
pub fn schema_version(conn: &Connection) -> rusqlite::Result<u32> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

/// Bring `conn` to the newest schema. Each migration runs in its own
/// transaction together with its `user_version` bump.
pub fn migrate(conn: &mut Connection) -> rusqlite::Result<u32> {
    let current: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let mut version = current;
    for (number, sql) in MIGRATIONS {
        if *number <= version {
            continue;
        }
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", number)?;
        tx.commit()?;
        version = *number;
    }
    Ok(version)
}
