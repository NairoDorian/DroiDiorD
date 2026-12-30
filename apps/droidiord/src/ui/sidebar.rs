//! Left column: devices, wireless pairing, device profile, telemetry, clipboard.

use super::widgets::{self, battery_icon, card, chip, hint, picker, section_heading, select, status_dot};
use crate::app::{DroidApp, WirelessTab};
use crate::theme::{self, alpha};
use droidiord_core::presets::DeviceOverrides;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Icon, Side, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Bounds, ClickEvent, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, px, size,
};
use std::sync::Arc;

impl DroidApp {
    pub(crate) fn render_sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        div()
            .id("sidebar")
            .flex_none()
            .w(px(296.0))
            .h_full()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .bg(p.surface)
            .border_r_1()
            .border_color(p.border)
            .child(self.render_devices(cx))
            .when(self.wireless_open, |el| el.child(self.render_wireless(window, cx)))
            .when(self.selected_device().is_some(), |el| {
                el.child(self.render_profile(cx)).child(self.render_telemetry(cx)).child(self.render_clipboard(cx))
            })
    }

    fn render_devices(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let mut list = v_flex().gap_1();
        if self.devices.is_empty() {
            list = list.child(hint(&p, "No devices. Plug in a phone with USB debugging on, or pair over Wi-Fi."));
        }
        for device in &self.devices {
            let serial = device.serial.clone();
            let selected = self.selected.as_deref() == Some(serial.as_str());
            let running = self.running.contains(&serial);
            let ready = device.is_online();
            let mut state = format!("{} · {}", device.serial, device.state);
            if device.state == "unauthorized" {
                state.push_str(": accept the prompt on the phone");
            }
            let select_serial = serial.clone();
            let toggle_serial = serial.clone();
            let ctx_serial = serial.clone();
            let emulator = device.serial.starts_with("emulator-");
            let wireless = device.is_wireless();
            let weak_ctx = cx.entity().downgrade();
            list = list.child(
                h_flex()
                    .id(gpui_kit::ElementId::Name(format!("device-{serial}").into()))
                    .gap_2()
                    .p_2()
                    .pl_2p5()
                    .relative()
                    .overflow_hidden()
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .border_1()
                    .border_color(if selected { alpha(p.accent, 0.7) } else { p.border })
                    .bg(if selected { alpha(p.accent, 0.10) } else { p.surface })
                    .hover(|s| s.bg(if selected { alpha(p.accent, 0.15) } else { p.surface2 }))
                    .when(selected, |el| el.child(div().absolute().left_0().top_0().bottom_0().w(px(3.0)).bg(p.accent)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select_device(Some(select_serial.clone()), window, cx);
                        cx.notify();
                    }))
                    .context_menu(move |menu, _, _| {
                        let w_mirror = weak_ctx.clone();
                        let w_inapp = weak_ctx.clone();
                        let w_desk = weak_ctx.clone();
                        let w_mic = weak_ctx.clone();
                        let w_shot = weak_ctx.clone();
                        let w_send = weak_ctx.clone();
                        let w_copy = weak_ctx.clone();
                        let w_rm = weak_ctx.clone();
                        let (s1, s2, s3, s_mic, s4, s5, s6, s7) = (
                            ctx_serial.clone(),
                            ctx_serial.clone(),
                            ctx_serial.clone(),
                            ctx_serial.clone(),
                            ctx_serial.clone(),
                            ctx_serial.clone(),
                            ctx_serial.clone(),
                            ctx_serial.clone(),
                        );
                        menu.min_w(px(210.0))
                            .check_side(Side::Right)
                            .item(
                                PopupMenuItem::new(if running { "Stop mirroring" } else { "Start mirroring" })
                                    .icon(if running { IconName::Square } else { IconName::Play })
                                    .disabled(!ready && !running)
                                    .on_click(move |_, window, cx| {
                                        let _ = w_mirror.update(cx, |app, cx| {
                                            if app.running.contains(&s1) {
                                                app.stop_mirror(&s1, window, cx);
                                            } else {
                                                app.select_device(Some(s1.clone()), window, cx);
                                                app.start_mirror(&s1, window, cx);
                                            }
                                            cx.notify();
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Mirror in app window")
                                    .icon(IconName::AppWindow)
                                    .disabled(!ready)
                                    .on_click(move |_, window, cx| {
                                        let _ = w_inapp.update(cx, |app, cx| {
                                            app.select_device(Some(s2.clone()), window, cx);
                                            app.open_screen_in_app(window, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Open desktop mode")
                                    .icon(IconName::LayoutDashboard)
                                    .disabled(!ready)
                                    .on_click(move |_, window, cx| {
                                        let _ = w_desk.update(cx, |app, cx| {
                                            app.select_device(Some(s3.clone()), window, cx);
                                            app.set_desktop_mode(true, window, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Use as PC microphone")
                                    .icon(IconName::Mic)
                                    .disabled(!ready)
                                    .on_click(move |_, window, cx| {
                                        let _ = w_mic.update(cx, |app, cx| {
                                            app.select_device(Some(s_mic.clone()), window, cx);
                                            app.switch_tab(crate::app::Tab::Audio, window, cx);
                                            app.start_mic_stream(window, cx);
                                        });
                                    }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new("Take screenshot").icon(IconName::Camera).disabled(!ready).on_click(
                                    move |_, window, cx| {
                                        let _ = w_shot.update(cx, |app, cx| app.screenshot(s4.clone(), window, cx));
                                    },
                                ),
                            )
                            .item(PopupMenuItem::new("Send files…").icon(IconName::Upload).disabled(!ready).on_click(
                                move |_, window, cx| {
                                    let _ = w_send
                                        .update(cx, |app, cx| app.pick_and_send_files(vec![s5.clone()], window, cx));
                                },
                            ))
                            .item(PopupMenuItem::new("Copy serial").icon(IconName::Copy).on_click(
                                move |_, window, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(s6.clone()));
                                    let _ = w_copy.update(cx, |app, cx| app.success(window, cx, "Serial copied."));
                                },
                            ))
                            .when(emulator || wireless, |m| {
                                m.separator().item(
                                    PopupMenuItem::new(if emulator { "Shut down emulator" } else { "Disconnect" })
                                        .icon(if emulator { IconName::Power } else { IconName::Unplug })
                                        .danger()
                                        .on_click(move |_, window, cx| {
                                            let address = s7.clone();
                                            let _ = w_rm.update(cx, |app, cx| {
                                                if emulator {
                                                    app.shut_down_emulator(address, window, cx);
                                                } else {
                                                    app.run(
                                                        window,
                                                        cx,
                                                        async move { droidiord_core::adb::disconnect(&address).await },
                                                        |app, result, window, cx| match result {
                                                            Ok(_) => app.refresh_devices(window, cx),
                                                            Err(e) => {
                                                                app.error(window, cx, format!("Disconnect failed: {e}"))
                                                            }
                                                        },
                                                    );
                                                }
                                            });
                                        }),
                                )
                            })
                    })
                    .child(match (device.is_on_this_pc(), device.is_wireless()) {
                        (true, _) => chip(theme::purple(), "PC"),
                        (false, true) => chip(theme::emerald(), "Wi-Fi"),
                        (false, false) => chip(theme::sky(), "USB"),
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap_1p5()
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
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(if ready { p.text_dim } else { theme::amber() })
                                    .child(state),
                            ),
                    )
                    .children(Self::device_close_button(device, cx))
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("mirror-{serial}").into()))
                            .xsmall()
                            .map(|b| {
                                if running {
                                    b.danger().icon(IconName::Square).tooltip("Stop mirroring")
                                } else {
                                    b.primary().icon(IconName::Play).tooltip("Start mirroring")
                                }
                            })
                            .disabled(!ready && !running)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                let serial = toggle_serial.clone();
                                if this.running.contains(&serial) {
                                    this.stop_mirror(&serial, window, cx);
                                } else {
                                    this.select_device(Some(serial.clone()), window, cx);
                                    this.start_mirror(&serial, window, cx);
                                }
                                cx.notify();
                            })),
                    ),
            );
        }

        card(&p)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(section_heading(&p, IconName::Smartphone, format!("Devices ({})", self.devices.len())))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("wireless-toggle")
                                    .xsmall()
                                    .ghost()
                                    .toggled(self.wireless_open)
                                    .icon(IconName::Wifi)
                                    .label("Wi-Fi")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        if this.wireless_open {
                                            this.cancel_qr();
                                        }
                                        this.wireless_open = !this.wireless_open;
                                        this.wireless_error = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("devices-refresh")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::RefreshCw)
                                    .tooltip("Refresh devices")
                                    .loading(self.is_busy("devices"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.refresh_devices(window, cx);
                                        this.find_local_targets(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(list)
            .child(self.render_local_targets(cx))
    }

    /// ✕ on a device row: disconnect a Wi-Fi or loopback device, or shut an SDK emulator down.
    fn device_close_button(device: &droidiord_core::adb::Device, cx: &mut Context<Self>) -> Option<AnyElement> {
        let serial = device.serial.clone();
        let emulator = serial.starts_with("emulator-");
        if !emulator && !device.is_wireless() {
            return None;
        }
        Some(
            Button::new(gpui_kit::ElementId::Name(format!("close-{serial}").into()))
                .xsmall()
                .ghost()
                .icon(if emulator { IconName::Power } else { IconName::X })
                .tooltip(if emulator { "Shut down this emulator" } else { "Disconnect" })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let address = serial.clone();
                    if emulator {
                        return this.shut_down_emulator(address, window, cx);
                    }
                    this.run(
                        window,
                        cx,
                        async move { droidiord_core::adb::disconnect(&address).await },
                        |app, result, window, cx| match result {
                            Ok(_) => app.refresh_devices(window, cx),
                            Err(e) => app.error(window, cx, format!("Disconnect failed: {e}")),
                        },
                    );
                }))
                .into_any_element(),
        )
    }

    /// Emulators, WSA and stopped AVDs found on this PC that adb does not list yet.
    fn render_local_targets(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let offered: Vec<_> = self
            .this_pc
            .targets
            .iter()
            .filter(|t| !droidiord_core::discovery::listed_locally(t.port, &self.devices))
            .collect();
        let wsa_off = self.this_pc.wsa_next
            && !offered.iter().any(|t| t.port == 58526)
            && !droidiord_core::discovery::listed_locally(58526, &self.devices);
        let mut list = v_flex().gap_1();
        if !offered.is_empty() || !self.this_pc.avds.is_empty() {
            list = list.child(hint(&p, "On this PC"));
        }
        for target in offered {
            let port = target.port;
            list = list.child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().truncate().child(target.name.clone()))
                            .child(hint(&p, format!("127.0.0.1:{port}"))),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("connect-local-{port}").into()))
                            .xsmall()
                            .label("Connect")
                            .loading(self.is_busy("wireless"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.connect_discovered("127.0.0.1".to_string(), port, window, cx)
                            })),
                    ),
            );
        }
        for avd in &self.this_pc.avds {
            let name = avd.clone();
            list = list.child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().truncate().child(avd.clone()))
                            .child(hint(&p, "Android Virtual Device")),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("start-avd-{avd}").into()))
                            .xsmall()
                            .label("Start")
                            .loading(self.is_busy("avd"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.start_avd(name.clone(), window, cx)
                            })),
                    ),
            );
        }
        list.when(wsa_off, |el| {
            el.child(hint(&p, "WSA-Next is installed: run `WSA-Next developer-mode on`, then Refresh to connect it."))
        })
    }

    fn render_wireless(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let busy = self.is_busy("wireless");
        let mut tabs = h_flex().gap_1().flex_wrap();
        for tab in WirelessTab::ALL {
            let active = tab == self.wireless_tab;
            tabs = tabs.child(
                Button::new(gpui_kit::ElementId::Name(format!("wtab-{}", tab.label()).into()))
                    .xsmall()
                    .map(|b| if active { b.primary() } else { b.ghost() })
                    .label(tab.label())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.wireless_tab == WirelessTab::Qr && tab != WirelessTab::Qr {
                            this.cancel_qr();
                        }
                        this.wireless_tab = tab;
                        this.wireless_error = None;
                        cx.notify();
                    })),
            );
        }

        let body: AnyElement = match self.wireless_tab {
            WirelessTab::Connect => v_flex()
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&self.inputs.ip).small()))
                        .child(div().w(px(72.0)).child(Input::new(&self.inputs.port).small())),
                )
                .child(
                    Button::new("wireless-connect")
                        .small()
                        .primary()
                        .label("Connect to IP")
                        .loading(busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.wireless_connect(window, cx))),
                )
                .into_any_element(),
            WirelessTab::Code => v_flex()
                .gap_2()
                .child(hint(&p, "Phone: Developer options › Wireless debugging › Pair device with pairing code."))
                .child(Input::new(&self.inputs.pair_address).small())
                .child(Input::new(&self.inputs.pair_code).small())
                .child(
                    Button::new("wireless-pair")
                        .small()
                        .primary()
                        .label("Pair device")
                        .loading(busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.wireless_pair(window, cx))),
                )
                .into_any_element(),
            WirelessTab::Qr => match &self.qr {
                Some(qr) => {
                    let status = self
                        .pairing
                        .as_ref()
                        .map(|e| e.message.clone())
                        .unwrap_or_else(|| "Waiting for the phone to scan…".into());
                    v_flex()
                        .gap_2()
                        .items_center()
                        .child(qr_code(qr.clone(), 196.0))
                        .child(div().text_xs().text_color(theme::sky()).child(status))
                        .child(hint(&p, qr.name.clone()))
                        .child(Button::new("qr-cancel").small().label("Cancel").on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.cancel_qr();
                                cx.notify();
                            },
                        )))
                        .into_any_element()
                }
                None => v_flex()
                    .gap_2()
                    .child(hint(
                        &p,
                        "Android 11+: Developer options › Wireless debugging › Pair device with QR code, then scan.",
                    ))
                    .child(Button::new("qr-start").small().primary().label("Show pairing QR code").on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.start_qr(window, cx);
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            },
            WirelessTab::Scan => {
                let mut list = v_flex().gap_1();
                for found in &self.discovered {
                    let ip = found.ip.clone();
                    let port = found.port;
                    list = list.child(
                        h_flex()
                            .gap_2()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().text_xs().truncate().child(found.name.clone()))
                                    .child(hint(&p, format!("{}:{} · {}", found.ip, found.port, found.kind))),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(
                                    format!("connect-{}-{}-{}", found.kind, found.ip, found.port).into(),
                                ))
                                .xsmall()
                                .label("Connect")
                                .loading(busy)
                                .disabled(busy)
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.connect_discovered(ip.clone(), port, window, cx)
                                    },
                                )),
                            ),
                    );
                }
                v_flex()
                    .gap_2()
                    .child(
                        Button::new("scan-lan")
                            .small()
                            .primary()
                            .label(if self.is_busy("scan") { "Scanning (3 s)…" } else { "Scan the LAN" })
                            .loading(self.is_busy("scan"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.scan_lan(window, cx))),
                    )
                    .when(self.discovered.is_empty() && !self.is_busy("scan"), |el| {
                        el.child(hint(
                            &p,
                            "Phones show up here while Wireless debugging is on and they share this network.",
                        ))
                    })
                    .child(list)
                    .into_any_element()
            }
            WirelessTab::Usb => {
                let can =
                    self.selected_device().is_some_and(|d| d.is_online() && !d.is_wireless() && !d.is_on_this_pc());
                v_flex()
                    .gap_2()
                    .child(hint(
                        &p,
                        "With the phone plugged in: switch it to Wi-Fi debugging on port 5555 and connect.",
                    ))
                    .child(
                        Button::new("usb-to-wifi")
                            .small()
                            .primary()
                            .label("Switch selected device to Wi-Fi")
                            .loading(busy)
                            .disabled(!can)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.usb_to_wifi(window, cx))),
                    )
                    .into_any_element()
            }
        };

        card(&p)
            .child(section_heading(&p, IconName::Wifi, "Wireless"))
            .child(tabs)
            .when_some(self.wireless_error.clone(), |el, error| {
                el.child(
                    div()
                        .text_xs()
                        .p_2()
                        .rounded(px(8.0))
                        .bg(alpha(theme::rose(), 0.15))
                        .text_color(theme::rose())
                        .child(error),
                )
            })
            .child(body)
    }

    fn render_profile(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let Some(serial) = self.selected.clone() else { return div().into_any_element() };
        let profile = self.profiles.get(&serial).cloned().unwrap_or_default();
        let overrides = profile.config_overrides.clone().unwrap_or_default();
        // Overrides with no control here, often saved after a failed start.
        let c = overrides.cleaned();
        let extras: Vec<String> = [
            c.max_size.map(|s| format!("max size {s} px")),
            c.max_fps.map(|f| format!("{f} fps")),
            c.bit_rate.map(|b| format!("bit rate {b}")),
            c.audio_enabled.map(|on| if on { "audio on" } else { "audio off" }.to_string()),
            c.turn_screen_off.map(|off| if off { "screen off" } else { "screen on" }.to_string()),
        ]
        .into_iter()
        .flatten()
        .collect();

        let mut preset_options = vec![("None (current)".to_string(), String::new())];
        preset_options.extend(self.presets.iter().map(|p| (p.name.clone(), p.id.clone())));
        let set_default = picker(cx, |app, id, _, cx| {
            app.update_profile(cx, |p| p.default_preset_id = (!id.is_empty()).then_some(id))
        });

        let override_select = |id: &'static str,
                               options: &[(&str, &str)],
                               current: Option<String>,
                               apply: fn(&mut DeviceOverrides, Option<String>)| {
            let options: Vec<(String, String)> = options.iter().map(|(l, v)| (l.to_string(), v.to_string())).collect();
            let pick = picker(cx, move |app, value, _, cx| {
                app.update_profile(cx, |p| {
                    apply(p.config_overrides.get_or_insert_default(), (!value.is_empty()).then_some(value))
                });
            });
            select(id, options, current.as_deref().unwrap_or(""), pick)
        };

        let overrides_body = v_flex()
            .gap_2()
            .child(hint(
                &p,
                "Locked on top of any preset for this device (for example AAC audio on a broken Opus encoder).",
            ))
            .child(widgets::row(
                &p,
                "Video codec",
                override_select(
                    "ov-codec",
                    &[("Preset default", ""), ("H.264", "h264"), ("H.265", "h265"), ("AV1", "av1")],
                    overrides.video_codec.clone(),
                    |o, v| o.video_codec = v,
                ),
            ))
            .child(widgets::row(
                &p,
                "Hardware decode",
                override_select(
                    "ov-hwdec",
                    &[
                        ("Preset default", ""),
                        ("auto", "auto"),
                        ("d3d11va", "d3d11va"),
                        ("videotoolbox", "videotoolbox"),
                        ("vaapi", "vaapi"),
                        ("software", "disabled"),
                    ],
                    overrides.hwdec.clone(),
                    |o, v| o.hwdec = v,
                ),
            ))
            .child(widgets::row(
                &p,
                "Audio codec",
                override_select(
                    "ov-audio",
                    &[("Preset default", ""), ("Opus", "opus"), ("AAC", "aac"), ("FLAC", "flac"), ("Raw", "raw")],
                    overrides.audio_codec.clone(),
                    |o, v| o.audio_codec = v,
                ),
            ))
            .child(
                v_flex()
                    .gap_1()
                    .child(hint(&p, "Video encoder"))
                    .child(Input::new(&self.inputs.encoder_override).small()),
            )
            .when(!extras.is_empty(), |el| el.child(hint(&p, format!("Also locked: {}", extras.join(", ")))))
            .when(overrides.count() > 0, |el| {
                el.child(Button::new("ov-clear").xsmall().ghost().label("Clear overrides").on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.update_profile(cx, |p| p.config_overrides = None);
                        let input = this.inputs.encoder_override.clone();
                        this.set_input(&input, "", window, cx);
                    },
                )))
            });

        card(&p)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(section_heading(&p, IconName::SlidersHorizontal, "Device profile"))
                    .child(hint(&p, serial.clone())),
            )
            .child(v_flex().gap_1().child(hint(&p, "Nickname")).child(Input::new(&self.inputs.alias).small()))
            .child(v_flex().gap_1().child(hint(&p, "Default preset")).child(select(
                "profile-preset",
                preset_options,
                profile.default_preset_id.as_deref().unwrap_or(""),
                set_default,
            )))
            .child(
                Switch::new("auto-launch")
                    .label("Mirror automatically when connected")
                    .checked(profile.auto_launch)
                    .on_change(cx.listener(|this, checked: &bool, _, cx| {
                        let checked = *checked;
                        this.update_profile(cx, |p| p.auto_launch = checked);
                    })),
            )
            .child(
                Button::new("ov-toggle")
                    .xsmall()
                    .ghost()
                    .label(format!(
                        "{} Device overrides ({} set)",
                        if self.overrides_open { "▾" } else { "▸" },
                        overrides.count()
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.overrides_open = !this.overrides_open;
                        cx.notify();
                    })),
            )
            .when(self.overrides_open, |el| el.child(overrides_body))
            .into_any_element()
    }

    fn render_telemetry(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let Some(serial) = self.selected.clone() else { return div().into_any_element() };
        let Some(t) = self.telemetry.get(&serial) else {
            return card(&p)
                .child(section_heading(&p, IconName::Cpu, "Device"))
                .child(hint(&p, "Reading the device…"))
                .into_any_element();
        };
        let battery = t.battery_level.map(|level| {
            let charging = t.is_charging == Some(true);
            let color = if level > 20 { theme::emerald() } else { theme::rose() };
            h_flex()
                .flex_none()
                .gap_1()
                .items_center()
                .px_2()
                .py(px(1.0))
                .rounded(px(999.0))
                .text_xs()
                .bg(alpha(color, 0.16))
                .text_color(color)
                .child(Icon::new(battery_icon(level, charging)).xsmall())
                .child(format!("{level}%"))
        });
        let perf_block = self.render_perf_block(&serial, cx);
        let perf_serial = serial.clone();
        card(&p)
            .child(
                h_flex().justify_between().items_center().child(section_heading(&p, IconName::Cpu, "Device")).child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("perf-watch")
                                .xsmall()
                                .ghost()
                                .toggled(self.perf_watch)
                                .icon(IconName::Gauge)
                                .tooltip("Toggle live CPU / RAM / current profiler (3 s)")
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.perf_watch = !this.perf_watch;
                                    if this.perf_watch {
                                        this.sample_perf(perf_serial.clone(), window, cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("telemetry-refresh")
                                .xsmall()
                                .ghost()
                                .icon(IconName::RefreshCw)
                                .tooltip("Refresh telemetry")
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.refresh_telemetry(&serial, window, cx);
                                })),
                        ),
                ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .children(battery)
                    .children(t.battery_temp.map(|temp| {
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .items_center()
                            .px_2()
                            .py(px(1.0))
                            .rounded(px(999.0))
                            .text_xs()
                            .bg(alpha(p.text_dim, 0.14))
                            .text_color(p.text_dim)
                            .child(Icon::new(IconName::Thermometer).xsmall())
                            .child(format!("{temp:.1} °C"))
                    }))
                    .children(t.battery_plugged.as_ref().map(|plug| {
                        let charging = t.is_charging == Some(true);
                        let icon = if charging { IconName::Zap } else { IconName::Plug };
                        let color = if charging { theme::sky() } else { p.text_dim };
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .items_center()
                            .px_2()
                            .py(px(1.0))
                            .rounded(px(999.0))
                            .text_xs()
                            .bg(alpha(color, 0.14))
                            .text_color(color)
                            .child(Icon::new(icon).xsmall())
                            .child(plug.clone())
                    }))
                    .children(t.battery_voltage_mv.map(|mv| {
                        h_flex()
                            .flex_none()
                            .items_center()
                            .px_2()
                            .py(px(1.0))
                            .rounded(px(999.0))
                            .text_xs()
                            .bg(alpha(p.text_dim, 0.14))
                            .text_color(p.text_dim)
                            .child(format!("{:.2} V", mv as f32 / 1000.0))
                    }))
                    .children(t.battery_health.as_ref().map(|health| {
                        let good = health == "Good";
                        let color = if good { theme::emerald() } else { theme::amber() };
                        h_flex()
                            .flex_none()
                            .items_center()
                            .px_2()
                            .py(px(1.0))
                            .rounded(px(999.0))
                            .text_xs()
                            .bg(alpha(color, 0.14))
                            .text_color(color)
                            .child(health.clone())
                    })),
            )
            .children(t.battery_technology.as_ref().map(|tech| hint(&p, format!("Battery: {tech}"))))
            .children(
                t.android_version
                    .as_ref()
                    .map(|v| hint(&p, format!("Android {v} (API {})", t.sdk_version.unwrap_or(0)))),
            )
            .children(t.oneui_version.as_ref().map(|v| hint(&p, format!("One UI {v}"))))
            .children(t.screen_resolution.as_ref().map(|r| hint(&p, format!("Display {r}"))))
            .children(perf_block)
            .into_any_element()
    }

    fn render_perf_block(&self, serial: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hist = self.perf_history.get(serial);
        if !self.perf_watch && hist.is_none_or(|h| h.is_empty()) {
            return None;
        }
        let p = theme::palette(cx);
        let latest = hist.and_then(|h| h.back());
        let mut chips = h_flex().gap_1().flex_wrap();
        if let Some(s) = latest {
            if let Some(cpu) = s.cpu_pct {
                let col = if cpu >= 80.0 {
                    theme::rose()
                } else if cpu >= 50.0 {
                    theme::amber()
                } else {
                    theme::emerald()
                };
                chips = chips.child(chip(col, format!("CPU {cpu:.0}%")));
            }
            if let (Some(used), Some(total)) = (s.mem_used_mb, s.mem_total_mb) {
                chips = chips.child(chip(theme::sky(), format!("RAM {used}/{total} MB")));
            }
            if let Some(ma) = s.battery_current_ma {
                chips = chips.child(chip(p.text_dim, format!("{ma} mA")));
            }
        } else {
            chips = chips.child(hint(&p, "Sampling CPU / RAM…"));
        }
        let mut bars = h_flex().h(px(22.0)).gap(px(2.0)).items_end();
        if let Some(h) = hist {
            for s in h {
                let pct = s.cpu_pct.unwrap_or(0.0).clamp(2.0, 100.0);
                let col = if pct >= 80.0 {
                    theme::rose()
                } else if pct >= 50.0 {
                    theme::amber()
                } else {
                    theme::emerald()
                };
                bars = bars.child(div().flex_1().min_w(px(3.0)).h(px(pct * 0.22)).rounded(px(1.5)).bg(col));
            }
        }
        Some(
            v_flex()
                .gap_1()
                .pt_1()
                .border_t_1()
                .border_color(alpha(p.border, 0.7))
                .child(chips)
                .when(hist.is_some_and(|h| !h.is_empty()), |el| el.child(bars))
                .into_any_element(),
        )
    }

    fn render_clipboard(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let busy = self.is_busy("clipboard");
        card(&p).child(section_heading(&p, IconName::Clipboard, "Clipboard")).child(
            h_flex()
                .gap_2()
                .child(
                    Button::new("clip-pull")
                        .small()
                        .icon(IconName::Download)
                        .label("Phone → PC")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.pull_clipboard(window, cx))),
                )
                .child(
                    Button::new("clip-push")
                        .small()
                        .icon(IconName::Upload)
                        .label("PC → Phone")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.push_clipboard(window, cx))),
                ),
        )
    }
}

/// The QR code, painted module by module.
fn qr_code(qr: Arc<droidiord_core::discovery::QrPairing>, side: f32) -> impl IntoElement + use<> {
    div().w(px(side)).h(px(side)).child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let quiet = 2.0_f32;
                let n = qr.width as f32 + quiet * 2.0;
                let side = if bounds.size.width < bounds.size.height { bounds.size.width } else { bounds.size.height };
                let cell = side / n;
                window.paint_quad(fill(bounds, gpui_kit::white()));
                for (i, dark) in qr.modules.iter().enumerate() {
                    if !*dark {
                        continue;
                    }
                    let x = (i % qr.width) as f32 + quiet;
                    let y = (i / qr.width) as f32 + quiet;
                    let origin = point(bounds.origin.x + cell * x, bounds.origin.y + cell * y);
                    window.paint_quad(fill(Bounds::new(origin, size(cell, cell)), gpui_kit::black()));
                }
            },
        )
        .size_full(),
    )
}
