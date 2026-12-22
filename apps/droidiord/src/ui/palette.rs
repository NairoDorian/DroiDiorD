//! The command palette (Ctrl+K): jump to a tab, pick or mirror a device, run a quick action.

use crate::app::{
    DroidApp, StartMirror, StopMirror, Tab, TakeScreenshot, ToggleDesktopMode, ToggleLogs, TogglePalette,
};
use crate::theme::{self, alpha};
use gpui_kit::component::command::{Command, CommandGroup, CommandItem};
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _, v_flex};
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
    Refresh,
    Wireless,
    SendFiles,
    PullClipboard,
    PushClipboard,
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
        if self.palette_open {
            self.palette_open = false;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn run_pick(&mut self, pick: Option<Pick>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(window, cx);
        match pick {
            None | Some(Pick::Done) => {}
            Some(Pick::Tab(tab)) => {
                self.tab = tab;
                self.load_tab_data(window, cx);
            }
            Some(Pick::Select(serial)) => self.select_device(Some(serial), window, cx),
            Some(Pick::Mirror(serial)) => self.start_mirror(&serial, window, cx),
            Some(Pick::Stop(serial)) => self.stop_mirror(&serial, window, cx),
            Some(Pick::Refresh) => self.refresh_devices(window, cx),
            Some(Pick::Wireless) => self.wireless_open = true,
            Some(Pick::SendFiles) => {
                let serials = self.selected.iter().cloned().collect();
                self.pick_and_send_files(serials, window, cx);
            }
            Some(Pick::PullClipboard) => self.pull_clipboard(window, cx),
            Some(Pick::PushClipboard) => self.push_clipboard(window, cx),
        }
        cx.notify();
    }

    /// Rows by group, built fresh on each render so they follow the devices and the selection.
    fn palette_groups(&self) -> Vec<Group> {
        let none = self.selected.is_none();
        let running = self.selected.as_ref().is_some_and(|s| self.running.contains(s));
        let row = |label: &str| CommandItem::new().label(label.to_string());

        let actions = vec![
            (row("Start mirroring").action(Box::new(StartMirror)).disabled(none || running), Pick::Done),
            (row("Stop mirroring").action(Box::new(StopMirror)).disabled(!running), Pick::Done),
            (row("Take a screenshot").action(Box::new(TakeScreenshot)).disabled(none), Pick::Done),
            (row("Send files to the phone…").keywords(["upload", "push"]).disabled(none), Pick::SendFiles),
            (row("Copy the phone clipboard to this PC").keywords(["paste"]).disabled(none), Pick::PullClipboard),
            (row("Send this PC's clipboard to the phone").keywords(["copy"]).disabled(none), Pick::PushClipboard),
            (row("Refresh devices").keywords(["reload", "adb"]), Pick::Refresh),
            (row("Connect over Wi-Fi…").keywords(["wireless", "pair", "qr"]), Pick::Wireless),
            (row(if self.log_open { "Hide logs" } else { "Show logs" }).action(Box::new(ToggleLogs)), Pick::Done),
            (
                row(if self.desk.on { "Leave desktop mode" } else { "Enter desktop mode" })
                    .keywords(["dex", "full screen", "windows"])
                    .action(Box::new(ToggleDesktopMode)),
                Pick::Done,
            ),
        ];

        let mut devices = Vec::new();
        for device in self.devices.iter().filter(|d| d.is_online()) {
            let serial = device.serial.clone();
            let name = self.device_label(&serial);
            let chosen = self.selected.as_ref() == Some(&serial);
            devices.push((
                row(&format!("Use {name}")).keywords([serial.clone()]).checked(chosen),
                Pick::Select(serial.clone()),
            ));
            let mirror = if self.running.contains(&serial) {
                (row(&format!("Stop mirroring {name}")), Pick::Stop(serial.clone()))
            } else {
                (row(&format!("Mirror {name}")), Pick::Mirror(serial.clone()))
            };
            devices.push((mirror.0.keywords([serial]), mirror.1));
        }

        let tabs = Tab::ALL
            .iter()
            .map(|&tab| (row(&format!("Go to {}", tab.label())).checked(tab == self.tab), Pick::Tab(tab)));
        vec![("Actions", actions), ("Devices", devices), ("Tabs", tabs.collect())]
    }

    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let mut command = Command::new(&self.palette)
            .large()
            .bordered(false)
            .max_h(px(420.0))
            .placeholder("Type a command, a tab or a device…");
        // Groups come in order with no ungrouped rows, so a row's section is its group index.
        let mut picks = Vec::new();
        for (label, rows) in self.palette_groups().into_iter().filter(|(_, rows)| !rows.is_empty()) {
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

        div()
            .id("palette-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(alpha(gpui_kit::black(), 0.45))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(72.0))
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_palette(window, cx)))
            .child(
                v_flex()
                    .id("palette-card")
                    .w(px(560.0))
                    .bg(p.surface2)
                    .border_1()
                    .border_color(p.border)
                    .rounded(px(12.0))
                    .overflow_hidden()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(command),
            )
    }
}
