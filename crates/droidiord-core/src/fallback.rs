//! What to try after scrcpy fails to start (exit code 1).
//!
//! Each failed start moves one step down a ladder of safer settings, the idea
//! taken from SCRCPY-Studio's `fallback_configs`. The UI keeps the steps it
//! took; once a session on the last step really ran, the steps are written
//! into the device's overrides so the next launch starts there.

use crate::friendly::{Diagnosis, Remedy};
use crate::presets::DeviceOverrides;
use crate::scrcpy::ScrcpyConfig;

/// Safer size and frame rate the ladder ends on.
pub const SAFE_MAX_SIZE: u32 = 1280;
pub const SAFE_MAX_FPS: u32 = 30;

/// One step down the ladder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    /// Same settings again, for a failure that may not repeat.
    Again,
    AacAudio,
    NoAudio,
    DefaultEncoder,
    H264,
    SmallerSize,
    LowerFps,
}

impl Fallback {
    pub fn label(self) -> &'static str {
        match self {
            Self::Again => "the same settings",
            Self::AacAudio => "AAC audio",
            Self::NoAudio => "no audio",
            Self::DefaultEncoder => "the default video encoder",
            Self::H264 => "H.264 video",
            Self::SmallerSize => "1280 px",
            Self::LowerFps => "30 fps",
        }
    }

    pub fn apply(self, config: &mut ScrcpyConfig) {
        match self {
            Self::Again => {}
            Self::AacAudio => config.audio.codec = Some("aac".into()),
            Self::NoAudio => config.audio.enabled = false,
            Self::DefaultEncoder => config.video.encoder = None,
            Self::H264 => config.video.codec = Some("h264".into()),
            Self::SmallerSize => config.video.max_size = Some(SAFE_MAX_SIZE),
            Self::LowerFps => config.video.max_fps = Some(SAFE_MAX_FPS),
        }
    }

    /// Write this step into the device's overrides.
    pub fn remember(self, overrides: &mut DeviceOverrides) {
        match self {
            Self::Again => {}
            Self::AacAudio => overrides.audio_codec = Some("aac".into()),
            Self::NoAudio => overrides.audio_enabled = Some(false),
            // shortcut: an encoder that comes from a preset (not the profile) is
            // only cleared by the ladder again; overrides cannot unset a preset value.
            Self::DefaultEncoder => overrides.video_encoder = None,
            Self::H264 => overrides.video_codec = Some("h264".into()),
            Self::SmallerSize => overrides.max_size = Some(SAFE_MAX_SIZE),
            Self::LowerFps => overrides.max_fps = Some(SAFE_MAX_FPS),
        }
    }
}

fn set(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

/// The next step after a failed start of `config`, given the steps already
/// `tried` for this launch. `None` when settings cannot fix the failure (an
/// unauthorized phone, a busy port…) or the ladder is used up.
pub fn next(config: &ScrcpyConfig, diagnosis: Option<&Diagnosis>, tried: &[Fallback]) -> Option<Fallback> {
    let audio = config.audio.enabled;
    let video = |config: &ScrcpyConfig| {
        if !config.video.enabled {
            return None;
        }
        if set(&config.video.encoder).is_some() {
            Some(Fallback::DefaultEncoder)
        } else if set(&config.video.codec).is_some_and(|c| c != "h264") {
            Some(Fallback::H264)
        } else if config.video.max_size.is_none_or(|s| s == 0 || s > SAFE_MAX_SIZE) {
            Some(Fallback::SmallerSize)
        } else if config.video.max_fps.is_none_or(|f| f == 0 || f > SAFE_MAX_FPS) {
            Some(Fallback::LowerFps)
        } else {
            None
        }
    };
    match diagnosis.map(|d| d.remedy) {
        Some(Remedy::RetryWithAac) if audio && set(&config.audio.codec) != Some("aac") => Some(Fallback::AacAudio),
        Some(Remedy::RetryWithAac) if audio => Some(Fallback::NoAudio),
        Some(Remedy::RetryWithAac) => None,
        Some(Remedy::TryH264) => video(config),
        Some(_) => None,
        None if !tried.contains(&Fallback::Again) => Some(Fallback::Again),
        None => video(config),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friendly::classify;

    fn climb(mut config: ScrcpyConfig, log: &str) -> Vec<Fallback> {
        let diagnosis = classify(&[log]);
        let mut tried = Vec::new();
        while let Some(step) = next(&config, diagnosis.as_ref(), &tried) {
            step.apply(&mut config);
            tried.push(step);
            assert!(tried.len() < 10, "the ladder must end");
        }
        tried
    }

    #[test]
    fn audio_failure_tries_aac_then_no_audio() {
        let mut config = ScrcpyConfig::default();
        config.audio.enabled = true;
        let steps = climb(config, "ERROR: AudioEncoderException: c2.android.opus.encoder");
        assert_eq!(steps, [Fallback::AacAudio, Fallback::NoAudio]);
    }

    #[test]
    fn unknown_failure_retries_once_then_goes_safer() {
        let mut config = ScrcpyConfig::default();
        config.video.encoder = Some("c2.mtk.avc.encoder".into());
        config.video.codec = Some("h265".into());
        config.video.max_size = Some(1920);
        let steps = climb(config, "ERROR: Server connection failed");
        assert_eq!(
            steps,
            [Fallback::Again, Fallback::DefaultEncoder, Fallback::H264, Fallback::SmallerSize, Fallback::LowerFps]
        );
    }

    #[test]
    fn settings_cannot_fix_an_unauthorized_phone() {
        assert!(climb(ScrcpyConfig::default(), "adb: device unauthorized").is_empty());
    }

    #[test]
    fn remembered_steps_land_in_the_overrides() {
        let mut overrides = DeviceOverrides { video_encoder: Some("bad".into()), ..DeviceOverrides::default() };
        for step in [Fallback::Again, Fallback::DefaultEncoder, Fallback::SmallerSize, Fallback::NoAudio] {
            step.remember(&mut overrides);
        }
        let mut config = ScrcpyConfig::default();
        config.audio.enabled = true;
        overrides.apply(&mut config);
        assert_eq!(config.video.encoder, None);
        assert_eq!(config.video.max_size, Some(SAFE_MAX_SIZE));
        assert!(!config.audio.enabled);
    }
}
