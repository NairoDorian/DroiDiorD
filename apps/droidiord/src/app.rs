//! The root view: all app state, the backend event pump, and the actions the
//! tabs share. Rendering lives in `ui/`, one module per area, as `impl DroidApp` blocks.

use crate::updates::UpdatePhase;
use droidiord_core::adb::Device;
use droidiord_core::apps::{AndroidUser, InstalledApp};
use droidiord_core::desktop::{DEFAULT_SHELL, DesktopShell};
use droidiord_core::detect::DeviceCapabilities;
use droidiord_core::device::DeviceTelemetry;
use droidiord_core::dex::DexWindow;
use droidiord_core::discovery::{DiscoveredDevice, PairingEvent, PairingStage, QrPairing};
use droidiord_core::fallback::{self, Fallback};
use droidiord_core::friendly;
use droidiord_core::hotkeys::Hotkey;
use droidiord_core::logbook::{Level, Logbook};
use droidiord_core::logcat::{LogcatBuffer, LogcatHandle, LogcatLevel};
use droidiord_core::presets::{self, DeviceProfile, Preset};
use droidiord_core::reconnect::{ReconnectAction, ReconnectSchedule};
use droidiord_core::scrcpy::{self, ScrcpyConfig};
use droidiord_core::store::{HistoryEntry, Store};
use droidiord_core::system::ToolInfo;
use droidiord_core::{Core, CoreEvent, schema};
use droidiord_update::BuildFacts;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::command::CommandState;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::{App, AppContext as _, Context, Entity, FocusHandle, Image, KeyBinding, Subscription, Task, Window};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;

/// Key context of the root view.
pub const KEY_CONTEXT: &str = "DroidApp";

/// Start of the log line written when a mirror session exits.
const EXIT_LINE: &str = "scrcpy exited with code";

gpui_kit::actions!(
    droidiord,
    [
        StartMirror,
        StopMirror,
        TakeScreenshot,
        ToggleLogs,
        OpenSettings,
        TogglePalette,
        ToggleDesktopMode,
        NextPane,
        SnapPaneLeft,
        SnapPaneRight,
        SnapPaneMaximize,
        SnapPaneRestore,
        ToggleSidebar,
        TabMirror,
        TabDesktop,
        TabApps,
        TabFiles,
        TabWall,
        TabAudio,
        TabSettings
    ]
);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        // Tab belongs to the Android app on a phone screen, not to the kit's focus cycling.
        KeyBinding::new("tab", gpui_kit::NoAction, Some(crate::phone_window::KEY_CONTEXT)),
        KeyBinding::new("shift-tab", gpui_kit::NoAction, Some(crate::phone_window::KEY_CONTEXT)),
        KeyBinding::new("alt-`", NextPane, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-shift-left", SnapPaneLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-shift-right", SnapPaneRight, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-shift-up", SnapPaneMaximize, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-shift-down", SnapPaneRestore, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-m", StartMirror, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-x", StopMirror, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-s", TakeScreenshot, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-`", ToggleLogs, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-,", OpenSettings, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-k", TogglePalette, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-p", TogglePalette, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-shift-d", ToggleDesktopMode, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-b", ToggleSidebar, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-1", TabMirror, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-2", TabDesktop, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-3", TabApps, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-4", TabFiles, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-5", TabWall, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-6", TabAudio, Some(KEY_CONTEXT)),
        KeyBinding::new("ctrl-7", TabSettings, Some(KEY_CONTEXT)),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Mirror,
    Desktop,
    Apps,
    Files,
    Wall,
    Audio,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Mirror, Tab::Desktop, Tab::Apps, Tab::Files, Tab::Wall, Tab::Audio, Tab::Settings];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Mirror => "Mirror",
            Tab::Desktop => "Desktop",
            Tab::Apps => "Apps",
            Tab::Files => "Files",
            Tab::Wall => "Device wall",
            Tab::Audio => "Audio / Mic",
            Tab::Settings => "Settings",
        }
    }

    pub fn icon(self) -> gpui_kit::assets::IconName {
        use gpui_kit::assets::IconName;
        match self {
            Tab::Mirror => IconName::MonitorPlay,
            Tab::Desktop => IconName::LayoutDashboard,
            Tab::Apps => IconName::LayoutGrid,
            Tab::Files => IconName::FolderOpen,
            Tab::Wall => IconName::Grid2x2,
            Tab::Audio => IconName::Mic,
            Tab::Settings => IconName::Settings,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WirelessTab {
    Connect,
    Qr,
    Code,
    Scan,
    Usb,
}

impl WirelessTab {
    pub const ALL: [WirelessTab; 5] =
        [WirelessTab::Connect, WirelessTab::Qr, WirelessTab::Code, WirelessTab::Scan, WirelessTab::Usb];

    pub fn label(self) -> &'static str {
        match self {
            WirelessTab::Connect => "Connect",
            WirelessTab::Qr => "QR",
            WirelessTab::Code => "Code",
            WirelessTab::Scan => "Scan",
            WirelessTab::Usb => "USB→Wi-Fi",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogDockTab {
    App,
    Logcat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    SavePreset,
    RenamePreset(String),
    NewFolder,
    RenameFolder(String),
    /// Text for a phone notification's reply button (through the companion app).
    Reply {
        serial: String,
        key: String,
        index: usize,
    },
    /// New name for a file or folder on the phone (Files tab).
    RenamePhoneFile {
        serial: String,
        path: String,
    },
    /// Name of a new folder inside `dir` on the phone (Files tab).
    NewPhoneFolder {
        serial: String,
        dir: String,
    },
}

/// Text boxes owned by the root view.
pub struct Inputs {
    pub ip: Entity<InputState>,
    pub port: Entity<InputState>,
    pub pair_address: Entity<InputState>,
    pub pair_code: Entity<InputState>,
    pub modal_name: Entity<InputState>,
    pub log_search: Entity<InputState>,
    pub logcat_search: Entity<InputState>,
    pub app_search: Entity<InputState>,
    pub files_search: Entity<InputState>,
    pub alias: Entity<InputState>,
    pub encoder_override: Entity<InputState>,
    pub shell_command: Entity<InputState>,
    pub options_filter: Entity<InputState>,
    pub bin_dir: Entity<InputState>,
    pub console_args: Entity<InputState>,
    pub mic_virtual_name: Entity<InputState>,
    pub mic_buffer: Entity<InputState>,
    pub mic_output_buffer: Entity<InputState>,
    pub mic_record_file: Entity<InputState>,
    pub mic_extra_args: Entity<InputState>,
}

pub struct DroidApp {
    pub core: Core,
    pub store: Arc<Store>,
    pub build: BuildFacts,
    pub focus: FocusHandle,

    // Devices.
    pub devices: Vec<Device>,
    pub selected: Option<String>,
    pub running: HashSet<String>,
    pub profiles: HashMap<String, DeviceProfile>,
    pub telemetry: HashMap<String, DeviceTelemetry>,
    pub perf_watch: bool,
    pub perf_history: HashMap<String, std::collections::VecDeque<droidiord_core::perf::DevicePerf>>,
    pub perf_inflight: HashSet<String>,
    pub caps: HashMap<String, DeviceCapabilities>,
    pub probing: HashSet<String>,
    pub device_apps: HashMap<String, Vec<InstalledApp>>,
    pub device_users: HashMap<String, Vec<AndroidUser>>,
    pub selected_user: HashMap<String, u32>,
    pub apps_loading: HashSet<String>,

    // Session.
    pub config: ScrcpyConfig,
    pub last_started: HashMap<String, ScrcpyConfig>,
    /// Fallback steps taken since the user's launch, saved once a session on them ran.
    pub fallbacks: HashMap<String, Vec<Fallback>>,
    pub started_at: HashMap<String, Instant>,
    pub record_quick: bool,
    pub presets: Vec<Preset>,
    pub selected_preset: Option<String>,
    pub preset_dirty: bool,
    pub history: Vec<HistoryEntry>,
    pub reconnect: ReconnectSchedule,
    pub auto_launched: HashSet<String>,

    // Tools.
    pub scrcpy_info: Option<ToolInfo>,
    pub adb_info: Option<ToolInfo>,
    pub download: Option<(String, u8)>,
    pub tools_update: Option<droidiord_core::binaries::ToolsUpdate>,
    pub auto_update_scrcpy: bool,

    // Wireless.
    pub wireless_open: bool,
    pub wireless_tab: WirelessTab,
    pub wireless_error: Option<String>,
    pub qr: Option<Arc<QrPairing>>,
    pub pairing: Option<PairingEvent>,
    pub discovered: Vec<DiscoveredDevice>,
    /// Emulators, WSA and stopped AVDs on this PC (`discovery::this_pc`).
    pub this_pc: droidiord_core::discovery::ThisPc,
    /// AVDs started recently (suppressed from "On this PC" while booting).
    pub starting_avds: HashMap<String, Instant>,

    // Layout.
    pub tab: Tab,
    pub busy: HashSet<&'static str>,
    pub modal: Option<Modal>,
    /// The command palette (Ctrl+K).
    pub palette: Entity<CommandState>,
    pub palette_open: bool,
    /// The tray icon, where the OS has one; the main window's native handle; whether it is shown.
    pub tray: Option<crate::tray::Tray>,
    pub hwnd: Option<isize>,
    pub window_shown: bool,
    pub main_window_visible: bool,
    pub last_deactivated: Option<Instant>,
    pub logs: Logbook,
    pub log_open: bool,
    pub log_tab: LogDockTab,
    pub log_level: Option<Level>,
    pub logcat: LogcatBuffer,
    pub logcat_serial: Option<String>,
    pub logcat_handle: Option<LogcatHandle>,
    pub logcat_paused: bool,
    pub logcat_level: Option<LogcatLevel>,
    pub sidebar_open: bool,
    pub desk_side_open: bool,
    pub desk_drawer_open: bool,
    pub start_show_system: bool,
    pub show_advanced: bool,
    pub collapsed: HashSet<String>,
    pub overrides_open: bool,

    // Desktop mode.
    pub shell: DesktopShell,
    pub dex_windows: Vec<DexWindow>,
    pub dex_launches: HashMap<String, Vec<droidiord_core::dex::DexLaunch>>,
    pub macros: Vec<droidiord_core::macros::TouchMacro>,
    /// Open windows of the built-in engine.
    pub app_windows: Vec<crate::phone_window::AppWindow>,
    /// Desktop side panel: each device's notifications and what it plays.
    pub phone_feed: HashMap<String, crate::ui::feed::PhoneFeed>,
    /// Real app icons (PNG files drawn on the phone by the helper jar), by device then package.
    pub app_icons: HashMap<String, HashMap<String, std::path::PathBuf>>,
    /// Files tab: the folder shown for each device.
    pub files: HashMap<String, crate::ui::files::FilesView>,
    /// PC-to-phone copies waiting, running or finished.
    pub transfers: crate::ui::files::Transfers,
    pub start_menu_open: bool,
    pub open_folder: Option<String>,
    /// Desktop mode: the window is a desktop and apps open as panes inside it.
    pub desk: crate::ui::deskmode::Desk,

    // Apps tab.
    pub apps_include_system: bool,

    // Device wall.
    pub wall_selection: HashSet<String>,
    pub wall_user_cleared: bool,
    pub wall_sync_tap: bool,
    pub wall_auto_refresh: bool,
    pub wall_preview_inflight: HashSet<String>,
    pub previews: HashMap<String, Arc<Image>>,
    pub wall_results: Vec<(String, Result<String, String>)>,

    // Audio / Mic & SAR Virtual Microphone.
    pub mic_config: droidiord_core::mic::MicConfig,
    pub mic_running: bool,
    pub mic_pid: Option<u32>,
    pub mic_serial: Option<String>,
    pub sar_available: Option<bool>,
    pub sar_version: Option<String>,
    pub sar_bundled_present: bool,
    pub audio_env_loaded: bool,
    pub sar_install: Option<(String, u8)>,
    pub sar_telemetry: droidiord_core::mic::sar::SarTelemetry,
    pub virtual_mic: droidiord_core::mic::sar::VirtualMicStatus,
    pub audio_render_devices: Vec<String>,
    pub audio_capture_devices: Vec<String>,
    pub audio_show_all_devices: bool,
    pub mic_volume_slider: Entity<gpui_kit::component::slider::SliderState>,

    // Settings.
    pub update: UpdatePhase,
    pub update_settings: droidiord_update::UpdateSettings,
    pub update_gen: u64,
    pub update_task: Option<Task<()>>,
    pub is_installed_copy: bool,
    pub omegui_db_path: Option<std::path::PathBuf>,
    pub cached_data_dir: std::path::PathBuf,
    pub console_program: &'static str,
    pub console_output: Option<droidiord_core::system::CommandOutput>,
    pub doctor_checks: Option<Vec<droidiord_core::system::DoctorCheck>>,

    pub inputs: Inputs,
    pub option_inputs: Vec<(&'static str, Entity<InputState>)>,
    pub _subscriptions: Vec<Subscription>,
    pub _tasks: Vec<Task<()>>,
}

impl DroidApp {
    pub fn new(
        core: Core,
        events: UnboundedReceiver<CoreEvent>,
        store: Arc<Store>,
        store_error: Option<String>,
        just_updated: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let _ = store.seed_if_empty();
        let presets = store.presets().unwrap_or_default();
        let profiles = store.profiles().unwrap_or_default();
        let history = store.history(15).unwrap_or_default();
        let default_preset = presets.iter().find(|p| p.is_default).cloned();
        let config = default_preset.as_ref().map(|p| p.config.clone()).unwrap_or_default();
        let custom_bin: Option<String> = store.setting("bin_dir").ok().flatten();
        scrcpy::set_custom_bin_dir(custom_bin.clone());
        let collapsed: Vec<String> =
            store.setting_or("options.collapsed", schema::DEFAULT_COLLAPSED.iter().map(|s| s.to_string()).collect());
        let update_settings: droidiord_update::UpdateSettings = store.setting_or("updates", Default::default());
        let auto_update_scrcpy: bool = store.setting_or("tools.auto_update_scrcpy", false);
        let mic_config: droidiord_core::mic::MicConfig = store.setting_or("mic_config", Default::default());
        let mic_volume_slider = cx.new(|_| {
            gpui_kit::component::slider::SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(f32::from(mic_config.volume.min(100)))
        });

        let input = |window: &mut Window, cx: &mut Context<Self>, placeholder: &str, value: &str| {
            let placeholder = placeholder.to_string();
            let value = value.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let inputs = Inputs {
            ip: input(window, cx, "192.168.1.100", ""),
            port: input(window, cx, "5555", "5555"),
            pair_address: input(window, cx, "Pair address, e.g. 192.168.1.50:37123", ""),
            pair_code: input(window, cx, "6-digit pairing code", ""),
            modal_name: input(window, cx, "Name", ""),
            log_search: input(window, cx, "Search logs…", ""),
            logcat_search: input(window, cx, "Filter tag, message, or PID…", ""),
            app_search: input(window, cx, "Search apps or package names…", ""),
            files_search: input(window, cx, "Filter files in this folder…", ""),
            alias: input(window, cx, "Nickname, e.g. Work phone", ""),
            encoder_override: input(window, cx, "Auto", ""),
            shell_command: input(window, cx, "adb shell command, e.g. wm size", ""),
            options_filter: input(window, cx, "Filter options or flags… (e.g. bit rate, --max-fps)", ""),
            bin_dir: input(
                window,
                cx,
                "Folder or path to scrcpy.exe (empty = managed install, then PATH)",
                custom_bin.as_deref().unwrap_or(""),
            ),
            console_args: input(window, cx, "devices -l", "devices -l"),
            mic_virtual_name: input(
                window,
                cx,
                &droidiord_core::mic::sar::default_virtual_mic_name(),
                &mic_config.virtual_mic_name,
            ),
            mic_buffer: input(window, cx, "50", &mic_config.audio_buffer.to_string()),
            mic_output_buffer: input(window, cx, "10", &mic_config.audio_output_buffer.to_string()),
            mic_record_file: input(
                window,
                cx,
                "Optional recording path (.opus / .m4a / .flac / .mkv)",
                mic_config.record_file.as_deref().unwrap_or(""),
            ),
            mic_extra_args: input(
                window,
                cx,
                "Optional extra scrcpy flags",
                mic_config.extra_args.as_deref().unwrap_or(""),
            ),
        };

        let mut subscriptions = Vec::new();
        // Re-render on typing for the inputs that filter what is shown.
        for state in [
            &inputs.log_search,
            &inputs.logcat_search,
            &inputs.app_search,
            &inputs.files_search,
            &inputs.options_filter,
        ] {
            subscriptions.push(cx.subscribe(state, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        subscriptions.push(cx.subscribe_in(&inputs.alias, window, |this, state, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                let alias = state.read(cx).value().to_string();
                this.update_profile(cx, |p| p.alias = Some(alias));
            }
        }));
        subscriptions.push(cx.subscribe_in(
            &inputs.encoder_override,
            window,
            |this, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let encoder = state.read(cx).value().to_string();
                    this.update_profile(cx, |p| {
                        p.config_overrides.get_or_insert_default().video_encoder = Some(encoder)
                    });
                }
            },
        ));
        for (state, action) in [
            (&inputs.ip, 0u8),
            (&inputs.port, 0),
            (&inputs.pair_address, 1),
            (&inputs.pair_code, 1),
            (&inputs.shell_command, 2),
            (&inputs.console_args, 3),
            (&inputs.bin_dir, 4),
        ] {
            subscriptions.push(cx.subscribe_in(state, window, move |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    match action {
                        0 => this.wireless_connect(window, cx),
                        1 => this.wireless_pair(window, cx),
                        2 => this.wall_run_shell(window, cx),
                        3 => this.run_console(window, cx),
                        _ => this.apply_bin_dir(window, cx),
                    }
                }
            }));
        }
        subscriptions.push(cx.subscribe_in(&inputs.modal_name, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.confirm_modal(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(
            &inputs.mic_virtual_name,
            window,
            |this, state, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.mic_config.virtual_mic_name = state.read(cx).value().to_string();
                    this.save_mic_config();
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.apply_or_rename_virtual_mic(window, cx);
                }
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe(&inputs.mic_buffer, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Ok(ms) = state.read(cx).value().trim().parse::<u32>()
            {
                this.mic_config.audio_buffer = ms.clamp(1, 5000);
                this.save_mic_config();
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(&inputs.mic_output_buffer, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Ok(ms) = state.read(cx).value().trim().parse::<u32>()
            {
                this.mic_config.audio_output_buffer = ms.clamp(1, 5000);
                this.save_mic_config();
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(&inputs.mic_record_file, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let raw = state.read(cx).value().trim().to_string();
                this.mic_config.record_file = (!raw.is_empty()).then_some(raw);
                this.save_mic_config();
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe(&inputs.mic_extra_args, |this, state, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let raw = state.read(cx).value().trim().to_string();
                this.mic_config.extra_args = (!raw.is_empty()).then_some(raw);
                this.save_mic_config();
                cx.notify();
            }
        }));
        subscriptions.push(cx.subscribe_in(
            &mic_volume_slider,
            window,
            |this, _, event: &gpui_kit::component::slider::SliderEvent, window, cx| {
                let (val, persist) = match event {
                    gpui_kit::component::slider::SliderEvent::Change(v) => {
                        (v.end().round().clamp(0.0, 100.0) as u8, false)
                    }
                    gpui_kit::component::slider::SliderEvent::Release(v) => {
                        (v.end().round().clamp(0.0, 100.0) as u8, true)
                    }
                };
                if this.mic_config.volume != val || persist {
                    this.mic_config.volume = val;
                    if val > 0 && this.mic_config.mute {
                        this.mic_config.mute = false;
                    }
                    if persist {
                        this.save_mic_config();
                    }
                    this.push_live_mic_volume(window, cx);
                    cx.notify();
                }
            },
        ));

        // One text box per text, number and colour option.
        let mut option_inputs = Vec::new();
        for group in schema::GROUPS {
            for field in group.fields {
                if matches!(field.kind, schema::FieldKind::Switch | schema::FieldKind::Select { .. }) {
                    continue;
                }
                let state = input(window, cx, field.placeholder, &schema::get_text(&config, field.path));
                let path = field.path;
                subscriptions.push(cx.subscribe(&state, move |this, state, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        let text = state.read(cx).value().to_string();
                        this.set_option_text(path, &text);
                        cx.notify();
                    }
                }));
                option_inputs.push((path, state));
            }
        }

        subscriptions.push(cx.observe_window_bounds(window, |this, window, cx| {
            if this.desk.on {
                this.fit_panes(window, cx);
            }
        }));
        subscriptions.push(cx.observe_window_visibility(window, |this, visibility, _, cx| {
            this.main_window_visible = visibility.is_visible();
            if !this.desk.panes.is_empty() {
                this.sync_pane_visibility(cx);
            }
        }));
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.last_deactivated = Some(Instant::now());
                if this.desk.clear_drag() {
                    cx.notify();
                }
            }
        }));

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });

        let is_installed_copy =
            std::env::current_exe().map(|e| droidiord_update::install::is_installed(&e)).unwrap_or(false);
        let omegui_db_path = Store::omegui_database_path();
        let cached_data_dir = droidiord_core::paths::data_dir();

        let mut app = Self {
            core,
            store,
            build: crate::build_info::facts(),
            focus,
            devices: Vec::new(),
            selected: None,
            running: HashSet::new(),
            profiles,
            telemetry: HashMap::new(),
            perf_watch: false,
            perf_history: HashMap::new(),
            perf_inflight: HashSet::new(),
            caps: HashMap::new(),
            probing: HashSet::new(),
            device_apps: HashMap::new(),
            device_users: HashMap::new(),
            selected_user: HashMap::new(),
            apps_loading: HashSet::new(),
            config,
            last_started: HashMap::new(),
            fallbacks: HashMap::new(),
            started_at: HashMap::new(),
            record_quick: false,
            presets,
            selected_preset: default_preset.map(|p| p.id),
            preset_dirty: false,
            history,
            reconnect: ReconnectSchedule::default(),
            auto_launched: HashSet::new(),
            scrcpy_info: None,
            adb_info: None,
            download: None,
            tools_update: None,
            auto_update_scrcpy,
            wireless_open: false,
            wireless_tab: WirelessTab::Connect,
            wireless_error: None,
            qr: None,
            pairing: None,
            discovered: Vec::new(),
            this_pc: Default::default(),
            starting_avds: HashMap::new(),
            tab: Tab::Mirror,
            busy: HashSet::new(),
            modal: None,
            palette: cx.new(|cx| CommandState::new(window, cx)),
            palette_open: false,
            tray: None,
            hwnd: None,
            window_shown: true,
            main_window_visible: true,
            last_deactivated: None,
            logs: Logbook::default(),
            log_open: false,
            log_tab: LogDockTab::App,
            log_level: None,
            logcat: LogcatBuffer::default(),
            logcat_serial: None,
            logcat_handle: None,
            logcat_paused: false,
            logcat_level: None,
            sidebar_open: true,
            desk_side_open: true,
            desk_drawer_open: false,
            start_show_system: false,
            show_advanced: false,
            collapsed: collapsed.into_iter().collect(),
            overrides_open: false,
            shell: DesktopShell::default(),
            dex_windows: Vec::new(),
            dex_launches: HashMap::new(),
            macros: Vec::new(),
            app_windows: Vec::new(),
            phone_feed: HashMap::new(),
            app_icons: HashMap::new(),
            files: HashMap::new(),
            transfers: Default::default(),
            start_menu_open: false,
            open_folder: None,
            desk: Default::default(),
            apps_include_system: false,
            wall_selection: HashSet::new(),
            wall_user_cleared: false,
            wall_sync_tap: false,
            wall_auto_refresh: false,
            wall_preview_inflight: HashSet::new(),
            previews: HashMap::new(),
            wall_results: Vec::new(),
            mic_config,
            mic_running: false,
            mic_pid: None,
            mic_serial: None,
            sar_available: None,
            sar_version: None,
            sar_bundled_present: false,
            audio_env_loaded: false,
            sar_install: None,
            sar_telemetry: Default::default(),
            virtual_mic: Default::default(),
            audio_render_devices: Vec::new(),
            audio_capture_devices: Vec::new(),
            audio_show_all_devices: false,
            mic_volume_slider,
            update: UpdatePhase::NotChecked,
            update_settings,
            update_gen: 0,
            update_task: None,
            is_installed_copy,
            omegui_db_path,
            cached_data_dir,
            console_program: "adb",
            console_output: None,
            doctor_checks: None,
            inputs,
            option_inputs,
            _subscriptions: subscriptions,
            _tasks: Vec::new(),
        };
        app.show_advanced = app.store.setting_or("options.advanced", false);
        app.sidebar_open = app.store.setting_or("ui.sidebar", true);
        app.desk_side_open = app.store.setting_or("ui.desk_side", true);
        app.macros = app.store.setting_or("macros", Vec::new());
        app.shell = app.store.shell_for(None);
        droidiord_core::hotkeys::start(&app.core);
        app.start_tray(window, cx);
        app.sync_tray();

        // The backend's events, batched: one update and one render per burst.
        let pump = cx.spawn_in(window, async move |this, cx| {
            let mut events = events;
            while let Some(first) = events.recv().await {
                let mut batch = vec![first];
                while let Ok(more) = events.try_recv() {
                    batch.push(more);
                }
                let alive = this.update_in(cx, |app, window, cx| {
                    for event in batch {
                        app.on_core_event(event, window, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // Drives `ReconnectSchedule` debounce & 60 s timeout even without extra adb events.
        let reconnect_tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update_in(cx, |app, window, cx| {
                    if app.reconnect.has_pending() {
                        app.run_reconnect_actions(window, cx);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // The taskbar clock (redraw only when visible), and the phone feed's poll.
        let clock = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(10)).await;
                let tick = this.update_in(cx, |app, window, cx| {
                    app.poll_phone_feed(window, cx);
                    if app.desk.on || app.tab == Tab::Desktop {
                        cx.notify();
                    }
                });
                if tick.is_err() {
                    break;
                }
            }
        });
        // Live performance profiler (3 s) and Device Wall auto-refresh (4 s): idle when toggled off.
        let perf_tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let alive = this.update_in(cx, |app, window, cx| {
                    if app.perf_watch
                        && let Some(serial) = app.selected.clone()
                        && app.devices.iter().any(|d| d.serial == serial && d.is_online())
                    {
                        app.sample_perf(serial, window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let wall_tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let alive = this.update_in(cx, |app, window, cx| {
                    if app.wall_auto_refresh && app.tab == Tab::Wall && !app.desk.on {
                        for serial in app.wall_targets() {
                            app.refresh_preview(serial, window, cx);
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let sar_meter_tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let alive = this.update_in(cx, |app, _, cx| {
                    if app.virtual_mic.active && app.tab == Tab::Audio && !app.desk.on {
                        app.sar_telemetry = droidiord_core::mic::sar_telemetry(&app.core);
                        cx.notify();
                    } else if !app.virtual_mic.active && app.sar_telemetry.active {
                        app.sar_telemetry = Default::default();
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        app._tasks.push(pump);
        app._tasks.push(reconnect_tick);
        app._tasks.push(clock);
        app._tasks.push(perf_tick);
        app._tasks.push(wall_tick);
        app._tasks.push(sar_meter_tick);

        if let Some(error) = store_error {
            window.push_notification(
                Notification::warning(format!("Settings will not be saved this session: {error}")),
                cx,
            );
        }
        app.logs.push_with_level(
            "app",
            &format!("{} {}", brand::NAME, crate::build_info::describe(&app.build)),
            Level::Info,
        );
        app.refresh_tools(window, cx);
        app.refresh_devices(window, cx);
        app.find_local_targets(window, cx);
        if app.update_settings.check_on_start || app.auto_update_scrcpy {
            app.check_tools_update(true, window, cx);
        }
        crate::updates::on_start(&mut app, just_updated, window, cx);
        app
    }

    // ---- helpers ---------------------------------------------------------------

    /// Run `future` on the backend runtime, then `done` on the UI thread.
    pub fn run<T, F>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        future: F,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let handle = self.core.spawn(future);
        cx.spawn_in(window, async move |this, cx| {
            let Ok(value) = handle.await else { return };
            let _ = this.update_in(cx, |app, window, cx| {
                done(app, value, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Like [`Self::run`], with a busy flag shown on the button that started it.
    /// Clears the busy flag even if the backend task panicked.
    pub fn run_busy<T, F>(
        &mut self,
        key: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        future: F,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        if !self.busy.insert(key) {
            return;
        }
        cx.notify();
        let handle = self.core.spawn(future);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = handle.await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.busy.remove(key);
                match outcome {
                    Ok(value) => done(app, value, window, cx),
                    Err(e) => app.error(window, cx, format!("Background task ({key}) failed: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn is_busy(&self, key: &str) -> bool {
        self.busy.contains(key)
    }

    pub fn info(&mut self, window: &mut Window, cx: &mut App, message: impl Into<String>) {
        window.push_notification(Notification::info(message.into()), cx);
    }

    pub fn success(&mut self, window: &mut Window, cx: &mut App, message: impl Into<String>) {
        window.push_notification(Notification::success(message.into()), cx);
    }

    pub fn warn(&mut self, window: &mut Window, cx: &mut App, message: impl Into<String>) {
        window.push_notification(Notification::warning(message.into()), cx);
    }

    pub fn error(&mut self, window: &mut Window, cx: &mut App, message: impl Into<String>) {
        let message = message.into();
        self.logs.push_with_level("app", &message, Level::Error);
        window.push_notification(Notification::error(message), cx);
    }

    pub fn note(&mut self, message: &str) {
        self.logs.push_with_level("app", message, Level::Info);
    }

    pub fn selected_device(&self) -> Option<&Device> {
        let serial = self.selected.as_ref()?;
        self.devices.iter().find(|d| &d.serial == serial)
    }

    /// Alias, else model, else serial.
    pub fn device_label(&self, serial: &str) -> String {
        let model = self.devices.iter().find(|d| d.serial == serial).and_then(|d| d.model.clone());
        match self.profiles.get(serial) {
            Some(profile) => profile.display_name(model.as_deref()),
            None => model.unwrap_or_else(|| serial.to_string()),
        }
    }

    pub fn set_input(&self, input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        input.update(cx, |state, cx| {
            if state.value().as_ref() != text {
                state.set_value(text, window, cx);
            }
        });
    }

    pub fn input_text(&self, input: &Entity<InputState>, cx: &App) -> String {
        input.read(cx).value().trim().to_string()
    }

    // ---- backend events --------------------------------------------------------

    fn on_core_event(&mut self, event: CoreEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            CoreEvent::DevicesUpdated(devices) => self.apply_devices(devices, window, cx),
            CoreEvent::Log { source, line } => self.logs.push(&source, &line),
            CoreEvent::MirrorStatus { serial, running } => {
                if running {
                    self.running.insert(serial);
                } else {
                    self.running.remove(&serial);
                }
                self.sync_tray();
            }
            CoreEvent::MirrorExit { serial, code } => self.on_mirror_exit(serial, code, window, cx),
            CoreEvent::DexChanged => {
                self.dex_windows = droidiord_core::dex::list(&self.core);
                let online_serials: HashSet<String> =
                    self.devices.iter().filter(|d| d.is_online()).map(|d| d.serial.clone()).collect();
                for (serial, launches) in &mut self.dex_launches {
                    if online_serials.contains(serial) {
                        launches
                            .retain(|l| self.dex_windows.iter().any(|w| w.serial == *serial && w.package == l.package));
                    }
                }
                self.dex_launches.retain(|_, launches| !launches.is_empty());
            }
            CoreEvent::Pairing(event) => self.on_pairing(event, window, cx),
            CoreEvent::BinaryDownload { stage, percent } => {
                if stage == "ready" {
                    self.download = None;
                } else {
                    self.download = Some((stage, percent));
                }
            }
            CoreEvent::SarInstall { stage, percent } => {
                if stage == "ready" {
                    self.sar_install = None;
                } else {
                    self.sar_install = Some((stage, percent));
                }
            }
            CoreEvent::Hotkey(key) => self.on_hotkey(key, window, cx),
            CoreEvent::PhoneChanged { serial } => self.on_phone_changed(serial, window, cx),
            CoreEvent::PhoneShared { serial } => self.on_phone_shared(serial, window, cx),
            CoreEvent::LogcatBatch { serial, entries } => {
                if !self.logcat_paused && self.logcat_serial.as_deref() == Some(serial.as_str()) {
                    self.logcat.push_batch(entries);
                }
            }
            CoreEvent::LogcatStopped { serial, reason } => {
                if self.logcat_serial.as_deref() == Some(serial.as_str()) {
                    self.logcat_handle = None;
                    if let Some(reason) = reason {
                        self.logs.push_with_level("logcat", &format!("{serial}: {reason}"), Level::Warn);
                    }
                }
            }
            CoreEvent::MicStatus { running, pid, serial } => {
                self.mic_running = running;
                self.mic_pid = pid;
                self.mic_serial = serial;
                self.sync_tray();
            }
            CoreEvent::VirtualMicChanged(status) => {
                self.virtual_mic = status;
                if !self.virtual_mic.active {
                    self.sar_telemetry = Default::default();
                }
                if self.tab == Tab::Audio {
                    self.refresh_audio_environment(window, cx);
                }
            }
        }
    }

    pub fn refresh_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_busy(
            "devices",
            window,
            cx,
            droidiord_core::adb::list_devices(),
            |app, result, window, cx| match result {
                Ok(devices) => app.apply_devices(devices, window, cx),
                Err(e) => app.note(&format!("adb devices: {e}")),
            },
        );
    }

    fn apply_devices(&mut self, devices: Vec<Device>, window: &mut Window, cx: &mut Context<Self>) {
        let online: HashSet<String> = devices.iter().filter(|d| d.is_online()).map(|d| d.serial.clone()).collect();
        let went_offline: Vec<String> = self
            .devices
            .iter()
            .filter(|d| d.is_online() && !online.contains(&d.serial))
            .map(|d| d.serial.clone())
            .collect();
        for dropped in went_offline {
            if let Some(launches) = self.dex_launches.get(&dropped).cloned().filter(|l| !l.is_empty()) {
                self.reconnect.schedule_dex(&dropped, launches, Instant::now());
            }
        }
        let came_back: Vec<String> =
            online.iter().filter(|s| !self.devices.iter().any(|d| &d.serial == *s && d.is_online())).cloned().collect();
        let serials = |list: &[Device]| list.iter().map(|d| d.serial.clone()).collect::<HashSet<_>>();
        let changed = serials(&devices) != serials(&self.devices);
        self.devices = devices;
        if changed {
            // An emulator started or stopped, or a target was connected: offer what is left.
            self.find_local_targets(window, cx);
        }
        for serial in &came_back {
            self.reconnect_app_windows(serial, window, cx);
            if self.selected.as_deref() == Some(serial.as_str()) {
                self.probe_device(serial, false, window, cx);
                self.refresh_telemetry(serial, window, cx);
                self.load_tab_data(window, cx);
            }
        }

        // Keep a selection: the previous one if still there, else the first device.
        let keep = self.selected.as_ref().is_some_and(|s| self.devices.iter().any(|d| &d.serial == s));
        if !keep {
            let first =
                self.devices.iter().find(|d| d.is_online()).or_else(|| self.devices.first()).map(|d| d.serial.clone());
            if first.is_some() || self.selected.is_some() {
                self.select_device(first, window, cx);
            }
        }

        self.run_reconnect_actions(window, cx);

        // Auto-mirror devices whose profile asks for it, once per connection.
        self.auto_launched.retain(|s| online.contains(s));
        let to_launch: Vec<String> = online
            .iter()
            .filter(|s| !self.auto_launched.contains(*s) && !self.running.contains(*s))
            .filter(|s| self.profiles.get(*s).is_some_and(|p| p.auto_launch))
            .cloned()
            .collect();
        for serial in to_launch {
            self.auto_launched.insert(serial.clone());
            let base = self
                .profiles
                .get(&serial)
                .and_then(|p| p.default_preset_id.as_ref())
                .and_then(|id| self.presets.iter().find(|p| &p.id == id))
                .map(|p| p.config.clone())
                .unwrap_or_else(|| self.config.clone());
            self.info(window, cx, format!("Auto-starting the mirror for {}…", self.device_label(&serial)));
            let config = presets::launch_config(&base, &serial, self.profiles.get(&serial));
            self.start_mirror_with(config, window, cx);
        }

        // The wall's selection and preview cache follow the online devices.
        let gone: Vec<String> = self.previews.keys().filter(|s| !online.contains(*s)).cloned().collect();
        for serial in gone {
            if let Some(old) = self.previews.remove(&serial) {
                gpui_kit::ImageSource::from(old).remove_asset(cx);
            }
        }
        self.wall_selection.retain(|s| online.contains(s));
        if self.wall_selection.is_empty() && !self.wall_user_cleared {
            self.wall_selection = online;
        }
        self.sync_tray();
    }

    fn run_reconnect_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for action in self.reconnect.on_devices(&self.devices, Instant::now()) {
            match action {
                ReconnectAction::Restart { serial, config } => {
                    self.info(window, cx, format!("{} is back: reconnecting the mirror…", self.device_label(&serial)));
                    self.start_mirror_with(*config, window, cx);
                }
                ReconnectAction::RestartDex { serial, launches } => {
                    let count = launches.len();
                    self.info(
                        window,
                        cx,
                        format!("{} is back: relaunching {count} DeX window(s)…", self.device_label(&serial)),
                    );
                    for params in launches {
                        let core = self.core.clone();
                        self.run(
                            window,
                            cx,
                            async move { droidiord_core::dex::launch_app(&core, params).await },
                            |_, _, _, _| {},
                        );
                    }
                }
                ReconnectAction::GaveUp { serial } => {
                    self.warn(window, cx, format!("Gave up waiting for {} to come back.", self.device_label(&serial)));
                }
            }
        }
    }

    pub fn select_device(&mut self, serial: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == serial {
            return;
        }
        self.selected = serial.clone();
        if self.logcat_serial != serial {
            self.stop_logcat();
        }
        self.shell = self.store.shell_for(serial.as_deref());
        self.start_menu_open = false;
        self.open_folder = None;
        let Some(serial) = serial else {
            self.config.serial = None;
            return;
        };

        // Load the device's default preset as the clean base config (do NOT bake per-device
        // overrides into `self.config`; `launch_config_for` applies them dynamically).
        let profile = self.profiles.get(&serial).cloned();
        if let Some(preset) = profile
            .as_ref()
            .and_then(|p| p.default_preset_id.as_ref())
            .and_then(|id| self.presets.iter().find(|p| &p.id == id))
            .cloned()
        {
            self.config = preset.config;
            self.selected_preset = Some(preset.id);
            self.preset_dirty = false;
        }
        self.config.serial = None;
        self.sync_option_inputs(window, cx);
        let alias = profile.as_ref().and_then(|p| p.alias.clone()).unwrap_or_default();
        let encoder = profile
            .as_ref()
            .and_then(|p| p.config_overrides.as_ref())
            .and_then(|o| o.video_encoder.clone())
            .unwrap_or_default();
        let alias_input = self.inputs.alias.clone();
        let encoder_input = self.inputs.encoder_override.clone();
        self.set_input(&alias_input, &alias, window, cx);
        self.set_input(&encoder_input, &encoder, window, cx);

        if self.devices.iter().any(|d| d.serial == serial && d.is_online()) {
            self.probe_device(&serial, false, window, cx);
            self.refresh_telemetry(&serial, window, cx);
            self.load_tab_data(window, cx);
        }
    }

    /// Reads what the shown tab needs from the selected device and has not read yet.
    pub fn load_tab_data(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.poll_phone_feed(window, cx);
        self.load_files_if_needed(window, cx);
        if self.tab == Tab::Audio && !self.audio_env_loaded {
            self.refresh_audio_environment(window, cx);
        }
        if self.tab == Tab::Settings && self.doctor_checks.is_none() {
            self.run_doctor(window, cx);
        }
        if let Some(serial) = self.selected.clone()
            && self.devices.iter().any(|d| d.serial == serial && d.is_online())
        {
            if self.tab == Tab::Apps && !self.device_apps.contains_key(&serial) {
                self.load_apps(&serial, true, window, cx);
            }
            self.load_app_icons(&serial, window, cx);
        }
    }

    pub fn probe_device(&mut self, serial: &str, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.probing.contains(serial) || (!force && self.caps.contains_key(serial)) {
            return;
        }
        self.probing.insert(serial.to_string());
        let target = serial.to_string();
        let key = serial.to_string();
        self.run(
            window,
            cx,
            async move { droidiord_core::detect::detect_all(&target).await },
            move |app, caps, _, _| {
                app.probing.remove(&key);
                app.caps.insert(key, caps);
            },
        );
    }

    pub fn refresh_telemetry(&mut self, serial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let target = serial.to_string();
        let key = serial.to_string();
        self.run(
            window,
            cx,
            async move { droidiord_core::device::get_telemetry(&target).await },
            move |app, result, _, _| {
                if let Ok(telemetry) = result {
                    app.telemetry.insert(key, telemetry);
                }
            },
        );
    }

    pub fn sample_perf(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.perf_inflight.insert(serial.clone()) {
            return;
        }
        let target = serial.clone();
        self.run(
            window,
            cx,
            async move { droidiord_core::perf::sample(&target, None).await },
            move |app, result, _, _| {
                app.perf_inflight.remove(&serial);
                if let Ok(sample) = result {
                    let hist = app.perf_history.entry(serial).or_default();
                    while hist.len() >= 20 {
                        hist.pop_front();
                    }
                    hist.push_back(sample);
                }
            },
        );
    }

    pub fn save_macro(&mut self, m: droidiord_core::macros::TouchMacro) {
        self.macros.retain(|existing| existing.id != m.id);
        self.macros.insert(0, m);
        self.macros.truncate(25);
        let _ = self.store.set_setting("macros", &self.macros);
    }

    pub fn refresh_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        self.run(
            window,
            cx,
            async move {
                let (scrcpy_info, adb_info, sar_status) = tokio::join!(
                    droidiord_core::system::check_scrcpy(),
                    droidiord_core::system::check_adb(),
                    async move { core.spawn_blocking(droidiord_core::mic::sar_installer::local_sar_status).await.ok() },
                );
                (scrcpy_info, adb_info, sar_status)
            },
            |app, (scrcpy_info, adb_info, sar_status), _, _| {
                app.scrcpy_info = Some(scrcpy_info);
                app.adb_info = Some(adb_info);
                if let Some(sar) = sar_status {
                    app.sar_available = Some(sar.installed);
                    app.sar_version = sar.installed_version;
                    app.sar_bundled_present = sar.bundled_msi_present;
                }
            },
        );
    }

    pub fn install_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy("tools") {
            return;
        }
        let core = self.core.clone();
        self.download = Some(("contacting GitHub".into(), 1));
        self.run_busy(
            "tools",
            window,
            cx,
            async move { droidiord_core::binaries::install_latest(&core).await },
            |app, result, window, cx| {
                app.download = None;
                match result {
                    Ok(dir) => {
                        app.success(window, cx, format!("scrcpy and adb installed in {}", dir.display()));
                        app.refresh_tools(window, cx);
                        app.check_tools_update(false, window, cx);
                        app.refresh_devices(window, cx);
                    }
                    Err(e) => app.error(window, cx, format!("Installing scrcpy failed: {e}")),
                }
            },
        );
    }

    pub fn check_tools_update(&mut self, auto_install: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy("tools-check") {
            return;
        }
        self.run_busy(
            "tools-check",
            window,
            cx,
            droidiord_core::binaries::check_update(),
            move |app, result, window, cx| match result {
                Ok(update) => {
                    let should_auto = auto_install
                        && app.auto_update_scrcpy
                        && update.update_available
                        && update.downloadable
                        && droidiord_core::scrcpy::custom_bin_dir().is_none();
                    let latest = update.latest.clone();
                    app.tools_update = Some(update);
                    if should_auto {
                        app.info(window, cx, format!("Auto-updating managed scrcpy to v{latest}…"));
                        app.install_tools(window, cx);
                    }
                }
                Err(e) => app.note(&format!("scrcpy update check: {e}")),
            },
        );
    }

    // ---- mirror sessions -------------------------------------------------------

    /// The effective config the Start button would launch for `serial`.
    /// When `serial` is not the selected device, starts from that device's default preset
    /// (falling back to the current base config) so overrides never leak across devices.
    pub fn launch_config_for(&self, serial: &str) -> ScrcpyConfig {
        let base = if self.selected.as_deref() == Some(serial) {
            &self.config
        } else {
            self.profiles
                .get(serial)
                .and_then(|p| p.default_preset_id.as_ref())
                .and_then(|id| self.presets.iter().find(|p| &p.id == id))
                .map(|p| &p.config)
                .unwrap_or(&self.config)
        };
        let mut config = presets::launch_config(base, serial, self.profiles.get(serial));
        if self.record_quick && config.capture.record_path.as_deref().is_none_or(str::is_empty) {
            let format = config
                .capture
                .record_format
                .clone()
                .filter(|f| f == "mp4" || f == "mkv")
                .unwrap_or_else(|| "mp4".into());
            config.capture.record_path =
                Some(droidiord_core::device::new_recording_path(&format).display().to_string());
        }
        config
    }

    /// Pure CLI-preview variant of [`Self::launch_config_for`] (never creates folders on disk).
    pub fn preview_config_for(&self, serial: &str) -> ScrcpyConfig {
        let base = if self.selected.as_deref() == Some(serial) {
            &self.config
        } else {
            self.profiles
                .get(serial)
                .and_then(|p| p.default_preset_id.as_ref())
                .and_then(|id| self.presets.iter().find(|p| &p.id == id))
                .map(|p| &p.config)
                .unwrap_or(&self.config)
        };
        let mut config = presets::launch_config(base, serial, self.profiles.get(serial));
        if self.record_quick && config.capture.record_path.as_deref().is_none_or(str::is_empty) {
            let format = config
                .capture
                .record_format
                .clone()
                .filter(|f| f == "mp4" || f == "mkv")
                .unwrap_or_else(|| "mp4".into());
            let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
            config.capture.record_path = Some(format!("Videos/{}/recording_{stamp}.{format}", brand::NAME));
        }
        config
    }

    pub fn start_mirror(&mut self, serial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let config = self.launch_config_for(serial);
        self.start_mirror_with(config, window, cx);
    }

    pub fn start_mirror_with(&mut self, config: ScrcpyConfig, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = config.serial.clone() else {
            self.warn(window, cx, "Connect and select a device first.");
            return;
        };
        self.last_started.insert(serial.clone(), config.clone());
        self.started_at.insert(serial.clone(), Instant::now());
        // A new launch starts a new ladder; `retry_safer` puts its steps back.
        self.fallbacks.remove(&serial);
        self.reconnect.cancel(&serial);
        if let Err(e) = self.store.record_launch(&config) {
            self.note(&format!("history not saved: {e}"));
        }
        self.history = self.store.history(15).unwrap_or_default();
        let recording = config.capture.record_path.clone();
        let core = self.core.clone();
        self.run(
            window,
            cx,
            async move { droidiord_core::session::start(&core, config).await },
            move |app, result, window, cx| match result {
                Ok(()) => {
                    if let Some(path) = recording.filter(|p| !p.is_empty()) {
                        app.info(window, cx, format!("Recording to {path}"));
                    }
                }
                Err(e) => app.error(window, cx, format!("Failed to start scrcpy: {e}")),
            },
        );
    }

    pub fn stop_mirror(&mut self, serial: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.reconnect.cancel(serial);
        droidiord_core::session::stop(&self.core, serial);
        // A session the user stops by hand ran, so its fallback steps worked.
        self.remember_fallbacks(serial, window, cx);
    }

    /// Save the fallback steps that got `serial` mirroring into its profile.
    fn remember_fallbacks(&mut self, serial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(steps) = self.fallbacks.remove(serial).filter(|s| s.iter().any(|f| *f != Fallback::Again)) else {
            return;
        };
        let mut profile = self.profiles.get(serial).cloned().unwrap_or_else(|| DeviceProfile::new(serial));
        let overrides = profile.config_overrides.get_or_insert_default();
        for step in &steps {
            step.remember(overrides);
        }
        profile.config_overrides = Some(overrides.cleaned()).filter(|o| !o.is_empty());
        if let Err(e) = self.store.upsert_profile(&profile) {
            self.note(&format!("profile not saved: {e}"));
        }
        let encoder = profile.config_overrides.as_ref().and_then(|o| o.video_encoder.clone()).unwrap_or_default();
        self.profiles.insert(serial.to_string(), profile);
        if self.selected.as_deref() == Some(serial) {
            let input = self.inputs.encoder_override.clone();
            self.set_input(&input, &encoder, window, cx);
        }
        let what = steps.iter().filter(|f| **f != Fallback::Again).map(|f| f.label()).collect::<Vec<_>>();
        let label = self.device_label(serial);
        self.info(
            window,
            cx,
            format!(
                "{label} now starts with {}, which worked after a failed start. Change it under Device profile.",
                what.join(", ")
            ),
        );
    }

    /// The last log lines of the current attempt: what follows the previous attempt's exit line.
    fn attempt_output(&self, serial: &str) -> Vec<String> {
        let mut tail = self.logs.tail_of(serial, friendly::TAIL_LINES);
        let from = tail.iter().rposition(|l| l.starts_with(EXIT_LINE)).map_or(0, |i| i + 1);
        tail.drain(..from);
        tail
    }

    /// Quick exit code 1, or the phone's server dying right after the start: scrcpy
    /// reports that as a disconnect (code 2), e.g. for an unknown encoder.
    fn failed_to_start(&self, serial: &str, code: Option<i32>) -> bool {
        let quick = self.started_at.get(serial).is_some_and(|t| t.elapsed() < Duration::from_secs(10));
        quick
            && (code == Some(1)
                || (code == Some(2) && self.attempt_output(serial).iter().any(|l| l.contains("[server] ERROR"))))
    }

    /// After a start failure: launch again one step safer, or say why not.
    fn retry_safer(&mut self, serial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.device_label(serial);
        let diagnosis = friendly::classify(&self.attempt_output(serial));
        let mut steps = self.fallbacks.remove(serial).unwrap_or_default();
        let next = self
            .last_started
            .get(serial)
            .cloned()
            .and_then(|config| fallback::next(&config, diagnosis.as_ref(), &steps).map(|step| (config, step)));
        match (next, diagnosis) {
            (Some((mut config, step)), d) => {
                let why = d.map(|d| d.title).unwrap_or("scrcpy failed to start");
                self.warn(window, cx, format!("{why}: trying {label} again with {}…", step.label()));
                step.apply(&mut config);
                steps.push(step);
                self.start_mirror_with(config, window, cx);
                self.fallbacks.insert(serial.to_string(), steps);
            }
            (None, Some(d)) => self.error(window, cx, format!("{}: {}", d.title, d.message)),
            (None, None) => {
                self.error(window, cx, format!("scrcpy failed to start for {label}. Open the log dock for details."))
            }
        }
    }

    fn on_mirror_exit(&mut self, serial: String, code: Option<i32>, window: &mut Window, cx: &mut Context<Self>) {
        self.running.remove(&serial);
        self.sync_tray();
        if self.failed_to_start(&serial, code) {
            self.retry_safer(&serial, window, cx);
            let code = code.unwrap_or(1);
            self.logs.push_with_level(&serial, &format!("{EXIT_LINE} {code} (start failure)"), Level::Error);
            return;
        }
        self.remember_fallbacks(&serial, window, cx);
        let label = self.device_label(&serial);
        match code {
            Some(0) => self.info(window, cx, format!("Mirror session for {label} ended.")),
            Some(2) => {
                if let Some(config) = self.last_started.get(&serial).cloned() {
                    self.reconnect.schedule(&serial, config, Instant::now());
                    self.warn(
                        window,
                        cx,
                        format!("{label} disconnected. It reconnects by itself if it comes back within 60 s."),
                    );
                } else {
                    self.warn(window, cx, format!("{label} disconnected during mirroring."));
                }
                self.logs.push_with_level(&serial, &format!("{EXIT_LINE} 2 (device disconnected)"), Level::Warn);
            }
            other => {
                let code = other.map(|c| c.to_string()).unwrap_or_else(|| "unknown".into());
                self.warn(window, cx, format!("Mirror session for {label} stopped (exit code {code})."));
            }
        }
    }

    // ---- config editing --------------------------------------------------------

    pub fn set_option_value(&mut self, path: &str, value: serde_json::Value) {
        self.config = schema::set(&self.config, path, value);
        if self.selected_preset.is_some() {
            self.preset_dirty = true;
        }
    }

    fn set_option_text(&mut self, path: &str, text: &str) {
        let Some(field) = schema::GROUPS.iter().flat_map(|g| g.fields).find(|f| f.path == path) else { return };
        if let Some(value) = schema::parse_input(field, text) {
            self.set_option_value(path, value);
        }
    }

    /// Push the config into every option text box (after a preset load, reset…).
    pub fn sync_option_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (path, input) in self.option_inputs.clone() {
            let text = schema::get_text(&self.config, path);
            self.set_input(&input, &text, window, cx);
        }
    }

    pub fn load_config(&mut self, mut config: ScrcpyConfig, window: &mut Window, cx: &mut Context<Self>) {
        config.serial = None;
        self.config = config;
        self.preset_dirty = false;
        self.sync_option_inputs(window, cx);
        cx.notify();
    }

    pub fn update_profile(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut DeviceProfile)) {
        let Some(serial) = self.selected.clone() else { return };
        let mut profile = self.profiles.get(&serial).cloned().unwrap_or_else(|| DeviceProfile::new(&serial));
        edit(&mut profile);
        if let Some(overrides) = &profile.config_overrides {
            let cleaned = overrides.cleaned();
            profile.config_overrides = (!cleaned.is_empty()).then_some(cleaned);
        }
        if let Err(e) = self.store.upsert_profile(&profile) {
            self.note(&format!("profile not saved: {e}"));
        }
        self.profiles.insert(serial, profile);
        self.sync_tray();
        cx.notify();
    }

    pub fn save_shell(&mut self) {
        let key = self.selected.clone().unwrap_or_else(|| DEFAULT_SHELL.to_string());
        if let Err(e) = self.store.save_shell(&key, &self.shell) {
            self.note(&format!("desktop layout not saved: {e}"));
        }
    }

    // ---- wireless --------------------------------------------------------------

    pub fn wireless_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_ip = self.input_text(&self.inputs.ip, cx);
        let raw_port = self.input_text(&self.inputs.port, cx);
        if raw_ip.is_empty() {
            self.wireless_error = Some("Enter an IP address.".into());
            cx.notify();
            return;
        }
        let (ip, port_text) = match split_host_port(&raw_ip) {
            Some((h, p)) => (h.to_string(), p.to_string()),
            None => (raw_ip, raw_port),
        };
        let port: u16 = if port_text.is_empty() {
            5555
        } else {
            match port_text.parse::<u16>() {
                Ok(p) if p > 0 => p,
                _ => {
                    self.wireless_error = Some("Enter a valid port (1–65535).".into());
                    cx.notify();
                    return;
                }
            }
        };
        self.wireless_error = None;
        let host = ip.clone();
        self.run_busy(
            "wireless",
            window,
            cx,
            async move { droidiord_core::adb::connect(&host, port).await },
            move |app, result, window, cx| match result {
                Ok(_) => {
                    app.success(
                        window,
                        cx,
                        format!("Connected to {}", droidiord_core::adb::format_host_port(&ip, port)),
                    );
                    app.wireless_open = false;
                    app.refresh_devices(window, cx);
                }
                Err(e) => {
                    app.wireless_error = Some(e.to_string());
                    app.error(window, cx, format!("Wireless connect failed: {e}"));
                }
            },
        );
    }

    pub fn wireless_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.input_text(&self.inputs.pair_address, cx);
        let code = self.input_text(&self.inputs.pair_code, cx);
        if address.is_empty() || code.is_empty() {
            self.wireless_error = Some("Enter the pairing address (IP:port) and the 6-digit code.".into());
            cx.notify();
            return;
        }
        self.wireless_error = None;
        let target = address.clone();
        self.run_busy(
            "wireless",
            window,
            cx,
            async move { droidiord_core::adb::pair(&target, &code).await },
            move |app, result, window, cx| match result {
                Ok(_) => {
                    app.success(window, cx, "Paired. Now connect with the port shown under Wireless debugging.");
                    let ip = split_host_port(&address).map(|(h, _)| h).unwrap_or(&address).to_string();
                    let ip_input = app.inputs.ip.clone();
                    app.set_input(&ip_input, &ip, window, cx);
                    app.wireless_tab = WirelessTab::Connect;
                }
                Err(e) => {
                    app.wireless_error = Some(e.to_string());
                    app.error(window, cx, format!("Wireless pairing failed: {e}"));
                }
            },
        );
    }

    pub fn start_qr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pairing = None;
        match droidiord_core::discovery::start_qr_pairing(&self.core) {
            Ok(qr) => {
                self.qr = Some(Arc::new(qr));
                self.wireless_error = None;
            }
            Err(e) => self.error(window, cx, format!("QR pairing unavailable: {e}")),
        }
    }

    pub fn cancel_qr(&mut self) {
        droidiord_core::discovery::cancel_qr_pairing(&self.core);
        self.qr = None;
        self.pairing = None;
    }

    fn on_pairing(&mut self, event: PairingEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.stage {
            PairingStage::Connected => {
                self.success(
                    window,
                    cx,
                    format!("Paired and connected: {}", event.address.clone().unwrap_or_default()),
                );
                self.qr = None;
                self.wireless_open = false;
                self.refresh_devices(window, cx);
            }
            PairingStage::Paired => {
                if let Some(raw) = event.address.clone() {
                    let ip = split_host_port(&raw).map(|(h, _)| h.to_string()).unwrap_or(raw);
                    let ip_input = self.inputs.ip.clone();
                    self.set_input(&ip_input, &ip, window, cx);
                    self.wireless_tab = WirelessTab::Connect;
                    self.info(window, cx, "Paired. Enter the connect port shown on the phone and press Connect.");
                }
                self.qr = None;
            }
            PairingStage::Failed => {
                self.error(window, cx, event.message.clone());
                self.qr = None;
            }
            PairingStage::Cancelled => self.qr = None,
            PairingStage::Waiting | PairingStage::Found => {}
        }
        self.pairing = Some(event);
    }

    pub fn scan_lan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_local_targets(window, cx);
        self.run_busy(
            "scan",
            window,
            cx,
            droidiord_core::discovery::discover(Duration::from_secs(3)),
            |app, result, window, cx| match result {
                Ok(found) => app.discovered = found,
                Err(e) => app.error(window, cx, format!("LAN scan failed: {e}")),
            },
        );
    }

    /// Look for emulators, WSA and stopped AVDs on this PC to offer in the device list.
    pub fn find_local_targets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_busy("local", window, cx, droidiord_core::discovery::this_pc(), |app, mut found, _, _| {
            app.starting_avds.retain(|_, t| t.elapsed() < Duration::from_secs(90));
            found.avds.retain(|avd| !app.starting_avds.contains_key(avd));
            app.this_pc = found;
        });
    }

    /// Start a stopped Android Virtual Device without a window.
    pub fn start_avd(&mut self, avd: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = avd.clone();
        self.run_busy(
            "avd",
            window,
            cx,
            async move { droidiord_core::emulator::start(&name).await },
            move |app, result, window, cx| match result {
                Ok(()) => {
                    app.starting_avds.insert(avd.clone(), Instant::now());
                    app.this_pc.avds.retain(|a| a != &avd);
                    app.info(window, cx, format!("Starting {avd}: it shows up in the list and is ready once booted."));
                }
                Err(e) => app.error(window, cx, format!("Could not start {avd}: {e}")),
            },
        );
    }

    /// Shut an SDK emulator down cleanly.
    pub fn shut_down_emulator(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        let target = serial.clone();
        self.run(
            window,
            cx,
            async move { droidiord_core::emulator::shut_down(&target).await },
            move |app, result, window, cx| match result {
                Ok(()) => app.info(window, cx, format!("Shutting down {}…", app.device_label(&serial))),
                Err(e) => app.error(window, cx, format!("Could not shut down {serial}: {e}")),
            },
        );
    }

    pub fn connect_discovered(&mut self, ip: String, port: u16, window: &mut Window, cx: &mut Context<Self>) {
        let host = ip.clone();
        self.run_busy(
            "wireless",
            window,
            cx,
            async move { droidiord_core::adb::connect(&host, port).await },
            move |app, result, window, cx| match result {
                Ok(_) => {
                    app.success(window, cx, format!("Connected to {ip}:{port}"));
                    app.refresh_devices(window, cx);
                }
                Err(e) if ip == "127.0.0.1" => {
                    app.error(window, cx, format!("{e}. Check that the emulator's adb (debugging) setting is on."))
                }
                Err(e) => app.error(
                    window,
                    cx,
                    format!("{e}. If this device was never paired with this computer, use the QR tab first."),
                ),
            },
        );
    }

    pub fn usb_to_wifi(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        self.run_busy(
            "wireless",
            window,
            cx,
            async move { droidiord_core::adb::usb_to_wireless(&serial, 5555).await },
            |app, result, window, cx| match result {
                Ok(address) => {
                    app.success(window, cx, format!("Switched to Wi-Fi at {address}. You can unplug the cable."));
                    app.wireless_open = false;
                    app.refresh_devices(window, cx);
                }
                Err(e) => app.error(window, cx, format!("Could not switch to wireless: {e}")),
            },
        );
    }

    // ---- device tools ----------------------------------------------------------

    pub fn screenshot(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        self.run_busy(
            "screenshot",
            window,
            cx,
            async move { droidiord_core::device::take_screenshot(&serial).await },
            |app, result, window, cx| match result {
                Ok(path) => app.success(window, cx, format!("Screenshot saved: {}", path.display())),
                Err(e) => app.error(window, cx, format!("Screenshot failed: {e}")),
            },
        );
    }

    pub fn start_logcat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else {
            self.warn(window, cx, "Connect and select a device first.");
            return;
        };
        self.stop_logcat();
        if self.logcat_serial.as_deref() != Some(serial.as_str()) {
            self.logcat.clear();
        }
        self.logcat_paused = false;
        self.logcat_serial = Some(serial.clone());
        self.logcat_handle = Some(droidiord_core::logcat::spawn_stream(&self.core, serial));
        self.log_open = true;
        self.log_tab = LogDockTab::Logcat;
        cx.notify();
    }

    pub fn stop_logcat(&mut self) {
        if let Some(handle) = self.logcat_handle.take() {
            handle.stop();
        }
    }

    pub fn clear_device_logcat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        self.run(
            window,
            cx,
            async move { droidiord_core::logcat::clear_device(&serial).await },
            |app, res, window, cx| match res {
                Ok(()) => {
                    app.logcat.clear();
                    app.info(window, cx, "Device logcat buffer cleared.");
                }
                Err(e) => app.error(window, cx, format!("Could not clear logcat: {e}")),
            },
        );
    }

    /// Captures up to 7 downward-scrolled screens and stitches them with static bars removed.
    pub fn take_scroll_screenshot(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        use droidiord_core::scroll_shot::{self, RgbaFrame};
        if self.is_busy("scroll-shot") {
            return;
        }
        self.info(window, cx, "Capturing scrolling screenshot (up to 7 screens)…");
        let core = self.core.clone();
        self.run_busy(
            "scroll-shot",
            window,
            cx,
            async move {
                let mut frames: Vec<RgbaFrame> = Vec::with_capacity(7);
                for step in 0..7usize {
                    let png = droidiord_core::device::capture_png(&serial).await?;
                    let decoded = core
                        .spawn_blocking(move || {
                            image::load_from_memory_with_format(&png, image::ImageFormat::Png)
                                .map(|img| {
                                    let rgba = img.to_rgba8();
                                    let (w, h) = rgba.dimensions();
                                    RgbaFrame { width: w, height: h, rgba: rgba.into_raw() }
                                })
                                .map_err(|e| droidiord_core::Error::other(format!("decode PNG: {e}")))
                        })
                        .await
                        .map_err(|e| droidiord_core::Error::other(e.to_string()))??;
                    if let Some(prev) = frames.last()
                        && scroll_shot::frames_nearly_equal(prev, &decoded)
                    {
                        break;
                    }
                    let (w, h) = (decoded.width, decoded.height);
                    frames.push(decoded);
                    if step < 6 {
                        let _ = droidiord_core::device::send_swipe(
                            &serial,
                            w / 2,
                            (h * 72) / 100,
                            w / 2,
                            (h * 28) / 100,
                            420,
                        )
                        .await;
                        tokio::time::sleep(Duration::from_millis(550)).await;
                    }
                }
                let safe_serial = droidiord_core::files::sanitize_local_filename(&serial);
                let name = format!("scroll_{safe_serial}_{}.png", chrono::Local::now().format("%Y%m%d_%H%M%S"));
                let path = droidiord_core::files::free_path(&droidiord_core::paths::pictures_dir(), &name);
                let out_path = path.clone();
                let stitched = core
                    .spawn_blocking(move || {
                        let res = scroll_shot::stitch_vertical_rgba(&frames)?;
                        let img = image::RgbaImage::from_raw(res.width, res.height, res.rgba)
                            .ok_or_else(|| droidiord_core::Error::other("invalid stitched image buffer"))?;
                        img.save(&out_path).map_err(|e| droidiord_core::Error::other(format!("save PNG: {e}")))?;
                        Ok::<_, droidiord_core::Error>((res.frames_used, res.width, res.height, res.stop_reason))
                    })
                    .await
                    .map_err(|e| droidiord_core::Error::other(e.to_string()))??;
                Ok::<_, droidiord_core::Error>((path, stitched.0, stitched.1, stitched.2, stitched.3))
            },
            |app, result, window, cx| match result {
                Ok((path, count, w, h, reason)) => app.success(
                    window,
                    cx,
                    format!("Saved scrolling screenshot ({count} frames, {w}×{h}, {reason}): {}", path.display()),
                ),
                Err(e) => app.error(window, cx, format!("Scrolling screenshot failed: {e}")),
            },
        );
    }

    /// Exits Ghost click-through mode on every open standalone phone window.
    pub fn exit_all_ghost_modes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut exited = 0usize;
        for w in &self.app_windows {
            if let Ok(changed) = w.handle.update(cx, |view, _, cx| view.set_ghost(false, cx))
                && changed
            {
                exited += 1;
            }
        }
        if exited > 0 {
            self.info(
                window,
                cx,
                format!("Exited Ghost click-through mode on {exited} window{}.", if exited == 1 { "" } else { "s" }),
            );
        }
    }

    pub fn send_key(&mut self, serial: String, keycode: u32, window: &mut Window, cx: &mut Context<Self>) {
        use droidiord_core::device::keycode as k;
        let target = serial.clone();
        self.run(
            window,
            cx,
            async move { droidiord_core::device::send_keyevent(&target, keycode).await },
            move |app, result, window, cx| match result {
                Err(e) => app.error(window, cx, format!("Key event failed: {e}")),
                // The side panel's "now playing" line follows the media keys.
                Ok(_) if matches!(keycode, k::MEDIA_PLAY_PAUSE | k::MEDIA_NEXT | k::MEDIA_PREVIOUS) => {
                    app.refresh_phone_feed(&serial, window, cx)
                }
                Ok(_) => {}
            },
        );
    }

    /// Ask for files, then install APKs and push everything else.
    pub fn pick_and_send_files(&mut self, serials: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Install APKs or push files to the device".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let _ = this.update_in(cx, |app, window, cx| app.send_files(serials, paths, window, cx));
        })
        .detach();
    }

    pub fn send_files(
        &mut self,
        serials: Vec<String>,
        paths: Vec<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if serials.is_empty() {
            self.warn(window, cx, "Select a device first.");
            return;
        }
        let (apks, others): (Vec<_>, Vec<_>) =
            paths.into_iter().partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk")));
        if !others.is_empty() {
            let dir = self.config.control.push_target.clone().filter(|d| !d.trim().is_empty());
            let dir = dir.unwrap_or_else(|| "/sdcard/Download".into());
            self.info(
                window,
                cx,
                format!("Copying {} item(s) to {dir}. The Files tab shows the progress.", others.len()),
            );
            for serial in &serials {
                self.queue_push(serial.clone(), others.clone(), dir.clone(), window, cx);
            }
        }
        for path in apks {
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let local = path.display().to_string();
            let targets = serials.clone();
            self.info(window, cx, format!("Installing {name}…"));
            self.run(
                window,
                cx,
                async move {
                    let mut ok = 0usize;
                    let mut last_error = None;
                    for serial in &targets {
                        match droidiord_core::device::install_apk(serial, &local).await {
                            Ok(_) => ok += 1,
                            Err(e) => last_error = Some(e.to_string()),
                        }
                    }
                    (ok, targets.len(), last_error)
                },
                move |app, (ok, total, last_error), window, cx| match last_error {
                    None => app.success(window, cx, format!("Installed {name} on {ok}/{total} device(s)")),
                    Some(e) => app.error(window, cx, format!("{name}: {ok}/{total} succeeded. Last error: {e}")),
                },
            );
        }
    }

    pub fn pull_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        self.run_busy(
            "clipboard",
            window,
            cx,
            async move { droidiord_core::device::get_clipboard(&serial).await },
            |app, result, window, cx| match result {
                Ok(text) if !text.is_empty() => {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                    app.success(window, cx, "Device clipboard copied to this computer.");
                }
                Ok(_) => {
                    app.warn(window, cx, "The device clipboard is empty or not readable (Android 10+ limits access).")
                }
                Err(e) => app.error(window, cx, format!("Failed to read the device clipboard: {e}")),
            },
        );
    }

    pub fn push_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.warn(window, cx, "This computer's clipboard has no text.");
            return;
        };
        self.run_busy(
            "clipboard",
            window,
            cx,
            async move {
                // The companion sets it reliably; without it, the older adb tricks.
                match droidiord_core::companion::set_clipboard(&serial, &text).await {
                    Ok(()) => Ok(()),
                    Err(_) => droidiord_core::device::set_clipboard(&serial, &text).await,
                }
            },
            |app, result, window, cx| match result {
                Ok(()) => app.success(window, cx, "Clipboard sent to the device."),
                Err(e) => app.error(window, cx, format!("Failed to set the device clipboard: {e}")),
            },
        );
    }

    // ---- presets -----------------------------------------------------------------

    pub fn reload_presets(&mut self) {
        self.presets = self.store.presets().unwrap_or_default();
    }

    pub fn open_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = false;
        let (initial, placeholder) = match &modal {
            Modal::SavePreset => (String::new(), "e.g. Low-latency gaming"),
            Modal::RenamePreset(id) => {
                (self.presets.iter().find(|p| &p.id == id).map(|p| p.name.clone()).unwrap_or_default(), "Preset name")
            }
            Modal::NewFolder => (String::new(), "e.g. Work or Social"),
            Modal::RenameFolder(id) => (
                self.shell.grid_items.iter().find(|i| &i.id == id).map(|i| i.label.clone()).unwrap_or_default(),
                "Folder name",
            ),
            Modal::Reply { .. } => (String::new(), "Write a reply…"),
            Modal::RenamePhoneFile { path, .. } => {
                (path.rsplit('/').next().unwrap_or_default().to_string(), "New name")
            }
            Modal::NewPhoneFolder { .. } => (String::new(), "Folder name"),
        };
        let input = self.inputs.modal_name.clone();
        self.set_input(&input, &initial, window, cx);
        input.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
            state.focus(window, cx);
        });
        self.modal = Some(modal);
        cx.notify();
    }

    pub fn confirm_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.input_text(&self.inputs.modal_name, cx);
        let needs_text = !matches!(self.modal, Some(Modal::SavePreset) | None);
        if needs_text && name.is_empty() {
            self.warn(window, cx, "Please enter a value.");
            return;
        }
        match self.modal.take() {
            Some(Modal::SavePreset) => match self.store.save_preset_as(&name, &self.config) {
                Ok(preset) => {
                    self.success(window, cx, format!("Saved preset \"{}\"", preset.name));
                    self.selected_preset = Some(preset.id);
                    self.preset_dirty = false;
                    self.reload_presets();
                }
                Err(e) => self.error(window, cx, format!("Failed to save the preset: {e}")),
            },
            Some(Modal::RenamePreset(id)) => match self.store.rename_preset(&id, &name) {
                Ok(()) => self.reload_presets(),
                Err(e) => self.error(window, cx, e.to_string()),
            },
            Some(Modal::NewFolder) => {
                self.shell.create_folder(&name);
                self.save_shell();
            }
            Some(Modal::RenameFolder(id)) => {
                self.shell.rename_folder(&id, &name);
                self.save_shell();
            }
            Some(Modal::Reply { serial, key, index }) => self.send_reply(serial, key, index, name, window, cx),
            Some(Modal::RenamePhoneFile { serial, path }) => self.rename_phone_file(serial, path, name, window, cx),
            Some(Modal::NewPhoneFolder { serial, dir }) => self.make_phone_folder(serial, dir, name, window, cx),
            None => {}
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Ask with a native dialog; run `then` on "yes".
    pub fn confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        message: String,
        detail: String,
        yes: &'static str,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let answer = window.prompt(gpui_kit::PromptLevel::Warning, &message, Some(&detail), &[yes, "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.ok() == Some(0) {
                let _ = this.update_in(cx, |app, window, cx| {
                    then(app, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ---- actions (keyboard) --------------------------------------------------------

    pub fn on_start_mirror(&mut self, _: &StartMirror, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(device) = self.selected_device().filter(|d| d.is_online()).cloned()
            && !self.running.contains(&device.serial)
        {
            self.start_mirror(&device.serial, window, cx);
        }
    }

    pub fn on_stop_mirror(&mut self, _: &StopMirror, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(serial) = self.selected.clone() {
            self.stop_mirror(&serial, window, cx);
            cx.notify();
        }
    }

    /// A system-wide shortcut, pressed while any program has the focus.
    fn on_hotkey(&mut self, key: Hotkey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            // Through the tray's path: it also brings back a window hidden in the tray.
            Hotkey::ShowApp if self.hwnd.is_some() => self.show_window(true, window, cx),
            Hotkey::ShowApp => window.activate_window(),
            Hotkey::ToggleMirror => match self.selected_device().cloned() {
                Some(d) if self.running.contains(&d.serial) => self.on_stop_mirror(&StopMirror, window, cx),
                Some(d) if d.is_online() => self.on_start_mirror(&StartMirror, window, cx),
                Some(_) => self.warn(window, cx, "The selected device is not ready yet."),
                None => self.warn(window, cx, "Connect and select a device first."),
            },
            Hotkey::Screenshot => self.on_screenshot(&TakeScreenshot, window, cx),
            Hotkey::ExitGhost => self.exit_all_ghost_modes(window, cx),
            Hotkey::NextDevice => {
                let online: Vec<String> =
                    self.devices.iter().filter(|d| d.is_online()).map(|d| d.serial.clone()).collect();
                if !online.is_empty() {
                    let idx = self
                        .selected
                        .as_deref()
                        .and_then(|s| online.iter().position(|id| id == s))
                        .map(|i| (i + 1) % online.len())
                        .unwrap_or(0);
                    let next = online[idx].clone();
                    self.select_device(Some(next.clone()), window, cx);
                    self.info(window, cx, format!("Active device: {}", self.device_label(&next)));
                }
            }
        }
    }

    pub fn on_screenshot(&mut self, _: &TakeScreenshot, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(device) = self.selected_device().filter(|d| d.is_online()).cloned() {
            self.screenshot(device.serial, window, cx);
        }
    }

    pub fn on_toggle_logs(&mut self, _: &ToggleLogs, window: &mut Window, cx: &mut Context<Self>) {
        self.set_desktop_mode(false, window, cx);
        self.log_open = !self.log_open;
        cx.notify();
    }

    pub fn on_open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_tab(Tab::Settings, window, cx);
    }

    pub fn on_toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        let _ = self.store.set_setting("ui.sidebar", &self.sidebar_open);
        cx.notify();
    }

    pub fn switch_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.set_desktop_mode(false, window, cx);
        self.modal = None;
        self.palette_open = false;
        self.tab = tab;
        self.load_tab_data(window, cx);
        cx.notify();
    }

    pub fn on_tab_mirror(&mut self, _: &TabMirror, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_tab(Tab::Mirror, window, cx);
    }

    pub fn on_tab_desktop(&mut self, _: &TabDesktop, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_tab(Tab::Desktop, window, cx);
    }

    pub fn on_tab_apps(&mut self, _: &TabApps, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_tab(Tab::Apps, window, cx);
    }

    pub fn on_tab_files(&mut self, _: &TabFiles, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_tab(Tab::Files, window, cx);
    }

    pub fn on_tab_wall(&mut self, _: &TabWall, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_tab(Tab::Wall, window, cx);
    }

    pub fn on_tab_audio(&mut self, _: &TabAudio, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_tab(Tab::Audio, window, cx);
    }

    pub fn on_tab_settings(&mut self, _: &TabSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_tab(Tab::Settings, window, cx);
    }

    pub fn on_files_dropped(&mut self, paths: Vec<std::path::PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(device) = self.selected_device().filter(|d| d.is_online()).cloned() else {
            self.warn(window, cx, "Connect an online device first.");
            return;
        };
        if !self.desk.on && self.tab == Tab::Files {
            self.push_into_folder(device.serial, paths, window, cx);
            return;
        }
        self.send_files(vec![device.serial], paths, window, cx);
    }
}

/// Splits `host:port` or `[ipv6]:port`, returning `None` if no explicit port is present.
fn split_host_port(input: &str) -> Option<(&str, &str)> {
    if let Some(rest) = input.strip_prefix('[') {
        let (host, after) = rest.split_once("]:")?;
        return (!host.is_empty() && !after.is_empty()).then_some((host, after));
    }
    let (host, port) = input.rsplit_once(':')?;
    if host.contains(':') || host.is_empty() || port.is_empty() {
        return None;
    }
    Some((host, port))
}
