//! The command palette (Ctrl+K): jump to a tab, pick or mirror a device, arrange windows, switch themes.

use crate::app::{
    DroidApp, StartMirror, StopMirror, Tab, TakeScreenshot, ToggleDesktopMode, ToggleLogs, TogglePalette, ToggleSidebar,
};
use crate::theme::{self, THEMES, alpha};
use gpui_kit::assets::IconName;
use gpui_kit::component::command::{Command, CommandGroup, CommandItem};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    ClickEvent, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window,
    div, px,
};
use std::rc::Rc;

/// What a palette row does once confirmed.
#[derive(Clone)]
enum Pick {
    Tab(Tab),
    Select(String),
    Mirror(String),
    Stop(String),
    MirrorInApp,
    OpenPhonePane,
    Refresh,
    Wireless,
    SendFiles,
    PullClipboard,
    PushClipboard,
    Arrange(&'static str),
    Theme(&'static str),
    OpenDownloads,
    OpenPictures,
    ScrollShot,
    Doctor,
    ToggleMicStream,
    ToggleVirtualMic,
    OpenVolumeMixer,
    CheckToolUpdates,
    InstallScrcpy,
    InstallSar,
    /// The row's own Action already ran (the row also shows its shortcut).
    Done,
}

type Group = (&'static str, Vec<(CommandItem, Pick)>);

impl DroidApp {
    pub fn on_toggle_palette(&mut self, _: &TogglePalette, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.close_palette(window, cx);
            return;
        }
        self.modal = None;
        self.palette_open = true;
        self.palette.update(cx, |state, cx| {
            state.set_query("", window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    pub fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette_inner(true, window, cx);
    }

    fn close_palette_inner(&mut self, restore_focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette_open {
            self.palette_open = false;
            if restore_focus {
                window.focus(&self.focus, cx);
            }
            cx.notify();
        }
    }

    fn run_pick(&mut self, pick: Option<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        let restore_focus = !self.desk.on && !matches!(pick, Some(Pick::OpenPhonePane));
        self.close_palette_inner(restore_focus, window, cx);
        match pick {
            None | Some(Pick::Done) => {}
            Some(Pick::Tab(tab)) => self.switch_tab(tab, window, cx),
            Some(Pick::Select(serial)) => self.select_device(Some(serial), window, cx),
            Some(Pick::Mirror(serial)) => self.start_mirror(&serial, window, cx),
            Some(Pick::Stop(serial)) => self.stop_mirror(&serial, window, cx),
            Some(Pick::MirrorInApp) => self.open_screen_in_app(window, cx),
            Some(Pick::OpenPhonePane) => {
                self.set_desktop_mode(true, window, cx);
                self.open_screen_in_pane(window, cx);
            }
            Some(Pick::Refresh) => {
                self.refresh_devices(window, cx);
                self.find_local_targets(window, cx);
            }
            Some(Pick::Wireless) => {
                self.set_desktop_mode(false, window, cx);
                self.sidebar_open = true;
                self.wireless_open = true;
            }
            Some(Pick::SendFiles) => {
                let serials = self.selected.iter().cloned().collect();
                self.pick_and_send_files(serials, window, cx);
            }
            Some(Pick::PullClipboard) => self.pull_clipboard(window, cx),
            Some(Pick::PushClipboard) => self.push_clipboard(window, cx),
            Some(Pick::Arrange(layout)) => {
                if self.desk.on || !self.desk.panes.is_empty() {
                    self.arrange_panes(layout, window, cx);
                } else {
                    self.arrange(layout, window, cx);
                }
            }
            Some(Pick::Theme(id)) => {
                theme::apply(id, cx);
                let _ = self.store.set_setting("theme", id);
            }
            Some(Pick::OpenDownloads) => cx.open_with_system(&droidiord_core::paths::downloads_dir()),
            Some(Pick::OpenPictures) => cx.open_with_system(&droidiord_core::paths::pictures_dir()),
            Some(Pick::ScrollShot) => {
                if let Some(serial) = self.selected.clone() {
                    self.take_scroll_screenshot(serial, window, cx);
                }
            }
            Some(Pick::Doctor) => {
                self.switch_tab(Tab::Settings, window, cx);
                self.run_doctor(window, cx);
            }
            Some(Pick::ToggleMicStream) => {
                if self.mic_running {
                    self.stop_mic_stream(window, cx);
                } else {
                    self.start_mic_stream(window, cx);
                }
            }
            Some(Pick::ToggleVirtualMic) => {
                if self.virtual_mic.active {
                    self.stop_virtual_mic_bridge(window, cx);
                } else {
                    self.apply_or_rename_virtual_mic(window, cx);
                }
            }
            Some(Pick::OpenVolumeMixer) => self.open_volume_mixer(window, cx),
            Some(Pick::CheckToolUpdates) => {
                self.check_tools_update(false, window, cx);
            }
            Some(Pick::InstallScrcpy) => self.install_tools(window, cx),
            Some(Pick::InstallSar) => {
                #[cfg(windows)]
                self.install_sar(window, cx);
            }
        }
        cx.notify();
    }

    /// Rows by group, built fresh on each render so they follow the devices and the selection.
    fn palette_groups(&self, cx: &Context<Self>) -> Vec<Group> {
        let none = !self.selected_device().is_some_and(|d| d.is_online());
        let running = self.selected.as_ref().is_some_and(|s| self.running.contains(s));
        let has_windows = !self.desk.panes.is_empty() || !self.dex_windows.is_empty();
        let current_theme = theme::current_id(cx);
        let row = |label: &str, icon: IconName| CommandItem::new().label(label.to_string()).icon(icon);

        let actions = vec![
            (
                row("Start mirroring", IconName::Play).action(Box::new(StartMirror)).disabled(none || running),
                Pick::Done,
            ),
            (row("Stop mirroring", IconName::Square).action(Box::new(StopMirror)).disabled(!running), Pick::Done),
            (row("Mirror in app window", IconName::AppWindow).disabled(none), Pick::MirrorInApp),
            (
                row("Open phone screen in desktop mode", IconName::Smartphone)
                    .keywords(["pane", "dex", "phone"])
                    .disabled(none),
                Pick::OpenPhonePane,
            ),
            (row("Take a screenshot", IconName::Camera).action(Box::new(TakeScreenshot)).disabled(none), Pick::Done),
            (
                row("Take a scrolling screenshot", IconName::ScrollText)
                    .keywords(["stitch", "tall", "long", "capture"])
                    .disabled(none),
                Pick::ScrollShot,
            ),
            (
                row("Send files to the phone…", IconName::Upload).keywords(["upload", "push"]).disabled(none),
                Pick::SendFiles,
            ),
            (
                row("Copy phone clipboard to PC", IconName::Clipboard).keywords(["paste"]).disabled(none),
                Pick::PullClipboard,
            ),
            (row("Send PC clipboard to phone", IconName::Copy).keywords(["copy"]).disabled(none), Pick::PushClipboard),
            (row("Refresh devices", IconName::RefreshCw).keywords(["reload", "adb"]), Pick::Refresh),
            (row("Connect over Wi-Fi…", IconName::Wifi).keywords(["wireless", "pair", "qr"]), Pick::Wireless),
            (
                row(if self.sidebar_open { "Hide sidebar" } else { "Show sidebar" }, IconName::PanelLeft)
                    .keywords(["devices", "panel"])
                    .action(Box::new(ToggleSidebar)),
                Pick::Done,
            ),
            (
                row(if self.log_open { "Hide logs" } else { "Show logs" }, IconName::Terminal)
                    .action(Box::new(ToggleLogs)),
                Pick::Done,
            ),
            (
                row("Run connection doctor", IconName::Stethoscope)
                    .keywords(["diagnose", "health", "adb", "5037", "doctor"]),
                Pick::Doctor,
            ),
            (
                row(
                    if self.mic_running { "Stop phone mic stream" } else { "Start phone mic stream" },
                    if self.mic_running { IconName::MicOff } else { IconName::Mic },
                )
                .keywords(["audio", "microphone", "micpy", "sar", "voice"])
                .disabled(!self.mic_running && none),
                Pick::ToggleMicStream,
            ),
            (
                row(
                    if self.virtual_mic.active { "Stop SAR virtual mic" } else { "Activate SAR virtual mic" },
                    IconName::AudioWaveform,
                )
                .keywords(["virtual", "microphone", "sar", "rename"])
                .disabled(!self.virtual_mic.active && self.sar_available != Some(true)),
                Pick::ToggleVirtualMic,
            ),
            (
                row("Open Windows Volume Mixer", IconName::ExternalLink)
                    .keywords(["audio", "mixer", "volume", "sound"]),
                Pick::OpenVolumeMixer,
            ),
            (
                row("Check for scrcpy updates", IconName::RefreshCw).keywords(["update", "tools", "scrcpy"]),
                Pick::CheckToolUpdates,
            ),
            (
                row("Install / update scrcpy + adb", IconName::Download)
                    .keywords(["scrcpy", "adb", "tools", "download"]),
                Pick::InstallScrcpy,
            ),
            #[cfg(windows)]
            (
                row(
                    &format!(
                        "Install bundled SAR virtual mic driver (v{})",
                        droidiord_core::mic::sar_installer::PINNED_SAR_VERSION
                    ),
                    IconName::Download,
                )
                .keywords(["sar", "virtual mic", "driver", "audio"]),
                Pick::InstallSar,
            ),
            (
                row(if self.desk.on { "Leave desktop mode" } else { "Enter desktop mode" }, IconName::LayoutDashboard)
                    .keywords(["dex", "desktop", "windows"])
                    .action(Box::new(ToggleDesktopMode)),
                Pick::Done,
            ),
        ];

        let mut layout = Vec::new();
        if has_windows {
            layout.push((
                row("Arrange windows: Grid", IconName::LayoutGrid).keywords(["tile", "layout"]),
                Pick::Arrange("grid"),
            ));
            layout.push((
                row("Arrange windows: Side by side", IconName::Columns2).keywords(["split", "tile"]),
                Pick::Arrange("side-by-side"),
            ));
            layout.push((
                row("Arrange windows: Cascade", IconName::Layers).keywords(["stack", "tile"]),
                Pick::Arrange("cascade"),
            ));
            layout.push((
                row("Minimize all windows", IconName::Minimize2).keywords(["show desktop", "hide"]),
                Pick::Arrange("minimize-all"),
            ));
        }

        let mut devices = Vec::new();
        for device in self.devices.iter().filter(|d| d.is_online()) {
            let serial = device.serial.clone();
            let name = self.device_label(&serial);
            let chosen = self.selected.as_ref() == Some(&serial);
            devices.push((
                row(&format!("Use {name}"), IconName::Smartphone).keywords([serial.clone()]).checked(chosen),
                Pick::Select(serial.clone()),
            ));
            let mirror = if self.running.contains(&serial) {
                (row(&format!("Stop mirroring {name}"), IconName::Square), Pick::Stop(serial.clone()))
            } else {
                (row(&format!("Mirror {name}"), IconName::Play), Pick::Mirror(serial.clone()))
            };
            devices.push((mirror.0.keywords([serial]), mirror.1));
        }

        let tabs = Tab::ALL
            .iter()
            .map(|&tab| (row(&format!("Go to {}", tab.label()), tab.icon()).checked(tab == self.tab), Pick::Tab(tab)))
            .collect();

        let folders = vec![
            (row("Open Downloads folder", IconName::Download).keywords(["files", "received"]), Pick::OpenDownloads),
            (row("Open Screenshots folder", IconName::Image).keywords(["pictures", "captures"]), Pick::OpenPictures),
        ];

        let themes = THEMES
            .iter()
            .map(|t| {
                (
                    row(&format!("Theme: {}", t.name), IconName::Palette)
                        .keywords(["color", "appearance", t.id])
                        .checked(t.id == current_theme),
                    Pick::Theme(t.id),
                )
            })
            .collect();

        vec![
            ("Actions", actions),
            ("Window layout", layout),
            ("Devices", devices),
            ("Tabs", tabs),
            ("Folders", folders),
            ("Themes", themes),
        ]
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let mut command = Command::new(&self.palette)
            .large()
            .bordered(false)
            .max_h(px(420.0))
            .placeholder("Type a command, a tab, a device, or a theme…");
        // Groups come in order with no ungrouped rows, so a row's section is its group index.
        let mut picks = Vec::new();
        for (label, rows) in self.palette_groups(cx).into_iter().filter(|(_, rows)| !rows.is_empty()) {
            let (items, group_picks): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
            command = command.group(CommandGroup::new().label(label).items(items));
            picks.push(group_picks);
        }
        let picks = Rc::new(picks);
        let confirm_owner = cx.weak_entity();
        let cancel_owner = cx.weak_entity();
        let command = command
            .on_confirm(move |ix: IndexPath, window, cx| {
                let pick = picks.get(ix.section).and_then(|group| group.get(ix.row)).cloned();
                let _ = confirm_owner.update(cx, |app, cx| app.run_pick(pick, window, cx));
            })
            .on_cancel(move |window, cx| {
                let _ = cancel_owner.update(cx, |app, cx| app.close_palette(window, cx));
            });

        let footer = h_flex()
            .gap_3()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(p.border)
            .bg(alpha(p.surface, 0.8))
            .text_xs()
            .text_color(p.text_dim)
            .child(h_flex().gap_1().items_center().child(Kbd::label("↑↓")).child("Navigate"))
            .child(h_flex().gap_1().items_center().child(Kbd::label("Enter")).child("Run"))
            .child(h_flex().gap_1().items_center().child(Kbd::label("Esc")).child("Close"))
            .child(div().flex_1())
            .child(div().text_xs().text_color(alpha(p.text_dim, 0.7)).child("Ctrl+1–7 tabs · Ctrl+B sidebar"));

        div()
            .id("palette-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(alpha(gpui_kit::black(), 0.52))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(68.0))
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_palette(window, cx)))
            .child(
                v_flex()
                    .id("palette-card")
                    .w(px(600.0))
                    .bg(p.surface2)
                    .border_1()
                    .border_color(p.border)
                    .rounded(px(14.0))
                    .shadow_2xl()
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(command)
                    .child(footer),
            )
    }
}
