//! Device wall: every connected device at once: previews, tiled mirrors,
//! broadcast keys, batch install/push/screenshot, and a shell on all.

use super::widgets::{battery_icon, card, chip, empty_with_icon, hint, section_heading, status_dot};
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
    AnyElement, ClickEvent, Context, FontWeight, Image, ImageFormat, InteractiveElement as _, IntoElement,
    ParentElement, StatefulInteractiveElement as _, Styled, Window, div, img, px,
};
use std::sync::Arc;

impl DroidApp {
    fn wall_targets(&self) -> Vec<String> {
        self.devices
            .iter()
            .filter(|d| d.is_online() && self.wall_selection.contains(&d.serial))
            .map(|d| d.serial.clone())
            .collect()
    }

    pub fn refresh_preview(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = serial.clone();
        self.run(
            window,
            cx,
            async move { droidiord_core::device::capture_png(&serial).await },
            move |app, result, window, cx| match result {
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
            },
        );
    }

    fn wall_tile_and_mirror(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets: Vec<String> = self.wall_targets().into_iter().filter(|s| !self.running.contains(s)).collect();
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
                for serial in &targets {
                    let _ = droidiord_core::device::send_keyevent(serial, code).await;
                }
            },
            move |app, (), window, cx| app.info(window, cx, format!("Sent {name} to {count} device(s)")),
        );
    }

    fn wall_screenshot_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.wall_targets();
        let total = targets.len();
        self.run(
            window,
            cx,
            async move {
                let mut ok = 0;
                for serial in &targets {
                    if droidiord_core::device::take_screenshot(serial).await.is_ok() {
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
                let mut results = Vec::new();
                for serial in targets {
                    let result = droidiord_core::device::run_shell(&serial, &command).await.map_err(|e| e.to_string());
                    results.push((serial, result));
                }
                results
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
    fn render_wall_toolbar(&self, online: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let selected = self.wall_targets().len();
        let none = selected == 0;
        let key = |id: &'static str, icon: IconName, name: &'static str, code: u32| {
            Button::new(id).xsmall().icon(icon).label(name).disabled(none).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.wall_broadcast_key(name, code, window, cx)),
            )
        };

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
            .child(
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
                        Button::new("wall-shots")
                            .xsmall()
                            .icon(IconName::Camera)
                            .label("Screenshot all")
                            .disabled(none)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| this.wall_screenshot_all(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("wall-send")
                            .xsmall()
                            .icon(IconName::Upload)
                            .label("Push to all…")
                            .disabled(none)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                let targets = this.wall_targets();
                                this.pick_and_send_files(targets, window, cx);
                            })),
                    ),
            )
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
                .child(
                    div()
                        .h(px(300.0))
                        .rounded(px(8.0))
                        .bg(alpha(gpui_kit::black(), 0.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .child(preview),
                )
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
