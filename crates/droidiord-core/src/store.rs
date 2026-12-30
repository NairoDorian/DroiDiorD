//! Durable storage on SQLite: presets, device profiles, command history, the
//! desktop shell per device, and typed app settings.
//!
//! Tables 0001-0003 are OMEGUI's schema unchanged, which is what makes
//! [`Store::import_omegui`] a plain table copy.

use crate::db;
use crate::desktop::DesktopShell;
use crate::error::{Error, Result};
use crate::presets::{DeviceOverrides, DeviceProfile, Preset, classify, seed_presets};
use crate::scrcpy::ScrcpyConfig;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// One "most used" entry.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub command: String,
    pub used_count: u32,
    pub last_used: i64,
    pub config: Option<ScrcpyConfig>,
}

/// What [`Store::import_omegui`] copied.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub presets: usize,
    pub profiles: usize,
    pub history: usize,
    pub shells: usize,
}

pub struct Store {
    conn: Mutex<Connection>,
}

fn new_id() -> String {
    use rand::RngExt;
    let mut rng = rand::rng();
    let bytes: [u8; 16] = std::array::from_fn(|_| rng.random::<u8>());
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

impl Store {
    /// Open (creating and migrating) the database at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        db::repair::verify_or_repair_db(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let current = db::schema_version(&conn)?;
        let latest = db::latest_version();
        if current > latest {
            // Migrating down is impossible and writing would corrupt the newer schema.
            return Err(Error::Other(format!(
                "the database {} was written by a newer version of {} (schema {current}, this build knows {latest}); \
                 update the app. The file was not changed.",
                path.display(),
                brand::NAME
            )));
        }
        if current > 0 && current < latest {
            let copy = path.with_extension(format!("schema{current}.bak"));
            let _ = std::fs::remove_file(&copy);
            // VACUUM INTO writes a consistent copy that includes the WAL.
            conn.execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
            tracing::info!(from = current, to = latest, copy = %copy.display(), "database copied before migrating");
        }
        db::migrate(&mut conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// The app's database in the data directory.
    pub fn open_default() -> Result<Self> {
        Self::open(&crate::paths::database_path())
    }

    pub fn open_in_memory() -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        db::migrate(&mut conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> Result<MutexGuard<'_, Connection>> {
        self.conn.lock().map_err(|_| Error::other("database lock is poisoned"))
    }

    // ---- presets -------------------------------------------------------

    /// Write the starter presets when there are none. Returns how many.
    pub fn seed_if_empty(&self) -> Result<usize> {
        let count: i64 = self.conn()?.query_row("SELECT COUNT(*) FROM presets", [], |r| r.get(0))?;
        if count > 0 {
            return Ok(0);
        }
        let seeds = seed_presets();
        for preset in &seeds {
            self.insert_preset(preset)?;
        }
        Ok(seeds.len())
    }

    /// Default first, then by name.
    pub fn presets(&self) -> Result<Vec<Preset>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, name, config_json, tags, is_default FROM presets ORDER BY is_default DESC, name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?;
        let mut presets = Vec::new();
        for row in rows {
            let (id, name, config_json, tags, is_default) = row?;
            let config = serde_json::from_str(&config_json).unwrap_or_default();
            let tags = tags
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .collect();
            presets.push(Preset { id, name, config, tags, is_default: is_default != 0 });
        }
        Ok(presets)
    }

    pub fn preset(&self, id: &str) -> Result<Option<Preset>> {
        Ok(self.presets()?.into_iter().find(|p| p.id == id))
    }

    /// Insert or update a preset with its own id without triggering `ON DELETE SET NULL`
    /// on `device_profiles.default_preset_id`.
    pub fn insert_preset(&self, preset: &Preset) -> Result<()> {
        let id = if preset.id.trim().is_empty() { new_id() } else { preset.id.clone() };
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        if preset.is_default {
            tx.execute("UPDATE presets SET is_default = 0 WHERE id != ?1", params![id])?;
        }
        tx.execute(
            "INSERT INTO presets (id, name, config_json, tags, is_default) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
               name = excluded.name,
               config_json = excluded.config_json,
               tags = excluded.tags,
               is_default = excluded.is_default,
               updated_at = strftime('%s','now')",
            params![
                id,
                preset.name,
                serde_json::to_string(&preset.config)?,
                preset.tags.join(","),
                i64::from(preset.is_default)
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Save `config` as a new preset named `name`.
    pub fn save_preset_as(&self, name: &str, config: &ScrcpyConfig) -> Result<Preset> {
        let name = name.trim();
        let mut config = config.clone();
        config.serial = None;
        let preset = Preset {
            id: new_id(),
            name: if name.is_empty() { "Untitled".into() } else { name.to_string() },
            tags: classify(&config),
            config,
            is_default: false,
        };
        self.insert_preset(&preset)?;
        Ok(preset)
    }

    pub fn update_preset(&self, id: &str, config: &ScrcpyConfig) -> Result<()> {
        let mut config = config.clone();
        config.serial = None;
        self.conn()?.execute(
            "UPDATE presets SET config_json = ?1, tags = ?2, updated_at = strftime('%s','now') WHERE id = ?3",
            params![serde_json::to_string(&config)?, classify(&config).join(","), id],
        )?;
        Ok(())
    }

    pub fn rename_preset(&self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::other("A preset needs a name."));
        }
        self.conn()?.execute(
            "UPDATE presets SET name = ?1, updated_at = strftime('%s','now') WHERE id = ?2",
            params![name, id],
        )?;
        Ok(())
    }

    pub fn delete_preset(&self, id: &str) -> Result<()> {
        if id.starts_with("builtin-") {
            return Err(Error::other("Built-in starter presets cannot be deleted."));
        }
        self.conn()?.execute("DELETE FROM presets WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Make `id` the preset loaded at start (only one is).
    pub fn set_default_preset(&self, id: &str) -> Result<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute("UPDATE presets SET is_default = 0", [])?;
        let updated = tx.execute("UPDATE presets SET is_default = 1 WHERE id = ?1", params![id])?;
        if updated == 0 {
            return Err(Error::other("Preset not found."));
        }
        tx.commit()?;
        Ok(())
    }

    // ---- device profiles -------------------------------------------------

    pub fn profiles(&self) -> Result<HashMap<String, DeviceProfile>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT serial, alias, default_preset_id, auto_launch, config_overrides, last_seen FROM device_profiles",
        )?;
        let rows = stmt.query_map([], |row| {
            let overrides: Option<String> = row.get(4)?;
            Ok(DeviceProfile {
                serial: row.get(0)?,
                alias: row.get(1)?,
                default_preset_id: row.get(2)?,
                auto_launch: row.get::<_, i64>(3)? != 0,
                config_overrides: overrides.and_then(|json| serde_json::from_str::<DeviceOverrides>(&json).ok()),
                last_seen: row.get(5)?,
            })
        })?;
        let mut map = HashMap::new();
        for profile in rows {
            let profile = profile?;
            map.insert(profile.serial.clone(), profile);
        }
        Ok(map)
    }

    pub fn upsert_profile(&self, profile: &DeviceProfile) -> Result<()> {
        let overrides = profile
            .config_overrides
            .as_ref()
            .map(DeviceOverrides::cleaned)
            .filter(|o| !o.is_empty())
            .map(|o| serde_json::to_string(&o))
            .transpose()?;
        let alias = profile.alias.as_deref().map(str::trim).filter(|a| !a.is_empty());
        let conn = self.conn()?;
        // A default preset that no longer exists would break the foreign key.
        let preset_exists = match profile.default_preset_id.as_deref() {
            Some(id) => {
                conn.query_row("SELECT 1 FROM presets WHERE id = ?1", params![id], |_| Ok(())).optional()?.is_some()
            }
            None => false,
        };
        conn.execute(
            "INSERT INTO device_profiles (serial, alias, default_preset_id, auto_launch, config_overrides, last_seen)
             VALUES (?1, ?2, ?3, ?4, ?5, strftime('%s','now'))
             ON CONFLICT(serial) DO UPDATE SET
               alias = excluded.alias,
               default_preset_id = excluded.default_preset_id,
               auto_launch = excluded.auto_launch,
               config_overrides = excluded.config_overrides,
               last_seen = strftime('%s','now')",
            params![
                profile.serial,
                alias,
                profile.default_preset_id.as_deref().filter(|_| preset_exists),
                i64::from(profile.auto_launch),
                overrides
            ],
        )?;
        Ok(())
    }

    // ---- history ---------------------------------------------------------

    /// Most used first.
    pub fn history(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT command, used_count, last_used, config_json FROM command_history
             ORDER BY used_count DESC, last_used DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let config: Option<String> = row.get(3)?;
            Ok(HistoryEntry {
                command: row.get(0)?,
                used_count: row.get::<_, i64>(1)? as u32,
                last_used: row.get(2)?,
                config: config.and_then(|json| serde_json::from_str(&json).ok()),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Count one launch of `config`. The key is the command without the serial,
    /// so the same settings on two devices share one entry.
    pub fn record_launch(&self, config: &ScrcpyConfig) -> Result<()> {
        let mut config = config.clone();
        let serial = config.serial.take();
        let command = crate::session::preview_command_line(&config);
        self.conn()?.execute(
            "INSERT INTO command_history (command, serial, config_json, used_count, last_used)
             VALUES (?1, ?2, ?3, 1, strftime('%s','now'))
             ON CONFLICT(command) DO UPDATE SET
               used_count = used_count + 1,
               last_used = strftime('%s','now'),
               serial = excluded.serial,
               config_json = excluded.config_json",
            params![command, serial, serde_json::to_string(&config)?],
        )?;
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        self.conn()?.execute("DELETE FROM command_history", [])?;
        Ok(())
    }

    // ---- desktop shell -----------------------------------------------------

    /// The shell saved for `key` (a serial or [`crate::desktop::DEFAULT_SHELL`]).
    pub fn shell(&self, key: &str) -> Result<Option<DesktopShell>> {
        self.setting::<DesktopShell>(&format!("shell:{key}"))
    }

    /// The shell for `serial`, else the default one, else the built-in layout.
    pub fn shell_for(&self, serial: Option<&str>) -> DesktopShell {
        serial
            .and_then(|s| self.shell(s).ok().flatten())
            .or_else(|| self.shell(crate::desktop::DEFAULT_SHELL).ok().flatten())
            .unwrap_or_default()
    }

    /// Save the whole shell as JSON in settings, and mirror the columns
    /// OMEGUI's `dex_desktop_configs` table has.
    pub fn save_shell(&self, key: &str, shell: &DesktopShell) -> Result<()> {
        let ff = crate::dex::form_factor(&shell.default_form_factor);
        let setting_key = format!("shell:{key}");
        let shell_json = serde_json::to_string(shell)?;
        let grid_json = serde_json::to_string(&shell.grid_items)?;
        let pins_json = serde_json::to_string(&shell.pinned_packages)?;
        let widgets_json = serde_json::to_string(&shell.widgets)?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, strftime('%s','now'))
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![setting_key, shell_json],
        )?;
        tx.execute(
            "INSERT INTO dex_desktop_configs (
               serial, wallpaper_type, wallpaper_value, wallpaper_blur, wallpaper_dim,
               taskbar_pos, taskbar_autohide, icon_size, grid_items_json,
               pinned_pkgs_json, widgets_json, default_res, default_dpi, default_hwdec, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9, ?10, ?11, ?12, ?13, strftime('%s','now'))
             ON CONFLICT(serial) DO UPDATE SET
               wallpaper_type = excluded.wallpaper_type,
               wallpaper_value = excluded.wallpaper_value,
               wallpaper_blur = excluded.wallpaper_blur,
               wallpaper_dim = excluded.wallpaper_dim,
               taskbar_pos = excluded.taskbar_pos,
               icon_size = excluded.icon_size,
               grid_items_json = excluded.grid_items_json,
               pinned_pkgs_json = excluded.pinned_pkgs_json,
               widgets_json = excluded.widgets_json,
               default_res = excluded.default_res,
               default_dpi = excluded.default_dpi,
               default_hwdec = excluded.default_hwdec,
               updated_at = strftime('%s','now')",
            params![
                key,
                shell.wallpaper_type,
                shell.wallpaper_value,
                shell.wallpaper_blur,
                shell.wallpaper_dim,
                shell.taskbar_pos,
                shell.icon_size,
                grid_json,
                pins_json,
                widgets_json,
                format!("{}x{}", ff.width, ff.height),
                ff.dpi,
                shell.default_hwdec
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Count a desktop-mode launch (OMEGUI wrote a column that does not exist
    /// here, so its stats were never saved).
    pub fn record_app_launch(
        &self,
        serial: &str,
        package: &str,
        form_factor: &str,
        width: u32,
        height: u32,
        dpi: u32,
    ) -> Result<()> {
        self.conn()?.execute(
            "INSERT INTO dex_app_profiles (serial, package_name, form_factor, width, height, dpi, launch_count, last_launched)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, strftime('%s','now'))
             ON CONFLICT(serial, package_name) DO UPDATE SET
               form_factor = excluded.form_factor,
               width = excluded.width,
               height = excluded.height,
               dpi = excluded.dpi,
               launch_count = dex_app_profiles.launch_count + 1,
               last_launched = strftime('%s','now')",
            params![serial, package, form_factor, width, height, dpi],
        )?;
        Ok(())
    }

    /// The display size `package` last had on `serial` when opened with
    /// `form_factor`: `(width, height, dpi)`. A different form factor means the
    /// user picked a new shape, so its stored size does not apply.
    pub fn app_size(&self, serial: &str, package: &str, form_factor: &str) -> Result<Option<(u32, u32, u32)>> {
        Ok(self
            .conn()?
            .query_row(
                "SELECT width, height, dpi FROM dex_app_profiles
                 WHERE serial = ?1 AND package_name = ?2 AND form_factor = ?3",
                params![serial, package, form_factor],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?)
    }

    /// Remember the display size an app window was resized to (no launch counted).
    pub fn set_app_size(&self, serial: &str, package: &str, width: u32, height: u32) -> Result<()> {
        self.conn()?.execute(
            "UPDATE dex_app_profiles SET width = ?3, height = ?4 WHERE serial = ?1 AND package_name = ?2",
            params![serial, package, width, height],
        )?;
        Ok(())
    }

    /// Packages of `serial`, most launched first.
    pub fn frequent_apps(&self, serial: &str, limit: usize) -> Result<Vec<String>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT package_name FROM dex_app_profiles WHERE serial = ?1
             ORDER BY launch_count DESC, last_launched DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![serial, limit as i64], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // ---- settings --------------------------------------------------------

    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let raw: Option<String> = self
            .conn()?
            .query_row("SELECT value FROM app_settings WHERE key = ?1", params![key], |row| row.get(0))
            .optional()?;
        Ok(raw.and_then(|json| serde_json::from_str(&json).ok()))
    }

    pub fn setting_or<T: DeserializeOwned>(&self, key: &str, fallback: T) -> T {
        self.setting(key).ok().flatten().unwrap_or(fallback)
    }

    pub fn set_setting<T: Serialize + ?Sized>(&self, key: &str, value: &T) -> Result<()> {
        self.conn()?.execute(
            "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, strftime('%s','now'))
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    // ---- OMEGUI import -----------------------------------------------------

    /// Where OMEGUI (Tauri, identifier `earth.infuse.omegui`) kept its database.
    pub fn omegui_database_path() -> Option<PathBuf> {
        let dirs = directories::BaseDirs::new()?;
        let path = dirs.config_dir().join("earth.infuse.omegui").join("omegui.db");
        path.exists().then_some(path)
    }

    /// Copy presets, profiles, history and desktop layouts from an OMEGUI
    /// database. Rows that exist here already are kept.
    pub fn import_omegui(&self, path: &Path) -> Result<ImportReport> {
        if !path.is_file() {
            return Err(Error::Other(format!("database file not found: {}", path.display())));
        }
        let mut conn = self.conn()?;
        conn.execute("ATTACH DATABASE ?1 AS omegui", params![path.to_string_lossy()])?;
        let result = (|| -> Result<ImportReport> {
            let tx = conn.transaction()?;
            let presets = tx.execute(
                "INSERT OR IGNORE INTO presets (id, name, config_json, tags, is_default, created_at, updated_at)
                 SELECT id, name, config_json, tags, 0, created_at, updated_at FROM omegui.presets",
                [],
            )?;
            let profiles = tx.execute(
                "INSERT OR IGNORE INTO device_profiles (serial, alias, default_preset_id, auto_launch, last_seen, config_overrides)
                 SELECT serial, alias,
                        CASE WHEN default_preset_id IN (SELECT id FROM presets) THEN default_preset_id END,
                        auto_launch, last_seen, config_overrides FROM omegui.device_profiles",
                [],
            )?;
            let history = tx.execute(
                "INSERT OR IGNORE INTO command_history (command, serial, used_count, last_used, config_json)
                 SELECT command, serial, used_count, last_used, config_json FROM omegui.command_history",
                [],
            )?;
            let shells = tx.execute(
                "INSERT OR IGNORE INTO dex_desktop_configs (
                   serial, wallpaper_type, wallpaper_value, wallpaper_blur, wallpaper_dim,
                   taskbar_pos, taskbar_autohide, icon_size, grid_items_json,
                   pinned_pkgs_json, widgets_json, default_res, default_dpi, default_hwdec, updated_at
                 ) SELECT
                   serial, wallpaper_type, wallpaper_value, wallpaper_blur, wallpaper_dim,
                   taskbar_pos, taskbar_autohide, icon_size, grid_items_json,
                   pinned_pkgs_json, widgets_json, default_res, default_dpi, default_hwdec, updated_at
                 FROM omegui.dex_desktop_configs",
                [],
            )?;
            // Mirror imported desktop shells into `app_settings` (`shell:<serial>`) so `Store::shell()` reads them.
            let mut shell_rows = Vec::new();
            {
                let mut stmt = tx.prepare(
                    "SELECT serial, wallpaper_type, wallpaper_value, wallpaper_blur, wallpaper_dim,
                            taskbar_pos, icon_size, grid_items_json, pinned_pkgs_json, widgets_json, default_hwdec
                     FROM omegui.dex_desktop_configs",
                )?;
                let rows = stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<u32>>(3)?,
                        row.get::<_, Option<u32>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                        row.get::<_, Option<String>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, Option<String>>(9)?,
                        row.get::<_, Option<String>>(10)?,
                    ))
                })?;
                for row in rows {
                    shell_rows.push(row?);
                }
            }
            for (serial, wtype, wval, wblur, wdim, tpos, isize, grid, pins, widgets, hwdec) in shell_rows {
                let mut shell = DesktopShell::default();
                if let Some(v) = wtype {
                    shell.wallpaper_type = v;
                }
                if let Some(v) = wval {
                    shell.wallpaper_value = v;
                }
                if let Some(v) = wblur {
                    shell.wallpaper_blur = v;
                }
                if let Some(v) = wdim {
                    shell.wallpaper_dim = v;
                }
                if let Some(v) = tpos {
                    shell.taskbar_pos = v;
                }
                if let Some(v) = isize {
                    shell.icon_size = v;
                }
                if let Some(json) = grid
                    && let Ok(parsed) = serde_json::from_str(&json)
                {
                    shell.grid_items = parsed;
                }
                if let Some(json) = pins
                    && let Ok(parsed) = serde_json::from_str(&json)
                {
                    shell.pinned_packages = parsed;
                }
                if let Some(json) = widgets
                    && let Ok(parsed) = serde_json::from_str(&json)
                {
                    shell.widgets = parsed;
                }
                if let Some(v) = hwdec {
                    shell.default_hwdec = v;
                }
                tx.execute(
                    "INSERT OR IGNORE INTO app_settings (key, value, updated_at) VALUES (?1, ?2, strftime('%s','now'))",
                    params![format!("shell:{serial}"), serde_json::to_string(&shell)?],
                )?;
            }
            tx.commit()?;
            Ok(ImportReport { presets, profiles, history, shells })
        })();
        let _ = conn.execute("DETACH DATABASE omegui", []);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_reach_the_newest_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        assert_eq!(db::migrate(&mut conn).unwrap(), db::MIGRATIONS.last().unwrap().0);
        // Running again changes nothing.
        assert_eq!(db::migrate(&mut conn).unwrap(), db::MIGRATIONS.last().unwrap().0);
    }

    #[test]
    fn newer_schema_is_refused_and_older_is_copied_first() {
        let dir = std::env::temp_dir().join(format!("{}-schema-{}", brand::SLUG, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", db::latest_version() + 1).unwrap();
        }
        let err = Store::open(&path).err().expect("a newer schema must be refused").to_string();
        assert!(err.contains("newer version"), "{err}");
        {
            let mut conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", 0).unwrap();
            let tx = conn.transaction().unwrap();
            tx.execute_batch(db::MIGRATIONS[0].1).unwrap();
            tx.pragma_update(None, "user_version", 1).unwrap();
            tx.commit().unwrap();
        }
        Store::open(&path).unwrap();
        assert!(dir.join("t.schema1.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_crud() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.seed_if_empty().unwrap(), 4);
        assert_eq!(store.seed_if_empty().unwrap(), 0);
        let mut config = ScrcpyConfig::default();
        config.serial = Some("SERIAL".into());
        config.capture.record_format = Some("mkv".into());
        let saved = store.save_preset_as("  Streaming ", &config).unwrap();
        assert_eq!(saved.name, "Streaming");
        assert_eq!(saved.config.serial, None, "a preset is device-independent");
        assert!(saved.tags.iter().any(|t| t == "record"));

        store.rename_preset(&saved.id, "Stream 2").unwrap();
        store.set_default_preset(&saved.id).unwrap();
        let presets = store.presets().unwrap();
        assert_eq!(presets[0].name, "Stream 2", "the default preset sorts first");
        assert_eq!(presets.iter().filter(|p| p.is_default).count(), 1);

        assert!(store.delete_preset("builtin-balanced").is_err());
        store.delete_preset(&saved.id).unwrap();
        assert_eq!(store.presets().unwrap().len(), 4);
    }

    #[test]
    fn profiles_upsert_and_drop_dangling_presets() {
        let store = Store::open_in_memory().unwrap();
        let mut profile = DeviceProfile::new("R58M");
        profile.alias = Some(" Work ".into());
        profile.default_preset_id = Some("missing".into());
        profile.config_overrides = Some(DeviceOverrides { audio_codec: Some("aac".into()), ..Default::default() });
        store.upsert_profile(&profile).unwrap();
        let loaded = store.profiles().unwrap().remove("R58M").unwrap();
        assert_eq!(loaded.alias.as_deref(), Some("Work"));
        assert_eq!(loaded.default_preset_id, None);
        assert_eq!(loaded.config_overrides.unwrap().audio_codec.as_deref(), Some("aac"));
    }

    #[test]
    fn history_counts_by_command() {
        let store = Store::open_in_memory().unwrap();
        let mut config = ScrcpyConfig::default();
        config.video.max_size = Some(1080);
        config.serial = Some("A".into());
        store.record_launch(&config).unwrap();
        config.serial = Some("B".into());
        store.record_launch(&config).unwrap();
        let history = store.history(10).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].used_count, 2);
        assert_eq!(history[0].command, "scrcpy --max-size=1080");
    }

    #[test]
    fn shells_and_settings() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(store.shell_for(Some("X")), DesktopShell::default());
        let mut shell = DesktopShell::default();
        shell.wallpaper_value = "nord-frost".into();
        store.save_shell(crate::desktop::DEFAULT_SHELL, &shell).unwrap();
        assert_eq!(store.shell_for(Some("X")).wallpaper_value, "nord-frost");
        store.set_setting("theme", "dracula").unwrap();
        assert_eq!(store.setting::<String>("theme").unwrap().as_deref(), Some("dracula"));
        assert_eq!(store.setting_or("missing", 7u32), 7);
        store.record_app_launch("X", "a.b", "hd", 1920, 1080, 240).unwrap();
        store.record_app_launch("X", "a.b", "hd", 1920, 1080, 240).unwrap();
        assert_eq!(store.frequent_apps("X", 5).unwrap(), vec!["a.b".to_string()]);
        store.set_app_size("X", "a.b", 1000, 700).unwrap();
        assert_eq!(store.app_size("X", "a.b", "hd").unwrap(), Some((1000, 700, 240)));
        assert_eq!(store.app_size("X", "a.b", "desktop").unwrap(), None);
        assert_eq!(store.frequent_apps("X", 5).unwrap().len(), 1);
    }

    #[test]
    fn imports_an_omegui_database() {
        let dir = std::env::temp_dir().join(format!("droidiord-import-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old_path = dir.join("omegui.db");
        {
            let old = Store::open(&old_path).unwrap();
            old.seed_if_empty().unwrap();
            old.save_preset_as("From OMEGUI", &ScrcpyConfig::default()).unwrap();
            old.upsert_profile(&DeviceProfile::new("OLD1")).unwrap();
        }
        let store = Store::open_in_memory().unwrap();
        let report = store.import_omegui(&old_path).unwrap();
        assert_eq!(report.presets, 5);
        assert_eq!(report.profiles, 1);
        assert!(store.presets().unwrap().iter().any(|p| p.name == "From OMEGUI"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn insert_preset_preserves_profile_fk_and_rejects_missing_default() {
        let store = Store::open_in_memory().unwrap();
        let saved = store.save_preset_as("Keep Me", &ScrcpyConfig::default()).unwrap();
        let mut profile = DeviceProfile::new("FKDEV");
        profile.default_preset_id = Some(saved.id.clone());
        store.upsert_profile(&profile).unwrap();

        let mut updated = saved.clone();
        updated.name = "Renamed".into();
        updated.is_default = true;
        store.insert_preset(&updated).unwrap();

        let loaded = store.profiles().unwrap().remove("FKDEV").unwrap();
        assert_eq!(loaded.default_preset_id.as_deref(), Some(saved.id.as_str()));
        assert!(store.set_default_preset("does-not-exist").is_err());
    }

    #[test]
    fn import_omegui_mirrors_dex_desktop_configs_into_shell_settings() {
        let dir = std::env::temp_dir().join(format!("import-shell-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old_path = dir.join("omegui.db");
        {
            let old = Store::open(&old_path).unwrap();
            let mut shell = DesktopShell::default();
            shell.wallpaper_value = "nord-frost".into();
            shell.icon_size = "large".into();
            old.save_shell("DEX1", &shell).unwrap();
        }
        let store = Store::open_in_memory().unwrap();
        let report = store.import_omegui(&old_path).unwrap();
        assert_eq!(report.shells, 1);
        let imported = store.shell_for(Some("DEX1"));
        assert_eq!(imported.wallpaper_value, "nord-frost");
        assert_eq!(imported.icon_size, "large");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
