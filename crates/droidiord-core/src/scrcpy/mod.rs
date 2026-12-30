//! Typed scrcpy session config + CLI argument builder + binary resolution.
//!
//! The config is decomposed into option groups (Video/Audio/Control/Device/
//! Window/App/Capture/Camera/Connection/Misc), the maintainable pattern from
//! flutter-scrcpygui. Field names serialize as camelCase, which keeps saved
//! presets and backups loadable unchanged.
//!
//! `to_args()` is checked against the fixtures in `tests/fixtures/parity.json`.
//! When you add a
//! flag: add the field here, emit it in `to_args()`, describe it in
//! [`crate::schema`], and extend a fixture.
//!
//! Design rule: only emit flags that differ from scrcpy's own defaults.
//! Flag surface = scrcpy 5.2 (`scrcpy --help`).

pub mod parse;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::RwLock;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScrcpyConfig {
    pub serial: Option<String>,
    pub video: VideoOptions,
    pub audio: AudioOptions,
    pub control: ControlOptions,
    pub device: DeviceOptions,
    pub window: WindowOptions,
    pub app: AppOptions,
    pub capture: CaptureOptions,
    pub camera: CameraOptions,
    pub connection: ConnectionOptions,
    pub misc: MiscOptions,
    /// Free-text passthrough for any flag the UI doesn't model yet
    /// (escrcpy's `scrcpyAppend`).
    pub extra_args: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VideoOptions {
    pub enabled: bool,
    pub max_size: Option<u32>,
    pub bit_rate: Option<String>, // e.g. "8M"
    pub max_fps: Option<u32>,
    pub codec: Option<String>, // h264 | h265 | av1 | vp8 | vp9
    pub encoder: Option<String>,
    pub hwdec: Option<String>, // scrcpy 5.0: auto | disabled | vaapi | d3d11va | videotoolbox
    pub display_id: Option<u32>,
    pub crop: Option<String>,
    pub angle: Option<f32>,
    pub orientation: Option<String>,
    pub capture_orientation: Option<String>,
    pub display_orientation: Option<String>,
    pub video_source: Option<String>,     // display | camera
    pub render_fit: Option<String>,       // letterbox | stretched | unscaled
    pub background_color: Option<String>, // #RGB or #RRGGBB
    pub min_size_alignment: Option<u32>,  // 1 | 2 | 4 | 8 | 16
    pub video_buffer: Option<u32>,        // --video-buffer=<ms>
    pub mtk_fix: bool,                    // MediaTek anti-blur: i-frame-interval=1
    pub codec_options: Option<String>,    // --video-codec-options
    pub no_playback: bool,                // --no-video-playback
    pub print_fps: bool,
    pub no_downsize_on_error: bool,
    pub ignore_encoder_constraints: bool, // scrcpy 4.1
    pub render_driver: Option<String>,
    pub no_mipmaps: bool,
}
impl Default for VideoOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            max_size: None,
            bit_rate: None,
            max_fps: None,
            codec: None,
            encoder: None,
            hwdec: None,
            display_id: None,
            crop: None,
            angle: None,
            orientation: None,
            capture_orientation: None,
            display_orientation: None,
            video_source: None,
            render_fit: None,
            background_color: None,
            min_size_alignment: None,
            video_buffer: None,
            mtk_fix: false,
            codec_options: None,
            no_playback: false,
            print_fps: false,
            no_downsize_on_error: false,
            ignore_encoder_constraints: false,
            render_driver: None,
            no_mipmaps: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AudioOptions {
    pub enabled: bool,
    pub codec: Option<String>, // opus | aac | flac | raw
    pub encoder: Option<String>,
    pub source: Option<String>, // output | playback | mic | ...
    pub bit_rate: Option<String>,
    pub audio_buffer: Option<u32>,  // --audio-buffer=<ms>
    pub output_buffer: Option<u32>, // --audio-output-buffer=<ms>
    pub dup: bool,                  // --audio-dup
    pub no_playback: bool,          // --no-audio-playback
    pub require_audio: bool,
    pub codec_options: Option<String>,
}
impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            enabled: true,
            codec: None,
            encoder: None,
            source: None,
            bit_rate: None,
            audio_buffer: None,
            output_buffer: None,
            dup: false,
            no_playback: false,
            require_audio: false,
            codec_options: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ControlOptions {
    pub no_control: bool,
    pub keyboard: Option<String>, // sdk | uhid | aoa | disabled
    pub mouse: Option<String>,
    pub gamepad: Option<String>,
    pub otg: bool,
    pub mouse_bind: Option<String>,
    pub no_mouse_hover: bool,
    pub no_key_repeat: bool,
    pub prefer_text: bool,
    pub raw_key_events: bool,
    pub shortcut_mod: Option<String>,
    pub no_clipboard_autosync: bool,
    pub legacy_paste: bool,
    pub push_target: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceOptions {
    pub stay_awake: bool,
    pub turn_screen_off: bool,
    pub show_touches: bool,
    pub power_off_on_close: bool,
    pub keep_active: bool,
    pub screen_off_timeout: Option<u32>,
    pub no_power_on: bool,
    pub no_cleanup: bool,
    pub disable_screensaver: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowOptions {
    pub title: Option<String>,
    pub borderless: bool,
    pub always_on_top: bool,
    pub fullscreen: bool,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub no_window_aspect_ratio_lock: bool,
    pub no_window: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppOptions {
    pub start_app: Option<String>,
    /// `--new-display[=WxH[/dpi]]` — empty string means "use the bare flag".
    pub new_display: Option<String>,
    /// Separate DPI override for --new-display (e.g. 160, 240, 320).
    pub display_dpi: Option<u32>,
    pub flex_display: bool,
    pub no_vd_system_decorations: bool,
    pub no_vd_destroy_content: bool,
    /// scrcpy 5.1+: custom virtual display name (`--vd-name=<name>`).
    pub vd_name: Option<String>,
    /// scrcpy 5.2+: mark virtual display eligible for Android 17+ desktop mode
    /// (incompatible with `--no-vd-system-decorations`).
    pub vd_desktop_mode: bool,
    pub display_ime_policy: Option<String>, // local | fallback | hide
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptureOptions {
    pub record_path: Option<String>,
    pub record_format: Option<String>, // mp4 | mkv | ...
    pub record_orientation: Option<String>,
    pub time_limit: Option<u32>,
    pub no_playback: bool, // --no-playback (record-only)
}

/// Camera source options (`--video-source=camera`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CameraOptions {
    pub enabled: bool,
    pub camera_id: Option<String>,
    pub facing: Option<String>, // front | back | external
    pub size: Option<String>,   // WxH
    pub ar: Option<String>,     // sensor | num:den | float
    pub fps: Option<u32>,
    pub high_speed: bool,
    pub torch: bool,
    pub zoom: Option<f32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConnectionOptions {
    pub tcpip: bool,
    pub tcpip_address: Option<String>,
    pub force_adb_forward: bool,
    pub tunnel_host: Option<String>,
    pub tunnel_port: Option<u16>,
    pub port: Option<String>, // "27183:27199"
    pub kill_adb_on_close: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MiscOptions {
    pub verbosity: Option<String>,
    pub pause_on_exit: Option<String>,
    pub no_terminal_title: bool,
    pub v4l2_sink: Option<String>,
    pub v4l2_buffer: Option<u32>,
}

/// `Some("")` counts as unset for string-valued flags (matches the TS `isSet`).
fn set(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|s| !s.is_empty())
}

impl ScrcpyConfig {
    /// Build the scrcpy argv (without the leading binary path or `-s <serial>`).
    pub fn to_args(&self) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        let v = &self.video;
        let au = &self.audio;
        let ct = &self.control;
        let d = &self.device;
        let w = &self.window;
        let app = &self.app;
        let cap = &self.capture;
        let cam = &self.camera;
        let cn = &self.connection;
        let m = &self.misc;

        // ---- Video ----
        if !v.enabled {
            a.push("--no-video".into());
        } else {
            if let Some(x) = v.max_size {
                a.push(format!("--max-size={x}"));
            }
            if let Some(x) = set(&v.bit_rate) {
                a.push(format!("--video-bit-rate={x}"));
            }
            if let Some(x) = v.max_fps {
                a.push(format!("--max-fps={x}"));
            }
            if let Some(x) = set(&v.codec) {
                a.push(format!("--video-codec={x}"));
            }
            if let Some(x) = set(&v.encoder) {
                a.push(format!("--video-encoder={x}"));
            }
            if let Some(x) = set(&v.hwdec) {
                a.push(format!("--hwdec={x}"));
            }
            if let Some(x) = v.display_id {
                a.push(format!("--display-id={x}"));
            }
            if let Some(x) = set(&v.crop) {
                a.push(format!("--crop={x}"));
            }
            if let Some(x) = v.angle {
                a.push(format!("--angle={x}"));
            }
            if let Some(x) = set(&v.orientation) {
                a.push(format!("--orientation={x}"));
            }
            if let Some(x) = set(&v.capture_orientation) {
                a.push(format!("--capture-orientation={x}"));
            }
            if let Some(x) = set(&v.display_orientation) {
                a.push(format!("--display-orientation={x}"));
            }
            if let Some(x) = set(&v.video_source) {
                a.push(format!("--video-source={x}"));
            }
            if let Some(x) = set(&v.render_fit) {
                a.push(format!("--render-fit={x}"));
            }
            if let Some(x) = set(&v.background_color) {
                a.push(format!("--background-color={x}"));
            }
            if let Some(x) = v.min_size_alignment {
                a.push(format!("--min-size-alignment={x}"));
            }
            if let Some(x) = v.video_buffer {
                a.push(format!("--video-buffer={x}"));
            }
            let mut codec_opts: Vec<String> = Vec::new();
            if v.mtk_fix {
                codec_opts.push("i-frame-interval=1".into());
            }
            if let Some(x) = set(&v.codec_options) {
                codec_opts.push(x.trim().to_string());
            }
            if !codec_opts.is_empty() {
                a.push(format!("--video-codec-options={}", codec_opts.join(",")));
            }
            if v.no_playback {
                a.push("--no-video-playback".into());
            }
            if v.print_fps {
                a.push("--print-fps".into());
            }
            if v.no_downsize_on_error {
                a.push("--no-downsize-on-error".into());
            }
            if v.ignore_encoder_constraints {
                a.push("--ignore-video-encoder-constraints".into());
            }
            if let Some(x) = set(&v.render_driver) {
                a.push(format!("--render-driver={x}"));
            }
            if v.no_mipmaps {
                a.push("--no-mipmaps".into());
            }
        }

        // ---- Audio ----
        if !au.enabled {
            a.push("--no-audio".into());
        } else {
            if let Some(x) = set(&au.codec) {
                a.push(format!("--audio-codec={x}"));
            }
            if let Some(x) = set(&au.encoder) {
                a.push(format!("--audio-encoder={x}"));
            }
            if let Some(x) = set(&au.source) {
                a.push(format!("--audio-source={x}"));
            }
            if let Some(x) = set(&au.bit_rate) {
                a.push(format!("--audio-bit-rate={x}"));
            }
            if let Some(x) = au.audio_buffer {
                a.push(format!("--audio-buffer={x}"));
            }
            if let Some(x) = au.output_buffer {
                a.push(format!("--audio-output-buffer={x}"));
            }
            if let Some(x) = set(&au.codec_options) {
                a.push(format!("--audio-codec-options={}", x.trim()));
            }
            if au.dup {
                a.push("--audio-dup".into());
            }
            if au.no_playback {
                a.push("--no-audio-playback".into());
            }
            if au.require_audio {
                a.push("--require-audio".into());
            }
        }

        // ---- Control / input ----
        // scrcpy rejects --keyboard/--mouse/--otg together with --no-control, so
        // the input flags are only emitted when control is enabled.
        if ct.no_control {
            a.push("--no-control".into());
        } else {
            if ct.otg {
                a.push("--otg".into());
            }
            if let Some(x) = set(&ct.keyboard) {
                a.push(format!("--keyboard={x}"));
            }
            if let Some(x) = set(&ct.mouse) {
                a.push(format!("--mouse={x}"));
            }
            if let Some(x) = set(&ct.gamepad) {
                a.push(format!("--gamepad={x}"));
            }
            if let Some(x) = set(&ct.mouse_bind) {
                a.push(format!("--mouse-bind={x}"));
            }
            if ct.no_mouse_hover {
                a.push("--no-mouse-hover".into());
            }
            if ct.no_key_repeat {
                a.push("--no-key-repeat".into());
            }
            if ct.prefer_text {
                a.push("--prefer-text".into());
            }
            if ct.raw_key_events {
                a.push("--raw-key-events".into());
            }
            if let Some(x) = set(&ct.shortcut_mod) {
                a.push(format!("--shortcut-mod={x}"));
            }
            if ct.no_clipboard_autosync {
                a.push("--no-clipboard-autosync".into());
            }
            if ct.legacy_paste {
                a.push("--legacy-paste".into());
            }
            if let Some(x) = set(&ct.push_target) {
                a.push(format!("--push-target={x}"));
            }
        }

        // ---- Device / power ----
        if d.stay_awake {
            a.push("--stay-awake".into());
        }
        if d.turn_screen_off {
            a.push("--turn-screen-off".into());
        }
        if d.show_touches {
            a.push("--show-touches".into());
        }
        if d.power_off_on_close {
            a.push("--power-off-on-close".into());
        }
        if d.keep_active {
            a.push("--keep-active".into());
        }
        if let Some(x) = d.screen_off_timeout {
            a.push(format!("--screen-off-timeout={x}"));
        }
        if d.no_power_on {
            a.push("--no-power-on".into());
        }
        if d.no_cleanup {
            a.push("--no-cleanup".into());
        }
        if d.disable_screensaver {
            a.push("--disable-screensaver".into());
        }

        // ---- Window ----
        if w.no_window {
            a.push("--no-window".into());
        } else {
            if let Some(x) = set(&w.title) {
                a.push(format!("--window-title={x}"));
            }
            if w.borderless {
                a.push("--window-borderless".into());
            }
            if w.always_on_top {
                a.push("--always-on-top".into());
            }
            if w.fullscreen {
                a.push("--fullscreen".into());
            }
            if w.no_window_aspect_ratio_lock {
                a.push("--no-window-aspect-ratio-lock".into());
            }
            if let Some(x) = w.x {
                a.push(format!("--window-x={x}"));
            }
            if let Some(x) = w.y {
                a.push(format!("--window-y={x}"));
            }
            if !app.flex_display {
                if let Some(x) = w.width {
                    a.push(format!("--window-width={x}"));
                }
                if let Some(x) = w.height {
                    a.push(format!("--window-height={x}"));
                }
            }
        }

        // ---- App / virtual display ----
        if let Some(nd) = &app.new_display {
            let value = if nd.is_empty() {
                // Bare flag or with DPI only.
                match app.display_dpi {
                    Some(dpi) => format!("/{dpi}"),
                    None => String::new(),
                }
            } else if let Some(dpi) = app.display_dpi {
                // If new_display has no DPI suffix, append it.
                if nd.contains('/') { nd.clone() } else { format!("{nd}/{dpi}") }
            } else {
                nd.clone()
            };
            if value.is_empty() {
                a.push("--new-display".into());
            } else {
                a.push(format!("--new-display={value}"));
            }
        }
        if app.flex_display {
            a.push("--flex-display".into());
        }
        if app.no_vd_system_decorations {
            a.push("--no-vd-system-decorations".into());
        }
        if app.no_vd_destroy_content {
            a.push("--no-vd-destroy-content".into());
        }
        if let Some(x) = set(&app.vd_name) {
            a.push(format!("--vd-name={x}"));
        }
        if app.vd_desktop_mode && !app.no_vd_system_decorations {
            a.push("--vd-desktop-mode".into());
        }
        if let Some(x) = set(&app.display_ime_policy) {
            a.push(format!("--display-ime-policy={x}"));
        }
        if let Some(x) = set(&app.start_app) {
            a.push(format!("--start-app={x}"));
        }

        // ---- Camera (--video-source=camera) ----
        if cam.enabled {
            if v.enabled && set(&v.video_source).is_none() {
                a.push("--video-source=camera".into());
            }
            if let Some(x) = set(&cam.camera_id) {
                a.push(format!("--camera-id={x}"));
            }
            if let Some(x) = set(&cam.facing) {
                a.push(format!("--camera-facing={x}"));
            }
            if let Some(x) = set(&cam.size) {
                a.push(format!("--camera-size={x}"));
            }
            if let Some(x) = set(&cam.ar) {
                a.push(format!("--camera-ar={x}"));
            }
            if let Some(x) = cam.fps {
                a.push(format!("--camera-fps={x}"));
            }
            if cam.high_speed {
                a.push("--camera-high-speed".into());
            }
            if cam.torch {
                a.push("--camera-torch".into());
            }
            if let Some(x) = cam.zoom {
                a.push(format!("--camera-zoom={x}"));
            }
        }

        // ---- Capture / record ----
        if let Some(x) = set(&cap.record_path) {
            a.push(format!("--record={x}"));
        }
        if let Some(x) = set(&cap.record_format) {
            a.push(format!("--record-format={x}"));
        }
        if let Some(x) = set(&cap.record_orientation) {
            a.push(format!("--record-orientation={x}"));
        }
        if let Some(x) = cap.time_limit {
            a.push(format!("--time-limit={x}"));
        }
        if cap.no_playback {
            a.push("--no-playback".into());
        }

        // ---- Connection ----
        if cn.tcpip {
            match set(&cn.tcpip_address) {
                Some(addr) => a.push(format!("--tcpip={addr}")),
                None => a.push("--tcpip".into()),
            }
        }
        if cn.force_adb_forward {
            a.push("--force-adb-forward".into());
        }
        if let Some(x) = set(&cn.tunnel_host) {
            a.push(format!("--tunnel-host={x}"));
        }
        if let Some(x) = cn.tunnel_port {
            a.push(format!("--tunnel-port={x}"));
        }
        if let Some(x) = set(&cn.port) {
            a.push(format!("--port={x}"));
        }
        if cn.kill_adb_on_close {
            a.push("--kill-adb-on-close".into());
        }

        // ---- Misc ----
        if let Some(x) = set(&m.verbosity) {
            a.push(format!("--verbosity={x}"));
        }
        if let Some(x) = set(&m.pause_on_exit) {
            a.push(format!("--pause-on-exit={x}"));
        }
        if m.no_terminal_title {
            a.push("--no-terminal-title".into());
        }
        if let Some(x) = set(&m.v4l2_sink) {
            a.push(format!("--v4l2-sink={x}"));
        }
        if let Some(x) = m.v4l2_buffer {
            a.push(format!("--v4l2-buffer={x}"));
        }

        // ---- Freeform passthrough ----
        if let Some(extra) = set(&self.extra_args) {
            a.extend(tokenize(extra));
        }

        a
    }
}

/// Quote-aware splitter for the freeform extra-args field (Scrcpy-GUI-Englezos'
/// `tokenizeCommand` correctness fix, important on Windows).
pub fn tokenize(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Where a resolved `scrcpy` or `adb` executable came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BinarySource {
    Custom,
    Managed,
    Bundled,
    Cwd,
    Path,
}

impl BinarySource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Custom => "Custom path",
            Self::Managed => "Managed install",
            Self::Bundled => "Bundled",
            Self::Cwd => "Working folder",
            Self::Path => "System PATH",
        }
    }
}

/// Folder or executable path set in Settings → scrcpy and adb; wins over every other tier.
static CUSTOM_BIN_DIR: RwLock<Option<String>> = RwLock::new(None);

/// Set (or clear, with `None` / empty) the user's custom scrcpy + adb folder or executable path.
pub fn set_custom_bin_dir(dir: Option<String>) {
    if let Ok(mut slot) = CUSTOM_BIN_DIR.write() {
        *slot = dir.filter(|d| !d.trim().is_empty());
    }
}

pub fn custom_bin_dir() -> Option<String> {
    CUSTOM_BIN_DIR.read().ok().and_then(|slot| slot.clone())
}

fn names_match(path: &std::path::Path, exe: &str) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
    if cfg!(windows) { name.eq_ignore_ascii_case(exe) } else { name == exe }
}

/// 5-tier binary resolution with source tag:
///   1. `custom_dir`, else the path from Settings, else `DROIDIORD_BIN_DIR`
///      (accepts either a folder OR a direct executable path such as `.../scrcpy.exe`,
///      resolving sibling binaries from its parent directory)
///   2. the managed install in the data directory (what the in-app installer writes)
///   3. `scrcpy-bin/` next to our own executable
///   4. `scrcpy-bin/` in the current working directory
///   5. system `PATH`
pub fn resolve_binary_with_source(name: &str, custom_dir: Option<&str>) -> Option<(PathBuf, BinarySource)> {
    let exe = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };

    let settings_dir = custom_bin_dir();
    let env_dir = brand::env_var("BIN_DIR");
    for entry in
        [custom_dir.filter(|d| !d.trim().is_empty()), settings_dir.as_deref(), env_dir.as_deref()].into_iter().flatten()
    {
        let raw = PathBuf::from(entry.trim());
        if raw.is_file() {
            if names_match(&raw, &exe) {
                return Some((raw, BinarySource::Custom));
            }
            if let Some(sibling) = raw.parent().map(|d| d.join(&exe))
                && sibling.is_file()
            {
                return Some((sibling, BinarySource::Custom));
            }
        } else {
            let p = raw.join(&exe);
            if p.is_file() {
                return Some((p, BinarySource::Custom));
            }
        }
    }

    let managed = crate::paths::managed_bin_dir().join(&exe);
    if managed.is_file() {
        return Some((managed, BinarySource::Managed));
    }

    if let Ok(self_exe) = std::env::current_exe()
        && let Some(parent) = self_exe.parent()
    {
        let p = parent.join(crate::paths::BIN_DIR_NAME).join(&exe);
        if p.is_file() {
            return Some((p, BinarySource::Bundled));
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        let p = cwd.join(crate::paths::BIN_DIR_NAME).join(&exe);
        if p.is_file() {
            return Some((p, BinarySource::Cwd));
        }
    }

    which(&exe).map(|p| (p, BinarySource::Path))
}

/// 5-tier binary resolution returning only the executable path.
pub fn resolve_binary(name: &str, custom_dir: Option<&str>) -> Option<PathBuf> {
    resolve_binary_with_source(name, custom_dir).map(|(p, _)| p)
}

fn which(exe: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(exe)).find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Case {
        name: String,
        config: ScrcpyConfig,
        expected: Vec<String>,
    }

    /// Expected arguments for sample configurations.
    const PARITY_FIXTURES: &str = include_str!("../../tests/fixtures/parity.json");

    #[test]
    fn parity_fixtures() {
        let cases: Vec<Case> = serde_json::from_str(PARITY_FIXTURES).expect("parity.json must parse");
        assert!(cases.len() >= 10, "fixture file looks truncated");
        for c in cases {
            assert_eq!(c.config.to_args(), c.expected, "fixture case: {}", c.name);
        }
    }

    #[test]
    fn omits_defaults() {
        // A fresh config should produce no flags (video+audio enabled by default).
        let cfg = ScrcpyConfig::default();
        assert!(cfg.to_args().is_empty());
    }

    #[test]
    fn builds_common_flags() {
        let mut cfg = ScrcpyConfig::default();
        cfg.video.max_size = Some(1024);
        cfg.video.bit_rate = Some("8M".into());
        cfg.audio.enabled = false;
        cfg.window.always_on_top = true;
        let args = cfg.to_args();
        assert!(args.iter().any(|a| a == "--max-size=1024"));
        assert!(args.iter().any(|a| a == "--video-bit-rate=8M"));
        assert!(args.iter().any(|a| a == "--no-audio"));
        assert!(args.iter().any(|a| a == "--always-on-top"));
    }

    #[test]
    fn empty_strings_are_unset() {
        let mut cfg = ScrcpyConfig::default();
        cfg.video.encoder = Some(String::new());
        cfg.window.title = Some(String::new());
        assert!(cfg.to_args().is_empty());
    }

    #[test]
    fn tokenize_respects_quotes() {
        let t = tokenize("--video-codec-options=\"profile=1,level=2\" --foo");
        assert_eq!(t, vec!["--video-codec-options=profile=1,level=2", "--foo"]);
    }

    #[test]
    fn old_preset_json_still_deserializes() {
        // A preset saved before the connection/misc groups existed.
        let json = r#"{"video":{"enabled":true,"maxSize":1080},"audio":{"enabled":false}}"#;
        let cfg: ScrcpyConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.to_args(), vec!["--max-size=1080", "--no-audio"]);
    }

    #[test]
    fn resolves_custom_folder_and_direct_executable_with_sibling() {
        let dir = std::env::temp_dir().join(format!("{}-bin-resolve-{}", brand::SLUG, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let scrcpy_name = if cfg!(windows) { "scrcpy.exe" } else { "scrcpy" };
        let adb_name = if cfg!(windows) { "adb.exe" } else { "adb" };
        let scrcpy_path = dir.join(scrcpy_name);
        let adb_path = dir.join(adb_name);
        std::fs::write(&scrcpy_path, b"bin").unwrap();
        std::fs::write(&adb_path, b"bin").unwrap();

        let dir_str = dir.to_string_lossy().to_string();
        assert_eq!(
            resolve_binary_with_source("scrcpy", Some(&dir_str)),
            Some((scrcpy_path.clone(), BinarySource::Custom))
        );
        assert_eq!(resolve_binary_with_source("adb", Some(&dir_str)), Some((adb_path.clone(), BinarySource::Custom)));

        let exe_str = scrcpy_path.to_string_lossy().to_string();
        assert_eq!(resolve_binary_with_source("scrcpy", Some(&exe_str)), Some((scrcpy_path, BinarySource::Custom)));
        assert_eq!(resolve_binary_with_source("adb", Some(&exe_str)), Some((adb_path, BinarySource::Custom)));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
