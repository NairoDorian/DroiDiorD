//! Apps tab: the selected device's installed packages and what to do with them.

use super::widgets::{card, chip, hint, picker, section_heading, select_with_icon};
use crate::app::DroidApp;
use crate::theme;
use droidiord_core::apps::InstalledApp;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Icon, Side, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{AnyElement, ClickEvent, Context, FontWeight, IntoElement, ParentElement, Styled, div, px};

impl DroidApp {
    /// Mute / Unmute icon toggle button for one app.
    fn render_mute_button(
        &self,
        pkg: &str,
        muted: bool,
        online: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let pkg = pkg.to_string();
        Button::new(gpui_kit::ElementId::Name(format!("a-mute-{pkg}").into()))
            .xsmall()
            .ghost()
            .toggled(muted)
            .icon(if muted { IconName::VolumeX } else { IconName::Volume2 })
            .tooltip(if muted { "Unmute this app on the phone" } else { "Silence all sound from this app" })
            .disabled(!online)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let Some(serial) = this.selected.clone() else { return };
                let (target, package, found) = (serial.clone(), pkg.clone(), pkg.clone());
                this.run(
                    window,
                    cx,
                    async move { droidiord_core::apps::set_muted(&target, &package, !muted).await },
                    move |app, result, window, cx| match result {
                        Ok(()) => {
                            let list = app.device_apps.get_mut(&serial);
                            if let Some(a) = list.and_then(|l| l.iter_mut().find(|a| a.package_name == found)) {
                                a.muted = !muted;
                            }
                        }
                        Err(e) => app.error(window, cx, format!("Could not change the sound: {e}")),
                    },
                );
            }))
    }

    fn render_app_card(&self, app: &InstalledApp, online: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let pkg = app.package_name.clone();
        let label = app.label.clone();
        let on_taskbar = self.shell.is_pinned(&pkg);
        let (m_pkg, w_pkg, w_label, pin_pkg, pin_label) =
            (pkg.clone(), pkg.clone(), label.clone(), pkg.clone(), label.clone());
        let weak = cx.entity().downgrade();
        let menu_pkg = pkg.clone();
        let menu_label = label.clone();
        let is_system = app.is_system;
        let muted = app.muted;

        card(&p)
            .w(px(300.0))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(self.badge(&pkg, &label, 40.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().font_weight(FontWeight::BOLD).truncate().child(label.clone()))
                            .child(div().text_xs().text_color(p.text_dim).truncate().child(pkg.clone())),
                    )
                    .when(muted, |el| el.child(chip(theme::rose(), "Muted")))
                    .when(is_system, |el| el.child(chip(theme::amber(), "System"))),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("a-window-{pkg}").into()))
                            .xsmall()
                            .primary()
                            .icon(IconName::AppWindow)
                            .label("Window")
                            .disabled(!online)
                            .tooltip("Open in its own window on a virtual display")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let ff = this.shell.default_form_factor.clone();
                                this.launch_app_window(w_pkg.clone(), w_label.clone(), &ff, None, window, cx);
                            })),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("a-mirror-{pkg}").into()))
                            .xsmall()
                            .icon(IconName::MonitorPlay)
                            .label("Mirror")
                            .disabled(!online)
                            .tooltip("Mirror with this app started (--start-app)")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let Some(serial) = this.selected.clone() else { return };
                                let mut config = this.launch_config_for(&serial);
                                config.app.start_app = Some(m_pkg.clone());
                                this.start_mirror_with(config, window, cx);
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("a-pin-{pkg}").into()))
                            .xsmall()
                            .ghost()
                            .toggled(on_taskbar)
                            .icon(if on_taskbar { IconName::PinOff } else { IconName::Pin })
                            .tooltip(if on_taskbar { "Unpin from taskbar" } else { "Pin to desktop & taskbar" })
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if on_taskbar {
                                    this.shell.toggle_pin(&pin_pkg);
                                    this.save_shell();
                                    this.info(window, cx, format!("Unpinned {pin_label} from taskbar"));
                                } else {
                                    this.shell.pin_to_desktop(&pin_pkg, &pin_label);
                                    this.shell.ensure_pinned(&pin_pkg);
                                    this.save_shell();
                                    this.success(window, cx, format!("Pinned {pin_label} to desktop & taskbar"));
                                }
                            })),
                    )
                    .child(self.render_mute_button(&pkg, muted, online, cx))
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("a-more-{pkg}").into()))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Ellipsis)
                            .tooltip("More actions")
                            .dropdown_menu(move |menu, _, _| {
                                let w_inapp = weak.clone();
                                let w_rec = weak.clone();
                                let w_run = weak.clone();
                                let w_stop = weak.clone();
                                let w_clear = weak.clone();
                                let w_rm = weak.clone();
                                let (p1, p_rec, p2, p3, p4, p5) = (
                                    menu_pkg.clone(),
                                    menu_pkg.clone(),
                                    menu_pkg.clone(),
                                    menu_pkg.clone(),
                                    menu_pkg.clone(),
                                    menu_pkg.clone(),
                                );
                                let (l1, l_rec, l4, l5) =
                                    (menu_label.clone(), menu_label.clone(), menu_label.clone(), menu_label.clone());
                                menu.min_w(px(195.0))
                                    .check_side(Side::Right)
                                    .item(
                                        PopupMenuItem::new("Open in app window")
                                            .icon(IconName::AppWindowMac)
                                            .disabled(!online)
                                            .on_click(move |_, window, cx| {
                                                let _ = w_inapp.update(cx, |app, cx| {
                                                    let ff = app.shell.default_form_factor.clone();
                                                    let force_stop = app.shell.force_stop_on_launch;
                                                    app.open_app_in_app(p1.clone(), l1.clone(), &ff, force_stop, window, cx);
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("Record in window")
                                            .icon(IconName::Video)
                                            .disabled(!online)
                                            .on_click(move |_, window, cx| {
                                                let _ = w_rec.update(cx, |app, cx| {
                                                    let ff = app.shell.default_form_factor.clone();
                                                    app.record_app_window(p_rec.clone(), l_rec.clone(), &ff, window, cx);
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("Launch on phone")
                                            .icon(IconName::Smartphone)
                                            .disabled(!online)
                                            .on_click(move |_, window, cx| {
                                                let _ = w_run.update(cx, |app, cx| {
                                                    let Some(serial) = app.selected.clone() else { return };
                                                    let uid = app.selected_user.get(&serial).copied();
                                                    let pkg = p2.clone();
                                                    app.run(
                                                        window,
                                                        cx,
                                                        async move {
                                                            droidiord_core::apps::launch_for_user(&serial, uid, &pkg)
                                                                .await
                                                        },
                                                        |app, r, window, cx| {
                                                            if let Err(e) = r {
                                                                app.error(window, cx, e.to_string());
                                                            }
                                                        },
                                                    );
                                                });
                                            }),
                                    )
                                    .item(
                                        PopupMenuItem::new("Force stop")
                                            .icon(IconName::CircleStop)
                                            .disabled(!online)
                                            .on_click(move |_, window, cx| {
                                                let _ = w_stop.update(cx, |app, cx| {
                                                    let Some(serial) = app.selected.clone() else { return };
                                                    let uid = app.selected_user.get(&serial).copied();
                                                    let pkg = p3.clone();
                                                    app.run(
                                                        window,
                                                        cx,
                                                        async move {
                                                            droidiord_core::apps::force_stop_for_user(
                                                                &serial, uid, &pkg,
                                                            )
                                                            .await
                                                        },
                                                        move |app, r, window, cx| match r {
                                                            Ok(_) => app.info(window, cx, "Force-stopped."),
                                                            Err(e) => app.error(window, cx, e.to_string()),
                                                        },
                                                    );
                                                });
                                            }),
                                    )
                                    .separator()
                                    .item(
                                        PopupMenuItem::new("Clear data…")
                                            .icon(IconName::RotateCcw)
                                            .disabled(!online)
                                            .on_click(move |_, window, cx| {
                                                let _ = w_clear.update(cx, |app, cx| {
                                                    let Some(serial) = app.selected.clone() else { return };
                                                    let dev_label = app.device_label(&serial);
                                                    let pkg = p4.clone();
                                                    app.confirm(
                                                        window,
                                                        cx,
                                                        format!("Clear all data of {l4}?"),
                                                        format!(
                                                            "{pkg} on {dev_label}: settings, accounts and files of this app are deleted."
                                                        ),
                                                        "Clear data",
                                                        move |app, window, cx| {
                                                            app.run(
                                                                window,
                                                                cx,
                                                                async move {
                                                                    droidiord_core::apps::clear_data(&serial, &pkg).await
                                                                },
                                                                |app, r, window, cx| match r {
                                                                    Ok(_) => app.info(window, cx, "App data cleared."),
                                                                    Err(e) => app.error(window, cx, e.to_string()),
                                                                },
                                                            );
                                                        },
                                                    );
                                                });
                                            }),
                                    )
                                    .when(!is_system, |m| {
                                        m.item(
                                            PopupMenuItem::new("Uninstall…")
                                                .icon(IconName::Trash)
                                                .danger()
                                                .disabled(!online)
                                                .on_click(move |_, window, cx| {
                                                    let _ = w_rm.update(cx, |app, cx| {
                                                        let Some(serial) = app.selected.clone() else { return };
                                                        let dev_label = app.device_label(&serial);
                                                        let pkg = p5.clone();
                                                        app.confirm(
                                                            window,
                                                            cx,
                                                            format!("Uninstall {l5}?"),
                                                            format!("{pkg} on {dev_label}"),
                                                            "Uninstall",
                                                            move |app, window, cx| {
                                                                let key = serial.clone();
                                                                let removed = pkg.clone();
                                                                app.run(
                                                                    window,
                                                                    cx,
                                                                    async move {
                                                                        droidiord_core::apps::uninstall(&serial, &pkg)
                                                                            .await
                                                                    },
                                                                    move |app, r, window, cx| match r {
                                                                        Ok(_) => {
                                                                            if let Some(list) =
                                                                                app.device_apps.get_mut(&key)
                                                                            {
                                                                                list.retain(|a| {
                                                                                    a.package_name != removed
                                                                                });
                                                                            }
                                                                            app.success(window, cx, "Uninstalled.");
                                                                        }
                                                                        Err(e) => app.error(window, cx, e.to_string()),
                                                                    },
                                                                );
                                                            },
                                                        );
                                                    });
                                                }),
                                        )
                                    })
                            }),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_apps(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if let Some(empty) = self.when_no_device(cx) {
            return empty;
        }
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
        let online = self.selected_device().is_some_and(|d| d.is_online());
        let loading = self.apps_loading.contains(&serial);
        let query = self.input_text(&self.inputs.app_search, cx).to_lowercase();
        let apps: Vec<_> = self
            .device_apps
            .get(&serial)
            .map(|list| {
                list.iter()
                    .filter(|a| self.apps_include_system || !a.is_system)
                    .filter(|a| {
                        query.is_empty()
                            || a.label.to_lowercase().contains(&query)
                            || a.package_name.to_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let loaded = self.device_apps.contains_key(&serial);
        let count = apps.len();
        let profile_picker = self.device_users.get(&serial).filter(|u| u.len() > 1).map(|users| {
            let options: Vec<(String, String)> = users
                .iter()
                .map(|u| {
                    let tag = if u.is_work { " [Work]" } else { "" };
                    (format!("{} ({}){tag}", u.name, u.id), u.id.to_string())
                })
                .collect();
            let current = self.selected_user.get(&serial).copied().unwrap_or(0).to_string();
            let pick_serial = serial.clone();
            let on_pick = picker(cx, move |app, val, window, cx| {
                if let Ok(uid) = val.parse::<u32>() {
                    app.selected_user.insert(pick_serial.clone(), uid);
                    app.load_apps(&pick_serial, true, window, cx);
                }
            });
            select_with_icon("apps-user", IconName::Users, options, &current, "Profile", !online, on_pick)
        });

        let toolbar = h_flex()
            .gap_2()
            .items_center()
            .child(section_heading(&p, IconName::LayoutGrid, format!("Installed apps ({count})")))
            .child(
                div().flex_1().child(
                    Input::new(&self.inputs.app_search)
                        .small()
                        .prefix(Icon::new(IconName::Search).xsmall())
                        .cleanable(true),
                ),
            )
            .children(profile_picker)
            .child(Switch::new("apps-system").label("System apps").checked(self.apps_include_system).on_change(
                cx.listener(|this, v: &bool, _, cx| {
                    this.apps_include_system = *v;
                    cx.notify();
                }),
            ))
            .child(
                Button::new("apps-refresh")
                    .small()
                    .icon(IconName::RefreshCw)
                    .label(if loaded { "Refresh" } else { "Load apps" })
                    .loading(loading)
                    .disabled(!online)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if let Some(serial) = this.selected.clone() {
                            this.load_apps(&serial, true, window, cx);
                        }
                    })),
            );

        let mut grid = div().flex().flex_wrap().gap_2();
        for app in apps.iter().take(400) {
            grid = grid.child(self.render_app_card(app, online, cx));
        }

        Self::scroll_column("apps-scroll")
            .child(toolbar)
            .when(!loaded && !loading, |el| {
                el.child(hint(&p, "Press Load apps to read the installed packages over adb."))
            })
            .when(loading, |el| el.child(hint(&p, "Reading installed packages over adb…")))
            .when(loaded && !loading && count == 0, |el| el.child(hint(&p, "No apps match your search.")))
            .when(count > 400, |el| {
                el.child(hint(&p, format!("Showing the first 400 of {count} apps — use search to narrow down.")))
            })
            .child(grid)
            .into_any_element()
    }
}
