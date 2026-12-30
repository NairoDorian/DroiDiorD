//! Device wall: every connected device at once: previews, tiled mirrors,
//! broadcast keys, batch install/push/screenshot, and a shell on all.

use super::widgets::{
    battery_icon, card, chip, empty_with_icon, hint, picker, section_heading, select_with_icon, status_dot,
};
use crate::app::DroidApp;
use crate::theme::{self, alpha};
use droidiord_core::device::keycode;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Bounds, ClickEvent, Context, FontWeight, Image, ImageFormat, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, StatefulInteractiveElement as _, Styled, Window, canvas, div,
    img, px,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

impl DroidApp {
    pub(crate) fn wall_targets(&self) -> Vec<String> {
        self.devices
            .iter()
            .filter(|d| d.is_online() && self.wall_selection.contains(&d.serial))
            .map(|d| d.serial.clone())
            .collect()
    }

    pub fn refresh_preview(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.wall_preview_inflight.insert(serial.clone()) {
            return;
        }
        let key = serial.clone();
        self.run(
            window,
            cx,
            async move { droidiord_core::device::capture_png(&serial).await },
            move |app, result, window, cx| {
                app.wall_preview_inflight.remove(&key);
                match result {
                    Ok(png) => {
                        let new = Arc::new(Image::from_bytes(ImageFormat::Png, png));
                        // GPUI caches each decoded image by content: release the one replaced.
                        if let Some(old) = app.previews.insert(key, new) {
                            gpui_kit::ImageSource::from(old).remove_asset(cx);
                        }
                    }
                    Err(e) => {
                        let label = app.device_label(&key);
                        app.warn(window, cx, format!("Preview failed for {label}: {e}"));
                    }
                }
            },
        );
    }

    fn wall_broadcast_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()).filter(|t| !t.is_empty()) else {
            self.warn(window, cx, "This computer's clipboard has no text.");
            return;
        };
        let targets = self.wall_targets();
        let total = targets.len();
        if total == 0 {
            return;
        }
        self.run(
            window,
            cx,
            async move {
                let mut set = tokio::task::JoinSet::new();
                for serial in targets {
                    let body = text.clone();
                    set.spawn(async move {
                        match droidiord_core::companion::set_clipboard(&serial, &body).await {
                            Ok(()) => true,
                            Err(_) => droidiord_core::device::set_clipboard(&serial, &body).await.is_ok(),
                        }
                    });
                }
                let mut ok = 0usize;
                while let Some(res) = set.join_next().await {
                    if matches!(res, Ok(true)) {
                        ok += 1;
                    }
                }
                ok
            },
            move |app, ok, window, cx| {
                app.info(window, cx, format!("Clipboard pushed to {ok}/{total} device(s)."));
            },
        );
    }

    fn wall_replay_macro(&mut self, macro_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.macros.iter().find(|m| m.id == macro_id).cloned() else { return };
        let targets = self.wall_targets();
        let total = targets.len();
        if total == 0 {
            return;
        }
        let name = m.name.clone();
        self.info(window, cx, format!("Replaying '{name}' on {total} device(s)…"));
        self.run(
            window,
            cx,
            async move {
                let mut set = tokio::task::JoinSet::new();
                for serial in targets {
                    let mac = m.clone();
                    set.spawn(async move {
                        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                        droidiord_core::macros::replay_over_adb(&serial, &mac, 1.0, cancel).await.is_ok()
                    });
                }
                let mut ok = 0usize;
                while let Some(res) = set.join_next().await {
                    if matches!(res, Ok(true)) {
                        ok += 1;
                    }
                }
                ok
            },
            move |app, ok, window, cx| {
                app.success(window, cx, format!("Macro '{name}' finished on {ok}/{total} device(s)."));
            },
        );
    }

    fn wall_tile_and_mirror(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets: Vec<String> = self.wall_targets().into_iter().filter(|s| !self.running.contains(s)).collect();
        if targets.is_empty() {
            self.info(window, cx, "All selected devices are already mirroring.");
            return;
        }
        let columns = if targets.len() <= 4 { 2 } else { 3 };
        for (i, serial) in targets.iter().enumerate() {
            let mut config = self.launch_config_for(serial);
            let (col, row) = ((i % columns) as i32, (i / columns) as i32);
            config.window.x = Some(40 + col * 496);
            config.window.y = Some(40 + row * 876);
            config.window.width = Some(480);
            config.window.height = Some(860);
            config.window.title = Some(format!("{} wall · {}", brand::NAME, self.device_label(serial)));
            if config.video.hwdec.as_deref().is_none_or(str::is_empty) {
                config.video.hwdec = Some("auto".into());
            }
            self.start_mirror_with(config, window, cx);
        }
        self.info(window, cx, format!("Started {} tiled mirror(s)", targets.len()));
    }

    fn wall_broadcast_key(&mut self, name: &'static str, code: u32, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.wall_targets();
        let count = targets.len();
        self.run(
            window,
            cx,
            async move {
                let mut set = tokio::task::JoinSet::new();
                for serial in targets {
                    set.spawn(async move { droidiord_core::device::send_keyevent(&serial, code).await });
                }
                while set.join_next().await.is_some() {}
            },
            move |app, (), window, cx| app.info(window, cx, format!("Sent {name} to {count} device(s)")),
        );
    }

    fn wall_broadcast_tap(&mut self, nx: f32, ny: f32, window: &mut Window, cx: &mut Context<Self>) {
        let targets: Vec<(String, Option<(u32, u32)>)> = self
            .wall_targets()
            .into_iter()
            .map(|serial| {
                let res = self
                    .telemetry
                    .get(&serial)
                    .and_then(|t| t.screen_resolution.as_deref())
                    .and_then(droidiord_core::device::parse_resolution);
                (serial, res)
            })
            .collect();
        let count = targets.len();
        if count == 0 {
            return;
        }
        self.run(
            window,
            cx,
            async move {
                let mut set = tokio::task::JoinSet::new();
                for (serial, res) in targets {
                    set.spawn(async move { droidiord_core::device::send_tap_normalized(&serial, nx, ny, res).await });
                }
                let mut ok = 0usize;
                while let Some(res) = set.join_next().await {
                    if matches!(res, Ok(Ok(()))) {
                        ok += 1;
                    }
                }
                ok
            },
            move |app, ok, window, cx| {
                app.info(
                    window,
                    cx,
                    format!("Sync tap ({:.0}%, {:.0}%) sent to {ok}/{count} device(s)", nx * 100.0, ny * 100.0),
                )
            },
        );
    }

    fn wall_screenshot_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.wall_targets();
        let total = targets.len();
        self.run(
            window,
            cx,
            async move {
                let mut set = tokio::task::JoinSet::new();
                for serial in targets {
                    set.spawn(async move { droidiord_core::device::take_screenshot(&serial).await.is_ok() });
                }
                let mut ok = 0usize;
                while let Some(res) = set.join_next().await {
                    if matches!(res, Ok(true)) {
                        ok += 1;
                    }
                }
                ok
            },
            move |app, ok, window, cx| {
                app.info(window, cx, format!("Saved {ok}/{total} screenshots to Pictures/{}", brand::NAME))
            },
        );
    }

    pub fn wall_run_shell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.input_text(&self.inputs.shell_command, cx);
        if command.is_empty() {
            return;
        }
        let targets = self.wall_targets();
        self.run_busy(
            "shell",
            window,
            cx,
            async move {
                let mut set = tokio::task::JoinSet::new();
                for (idx, serial) in targets.into_iter().enumerate() {
                    let cmd = command.clone();
                    set.spawn(async move {
                        let result = droidiord_core::device::run_shell(&serial, &cmd).await.map_err(|e| e.to_string());
                        (idx, serial, result)
                    });
                }
                let mut out = Vec::new();
                while let Some(res) = set.join_next().await {
                    if let Ok(item) = res {
                        out.push(item);
                    }
                }
                out.sort_by_key(|(idx, _, _)| *idx);
                out.into_iter().map(|(_, s, r)| (s, r)).collect()
            },
            |app, results, _, _| app.wall_results = results,
        );
    }

    pub(crate) fn render_wall(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let online: Vec<_> = self.devices.iter().filter(|d| d.is_online()).cloned().collect();
        let toolbar = self.render_wall_toolbar(online.len(), cx);
        let mut cards = div().flex().flex_wrap().gap_3();
        for device in &online {
            cards = cards.child(self.render_wall_card(device, cx));
        }
        let shell = self.render_wall_shell(cx);
        Self::scroll_column("wall-scroll")
            .child(toolbar)
            .when(online.is_empty(), |el| {
                el.child(
                    empty_with_icon(
                        &p,
                        IconName::Grid2x2,
                        "No online devices",
                        "Connect phones over USB or Wi-Fi to see live previews and control them together.",
                    )
                    .child(
                        Button::new("wall-empty-wifi")
                            .small()
                            .primary()
                            .icon(IconName::Wifi)
                            .label("Connect over Wi-Fi")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.sidebar_open = true;
                                this.wireless_open = true;
                                cx.notify();
                            })),
                    ),
                )
            })
            .child(cards)
            .child(shell)
    }

    // Split out of `render_wall`: in debug builds one function holding all of
    // this needed a ~580 KB stack frame.
    fn render_wall_broadcast_row(&self, none: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let key = |id: &'static str, icon: IconName, name: &'static str, code: u32| {
            Button::new(id).xsmall().icon(icon).label(name).disabled(none).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.wall_broadcast_key(name, code, window, cx)),
            )
        };
        h_flex()
            .gap_1()
            .flex_wrap()
            .items_center()
            .child(hint(&p, "Broadcast:"))
            .child(key("b-home", IconName::House, "Home", keycode::HOME))
            .child(key("b-back", IconName::ArrowLeft, "Back", keycode::BACK))
            .child(key("b-recents", IconName::SquareStack, "Recents", keycode::APP_SWITCH))
            .child(key("b-power", IconName::Power, "Power", keycode::POWER))
            .child(key("b-wake", IconName::Sun, "Wake", keycode::WAKEUP))
            .child(key("b-vdown", IconName::Volume1, "Vol −", keycode::VOLUME_DOWN))
            .child(key("b-vup", IconName::Volume2, "Vol +", keycode::VOLUME_UP))
            .child(div().flex_1())
            .child(
                Button::new("wall-sync-tap")
                    .xsmall()
                    .toggled(self.wall_sync_tap)
                    .icon(IconName::Crosshair)
                    .label("Sync tap")
                    .tooltip("Click any preview to broadcast a resolution-normalized tap to all selected devices")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.wall_sync_tap = !this.wall_sync_tap;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("wall-clip")
                    .xsmall()
                    .icon(IconName::Clipboard)
                    .label("Push clipboard")
                    .disabled(none)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.wall_broadcast_clipboard(window, cx)),
                    ),
            )
            .when(!self.macros.is_empty(), |el| {
                let opts: Vec<(String, String)> =
                    self.macros.iter().map(|m| (format!("{} ({})", m.name, m.steps.len()), m.id.clone())).collect();
                let on_pick = picker(cx, |app, id, window, cx| {
                    if !id.is_empty() {
                        app.wall_replay_macro(id, window, cx);
                    }
                });
                el.child(select_with_icon("wall-macro", IconName::Repeat, opts, "", "Replay macro", none, on_pick))
            })
            .child(
                Button::new("wall-shots")
                    .xsmall()
                    .icon(IconName::Camera)
                    .label("Screenshot all")
                    .disabled(none)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.wall_screenshot_all(window, cx))),
            )
            .child(
                Button::new("wall-send").xsmall().icon(IconName::Upload).label("Push to all…").disabled(none).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        let targets = this.wall_targets();
                        this.pick_and_send_files(targets, window, cx);
                    }),
                ),
            )
            .into_any_element()
    }

    fn render_wall_toolbar(&self, online: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let selected = self.wall_targets().len();
        let none = selected == 0;

        card(&p)
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .child(section_heading(&p, IconName::Grid2x2, format!("{selected} of {online} selected")))
                    .child(Button::new("wall-all").xsmall().ghost().label("Select all").on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.wall_user_cleared = false;
                            this.wall_selection =
                                this.devices.iter().filter(|d| d.is_online()).map(|d| d.serial.clone()).collect();
                            cx.notify();
                        },
                    )))
                    .child(Button::new("wall-none").xsmall().ghost().label("Clear").on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.wall_user_cleared = true;
                            this.wall_selection.clear();
                            cx.notify();
                        },
                    )))
                    .child(div().flex_1())
                    .child(
                        Button::new("wall-auto")
                            .xsmall()
                            .toggled(self.wall_auto_refresh)
                            .icon(IconName::Timer)
                            .label("Auto (4s)")
                            .tooltip("Automatically refresh device previews every 4 seconds while on this tab")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.wall_auto_refresh = !this.wall_auto_refresh;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("wall-previews")
                            .small()
                            .icon(IconName::RefreshCw)
                            .label("Refresh previews")
                            .disabled(none)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                for serial in this.wall_targets() {
                                    this.refresh_preview(serial, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("wall-tile")
                            .small()
                            .primary()
                            .icon(IconName::LayoutGrid)
                            .disabled(none)
                            .label(format!("Tile & mirror ({selected})"))
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| this.wall_tile_and_mirror(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("wall-stop")
                            .small()
                            .danger()
                            .icon(IconName::Square)
                            .label("Stop all")
                            .disabled(none)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                for serial in this.wall_targets() {
                                    this.stop_mirror(&serial, window, cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(self.render_wall_broadcast_row(none, cx))
            .into_any_element()
    }

    fn render_wall_card(&self, device: &droidiord_core::adb::Device, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        {
            let serial = device.serial.clone();
            let checked = self.wall_selection.contains(&serial);
            let running = self.running.contains(&serial);
            let battery =
                self.telemetry.get(&serial).and_then(|t| Some((t.battery_level?, t.is_charging == Some(true))));
            let (check_serial, mirror_serial, preview_serial, home_serial, shot_serial) =
                (serial.clone(), serial.clone(), serial.clone(), serial.clone(), serial.clone());
            let preview = match self.previews.get(&serial) {
                Some(image) => img(image.clone()).w_full().h_full().into_any_element(),
                None => div().text_xs().text_color(p.text_dim).child("No preview yet").into_any_element(),
            };
            card(&p)
                .w(px(250.0))
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Checkbox::new(gpui_kit::ElementId::Name(format!("wall-check-{serial}").into()))
                                .checked(checked)
                                .on_change(cx.listener(move |this, v: &bool, _, cx| {
                                    if *v {
                                        this.wall_user_cleared = false;
                                        this.wall_selection.insert(check_serial.clone());
                                    } else {
                                        this.wall_selection.remove(&check_serial);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .when(running, |el| el.child(status_dot(theme::emerald(), 6.0)))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .truncate()
                                                .child(self.device_label(&serial)),
                                        ),
                                )
                                .child(div().text_xs().text_color(p.text_dim).truncate().child(serial.clone())),
                        )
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
                        }),
                )
                .child({
                    let bounds_cell: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
                    let bounds_write = bounds_cell.clone();
                    let sync_tap = self.wall_sync_tap;
                    let has_preview = self.previews.contains_key(&serial);
                    div()
                        .id(gpui_kit::ElementId::Name(format!("wall-preview-{serial}").into()))
                        .relative()
                        .h(px(300.0))
                        .rounded(px(8.0))
                        .bg(alpha(gpui_kit::black(), 0.5))
                        .border_1()
                        .border_color(if sync_tap && has_preview { alpha(p.accent, 0.7) } else { alpha(p.border, 0.0) })
                        .when(sync_tap && has_preview, |el| el.cursor_pointer())
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            canvas(move |bounds, _, _| bounds_write.set(Some(bounds)), |_, (), _, _| {})
                                .absolute()
                                .inset_0(),
                        )
                        .child(preview)
                        .when(sync_tap && has_preview, |el| {
                            let res_opt = self
                                .telemetry
                                .get(&serial)
                                .and_then(|t| t.screen_resolution.as_deref())
                                .and_then(droidiord_core::device::parse_resolution);
                            el.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                    if let Some(bounds) = bounds_cell.get() {
                                        let cw = f32::from(bounds.size.width).max(1.0);
                                        let ch = f32::from(bounds.size.height).max(1.0);
                                        let (ox, oy, iw, ih) = match res_opt {
                                            Some((rw, rh)) if rw > 0 && rh > 0 => {
                                                let (fw, fh) = (rw as f32, rh as f32);
                                                let scale = (cw / fw).min(ch / fh);
                                                let dw = fw * scale;
                                                let dh = fh * scale;
                                                (
                                                    f32::from(bounds.origin.x) + (cw - dw) * 0.5,
                                                    f32::from(bounds.origin.y) + (ch - dh) * 0.5,
                                                    dw,
                                                    dh,
                                                )
                                            }
                                            _ => (f32::from(bounds.origin.x), f32::from(bounds.origin.y), cw, ch),
                                        };
                                        let nx = ((f32::from(e.position.x) - ox) / iw.max(1.0)).clamp(0.0, 1.0);
                                        let ny = ((f32::from(e.position.y) - oy) / ih.max(1.0)).clamp(0.0, 1.0);
                                        this.wall_broadcast_tap(nx, ny, window, cx);
                                    }
                                }),
                            )
                        })
                })
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            Button::new(gpui_kit::ElementId::Name(format!("wall-mirror-{serial}").into()))
                                .xsmall()
                                .map(|b| {
                                    if running {
                                        b.danger().icon(IconName::Square).label("Stop")
                                    } else {
                                        b.primary().icon(IconName::Play).label("Mirror")
                                    }
                                })
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    if this.running.contains(&mirror_serial) {
                                        this.stop_mirror(&mirror_serial, window, cx);
                                    } else {
                                        this.start_mirror(&mirror_serial, window, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(div().flex_1())
                        .child(
                            Button::new(gpui_kit::ElementId::Name(format!("wall-prev-{serial}").into()))
                                .xsmall()
                                .ghost()
                                .icon(IconName::RefreshCw)
                                .tooltip("Refresh preview")
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.refresh_preview(preview_serial.clone(), window, cx)
                                })),
                        )
                        .child(
                            Button::new(gpui_kit::ElementId::Name(format!("wall-home-{serial}").into()))
                                .xsmall()
                                .ghost()
                                .icon(IconName::House)
                                .tooltip("Home")
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.send_key(home_serial.clone(), keycode::HOME, window, cx)
                                })),
                        )
                        .child(
                            Button::new(gpui_kit::ElementId::Name(format!("wall-shot-{serial}").into()))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Camera)
                                .tooltip("Screenshot")
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.screenshot(shot_serial.clone(), window, cx)
                                })),
                        ),
                )
                .into_any_element()
        }
    }

    fn render_wall_shell(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let mono = gpui_kit::component::ActiveTheme::theme(&**cx).mono_font_family.clone();
        let mut results = v_flex().gap_1();
        for (i, (serial, result)) in self.wall_results.iter().enumerate() {
            let (color, text) = match result {
                Ok(out) if out.is_empty() => (theme::emerald(), "(ok, empty output)".to_string()),
                Ok(out) => (theme::emerald(), out.clone()),
                Err(e) => (theme::rose(), e.clone()),
            };
            results = results.child(
                v_flex()
                    .gap_1()
                    .p_2()
                    .rounded(px(8.0))
                    .bg(p.surface2)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().text_xs().font_weight(FontWeight::BOLD).child(self.device_label(serial)))
                            .child(chip(color, if result.is_ok() { "OK" } else { "Error" })),
                    )
                    .child(
                        div()
                            .id(gpui_kit::ElementId::Name(format!("wall-out-{i}").into()))
                            .max_h(px(220.0))
                            .overflow_y_scroll()
                            .text_xs()
                            .font_family(mono.clone())
                            .text_color(p.text_dim)
                            .child(text),
                    ),
            );
        }

        card(&p)
            .child(section_heading(&p, IconName::Terminal, "Shell on all selected"))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().flex_1().child(
                            Input::new(&self.inputs.shell_command)
                                .small()
                                .prefix(Icon::new(IconName::Terminal).xsmall())
                                .cleanable(true),
                        ),
                    )
                    .child(
                        Button::new("wall-shell")
                            .small()
                            .primary()
                            .icon(IconName::Play)
                            .label("Run")
                            .disabled(self.wall_targets().is_empty())
                            .loading(self.is_busy("shell"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.wall_run_shell(window, cx))),
                    ),
            )
            .child(h_flex().gap_1().children(
                ["wm size", "dumpsys battery | grep level", "getprop ro.product.model"].map(|cmd| {
                    Button::new(gpui_kit::ElementId::Name(format!("wall-fill-{cmd}").into()))
                        .xsmall()
                        .ghost()
                        .label(cmd)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let input = this.inputs.shell_command.clone();
                            this.set_input(&input, cmd, window, cx);
                        }))
                }),
            ))
            .child(results)
            .into_any_element()
    }
}
