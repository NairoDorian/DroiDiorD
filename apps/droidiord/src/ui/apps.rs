//! Apps tab: the selected device's installed packages and what to do with them.

use super::widgets::{card, chip, heading, hint};
use crate::app::DroidApp;
use crate::theme;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{ClickEvent, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div, px};

impl DroidApp {
    /// Mute / Unmute everything the app plays on the phone.
    fn render_mute_button(&self, pkg: &str, muted: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pkg = pkg.to_string();
        Button::new(gpui_kit::ElementId::Name(format!("a-mute-{pkg}").into()))
            .xsmall()
            .ghost()
            .label(if muted { "Unmute" } else { "Mute" })
            .tooltip("Silence all sound from this app on the phone")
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

    pub(crate) fn render_apps(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let _ = window;
        if let Some(empty) = self.when_no_device(cx) {
            return empty;
        }
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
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

        let toolbar = h_flex()
            .gap_2()
            .child(heading(&p, format!("Installed apps ({})", apps.len())))
            .child(div().flex_1().child(Input::new(&self.inputs.app_search).small()))
            .child(Switch::new("apps-system").label("System apps").checked(self.apps_include_system).on_change(
                cx.listener(|this, v: &bool, _, cx| {
                    this.apps_include_system = *v;
                    cx.notify();
                }),
            ))
            .child(
                Button::new("apps-refresh")
                    .small()
                    .label(if loaded { "Refresh" } else { "Load apps" })
                    .loading(loading)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if let Some(serial) = this.selected.clone() {
                            this.load_apps(&serial, true, window, cx);
                        }
                    })),
            );

        let mut grid = div().flex().flex_wrap().gap_2();
        for app in apps.into_iter().take(400) {
            let pkg = app.package_name.clone();
            let label = app.label.clone();
            let (m_pkg, w_pkg, w_label, pin_pkg, pin_label, run_pkg, stop_pkg, clear_pkg, rm_pkg) = (
                pkg.clone(),
                pkg.clone(),
                label.clone(),
                pkg.clone(),
                label.clone(),
                pkg.clone(),
                pkg.clone(),
                pkg.clone(),
                pkg.clone(),
            );
            let clear_label = label.clone();
            let (i_pkg, i_label) = (pkg.clone(), label.clone());
            let rm_label = label.clone();
            grid = grid.child(
                card(&p)
                    .w(px(300.0))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(self.badge(&pkg, &label, 40.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div().text_sm().font_weight(FontWeight::BOLD).truncate().child(label.clone()),
                                    )
                                    .child(div().text_xs().text_color(p.text_dim).truncate().child(pkg.clone())),
                            )
                            .when(app.is_system, |el| el.child(chip(theme::amber(), "System"))),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("a-mirror-{pkg}").into()))
                                    .xsmall()
                                    .primary()
                                    .label("Mirror")
                                    .tooltip("Mirror with this app started (--start-app)")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        let Some(serial) = this.selected.clone() else { return };
                                        let mut config = this.launch_config_for(&serial);
                                        config.app.start_app = Some(m_pkg.clone());
                                        this.start_mirror_with(config, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("a-window-{pkg}").into()))
                                    .xsmall()
                                    .label("Window")
                                    .tooltip("Own window on a virtual display")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        let ff = this.shell.default_form_factor.clone();
                                        this.launch_app_window(w_pkg.clone(), w_label.clone(), &ff, None, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("a-inapp-{pkg}").into()))
                                    .xsmall()
                                    .label("In app")
                                    .tooltip(format!("Own resizable window drawn by {} (no scrcpy.exe)", brand::NAME))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        let ff = this.shell.default_form_factor.clone();
                                        this.open_app_in_app(i_pkg.clone(), i_label.clone(), &ff, false, window, cx);
                                    })),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("a-pin-{pkg}").into()))
                                    .xsmall()
                                    .ghost()
                                    .label("Pin")
                                    .tooltip("Add to the desktop and the taskbar")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        this.shell.pin_to_desktop(&pin_pkg, &pin_label);
                                        this.shell.ensure_pinned(&pin_pkg);
                                        this.save_shell();
                                        this.success(window, cx, format!("Pinned {pin_label} to the desktop"));
                                    })),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("a-run-{pkg}").into()))
                                    .xsmall()
                                    .ghost()
                                    .label("On phone")
                                    .tooltip("Launch on the phone's own screen")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        let Some(serial) = this.selected.clone() else { return };
                                        let pkg = run_pkg.clone();
                                        this.run(
                                            window,
                                            cx,
                                            async move { droidiord_core::apps::launch(&serial, &pkg).await },
                                            |app, r, window, cx| {
                                                if let Err(e) = r {
                                                    app.error(window, cx, e.to_string());
                                                }
                                            },
                                        );
                                    })),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("a-stop-{pkg}").into()))
                                    .xsmall()
                                    .ghost()
                                    .label("Stop")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        let Some(serial) = this.selected.clone() else { return };
                                        let pkg = stop_pkg.clone();
                                        this.run(
                                            window,
                                            cx,
                                            async move { droidiord_core::apps::force_stop(&serial, &pkg).await },
                                            move |app, r, window, cx| match r {
                                                Ok(_) => app.info(window, cx, "Force-stopped."),
                                                Err(e) => app.error(window, cx, e.to_string()),
                                            },
                                        );
                                    })),
                            )
                            .child(self.render_mute_button(&pkg, app.muted, cx))
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("a-clear-{pkg}").into()))
                                    .xsmall()
                                    .ghost()
                                    .label("Clear data")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        let pkg = clear_pkg.clone();
                                        this.confirm(
                                            window,
                                            cx,
                                            format!("Clear all data of {clear_label}?"),
                                            format!("{pkg}: settings, accounts and files of this app are deleted."),
                                            "Clear data",
                                            move |app, window, cx| {
                                                let Some(serial) = app.selected.clone() else { return };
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
                                    })),
                            )
                            .when(!app.is_system, |el| {
                                el.child(
                                    Button::new(gpui_kit::ElementId::Name(format!("a-rm-{pkg}").into()))
                                        .xsmall()
                                        .danger()
                                        .label("Uninstall")
                                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                            let pkg = rm_pkg.clone();
                                            this.confirm(
                                                window,
                                                cx,
                                                format!("Uninstall {rm_label}?"),
                                                pkg.clone(),
                                                "Uninstall",
                                                move |app, window, cx| {
                                                    let Some(serial) = app.selected.clone() else { return };
                                                    let key = serial.clone();
                                                    let removed = pkg.clone();
                                                    app.run(
                                                            window,
                                                            cx,
                                                            async move {
                                                                droidiord_core::apps::uninstall(&serial, &pkg).await
                                                            },
                                                            move |app, r, window, cx| match r {
                                                                Ok(_) => {
                                                                    if let Some(list) = app.device_apps.get_mut(&key) {
                                                                        list.retain(|a| a.package_name != removed);
                                                                    }
                                                                    app.success(window, cx, "Uninstalled.");
                                                                }
                                                                Err(e) => app.error(window, cx, e.to_string()),
                                                            },
                                                        );
                                                },
                                            );
                                        })),
                                )
                            }),
                    ),
            );
        }

        Self::scroll_column("apps-scroll")
            .child(toolbar)
            .when(!loaded && !loading, |el| {
                el.child(hint(&p, "Press Load apps to read the installed packages over adb."))
            })
            .when(loading, |el| el.child(hint(&p, "Reading installed packages over adb…")))
            .child(grid)
            .into_any_element()
    }
}
