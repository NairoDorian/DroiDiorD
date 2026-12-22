//! Presets, per-device profiles and their overrides.

use crate::scrcpy::ScrcpyConfig;
use serde::{Deserialize, Serialize};

/// A named session config.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub config: ScrcpyConfig,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub is_default: bool,
}

impl Preset {
    /// Seed presets cannot be updated or deleted.
    pub fn is_builtin(&self) -> bool {
        self.id.starts_with("builtin-")
    }
}

/// The starter presets written on first start.
pub fn seed_presets() -> Vec<Preset> {
    let balanced = {
        let mut c = ScrcpyConfig::default();
        c.video.max_size = Some(1920);
        c.video.bit_rate = Some("8M".into());
        c.video.max_fps = Some(60);
        c.video.codec = Some("h264".into());
        c
    };
    let gaming = {
        let mut c = ScrcpyConfig::default();
        c.video.max_size = Some(1920);
        c.video.bit_rate = Some("12M".into());
        c.video.max_fps = Some(90);
        c.video.codec = Some("h265".into());
        c.audio.enabled = false;
        c.control.keyboard = Some("uhid".into());
        c.control.mouse = Some("uhid".into());
        c
    };
    let recording = {
        let mut c = ScrcpyConfig::default();
        c.video.bit_rate = Some("16M".into());
        c.video.codec = Some("h264".into());
        c.audio.codec = Some("aac".into());
        c.capture.record_format = Some("mp4".into());
        c
    };
    let desktop = {
        let mut c = ScrcpyConfig::default();
        c.video.max_size = Some(2560);
        c.video.bit_rate = Some("16M".into());
        c.video.max_fps = Some(60);
        c.control.keyboard = Some("uhid".into());
        c.control.mouse = Some("uhid".into());
        c
    };
    let preset = |id: &str, name: &str, tags: &[&str], is_default: bool, config: ScrcpyConfig| Preset {
        id: id.into(),
        name: name.into(),
        config,
        tags: tags.iter().map(|t| t.to_string()).collect(),
        is_default,
    };
    vec![
        preset("builtin-balanced", "Balanced · 1080p / 8M / 60fps", &["mirror", "default"], true, balanced),
        preset(
            "builtin-gaming",
            "Low-latency gaming · 1080p / 12M / 90fps / h265",
            &["mirror", "gaming"],
            false,
            gaming,
        ),
        preset("builtin-recording", "Recording HQ · 16M / mp4", &["record"], false, recording),
        preset("builtin-dex-desktop", "Desktop DeX · 1440p / 16M / 60fps", &["dex", "desktop"], false, desktop),
    ]
}

/// Tags derived from what a config does.
pub fn classify(config: &ScrcpyConfig) -> Vec<String> {
    let mut tags = vec!["custom".to_string()];
    if config.capture.record_format.as_deref().is_some_and(|f| !f.is_empty())
        || config.capture.record_path.as_deref().is_some_and(|p| !p.is_empty())
    {
        tags.push("record".into());
    }
    if config.camera.enabled || config.video.video_source.as_deref() == Some("camera") {
        tags.push("camera".into());
    }
    if config.control.otg {
        tags.push("otg".into());
    }
    if config.app.new_display.is_some() {
        tags.push("virtual-display".into());
    }
    tags
}

/// Per-device settings locked on top of any preset (e.g. AAC audio for a
/// device whose Opus encoder is broken).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceOverrides {
    pub video_codec: Option<String>,
    pub video_encoder: Option<String>,
    pub hwdec: Option<String>,
    pub max_fps: Option<u32>,
    pub bit_rate: Option<String>,
    pub audio_codec: Option<String>,
    pub turn_screen_off: Option<bool>,
    pub max_size: Option<u32>,
    pub audio_enabled: Option<bool>,
}

fn clean(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

impl DeviceOverrides {
    /// Drop empty strings and zero values.
    pub fn cleaned(&self) -> Self {
        Self {
            video_codec: clean(&self.video_codec),
            video_encoder: clean(&self.video_encoder),
            // OMEGUI's profile card offered `no`; scrcpy's value is `disabled`.
            hwdec: clean(&self.hwdec).map(|h| if h == "no" { "disabled".into() } else { h }),
            max_fps: self.max_fps.filter(|f| *f > 0),
            bit_rate: clean(&self.bit_rate),
            audio_codec: clean(&self.audio_codec),
            turn_screen_off: self.turn_screen_off,
            max_size: self.max_size.filter(|s| *s > 0),
            audio_enabled: self.audio_enabled,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.cleaned() == Self::default()
    }

    /// How many overrides are set.
    pub fn count(&self) -> usize {
        let c = self.cleaned();
        [
            c.video_codec.is_some(),
            c.video_encoder.is_some(),
            c.hwdec.is_some(),
            c.max_fps.is_some(),
            c.bit_rate.is_some(),
            c.audio_codec.is_some(),
            c.turn_screen_off.is_some(),
            c.max_size.is_some(),
            c.audio_enabled.is_some(),
        ]
        .into_iter()
        .filter(|set| *set)
        .count()
    }

    /// Apply the set values on top of `config`.
    pub fn apply(&self, config: &mut ScrcpyConfig) {
        let c = self.cleaned();
        if let Some(v) = c.video_codec {
            config.video.codec = Some(v);
        }
        if let Some(v) = c.video_encoder {
            config.video.encoder = Some(v);
        }
        if let Some(v) = c.hwdec {
            config.video.hwdec = Some(v);
        }
        if let Some(v) = c.max_fps {
            config.video.max_fps = Some(v);
        }
        if let Some(v) = c.bit_rate {
            config.video.bit_rate = Some(v);
        }
        if let Some(v) = c.audio_codec {
            config.audio.codec = Some(v);
        }
        if let Some(v) = c.turn_screen_off {
            config.device.turn_screen_off = v;
        }
        if let Some(v) = c.max_size {
            config.video.max_size = Some(v);
        }
        if let Some(v) = c.audio_enabled {
            config.audio.enabled = v;
        }
    }
}

/// What DroiDiorD remembers about one device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceProfile {
    pub serial: String,
    pub alias: Option<String>,
    pub default_preset_id: Option<String>,
    pub auto_launch: bool,
    pub config_overrides: Option<DeviceOverrides>,
    pub last_seen: Option<i64>,
}

impl DeviceProfile {
    pub fn new(serial: &str) -> Self {
        Self { serial: serial.to_string(), ..Self::default() }
    }

    /// Alias, else `fallback` (usually the model), else the serial.
    pub fn display_name(&self, fallback: Option<&str>) -> String {
        self.alias
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or(fallback.filter(|f| !f.is_empty()))
            .unwrap_or(&self.serial)
            .to_string()
    }
}

/// The config to launch for `serial`: `base`, the serial set, then the
/// device's overrides applied.
pub fn launch_config(base: &ScrcpyConfig, serial: &str, profile: Option<&DeviceProfile>) -> ScrcpyConfig {
    let mut config = base.clone();
    config.serial = Some(serial.to_string());
    if let Some(overrides) = profile.and_then(|p| p.config_overrides.as_ref()) {
        overrides.apply(&mut config);
    }
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_have_one_default_and_builtin_ids() {
        let seeds = seed_presets();
        assert_eq!(seeds.len(), 4);
        assert_eq!(seeds.iter().filter(|p| p.is_default).count(), 1);
        assert!(seeds.iter().all(Preset::is_builtin));
    }

    #[test]
    fn overrides_apply_only_set_values() {
        let overrides = DeviceOverrides {
            audio_codec: Some("aac".into()),
            hwdec: Some("no".into()),
            video_codec: Some("  ".into()),
            ..DeviceOverrides::default()
        };
        assert_eq!(overrides.count(), 2);
        let mut config = ScrcpyConfig::default();
        config.video.codec = Some("h265".into());
        overrides.apply(&mut config);
        assert_eq!(config.audio.codec.as_deref(), Some("aac"));
        assert_eq!(config.video.hwdec.as_deref(), Some("disabled"));
        assert_eq!(config.video.codec.as_deref(), Some("h265"));
    }

    #[test]
    fn launch_config_sets_serial_then_overrides() {
        let mut profile = DeviceProfile::new("ABC");
        profile.config_overrides = Some(DeviceOverrides { max_fps: Some(30), ..DeviceOverrides::default() });
        let config = launch_config(&ScrcpyConfig::default(), "ABC", Some(&profile));
        assert_eq!(config.serial.as_deref(), Some("ABC"));
        assert_eq!(config.video.max_fps, Some(30));
    }

    #[test]
    fn display_name_prefers_alias_then_model() {
        let mut profile = DeviceProfile::new("R58M");
        assert_eq!(profile.display_name(Some("Pixel 8")), "Pixel 8");
        assert_eq!(profile.display_name(None), "R58M");
        profile.alias = Some("Work phone".into());
        assert_eq!(profile.display_name(Some("Pixel 8")), "Work phone");
    }
}
