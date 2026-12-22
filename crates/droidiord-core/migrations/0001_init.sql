-- OMEGUI initial schema (run by tauri-plugin-sql on first `Database.load`).
-- Fixes the #1 weakness of the reference GUIs: durable, migration-aware storage
-- instead of localStorage (scrcpy-gui) / SharedPreferences-no-migration
-- (flutter-scrcpygui). See docs/architecture/01-STACK-DECISION.md ADR-005.

-- Named session presets (escrcpy "named presets" + Englezos "favorites").
CREATE TABLE IF NOT EXISTS presets (
  id          TEXT PRIMARY KEY,            -- uuid (or builtin-* for seeds)
  name        TEXT NOT NULL,
  config_json TEXT NOT NULL,               -- serialized ScrcpyConfig
  tags        TEXT,                        -- comma-separated, auto-classified (flutter)
  is_default  INTEGER NOT NULL DEFAULT 0,  -- 0/1; the preset loaded on startup
  created_at  INTEGER NOT NULL DEFAULT (strftime('%s','now')),
  updated_at  INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);

-- Per-device settings (escrcpy per-device scope + flutter auto-launch).
CREATE TABLE IF NOT EXISTS device_profiles (
  serial            TEXT PRIMARY KEY,
  alias             TEXT,                  -- editable nickname
  default_preset_id TEXT REFERENCES presets(id) ON DELETE SET NULL,
  auto_launch       INTEGER NOT NULL DEFAULT 0,  -- start scrcpy on connect
  last_seen         INTEGER
);

-- Command history + most-used ranking (Scrcpy-GUI-Englezos).
CREATE TABLE IF NOT EXISTS command_history (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  command    TEXT NOT NULL,
  serial     TEXT,
  used_count INTEGER NOT NULL DEFAULT 1,
  last_used  INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);

CREATE INDEX IF NOT EXISTS idx_history_rank
  ON command_history (used_count DESC, last_used DESC);
