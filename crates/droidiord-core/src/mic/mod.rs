//! Dedicated Android microphone / audio streaming and Windows virtual microphone (SAR) bridge.
//!
//! Pairs a dedicated `scrcpy` audio stream (`--no-video`, all 11 Android audio sources,
//! 4 latency presets, codec/buffer/bitrate tuning, recording, WASAPI per-process volume/mute)
//! with an optional pure-Rust user-mode bridge to the Synchronous Audio Router (`SAR`)
//! Windows kernel driver so the phone appears as a real, custom-named, live-renamable
//! Windows microphone device.

pub mod com;
pub mod routing;
pub mod sar;
pub mod sar_installer;
pub mod volume;

use crate::error::{Error, Result};
use crate::scrcpy::resolve_binary;
use crate::session::{quote_arg, stream_lines, tie_child};
use crate::{Core, CoreEvent};
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Child;

/// All 11 `scrcpy --audio-source` values with user-facing labels and hints.
pub const AUDIO_SOURCES: &[(&str, &str, &str)] = &[
    ("mic", "Microphone (default)", "Phone physical microphone"),
    ("mic-voice-communication", "Voice / Calls (AEC + NS)", "Echo cancellation & noise suppression"),
    ("mic-unprocessed", "Raw Unprocessed Mic", "No AGC or noise suppression"),
    ("mic-camcorder", "Camcorder Mic", "Rear/video recording mic tuning"),
    ("mic-voice-recognition", "Voice Recognition", "Tuned for dictation / speech"),
    ("voice-performance", "Voice Performance", "Low-latency live monitoring path"),
    ("output", "Device Audio Output", "Phone internal audio (Android 11+)"),
    ("playback", "App Playback", "Media playback capture (Android 13+)"),
    ("voice-call", "Voice Call (both)", "Uplink + downlink call audio"),
    ("voice-call-uplink", "Voice Call (uplink)", "Local voice leg only"),
    ("voice-call-downlink", "Voice Call (downlink)", "Remote caller leg only"),
];

/// Supported `scrcpy --audio-codec` choices.
pub const AUDIO_CODECS: &[(&str, &str)] =
    &[("raw", "RAW PCM (lowest latency)"), ("opus", "Opus (recommended)"), ("aac", "AAC"), ("flac", "FLAC (lossless)")];

/// Quick latency/quality preset matching the Micpy workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub codec: &'static str,
    pub buffer_ms: u32,
    pub output_buffer_ms: u32,
    pub bit_rate_bps: u32,
}

/// The 4 latency presets.
pub const MIC_PRESETS: &[MicPreset] = &[
    MicPreset {
        id: "raw-10",
        label: "10ms RAW",
        codec: "raw",
        buffer_ms: 10,
        output_buffer_ms: 5,
        bit_rate_bps: 128_000,
    },
    MicPreset {
        id: "game-25",
        label: "25ms Game",
        codec: "opus",
        buffer_ms: 25,
        output_buffer_ms: 5,
        bit_rate_bps: 128_000,
    },
    MicPreset {
        id: "bal-50",
        label: "50ms Bal",
        codec: "opus",
        buffer_ms: 50,
        output_buffer_ms: 10,
        bit_rate_bps: 128_000,
    },
    MicPreset {
        id: "hifi-120",
        label: "120ms Hi-Fi",
        codec: "flac",
        buffer_ms: 120,
        output_buffer_ms: 15,
        bit_rate_bps: 320_000,
    },
];

/// Persisted configuration for the Audio / Mic stream and SAR virtual microphone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MicConfig {
    pub audio_source: String,
    pub audio_codec: String,
    pub audio_buffer: u32,
    pub audio_output_buffer: u32,
    /// Bits per second (e.g. `128_000` = 128 kbps). Ignored by `raw` and `flac`.
    pub audio_bit_rate: u32,
    pub no_window: bool,
    pub require_audio: bool,
    pub stay_awake: bool,
    pub turn_screen_off: bool,
    pub audio_dup: bool,
    pub power_off_on_close: bool,
    pub record_file: Option<String>,
    pub extra_args: Option<String>,
    pub output_device: Option<String>,
    pub virtual_mic_name: String,
    pub use_virtual_mic: bool,
    pub volume: u8,
    pub mute: bool,
    #[serde(default = "default_sar_sample_rate")]
    pub sar_sample_rate: u32,
    #[serde(default = "default_sar_channels")]
    pub sar_channels: u32,
    #[serde(default = "default_sar_gain_pct")]
    pub sar_gain_pct: u32,
    #[serde(default)]
    pub sar_gate_pct: u32,
}

fn default_sar_sample_rate() -> u32 {
    48_000
}

fn default_sar_channels() -> u32 {
    2
}

fn default_sar_gain_pct() -> u32 {
    100
}

impl Default for MicConfig {
    fn default() -> Self {
        Self {
            audio_source: "mic".into(),
            audio_codec: "opus".into(),
            audio_buffer: 50,
            audio_output_buffer: 10,
            audio_bit_rate: 128_000,
            no_window: true,
            require_audio: true,
            stay_awake: false,
            turn_screen_off: false,
            audio_dup: false,
            power_off_on_close: false,
            record_file: None,
            extra_args: None,
            output_device: None,
            virtual_mic_name: sar::default_virtual_mic_name(),
            use_virtual_mic: true,
            volume: 100,
            mute: false,
            sar_sample_rate: default_sar_sample_rate(),
            sar_channels: default_sar_channels(),
            sar_gain_pct: default_sar_gain_pct(),
            sar_gate_pct: 0,
        }
    }
}

impl MicConfig {
    /// Returns the normalized SAR endpoint format from this config.
    pub fn sar_format(&self) -> sar::SarFormat {
        sar::SarFormat { sample_rate: self.sar_sample_rate, channels: self.sar_channels }.normalized()
    }

    /// Returns the current SAR DSP settings from this config.
    pub fn sar_dsp(&self) -> sar::SarDspSettings {
        sar::SarDspSettings {
            gain_pct: self.sar_gain_pct.min(200),
            gate_pct: self.sar_gate_pct.min(100),
            muted: self.mute,
        }
    }
    /// Applies a [`MicPreset`] onto this config.
    pub fn apply_preset(&mut self, preset: &MicPreset) {
        self.audio_codec = preset.codec.to_string();
        self.audio_buffer = preset.buffer_ms;
        self.audio_output_buffer = preset.output_buffer_ms;
        self.audio_bit_rate = preset.bit_rate_bps;
    }

    /// Returns the matching preset id when codec and buffer values match exactly.
    pub fn matching_preset(&self) -> Option<&'static str> {
        MIC_PRESETS
            .iter()
            .find(|p| {
                self.audio_codec == p.codec
                    && self.audio_buffer == p.buffer_ms
                    && self.audio_output_buffer == p.output_buffer_ms
                    && (p.codec == "raw" || p.codec == "flac" || self.audio_bit_rate == p.bit_rate_bps)
            })
            .map(|p| p.id)
    }

    /// File extension matched to the active codec for quick timestamped recordings.
    pub fn record_extension(&self) -> &'static str {
        match self.audio_codec.as_str() {
            "opus" => "opus",
            "aac" => "m4a",
            "flac" => "flac",
            _ => "mkv",
        }
    }
}

/// Active mic stream + SAR virtual microphone state stored inside [`crate::state::AppState`].
#[derive(Default)]
pub struct MicRuntimeState {
    pub child: Option<Child>,
    pub pid: Option<u32>,
    pub serial: Option<String>,
    pub generation: u64,
    pub sar: Option<sar::SarBridge>,
}

/// Builds the `scrcpy` argument list for a dedicated audio/mic session.
pub fn build_mic_args(serial: Option<&str>, cfg: &MicConfig) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(serial) = serial.map(str::trim).filter(|s| !s.is_empty()) {
        args.push("-s".into());
        args.push(serial.to_string());
    }
    args.push("--no-video".into());
    if cfg.no_window {
        args.push("--no-window".into());
    }
    if cfg.stay_awake {
        args.push("--stay-awake".into());
    }
    if cfg.turn_screen_off {
        args.push("--turn-screen-off".into());
    }
    if cfg.power_off_on_close {
        args.push("--power-off-on-close".into());
    }
    if cfg.require_audio {
        args.push("--require-audio".into());
    }
    args.push(format!("--audio-source={}", cfg.audio_source));
    args.push(format!("--audio-codec={}", cfg.audio_codec));
    args.push(format!("--audio-buffer={}", cfg.audio_buffer));
    args.push(format!("--audio-output-buffer={}", cfg.audio_output_buffer));
    if cfg.audio_codec != "raw" && cfg.audio_codec != "flac" {
        args.push(format!("--audio-bit-rate={}", cfg.audio_bit_rate));
    }
    if cfg.audio_dup {
        args.push("--audio-dup".into());
    }
    if let Some(record) = cfg.record_file.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.push(format!("--record={record}"));
    }
    if let Some(extra) = cfg.extra_args.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        args.extend(crate::scrcpy::tokenize(extra));
    }
    args
}

/// Formats [`build_mic_args`] as a shell-pasteable `scrcpy ...` line.
pub fn preview_mic_command_line(serial: Option<&str>, cfg: &MicConfig) -> String {
    let mut parts = vec!["scrcpy".to_string()];
    parts.extend(build_mic_args(serial, cfg));
    parts.iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ")
}

/// Current `(running, pid, serial)` snapshot of the mic stream.
pub fn is_running(core: &Core) -> (bool, Option<u32>, Option<String>) {
    core.state().mic.lock().ok().map(|m| (m.child.is_some(), m.pid, m.serial.clone())).unwrap_or((false, None, None))
}

/// Current status of the SAR virtual microphone bridge.
pub fn virtual_mic_status(core: &Core) -> sar::VirtualMicStatus {
    core.state().mic.lock().ok().and_then(|m| m.sar.as_ref().map(sar::SarBridge::status)).unwrap_or_default()
}

/// Serializes create/stop/rename/shutdown operations on the exclusive SAR control handle.
static SAR_LIFECYCLE: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Monotonic counter incremented on every `start_stream` / `stop_stream` / `shutdown`
/// so a slow SAR startup never spawns a stray `scrcpy` after Stop was pressed.
static MIC_STREAM_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Creates (or replaces) the SAR virtual microphone endpoint with `name`, `format`, and `dsp`.
/// Blocking: always invoke from a worker thread (`Core::spawn_blocking`).
pub fn create_virtual_mic_with_options(
    core: &Core,
    name: &str,
    format: sar::SarFormat,
    dsp: sar::SarDspSettings,
) -> Result<sar::VirtualMicStatus> {
    let clean = sar::sanitize_endpoint_name(name);
    if clean.is_empty() {
        return Err(Error::other("Virtual microphone name cannot be empty."));
    }
    let _guard = SAR_LIFECYCLE.lock().map_err(|_| Error::other("SAR lifecycle lock poisoned"))?;
    let old = core.state().mic.lock().ok().and_then(|mut m| m.sar.take());
    drop(old);
    let bridge = sar::SarBridge::start_with_format(&clean, format, dsp)?;
    let status = bridge.status();
    if let Ok(mut m) = core.state().mic.lock() {
        m.sar = Some(bridge);
    }
    core.emit(CoreEvent::VirtualMicChanged(status.clone()));
    Ok(status)
}

/// Stops and removes the active SAR virtual microphone endpoint.
/// Blocking: always invoke from a worker thread (`Core::spawn_blocking`).
pub fn stop_virtual_mic(core: &Core) {
    let _guard = SAR_LIFECYCLE.lock().ok();
    let old = core.state().mic.lock().ok().and_then(|mut m| m.sar.take());
    drop(old);
    core.emit(CoreEvent::VirtualMicChanged(sar::VirtualMicStatus::default()));
}

/// Live-renames or applies format changes to the Windows virtual microphone by stopping the
/// current SAR bridge, recreating it with `new_name`, `format`, and `dsp`, and immediately
/// re-routing any active mic stream to the new loopback playback endpoint.
pub fn rename_virtual_mic_with_options(
    core: &Core,
    new_name: &str,
    format: sar::SarFormat,
    dsp: sar::SarDspSettings,
) -> Result<sar::VirtualMicStatus> {
    let clean = sar::sanitize_endpoint_name(new_name);
    if clean.is_empty() {
        return Err(Error::other("Virtual microphone name cannot be empty."));
    }
    let _guard = SAR_LIFECYCLE.lock().map_err(|_| Error::other("SAR lifecycle lock poisoned"))?;
    let (old, active_pid) =
        core.state().mic.lock().map_err(|_| Error::other("mic state poisoned")).map(|mut m| (m.sar.take(), m.pid))?;
    // Close old control handle first because SAR holds an exclusive handle per session.
    drop(old);
    let bridge = sar::SarBridge::start_with_format(&clean, format, dsp)?;
    let status = bridge.status();
    let playback = bridge.playback_name().to_string();
    if let Ok(mut m) = core.state().mic.lock() {
        m.sar = Some(bridge);
    }
    core.emit(CoreEvent::VirtualMicChanged(status.clone()));

    if let Some(pid) = active_pid
        && let Some(bin) = resolve_binary("scrcpy", None)
    {
        let bin_str = bin.display().to_string();
        for _ in 0..8 {
            if routing::route_process_audio(pid, &bin_str, &playback) {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    Ok(status)
}

/// Pushes gain, noise gate, and mute atomically to the active SAR transport loop.
pub fn set_sar_dsp(core: &Core, dsp: sar::SarDspSettings) {
    if let Ok(m) = core.state().mic.lock()
        && let Some(bridge) = m.sar.as_ref()
    {
        bridge.set_dsp(dsp);
    }
}

/// Reads lock-free live peak/RMS/client-activity telemetry from the active SAR transport loop.
pub fn sar_telemetry(core: &Core) -> sar::SarTelemetry {
    core.state().mic.lock().ok().and_then(|m| m.sar.as_ref().map(sar::SarBridge::telemetry)).unwrap_or_default()
}

fn spawn_routing_and_volume_watcher(
    core: Core,
    generation: u64,
    pid: u32,
    proc_path: String,
    target_device: Option<String>,
    volume: f32,
    mute: bool,
) {
    core.clone().spawn_blocking(move || {
        let mut routed = target_device.is_none();
        let mut vol_set = false;
        for _ in 0..15 {
            let active = core.state().mic.lock().ok().is_some_and(|m| m.generation == generation && m.pid == Some(pid));
            if !active {
                return;
            }
            if !routed
                && let Some(ref dev) = target_device
                && routing::route_process_audio(pid, &proc_path, dev)
            {
                routed = true;
                core.emit(CoreEvent::Log { source: "mic".into(), line: format!("routed audio to \"{dev}\"") });
            }
            if !vol_set && volume::set_process_volume(pid, volume, mute) {
                vol_set = true;
            }
            if routed && vol_set {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        if !routed && let Some(dev) = target_device {
            core.emit(CoreEvent::Log {
                source: "mic".into(),
                line: format!("could not confirm routing to \"{dev}\" — check Windows Volume Mixer"),
            });
        }
    });
}

fn spawn_exit_watcher(core: Core, generation: u64) {
    core.clone().spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let exited = {
                let Ok(mut m) = core.state().mic.lock() else { return };
                if m.generation != generation {
                    return;
                }
                match m.child.as_mut() {
                    Some(child) => match child.try_wait() {
                        Ok(Some(status)) => {
                            m.child = None;
                            m.pid = None;
                            m.serial = None;
                            Some(status.code())
                        }
                        Ok(None) => None,
                        Err(_) => {
                            m.child = None;
                            m.pid = None;
                            m.serial = None;
                            Some(None)
                        }
                    },
                    None => return,
                }
            };
            if let Some(code) = exited {
                routing::remove_scrcpy_registry_keys();
                core.emit(CoreEvent::Log { source: "mic".into(), line: format!("mic stream exited ({code:?})") });
                core.emit(CoreEvent::MicStatus { running: false, pid: None, serial: None });
                return;
            }
        }
    });
}

/// Starts a dedicated microphone / audio `scrcpy` session, optionally ensuring the
/// SAR virtual microphone is active and routing the stream straight into its loopback endpoint.
pub async fn start_stream(core: &Core, serial: Option<String>, cfg: MicConfig) -> Result<u32> {
    stop_stream(core);
    let req_gen = MIC_STREAM_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel) + 1;
    let bin = resolve_binary("scrcpy", None).ok_or(Error::BinaryNotFound)?;
    let bin_str = bin.display().to_string();

    let target_device: Option<String> = if cfg.use_virtual_mic {
        let sar_ready = core
            .spawn_blocking(sar::sar_available)
            .await
            .map_err(|e| Error::other(format!("SAR probe task failed: {e}")))?;
        if sar_ready {
            let wanted = sar::sanitize_endpoint_name(&cfg.virtual_mic_name);
            let fmt = cfg.sar_format().normalized();
            let dsp = cfg.sar_dsp();
            let existing_pb = core.state().mic.lock().ok().and_then(|m| {
                m.sar.as_ref().and_then(|bridge| {
                    let name = bridge.mic_name();
                    if (wanted.is_empty() || name.eq_ignore_ascii_case(&wanted)) && bridge.format() == fmt {
                        bridge.set_dsp(dsp);
                        Some(bridge.playback_name().to_string())
                    } else {
                        None
                    }
                })
            });
            match existing_pb {
                Some(pb) => Some(pb),
                None => {
                    let mic_name = if wanted.is_empty() { sar::default_virtual_mic_name() } else { wanted };
                    let core_c = core.clone();
                    let status = core
                        .spawn_blocking(move || create_virtual_mic_with_options(&core_c, &mic_name, fmt, dsp))
                        .await
                        .map_err(|e| Error::other(format!("SAR task failed: {e}")))??;
                    status.playback_name
                }
            }
        } else {
            cfg.output_device.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
        }
    } else {
        cfg.output_device.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
    };

    if MIC_STREAM_GEN.load(std::sync::atomic::Ordering::Acquire) != req_gen {
        return Err(Error::other("mic stream start was cancelled or superseded"));
    }

    let args = build_mic_args(serial.as_deref(), &cfg);
    let mut child = crate::process::scrcpy_command(&bin_str)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    tie_child(&child);
    let pid = child.id().ok_or_else(|| Error::other("scrcpy mic process did not report a PID"))?;

    if let Some(stdout) = child.stdout.take() {
        stream_lines(core.clone(), "mic".into(), stdout);
    }
    if let Some(stderr) = child.stderr.take() {
        stream_lines(core.clone(), "mic".into(), stderr);
    }

    let generation = core.state().next_generation();
    if let Ok(mut m) = core.state().mic.lock() {
        if let Some(mut old) = m.child.take() {
            let _ = old.start_kill();
        }
        m.child = Some(child);
        m.pid = Some(pid);
        m.serial = serial.clone();
        m.generation = generation;
    }

    core.emit(CoreEvent::MicStatus { running: true, pid: Some(pid), serial });
    spawn_routing_and_volume_watcher(
        core.clone(),
        generation,
        pid,
        bin_str,
        target_device,
        f32::from(cfg.volume.min(100)) / 100.0,
        cfg.mute,
    );
    spawn_exit_watcher(core.clone(), generation);
    Ok(pid)
}

/// Stops the active microphone / audio `scrcpy` stream and cleans up registry overrides.
pub fn stop_stream(core: &Core) {
    MIC_STREAM_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    let old = core.state().mic.lock().ok().and_then(|mut m| {
        m.pid = None;
        m.serial = None;
        m.generation = m.generation.wrapping_add(1);
        m.child.take()
    });
    if let Some(mut child) = old {
        let _ = child.start_kill();
    }
    routing::remove_scrcpy_registry_keys();
    core.emit(CoreEvent::MicStatus { running: false, pid: None, serial: None });
}

/// Applies live volume (`0..=100`) and mute state to the running mic stream, if any.
/// Also mirrors `mute` into the active SAR transport DSP loop so mute works immediately
/// even before a WASAPI session is re-acquired.
pub fn set_volume(core: &Core, volume: u8, mute: bool) -> bool {
    let pid = core.state().mic.lock().ok().and_then(|m| {
        if let Some(bridge) = m.sar.as_ref() {
            bridge.set_muted(mute);
        }
        m.pid
    });
    match pid {
        Some(pid) => volume::set_process_volume(pid, f32::from(volume.min(100)) / 100.0, mute),
        None => false,
    }
}

/// Re-routes the running mic stream output to `device_name` (or clears override when empty).
pub fn route_running_output(core: &Core, device_name: &str) -> bool {
    let pid = core.state().mic.lock().ok().and_then(|m| m.pid);
    let Some(pid) = pid else {
        if device_name.trim().is_empty() {
            routing::remove_scrcpy_registry_keys();
        }
        return false;
    };
    let Some(bin) = resolve_binary("scrcpy", None) else { return false };
    routing::route_process_audio(pid, &bin.display().to_string(), device_name)
}

/// Full shutdown cleanup: kills mic child, deletes registry routing overrides, tears down SAR.
pub fn shutdown(core: &Core) {
    MIC_STREAM_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    let _guard = SAR_LIFECYCLE.lock().ok();
    let (child, sar_bridge) = core
        .state()
        .mic
        .lock()
        .ok()
        .map(|mut m| {
            m.pid = None;
            m.serial = None;
            m.generation = m.generation.wrapping_add(1);
            (m.child.take(), m.sar.take())
        })
        .unwrap_or((None, None));
    if let Some(mut child) = child {
        let _ = child.start_kill();
    }
    routing::remove_scrcpy_registry_keys();
    drop(sar_bridge);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_and_presets() {
        let mut cfg = MicConfig::default();
        assert_eq!(cfg.audio_source, "mic");
        assert_eq!(cfg.matching_preset(), Some("bal-50"));
        for preset in MIC_PRESETS {
            cfg.apply_preset(preset);
            assert_eq!(cfg.matching_preset(), Some(preset.id));
        }
        assert_eq!(AUDIO_SOURCES.len(), 11);
        assert_eq!(AUDIO_CODECS.len(), 4);
    }

    #[test]
    fn build_mic_args_omits_bitrate_for_raw_and_flac() {
        let mut cfg = MicConfig::default();
        cfg.apply_preset(&MIC_PRESETS[0]); // 10ms RAW
        let args = build_mic_args(Some("R58M"), &cfg);
        assert!(args.starts_with(&["-s".to_string(), "R58M".to_string(), "--no-video".to_string()]));
        for flag in
            ["--no-window", "--require-audio", "--audio-codec=raw", "--audio-buffer=10", "--audio-output-buffer=5"]
        {
            assert!(args.iter().any(|a| a == flag), "missing {flag}");
        }
        assert!(!args.iter().any(|a| a.starts_with("--audio-bit-rate=")));

        cfg.apply_preset(&MIC_PRESETS[3]); // 120ms Hi-Fi (flac)
        let flac_args = build_mic_args(None, &cfg);
        assert!(!flac_args.iter().any(|a| a.starts_with("--audio-bit-rate=")));
    }

    #[test]
    fn build_mic_args_includes_all_switches_record_and_extra() {
        let cfg = MicConfig {
            audio_source: "mic-voice-communication".into(),
            audio_codec: "opus".into(),
            audio_buffer: 25,
            audio_output_buffer: 5,
            audio_bit_rate: 192_000,
            no_window: true,
            require_audio: true,
            stay_awake: true,
            turn_screen_off: true,
            audio_dup: true,
            power_off_on_close: true,
            record_file: Some("C:/tmp/my mic.opus".into()),
            extra_args: Some("--verbosity=debug \"--window-title=Mic Stream\"".into()),
            ..Default::default()
        };
        let args = build_mic_args(Some("192.168.1.50:5555"), &cfg);
        for flag in [
            "--no-video",
            "--no-window",
            "--stay-awake",
            "--turn-screen-off",
            "--power-off-on-close",
            "--require-audio",
            "--audio-source=mic-voice-communication",
            "--audio-codec=opus",
            "--audio-buffer=25",
            "--audio-output-buffer=5",
            "--audio-bit-rate=192000",
            "--audio-dup",
            "--record=C:/tmp/my mic.opus",
            "--verbosity=debug",
            "--window-title=Mic Stream",
        ] {
            assert!(args.iter().any(|a| a == flag), "missing {flag} in {args:?}");
        }
        let line = preview_mic_command_line(Some("192.168.1.50:5555"), &cfg);
        assert!(line.contains("\"--record=C:/tmp/my mic.opus\""));
    }

    #[test]
    fn record_extension_matches_codec() {
        let mut cfg = MicConfig::default();
        assert_eq!(cfg.record_extension(), "opus");
        cfg.audio_codec = "aac".into();
        assert_eq!(cfg.record_extension(), "m4a");
        cfg.audio_codec = "flac".into();
        assert_eq!(cfg.record_extension(), "flac");
        cfg.audio_codec = "raw".into();
        assert_eq!(cfg.record_extension(), "mkv");
    }
}
