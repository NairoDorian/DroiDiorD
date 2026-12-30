//! Settings backup file: presets, device profiles, the active config and the
//! desktop shell. Same JSON shape as OMEGUI's `backup.ts`, so an OMEGUI backup
//! restores into DroiDiorD and the other way round.

use crate::desktop::DesktopShell;
use crate::error::{Error, Result};
use crate::presets::{DeviceProfile, Preset};
use crate::scrcpy::ScrcpyConfig;
use crate::store::Store;
use serde::{Deserialize, Serialize};

pub const FORMAT_VERSION: &str = "0.3.0";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub version: String,
    pub timestamp: String,
    pub presets: Vec<Preset>,
    #[serde(default)]
    pub profiles: Vec<DeviceProfile>,
    #[serde(default)]
    pub active_config: Option<ScrcpyConfig>,
    #[serde(default)]
    pub dex_shell: Option<DesktopShell>,
}

/// What a restore changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreReport {
    pub presets: usize,
    pub profiles: usize,
    pub shell: bool,
}

impl RestoreReport {
    pub fn summary(&self) -> String {
        let shell = if self.shell { ", and the desktop layout" } else { "" };
        format!("Restored {} presets, {} device profiles{shell}.", self.presets, self.profiles)
    }
}

/// Snapshot everything worth keeping.
pub fn export(store: &Store, active: &ScrcpyConfig) -> Result<Backup> {
    Ok(Backup {
        version: FORMAT_VERSION.into(),
        timestamp: chrono::Utc::now().to_rfc3339(),
        presets: store.presets()?,
        profiles: store.profiles()?.into_values().collect(),
        active_config: Some(active.clone()),
        dex_shell: store.shell(crate::desktop::DEFAULT_SHELL)?,
    })
}

/// The default file name, `droidiord-backup-YYYY-MM-DD.json`.
pub fn file_name() -> String {
    format!("{}-backup-{}.json", brand::SLUG, chrono::Local::now().format("%Y-%m-%d"))
}

/// Parse a backup file. Presets are required; everything else is optional.
pub fn parse(json: &str) -> Result<Backup> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    if let Some(version) = value.get("version").and_then(serde_json::Value::as_str)
        && !readable_version(version)
    {
        return Err(Error::Other(format!(
            "This backup has format {version}, made by a newer version; this build reads up to {FORMAT_VERSION}."
        )));
    }
    if !value.get("presets").is_some_and(serde_json::Value::is_array) {
        return Err(Error::other("Invalid backup: the presets list is missing."));
    }
    let backup: Backup = serde_json::from_value(value)?;
    if !readable_version(&backup.version) {
        return Err(Error::Other(format!(
            "This backup has format {}, made by a newer version; this build reads up to {FORMAT_VERSION}.",
            backup.version
        )));
    }
    Ok(backup)
}

/// Same or older `major.minor` than [`FORMAT_VERSION`] (0.x minors may break the shape).
fn readable_version(version: &str) -> bool {
    let key = |v: &str| -> Option<(u32, u32)> {
        let mut parts = v.trim().split('.');
        Some((parts.next()?.parse().ok()?, parts.next().unwrap_or("0").parse().ok()?))
    };
    matches!((key(version), key(FORMAT_VERSION)), (Some(theirs), Some(ours)) if theirs <= ours)
}

/// Write a backup into the store. A preset whose name exists is updated in
/// place (remapping profile default references to the existing id); others are
/// added with their own id.
pub fn restore(store: &Store, backup: &Backup) -> Result<RestoreReport> {
    let mut report = RestoreReport::default();
    let existing = store.presets()?;
    let mut id_remap = std::collections::HashMap::<String, String>::new();
    for preset in &backup.presets {
        if preset.name.trim().is_empty() {
            continue;
        }
        match existing.iter().find(|p| p.name == preset.name) {
            Some(found) if !found.is_builtin() => {
                store.update_preset(&found.id, &preset.config)?;
                if preset.id != found.id {
                    id_remap.insert(preset.id.clone(), found.id.clone());
                }
            }
            Some(found) => {
                if preset.id != found.id {
                    id_remap.insert(preset.id.clone(), found.id.clone());
                }
                continue;
            }
            None => store.insert_preset(preset)?,
        }
        report.presets += 1;
    }
    for profile in &backup.profiles {
        let mut profile = profile.clone();
        if let Some(ref id) = profile.default_preset_id
            && let Some(mapped) = id_remap.get(id)
        {
            profile.default_preset_id = Some(mapped.clone());
        }
        store.upsert_profile(&profile)?;
        report.profiles += 1;
    }
    if let Some(shell) = &backup.dex_shell {
        store.save_shell(crate::desktop::DEFAULT_SHELL, shell)?;
        report.shell = true;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omegui_backup_parses() {
        let json = r#"{"version":"0.3.0","timestamp":"2026-10-12T20:00:00Z",
            "presets":[{"id":"x","name":"Mine","config":{"video":{"maxSize":1080}},"tags":["custom"],"isDefault":false}],
            "profiles":[{"serial":"R58M","alias":"Work","defaultPresetId":null,"autoLaunch":true,"configOverrides":{"audioCodec":"aac"},"lastSeen":1}],
            "activeConfig":{"audio":{"enabled":false}}}"#;
        let backup = parse(json).unwrap();
        assert_eq!(backup.presets[0].config.video.max_size, Some(1080));
        assert!(backup.profiles[0].auto_launch);
        assert_eq!(backup.profiles[0].config_overrides.as_ref().unwrap().audio_codec.as_deref(), Some("aac"));
        assert!(!backup.active_config.unwrap().audio.enabled);
    }

    #[test]
    fn a_file_without_presets_is_refused() {
        assert!(parse(r#"{"version":"1"}"#).is_err());
        assert!(parse(r#"{"version":"0.4.0","timestamp":"t","presets":[]}"#).is_err());
        assert!(parse(r#"{"version":"0.2.1","timestamp":"t","presets":[]}"#).is_ok());
    }

    #[test]
    fn restore_round_trips_through_a_store() {
        let store = Store::open_in_memory().unwrap();
        store.seed_if_empty().unwrap();
        let mut config = ScrcpyConfig::default();
        config.video.max_fps = Some(30);
        store.save_preset_as("Mine", &config).unwrap();
        let backup = export(&store, &config).unwrap();

        let other = Store::open_in_memory().unwrap();
        let report = restore(&other, &backup).unwrap();
        assert_eq!(report.presets, 5);
        assert!(other.presets().unwrap().iter().any(|p| p.name == "Mine" && p.config.video.max_fps == Some(30)));
    }

    #[test]
    fn rejects_future_version_before_strict_parse_and_remaps_profile_preset() {
        let err = parse(r#"{"version":"99.0.0","presets":"not-an-array"}"#).unwrap_err().to_string();
        assert!(err.contains("99.0.0") || err.contains("newer"), "{err}");

        let store = Store::open_in_memory().unwrap();
        let existing = store.save_preset_as("Work", &ScrcpyConfig::default()).unwrap();
        let json = r#"{"version":"0.3.0","timestamp":"2026-10-12T20:00:00Z",
            "presets":[{"id":"old-id","name":"Work","config":{},"tags":[],"isDefault":false}],
            "profiles":[{"serial":"S1","alias":"Phone","defaultPresetId":"old-id","autoLaunch":false,"lastSeen":1}]}"#;
        let backup = parse(json).unwrap();
        restore(&store, &backup).unwrap();
        let loaded = store.profiles().unwrap().remove("S1").unwrap();
        assert_eq!(loaded.default_preset_id.as_deref(), Some(existing.id.as_str()));
    }
}
