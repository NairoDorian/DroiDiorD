//! The window layout: header, sidebar, tabs, log dock, modal.

mod apps;
pub mod deskmode;
mod desktop;
pub mod feed;
pub mod files;
mod logs;
mod mirror;
mod palette;
mod settings;
mod sidebar;
mod wall;
pub mod widgets;

use crate::app::{DroidApp, KEY_CONTEXT, Modal, Tab};
use crate::theme::{self, alpha};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::tab::TabBar;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, ClickEvent, Context, ExternalPaths, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use widgets::{chip, hint};

impl Render for DroidApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        // Every state change ends in a render, so the tray follows devices and mirrors from here.
        self.sync_tray();
        let modal = self.modal.clone().map(|m| self.render_modal(m, cx));
        let palette = self.palette_open.then(|| self.render_palette(cx));
        let body: AnyElement = if self.desk.on {
            self.fit_panes(window, cx);
            self.render_desktop_surface(window, cx).into_any_element()
        } else {
            self.render_main(window, cx).into_any_element()
        };

        div()
            .id("droidiord-root")
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .relative()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.text)
            .text_sm()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_start_mirror))
            .on_action(cx.listener(Self::on_stop_mirror))
            .on_action(cx.listener(Self::on_screenshot))
            .on_action(cx.listener(Self::on_toggle_logs))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_toggle_palette))
            .on_action(cx.listener(Self::on_toggle_desktop_mode))
            .on_action(cx.listener(Self::on_next_pane))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.on_files_dropped(paths.paths().to_vec(), window, cx);
            }))
            .child(body)
            .children(modal)
            .children(palette)
    }
}

impl DroidApp {
    /// The normal layout: header, sidebar, tabs and the log dock.
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let header = self.render_header(window, cx);
        let sidebar = self.render_sidebar(window, cx);
        let tabs = self.render_tab_bar(cx);
        let content: AnyElement = match self.tab {
            Tab::Mirror => self.render_mirror(window, cx).into_any_element(),
            Tab::Desktop => self.render_desktop(window, cx).into_any_element(),
            Tab::Apps => self.render_apps(window, cx).into_any_element(),
            Tab::Files => self.render_files(cx).into_any_element(),
            Tab::Wall => self.render_wall(window, cx).into_any_element(),
            Tab::Settings => self.render_settings(window, cx).into_any_element(),
        };
        let dock = self.render_log_dock(window, cx);

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(header)
            .child(
                h_flex().flex_1().w_full().min_w_0().min_h_0().overflow_hidden().items_start().child(sidebar).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .child(tabs)
                        .child(div().flex_1().min_w_0().min_h_0().overflow_hidden().child(content)),
                ),
            )
            .child(dock)
    }

    fn render_header(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let online = self.devices.iter().filter(|d| d.is_online()).count();
        let scrcpy_missing = self.scrcpy_info.as_ref().is_some_and(|i| !i.found);
        let scrcpy_unsafe = self
            .scrcpy_info
            .as_ref()
            .and_then(|i| i.version.as_deref())
            .is_some_and(droidiord_core::system::below_security_floor);

        let tools: AnyElement = if let Some((stage, percent)) = &self.download {
            h_flex()
                .gap_2()
                .child(chip(theme::sky(), format!("scrcpy: {stage} {percent}%")))
                .child(div().w(px(120.0)).child(Progress::new("tools-progress").value(f32::from(*percent))))
                .into_any_element()
        } else if scrcpy_missing || scrcpy_unsafe {
            Button::new("install-tools")
                .small()
                .warning()
                .label(if scrcpy_missing {
                    "scrcpy not found: install it"
                } else {
                    "scrcpy below 3.3.4 (CVE-2025-34449): update"
                })
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.install_tools(window, cx)))
                .into_any_element()
        } else {
            let version = self
                .scrcpy_info
                .as_ref()
                .and_then(|i| i.version.clone())
                .map(|v| v.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
                .unwrap_or_else(|| "checking tools…".into());
            chip(p.text_dim, version).into_any_element()
        };

        h_flex()
            .flex_none()
            .h(px(48.0))
            .px_4()
            .gap_3()
            .justify_between()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BLACK)
                            .text_color(p.accent)
                            .child("Droi")
                            .child(div().text_color(p.accent2).child("Dior"))
                            .child("D")
                            .flex()
                            .flex_row(),
                    )
                    .child(hint(&p, crate::build_info::describe(&self.build))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(tools)
                    .child(chip(if online > 0 { theme::emerald() } else { p.text_dim }, format!("{online} online")))
                    .child(Button::new("open-palette").small().ghost().label("Commands  Ctrl+K").on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.on_toggle_palette(&crate::app::TogglePalette, window, cx)
                        },
                    )))
                    .child(
                        Button::new("toggle-logs")
                            .small()
                            .ghost()
                            .label(if self.log_open { "Hide logs" } else { "Logs" })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.log_open = !this.log_open;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let index = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0);
        TabBar::new("main-tabs")
            .underline()
            .selected_index(index)
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                this.tab = Tab::ALL[*index];
                this.load_tab_data(window, cx);
                cx.notify();
            }))
            .children(Tab::ALL.iter().map(|t| t.label()))
    }

    fn render_modal(&self, modal: Modal, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let (title, confirm) = match modal {
            Modal::SavePreset => ("Save preset", "Save"),
            Modal::RenamePreset(_) => ("Rename preset", "Rename"),
            Modal::NewFolder => ("New desktop folder", "Create"),
            Modal::Reply { .. } => ("Reply from the PC", "Send"),
            Modal::RenamePhoneFile { .. } => ("Rename on the phone", "Rename"),
            Modal::NewPhoneFolder { .. } => ("New folder on the phone", "Create"),
        };
        div()
            .id("modal-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(alpha(gpui_kit::black(), 0.65))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.close_modal(window, cx)))
            .child(
                v_flex()
                    .id("modal-card")
                    .w(px(420.0))
                    .gap_3()
                    .p_4()
                    .bg(p.surface2)
                    .border_1()
                    .border_color(p.border)
                    .rounded(px(16.0))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(div().text_base().font_weight(FontWeight::BOLD).child(title))
                    .child(Input::new(&self.inputs.modal_name))
                    .child(
                        h_flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("modal-cancel").small().label("Cancel").on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| this.close_modal(window, cx)),
                                ),
                            )
                            .child(Button::new("modal-confirm").small().primary().label(confirm).on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| this.confirm_modal(window, cx)),
                            )),
                    ),
            )
    }

    /// A scrollable column for a tab's content.
    pub(crate) fn scroll_column(id: &'static str) -> gpui_kit::Stateful<gpui_kit::Div> {
        div().id(id).size_full().overflow_y_scroll().p_4().flex().flex_col().gap_3()
    }

    pub(crate) fn when_no_device(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = theme::palette(cx);
        if self.selected_device().is_some() {
            return None;
        }
        Some(
            widgets::empty(
                &p,
                "No device selected",
                "Connect an Android phone over USB or Wi-Fi with USB debugging on.",
            )
            .into_any_element(),
        )
    }
}
