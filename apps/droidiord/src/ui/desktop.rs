//! Desktop tab and Desktop Mode shell: wallpaper, icons, floating folders, start menu,
//! taskbar/dock, control center flyout, and side panel.

use super::widgets::{self, battery_icon, card, chip, hint, picker, section_heading, select, status_dot};
use crate::app::{DroidApp, Modal, Tab};
use crate::theme::{self, alpha, hex};
use droidiord_core::desktop::{FolderChild, GridKind};
use droidiord_core::device::keycode;
use droidiord_core::dex::{self, DexLaunch, FORM_FACTORS};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Icon, Side, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, ObjectFit,
    ParentElement, StatefulInteractiveElement, Styled, StyledImage as _, WeakEntity, Window, div, img,
    linear_color_stop, linear_gradient, px,
};

/// Wallpaper presets as two-stop gradients.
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

fn app_icon_menu(
    menu: PopupMenu,
    weak: WeakEntity<DroidApp>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
    item_id: String,
    pkg: String,
    label: String,
    form_factor: String,
    pinned: bool,
    folders: Vec<(String, String)>,
) -> PopupMenu {
    let w_open = weak.clone();
    let p_open = pkg.clone();
    let l_open = label.clone();
    let ff_open = form_factor.clone();

    let w_force = weak.clone();
    let p_force = pkg.clone();
    let l_force = label.clone();
    let ff_force = form_factor.clone();

    let w_rec = weak.clone();
    let p_rec = pkg.clone();
    let l_rec = label.clone();
    let ff_rec = form_factor;

    let w_pin = weak.clone();
    let p_pin = pkg.clone();

    let w_rm = weak.clone();
    let id_rm = item_id.clone();

    let w_sub_ff = weak.clone();
    let p_sub_ff = pkg.clone();
    let l_sub_ff = label.clone();
    let id_sub_ff = item_id;

    let w_sub_folders = weak;
    let p_sub_folders = pkg;
    let l_sub_folders = label;

    menu.min_w(px(210.0))
        .check_side(Side::Right)
        .item(PopupMenuItem::new("Open").icon(IconName::AppWindow).on_click(move |_, window, cx| {
            let _ = w_open.update(cx, |app, cx| {
                app.launch_app_window(p_open.clone(), l_open.clone(), &ff_open, None, window, cx);
            });
        }))
        .submenu_with_icon(Some(Icon::new(IconName::SlidersHorizontal)), "Open as", window, cx, move |sub, _, _| {
            let mut sub = sub.min_w(px(180.0));
            for ff in FORM_FACTORS {
                let weak = w_sub_ff.clone();
                let pkg = p_sub_ff.clone();
                let label = l_sub_ff.clone();
                let item_id = id_sub_ff.clone();
                sub = sub.item(PopupMenuItem::new(ff.name).on_click(move |_, window, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        app.shell.set_item_form_factor(&item_id, ff.id);
                        app.save_shell();
                        app.launch_app_window(pkg.clone(), label.clone(), ff.id, None, window, cx);
                    });
                }));
            }
            sub
        })
        .item(PopupMenuItem::new("Force-stop and reopen").icon(IconName::RotateCw).on_click(move |_, window, cx| {
            let _ = w_force.update(cx, |app, cx| {
                app.launch_app_window(p_force.clone(), l_force.clone(), &ff_force, Some(true), window, cx);
            });
        }))
        .item(PopupMenuItem::new("Record in window").icon(IconName::Video).on_click(move |_, window, cx| {
            let _ = w_rec.update(cx, |app, cx| {
                app.record_app_window(p_rec.clone(), l_rec.clone(), &ff_rec, window, cx);
            });
        }))
        .separator()
        .item(
            PopupMenuItem::new(if pinned { "Unpin from taskbar" } else { "Pin to taskbar" })
                .icon(if pinned { IconName::PinOff } else { IconName::Pin })
                .on_click(move |_, _, cx| {
                    let _ = w_pin.update(cx, |app, cx| {
                        app.shell.toggle_pin(&p_pin);
                        app.save_shell();
                        cx.notify();
                    });
                }),
        )
        .when(!folders.is_empty(), |m| {
            m.submenu_with_icon(
                Some(Icon::new(IconName::FolderPlus)),
                "Copy to folder",
                window,
                cx,
                move |sub, _, _| {
                    let mut sub = sub.min_w(px(176.0));
                    for (folder_id, folder_label) in &folders {
                        let weak = w_sub_folders.clone();
                        let child = FolderChild {
                            package_name: p_sub_folders.clone(),
                            label: l_sub_folders.clone(),
                            form_factor: None,
                        };
                        let folder_id = folder_id.clone();
                        sub = sub.item(PopupMenuItem::new(folder_label.clone()).icon(IconName::Folder).on_click(
                            move |_, _, cx| {
                                let _ = weak.update(cx, |app, cx| {
                                    app.shell.add_to_folder(&folder_id, child.clone());
                                    app.save_shell();
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    sub
                },
            )
        })
        .separator()
        .item(PopupMenuItem::new("Remove from desktop").icon(IconName::Trash).danger().on_click(move |_, _, cx| {
            let _ = w_rm.update(cx, |app, cx| {
                app.shell.remove_item(&id_rm);
                app.save_shell();
                cx.notify();
            });
        }))
}

fn fill_arrange_menu(menu: PopupMenu, weak: WeakEntity<DroidApp>) -> PopupMenu {
    let w_grid = weak.clone();
    let w_split = weak.clone();
    let w_cascade = weak.clone();
    let w_min = weak;
    menu.min_w(px(180.0))
        .item(PopupMenuItem::new("Grid").icon(IconName::LayoutGrid).on_click(move |_, window, cx| {
            let _ = w_grid.update(cx, |app, cx| app.arrange("grid", window, cx));
        }))
        .item(PopupMenuItem::new("Side by side").icon(IconName::Columns2).on_click(move |_, window, cx| {
            let _ = w_split.update(cx, |app, cx| app.arrange("side-by-side", window, cx));
        }))
        .item(PopupMenuItem::new("Cascade").icon(IconName::Layers).on_click(move |_, window, cx| {
            let _ = w_cascade.update(cx, |app, cx| app.arrange("cascade", window, cx));
        }))
        .separator()
        .item(PopupMenuItem::new("Minimize all").icon(IconName::Minimize2).on_click(move |_, window, cx| {
            let _ = w_min.update(cx, |app, cx| app.arrange("minimize-all", window, cx));
        }))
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
        let rec_params = params.clone();
        let rec_serial = serial.clone();
        self.run(window, cx, async move { dex::launch_app(&core, params).await }, move |app, result, window, cx| {
            match result {
                Ok(_) => {
                    let list = app.dex_launches.entry(rec_serial).or_default();
                    list.retain(|p| p.package != rec_params.package);
                    list.push(rec_params);
                    app.info(window, cx, format!("Opened {label} in a window ({}×{})", ff.width, ff.height));
                }
                Err(e) => app.error(window, cx, format!("Failed to open {label}: {e}")),
            }
        });
    }

    /// Opens `package` in a scrcpy virtual-display window recording straight to `Videos/<brand>/`.
    pub fn record_app_window(
        &mut self,
        package: String,
        label: String,
        form_factor: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(serial) = self.selected.clone() else {
            self.warn(window, cx, "Connect and select a device first.");
            return;
        };
        let shell = self.shell.clone();
        let ff = dex::form_factor(form_factor);
        let index = self.dex_windows.iter().filter(|w| w.serial == serial).count();
        let (x, y, size) = dex::placement(index, ff.width, ff.height, shell.grid_columns as usize, shell.flex_display);
        let (bit_rate, max_fps) = shell.stream();
        let safe_label = droidiord_core::files::sanitize_local_filename(&label);
        let file_name = format!("{safe_label}_{}.mp4", chrono::Local::now().format("%Y%m%d_%H%M%S"));
        let rec_path = droidiord_core::files::free_path(&droidiord_core::paths::videos_dir(), &file_name);
        let rec_display = rec_path.display().to_string();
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
            force_stop: shell.force_stop_on_launch,
            record_file: Some(rec_display.clone()),
            ..DexLaunch::default()
        };
        let _ = self.store.record_app_launch(&serial, &package, ff.id, ff.width, ff.height, ff.dpi);
        let core = self.core.clone();
        self.run(window, cx, async move { dex::launch_app(&core, params).await }, move |app, result, window, cx| {
            match result {
                Ok(_) => app.info(window, cx, format!("Recording {label} to {rec_display}")),
                Err(e) => app.error(window, cx, format!("Failed to record {label}: {e}")),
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

    pub(crate) fn arrange(&mut self, layout: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let serial = self.selected.clone().unwrap_or_default();
        let has_dex = self.dex_windows.iter().any(|w| w.serial == serial);
        if self.desk.on || (!self.desk.panes.is_empty() && !has_dex) {
            self.arrange_panes(layout, window, cx);
            return;
        }
        let Some(serial) = self.selected.clone() else { return };
        let core = self.core.clone();
        self.run(window, cx, async move { dex::arrange(&core, &serial, layout) }, |app, moved, window, cx| {
            if moved == 0 {
                app.info(window, cx, "No app windows are open.");
            }
        });
    }

    fn open_start_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_menu_open = true;
        self.open_folder = None;
        self.desk_drawer_open = false;
        let search = self.inputs.app_search.clone();
        search.update(cx, |state, cx| state.focus(window, cx));
        if let Some(serial) = self.selected.clone()
            && !self.device_apps.contains_key(&serial)
        {
            self.load_apps(&serial, true, window, cx);
        }
        cx.notify();
    }

    pub fn load_apps(&mut self, serial: &str, include_system: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.apps_loading.insert(serial.to_string()) {
            return;
        }
        let target = serial.to_string();
        let key = serial.to_string();
        let user_id = self.selected_user.get(serial).copied();
        self.run(
            window,
            cx,
            async move {
                let (users_res, apps_res) = tokio::join!(
                    droidiord_core::apps::list_users(&target),
                    droidiord_core::apps::list_installed_for_user(&target, user_id, include_system),
                );
                (users_res.unwrap_or_default(), apps_res)
            },
            move |app, (users, result), window, cx| {
                app.apps_loading.remove(&key);
                if !users.is_empty() {
                    app.device_users.insert(key.clone(), users);
                }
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
        if !self.devices.iter().any(|d| d.serial == serial && d.is_online()) {
            return;
        }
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
                    if let Some(apps) = app.device_apps.get_mut(&key) {
                        droidiord_core::helper::label_apps(&key, apps);
                    }
                    app.app_icons.insert(key, icons);
                }
                Err(e) => {
                    if app.app_icons.get(&key).is_some_and(std::collections::HashMap::is_empty) {
                        app.app_icons.remove(&key);
                    }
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
                    gpui_kit::ImageSource::from(path.clone()).remove_asset(cx);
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
            .when(self.desk_side_open, |el| el.child(self.render_desktop_side(cx)))
            .into_any_element()
    }

    fn render_desktop_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        h_flex()
            .flex_none()
            .gap_1p5()
            .flex_wrap()
            .px_2p5()
            .py_1p5()
            .border_b_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(
                Button::new("dex-desktop-mode")
                    .xsmall()
                    .primary()
                    .icon(IconName::Maximize2)
                    .label("Desktop mode")
                    .tooltip("Full-window desktop: apps open as windows inside it (Ctrl+Shift+D)")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.set_desktop_mode(true, window, cx))),
            )
            .child(
                Button::new("dex-apps")
                    .xsmall()
                    .toggled(self.start_menu_open)
                    .icon(IconName::LayoutGrid)
                    .label("Apps")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.start_menu_open {
                            this.start_menu_open = false;
                            cx.notify();
                        } else {
                            this.open_start_menu(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("dex-open-phone")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Smartphone)
                    .label("Phone")
                    .tooltip("Open the phone's own screen in a window")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_screen_in_app(window, cx))),
            )
            .child(
                Button::new("dex-phone-desktop")
                    .xsmall()
                    .ghost()
                    .icon(IconName::MonitorSmartphone)
                    .label("DeX")
                    .tooltip("The phone's own launcher (Samsung DeX, Motorola Ready For, or home) on a virtual display")
                    .loading(self.is_busy("phone-desktop"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.launch_phone_desktop(window, cx))),
            )
            .child(Button::new("dex-folder").xsmall().ghost().icon(IconName::FolderPlus).label("Folder").on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.open_modal(Modal::NewFolder, window, cx)),
            ))
            .child(div().flex_1())
            .child(self.render_desktop_engine_menu(cx))
            .child(self.render_desktop_wallpaper_menu(cx))
            .child(
                Button::new("dex-side-toggle")
                    .xsmall()
                    .ghost()
                    .icon(if self.desk_side_open { IconName::PanelRightClose } else { IconName::PanelRightOpen })
                    .tooltip(if self.desk_side_open { "Hide side panel" } else { "Show side panel" })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.desk_side_open = !this.desk_side_open;
                        let _ = this.store.set_setting("ui.desk_side", &this.desk_side_open);
                        cx.notify();
                    })),
            )
    }

    fn render_desktop_engine_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let shell = self.shell.clone();
        Button::new("dex-engine-menu")
            .xsmall()
            .outline()
            .dropdown_caret(true)
            .icon(IconName::SlidersHorizontal)
            .label("Display")
            .dropdown_menu(move |menu, window, cx| {
                let s_ff = shell.default_form_factor.clone();
                let s_q = shell.quality.clone();
                let s_codec = shell.default_codec.clone();
                let s_hw = shell.default_hwdec.clone();
                let w_ff = weak.clone();
                let w_q = weak.clone();
                let w_codec = weak.clone();
                let w_hw = weak.clone();
                let w_builtin = weak.clone();
                let w_flex = weak.clone();
                let w_off = weak.clone();
                let w_fstop = weak.clone();

                menu.min_w(px(230.0))
                    .check_side(Side::Right)
                    .submenu_with_icon(
                        Some(Icon::new(IconName::RectangleHorizontal)),
                        "Form factor",
                        window,
                        cx,
                        move |sub, _, _| {
                            let mut sub = sub.min_w(px(190.0)).check_side(Side::Right);
                            for ff in FORM_FACTORS {
                                let weak = w_ff.clone();
                                let id = ff.id;
                                sub = sub.item(PopupMenuItem::new(ff.name).checked(s_ff == id).on_click(
                                    move |_, _, cx| {
                                        let _ = weak.update(cx, |app, cx| {
                                            app.shell.default_form_factor = id.into();
                                            app.save_shell();
                                            cx.notify();
                                        });
                                    },
                                ));
                            }
                            sub
                        },
                    )
                    .submenu_with_icon(
                        Some(Icon::new(IconName::Zap)),
                        "Stream quality",
                        window,
                        cx,
                        move |sub, _, _| {
                            let mut sub = sub.min_w(px(200.0)).check_side(Side::Right);
                            for (label, id) in [
                                ("Fast (3 Mbps, 30 fps)", "fast"),
                                ("Balanced (8 Mbps)", "balanced"),
                                ("Quality (20 Mbps)", "quality"),
                            ] {
                                let weak = w_q.clone();
                                sub =
                                    sub.item(PopupMenuItem::new(label).checked(s_q == id).on_click(move |_, _, cx| {
                                        let _ = weak.update(cx, |app, cx| {
                                            app.shell.quality = id.into();
                                            app.save_shell();
                                            cx.notify();
                                        });
                                    }));
                            }
                            sub
                        },
                    )
                    .submenu_with_icon(Some(Icon::new(IconName::Video)), "Video codec", window, cx, move |sub, _, _| {
                        let mut sub = sub.min_w(px(160.0)).check_side(Side::Right);
                        for (label, id) in [("H.264", "h264"), ("H.265", "h265"), ("AV1", "av1")] {
                            let weak = w_codec.clone();
                            sub =
                                sub.item(PopupMenuItem::new(label).checked(s_codec == id).on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |app, cx| {
                                        app.shell.default_codec = id.into();
                                        app.save_shell();
                                        cx.notify();
                                    });
                                }));
                        }
                        sub
                    })
                    .submenu_with_icon(
                        Some(Icon::new(IconName::Cpu)),
                        "Hardware decode",
                        window,
                        cx,
                        move |sub, _, _| {
                            let mut sub = sub.min_w(px(180.0)).check_side(Side::Right);
                            for (label, id) in [
                                ("auto (GPU)", "auto"),
                                ("d3d11va", "d3d11va"),
                                ("videotoolbox", "videotoolbox"),
                                ("vaapi", "vaapi"),
                                ("software", "disabled"),
                            ] {
                                let weak = w_hw.clone();
                                sub = sub.item(PopupMenuItem::new(label).checked(s_hw == id).on_click(
                                    move |_, _, cx| {
                                        let _ = weak.update(cx, |app, cx| {
                                            app.shell.default_hwdec = id.into();
                                            app.save_shell();
                                            cx.notify();
                                        });
                                    },
                                ));
                            }
                            sub
                        },
                    )
                    .separator()
                    .item(PopupMenuItem::new("Built-in windows").checked(shell.builtin_windows).on_click(
                        move |_, _, cx| {
                            let _ = w_builtin.update(cx, |app, cx| {
                                app.shell.builtin_windows = !app.shell.builtin_windows;
                                app.save_shell();
                                cx.notify();
                            });
                        },
                    ))
                    .item(PopupMenuItem::new("Flex display").checked(shell.flex_display).on_click(move |_, _, cx| {
                        let _ = w_flex.update(cx, |app, cx| {
                            app.shell.flex_display = !app.shell.flex_display;
                            app.save_shell();
                            cx.notify();
                        });
                    }))
                    .item(PopupMenuItem::new("Phone screen off").checked(shell.turn_screen_off).on_click(
                        move |_, _, cx| {
                            let _ = w_off.update(cx, |app, cx| {
                                app.shell.turn_screen_off = !app.shell.turn_screen_off;
                                app.save_shell();
                                cx.notify();
                            });
                        },
                    ))
                    .item(PopupMenuItem::new("Force-stop on launch").checked(shell.force_stop_on_launch).on_click(
                        move |_, _, cx| {
                            let _ = w_fstop.update(cx, |app, cx| {
                                app.shell.force_stop_on_launch = !app.shell.force_stop_on_launch;
                                app.save_shell();
                                cx.notify();
                            });
                        },
                    ))
            })
            .into_any_element()
    }

    fn render_desktop_wallpaper_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.entity().downgrade();
        let current_wall =
            if self.shell.wallpaper_type == "preset" { self.shell.wallpaper_value.clone() } else { String::new() };
        let label = if current_wall.is_empty() {
            "Phone wallpaper"
        } else {
            WALLPAPERS.iter().find(|w| w.0 == current_wall).map(|w| w.1).unwrap_or("Wallpaper")
        };
        Button::new("dex-wall-menu")
            .xsmall()
            .outline()
            .dropdown_caret(true)
            .icon(IconName::Wallpaper)
            .label(label)
            .loading(self.is_busy("wallpaper"))
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu.min_w(px(190.0)).check_side(Side::Right);
                for (id, name, _, _) in WALLPAPERS {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(name).checked(current_wall == id).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |app, cx| {
                            app.shell.wallpaper_type = "preset".into();
                            app.shell.wallpaper_value = id.into();
                            app.save_shell();
                            cx.notify();
                        });
                    }));
                }
                let weak = weak.clone();
                menu.separator().item(PopupMenuItem::new("Sync from phone").icon(IconName::Smartphone).on_click(
                    move |_, window, cx| {
                        let _ = weak.update(cx, |app, cx| app.sync_wallpaper(window, cx));
                    },
                ))
            })
            .into_any_element()
    }

    /// Wallpaper, icons, floating folder overlay, start menu, control center, and taskbar.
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
                .hover(|s| s.bg(alpha(gpui_kit::white(), 0.1)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_start_menu(window, cx);
                }))
                .child(
                    div()
                        .w(px(icon))
                        .h(px(icon))
                        .rounded(px(icon * 0.28))
                        .border_1()
                        .border_color(alpha(gpui_kit::white(), 0.35))
                        .bg(alpha(gpui_kit::white(), 0.06))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(gpui_kit::white())
                        .child(Icon::new(IconName::Plus)),
                )
                .child(div().text_xs().text_color(gpui_kit::white()).child("Add app")),
        );

        let background: AnyElement = if shell.wallpaper_type == "image" && !shell.wallpaper_value.is_empty() {
            img(std::path::PathBuf::from(&shell.wallpaper_value))
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .object_fit(ObjectFit::Cover)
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
        let weak_ctx = cx.entity().downgrade();
        let desk_on = self.desk.on;
        let current_icon_size = shell.icon_size.clone();
        let current_taskbar = shell.taskbar_pos.clone();
        let current_wall = if shell.wallpaper_type == "preset" { shell.wallpaper_value.clone() } else { String::new() };

        let panes = if self.desk.on { self.render_panes(cx) } else { Vec::new() };
        let folder_overlay = self.open_folder.as_deref().and_then(|fid| self.render_folder_overlay(fid, cx));
        let control_center = (self.desk.on && self.desk_drawer_open).then(|| self.render_desk_control_center(cx));
        let floating = self.shell.taskbar_pos == "floating";

        v_flex()
            .id("dex-surface")
            .flex_1()
            .min_h_0()
            .when(self.desk.on, |el| el.size_full())
            .relative()
            .overflow_hidden()
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape"
                    && (this.start_menu_open || this.open_folder.is_some() || this.desk_drawer_open)
                {
                    this.start_menu_open = false;
                    this.open_folder = None;
                    this.desk_drawer_open = false;
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .child(background)
            .child(div().absolute().top_0().left_0().size_full().bg(dim))
            .child(
                div()
                    .id("dex-grid")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(floating, |el| el.pb(px(12.0)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if this.start_menu_open || this.open_folder.is_some() || this.desk_drawer_open {
                            this.start_menu_open = false;
                            this.open_folder = None;
                            this.desk_drawer_open = false;
                            cx.notify();
                        }
                    }))
                    .context_menu(move |menu, window, cx| {
                        let w_apps = weak_ctx.clone();
                        let w_phone = weak_ctx.clone();
                        let w_folder = weak_ctx.clone();
                        let w_arr = weak_ctx.clone();
                        let w_wall = weak_ctx.clone();
                        let w_size = weak_ctx.clone();
                        let w_bar = weak_ctx.clone();
                        let w_mode = weak_ctx.clone();
                        let wall_cur = current_wall.clone();
                        let size_cur = current_icon_size.clone();
                        let bar_cur = current_taskbar.clone();
                        menu.min_w(px(210.0))
                            .check_side(Side::Right)
                            .item(PopupMenuItem::new("Open Apps menu").icon(IconName::LayoutGrid).on_click(
                                move |_, window, cx| {
                                    let _ = w_apps.update(cx, |app, cx| app.open_start_menu(window, cx));
                                },
                            ))
                            .item(PopupMenuItem::new("Open phone screen").icon(IconName::Smartphone).on_click(
                                move |_, window, cx| {
                                    let _ = w_phone.update(cx, |app, cx| {
                                        if app.desk.on {
                                            app.open_screen_in_pane(window, cx);
                                        } else {
                                            app.open_screen_in_app(window, cx);
                                        }
                                    });
                                },
                            ))
                            .item(PopupMenuItem::new("New folder…").icon(IconName::FolderPlus).on_click(
                                move |_, window, cx| {
                                    let _ = w_folder.update(cx, |app, cx| {
                                        app.open_modal(Modal::NewFolder, window, cx);
                                    });
                                },
                            ))
                            .separator()
                            .submenu_with_icon(
                                Some(Icon::new(IconName::Columns2)),
                                "Arrange windows",
                                window,
                                cx,
                                move |sub, _, _| fill_arrange_menu(sub, w_arr.clone()),
                            )
                            .submenu_with_icon(
                                Some(Icon::new(IconName::Wallpaper)),
                                "Wallpaper",
                                window,
                                cx,
                                move |sub, _, _| {
                                    let mut sub = sub.min_w(px(180.0)).check_side(Side::Right);
                                    for (id, name, _, _) in WALLPAPERS {
                                        let weak = w_wall.clone();
                                        sub = sub.item(PopupMenuItem::new(name).checked(wall_cur == id).on_click(
                                            move |_, _, cx| {
                                                let _ = weak.update(cx, |app, cx| {
                                                    app.shell.wallpaper_type = "preset".into();
                                                    app.shell.wallpaper_value = id.into();
                                                    app.save_shell();
                                                    cx.notify();
                                                });
                                            },
                                        ));
                                    }
                                    sub
                                },
                            )
                            .submenu_with_icon(
                                Some(Icon::new(IconName::LayoutGrid)),
                                "Icon size",
                                window,
                                cx,
                                move |sub, _, _| {
                                    let mut sub = sub.min_w(px(140.0)).check_side(Side::Right);
                                    for (label, id) in [("Small", "small"), ("Medium", "medium"), ("Large", "large")] {
                                        let weak = w_size.clone();
                                        sub = sub.item(PopupMenuItem::new(label).checked(size_cur == id).on_click(
                                            move |_, _, cx| {
                                                let _ = weak.update(cx, |app, cx| {
                                                    app.shell.icon_size = id.into();
                                                    app.save_shell();
                                                    cx.notify();
                                                });
                                            },
                                        ));
                                    }
                                    sub
                                },
                            )
                            .submenu_with_icon(
                                Some(Icon::new(IconName::PanelBottom)),
                                "Taskbar style",
                                window,
                                cx,
                                move |sub, _, _| {
                                    let mut sub = sub.min_w(px(170.0)).check_side(Side::Right);
                                    for (label, id) in [("Docked bottom", "bottom"), ("Floating dock", "floating")] {
                                        let weak = w_bar.clone();
                                        sub = sub.item(PopupMenuItem::new(label).checked(bar_cur == id).on_click(
                                            move |_, window, cx| {
                                                let _ = weak.update(cx, |app, cx| {
                                                    app.shell.taskbar_pos = id.into();
                                                    app.save_shell();
                                                    app.fit_panes(window, cx);
                                                    cx.notify();
                                                });
                                            },
                                        ));
                                    }
                                    sub
                                },
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new(if desk_on { "Leave desktop mode" } else { "Enter desktop mode" })
                                    .icon(if desk_on { IconName::LogOut } else { IconName::Maximize2 })
                                    .on_click(move |_, window, cx| {
                                        let _ = w_mode.update(cx, |app, cx| app.set_desktop_mode(!desk_on, window, cx));
                                    }),
                            )
                    })
                    .child(grid),
            )
            .children(panes)
            .children(folder_overlay)
            .when(self.start_menu_open, |el| el.child(self.render_start_menu(cx)))
            .children(control_center)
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
                let running = self.dex_windows.iter().filter(|w| w.serial == serial && w.package == package).count()
                    + self
                        .app_windows
                        .iter()
                        .filter(|w| w.serial == serial && w.package.as_deref() == Some(package.as_str()))
                        .count()
                    + self
                        .desk
                        .panes
                        .iter()
                        .filter(|p| p.serial == serial && p.package.as_deref() == Some(package.as_str()))
                        .count();
                let ff_badge = dex::form_factor(&form_factor).badge;
                let open_pkg = package.clone();
                let open_label = label.clone();
                let open_ff = form_factor.clone();
                let folders: Vec<(String, String)> = self
                    .shell
                    .grid_items
                    .iter()
                    .filter(|i| i.kind == GridKind::Folder)
                    .map(|i| (i.id.clone(), i.label.clone()))
                    .collect();
                let pinned = self.shell.is_pinned(&package);
                let weak_btn = cx.entity().downgrade();
                let weak_ctx = weak_btn.clone();
                let (m_id, m_pkg, m_label, m_ff, m_folders) =
                    (id.clone(), package.clone(), label.clone(), form_factor.clone(), folders.clone());
                v_flex()
                    .id(gpui_kit::ElementId::Name(format!("icon-{id}").into()))
                    .w(px(icon + 48.0))
                    .items_center()
                    .gap_1()
                    .p_2()
                    .rounded(px(12.0))
                    .cursor_pointer()
                    .border_1()
                    .border_color(alpha(gpui_kit::white(), 0.0))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.1)).border_color(alpha(gpui_kit::white(), 0.16)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.launch_app_window(open_pkg.clone(), open_label.clone(), &open_ff, None, window, cx);
                    }))
                    .context_menu(move |menu, window, cx| {
                        app_icon_menu(
                            menu,
                            weak_ctx.clone(),
                            window,
                            cx,
                            m_id.clone(),
                            m_pkg.clone(),
                            m_label.clone(),
                            m_ff.clone(),
                            pinned,
                            m_folders.clone(),
                        )
                    })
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
                            .items_center()
                            .child(div().text_size(px(9.0)).text_color(alpha(gpui_kit::white(), 0.65)).child(ff_badge))
                            .when(running > 0, |el| el.child(chip(theme::emerald(), running.to_string())))
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("icon-menu-{id}").into()))
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Ellipsis)
                                    .dropdown_menu(move |menu, window, cx| {
                                        app_icon_menu(
                                            menu,
                                            weak_btn.clone(),
                                            window,
                                            cx,
                                            id.clone(),
                                            package.clone(),
                                            label.clone(),
                                            form_factor.clone(),
                                            pinned,
                                            folders.clone(),
                                        )
                                    }),
                            ),
                    )
                    .into_any_element()
            }
            GridKind::Folder => {
                let children = item.children.clone().unwrap_or_default();
                let open = self.open_folder.as_deref() == Some(id.as_str());
                let toggle_id = id.clone();
                let weak_ctx = cx.entity().downgrade();
                let (c_open, c_rename, c_del) = (id.clone(), id.clone(), id.clone());
                let mini_size = ((icon - 16.0) / 2.0).max(8.0);
                let mut minis = div()
                    .w(px(icon))
                    .h(px(icon))
                    .p(px(4.0))
                    .overflow_hidden()
                    .rounded(px(icon * 0.28))
                    .bg(alpha(gpui_kit::white(), if open { 0.28 } else { 0.16 }))
                    .border_1()
                    .border_color(alpha(gpui_kit::white(), if open { 0.45 } else { 0.18 }))
                    .flex()
                    .flex_wrap()
                    .content_center()
                    .justify_center()
                    .gap(px(2.0));
                for child in children.iter().take(4) {
                    minis = minis.child(self.badge(&child.package_name, &child.label, mini_size));
                }
                v_flex()
                    .id(gpui_kit::ElementId::Name(format!("folder-{id}").into()))
                    .w(px(icon + 48.0))
                    .items_center()
                    .gap_1()
                    .p_2()
                    .rounded(px(12.0))
                    .cursor_pointer()
                    .border_1()
                    .border_color(alpha(gpui_kit::white(), if open { 0.22 } else { 0.0 }))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.1)).border_color(alpha(gpui_kit::white(), 0.16)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.start_menu_open = false;
                        this.desk_drawer_open = false;
                        this.open_folder = if this.open_folder.as_deref() == Some(toggle_id.as_str()) {
                            None
                        } else {
                            Some(toggle_id.clone())
                        };
                        cx.notify();
                    }))
                    .context_menu(move |menu, _, _| {
                        let w_open = weak_ctx.clone();
                        let w_ren = weak_ctx.clone();
                        let w_del = weak_ctx.clone();
                        let id_open = c_open.clone();
                        let id_ren = c_rename.clone();
                        let id_del = c_del.clone();
                        menu.min_w(px(176.0))
                            .item(PopupMenuItem::new("Open folder").icon(IconName::FolderOpen).on_click(
                                move |_, _, cx| {
                                    let _ = w_open.update(cx, |app, cx| {
                                        app.open_folder = Some(id_open.clone());
                                        cx.notify();
                                    });
                                },
                            ))
                            .item(PopupMenuItem::new("Rename folder…").icon(IconName::Pencil).on_click(
                                move |_, window, cx| {
                                    let _ = w_ren.update(cx, |app, cx| {
                                        app.open_modal(Modal::RenameFolder(id_ren.clone()), window, cx);
                                    });
                                },
                            ))
                            .separator()
                            .item(PopupMenuItem::new("Delete folder").icon(IconName::Trash).danger().on_click(
                                move |_, _, cx| {
                                    let _ = w_del.update(cx, |app, cx| {
                                        app.shell.remove_item(&id_del);
                                        if app.open_folder.as_deref() == Some(id_del.as_str()) {
                                            app.open_folder = None;
                                        }
                                        app.save_shell();
                                        cx.notify();
                                    });
                                },
                            ))
                    })
                    .child(minis)
                    .child(div().text_xs().text_color(gpui_kit::white()).truncate().child(label))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(alpha(gpui_kit::white(), 0.65))
                            .child(format!("{} apps", children.len())),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_folder_overlay(&self, folder_id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = theme::palette(cx);
        let item = self.shell.grid_items.iter().find(|i| i.kind == GridKind::Folder && i.id == folder_id)?;
        let id = item.id.clone();
        let label = item.label.clone();
        let children = item.children.clone().unwrap_or_default();

        let mut grid = div().flex().flex_wrap().gap_2();
        for child in &children {
            let pkg = child.package_name.clone();
            let child_label = child.label.clone();
            let ff = child.form_factor.clone().unwrap_or_else(|| self.shell.default_form_factor.clone());
            let folder = id.clone();
            let remove_pkg = child.package_name.clone();
            grid = grid.child(
                v_flex()
                    .id(gpui_kit::ElementId::Name(format!("fchild-{folder}-{pkg}").into()))
                    .w(px(96.0))
                    .p_2()
                    .gap_1()
                    .items_center()
                    .rounded(px(12.0))
                    .cursor_pointer()
                    .bg(alpha(gpui_kit::white(), 0.05))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.12)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_folder = None;
                        this.launch_app_window(pkg.clone(), child_label.clone(), &ff, None, window, cx);
                    }))
                    .child(
                        h_flex().w_full().justify_end().child(
                            Button::new(gpui_kit::ElementId::Name(format!("fremove-{folder}-{remove_pkg}").into()))
                                .xsmall()
                                .ghost()
                                .icon(IconName::X)
                                .tooltip("Remove from folder")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.shell.remove_from_folder(&folder, &remove_pkg);
                                    this.save_shell();
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(self.badge(&child.package_name, &child.label, 40.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(gpui_kit::white())
                            .max_w(px(80.0))
                            .truncate()
                            .child(child.label.clone()),
                    ),
            );
        }

        let ren_id = id.clone();
        let del_id = id;
        Some(
            div()
                .id("folder-backdrop")
                .absolute()
                .inset_0()
                .bg(alpha(gpui_kit::black(), 0.35))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.open_folder = None;
                    cx.notify();
                }))
                .child(
                    v_flex()
                        .id("folder-overlay-card")
                        .w(px(440.0))
                        .max_h(px(420.0))
                        .gap_3()
                        .p_4()
                        .rounded(px(18.0))
                        .bg(alpha(p.surface2, 0.96))
                        .border_1()
                        .border_color(p.border)
                        .shadow_2xl()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(Icon::new(IconName::FolderOpen).text_color(p.accent))
                                .child(div().text_base().font_weight(FontWeight::BOLD).flex_1().truncate().child(label))
                                .child(chip(p.text_dim, format!("{} apps", children.len())))
                                .child(
                                    Button::new("folder-rename")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Pencil)
                                        .tooltip("Rename folder")
                                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                            this.open_modal(Modal::RenameFolder(ren_id.clone()), window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("folder-delete")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Trash)
                                        .tooltip("Delete folder")
                                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.shell.remove_item(&del_id);
                                            this.open_folder = None;
                                            this.save_shell();
                                            cx.notify();
                                        })),
                                )
                                .child(Button::new("folder-close").xsmall().ghost().icon(IconName::X).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.open_folder = None;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .when(children.is_empty(), |el| {
                            el.child(hint(
                                &p,
                                "This folder is empty. Right-click a desktop app icon and choose Copy to folder.",
                            ))
                        })
                        .child(div().id("folder-scroll").flex_1().min_h_0().overflow_y_scroll().child(grid)),
                )
                .into_any_element(),
        )
    }

    fn render_start_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
        let query = self.input_text(&self.inputs.app_search, cx).to_lowercase();
        let loading = self.apps_loading.contains(&serial);
        let mut apps: Vec<(String, String, bool)> = Vec::new();
        if let Some(caps_apps) = self.caps.get(&serial).and_then(|c| c.apps.as_ref()) {
            apps.extend(caps_apps.iter().map(|a| (a.package_name.clone(), a.name.clone(), false)));
        }
        if let Some(installed) = self.device_apps.get(&serial) {
            for app in installed {
                if !self.start_show_system && app.is_system {
                    continue;
                }
                if !apps.iter().any(|(pkg, _, _)| pkg == &app.package_name) {
                    apps.push((app.package_name.clone(), app.label.clone(), app.is_system));
                }
            }
        }
        apps.sort_by_key(|(_, label, _)| label.to_lowercase());
        apps.retain(|(pkg, label, _)| {
            query.is_empty() || pkg.to_lowercase().contains(&query) || label.to_lowercase().contains(&query)
        });
        let total = apps.len();

        let mut grid = div().flex().flex_wrap().gap_2();
        for (package, label, is_system) in apps.into_iter().take(240) {
            let on_desktop = self.shell.grid_items.iter().any(|i| i.package_name.as_deref() == Some(package.as_str()));
            let open_pkg = package.clone();
            let open_label = label.clone();
            let pin_pkg = package.clone();
            let pin_label = label.clone();
            grid = grid.child(
                h_flex()
                    .id(gpui_kit::ElementId::Name(format!("start-{package}").into()))
                    .w(px(218.0))
                    .gap_2()
                    .p_2()
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .bg(alpha(gpui_kit::white(), 0.04))
                    .border_1()
                    .border_color(alpha(gpui_kit::white(), 0.06))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.1)).border_color(alpha(p.accent, 0.45)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let ff = this.shell.default_form_factor.clone();
                        this.launch_app_window(open_pkg.clone(), open_label.clone(), &ff, None, window, cx);
                    }))
                    .child(self.badge(&package, &label, 32.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().font_weight(FontWeight::BOLD).truncate().child(label.clone()))
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(if is_system { theme::amber() } else { p.text_dim })
                                    .truncate()
                                    .child(package.clone()),
                            ),
                    )
                    .child({
                        let on_taskbar = self.shell.is_pinned(&package);
                        let fully_pinned = on_desktop && on_taskbar;
                        Button::new(gpui_kit::ElementId::Name(format!("start-pin-{package}").into()))
                            .xsmall()
                            .ghost()
                            .toggled(fully_pinned)
                            .icon(if on_taskbar { IconName::PinOff } else { IconName::Pin })
                            .tooltip(if fully_pinned {
                                "Unpin from taskbar"
                            } else if on_desktop {
                                "Pin to taskbar"
                            } else {
                                "Pin to desktop & taskbar"
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if on_taskbar {
                                    this.shell.toggle_pin(&pin_pkg);
                                } else {
                                    if !on_desktop {
                                        this.shell.pin_to_desktop(&pin_pkg, &pin_label);
                                    }
                                    this.shell.ensure_pinned(&pin_pkg);
                                }
                                this.save_shell();
                                cx.notify();
                            }))
                    }),
            );
        }

        let pinned_strip = query.is_empty().then(|| self.render_start_menu_pinned(cx));
        let battery = self.telemetry.get(&serial).and_then(|t| Some((t.battery_level?, t.is_charging == Some(true))));
        let dev_name = if serial.is_empty() { "No device".into() } else { self.device_label(&serial) };
        let bottom_offset = if self.shell.taskbar_pos == "floating" { 68.0 } else { 58.0 };

        div()
            .id("start-backdrop")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.start_menu_open = false;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("start-menu")
                    .absolute()
                    .left(px(16.0))
                    .bottom(px(bottom_offset))
                    .w(px(720.0))
                    .max_h(px(560.0))
                    .bg(alpha(p.surface2, 0.96))
                    .border_1()
                    .border_color(p.border)
                    .rounded(px(18.0))
                    .shadow_2xl()
                    .overflow_hidden()
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        v_flex()
                            .gap_2p5()
                            .p_3()
                            .flex_1()
                            .min_h_0()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(section_heading(&p, IconName::LayoutGrid, "Apps"))
                                    .child(chip(p.text_dim, total.to_string()))
                                    .child(
                                        div().flex_1().child(
                                            Input::new(&self.inputs.app_search)
                                                .small()
                                                .prefix(Icon::new(IconName::Search).xsmall())
                                                .cleanable(true),
                                        ),
                                    )
                                    .child(
                                        Button::new("start-system")
                                            .xsmall()
                                            .ghost()
                                            .toggled(self.start_show_system)
                                            .label("System")
                                            .tooltip("Show system apps")
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.start_show_system = !this.start_show_system;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("start-refresh")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::RefreshCw)
                                            .loading(loading)
                                            .tooltip("Refresh apps")
                                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                                if let Some(serial) = this.selected.clone() {
                                                    this.device_apps.remove(&serial);
                                                    this.load_apps(&serial, true, window, cx);
                                                }
                                            })),
                                    )
                                    .child(Button::new("start-close").xsmall().ghost().icon(IconName::X).on_click(
                                        cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.start_menu_open = false;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            .children(pinned_strip)
                            .child(
                                div()
                                    .id("start-scroll")
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .when(total == 0 && !loading, |el| el.child(hint(&p, "No matching apps found.")))
                                    .child(grid),
                            )
                            .when(loading, |el| el.child(hint(&p, "Reading installed apps…"))),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .border_t_1()
                            .border_color(p.border)
                            .bg(alpha(p.surface, 0.85))
                            .child(Icon::new(IconName::Smartphone).xsmall().text_color(p.accent))
                            .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).child(dev_name))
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
                            .child(div().flex_1())
                            .child(
                                Button::new("start-new-folder")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::FolderPlus)
                                    .label("New folder")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.start_menu_open = false;
                                        this.open_modal(Modal::NewFolder, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("start-settings")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Settings)
                                    .label("Settings")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.start_menu_open = false;
                                        this.switch_tab(Tab::Settings, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("start-mode")
                                    .xsmall()
                                    .primary()
                                    .icon(if self.desk.on { IconName::LogOut } else { IconName::Maximize2 })
                                    .label(if self.desk.on { "Exit desktop" } else { "Desktop mode" })
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.start_menu_open = false;
                                        this.set_desktop_mode(!this.desk.on, window, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn render_start_menu_pinned(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let mut row = h_flex().gap_2().overflow_hidden();
        row = row
            .child(
                Button::new("start-quick-phone")
                    .xsmall()
                    .outline()
                    .icon(IconName::Smartphone)
                    .label("Phone screen")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_menu_open = false;
                        if this.desk.on {
                            this.open_screen_in_pane(window, cx);
                        } else {
                            this.open_screen_in_app(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("start-quick-dex")
                    .xsmall()
                    .outline()
                    .icon(IconName::MonitorSmartphone)
                    .label("Phone desktop")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_menu_open = false;
                        this.launch_phone_desktop(window, cx);
                    })),
            );
        for pkg in self.shell.pinned_packages.iter().take(6) {
            let label = self
                .shell
                .grid_items
                .iter()
                .find(|i| i.package_name.as_deref() == Some(pkg.as_str()))
                .map(|i| i.label.clone())
                .unwrap_or_else(|| droidiord_core::apps::humanize_package_label(pkg));
            let open_pkg = pkg.clone();
            let open_label = label.clone();
            row = row.child(
                h_flex()
                    .id(gpui_kit::ElementId::Name(format!("start-fav-{pkg}").into()))
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(alpha(gpui_kit::white(), 0.06))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.14)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let ff = this.shell.default_form_factor.clone();
                        this.launch_app_window(open_pkg.clone(), open_label.clone(), &ff, None, window, cx);
                    }))
                    .child(self.badge(pkg, &label, 18.0))
                    .child(div().text_xs().max_w(px(76.0)).truncate().child(label)),
            );
        }
        v_flex()
            .gap_1()
            .pb_2()
            .border_b_1()
            .border_color(alpha(p.border, 0.7))
            .child(div().text_size(px(10.0)).font_weight(FontWeight::BOLD).text_color(p.text_dim).child("QUICK LAUNCH"))
            .child(row)
            .into_any_element()
    }

    fn render_desk_control_center(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
        let now_playing = self.render_now_playing(&serial, cx);
        let quick_settings = self.render_quick_settings(&serial, cx);
        let notifications = self.render_notifications(&serial, cx);
        let key = |id: &'static str, icon: IconName, tip: &'static str, code: u32| {
            let serial = serial.clone();
            Button::new(id).xsmall().icon(icon).tooltip(tip).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.send_key(serial.clone(), code, window, cx)),
            )
        };
        let bottom_offset = if self.shell.taskbar_pos == "floating" { 68.0 } else { 58.0 };

        div()
            .id("drawer-backdrop")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.desk_drawer_open = false;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("desk-control-center")
                    .absolute()
                    .right(px(14.0))
                    .bottom(px(bottom_offset))
                    .w(px(340.0))
                    .max_h(px(620.0))
                    .gap_3()
                    .p_3()
                    .rounded(px(18.0))
                    .bg(alpha(p.surface2, 0.96))
                    .border_1()
                    .border_color(p.border)
                    .shadow_2xl()
                    .occlude()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(section_heading(&p, IconName::Bell, "Control Center"))
                            .child(Button::new("drawer-close").xsmall().ghost().icon(IconName::X).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.desk_drawer_open = false;
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        v_flex()
                            .id("drawer-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .gap_2p5()
                            .when_some(quick_settings, |el, q| el.child(card(&p).child(q)))
                            .when(self.shell.widgets.media, |el| {
                                el.child(
                                    card(&p)
                                        .child(section_heading(&p, IconName::Music, "Media & keys"))
                                        .children(now_playing)
                                        .child(
                                            h_flex()
                                                .gap_1()
                                                .child(key(
                                                    "dc-prev",
                                                    IconName::SkipBack,
                                                    "Previous",
                                                    keycode::MEDIA_PREVIOUS,
                                                ))
                                                .child(key(
                                                    "dc-play",
                                                    IconName::Play,
                                                    "Play / Pause",
                                                    keycode::MEDIA_PLAY_PAUSE,
                                                ))
                                                .child(key(
                                                    "dc-next",
                                                    IconName::SkipForward,
                                                    "Next",
                                                    keycode::MEDIA_NEXT,
                                                ))
                                                .child(div().flex_1())
                                                .child(key(
                                                    "dc-vdown",
                                                    IconName::Volume1,
                                                    "Volume down",
                                                    keycode::VOLUME_DOWN,
                                                ))
                                                .child(key("dc-mute", IconName::VolumeX, "Mute", keycode::VOLUME_MUTE))
                                                .child(key(
                                                    "dc-vup",
                                                    IconName::Volume2,
                                                    "Volume up",
                                                    keycode::VOLUME_UP,
                                                ))
                                                .child(key("dc-power", IconName::Power, "Power", keycode::POWER)),
                                        ),
                                )
                            })
                            .child(card(&p).child(notifications)),
                    ),
            )
    }

    fn render_taskbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
        let floating = self.shell.taskbar_pos == "floating";
        let mut items: Vec<String> = self.shell.pinned_packages.clone();
        let in_pane = |pkg: &str| {
            self.desk.on && self.desk.panes.iter().any(|p| p.serial == serial && p.package.as_deref() == Some(pkg))
        };
        items.retain(|pkg| !in_pane(pkg));
        for w in self.dex_windows.iter().filter(|w| w.serial == serial) {
            if !items.contains(&w.package) {
                items.push(w.package.clone());
            }
        }
        for w in self.app_windows.iter().filter(|w| w.serial == serial) {
            if let Some(pkg) = w.package.as_ref()
                && !in_pane(pkg)
                && !items.contains(pkg)
            {
                items.push(pkg.clone());
            }
        }
        if !self.desk.on {
            for pane in self.desk.panes.iter().filter(|p| p.serial == serial) {
                if let Some(pkg) = pane.package.as_ref()
                    && !items.contains(pkg)
                {
                    items.push(pkg.clone());
                }
            }
        }
        let label_of = |pkg: &str| -> String {
            self.shell
                .grid_items
                .iter()
                .find(|i| i.package_name.as_deref() == Some(pkg))
                .map(|i| i.label.clone())
                .or_else(|| {
                    self.dex_windows.iter().find(|w| w.serial == serial && w.package == pkg).map(|w| w.app_name.clone())
                })
                .or_else(|| {
                    self.app_windows
                        .iter()
                        .find(|w| w.serial == serial && w.package.as_deref() == Some(pkg))
                        .map(|w| w.label.clone())
                })
                .or_else(|| {
                    self.desk
                        .panes
                        .iter()
                        .find(|p| p.serial == serial && p.package.as_deref() == Some(pkg))
                        .map(|p| p.label.clone())
                })
                .unwrap_or_else(|| droidiord_core::apps::humanize_package_label(pkg))
        };

        let mut center = h_flex().gap_1().flex_1().min_w_0().overflow_hidden().items_center();
        for pkg in items {
            let label = label_of(&pkg);
            let dex_id = self.dex_windows.iter().find(|w| w.serial == serial && w.package == pkg).map(|w| w.id.clone());
            let ctx_dex_id = dex_id.clone();
            let app_handle = self
                .app_windows
                .iter()
                .find(|w| w.serial == serial && w.package.as_deref() == Some(pkg.as_str()))
                .map(|w| w.handle);
            let pane_id = (!self.desk.on)
                .then(|| {
                    self.desk
                        .panes
                        .iter()
                        .find(|p| p.serial == serial && p.package.as_deref() == Some(pkg.as_str()))
                        .map(|p| p.id)
                })
                .flatten();
            let running = dex_id.is_some() || app_handle.is_some() || pane_id.is_some();
            let pinned = self.shell.is_pinned(&pkg);
            let click_pkg = pkg.clone();
            let click_label = label.clone();
            let ctx_pkg = pkg.clone();
            let ctx_label = label.clone();
            let weak_ctx = cx.entity().downgrade();
            center =
                center.child(
                    v_flex()
                        .id(gpui_kit::ElementId::Name(format!("task-{pkg}").into()))
                        .items_center()
                        .gap(px(2.0))
                        .px_2()
                        .py(px(3.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .when(running, |el| el.bg(alpha(theme::sky(), 0.16)))
                        .hover(|s| s.bg(alpha(gpui_kit::white(), 0.12)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            if let Some(id) = dex_id.clone() {
                                let core = this.core.clone();
                                this.run(window, cx, async move { dex::focus(&core, &id) }, |_, _, _, _| {});
                            } else if let Some(handle) = app_handle {
                                let _ = handle.update(cx, |_, window, _| window.activate_window());
                            } else if let Some(id) = pane_id {
                                this.set_desktop_mode(true, window, cx);
                                this.raise_pane(id, window, cx);
                            } else {
                                let ff = this.shell.default_form_factor.clone();
                                this.launch_app_window(click_pkg.clone(), click_label.clone(), &ff, None, window, cx);
                            }
                        }))
                        .context_menu(move |menu, _, _| {
                            let w_open = weak_ctx.clone();
                            let w_pin = weak_ctx.clone();
                            let p_open = ctx_pkg.clone();
                            let l_open = ctx_label.clone();
                            let p_pin = ctx_pkg.clone();
                            let menu_dex_id = ctx_dex_id.clone();
                            menu.min_w(px(176.0))
                                .item(
                                    PopupMenuItem::new(if running { "Focus window" } else { "Open" })
                                        .icon(IconName::AppWindow)
                                        .on_click(move |_, window, cx| {
                                            let ctx_dex_id = menu_dex_id.clone();
                                            let _ = w_open.update(cx, |app, cx| {
                                                if let Some(id) = ctx_dex_id.clone() {
                                                    let core = app.core.clone();
                                                    app.run(
                                                        window,
                                                        cx,
                                                        async move { dex::focus(&core, &id) },
                                                        |_, _, _, _| {},
                                                    );
                                                } else if let Some(handle) = app_handle {
                                                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                                                } else if let Some(id) = pane_id {
                                                    app.set_desktop_mode(true, window, cx);
                                                    app.raise_pane(id, window, cx);
                                                } else {
                                                    let ff = app.shell.default_form_factor.clone();
                                                    app.launch_app_window(
                                                        p_open.clone(),
                                                        l_open.clone(),
                                                        &ff,
                                                        None,
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            });
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new(if pinned { "Unpin from taskbar" } else { "Pin to taskbar" })
                                        .icon(if pinned { IconName::PinOff } else { IconName::Pin })
                                        .on_click(move |_, _, cx| {
                                            let _ = w_pin.update(cx, |app, cx| {
                                                app.shell.toggle_pin(&p_pin);
                                                app.save_shell();
                                                cx.notify();
                                            });
                                        }),
                                )
                        })
                        .child(h_flex().gap_1p5().items_center().child(self.badge(&pkg, &label, 20.0)).child(
                            div().text_xs().text_color(gpui_kit::white()).max_w(px(110.0)).truncate().child(label),
                        ))
                        .child(div().h(px(2.5)).w(px(if running { 16.0 } else { 0.0 })).rounded(px(2.0)).bg(p.accent)),
                );
        }

        let nav = |id: &'static str, icon: IconName, tip: &'static str, code: u32| {
            let serial = serial.clone();
            Button::new(id).xsmall().ghost().icon(icon).tooltip(tip).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.send_key(serial.clone(), code, window, cx)),
            )
        };
        let battery = self.telemetry.get(&serial).and_then(|t| Some((t.battery_level?, t.is_charging == Some(true))));
        let unread = self.phone_feed.get(&serial).map(|f| f.notifications.len()).unwrap_or(0);
        let now = chrono::Local::now();
        let weak_arrange = cx.entity().downgrade();

        h_flex()
            .flex_none()
            .h(px(48.0))
            .gap_1p5()
            .px_3()
            .items_center()
            .bg(alpha(gpui_kit::black(), 0.62))
            .when(floating, |el| {
                el.mx_4().mb_2().rounded(px(14.0)).border_1().border_color(alpha(gpui_kit::white(), 0.16)).shadow_2xl()
            })
            .when(!floating, |el| el.border_t_1().border_color(alpha(gpui_kit::white(), 0.12)))
            .child(
                Button::new("task-start")
                    .small()
                    .toggled(self.start_menu_open)
                    .icon(IconName::LayoutGrid)
                    .label("Apps")
                    .tooltip("Open app launcher")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.start_menu_open {
                            this.start_menu_open = false;
                            cx.notify();
                        } else {
                            this.open_start_menu(window, cx);
                        }
                    })),
            )
            .child(div().w(px(1.0)).h(px(20.0)).mx_0p5().bg(alpha(gpui_kit::white(), 0.14)))
            .child(nav("task-back", IconName::ArrowLeft, "Back", keycode::BACK))
            .child(nav("task-home", IconName::House, "Home", keycode::HOME))
            .child(nav("task-recents", IconName::SquareStack, "Recent apps", keycode::APP_SWITCH))
            .children(self.desk.on.then(|| {
                Button::new("task-phone")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Smartphone)
                    .label("Phone")
                    .tooltip("The phone's own screen in a window")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_screen_in_pane(window, cx)))
            }))
            .children(if self.desk.on { self.render_pane_tasks(cx) } else { Vec::new() })
            .child(center)
            .children(self.desk.on.then(|| {
                Button::new("task-arrange")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Columns2)
                    .tooltip("Arrange windows")
                    .dropdown_menu(move |menu, _, _| fill_arrange_menu(menu, weak_arrange.clone()))
            }))
            .children(self.desk.on.then(|| {
                Button::new("task-drawer")
                    .xsmall()
                    .ghost()
                    .toggled(self.desk_drawer_open)
                    .icon(IconName::Bell)
                    .when(unread > 0, |b| b.label(unread.to_string()))
                    .tooltip("Notifications & quick settings")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.start_menu_open = false;
                        this.open_folder = None;
                        this.desk_drawer_open = !this.desk_drawer_open;
                        cx.notify();
                    }))
            }))
            .when_some(battery, |el, (level, charging)| {
                let color = if level > 20 { theme::emerald() } else { theme::rose() };
                el.child(
                    h_flex()
                        .gap_1()
                        .px_1p5()
                        .py(px(2.0))
                        .rounded(px(999.0))
                        .bg(alpha(color, 0.14))
                        .text_xs()
                        .text_color(color)
                        .child(Icon::new(battery_icon(level, charging)).xsmall())
                        .child(format!("{level}%")),
                )
            })
            .child(
                v_flex()
                    .items_end()
                    .px_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui_kit::white())
                            .child(now.format("%H:%M").to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(alpha(gpui_kit::white(), 0.65))
                            .child(now.format("%b %d").to_string()),
                    ),
            )
            .children(self.desk.on.then(|| {
                Button::new("task-exit-desktop")
                    .xsmall()
                    .ghost()
                    .icon(IconName::LogOut)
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
                    .items_center()
                    .child(status_dot(theme::emerald(), 6.0))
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
                            .icon(IconName::AppWindow)
                            .tooltip("Show window")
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
                            .icon(IconName::WindowMinimize)
                            .tooltip("Minimize")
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
                            .icon(IconName::WindowClose)
                            .tooltip("Close")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(win) = this.dex_windows.iter().find(|w| w.id == close_id).cloned()
                                    && let Some(list) = this.dex_launches.get_mut(&win.serial)
                                {
                                    list.retain(|p| p.package != win.package);
                                }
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
                    .items_center()
                    .child(status_dot(if live { theme::emerald() } else { theme::amber() }, 6.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().font_weight(FontWeight::BOLD).truncate().child(w.label.clone()))
                            .child(hint(&p, format!("{what} · {state}"))),
                    )
                    .child(
                        Button::new(("bw-focus", i))
                            .xsmall()
                            .ghost()
                            .icon(IconName::AppWindow)
                            .tooltip("Show window")
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                let _ = handle.update(cx, |_, window, _| window.activate_window());
                            })),
                    )
                    .child(
                        Button::new(("bw-close", i))
                            .xsmall()
                            .ghost()
                            .icon(IconName::WindowClose)
                            .tooltip("Close")
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                let _ = handle.update(cx, |_, window, _| window.remove_window());
                            })),
                    ),
            );
        }
        let desk_panes: Vec<_> = if self.desk.on {
            Vec::new()
        } else {
            self.desk
                .panes
                .iter()
                .filter(|pane| pane.serial == serial)
                .map(|pane| (pane.id, pane.label.clone(), pane.package.clone(), pane.live))
                .collect()
        };
        for (pane_id, pane_label, pane_pkg, live) in &desk_panes {
            let pane_id = *pane_id;
            let what = pane_pkg.clone().unwrap_or_else(|| "Phone screen".into());
            let state = if *live { "desktop mode" } else { "desktop mode · disconnected" };
            list = list.child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(status_dot(if *live { theme::emerald() } else { theme::amber() }, 6.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().font_weight(FontWeight::BOLD).truncate().child(pane_label.clone()))
                            .child(hint(&p, format!("{what} · {state}"))),
                    )
                    .child(
                        Button::new(("dp-focus", pane_id))
                            .xsmall()
                            .ghost()
                            .icon(IconName::AppWindow)
                            .tooltip("Show in desktop mode")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.set_desktop_mode(true, window, cx);
                                this.raise_pane(pane_id, window, cx);
                            })),
                    )
                    .child(
                        Button::new(("dp-close", pane_id))
                            .xsmall()
                            .ghost()
                            .icon(IconName::WindowClose)
                            .tooltip("Close")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.close_pane(pane_id, window, cx);
                            })),
                    ),
            );
        }
        let open_count = windows.len() + builtin.len() + desk_panes.len();

        let layout = |id: &'static str, icon: IconName, label: &'static str, value: &'static str| {
            Button::new(id)
                .xsmall()
                .icon(icon)
                .label(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.arrange(value, window, cx)))
        };
        let key = |id: &'static str, icon: IconName, tip: &'static str, code: u32| {
            let serial = serial.clone();
            Button::new(id).xsmall().icon(icon).tooltip(tip).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.send_key(serial.clone(), code, window, cx)),
            )
        };
        let shot_serial = serial.clone();
        let send_serial = serial.clone();

        div()
            .id("dex-side")
            .flex_none()
            .w(px(296.0))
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
                    .child(
                        h_flex()
                            .justify_between()
                            .child(section_heading(&p, IconName::AppWindow, format!("App windows ({open_count})")))
                            .when(open_count > 0, |el| {
                                el.child(Button::new("w-close-all").xsmall().ghost().label("Close all").on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let serial = this.selected.clone();
                                        if let Some(s) = &serial {
                                            this.dex_launches.remove(s);
                                            this.reconnect.cancel_dex(s);
                                        }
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
                                        if !this.desk.on {
                                            let pane_ids: Vec<u64> = this
                                                .desk
                                                .panes
                                                .iter()
                                                .filter(|p| Some(&p.serial) == serial.as_ref())
                                                .map(|p| p.id)
                                                .collect();
                                            for pane_id in pane_ids {
                                                this.close_pane(pane_id, window, cx);
                                            }
                                        }
                                        cx.notify();
                                    }),
                                ))
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(layout("lay-grid", IconName::LayoutGrid, "Grid", "grid"))
                            .child(layout("lay-split", IconName::Columns2, "Split", "side-by-side"))
                            .child(layout("lay-cascade", IconName::Layers, "Cascade", "cascade"))
                            .child(layout("lay-hide", IconName::Minimize2, "Hide", "minimize-all")),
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
                    card(&p).child(section_heading(&p, IconName::Music, "Media & keys")).children(now_playing).child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(key("k-prev", IconName::SkipBack, "Previous track", keycode::MEDIA_PREVIOUS))
                            .child(key("k-play", IconName::Play, "Play / pause", keycode::MEDIA_PLAY_PAUSE))
                            .child(key("k-next", IconName::SkipForward, "Next track", keycode::MEDIA_NEXT))
                            .child(div().flex_1())
                            .child(key("k-vdown", IconName::Volume1, "Volume down", keycode::VOLUME_DOWN))
                            .child(key("k-mute", IconName::VolumeX, "Mute", keycode::VOLUME_MUTE))
                            .child(key("k-vup", IconName::Volume2, "Volume up", keycode::VOLUME_UP))
                            .child(key("k-power", IconName::Power, "Power", keycode::POWER)),
                    ),
                )
            })
            .children(quick_settings.map(|q| card(&p).child(q)))
            .child(card(&p).child(notifications))
            .when(self.shell.widgets.quick_actions, |el| {
                el.child(
                    card(&p).child(section_heading(&p, IconName::Zap, "Quick actions")).child(
                        h_flex()
                            .gap_1()
                            .flex_wrap()
                            .child(widgets::action("qa-shot", "Screenshot").icon(IconName::Camera).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.screenshot(shot_serial.clone(), window, cx)
                                }),
                            ))
                            .child(widgets::action("qa-send", "Push / APK…").icon(IconName::Upload).on_click(
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.pick_and_send_files(vec![send_serial.clone()], window, cx)
                                }),
                            ))
                            .child(widgets::action("qa-clip", "Phone → PC").icon(IconName::Clipboard).on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| this.pull_clipboard(window, cx)),
                            )),
                    ),
                )
            })
            .child(
                card(&p)
                    .child(section_heading(&p, IconName::SlidersHorizontal, "Layout"))
                    .child(widgets::row(
                        &p,
                        "Desktop icons",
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
                        "Taskbar style",
                        select(
                            "dex-taskbar-pos",
                            vec![("Docked".into(), "bottom".into()), ("Floating".into(), "floating".into())],
                            &self.shell.taskbar_pos,
                            picker(cx, |app, v, window, cx| {
                                app.shell.taskbar_pos = v;
                                app.save_shell();
                                app.fit_panes(window, cx);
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
                    ))
                    .child(
                        Switch::new("dex-widget-media")
                            .label("Show media widget")
                            .checked(self.shell.widgets.media)
                            .on_change(cx.listener(|this, v: &bool, _, cx| {
                                this.shell.widgets.media = *v;
                                this.save_shell();
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("dex-widget-qa")
                            .label("Show quick actions")
                            .checked(self.shell.widgets.quick_actions)
                            .on_change(cx.listener(|this, v: &bool, _, cx| {
                                this.shell.widgets.quick_actions = *v;
                                this.save_shell();
                                cx.notify();
                            })),
                    ),
            )
    }
}
