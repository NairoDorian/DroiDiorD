//! Every scrcpy flag as a descriptor, so the options panel is rendered
//! generically and adding a flag is one entry (escrcpy's preference model,
//! typed).
//!
//! `path` addresses a field of [`ScrcpyConfig`] in its camelCase JSON form
//! (`group.key`, or a top-level key). Reads and writes go through
//! `serde_json::Value`, so the schema never falls out of step with the struct:
//! a path that does not exist fails the `every_path_exists` test.

use crate::detect::DeviceCapabilities;
use crate::scrcpy::ScrcpyConfig;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FieldKind {
    Switch,
    /// `float`: parse as a decimal number.
    Number {
        float: bool,
        min: Option<f64>,
        max: Option<f64>,
    },
    Text,
    /// `numeric`: option values are written to the config as numbers.
    Select {
        numeric: bool,
    },
    Color,
}

/// Where a select gets device-specific options from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicSource {
    VideoEncoders,
    AudioEncoders,
    Displays,
    Cameras,
    Apps,
}

pub type Options = &'static [(&'static str, &'static str)];

#[derive(Debug, Clone, Copy)]
pub struct FieldDef {
    pub path: &'static str,
    pub label: &'static str,
    pub flag: &'static str,
    pub kind: FieldKind,
    pub tip: &'static str,
    pub placeholder: &'static str,
    pub options: Options,
    pub dynamic: Option<DynamicSource>,
    pub unit: &'static str,
    /// Hidden unless "Show advanced" is on.
    pub advanced: bool,
    /// Greyed out (still shown) when this returns true.
    pub disabled_when: Option<fn(&ScrcpyConfig) -> bool>,
    /// Spans both columns.
    pub wide: bool,
}

impl FieldDef {
    pub fn is_disabled(&self, config: &ScrcpyConfig) -> bool {
        self.disabled_when.is_some_and(|f| f(config))
    }

    /// Case-insensitive match on the label or the flag.
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        q.is_empty() || self.label.to_lowercase().contains(&q) || self.flag.to_lowercase().contains(&q)
    }

    /// The tooltip: flag, then the explanation.
    pub fn tooltip(&self) -> String {
        if self.tip.is_empty() { self.flag.to_string() } else { format!("{} · {}", self.flag, self.tip) }
    }
}

pub struct GroupDef {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub description: &'static str,
    pub fields: &'static [FieldDef],
}

const fn field(path: &'static str, label: &'static str, flag: &'static str, kind: FieldKind) -> FieldDef {
    FieldDef {
        path,
        label,
        flag,
        kind,
        tip: "",
        placeholder: "",
        options: &[],
        dynamic: None,
        unit: "",
        advanced: false,
        disabled_when: None,
        wide: false,
    }
}

const SWITCH: FieldKind = FieldKind::Switch;
const TEXT: FieldKind = FieldKind::Text;
const SELECT: FieldKind = FieldKind::Select { numeric: false };
const SELECT_NUM: FieldKind = FieldKind::Select { numeric: true };
const COLOR: FieldKind = FieldKind::Color;
const INT: FieldKind = FieldKind::Number { float: false, min: Some(0.0), max: None };
const SIGNED: FieldKind = FieldKind::Number { float: false, min: None, max: None };
const FLOAT: FieldKind = FieldKind::Number { float: true, min: None, max: None };
const PORT: FieldKind = FieldKind::Number { float: false, min: Some(0.0), max: Some(65535.0) };

impl FieldDef {
    const fn tip(mut self, tip: &'static str) -> Self {
        self.tip = tip;
        self
    }
    const fn hint(mut self, placeholder: &'static str) -> Self {
        self.placeholder = placeholder;
        self
    }
    const fn options(mut self, options: Options) -> Self {
        self.options = options;
        self
    }
    const fn dynamic(mut self, source: DynamicSource) -> Self {
        self.dynamic = Some(source);
        self
    }
    const fn unit(mut self, unit: &'static str) -> Self {
        self.unit = unit;
        self
    }
    const fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }
    const fn off_when(mut self, f: fn(&ScrcpyConfig) -> bool) -> Self {
        self.disabled_when = Some(f);
        self
    }
    const fn wide(mut self) -> Self {
        self.wide = true;
        self
    }
}

const ORIENTATIONS: Options = &[
    ("Default (0°)", ""),
    ("90°", "90"),
    ("180°", "180"),
    ("270°", "270"),
    ("Flip 0°", "flip0"),
    ("Flip 90°", "flip90"),
    ("Flip 180°", "flip180"),
    ("Flip 270°", "flip270"),
];

const INPUT_MODES: Options = &[
    ("Auto (scrcpy default)", ""),
    ("SDK: Android API injection", "sdk"),
    ("UHID: physical HID (works over Wi-Fi)", "uhid"),
    ("AOA: USB HID (no adb needed)", "aoa"),
    ("Disabled", "disabled"),
];

fn no_video(c: &ScrcpyConfig) -> bool {
    !c.video.enabled
}
fn no_audio(c: &ScrcpyConfig) -> bool {
    !c.audio.enabled
}
fn no_control(c: &ScrcpyConfig) -> bool {
    c.control.no_control
}
fn no_window(c: &ScrcpyConfig) -> bool {
    c.window.no_window
}
fn no_window_or_flex(c: &ScrcpyConfig) -> bool {
    c.window.no_window || c.app.flex_display
}
fn no_camera(c: &ScrcpyConfig) -> bool {
    !c.camera.enabled
}
fn no_tcpip(c: &ScrcpyConfig) -> bool {
    !c.connection.tcpip
}

pub const GROUPS: &[GroupDef] = &[
    GroupDef {
        id: "video",
        title: "Video & display",
        icon: "film",
        description: "",
        fields: &[
            field("video.enabled", "Video forwarding", "--no-video (when off)", SWITCH).tip("Turn off for audio-only sessions."),
            field("video.maxSize", "Max size", "--max-size", INT).unit("px").hint("Native").tip("Limit width and height (aspect ratio kept).").off_when(no_video),
            field("video.maxFps", "Max FPS", "--max-fps", INT).unit("fps").hint("Unlimited").off_when(no_video),
            field("video.bitRate", "Bit rate", "--video-bit-rate", TEXT).hint("8M").tip("K and M suffixes. Default 8M.").off_when(no_video),
            field("video.codec", "Codec", "--video-codec", SELECT).off_when(no_video).options(&[
                ("Default (H.264)", ""),
                ("H.264: lowest latency", "h264"),
                ("H.265 / HEVC: better quality", "h265"),
                ("AV1", "av1"),
                ("VP8", "vp8"),
                ("VP9", "vp9"),
            ]),
            field("video.encoder", "Encoder", "--video-encoder", SELECT).dynamic(DynamicSource::VideoEncoders).tip("Read from --list-encoders on the selected device.").off_when(no_video),
            field("video.hwdec", "Hardware decoding", "--hwdec", SELECT).off_when(no_video).tip("scrcpy 5: zero-copy hardware decoding on the computer.").options(&[
                ("Default (auto)", ""),
                ("auto: hardware, software fallback", "auto"),
                ("disabled: software only", "disabled"),
                ("d3d11va: Direct3D 11 (Windows)", "d3d11va"),
                ("videotoolbox: macOS", "videotoolbox"),
                ("vaapi: VA-API (Linux)", "vaapi"),
            ]),
            field("video.displayId", "Display", "--display-id", SELECT_NUM).dynamic(DynamicSource::Displays).tip("Multi-display devices: read from --list-displays.").off_when(no_video),
            field("video.orientation", "Orientation", "--orientation", SELECT).options(ORIENTATIONS).tip("Display and record orientation together.").off_when(no_video),
            field("video.videoBuffer", "Video buffer", "--video-buffer", INT).unit("ms").hint("0").tip("Adds latency to absorb jitter.").off_when(no_video),
            field("video.mtkFix", "MediaTek anti-blur fix", "--video-codec-options=i-frame-interval=1", SWITCH).tip("Stops bitrate collapse and blur on MediaTek chips (QtScrcpy).").off_when(no_video),
            field("video.crop", "Crop", "--crop", TEXT).hint("W:H:X:Y").advanced().off_when(no_video),
            field("video.angle", "Custom angle", "--angle", FLOAT).unit("°").hint("0").advanced().off_when(no_video),
            field("video.captureOrientation", "Capture orientation", "--capture-orientation", TEXT).hint("0 | @90 | flip180").advanced().tip("Prefix @ to lock to the natural orientation.").off_when(no_video),
            field("video.displayOrientation", "Display orientation", "--display-orientation", SELECT).options(ORIENTATIONS).advanced().off_when(no_video),
            field("video.renderFit", "Render fit", "--render-fit", SELECT).advanced().off_when(no_video).options(&[
                ("Default (letterbox)", ""),
                ("Letterbox", "letterbox"),
                ("Stretched", "stretched"),
                ("Unscaled", "unscaled"),
            ]),
            field("video.backgroundColor", "Background color", "--background-color", COLOR).hint("#222").advanced().off_when(no_video),
            field("video.renderDriver", "Render driver", "--render-driver", SELECT).advanced().off_when(no_video).options(&[
                ("Auto", ""),
                ("direct3d11 (Windows)", "direct3d11"),
                ("direct3d12 (Windows)", "direct3d12"),
                ("vulkan", "vulkan"),
                ("gpu (SDL3)", "gpu"),
                ("direct3d (legacy)", "direct3d"),
                ("opengl", "opengl"),
                ("opengles2", "opengles2"),
                ("metal (macOS)", "metal"),
                ("software", "software"),
            ]),
            field("video.minSizeAlignment", "Min size alignment", "--min-size-alignment", SELECT_NUM).advanced().off_when(no_video).options(&[
                ("Default (1)", ""),
                ("2", "2"),
                ("4", "4"),
                ("8", "8"),
                ("16", "16"),
            ]),
            field("video.codecOptions", "Codec options", "--video-codec-options", TEXT).hint("key[:type]=value,…").advanced().wide().off_when(no_video),
            field("video.printFps", "Print FPS counter", "--print-fps", SWITCH).advanced().off_when(no_video),
            field("video.noPlayback", "No video playback", "--no-video-playback", SWITCH).advanced().tip("Capture (for example record) without showing.").off_when(no_video),
            field("video.noDownsizeOnError", "No downsize on error", "--no-downsize-on-error", SWITCH).advanced().off_when(no_video),
            field("video.ignoreEncoderConstraints", "Ignore encoder constraints", "--ignore-video-encoder-constraints", SWITCH).advanced().tip("Use when the device reports wrong capabilities.").off_when(no_video),
            field("video.noMipmaps", "No mipmaps", "--no-mipmaps", SWITCH).advanced().off_when(no_video),
        ],
    },
    GroupDef {
        id: "audio",
        title: "Audio",
        icon: "volume",
        description: "",
        fields: &[
            field("audio.enabled", "Audio forwarding", "--no-audio (when off)", SWITCH).tip("Android 11+."),
            field("audio.codec", "Codec", "--audio-codec", SELECT).off_when(no_audio).options(&[
                ("Default (Opus)", ""),
                ("Opus", "opus"),
                ("AAC", "aac"),
                ("FLAC (lossless)", "flac"),
                ("Raw PCM", "raw"),
            ]),
            field("audio.encoder", "Encoder", "--audio-encoder", SELECT).dynamic(DynamicSource::AudioEncoders).off_when(no_audio),
            field("audio.source", "Source", "--audio-source", SELECT).off_when(no_audio).options(&[
                ("Default (output)", ""),
                ("output: device output (muted on device)", "output"),
                ("playback: app playback (keeps playing)", "playback"),
                ("mic", "mic"),
                ("mic-unprocessed", "mic-unprocessed"),
                ("mic-camcorder", "mic-camcorder"),
                ("mic-voice-recognition", "mic-voice-recognition"),
                ("mic-voice-communication", "mic-voice-communication"),
                ("voice-call", "voice-call"),
                ("voice-call-uplink", "voice-call-uplink"),
                ("voice-call-downlink", "voice-call-downlink"),
                ("voice-performance", "voice-performance"),
            ]),
            field("audio.bitRate", "Bit rate", "--audio-bit-rate", TEXT).hint("128K").off_when(no_audio),
            field("audio.audioBuffer", "Audio buffer", "--audio-buffer", INT).unit("ms").hint("50").tip("Lower is less latency and more risk of glitches.").off_when(no_audio),
            field("audio.dup", "Keep playing on the device", "--audio-dup", SWITCH).tip("Needs --audio-source=playback, Android 13+.").off_when(no_audio),
            field("audio.noPlayback", "No audio playback on computer", "--no-audio-playback", SWITCH).advanced().off_when(no_audio),
            field("audio.requireAudio", "Fail if audio unavailable", "--require-audio", SWITCH).advanced().off_when(no_audio),
            field("audio.outputBuffer", "SDL output buffer", "--audio-output-buffer", INT).unit("ms").hint("10").advanced().off_when(no_audio),
            field("audio.codecOptions", "Codec options", "--audio-codec-options", TEXT).hint("key[:type]=value,…").advanced().wide().off_when(no_audio),
        ],
    },
    GroupDef {
        id: "control",
        title: "Input & control",
        icon: "gamepad",
        description: "",
        fields: &[
            field("control.noControl", "Read-only (no control)", "--no-control", SWITCH).tip("Mirror without forwarding keyboard or mouse."),
            field("control.keyboard", "Keyboard mode", "--keyboard", SELECT).options(INPUT_MODES).off_when(no_control),
            field("control.mouse", "Mouse mode", "--mouse", SELECT).options(INPUT_MODES).off_when(no_control),
            field("control.gamepad", "Gamepad mode", "--gamepad", SELECT).off_when(no_control).options(&[
                ("Disabled (default)", ""),
                ("UHID", "uhid"),
                ("AOA (USB only)", "aoa"),
            ]),
            field("control.otg", "OTG mode (no adb, USB HID only)", "--otg", SWITCH).tip("Keyboard and mouse as if plugged into the phone. No mirroring.").off_when(no_control),
            field("control.noClipboardAutosync", "Disable clipboard sync", "--no-clipboard-autosync", SWITCH).off_when(no_control),
            field("control.shortcutMod", "Shortcut modifier", "--shortcut-mod", TEXT).hint("lalt,lsuper").advanced().off_when(no_control),
            field("control.mouseBind", "Mouse bindings", "--mouse-bind", TEXT).hint("bhsn:++++").advanced().tip("Right, middle, 4th, 5th click: + forward, - ignore, b back, h home, s app switch, n notifications.").off_when(no_control),
            field("control.pushTarget", "Drag-and-drop push target", "--push-target", TEXT).hint("/sdcard/Download/").advanced().off_when(no_control),
            field("control.preferText", "Prefer text events", "--prefer-text", SWITCH).advanced().tip("Fixes special characters; breaks WASD in games.").off_when(no_control),
            field("control.rawKeyEvents", "Raw key events", "--raw-key-events", SWITCH).advanced().off_when(no_control),
            field("control.noKeyRepeat", "No key repeat", "--no-key-repeat", SWITCH).advanced().off_when(no_control),
            field("control.noMouseHover", "No mouse hover", "--no-mouse-hover", SWITCH).advanced().off_when(no_control),
            field("control.legacyPaste", "Legacy paste", "--legacy-paste", SWITCH).advanced().off_when(no_control),
        ],
    },
    GroupDef {
        id: "device",
        title: "Device & power",
        icon: "battery",
        description: "",
        fields: &[
            field("device.turnScreenOff", "Turn phone screen off", "--turn-screen-off", SWITCH),
            field("device.stayAwake", "Stay awake (while plugged in)", "--stay-awake", SWITCH),
            field("device.keepActive", "Keep active (simulate activity)", "--keep-active", SWITCH),
            field("device.showTouches", "Show touches", "--show-touches", SWITCH),
            field("device.powerOffOnClose", "Power off screen on close", "--power-off-on-close", SWITCH),
            field("device.screenOffTimeout", "Screen-off timeout", "--screen-off-timeout", INT).unit("s").hint("Device default").advanced(),
            field("device.disableScreensaver", "Disable computer screensaver", "--disable-screensaver", SWITCH).advanced(),
            field("device.noPowerOn", "Don't power on at start", "--no-power-on", SWITCH).advanced(),
            field("device.noCleanup", "No cleanup on exit", "--no-cleanup", SWITCH).advanced().tip("Leave the server and device state as they are."),
        ],
    },
    GroupDef {
        id: "window",
        title: "Window",
        icon: "app-window",
        description: "",
        fields: &[
            field("window.title", "Window title", "--window-title", TEXT).hint("scrcpy").off_when(no_window),
            field("window.alwaysOnTop", "Always on top", "--always-on-top", SWITCH).off_when(no_window),
            field("window.borderless", "Borderless", "--window-borderless", SWITCH).off_when(no_window),
            field("window.fullscreen", "Start fullscreen", "--fullscreen", SWITCH).off_when(no_window),
            field("window.noWindowAspectRatioLock", "Free resize (no aspect lock)", "--no-window-aspect-ratio-lock", SWITCH).off_when(no_window),
            field("window.x", "X", "--window-x", SIGNED).hint("auto").advanced().off_when(no_window),
            field("window.y", "Y", "--window-y", SIGNED).hint("auto").advanced().off_when(no_window),
            field("window.width", "Width", "--window-width", INT).unit("px").hint("auto").advanced().tip("Off while --flex-display is on.").off_when(no_window_or_flex),
            field("window.height", "Height", "--window-height", INT).unit("px").hint("auto").advanced().tip("Off while --flex-display is on.").off_when(no_window_or_flex),
            field("window.noWindow", "Headless (no window)", "--no-window", SWITCH).advanced().tip("Record or control without any window."),
        ],
    },
    GroupDef {
        id: "app",
        title: "App & virtual display",
        icon: "monitor",
        description: "Launch an app, optionally on a new virtual display. The Desktop tab has a richer launcher.",
        fields: &[
            field("app.startApp", "Start app", "--start-app", TEXT).dynamic(DynamicSource::Apps).hint("com.package, ?name or +package").wide().tip("? searches by name, + force-stops first."),
            field("app.newDisplay", "New virtual display", "--new-display", TEXT).hint("1920x1080 (empty = main display size)"),
            field("app.displayDpi", "Virtual display DPI", "--new-display=…/dpi", INT).hint("Main display DPI"),
            field("app.flexDisplay", "Flex display (follow window size)", "--flex-display", SWITCH),
            field("app.noVdSystemDecorations", "No system decorations", "--no-vd-system-decorations", SWITCH).advanced(),
            field("app.noVdDestroyContent", "Keep apps on close (move to main)", "--no-vd-destroy-content", SWITCH).advanced(),
            field("app.vdName", "Virtual display name", "--vd-name", TEXT).hint("scrcpy").advanced().tip("scrcpy 5.1+."),
            field("app.vdDesktopMode", "Android 17+ desktop mode", "--vd-desktop-mode", SWITCH).advanced().tip("scrcpy 5.2+; ignored when No system decorations is enabled."),
            field("app.displayImePolicy", "IME policy", "--display-ime-policy", SELECT).advanced().options(&[
                ("Default", ""),
                ("local", "local"),
                ("fallback", "fallback"),
                ("hide", "hide"),
            ]),
        ],
    },
    GroupDef {
        id: "camera",
        title: "Camera",
        icon: "camera",
        description: "Mirror a camera instead of the screen (Android 12+).",
        fields: &[
            field("camera.enabled", "Camera mode", "--video-source=camera", SWITCH),
            field("camera.cameraId", "Camera", "--camera-id", SELECT).dynamic(DynamicSource::Cameras).off_when(no_camera),
            field("camera.facing", "Facing", "--camera-facing", SELECT).off_when(no_camera).options(&[
                ("Any", ""),
                ("Front", "front"),
                ("Back", "back"),
                ("External", "external"),
            ]),
            field("camera.size", "Capture size", "--camera-size", TEXT).hint("1920x1080").off_when(no_camera),
            field("camera.fps", "FPS", "--camera-fps", INT).hint("30").off_when(no_camera),
            field("camera.ar", "Aspect ratio", "--camera-ar", TEXT).hint("sensor | 16:9 | 1.6").advanced().off_when(no_camera),
            field("camera.zoom", "Initial zoom", "--camera-zoom", FLOAT).hint("1").advanced().off_when(no_camera),
            field("camera.torch", "Torch on", "--camera-torch", SWITCH).off_when(no_camera),
            field("camera.highSpeed", "High-speed mode", "--camera-high-speed", SWITCH).advanced().off_when(no_camera),
        ],
    },
    GroupDef {
        id: "capture",
        title: "Recording",
        icon: "circle",
        description: "Use the Record toggle for a timestamped file in Videos, or set a path here.",
        fields: &[
            field("capture.recordPath", "Record to file", "--record", TEXT).hint("C:\\Videos\\phone.mp4").wide(),
            field("capture.recordFormat", "Format", "--record-format", SELECT).options(&[
                ("From extension", ""),
                ("mp4", "mp4"),
                ("mkv", "mkv"),
                ("m4a (audio)", "m4a"),
                ("mka (audio)", "mka"),
                ("opus (audio)", "opus"),
                ("aac (audio)", "aac"),
                ("flac (audio)", "flac"),
                ("wav (audio)", "wav"),
            ]),
            field("capture.timeLimit", "Time limit", "--time-limit", INT).unit("s").hint("None"),
            field("capture.recordOrientation", "Record orientation", "--record-orientation", SELECT).advanced().options(&[
                ("Default", ""),
                ("90°", "90"),
                ("180°", "180"),
                ("270°", "270"),
            ]),
            field("capture.noPlayback", "Record only (no playback)", "--no-playback", SWITCH).advanced(),
        ],
    },
    GroupDef {
        id: "connection",
        title: "Connection & adb",
        icon: "plug",
        description: "",
        fields: &[
            field("connection.tcpip", "Auto TCP/IP (switch USB device to Wi-Fi)", "--tcpip", SWITCH).tip("scrcpy finds the device IP, enables tcpip and connects."),
            field("connection.tcpipAddress", "TCP/IP address", "--tcpip=", TEXT).hint("192.168.1.20:5555 (+ip forces reconnect)").off_when(no_tcpip),
            field("connection.killAdbOnClose", "Kill adb on close", "--kill-adb-on-close", SWITCH).advanced(),
            field("connection.forceAdbForward", "Force adb forward", "--force-adb-forward", SWITCH).advanced(),
            field("connection.tunnelHost", "Tunnel host", "--tunnel-host", TEXT).hint("localhost").advanced(),
            field("connection.tunnelPort", "Tunnel port", "--tunnel-port", PORT).hint("0").advanced(),
            field("connection.port", "Client port range", "--port", TEXT).hint("27183:27199").advanced(),
        ],
    },
    GroupDef {
        id: "misc",
        title: "Advanced & passthrough",
        icon: "flask",
        description: "",
        fields: &[
            field("extraArgs", "Extra arguments", "(appended verbatim)", TEXT).hint("--any-flag=value \"quoted value\"").wide().tip("Anything not modelled above. Quote-aware."),
            field("misc.verbosity", "Log verbosity", "--verbosity", SELECT).options(&[
                ("Default (info)", ""),
                ("verbose", "verbose"),
                ("debug", "debug"),
                ("info", "info"),
                ("warn", "warn"),
                ("error", "error"),
            ]),
            field("misc.pauseOnExit", "Pause on exit", "--pause-on-exit", SELECT).advanced().options(&[
                ("Default (false)", ""),
                ("true", "true"),
                ("false", "false"),
                ("if-error", "if-error"),
            ]),
            field("misc.noTerminalTitle", "No terminal title update", "--no-terminal-title", SWITCH).advanced(),
            field("misc.v4l2Sink", "V4L2 sink (Linux)", "--v4l2-sink", TEXT).hint("/dev/video2").advanced(),
            field("misc.v4l2Buffer", "V4L2 buffer (Linux)", "--v4l2-buffer", INT).unit("ms").hint("0").advanced(),
        ],
    },
];

/// Groups collapsed until the user opens them.
pub const DEFAULT_COLLAPSED: [&str; 4] = ["connection", "misc", "camera", "window"];

fn pointer(path: &str) -> String {
    format!("/{}", path.replace('.', "/"))
}

/// The JSON value at `path` (`Null` when unset).
pub fn get(config: &ScrcpyConfig, path: &str) -> Value {
    serde_json::to_value(config).ok().and_then(|v| v.pointer(&pointer(path)).cloned()).unwrap_or(Value::Null)
}

/// A copy of `config` with `path` set to `value` (`Null` unsets it). A value
/// of the wrong type leaves the config unchanged.
pub fn set(config: &ScrcpyConfig, path: &str, value: Value) -> ScrcpyConfig {
    let Ok(mut root) = serde_json::to_value(config) else { return config.clone() };
    let (parent, key) = match path.split_once('.') {
        Some((group, key)) => (root.get_mut(group), key),
        None => (Some(&mut root), path),
    };
    let Some(Value::Object(map)) = parent else { return config.clone() };
    map.insert(key.to_string(), value);
    serde_json::from_value(root).unwrap_or_else(|_| config.clone())
}

pub fn get_bool(config: &ScrcpyConfig, path: &str) -> bool {
    get(config, path).as_bool().unwrap_or(false)
}

/// The value as text for an input box: empty when unset.
pub fn get_text(config: &ScrcpyConfig, path: &str) -> String {
    match get(config, path) {
        Value::Null => String::new(),
        Value::String(s) => s,
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// Parse what the user typed for `field` into a JSON value. Empty text unsets
/// the field; text that is not a number for a number field is `None` (ignore).
pub fn parse_input(field: &FieldDef, text: &str) -> Option<Value> {
    let text = text.trim();
    if text.is_empty() {
        return Some(Value::Null);
    }
    match field.kind {
        FieldKind::Switch => text.parse::<bool>().ok().map(Value::Bool),
        FieldKind::Number { float, min, max } => {
            let n: f64 = text.parse().ok()?;
            if !n.is_finite() {
                return None;
            }
            let n = min.map_or(n, |m| n.max(m));
            let n = max.map_or(n, |m| n.min(m));
            if float { serde_json::Number::from_f64(n).map(Value::Number) } else { Some(Value::from(n.round() as i64)) }
        }
        FieldKind::Select { numeric: true } => text.parse::<i64>().ok().map(Value::from),
        FieldKind::Select { numeric: false } | FieldKind::Text | FieldKind::Color => {
            Some(Value::String(text.to_string()))
        }
    }
}

/// How many fields of `group` emit a flag now (for the group badge).
pub fn active_field_count(group: &GroupDef, config: &ScrcpyConfig) -> usize {
    group
        .fields
        .iter()
        .filter(|f| {
            let value = get(config, f.path);
            match f.kind {
                // `enabled` switches are on by default; they count when turned off.
                FieldKind::Switch if f.path.ends_with(".enabled") && f.path != "camera.enabled" => {
                    value == Value::Bool(false)
                }
                FieldKind::Switch => value == Value::Bool(true),
                _ => !matches!(value, Value::Null) && value != Value::String(String::new()),
            }
        })
        .count()
}

/// Options for a select: the static ones, else one default entry; then the
/// current value if the device did not report it (so a preset made on another
/// device stays selectable); then what the device reported.
pub fn select_options(
    field: &FieldDef,
    caps: Option<&DeviceCapabilities>,
    config: &ScrcpyConfig,
) -> Vec<(String, String)> {
    let mut options: Vec<(String, String)> =
        field.options.iter().map(|(label, value)| (label.to_string(), value.to_string())).collect();
    let Some(source) = field.dynamic else { return options };
    let detected = dynamic_options(source, caps, config);
    if options.is_empty() {
        let label = if detected.is_empty() { "Default (probe the device for options)" } else { "Default (auto)" };
        options.push((label.to_string(), String::new()));
    }
    let current = get_text(config, field.path);
    if !current.is_empty()
        && !detected.iter().any(|(_, v)| *v == current)
        && !options.iter().any(|(_, v)| *v == current)
    {
        options.push((format!("{current} (current)"), current));
    }
    options.extend(detected);
    options
}

/// Device-reported options for `source`.
pub fn dynamic_options(
    source: DynamicSource,
    caps: Option<&DeviceCapabilities>,
    config: &ScrcpyConfig,
) -> Vec<(String, String)> {
    let Some(caps) = caps else { return Vec::new() };
    let encoders = |list: Option<&Vec<crate::scrcpy::parse::EncoderInfo>>, codec: Option<&str>| {
        list.map(|all| {
            all.iter()
                .filter(|e| codec.is_none_or(|c| c.is_empty() || e.codec == c))
                .map(|e| (format!("{} ({})", e.encoder, e.codec), e.encoder.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    };
    match source {
        DynamicSource::VideoEncoders => {
            encoders(caps.encoders.as_ref().map(|e| &e.video), config.video.codec.as_deref())
        }
        DynamicSource::AudioEncoders => {
            encoders(caps.encoders.as_ref().map(|e| &e.audio), config.audio.codec.as_deref())
        }
        DynamicSource::Displays => {
            caps.displays.iter().flatten().map(|id| (format!("Display {id}"), id.to_string())).collect()
        }
        DynamicSource::Cameras => caps
            .cameras
            .iter()
            .flatten()
            .map(|c| {
                let facing = if c.facing.is_empty() { "camera" } else { c.facing.as_str() };
                let mut label = format!("{} · {facing}", c.id);
                if !c.size.is_empty() {
                    label.push_str(&format!(" · {}", c.size));
                }
                if !c.fps.is_empty() {
                    let fps: Vec<String> = c.fps.iter().map(u32::to_string).collect();
                    label.push_str(&format!(" · {} fps", fps.join("/")));
                }
                (label, c.id.clone())
            })
            .collect(),
        DynamicSource::Apps => caps.apps.iter().flatten().map(|a| (a.name.clone(), a.package_name.clone())).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_path_exists() {
        // `ScrcpyConfig::default()` serializes every field (Options as null),
        // so every schema path must resolve to a key of that JSON.
        let json = serde_json::to_value(ScrcpyConfig::default()).unwrap();
        for group in GROUPS {
            for f in group.fields {
                assert!(json.pointer(&pointer(f.path)).is_some(), "schema path {} is not a config field", f.path);
            }
        }
    }

    #[test]
    fn set_and_get_round_trip() {
        let c = set(&ScrcpyConfig::default(), "video.maxSize", Value::from(1080));
        assert_eq!(c.video.max_size, Some(1080));
        assert_eq!(get_text(&c, "video.maxSize"), "1080");
        let c = set(&c, "video.maxSize", Value::Null);
        assert_eq!(c.video.max_size, None);
        let c = set(&c, "extraArgs", Value::String("--foo".into()));
        assert_eq!(c.extra_args.as_deref(), Some("--foo"));
    }

    #[test]
    fn wrong_types_are_ignored() {
        let base = ScrcpyConfig::default();
        let c = set(&base, "video.maxSize", Value::String("big".into()));
        assert_eq!(c, base);
    }

    #[test]
    fn parses_numbers_with_bounds() {
        let port = GROUPS.iter().flat_map(|g| g.fields).find(|f| f.path == "connection.tunnelPort").unwrap();
        assert_eq!(parse_input(port, "70000"), Some(Value::from(65535)));
        assert_eq!(parse_input(port, ""), Some(Value::Null));
        assert_eq!(parse_input(port, "abc"), None);
    }

    #[test]
    fn counts_active_fields() {
        let video = &GROUPS[0];
        let mut c = ScrcpyConfig::default();
        assert_eq!(active_field_count(video, &c), 0);
        c.video.enabled = false;
        c.video.max_fps = Some(60);
        assert_eq!(active_field_count(video, &c), 2);
    }

    #[test]
    fn disabled_rules_follow_the_config() {
        let fps = GROUPS[0].fields.iter().find(|f| f.path == "video.maxFps").unwrap();
        let mut c = ScrcpyConfig::default();
        assert!(!fps.is_disabled(&c));
        c.video.enabled = false;
        assert!(fps.is_disabled(&c));
    }
}
