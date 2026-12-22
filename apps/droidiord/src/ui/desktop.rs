//! Desktop tab: a DeX-like desktop where every Android app opens in its own
//! scrcpy window on its own virtual display, plus window tiling and media keys.

use super::widgets::{self, card, chip, heading, hint, picker, select};
use crate::app::{DroidApp, Modal};
use crate::theme::{self, alpha, hex};
use droidiord_core::desktop::{FolderChild, GridKind};
use droidiord_core::device::keycode;
use droidiord_core::dex::{self, DexLaunch, FORM_FACTORS};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, img, linear_color_stop, linear_gradient, px,
};

/// Wallpaper presets as two-stop gradients (OMEGUI's radial meshes, simplified).
pub const WALLPAPERS: [(&str, &str, u32, u32); 8] = [
    ("dex-aurora", "Aurora", 0x0b1a3a, 0x3b1d6e),
    ("cyber-neon", "Cyber neon", 0x3b0a45, 0x052e4a),
    ("sequoia-mesh", "Sequoia", 0x7c2d12, 0x1e3a8a),
    ("midnight-obsidian", "Obsidian", 0x27272a, 0x09090b),
    ("nord-frost", "Nordic frost", 0x2e3440, 0x5e81ac),
    ("emerald-matrix", "Emerald", 0x022c22, 0x0f766e),
    ("sunset-horizon", "Sunset", 0x4c0519, 0xb45309),
    ("crimson-velvet", "Crimson", 0x4c0519, 0x09090b),
];

fn wallpaper(id: &str) -> (Hsla, Hsla) {
    let (_, _, from, to) = WALLPAPERS.iter().copied().find(|w| w.0 == id).unwrap_or(WALLPAPERS[0]);
    (hex(from), hex(to))
}

impl DroidApp {
    /// Open `package` in its own window with the shell's engine settings.
    pub fn launch_app_window(
        &mut self,
        package: String,
        label: String,
        form_factor: &str,
        force_stop: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.desk.on {
            let force_stop = force_stop.unwrap_or(self.shell.force_stop_on_launch);
            return self.open_app_in_pane(package, label, form_factor, force_stop, window, cx);
        }
        if self.shell.builtin_windows {
            let force_stop = force_stop.unwrap_or(self.shell.force_stop_on_launch);
            return self.open_app_in_app(package, label, form_factor, force_stop, window, cx);
        }
        let Some(serial) = self.selected.clone() else {
            self.warn(window, cx, "Connect and select a device first.");
            return;
        };
        let shell = self.shell.clone();
        let ff = dex::form_factor(form_factor);
        let index = self.dex_windows.iter().filter(|w| w.serial == serial).count();
        let (x, y, size) = dex::placement(index, ff.width, ff.height, shell.grid_columns as usize, shell.flex_display);
        let (bit_rate, max_fps) = shell.stream();
        let params = DexLaunch {
            serial: serial.clone(),
            package: package.clone(),
            app_name: label.clone(),
            width: ff.width,
            height: ff.height,
            dpi: Some(ff.dpi),
            codec: Some(shell.default_codec.clone()),
            max_fps,
            video_bit_rate: Some(bit_rate),
            hwdec: Some(shell.default_hwdec.clone()),
            no_decorations: shell.no_decorations,
            turn_screen_off: shell.turn_screen_off,
            window_x: Some(x),
            window_y: Some(y),
            window_width: size.map(|s| s.0),
            window_height: size.map(|s| s.1),
            flex_display: shell.flex_display,
            keep_active: shell.keep_active,
            force_stop: force_stop.unwrap_or(shell.force_stop_on_launch),
            ..DexLaunch::default()
        };
        let _ = self.store.record_app_launch(&serial, &package, ff.id, ff.width, ff.height, ff.dpi);
        let core = self.core.clone();
        self.run(window, cx, async move { dex::launch_app(&core, params).await }, move |app, result, window, cx| {
            match result {
                Ok(_) => app.info(window, cx, format!("Opened {label} in a window ({}×{})", ff.width, ff.height)),
                Err(e) => app.error(window, cx, format!("Failed to open {label}: {e}")),
            }
        });
    }

    pub fn launch_phone_desktop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        let shell = self.shell.clone();
        let ff = dex::form_factor(&shell.default_form_factor);
        let (bit_rate, max_fps) = shell.stream();
        let params = DexLaunch {
            serial,
            width: ff.width.max(1280),
            height: ff.height.max(800),
            dpi: Some(ff.dpi),
            codec: Some(shell.default_codec.clone()),
            max_fps,
            video_bit_rate: Some(bit_rate),
            hwdec: Some(shell.default_hwdec.clone()),
            no_decorations: shell.no_decorations,
            turn_screen_off: shell.turn_screen_off,
            flex_display: shell.flex_display,
            keep_active: shell.keep_active,
            ..DexLaunch::default()
        };
        let core = self.core.clone();
        self.run_busy(
            "phone-desktop",
            window,
            cx,
            async move { dex::launch_desktop(&core, params).await },
            |app, result, window, cx| match result {
                Ok(_) => app.info(window, cx, "Opened the phone's desktop launcher on a virtual display."),
                Err(e) => app.error(window, cx, format!("Desktop mode failed: {e}")),
            },
        );
    }

    fn arrange(&mut self, layout: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        let core = self.core.clone();
        self.run(window, cx, async move { dex::arrange(&core, &serial, layout) }, |app, moved, window, cx| {
            if moved == 0 {
                app.info(window, cx, "No app windows are open.");
            }
        });
    }

    pub fn load_apps(&mut self, serial: &str, include_system: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.apps_loading.insert(serial.to_string()) {
            return;
        }
        let target = serial.to_string();
        let key = serial.to_string();
        self.run(
            window,
            cx,
            async move { droidiord_core::apps::list_installed(&target, include_system).await },
            move |app, result, window, cx| {
                app.apps_loading.remove(&key);
                match result {
                    Ok(apps) => {
                        app.device_apps.insert(key, apps);
                    }
                    Err(e) => app.error(window, cx, format!("Could not list apps: {e}")),
                }
            },
        );
    }

    /// Shows the icons cached from an earlier run, then draws fresh ones on the phone (once per run).
    pub(crate) fn load_app_icons(&mut self, serial: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_icons.contains_key(serial) {
            return;
        }
        self.app_icons.insert(serial.to_string(), droidiord_core::helper::cached_icons(serial));
        let target = serial.to_string();
        let key = serial.to_string();
        self.run(
            window,
            cx,
            async move { droidiord_core::helper::fetch_icons(&target).await },
            move |app, result, _, _| match result {
                Ok(icons) => {
                    // The app list may have loaded before the phone's own names arrived.
                    if let Some(apps) = app.device_apps.get_mut(&key) {
                        droidiord_core::helper::label_apps(&key, apps);
                    }
                    app.app_icons.insert(key, icons);
                }
                // Badges stay; the helper is a nicety, so a failure only goes to the log.
                Err(e) => {
                    app.logs.push_with_level("helper", &format!("App icons: {e}"), droidiord_core::logbook::Level::Warn)
                }
            },
        );
    }

    fn sync_wallpaper(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        let path = droidiord_core::paths::data_dir()
            .join("wallpapers")
            .join(format!("{}.png", serial.replace([':', '/', '\\'], "_")));
        let target = path.clone();
        self.run_busy(
            "wallpaper",
            window,
            cx,
            async move {
                let png = droidiord_core::device::capture_png(&serial).await?;
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&target, png)?;
                Ok::<_, droidiord_core::Error>(())
            },
            move |app, result, window, cx| match result {
                Ok(()) => {
                    app.shell.wallpaper_type = "image".into();
                    app.shell.wallpaper_value = path.display().to_string();
                    app.save_shell();
                    app.success(window, cx, "Wallpaper synced from the phone.");
                }
                Err(e) => app.error(window, cx, format!("Could not capture the phone screen: {e}")),
            },
        );
    }

    pub(crate) fn render_desktop(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if let Some(empty) = self.when_no_device(cx) {
            return empty;
        }
        h_flex()
            .size_full()
            .items_start()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_desktop_toolbar(cx))
                    .child(self.render_desktop_surface(window, cx)),
            )
            .child(self.render_desktop_side(cx))
            .into_any_element()
    }

    fn render_desktop_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let shell = &self.shell;
        let ff_options: Vec<(String, String)> =
            FORM_FACTORS.iter().map(|f| (f.name.to_string(), f.id.to_string())).collect();
        let hw_options: Vec<(String, String)> = [
            ("auto (GPU)", "auto"),
            ("d3d11va", "d3d11va"),
            ("videotoolbox", "videotoolbox"),
            ("vaapi", "vaapi"),
            ("software", "disabled"),
        ]
        .iter()
        .map(|(l, v)| (format!("hwdec: {l}"), v.to_string()))
        .collect();
        let codec_options: Vec<(String, String)> = [("H.264", "h264"), ("H.265", "h265"), ("AV1", "av1")]
            .iter()
            .map(|(l, v)| (l.to_string(), v.to_string()))
            .collect();
        let quality_options: Vec<(String, String)> =
            [("Fast (3 Mbps, 30 fps)", "fast"), ("Balanced (8 Mbps)", "balanced"), ("Quality (20 Mbps)", "quality")]
                .iter()
                .map(|(l, v)| (l.to_string(), v.to_string()))
                .collect();
        let wall_options: Vec<(String, String)> =
            WALLPAPERS.iter().map(|(id, name, _, _)| (format!("Wallpaper: {name}"), id.to_string())).collect();
        let current_wall = if shell.wallpaper_type == "preset" { shell.wallpaper_value.clone() } else { String::new() };

        h_flex()
            .flex_none()
            .gap_2()
            .flex_wrap()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(
                Button::new("dex-desktop-mode")
                    .small()
                    .primary()
                    .label("Desktop mode  Ctrl+Shift+D")
                    .tooltip("Full-screen desktop: apps open as windows inside it")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.set_desktop_mode(true, window, cx))),
            )
            .child(
                Button::new("dex-apps")
                    .small()
                    .primary()
                    .label(if self.start_menu_open { "Close apps" } else { "Apps…" })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_menu_open = !this.start_menu_open;
                        if this.start_menu_open
                            && let Some(serial) = this.selected.clone()
                            && !this.device_apps.contains_key(&serial)
                        {
                            this.load_apps(&serial, true, window, cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("dex-phone-desktop")
                    .small()
                    .label("Phone desktop")
                    .tooltip("The phone's own launcher (Samsung DeX, Motorola Ready For, or home) on a virtual display")
                    .loading(self.is_busy("phone-desktop"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.launch_phone_desktop(window, cx))),
            )
            .child(Button::new("dex-folder").small().ghost().label("New folder").on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.open_modal(Modal::NewFolder, window, cx)),
            ))
            .child(div().flex_1())
            .child(select(
                "dex-ff",
                ff_options,
                &shell.default_form_factor,
                picker(cx, |app, v, _, _| {
                    app.shell.default_form_factor = v;
                    app.save_shell();
                }),
            ))
            .child(select(
                "dex-hw",
                hw_options,
                &shell.default_hwdec,
                picker(cx, |app, v, _, _| {
                    app.shell.default_hwdec = v;
                    app.save_shell();
                }),
            ))
            .child(select(
                "dex-codec",
                codec_options,
                &shell.default_codec,
                picker(cx, |app, v, _, _| {
                    app.shell.default_codec = v;
                    app.save_shell();
                }),
            ))
            .child(select(
                "dex-quality",
                quality_options,
                &shell.quality,
                picker(cx, |app, v, _, _| {
                    app.shell.quality = v;
                    app.save_shell();
                }),
            ))
            .child(Switch::new("dex-builtin").label("Built-in windows").checked(shell.builtin_windows).on_change(
                cx.listener(|this, v: &bool, _, cx| {
                    this.shell.builtin_windows = *v;
                    this.save_shell();
                    cx.notify();
                }),
            ))
            .child(Switch::new("dex-flex").label("Flex").checked(shell.flex_display).on_change(cx.listener(
                |this, v: &bool, _, cx| {
                    this.shell.flex_display = *v;
                    this.save_shell();
                    cx.notify();
                },
            )))
            .child(Switch::new("dex-screen-off").label("Phone screen off").checked(shell.turn_screen_off).on_change(
                cx.listener(|this, v: &bool, _, cx| {
                    this.shell.turn_screen_off = *v;
                    this.save_shell();
                    cx.notify();
                }),
            ))
            .child(select(
                "dex-wall",
                wall_options,
                &current_wall,
                picker(cx, |app, v, _, _| {
                    app.shell.wallpaper_type = "preset".into();
                    app.shell.wallpaper_value = v;
                    app.save_shell();
                }),
            ))
            .child(
                Button::new("dex-wall-sync")
                    .small()
                    .ghost()
                    .label("Wallpaper from phone")
                    .loading(self.is_busy("wallpaper"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.sync_wallpaper(window, cx))),
            )
    }

    /// Wallpaper, icons, start menu and taskbar; in desktop mode also the app panes, over the
    /// icons and under the start menu and the taskbar.
    pub(crate) fn render_desktop_surface(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let shell = &self.shell;
        let serial = self.selected.clone().unwrap_or_default();
        let (from, to) = wallpaper(&shell.wallpaper_value);
        let icon = match shell.icon_size.as_str() {
            "small" => 40.0,
            "large" => 56.0,
            _ => 48.0,
        };

        let mut grid = div().flex().flex_wrap().gap_3().p_4().content_start();
        for item in &shell.grid_items {
            grid = grid.child(self.render_desktop_icon(item, icon, &serial, cx));
        }
        grid = grid.child(
            v_flex()
                .id("dex-add")
                .w(px(icon + 48.0))
                .items_center()
                .gap_1()
                .p_2()
                .rounded(px(12.0))
                .cursor_pointer()
                .hover(|s| s.bg(alpha(gpui_kit::white(), 0.08)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.start_menu_open = true;
                    if let Some(serial) = this.selected.clone()
                        && !this.device_apps.contains_key(&serial)
                    {
                        this.load_apps(&serial, true, window, cx);
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .w(px(icon))
                        .h(px(icon))
                        .rounded(px(icon * 0.28))
                        .border_1()
                        .border_color(alpha(gpui_kit::white(), 0.4))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_lg()
                        .child("+"),
                )
                .child(div().text_xs().text_color(gpui_kit::white()).child("Add app")),
        );

        let background: AnyElement = if shell.wallpaper_type == "image" && !shell.wallpaper_value.is_empty() {
            img(std::path::PathBuf::from(&shell.wallpaper_value))
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .into_any_element()
        } else {
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(linear_gradient(135.0, linear_color_stop(from, 0.0), linear_color_stop(to, 1.0)))
                .into_any_element()
        };
        let dim = alpha(gpui_kit::black(), shell.wallpaper_dim.min(80) as f32 / 100.0);

        let panes = if self.desk.on { self.render_panes(cx) } else { Vec::new() };
        v_flex()
            .flex_1()
            .min_h_0()
            .when(self.desk.on, |el| el.size_full())
            .relative()
            .overflow_hidden()
            .child(background)
            .child(div().absolute().top_0().left_0().size_full().bg(dim))
            .child(div().id("dex-grid").relative().flex_1().min_h_0().overflow_y_scroll().child(grid))
            .children(panes)
            .when(self.start_menu_open, |el| el.child(self.render_start_menu(cx)))
            .child(self.render_taskbar(cx))
            .text_color(p.text)
    }

    fn render_desktop_icon(
        &self,
        item: &droidiord_core::desktop::GridItem,
        icon: f32,
        serial: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = item.id.clone();
        let label = item.label.clone();
        match item.kind {
            GridKind::App => {
                let package = item.package_name.clone().unwrap_or_default();
                let form_factor = item.form_factor.clone().unwrap_or_else(|| self.shell.default_form_factor.clone());
                let running = self.dex_windows.iter().filter(|w| w.serial == serial && w.package == package).count();
                let ff_badge = dex::form_factor(&form_factor).badge;
                let open_pkg = package.clone();
                let open_label = label.clone();
                let open_ff = form_factor.clone();
                let menu_pkg = package.clone();
                let menu_label = label.clone();
                let menu_id = id.clone();
                let folders: Vec<(String, String)> = self
                    .shell
                    .grid_items
                    .iter()
                    .filter(|i| i.kind == GridKind::Folder)
                    .map(|i| (i.id.clone(), i.label.clone()))
                    .collect();
                let pinned = self.shell.is_pinned(&package);
                let weak = cx.entity().downgrade();
                v_flex()
                    .id(gpui_kit::ElementId::Name(format!("icon-{id}").into()))
                    .w(px(icon + 48.0))
                    .items_center()
                    .gap_1()
                    .p_2()
                    .rounded(px(12.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.08)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.launch_app_window(open_pkg.clone(), open_label.clone(), &open_ff, None, window, cx);
                    }))
                    .child(self.badge(&package, &label, icon))
                    .child(
                        div()
                            .text_xs()
                            .text_color(gpui_kit::white())
                            .truncate()
                            .max_w(px(icon + 40.0))
                            .child(label.clone()),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(div().text_size(px(9.0)).text_color(alpha(gpui_kit::white(), 0.6)).child(ff_badge))
                            .when(running > 0, |el| el.child(chip(theme::emerald(), running.to_string())))
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("icon-menu-{id}").into()))
                                    .xsmall()
                                    .ghost()
                                    .label("⋯")
                                    .dropdown_menu(move |menu, _, _| {
                                        let mut menu = menu;
                                        for ff in FORM_FACTORS {
                                            let weak = weak.clone();
                                            let pkg = menu_pkg.clone();
                                            let label = menu_label.clone();
                                            let item_id = menu_id.clone();
                                            menu =
                                                menu.item(PopupMenuItem::new(format!("Open: {}", ff.name)).on_click(
                                                    move |_, window, cx| {
                                                        let _ = weak.update(cx, |app, cx| {
                                                            app.shell.set_item_form_factor(&item_id, ff.id);
                                                            app.save_shell();
                                                            app.launch_app_window(
                                                                pkg.clone(),
                                                                label.clone(),
                                                                ff.id,
                                                                None,
                                                                window,
                                                                cx,
                                                            );
                                                        });
                                                    },
                                                ));
                                        }
                                        {
                                            let weak = weak.clone();
                                            let pkg = menu_pkg.clone();
                                            let label = menu_label.clone();
                                            menu = menu.item(PopupMenuItem::new("Force-stop and reopen").on_click(
                                                move |_, window, cx| {
                                                    let _ = weak.update(cx, |app, cx| {
                                                        let ff = app.shell.default_form_factor.clone();
                                                        app.launch_app_window(
                                                            pkg.clone(),
                                                            label.clone(),
                                                            &ff,
                                                            Some(true),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                },
                                            ));
                                        }
                                        {
                                            let weak = weak.clone();
                                            let pkg = menu_pkg.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(if pinned {
                                                    "Unpin from taskbar"
                                                } else {
                                                    "Pin to taskbar"
                                                })
                                                .on_click(
                                                    move |_, _, cx| {
                                                        let _ = weak.update(cx, |app, cx| {
                                                            app.shell.toggle_pin(&pkg);
                                                            app.save_shell();
                                                            cx.notify();
                                                        });
                                                    },
                                                ),
                                            );
                                        }
                                        for (folder_id, folder_label) in &folders {
                                            let weak = weak.clone();
                                            let child = FolderChild {
                                                package_name: menu_pkg.clone(),
                                                label: menu_label.clone(),
                                                form_factor: None,
                                            };
                                            let folder_id = folder_id.clone();
                                            menu = menu.item(
                                                PopupMenuItem::new(format!("Copy to \"{folder_label}\"")).on_click(
                                                    move |_, _, cx| {
                                                        let _ = weak.update(cx, |app, cx| {
                                                            app.shell.add_to_folder(&folder_id, child.clone());
                                                            app.save_shell();
                                                            cx.notify();
                                                        });
                                                    },
                                                ),
                                            );
                                        }
                                        let weak = weak.clone();
                                        let item_id = menu_id.clone();
                                        menu.item(PopupMenuItem::new("Remove from desktop").on_click(
                                            move |_, _, cx| {
                                                let _ = weak.update(cx, |app, cx| {
                                                    app.shell.remove_item(&item_id);
                                                    app.save_shell();
                                                    cx.notify();
                                                });
                                            },
                                        ))
                                    }),
                            ),
                    )
                    .into_any_element()
            }
            GridKind::Folder => {
                let children = item.children.clone().unwrap_or_default();
                let open = self.open_folder.as_deref() == Some(id.as_str());
                let toggle_id = id.clone();
                let mut minis = div()
                    .w(px(icon))
                    .h(px(icon))
                    .p(px(4.0))
                    .rounded(px(icon * 0.28))
                    .bg(alpha(gpui_kit::white(), 0.16))
                    .flex()
                    .flex_wrap()
                    .gap(px(2.0));
                for child in children.iter().take(4) {
                    minis = minis.child(self.badge(&child.package_name, &child.label, icon / 2.0 - 5.0));
                }
                let mut column = v_flex()
                    .id(gpui_kit::ElementId::Name(format!("folder-{id}").into()))
                    .w(px(icon + 48.0))
                    .items_center()
                    .gap_1()
                    .p_2()
                    .rounded(px(12.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.08)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.open_folder = if this.open_folder.as_deref() == Some(toggle_id.as_str()) {
                            None
                        } else {
                            Some(toggle_id.clone())
                        };
                        cx.notify();
                    }))
                    .child(minis)
                    .child(div().text_xs().text_color(gpui_kit::white()).truncate().child(label.clone()))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(alpha(gpui_kit::white(), 0.6))
                            .child(format!("{} apps", children.len())),
                    );
                if open {
                    let mut panel =
                        v_flex().gap_1().p_2().rounded(px(10.0)).bg(alpha(gpui_kit::black(), 0.6)).min_w(px(180.0));
                    for child in children {
                        let pkg = child.package_name.clone();
                        let child_label = child.label.clone();
                        let ff = child.form_factor.clone().unwrap_or_else(|| self.shell.default_form_factor.clone());
                        let folder = id.clone();
                        let remove_pkg = child.package_name.clone();
                        panel = panel.child(
                            h_flex()
                                .gap_2()
                                .child(self.badge(&child.package_name, &child.label, 22.0))
                                .child(
                                    div()
                                        .id(gpui_kit::ElementId::Name(format!("fchild-{folder}-{pkg}").into()))
                                        .flex_1()
                                        .text_xs()
                                        .cursor_pointer()
                                        .child(child.label.clone())
                                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                            this.open_folder = None;
                                            this.launch_app_window(
                                                pkg.clone(),
                                                child_label.clone(),
                                                &ff,
                                                None,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(gpui_kit::ElementId::Name(
                                        format!("fremove-{folder}-{remove_pkg}").into(),
                                    ))
                                    .xsmall()
                                    .ghost()
                                    .label("✕")
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.shell.remove_from_folder(&folder, &remove_pkg);
                                            this.save_shell();
                                            cx.notify();
                                        },
                                    )),
                                ),
                        );
                    }
                    let delete_id = id.clone();
                    panel = panel.child(
                        Button::new(gpui_kit::ElementId::Name(format!("fdelete-{id}").into()))
                            .xsmall()
                            .ghost()
                            .label("Delete folder")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.shell.remove_item(&delete_id);
                                this.open_folder = None;
                                this.save_shell();
                                cx.notify();
                            })),
                    );
                    column = column.child(panel);
                }
                column.into_any_element()
            }
        }
    }

    fn render_start_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
        let query = self.input_text(&self.inputs.app_search, cx).to_lowercase();
        let loading = self.apps_loading.contains(&serial);
        let mut apps: Vec<(String, String)> = Vec::new();
        if let Some(caps_apps) = self.caps.get(&serial).and_then(|c| c.apps.as_ref()) {
            apps.extend(caps_apps.iter().map(|a| (a.package_name.clone(), a.name.clone())));
        }
        if let Some(installed) = self.device_apps.get(&serial) {
            for app in installed {
                if !apps.iter().any(|(pkg, _)| pkg == &app.package_name) {
                    apps.push((app.package_name.clone(), app.label.clone()));
                }
            }
        }
        apps.sort_by_key(|(_, label)| label.to_lowercase());
        apps.retain(|(pkg, label)| {
            query.is_empty() || pkg.to_lowercase().contains(&query) || label.to_lowercase().contains(&query)
        });

        let mut grid = div().flex().flex_wrap().gap_2();
        for (package, label) in apps.into_iter().take(240) {
            let on_desktop = self.shell.grid_items.iter().any(|i| i.package_name.as_deref() == Some(package.as_str()));
            let open_pkg = package.clone();
            let open_label = label.clone();
            let pin_pkg = package.clone();
            let pin_label = label.clone();
            grid = grid.child(
                h_flex()
                    .id(gpui_kit::ElementId::Name(format!("start-{package}").into()))
                    .w(px(220.0))
                    .gap_2()
                    .p_2()
                    .rounded(px(10.0))
                    .bg(alpha(gpui_kit::white(), 0.05))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.1)))
                    .child(self.badge(&package, &label, 32.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().font_weight(FontWeight::BOLD).truncate().child(label.clone()))
                            .child(div().text_size(px(9.0)).text_color(p.text_dim).truncate().child(package.clone())),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("start-open-{package}").into()))
                            .xsmall()
                            .primary()
                            .label("Open")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let ff = this.shell.default_form_factor.clone();
                                this.launch_app_window(open_pkg.clone(), open_label.clone(), &ff, None, window, cx);
                            })),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("start-pin-{package}").into()))
                            .xsmall()
                            .ghost()
                            .label(if on_desktop { "✓" } else { "+" })
                            .tooltip("Add to desktop and taskbar")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.shell.pin_to_desktop(&pin_pkg, &pin_label);
                                this.shell.ensure_pinned(&pin_pkg);
                                this.save_shell();
                                cx.notify();
                            })),
                    ),
            );
        }

        v_flex()
            .id("start-menu")
            .absolute()
            .left(px(16.0))
            .bottom(px(64.0))
            .w(px(720.0))
            .max_h(px(520.0))
            .gap_2()
            .p_3()
            .rounded(px(18.0))
            .bg(alpha(p.surface2, 0.96))
            .border_1()
            .border_color(p.border)
            .occlude()
            .child(h_flex().gap_2().child(div().flex_1().child(Input::new(&self.inputs.app_search).small())).child(
                Button::new("start-refresh").small().ghost().label("Refresh").loading(loading).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        if let Some(serial) = this.selected.clone() {
                            this.device_apps.remove(&serial);
                            this.load_apps(&serial, true, window, cx);
                        }
                    },
                )),
            ))
            .child(div().id("start-scroll").flex_1().min_h_0().overflow_y_scroll().child(grid))
            .when(loading, |el| el.child(hint(&p, "Reading installed apps…")))
    }

    fn render_taskbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
        let mut items: Vec<String> = self.shell.pinned_packages.clone();
        // In desktop mode the panes have buttons of their own.
        let in_pane = |pkg: &str| self.desk.on && self.desk.panes.iter().any(|p| p.package.as_deref() == Some(pkg));
        items.retain(|pkg| !in_pane(pkg));
        for w in self.dex_windows.iter().filter(|w| w.serial == serial) {
            if !items.contains(&w.package) {
                items.push(w.package.clone());
            }
        }
        let label_of = |pkg: &str| -> String {
            self.shell
                .grid_items
                .iter()
                .find(|i| i.package_name.as_deref() == Some(pkg))
                .map(|i| i.label.clone())
                .or_else(|| self.dex_windows.iter().find(|w| w.package == pkg).map(|w| w.app_name.clone()))
                .unwrap_or_else(|| droidiord_core::apps::humanize_package_label(pkg))
        };

        let mut center = h_flex().gap_1().flex_1().min_w_0().overflow_hidden();
        for pkg in items {
            let label = label_of(&pkg);
            let windows: Vec<String> = self
                .dex_windows
                .iter()
                .filter(|w| w.serial == serial && w.package == pkg)
                .map(|w| w.id.clone())
                .collect();
            let running = !windows.is_empty();
            let click_pkg = pkg.clone();
            let click_label = label.clone();
            let first = windows.first().cloned();
            center = center.child(
                h_flex()
                    .id(gpui_kit::ElementId::Name(format!("task-{pkg}").into()))
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .when(running, |el| el.bg(alpha(theme::sky(), 0.18)))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.1)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| match first.clone() {
                        Some(id) => {
                            let core = this.core.clone();
                            this.run(window, cx, async move { dex::focus(&core, &id) }, |_, _, _, _| {});
                        }
                        None => {
                            let ff = this.shell.default_form_factor.clone();
                            this.launch_app_window(click_pkg.clone(), click_label.clone(), &ff, None, window, cx);
                        }
                    }))
                    .child(self.badge(&pkg, &label, 22.0))
                    .child(div().text_xs().text_color(gpui_kit::white()).max_w(px(110.0)).truncate().child(label)),
            );
        }

        let nav = |id: &'static str, label: &'static str, code: u32| {
            let serial = serial.clone();
            Button::new(id).xsmall().ghost().label(label).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.send_key(serial.clone(), code, window, cx)),
            )
        };
        let battery = self.telemetry.get(&serial).and_then(|t| t.battery_level);
        let now = chrono::Local::now();

        h_flex()
            .flex_none()
            .h(px(48.0))
            .gap_2()
            .px_3()
            .bg(alpha(gpui_kit::black(), 0.55))
            .border_t_1()
            .border_color(alpha(gpui_kit::white(), 0.12))
            .child(nav("task-back", "◀", keycode::BACK))
            .child(nav("task-home", "●", keycode::HOME))
            .child(nav("task-recents", "■", keycode::APP_SWITCH))
            .children(self.desk.on.then(|| {
                Button::new("task-start").xsmall().ghost().label("Apps").on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.start_menu_open = !this.start_menu_open;
                        if let Some(serial) = this.selected.clone()
                            && !this.device_apps.contains_key(&serial)
                        {
                            this.load_apps(&serial, true, window, cx);
                        }
                        cx.notify();
                    },
                ))
            }))
            .children(self.desk.on.then(|| {
                Button::new("task-phone")
                    .xsmall()
                    .ghost()
                    .label("Phone")
                    .tooltip("The phone's own screen in a window")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_screen_in_pane(window, cx)))
            }))
            .children(if self.desk.on { self.render_pane_tasks(cx) } else { Vec::new() })
            .child(center)
            .children(battery.map(|b| chip(if b > 20 { theme::emerald() } else { theme::rose() }, format!("{b}%"))))
            .child(
                v_flex()
                    .items_end()
                    .child(div().text_xs().text_color(gpui_kit::white()).child(now.format("%H:%M").to_string()))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(alpha(gpui_kit::white(), 0.6))
                            .child(now.format("%b %d").to_string()),
                    ),
            )
            .children(self.desk.on.then(|| {
                Button::new("task-exit-desktop")
                    .xsmall()
                    .ghost()
                    .label("Exit")
                    .tooltip("Leave desktop mode (Ctrl+Shift+D)")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.set_desktop_mode(false, window, cx)))
            }))
            .text_color(p.text)
    }

    fn render_desktop_side(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
        let now_playing = self.render_now_playing(&serial, cx);
        let notifications = self.render_notifications(&serial, cx);
        let quick_settings = self.render_quick_settings(&serial, cx);
        let windows: Vec<_> = self.dex_windows.iter().filter(|w| w.serial == serial).cloned().collect();

        let mut list = v_flex().gap_1();
        for w in &windows {
            let focus_id = w.id.clone();
            let min_id = w.id.clone();
            let close_id = w.id.clone();
            list = list.child(
                h_flex()
                    .gap_1()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().font_weight(FontWeight::BOLD).truncate().child(w.app_name.clone()))
                            .child(hint(&p, format!("{}×{} · {} dpi · {}", w.width, w.height, w.dpi, w.hwdec))),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("w-focus-{}", w.id).into()))
                            .xsmall()
                            .ghost()
                            .label("Show")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let core = this.core.clone();
                                let id = focus_id.clone();
                                this.run(window, cx, async move { dex::focus(&core, &id) }, |_, _, _, _| {});
                            })),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("w-min-{}", w.id).into()))
                            .xsmall()
                            .ghost()
                            .label("_")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let core = this.core.clone();
                                let id = min_id.clone();
                                this.run(window, cx, async move { dex::minimize(&core, &id) }, |_, _, _, _| {});
                            })),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("w-close-{}", w.id).into()))
                            .xsmall()
                            .ghost()
                            .label("✕")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                dex::stop(&this.core, &close_id);
                                cx.notify();
                            })),
                    ),
            );
        }
        let builtin: Vec<_> = self.app_windows.iter().filter(|w| w.serial == serial).collect();
        for (i, w) in builtin.iter().enumerate() {
            let handle = w.handle;
            let live = w.live;
            let what = w.package.clone().unwrap_or_else(|| "Phone screen".into());
            let state = if live { "built-in" } else { "built-in · disconnected" };
            list = list.child(
                h_flex()
                    .gap_1()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().font_weight(FontWeight::BOLD).truncate().child(w.label.clone()))
                            .child(hint(&p, format!("{what} · {state}"))),
                    )
                    .child(Button::new(("bw-focus", i)).xsmall().ghost().label("Show").on_click(cx.listener(
                        move |_, _: &ClickEvent, _, cx| {
                            let _ = handle.update(cx, |_, window, _| window.activate_window());
                        },
                    )))
                    .child(Button::new(("bw-close", i)).xsmall().ghost().label("✕").on_click(cx.listener(
                        move |_, _: &ClickEvent, _, cx| {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        },
                    ))),
            );
        }
        let open_count = windows.len() + builtin.len();

        let layout = |id: &'static str, label: &'static str, value: &'static str| {
            Button::new(id)
                .xsmall()
                .label(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.arrange(value, window, cx)))
        };
        let key = |id: &'static str, label: &'static str, code: u32| {
            let serial = serial.clone();
            Button::new(id).xsmall().label(label).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.send_key(serial.clone(), code, window, cx)),
            )
        };
        let shot_serial = serial.clone();
        let send_serial = serial.clone();

        div()
            .id("dex-side")
            .flex_none()
            .w(px(288.0))
            .h_full()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .border_l_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(
                card(&p)
                    .child(h_flex().justify_between().child(heading(&p, format!("App windows ({open_count})"))).when(
                        open_count > 0,
                        |el| {
                            el.child(Button::new("w-close-all").xsmall().ghost().label("Close all").on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let serial = this.selected.clone();
                                    dex::stop_all(&this.core, serial.as_deref());
                                    let handles: Vec<_> = this
                                        .app_windows
                                        .iter()
                                        .filter(|w| Some(&w.serial) == serial.as_ref())
                                        .map(|w| w.handle)
                                        .collect();
                                    for handle in handles {
                                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                                    }
                                    cx.notify();
                                }),
                            ))
                        },
                    ))
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(layout("lay-grid", "Grid", "grid"))
                            .child(layout("lay-split", "Side by side", "side-by-side"))
                            .child(layout("lay-cascade", "Cascade", "cascade"))
                            .child(layout("lay-hide", "Show desktop", "minimize-all")),
                    )
                    .child(list)
                    .when(open_count == 0, |el| {
                        el.child(hint(
                            &p,
                            "Apps you open appear here. Each runs in its own window on its own virtual display.",
                        ))
                    }),
            )
            .when(self.shell.widgets.media, |el| {
                el.child(
                    card(&p)
                        .child(heading(&p, "Media & keys"))
                        .children(now_playing)
                        .child(
                            h_flex()
                                .gap_1()
                                .flex_wrap()
                                .child(key("k-prev", "⏮", keycode::MEDIA_PREVIOUS))
                                .child(key("k-play", "⏯", keycode::MEDIA_PLAY_PAUSE))
                                .child(key("k-next", "⏭", keycode::MEDIA_NEXT)),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .flex_wrap()
                                .child(key("k-vdown", "Vol −", keycode::VOLUME_DOWN))
                                .child(key("k-mute", "Mute", keycode::VOLUME_MUTE))
                                .child(key("k-vup", "Vol +", keycode::VOLUME_UP))
                                .child(key("k-power", "Power", keycode::POWER)),
                        ),
                )
            })
            .children(quick_settings.map(|q| card(&p).child(q)))
            .child(card(&p).child(notifications))
            .when(self.shell.widgets.quick_actions, |el| {
                el.child(
                    card(&p).child(heading(&p, "Quick actions")).child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(widgets::action("qa-shot", "Screenshot").on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| {
                                    this.screenshot(shot_serial.clone(), window, cx)
                                },
                            )))
                            .child(widgets::action("qa-send", "Install / push…").on_click(cx.listener(
                                move |this, _: &ClickEvent, window, cx| {
                                    this.pick_and_send_files(vec![send_serial.clone()], window, cx)
                                },
                            )))
                            .child(widgets::action("qa-clip", "Phone clipboard → PC").on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| this.pull_clipboard(window, cx)),
                            )),
                    ),
                )
            })
            .child(
                card(&p)
                    .child(heading(&p, "Layout"))
                    .child(widgets::row(
                        &p,
                        "Taskbar icons",
                        select(
                            "dex-icons",
                            vec![
                                ("Small".into(), "small".into()),
                                ("Medium".into(), "medium".into()),
                                ("Large".into(), "large".into()),
                            ],
                            &self.shell.icon_size,
                            picker(cx, |app, v, _, _| {
                                app.shell.icon_size = v;
                                app.save_shell();
                            }),
                        ),
                    ))
                    .child(widgets::row(
                        &p,
                        "Tile columns",
                        select(
                            "dex-cols",
                            (2..=4).map(|n| (n.to_string(), n.to_string())).collect(),
                            &self.shell.grid_columns.to_string(),
                            picker(cx, |app, v, _, _| {
                                app.shell.grid_columns = v.parse().unwrap_or(3);
                                app.save_shell();
                            }),
                        ),
                    ))
                    .child(widgets::row(
                        &p,
                        "Wallpaper dim",
                        select(
                            "dex-dim",
                            [0u32, 15, 30, 45, 60].iter().map(|n| (format!("{n}%"), n.to_string())).collect(),
                            &self.shell.wallpaper_dim.to_string(),
                            picker(cx, |app, v, _, _| {
                                app.shell.wallpaper_dim = v.parse().unwrap_or(15);
                                app.save_shell();
                            }),
                        ),
                    )),
            )
    }
}
