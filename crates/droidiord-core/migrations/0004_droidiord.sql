-- DroiDiorD additions on top of OMEGUI's schema (0001-0003 are OMEGUI's, unchanged,
-- so its database can be imported table by table).

-- Typed app settings as JSON values (theme, lane, collapsed groups, keymaps, …).
CREATE TABLE IF NOT EXISTS app_settings (
  key        TEXT PRIMARY KEY,
  value      TEXT NOT NULL,
  updated_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);

-- Speeds up "most used" ordering of the history list.
CREATE INDEX IF NOT EXISTS idx_history_last_used ON command_history (last_used DESC);
