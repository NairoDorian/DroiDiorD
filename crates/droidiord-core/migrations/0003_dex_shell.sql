-- Simulated Android DeX Desktop Shell persistence + per-device overrides.
-- See docs/planning/05-SIMULATED-DEX-DESKTOP-SHELL-PLAN.md.

ALTER TABLE device_profiles ADD COLUMN config_overrides TEXT;

-- Per-device (or 'default') Simulated DeX Desktop layout & theme configuration
CREATE TABLE IF NOT EXISTS dex_desktop_configs (
  serial           TEXT PRIMARY KEY,               -- device serial or 'default'
  wallpaper_type   TEXT NOT NULL DEFAULT 'preset', -- 'preset' | 'image' | 'video' | 'device'
  wallpaper_value  TEXT NOT NULL DEFAULT 'dex-aurora',
  wallpaper_blur   INTEGER NOT NULL DEFAULT 0,
  wallpaper_dim    INTEGER NOT NULL DEFAULT 15,
  taskbar_pos      TEXT NOT NULL DEFAULT 'bottom', -- 'bottom' | 'top' | 'floating'
  taskbar_autohide INTEGER NOT NULL DEFAULT 0,
  icon_size        TEXT NOT NULL DEFAULT 'medium', -- 'small' | 'medium' | 'large'
  grid_items_json  TEXT NOT NULL DEFAULT '[]',     -- JSON array of shortcuts & folders
  pinned_pkgs_json TEXT NOT NULL DEFAULT '[]',     -- JSON array of taskbar-pinned package names
  widgets_json     TEXT NOT NULL DEFAULT '[]',     -- JSON array of enabled desktop widgets
  default_res      TEXT NOT NULL DEFAULT '1280x800',
  default_dpi      INTEGER NOT NULL DEFAULT 200,
  default_hwdec    TEXT NOT NULL DEFAULT 'auto',
  updated_at       INTEGER NOT NULL DEFAULT (strftime('%s','now'))
);

-- Per-package window geometry & launch preferences in Simulated DeX mode
CREATE TABLE IF NOT EXISTS dex_app_profiles (
  serial          TEXT NOT NULL,
  package_name    TEXT NOT NULL,
  form_factor     TEXT NOT NULL DEFAULT 'desktop', -- 'desktop' | 'hd' | 'phone' | 'tablet' | 'ultrawide'
  width           INTEGER NOT NULL DEFAULT 1280,
  height          INTEGER NOT NULL DEFAULT 800,
  dpi             INTEGER NOT NULL DEFAULT 200,
  last_x          INTEGER,
  last_y          INTEGER,
  force_stop      INTEGER NOT NULL DEFAULT 1,
  always_on_top   INTEGER NOT NULL DEFAULT 0,
  launch_count    INTEGER NOT NULL DEFAULT 0,
  last_launched   INTEGER,
  PRIMARY KEY (serial, package_name)
);
