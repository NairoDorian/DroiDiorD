-- Command history can now re-apply the exact config it was launched with
-- (Scrcpy-GUI-Englezos "most used" → one-click recall). The `command` column
-- stays the unique display/ranking key.
ALTER TABLE command_history ADD COLUMN config_json TEXT;

CREATE UNIQUE INDEX IF NOT EXISTS idx_history_command
  ON command_history (command);
