//! The window layout: header, app menu, sidebar, tabs, log dock, modal.

mod apps;
mod audio;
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
use crate::theme::{self, THEMES, alpha};
use crate::updates::UpdatePhase;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::tab::{Tab as KitTab, TabBar};
use gpui_kit::component::{Icon, Side, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, ExternalPaths, FontWeight, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, linear_color_stop, linear_gradient, px,
};
use widgets::{battery_icon, chip, empty_with_icon, hint, status_dot};

impl Render for DroidApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = theme::palette(cx);
        let modal = self.modal.clone().map(|m| self.render_modal(m, cx));
        let palette = self.palette_open.then(|| self.render_palette(cx));
        let body: AnyElement = if self.desk.on {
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
            .on_action(cx.listener(Self::on_snap_pane_left))
            .on_action(cx.listener(Self::on_snap_pane_right))
            .on_action(cx.listener(Self::on_snap_pane_maximize))
            .on_action(cx.listener(Self::on_snap_pane_restore))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_tab_mirror))
            .on_action(cx.listener(Self::on_tab_desktop))
            .on_action(cx.listener(Self::on_tab_apps))
            .on_action(cx.listener(Self::on_tab_files))
            .on_action(cx.listener(Self::on_tab_wall))
            .on_action(cx.listener(Self::on_tab_audio))
            .on_action(cx.listener(Self::on_tab_settings))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.on_files_dropped(paths.paths().to_vec(), window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &gpui_kit::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && (this.start_menu_open || this.open_folder.is_some() || this.desk_drawer_open)
                {
                    this.start_menu_open = false;
                    this.open_folder = None;
                    this.desk_drawer_open = false;
                    cx.notify();
                }
            }))
            .child(body)
            .children(modal)
            .children(palette)
    }
}

impl DroidApp {
    /// The normal layout: header, optional sidebar, tabs and the log dock.
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let header = self.render_header(window, cx);
        let sidebar = self.sidebar_open.then(|| self.render_sidebar(window, cx));
        let tabs = self.render_tab_bar(cx);
        let content: AnyElement = match self.tab {
            Tab::Mirror => self.render_mirror(window, cx).into_any_element(),
            Tab::Desktop => self.render_desktop(window, cx).into_any_element(),
            Tab::Apps => self.render_apps(cx).into_any_element(),
            Tab::Files => self.render_files(cx).into_any_element(),
            Tab::Wall => self.render_wall(window, cx).into_any_element(),
            Tab::Audio => self.render_audio(cx).into_any_element(),
            Tab::Settings => self.render_settings(window, cx).into_any_element(),
        };
        let dock = self.render_log_dock(window, cx);

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(header)
            .child(
                h_flex().flex_1().w_full().min_w_0().min_h_0().overflow_hidden().items_start().children(sidebar).child(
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
        let errors = self.logs.error_count();
        let scrcpy_missing = self.scrcpy_info.as_ref().is_some_and(|i| !i.found);
        let scrcpy_unsafe = self
            .scrcpy_info
            .as_ref()
            .and_then(|i| i.version.as_deref())
            .is_some_and(droidiord_core::system::below_security_floor);

        let scrcpy_update = self.tools_update.as_ref().filter(|u| u.update_available && u.downloadable).cloned();
        let tools: AnyElement = if let Some((stage, percent)) = &self.download {
            h_flex()
                .gap_2()
                .child(chip(theme::sky(), format!("scrcpy: {stage} {percent}%")))
                .child(div().w(px(110.0)).child(Progress::new("tools-progress").value(f32::from(*percent))))
                .into_any_element()
        } else if let Some((stage, percent)) = &self.sar_install {
            h_flex()
                .gap_2()
                .child(chip(theme::purple(), format!("SAR: {stage} {percent}%")))
                .child(div().w(px(100.0)).child(Progress::new("hdr-sar-progress").value(f32::from(*percent))))
                .into_any_element()
        } else if scrcpy_missing || scrcpy_unsafe {
            Button::new("install-tools")
                .small()
                .warning()
                .icon(IconName::TriangleAlert)
                .label(if scrcpy_missing { "Install scrcpy" } else { "Update scrcpy (< 3.3.4)" })
                .tooltip(if scrcpy_missing {
                    "scrcpy was not found. Click to download the official build."
                } else {
                    "scrcpy is below 3.3.4 (CVE-2025-34449). Click to update."
                })
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.install_tools(window, cx)))
                .into_any_element()
        } else if let Some(update) = scrcpy_update {
            let cur = update.current.as_deref().unwrap_or("?").to_string();
            let latest = update.latest.clone();
            let custom_active = droidiord_core::scrcpy::custom_bin_dir().is_some();
            Button::new("update-scrcpy-hdr")
                .small()
                .outline()
                .icon(IconName::Download)
                .label(format!("Update scrcpy ({cur} → {latest})"))
                .tooltip(if custom_active {
                    "Custom scrcpy path is active. Open Settings to switch back or update managed scrcpy."
                } else {
                    "Download & verify the latest official scrcpy + adb release."
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    if custom_active {
                        this.switch_tab(Tab::Settings, window, cx);
                    } else {
                        this.install_tools(window, cx);
                    }
                }))
                .into_any_element()
        } else {
            let version = self
                .scrcpy_info
                .as_ref()
                .and_then(|i| i.version.clone())
                .map(|v| v.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
                .unwrap_or_else(|| "checking tools…".into());
            h_flex()
                .flex_none()
                .gap_1()
                .px_2()
                .py(px(2.0))
                .rounded(px(999.0))
                .bg(alpha(p.text, 0.05))
                .border_1()
                .border_color(alpha(p.border, 0.8))
                .text_xs()
                .text_color(p.text_dim)
                .child(Icon::new(IconName::Shield).xsmall().text_color(theme::emerald()))
                .child(version)
                .into_any_element()
        };

        let brand_badge = div()
            .flex_none()
            .w(px(26.0))
            .h(px(26.0))
            .rounded(px(8.0))
            .bg(linear_gradient(135.0, linear_color_stop(p.accent, 0.0), linear_color_stop(p.accent2, 1.0)))
            .flex()
            .items_center()
            .justify_center()
            .text_color(gpui_kit::black())
            .child(Icon::new(IconName::MonitorSmartphone).small());

        h_flex()
            .flex_none()
            .h(px(50.0))
            .px_3()
            .gap_2()
            .justify_between()
            .bg(p.surface)
            .border_b_1()
            .border_color(p.border)
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(self.render_app_menu(cx))
                    .child(
                        Button::new("toggle-sidebar")
                            .small()
                            .ghost()
                            .icon(if self.sidebar_open { IconName::PanelLeftClose } else { IconName::PanelLeftOpen })
                            .tooltip("Toggle sidebar (Ctrl+B)")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.on_toggle_sidebar(&crate::app::ToggleSidebar, window, cx)
                            })),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(p.border))
                    .child(brand_badge)
                    .child(div().text_base().font_weight(FontWeight::BLACK).text_color(p.text).child(brand::NAME))
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_dim)
                            .truncate()
                            .child(crate::build_info::describe(&self.build)),
                    ),
            )
            .children(self.render_header_device_pill(cx))
            .when(self.mic_running || self.virtual_mic.active, |el| {
                let label = if self.mic_running {
                    self.virtual_mic.mic_name.clone().unwrap_or_else(|| "Mic live".into())
                } else {
                    self.virtual_mic.mic_name.clone().unwrap_or_else(|| "Virtual mic".into())
                };
                el.child(
                    Button::new("hdr-mic-pill")
                        .xsmall()
                        .outline()
                        .icon(IconName::Mic)
                        .label(label)
                        .tooltip("Open Audio / Mic tab (Ctrl+6)")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.switch_tab(Tab::Audio, window, cx);
                        })),
                )
            })
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .child(tools)
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_1p5()
                            .px_2()
                            .py(px(2.0))
                            .rounded(px(999.0))
                            .bg(alpha(if online > 0 { theme::emerald() } else { p.text_dim }, 0.14))
                            .text_xs()
                            .text_color(if online > 0 { theme::emerald() } else { p.text_dim })
                            .child(status_dot(if online > 0 { theme::emerald() } else { p.text_dim }, 6.0))
                            .child(format!("{online} online")),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .child(
                                Button::new("open-palette")
                                    .small()
                                    .outline()
                                    .icon(IconName::Search)
                                    .label("Commands…")
                                    .tooltip("Open command palette (Ctrl+K)")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.on_toggle_palette(&crate::app::TogglePalette, window, cx)
                                    })),
                            )
                            .child(Kbd::label("Ctrl+K")),
                    )
                    .child(
                        Button::new("toggle-logs")
                            .small()
                            .ghost()
                            .toggled(self.log_open)
                            .icon(IconName::Terminal)
                            .label("Logs")
                            .tooltip("Toggle logs & console (Ctrl+`)")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.log_open = !this.log_open;
                                cx.notify();
                            })),
                    )
                    .when(errors > 0, |el| el.child(chip(theme::rose(), format!("{errors}")))),
            )
    }

    fn render_header_device_pill(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = theme::palette(cx);
        let device = self.selected_device()?;
        let serial = device.serial.clone();
        let online = device.is_online();
        let running = self.running.contains(&serial);
        let label = self.device_label(&serial);
        let battery = self.telemetry.get(&serial).and_then(|t| {
            let level = t.battery_level?;
            Some((level, t.is_charging == Some(true)))
        });
        let dot_color = if running {
            theme::emerald()
        } else if online {
            theme::sky()
        } else {
            theme::amber()
        };
        Some(
            h_flex()
                .flex_none()
                .gap_2()
                .px_2p5()
                .py(px(3.0))
                .rounded(px(999.0))
                .bg(p.surface2)
                .border_1()
                .border_color(if running { alpha(theme::emerald(), 0.45) } else { p.border })
                .child(status_dot(dot_color, 7.0))
                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).max_w(px(160.0)).truncate().child(label))
                .when_some(battery, |el, (level, charging)| {
                    let color = if level > 20 { theme::emerald() } else { theme::rose() };
                    el.child(
                        h_flex()
                            .gap_1()
                            .text_xs()
                            .text_color(color)
                            .child(Icon::new(battery_icon(level, charging)).xsmall())
                            .child(format!("{level}%")),
                    )
                })
                .when(online, |el| {
                    el.child(
                        Button::new("hdr-desk-mode")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Maximize2)
                            .tooltip("Enter desktop mode (Ctrl+Shift+D)")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.set_desktop_mode(true, window, cx);
                            })),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_app_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let selected = self.selected.clone();
        let online = self.selected_device().is_some_and(|d| d.is_online());
        let running = selected.as_ref().is_some_and(|s| self.running.contains(s));
        let desk_on = self.desk.on;
        let sidebar_open = self.sidebar_open;
        let log_open = self.log_open;
        let current_theme = theme::current_id(cx);
        let current_tab = self.tab;

        Button::new("app-menu")
            .small()
            .ghost()
            .icon(IconName::Menu)
            .tooltip("Application menu")
            .dropdown_menu(move |menu, window, cx| {
                let w_mirror = weak.clone();
                let w_inapp = weak.clone();
                let w_shot = weak.clone();
                let w_wifi = weak.clone();
                let w_refresh = weak.clone();
                let w_desk = weak.clone();
                let w_side = weak.clone();
                let w_logs = weak.clone();
                let w_palette = weak.clone();
                let w_themes = weak.clone();
                let w_tabs = weak.clone();
                let w_settings = weak.clone();
                let mirror_serial = selected.clone();
                let shot_serial = selected.clone();

                menu.min_w(px(230.0))
                    .check_side(Side::Right)
                    .label("Device")
                    .item(
                        PopupMenuItem::new(if running { "Stop mirroring" } else { "Start mirroring" })
                            .icon(if running { IconName::Square } else { IconName::Play })
                            .disabled(!online && !running)
                            .on_click(move |_, window, cx| {
                                let serial = mirror_serial.clone();
                                let _ = w_mirror.update(cx, |app, cx| {
                                    if let Some(serial) = serial {
                                        if app.running.contains(&serial) {
                                            app.stop_mirror(&serial, window, cx);
                                        } else {
                                            app.start_mirror(&serial, window, cx);
                                        }
                                        cx.notify();
                                    }
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Mirror in app window")
                            .icon(IconName::AppWindow)
                            .disabled(!online)
                            .on_click(move |_, window, cx| {
                                let _ = w_inapp.update(cx, |app, cx| app.open_screen_in_app(window, cx));
                            }),
                    )
                    .item(PopupMenuItem::new("Take screenshot").icon(IconName::Camera).disabled(!online).on_click(
                        move |_, window, cx| {
                            let serial = shot_serial.clone();
                            let _ = w_shot.update(cx, |app, cx| {
                                if let Some(serial) = serial {
                                    app.screenshot(serial, window, cx);
                                }
                            });
                        },
                    ))
                    .item(PopupMenuItem::new("Connect over Wi-Fi…").icon(IconName::Wifi).on_click(
                        move |_, window, cx| {
                            let _ = w_wifi.update(cx, |app, cx| {
                                app.set_desktop_mode(false, window, cx);
                                app.sidebar_open = true;
                                app.wireless_open = true;
                                cx.notify();
                            });
                        },
                    ))
                    .item(PopupMenuItem::new("Refresh devices").icon(IconName::RefreshCw).on_click(
                        move |_, window, cx| {
                            let _ = w_refresh.update(cx, |app, cx| {
                                app.refresh_devices(window, cx);
                                app.find_local_targets(window, cx);
                            });
                        },
                    ))
                    .separator()
                    .label("Workspace")
                    .item(
                        PopupMenuItem::new(if desk_on { "Leave desktop mode" } else { "Enter desktop mode" })
                            .icon(IconName::LayoutDashboard)
                            .on_click(move |_, window, cx| {
                                let _ = w_desk.update(cx, |app, cx| app.set_desktop_mode(!desk_on, window, cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new(if sidebar_open { "Hide sidebar" } else { "Show sidebar" })
                            .icon(IconName::PanelLeft)
                            .on_click(move |_, window, cx| {
                                let _ = w_side.update(cx, |app, cx| {
                                    app.on_toggle_sidebar(&crate::app::ToggleSidebar, window, cx)
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(if log_open { "Hide logs" } else { "Show logs" })
                            .icon(IconName::Terminal)
                            .on_click(move |_, _, cx| {
                                let _ = w_logs.update(cx, |app, cx| {
                                    app.log_open = !app.log_open;
                                    cx.notify();
                                });
                            }),
                    )
                    .item(PopupMenuItem::new("Command palette…").icon(IconName::Search).on_click(
                        move |_, window, cx| {
                            let _ = w_palette
                                .update(cx, |app, cx| app.on_toggle_palette(&crate::app::TogglePalette, window, cx));
                        },
                    ))
                    .separator()
                    .submenu_with_icon(Some(Icon::new(IconName::Palette)), "Theme", window, cx, move |sub, _, _| {
                        let mut sub = sub.min_w(px(190.0)).check_side(Side::Right);
                        for t in THEMES {
                            let weak = w_themes.clone();
                            let id = t.id;
                            sub = sub.item(PopupMenuItem::new(t.name).checked(id == current_theme).on_click(
                                move |_, _, cx| {
                                    let _ = weak.update(cx, |app, cx| {
                                        theme::apply(id, cx);
                                        let _ = app.store.set_setting("theme", id);
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        sub
                    })
                    .submenu_with_icon(Some(Icon::new(IconName::Layers)), "Go to", window, cx, move |sub, _, _| {
                        let mut sub = sub.min_w(px(180.0)).check_side(Side::Right);
                        for tab in Tab::ALL {
                            let weak = w_tabs.clone();
                            sub = sub.item(
                                PopupMenuItem::new(tab.label()).icon(tab.icon()).checked(tab == current_tab).on_click(
                                    move |_, window, cx| {
                                        let _ = weak.update(cx, |app, cx| app.switch_tab(tab, window, cx));
                                    },
                                ),
                            );
                        }
                        sub
                    })
                    .separator()
                    .item(PopupMenuItem::new("Settings…").icon(IconName::Settings).on_click(move |_, window, cx| {
                        let _ = w_settings.update(cx, |app, cx| app.switch_tab(Tab::Settings, window, cx));
                    }))
            })
            .into_any_element()
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let index = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0);
        let online_count = self.devices.iter().filter(|d| d.is_online()).count();
        let selected_online = self.selected_device().is_some_and(|d| d.is_online());
        let open_windows = self.dex_windows.len() + self.app_windows.len() + self.desk.panes.len();
        let active_transfers = self.transfers.active_count();
        let update_ready = matches!(self.update, UpdatePhase::Available(_) | UpdatePhase::Ready(_));

        let tabs = Tab::ALL.iter().map(|&t| {
            let badge: Option<AnyElement> = match t {
                Tab::Mirror if !self.running.is_empty() => Some(status_dot(theme::emerald(), 6.0).into_any_element()),
                Tab::Desktop if open_windows > 0 => {
                    Some(chip(theme::sky(), open_windows.to_string()).into_any_element())
                }
                Tab::Files if active_transfers > 0 => {
                    Some(chip(theme::amber(), active_transfers.to_string()).into_any_element())
                }
                Tab::Wall if online_count > 1 => Some(chip(p.text_dim, online_count.to_string()).into_any_element()),
                Tab::Audio if self.mic_running || self.virtual_mic.active => {
                    Some(status_dot(theme::emerald(), 6.0).into_any_element())
                }
                Tab::Settings if update_ready => Some(status_dot(p.accent, 6.0).into_any_element()),
                _ => None,
            };
            KitTab::new().child(
                h_flex().gap_1p5().items_center().child(Icon::new(t.icon()).xsmall()).child(t.label()).children(badge),
            )
        });

        TabBar::new("main-tabs")
            .underline()
            .selected_index(index)
            .on_click(cx.listener(|this, index: &usize, window, cx| {
                this.switch_tab(Tab::ALL[*index], window, cx);
            }))
            .children(tabs)
            .when(selected_online, |bar| {
                bar.suffix(
                    div().pr_3().flex().items_center().child(
                        Button::new("tab-desktop-mode")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Maximize2)
                            .label("Desktop mode")
                            .tooltip("Open full-window desktop mode (Ctrl+Shift+D)")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.set_desktop_mode(true, window, cx);
                            })),
                    ),
                )
            })
    }

    fn render_modal(&self, modal: Modal, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let (icon, title, subtitle, confirm) = match modal {
            Modal::SavePreset => {
                (IconName::Star, "Save preset", "Store the current mirroring configuration for reuse.", "Save")
            }
            Modal::RenamePreset(_) => {
                (IconName::Pencil, "Rename preset", "Choose a new name for this preset.", "Rename")
            }
            Modal::NewFolder => {
                (IconName::FolderPlus, "New desktop folder", "Group app shortcuts together on your desktop.", "Create")
            }
            Modal::RenameFolder(_) => {
                (IconName::Pencil, "Rename folder", "Choose a new label for this desktop folder.", "Rename")
            }
            Modal::Reply { .. } => {
                (IconName::MessageSquare, "Reply from the PC", "Send a reply through the phone notification.", "Send")
            }
            Modal::RenamePhoneFile { .. } => {
                (IconName::Pencil, "Rename on the phone", "Enter the new file or folder name.", "Rename")
            }
            Modal::NewPhoneFolder { .. } => (
                IconName::FolderPlus,
                "New folder on the phone",
                "Create a subfolder in the current directory.",
                "Create",
            ),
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
            .on_key_down(cx.listener(|this, e: &gpui_kit::KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    this.close_modal(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                v_flex()
                    .id("modal-card")
                    .w(px(440.0))
                    .overflow_hidden()
                    .bg(p.surface2)
                    .border_1()
                    .border_color(p.border)
                    .rounded(px(16.0))
                    .shadow_2xl()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(div().h(px(3.0)).w_full().bg(p.accent))
                    .child(
                        v_flex()
                            .gap_3()
                            .p_5()
                            .child(
                                h_flex()
                                    .gap_2p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .w(px(34.0))
                                            .h(px(34.0))
                                            .rounded(px(10.0))
                                            .bg(alpha(p.accent, 0.16))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(p.accent)
                                            .child(Icon::new(icon).small()),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(div().text_base().font_weight(FontWeight::BOLD).child(title))
                                            .child(hint(&p, subtitle)),
                                    ),
                            )
                            .child(Input::new(&self.inputs.modal_name).small())
                            .child(
                                h_flex()
                                    .gap_2()
                                    .justify_end()
                                    .pt_1()
                                    .child(Button::new("modal-cancel").small().label("Cancel").on_click(
                                        cx.listener(|this, _: &ClickEvent, window, cx| this.close_modal(window, cx)),
                                    ))
                                    .child(Button::new("modal-confirm").small().primary().label(confirm).on_click(
                                        cx.listener(|this, _: &ClickEvent, window, cx| this.confirm_modal(window, cx)),
                                    )),
                            ),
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
            empty_with_icon(
                &p,
                IconName::Smartphone,
                "No device selected",
                "Connect an Android phone over USB or Wi-Fi with USB debugging on.",
            )
            .child(
                h_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("empty-wifi")
                            .small()
                            .primary()
                            .icon(IconName::Wifi)
                            .label("Connect over Wi-Fi")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.sidebar_open = true;
                                this.wireless_open = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("empty-refresh")
                            .small()
                            .icon(IconName::RefreshCw)
                            .label("Refresh devices")
                            .loading(self.is_busy("devices"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.refresh_devices(window, cx);
                                this.find_local_targets(window, cx);
                            })),
                    ),
            )
            .into_any_element(),
        )
    }
}
