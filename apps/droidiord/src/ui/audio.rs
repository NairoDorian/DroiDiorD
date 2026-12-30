//! Audio / Mic tab: dedicated Android microphone streaming (all Micpy features)
//! paired with a Synchronous Audio Router (`SAR`) virtual microphone bridge so
//! the phone appears on Windows as a custom-named, live-renamable microphone.

use crate::app::DroidApp;
use crate::theme::{self, alpha};
use crate::ui::widgets::{card, chip, hint, picker, row, section_heading, select_opt, select_with_icon, status_dot};
use droidiord_core::mic::routing::{AudioFlow, list_audio_devices, open_windows_volume_mixer};
use droidiord_core::mic::sar::{MAX_VIRTUAL_MIC_NAME_LEN, SAR_RELEASE_URL, sanitize_endpoint_name, sar_available};
use droidiord_core::mic::sar_installer::{check_sar_update, detect_installed_sar_version, download_and_install_sar};
use droidiord_core::mic::{
    AUDIO_CODECS, AUDIO_SOURCES, MIC_PRESETS, create_virtual_mic_with_options, preview_mic_command_line,
    rename_virtual_mic_with_options, route_running_output, set_sar_dsp, set_volume, start_stream, stop_stream,
    stop_virtual_mic,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::slider::{Slider, SliderValue};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, ClipboardItem, Context, FontWeight, IntoElement, ParentElement, Styled, Window, div, px,
};

const BITRATE_PRESETS_KBPS: &[u32] = &[64, 96, 128, 192, 256, 320];
const BUFFER_PRESETS_MS: &[u32] = &[10, 25, 50, 120];
const OUT_BUFFER_PRESETS_MS: &[u32] = &[5, 10, 15];
const VOLUME_PRESETS: &[u8] = &[25, 50, 75, 100];
const GAIN_PRESETS_PCT: &[u32] = &[50, 100, 125, 150, 175, 200];
const GATE_PRESETS: &[(u32, &str)] = &[(0, "Off"), (15, "Low"), (35, "Med"), (55, "High")];

struct AudioEnvSnapshot {
    sar_ready: bool,
    sar_version: Option<String>,
    render: Vec<String>,
    capture: Vec<String>,
}

impl DroidApp {
    pub(crate) fn save_mic_config(&self) {
        let _ = self.store.set_setting("mic_config", &self.mic_config);
    }

    pub(crate) fn refresh_audio_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let show_all = self.audio_show_all_devices;
        let core = self.core.clone();
        self.run_busy(
            "audio-env",
            window,
            cx,
            async move {
                core.spawn_blocking(move || AudioEnvSnapshot {
                    sar_ready: sar_available(),
                    sar_version: detect_installed_sar_version(),
                    render: list_audio_devices(AudioFlow::Render, show_all),
                    capture: list_audio_devices(AudioFlow::Capture, show_all),
                })
                .await
            },
            |app, outcome, _, _| match outcome {
                Ok(snap) => {
                    app.sar_available = Some(snap.sar_ready);
                    app.sar_version = snap.sar_version;
                    app.audio_render_devices = snap.render;
                    app.audio_capture_devices = snap.capture;
                }
                Err(e) => app.note(&format!("audio refresh failed: {e}")),
            },
        );
    }

    pub(crate) fn check_sar_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy("sar-check") {
            return;
        }
        self.run_busy("sar-check", window, cx, check_sar_update(), |app, result, _, _| match result {
            Ok(update) => {
                app.sar_available = Some(update.installed);
                app.sar_version = update.installed_version.clone();
                app.sar_update = Some(update);
            }
            Err(e) => app.note(&format!("SAR update check: {e}")),
        });
    }

    pub(crate) fn install_or_update_sar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_busy("sar-install") {
            return;
        }
        let core = self.core.clone();
        self.sar_download = Some(("contacting GitHub".into(), 1));
        self.run_busy(
            "sar-install",
            window,
            cx,
            async move { download_and_install_sar(&core).await },
            |app, result, window, cx| {
                app.sar_download = None;
                match result {
                    Ok(update) => {
                        let installed_ver =
                            update.installed_version.clone().unwrap_or_else(|| update.latest_version.clone());
                        app.sar_available = Some(update.installed);
                        app.sar_version = update.installed_version.clone();
                        app.sar_update = Some(update);
                        app.success(window, cx, format!("Synchronous Audio Router v{installed_ver} is ready."));
                        app.refresh_audio_environment(window, cx);
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if msg.to_ascii_lowercase().contains("cancelled") {
                            app.info(window, cx, msg);
                        } else {
                            app.error(window, cx, format!("SAR setup failed: {msg}"));
                        }
                    }
                }
            },
        );
    }

    pub(crate) fn apply_or_rename_virtual_mic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.input_text(&self.inputs.mic_virtual_name, cx);
        let name = sanitize_endpoint_name(&raw);
        if name.is_empty() {
            self.warn(window, cx, "Enter a name for the Windows virtual microphone.");
            return;
        }
        self.mic_config.virtual_mic_name = name.clone();
        self.save_mic_config();
        let name_input = self.inputs.mic_virtual_name.clone();
        self.set_input(&name_input, &name, window, cx);

        let fmt = self.mic_config.sar_format();
        let dsp = self.mic_config.sar_dsp();
        let renaming = self.virtual_mic.active;
        let core = self.core.clone();
        self.run_busy(
            "virtual-mic",
            window,
            cx,
            async move {
                let inner = core.clone();
                core.spawn_blocking(move || {
                    if renaming {
                        rename_virtual_mic_with_options(&inner, &name, fmt, dsp)
                    } else {
                        create_virtual_mic_with_options(&inner, &name, fmt, dsp)
                    }
                })
                .await
            },
            move |app, outcome, window, cx| match outcome {
                Ok(Ok(status)) => {
                    let shown = status.mic_name.clone().unwrap_or_default();
                    app.virtual_mic = status;
                    app.success(
                        window,
                        cx,
                        if renaming {
                            format!(
                                "Applied virtual microphone \"{shown}\" ({} Hz · {} ch).",
                                fmt.sample_rate, fmt.channels
                            )
                        } else {
                            format!("Virtual microphone ready in Windows as \"{shown}\".")
                        },
                    );
                    app.refresh_audio_environment(window, cx);
                }
                Ok(Err(e)) => app.error(window, cx, e.to_string()),
                Err(e) => app.error(window, cx, format!("Virtual mic task failed: {e}")),
            },
        );
    }

    fn push_live_sar_dsp(&self) {
        set_sar_dsp(&self.core, self.mic_config.sar_dsp());
    }

    pub(crate) fn stop_virtual_mic_bridge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        self.run_busy(
            "virtual-mic",
            window,
            cx,
            async move {
                let inner = core.clone();
                core.spawn_blocking(move || stop_virtual_mic(&inner)).await
            },
            |app, _, window, cx| {
                app.virtual_mic = Default::default();
                app.info(window, cx, "Stopped virtual microphone.");
                app.refresh_audio_environment(window, cx);
            },
        );
    }

    pub(crate) fn start_mic_stream(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(device) = self.selected_device().filter(|d| d.is_online()).cloned() else {
            self.warn(window, cx, "Connect an online Android device first.");
            return;
        };
        let cfg = self.mic_config.clone();
        let serial = Some(device.serial.clone());
        let label = self.device_label(&device.serial);
        let core = self.core.clone();
        self.run_busy(
            "mic-stream",
            window,
            cx,
            async move { start_stream(&core, serial, cfg).await },
            move |app, result, window, cx| match result {
                Ok(pid) => {
                    app.mic_running = true;
                    app.mic_pid = Some(pid);
                    app.mic_serial = Some(device.serial);
                    app.success(window, cx, format!("Mic stream started for {label} (PID {pid})."));
                }
                Err(e) => app.error(window, cx, format!("Could not start mic stream: {e}")),
            },
        );
    }

    pub(crate) fn stop_mic_stream(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        self.run_busy(
            "mic-stream",
            window,
            cx,
            async move {
                let inner = core.clone();
                core.spawn_blocking(move || stop_stream(&inner)).await
            },
            |app, _, window, cx| {
                app.mic_running = false;
                app.mic_pid = None;
                app.mic_serial = None;
                app.info(window, cx, "Mic stream stopped.");
            },
        );
    }

    pub(crate) fn push_live_mic_volume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mic_running {
            return;
        }
        let vol = self.mic_config.volume;
        let mute = self.mic_config.mute;
        let core = self.core.clone();
        self.run(
            window,
            cx,
            async move {
                let inner = core.clone();
                core.spawn_blocking(move || set_volume(&inner, vol, mute)).await
            },
            |_, _, _, _| {},
        );
    }

    fn set_mic_volume_value(&mut self, volume: u8, window: &mut Window, cx: &mut Context<Self>) {
        let clamped = volume.min(100);
        self.mic_config.volume = clamped;
        self.save_mic_config();
        self.mic_volume_slider.update(cx, |s, cx| {
            s.set_value(SliderValue::Single(f32::from(clamped)), window, cx);
        });
        self.push_live_mic_volume(window, cx);
        cx.notify();
    }

    fn route_mic_output(&mut self, device: String, window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = device.trim().to_string();
        self.mic_config.output_device = (!trimmed.is_empty()).then_some(trimmed.clone());
        self.save_mic_config();
        if self.mic_running {
            let core = self.core.clone();
            self.run(
                window,
                cx,
                async move {
                    let inner = core.clone();
                    core.spawn_blocking(move || route_running_output(&inner, &trimmed)).await
                },
                |app, outcome, window, cx| {
                    if let Ok(true) = outcome {
                        app.success(window, cx, "Updated live audio output route.");
                    }
                },
            );
        }
        cx.notify();
    }

    pub(crate) fn open_volume_mixer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        self.run(
            window,
            cx,
            async move { core.spawn_blocking(open_windows_volume_mixer).await },
            |app, outcome, window, cx| match outcome {
                Ok(Ok(())) => {}
                Ok(Err(e)) => app.error(window, cx, e.to_string()),
                Err(e) => app.error(window, cx, format!("Could not open Volume Mixer: {e}")),
            },
        );
    }

    fn apply_mic_preset(&mut self, preset_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preset) = MIC_PRESETS.iter().find(|p| p.id == preset_id) else { return };
        self.mic_config.apply_preset(preset);
        self.save_mic_config();
        let buf_input = self.inputs.mic_buffer.clone();
        let out_input = self.inputs.mic_output_buffer.clone();
        self.set_input(&buf_input, &preset.buffer_ms.to_string(), window, cx);
        self.set_input(&out_input, &preset.output_buffer_ms.to_string(), window, cx);
        cx.notify();
    }

    fn fill_auto_record_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = droidiord_core::paths::videos_dir();
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let ext = self.mic_config.record_extension();
        let path = dir.join(format!("mic-{stamp}.{ext}")).display().to_string();
        self.mic_config.record_file = Some(path.clone());
        self.save_mic_config();
        let input = self.inputs.mic_record_file.clone();
        self.set_input(&input, &path, window, cx);
        cx.notify();
    }

    pub(super) fn render_audio(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let hero = self.render_mic_hero(cx);
        let sar_card = self.render_virtual_mic_card(cx);
        let dsp_card = self.render_sar_dsp_meter_card(cx);
        let stream_card = self.render_mic_stream_card(cx);
        let output_card = self.render_mic_output_card(cx);
        Self::scroll_column("audio-scroll")
            .child(hero)
            .child(sar_card)
            .child(dsp_card)
            .child(stream_card)
            .child(output_card)
    }

    fn render_mic_hero(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let online = self.selected_device().is_some_and(|d| d.is_online());
        let serial = self.selected.as_deref();
        let device_text = serial
            .map(|s| self.device_label(s))
            .unwrap_or_else(|| "No phone selected — virtual mic can still be created".into());
        let cmd = preview_mic_command_line(serial, &self.mic_config);
        let cmd_copy = cmd.clone();
        let running = self.mic_running;

        let scrcpy_missing = self.scrcpy_info.as_ref().is_some_and(|i| !i.found);
        let scrcpy_update = self.tools_update.as_ref().filter(|u| u.update_available && u.downloadable).cloned();
        let scrcpy_banner = (scrcpy_missing || scrcpy_update.is_some()).then(|| {
            let msg = if scrcpy_missing {
                "scrcpy is not installed yet — install it or pick your scrcpy.exe path in Settings.".to_string()
            } else {
                let u = scrcpy_update.as_ref().unwrap();
                let cur = u.current.as_deref().unwrap_or("?");
                format!("Newer scrcpy available ({cur} → {}). Update for latest audio/device fixes.", u.latest)
            };
            h_flex()
                .gap_2()
                .p_2()
                .rounded(px(8.0))
                .bg(alpha(if scrcpy_missing { theme::amber() } else { theme::sky() }, 0.1))
                .border_1()
                .border_color(alpha(if scrcpy_missing { theme::amber() } else { theme::sky() }, 0.35))
                .justify_between()
                .flex_wrap()
                .child(hint(&p, msg))
                .child(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Button::new("mic-scrcpy-install")
                                .xsmall()
                                .primary()
                                .icon(IconName::Download)
                                .label(if scrcpy_missing { "Install scrcpy" } else { "Update scrcpy" })
                                .loading(self.is_busy("tools"))
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| this.install_tools(window, cx)),
                                ),
                        )
                        .child(Button::new("mic-scrcpy-path").xsmall().outline().label("Set path…").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.switch_tab(crate::app::Tab::Settings, window, cx);
                            }),
                        )),
                )
        });

        card(&p)
            .child(
                h_flex()
                    .gap_2()
                    .justify_between()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .gap_2p5()
                            .items_center()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(36.0))
                                    .h(px(36.0))
                                    .rounded(px(10.0))
                                    .bg(alpha(if running { theme::emerald() } else { p.accent }, 0.16))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if running { theme::emerald() } else { p.accent })
                                    .child(Icon::new(if running { IconName::Mic } else { IconName::AudioWaveform })),
                            )
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(FontWeight::BOLD)
                                                    .child("Audio / Microphone Bridge"),
                                            )
                                            .child(if running {
                                                let pid_txt = self
                                                    .mic_pid
                                                    .map(|pid| format!("Streaming · PID {pid}"))
                                                    .unwrap_or_else(|| "Streaming".into());
                                                chip(theme::emerald(), pid_txt)
                                            } else {
                                                chip(p.text_dim, "Idle")
                                            }),
                                    )
                                    .child(hint(&p, device_text)),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("mic-hero-mute")
                                    .small()
                                    .outline()
                                    .toggled(self.mic_config.mute)
                                    .icon(if self.mic_config.mute { IconName::VolumeX } else { IconName::Volume2 })
                                    .label(if self.mic_config.mute { "Unmute" } else { "Mute" })
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.mic_config.mute = !this.mic_config.mute;
                                        this.save_mic_config();
                                        this.push_live_mic_volume(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(if running {
                                Button::new("mic-stop")
                                    .small()
                                    .danger()
                                    .icon(IconName::Square)
                                    .label("Stop Mic Stream")
                                    .loading(self.is_busy("mic-stream"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.stop_mic_stream(window, cx);
                                    }))
                            } else {
                                Button::new("mic-start")
                                    .small()
                                    .primary()
                                    .icon(IconName::Mic)
                                    .label("Start Mic Stream")
                                    .disabled(!online)
                                    .loading(self.is_busy("mic-stream"))
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.start_mic_stream(window, cx);
                                    }))
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(8.0))
                    .bg(p.surface2)
                    .border_1()
                    .border_color(p.border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .font_family("Consolas")
                            .text_color(p.text_dim)
                            .truncate()
                            .child(cmd),
                    )
                    .child(Button::new("mic-copy-cmd").xsmall().ghost().icon(IconName::Copy).label("Copy").on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(cmd_copy.clone()));
                            this.info(window, cx, "Copied mic command line.");
                        }),
                    )),
            )
            .children(scrcpy_banner)
            .into_any_element()
    }

    fn render_virtual_mic_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let active = self.virtual_mic.active;
        let active_name = self.virtual_mic.mic_name.clone();
        let playback_name = self.virtual_mic.playback_name.clone();
        let draft_len = self.mic_config.virtual_mic_name.trim().encode_utf16().count();
        let checking = self.is_busy("audio-env");

        let status_badge = match (self.sar_available, self.sar_version.as_deref(), self.sar_update.as_ref()) {
            (Some(true), Some(v), Some(u)) if u.update_available => {
                chip(theme::amber(), format!("SAR v{v} → v{}", u.latest_version))
            }
            (Some(true), Some(v), _) => chip(theme::emerald(), format!("SAR v{v} Ready")),
            (Some(true), None, _) => chip(theme::emerald(), "SAR Driver Ready"),
            (Some(false), _, Some(u)) => chip(theme::amber(), format!("Not installed · latest v{}", u.latest_version)),
            (Some(false), _, None) => chip(theme::amber(), "SAR Driver Not Installed"),
            (None, _, _) => chip(p.text_dim, "Checking driver…"),
        };

        let needs_install = self.sar_available == Some(false);
        let has_sar_update = self.sar_update.as_ref().is_some_and(|u| u.update_available);
        let install_btn_label = match self.sar_update.as_ref() {
            Some(u) if needs_install => format!("Download & Install SAR v{}", u.latest_version),
            Some(u) if u.update_available => format!("Update SAR to v{}", u.latest_version),
            _ if needs_install => "Download & Install SAR".to_string(),
            _ => "Update SAR".to_string(),
        };
        let release_url =
            self.sar_update.as_ref().map(|u| u.release_url.clone()).unwrap_or_else(|| SAR_RELEASE_URL.to_string());

        let installer_banner = (needs_install || has_sar_update || self.sar_download.is_some()).then(|| {
            let msg = if needs_install {
                "Auto-downloads official WHCP-signed Synchronous Audio Router (Windows 10 2004+ / 11, Secure Boot compatible, SHA-256 verified). Or pick a virtual cable like VB-Cable in Output Device below."
            } else {
                "A newer official WHCP-signed Synchronous Audio Router release is available with stability and compatibility fixes."
            };
            v_flex()
                .gap_2()
                .p_2p5()
                .rounded(px(8.0))
                .bg(alpha(if needs_install { theme::amber() } else { theme::sky() }, 0.1))
                .border_1()
                .border_color(alpha(if needs_install { theme::amber() } else { theme::sky() }, 0.35))
                .child(
                    h_flex()
                        .gap_2()
                        .justify_between()
                        .flex_wrap()
                        .child(
                            h_flex()
                                .gap_2()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    Icon::new(if needs_install { IconName::TriangleAlert } else { IconName::Download })
                                        .small()
                                        .text_color(if needs_install { theme::amber() } else { theme::sky() }),
                                )
                                .child(hint(&p, msg)),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .child(
                                    Button::new("sar-auto-install")
                                        .xsmall()
                                        .primary()
                                        .icon(IconName::Download)
                                        .label(install_btn_label)
                                        .loading(self.is_busy("sar-install"))
                                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                            this.install_or_update_sar(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("sar-release-page")
                                        .xsmall()
                                        .outline()
                                        .icon(IconName::ExternalLink)
                                        .label("Releases")
                                        .on_click(move |_, _, cx| cx.open_url(&release_url)),
                                )
                                .child(
                                    Button::new("sar-recheck")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::RefreshCw)
                                        .label("Check")
                                        .loading(checking || self.is_busy("sar-check"))
                                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                            this.refresh_audio_environment(window, cx);
                                            this.check_sar_update(window, cx);
                                        })),
                                ),
                        ),
                )
                .when_some(self.sar_download.clone(), |el, (stage, percent)| {
                    el.child(
                        v_flex()
                            .gap_1()
                            .child(hint(&p, format!("SAR: {stage} {percent}%")))
                            .child(Progress::new("audio-sar-progress").value(f32::from(percent))),
                    )
                })
        });

        let active_banner = active.then(|| {
            let shown_mic = active_name.clone().unwrap_or_else(|| self.mic_config.virtual_mic_name.clone());
            let shown_pb = playback_name.clone().unwrap_or_default();
            h_flex()
                .gap_2()
                .p_2p5()
                .rounded(px(8.0))
                .bg(alpha(theme::emerald(), 0.1))
                .border_1()
                .border_color(alpha(theme::emerald(), 0.35))
                .child(status_dot(theme::emerald(), 8.0))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::emerald())
                                .child(format!("Appears in Windows (Discord, OBS, Zoom, Teams) as: {shown_mic}")),
                        )
                        .when(!shown_pb.is_empty(), |el| {
                            el.child(hint(&p, format!("Internal loopback route: {shown_pb}")))
                        }),
                )
        });

        let capture_chips: Vec<AnyElement> = self
            .audio_capture_devices
            .iter()
            .take(10)
            .map(|name| {
                let is_ours = active_name.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(name));
                chip(if is_ours { theme::emerald() } else { p.text_dim }, name.clone()).into_any_element()
            })
            .collect();

        card(&p)
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_heading(&p, IconName::AudioWaveform, "Windows Virtual Microphone (SAR)"))
                    .child(h_flex().gap_2().child(status_badge)),
            )
            .children(installer_banner)
            .child(row(
                &p,
                "Auto-route mic stream to Virtual Mic",
                Switch::new("mic-use-sar").checked(self.mic_config.use_virtual_mic).on_change(cx.listener(
                    |this, on: &bool, _, cx| {
                        this.mic_config.use_virtual_mic = *on;
                        this.save_mic_config();
                        cx.notify();
                    },
                )),
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(p.text_dim).child("Format"))
                    .children([(48_000u32, "48 kHz"), (44_100u32, "44.1 kHz")].into_iter().map(|(rate, label)| {
                        let sel = self.mic_config.sar_sample_rate == rate;
                        let mut b = Button::new(gpui_kit::ElementId::Name(format!("sar-rate-{rate}").into()))
                            .xsmall()
                            .label(label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.mic_config.sar_sample_rate = rate;
                                this.save_mic_config();
                                cx.notify();
                            }));
                        b = if sel { b.primary() } else { b.outline() };
                        b
                    }))
                    .child(div().w(px(8.0)))
                    .children([(2u32, "Stereo (2 ch)"), (1u32, "Mono (1 ch)")].into_iter().map(|(ch, label)| {
                        let sel = self.mic_config.sar_channels == ch;
                        let mut b = Button::new(gpui_kit::ElementId::Name(format!("sar-ch-{ch}").into()))
                            .xsmall()
                            .label(label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.mic_config.sar_channels = ch;
                                this.save_mic_config();
                                cx.notify();
                            }));
                        b = if sel { b.primary() } else { b.outline() };
                        b
                    }))
                    .when(active, |el| el.child(hint(&p, "Click Rename / Apply to recreate with new format"))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(p.text_dim).child("Device name"))
                    .child(div().flex_1().min_w(px(220.0)).child(Input::new(&self.inputs.mic_virtual_name).small()))
                    .child(chip(
                        if draft_len > MAX_VIRTUAL_MIC_NAME_LEN { theme::rose() } else { p.text_dim },
                        format!("{draft_len}/{MAX_VIRTUAL_MIC_NAME_LEN}"),
                    ))
                    .child(if active {
                        Button::new("sar-rename")
                            .small()
                            .primary()
                            .icon(IconName::Pencil)
                            .label("Rename / Apply")
                            .disabled(self.sar_available != Some(true))
                            .loading(self.is_busy("virtual-mic"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.apply_or_rename_virtual_mic(window, cx);
                            }))
                    } else {
                        Button::new("sar-create")
                            .small()
                            .primary()
                            .icon(IconName::Mic)
                            .label("Create Virtual Mic")
                            .disabled(self.sar_available != Some(true))
                            .loading(self.is_busy("virtual-mic"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.apply_or_rename_virtual_mic(window, cx);
                            }))
                    })
                    .when(active, |el| {
                        el.child(
                            Button::new("sar-stop")
                                .small()
                                .danger()
                                .icon(IconName::MicOff)
                                .label("Stop Virtual Mic")
                                .loading(self.is_busy("virtual-mic"))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.stop_virtual_mic_bridge(window, cx);
                                })),
                        )
                    }),
            )
            .children(active_banner)
            .child(
                v_flex()
                    .gap_1p5()
                    .pt_1()
                    .child(
                        h_flex().justify_between().child(hint(&p, "Detected Windows microphones")).child(
                            Button::new("mic-refresh-env")
                                .xsmall()
                                .ghost()
                                .icon(IconName::RefreshCw)
                                .label("Refresh")
                                .loading(checking)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.refresh_audio_environment(window, cx);
                                })),
                        ),
                    )
                    .child(if capture_chips.is_empty() {
                        hint(&p, "No recording devices reported yet.").into_any_element()
                    } else {
                        h_flex().gap_1p5().flex_wrap().children(capture_chips).into_any_element()
                    }),
            )
            .into_any_element()
    }

    fn render_sar_dsp_meter_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let tel = self.sar_telemetry;
        let peak_lit = ((u32::from(tel.peak_permille) * 16) + 500) / 1000;
        let rms_lit = ((u32::from(tel.rms_permille) * 16) + 500) / 1000;
        let meter_bar = h_flex().gap(px(3.0)).items_center().flex_1().min_w(px(160.0)).children((0..16u32).map(|i| {
            let color = if i < 10 {
                theme::emerald()
            } else if i < 13 {
                theme::amber()
            } else {
                theme::rose()
            };
            let bg = if i < peak_lit {
                color
            } else if i < rms_lit {
                alpha(color, 0.55)
            } else {
                alpha(p.text_dim, 0.16)
            };
            div().flex_1().h(px(10.0)).rounded(px(2.0)).bg(bg)
        }));

        let fmt_label = if self.virtual_mic.active && self.virtual_mic.sample_rate > 0 {
            format!("{} Hz · {} ch", self.virtual_mic.sample_rate, self.virtual_mic.channels)
        } else {
            format!("{} Hz · {} ch", self.mic_config.sar_sample_rate, self.mic_config.sar_channels)
        };

        let gain_pills = h_flex().gap_1().flex_wrap().children(GAIN_PRESETS_PCT.iter().map(|&pct| {
            let sel = self.mic_config.sar_gain_pct == pct;
            let mut b = Button::new(gpui_kit::ElementId::Name(format!("sar-gain-{pct}").into()))
                .xsmall()
                .label(format!("{pct}%"))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.mic_config.sar_gain_pct = pct;
                    this.save_mic_config();
                    this.push_live_sar_dsp();
                    cx.notify();
                }));
            b = if sel { b.primary() } else { b.outline() };
            b
        }));

        let gate_pills = h_flex().gap_1().flex_wrap().children(GATE_PRESETS.iter().map(|&(pct, label)| {
            let sel = self.mic_config.sar_gate_pct == pct;
            let mut b = Button::new(gpui_kit::ElementId::Name(format!("sar-gate-{pct}").into()))
                .xsmall()
                .label(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.mic_config.sar_gate_pct = pct;
                    this.save_mic_config();
                    this.push_live_sar_dsp();
                    cx.notify();
                }));
            b = if sel { b.primary() } else { b.outline() };
            b
        }));

        card(&p)
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_heading(&p, IconName::AudioWaveform, "Live Signal Monitor & Mic DSP"))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(status_dot(
                                        if tel.playback_active { theme::emerald() } else { p.text_dim },
                                        7.0,
                                    ))
                                    .child(hint(&p, "Phone Audio In")),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(status_dot(
                                        if tel.recording_active { theme::sky() } else { p.text_dim },
                                        7.0,
                                    ))
                                    .child(hint(&p, "Windows App Listening")),
                            )
                            .child(chip(p.text_dim, fmt_label)),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_xs().text_color(p.text_dim).w(px(62.0)).child("Peak / RMS"))
                    .child(meter_bar)
                    .child(chip(
                        if self.mic_config.mute {
                            theme::rose()
                        } else if peak_lit > 13 {
                            theme::amber()
                        } else {
                            p.text_dim
                        },
                        if self.mic_config.mute {
                            "Muted".into()
                        } else if !self.virtual_mic.active {
                            "Idle".into()
                        } else {
                            format!("{}%", tel.peak_permille / 10)
                        },
                    )),
            )
            .child(row(&p, "Mic boost / gain (soft-limited)", gain_pills))
            .child(row(&p, "Noise gate (80 ms hold)", gate_pills))
            .into_any_element()
    }

    fn render_mic_stream_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let active_preset = self.mic_config.matching_preset();
        let source_options: Vec<(String, String)> =
            AUDIO_SOURCES.iter().map(|(id, label, hint)| (format!("{label} — {hint}"), (*id).to_string())).collect();
        let pick_source = picker(cx, |app, value, _, _| {
            app.mic_config.audio_source = value;
            app.save_mic_config();
        });
        let codec_ignored = self.mic_config.audio_codec == "raw" || self.mic_config.audio_codec == "flac";

        let presets_row = h_flex().gap_1p5().flex_wrap().children(MIC_PRESETS.iter().map(|preset| {
            let selected = active_preset == Some(preset.id);
            let id = preset.id;
            let mut btn = Button::new(gpui_kit::ElementId::Name(format!("mic-preset-{id}").into()))
                .small()
                .label(preset.label)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.apply_mic_preset(id, window, cx);
                }));
            if selected {
                btn = btn.primary();
            } else {
                btn = btn.outline();
            }
            btn
        }));

        let codec_row = h_flex().gap_1p5().flex_wrap().children(AUDIO_CODECS.iter().map(|(id, label)| {
            let selected = self.mic_config.audio_codec == *id;
            let codec_id = *id;
            let mut btn = Button::new(gpui_kit::ElementId::Name(format!("mic-codec-{codec_id}").into()))
                .small()
                .label(*label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.mic_config.audio_codec = codec_id.to_string();
                    this.save_mic_config();
                    cx.notify();
                }));
            if selected {
                btn = btn.primary();
            } else {
                btn = btn.outline();
            }
            btn
        }));

        let bitrate_row = h_flex()
            .gap_1()
            .flex_wrap()
            .children(BITRATE_PRESETS_KBPS.iter().map(|&kbps| {
                let bps = kbps * 1_000;
                let selected = !codec_ignored && self.mic_config.audio_bit_rate == bps;
                let mut btn = Button::new(gpui_kit::ElementId::Name(format!("mic-br-{kbps}").into()))
                    .xsmall()
                    .label(format!("{kbps}k"))
                    .disabled(codec_ignored)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.mic_config.audio_bit_rate = bps;
                        this.save_mic_config();
                        cx.notify();
                    }));
                if selected {
                    btn = btn.primary();
                } else {
                    btn = btn.outline();
                }
                btn
            }))
            .when(codec_ignored, |el| el.child(hint(&p, "Bit rate ignored for RAW / FLAC")));

        let buffer_pills = BUFFER_PRESETS_MS.iter().map(|&ms| {
            let selected = self.mic_config.audio_buffer == ms;
            let mut btn = Button::new(gpui_kit::ElementId::Name(format!("mic-buf-{ms}").into()))
                .xsmall()
                .label(format!("{ms}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.mic_config.audio_buffer = ms;
                    this.save_mic_config();
                    let input = this.inputs.mic_buffer.clone();
                    this.set_input(&input, &ms.to_string(), window, cx);
                    cx.notify();
                }));
            if selected {
                btn = btn.primary();
            } else {
                btn = btn.outline();
            }
            btn
        });

        let out_buffer_pills = OUT_BUFFER_PRESETS_MS.iter().map(|&ms| {
            let selected = self.mic_config.audio_output_buffer == ms;
            let mut btn = Button::new(gpui_kit::ElementId::Name(format!("mic-obuf-{ms}").into()))
                .xsmall()
                .label(format!("{ms}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.mic_config.audio_output_buffer = ms;
                    this.save_mic_config();
                    let input = this.inputs.mic_output_buffer.clone();
                    this.set_input(&input, &ms.to_string(), window, cx);
                    cx.notify();
                }));
            if selected {
                btn = btn.primary();
            } else {
                btn = btn.outline();
            }
            btn
        });

        let switches = h_flex()
            .gap_4()
            .flex_wrap()
            .child(
                Switch::new("mic-no-window")
                    .label("Audio only (--no-window)")
                    .checked(self.mic_config.no_window)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.mic_config.no_window = *on;
                        this.save_mic_config();
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("mic-require")
                    .label("Strict audio (--require-audio)")
                    .checked(self.mic_config.require_audio)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.mic_config.require_audio = *on;
                        this.save_mic_config();
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("mic-awake")
                    .label("Keep awake (--stay-awake)")
                    .checked(self.mic_config.stay_awake)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.mic_config.stay_awake = *on;
                        this.save_mic_config();
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("mic-screen-off")
                    .label("Turn screen off (--turn-screen-off)")
                    .checked(self.mic_config.turn_screen_off)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.mic_config.turn_screen_off = *on;
                        this.save_mic_config();
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("mic-dup")
                    .label("Duplicate to phone speaker (--audio-dup)")
                    .checked(self.mic_config.audio_dup)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.mic_config.audio_dup = *on;
                        this.save_mic_config();
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("mic-power-off")
                    .label("Power off on close")
                    .checked(self.mic_config.power_off_on_close)
                    .on_change(cx.listener(|this, on: &bool, _, cx| {
                        this.mic_config.power_off_on_close = *on;
                        this.save_mic_config();
                        cx.notify();
                    })),
            );

        card(&p)
            .child(section_heading(&p, IconName::SlidersHorizontal, "Latency Presets & Stream Settings"))
            .child(row(&p, "Quick presets", presets_row))
            .child(row(
                &p,
                "Audio source",
                select_with_icon(
                    "mic-source-select",
                    IconName::Mic,
                    source_options,
                    &self.mic_config.audio_source,
                    "Microphone",
                    false,
                    pick_source,
                ),
            ))
            .child(row(&p, "Codec", codec_row))
            .child(row(&p, "Bit rate (kbps)", bitrate_row))
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(div().text_xs().text_color(p.text_dim).child("Device buffer (ms)"))
                            .child(div().w(px(64.0)).child(Input::new(&self.inputs.mic_buffer).small()))
                            .children(buffer_pills),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(div().text_xs().text_color(p.text_dim).child("Host output buffer (ms)"))
                            .child(div().w(px(64.0)).child(Input::new(&self.inputs.mic_output_buffer).small()))
                            .children(out_buffer_pills),
                    ),
            )
            .child(switches)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(p.text_dim).child("Record (--record)"))
                    .child(div().flex_1().min_w(px(220.0)).child(Input::new(&self.inputs.mic_record_file).small()))
                    .child(
                        Button::new("mic-record-auto")
                            .xsmall()
                            .outline()
                            .icon(IconName::Disc)
                            .label("Auto path")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.fill_auto_record_path(window, cx);
                            })),
                    )
                    .when(self.mic_config.record_file.is_some(), |el| {
                        el.child(Button::new("mic-record-clear").xsmall().ghost().label("Clear").on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.mic_config.record_file = None;
                                this.save_mic_config();
                                let input = this.inputs.mic_record_file.clone();
                                this.set_input(&input, "", window, cx);
                                cx.notify();
                            },
                        )))
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_xs().text_color(p.text_dim).child("Extra flags"))
                    .child(div().flex_1().child(Input::new(&self.inputs.mic_extra_args).small())),
            )
            .into_any_element()
    }

    fn render_mic_output_card(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let auto_sar = self.mic_config.use_virtual_mic && self.sar_available == Some(true);
        let mut output_options = vec![("Windows Default Playback Device".to_string(), String::new())];
        for dev in &self.audio_render_devices {
            output_options.push((dev.clone(), dev.clone()));
        }
        let current_out = self.mic_config.output_device.as_deref().unwrap_or("");
        let pick_out = picker(cx, |app, value, window, cx| {
            app.route_mic_output(value, window, cx);
        });

        let vol_pills = VOLUME_PRESETS.iter().map(|&v| {
            let selected = !self.mic_config.mute && self.mic_config.volume == v;
            let mut btn = Button::new(gpui_kit::ElementId::Name(format!("mic-vol-{v}").into()))
                .xsmall()
                .label(format!("{v}%"))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.mic_config.mute = false;
                    this.set_mic_volume_value(v, window, cx);
                }));
            if selected {
                btn = btn.primary();
            } else {
                btn = btn.outline();
            }
            btn
        });

        card(&p)
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_heading(&p, IconName::Volume2, "Host Volume, Output Routing & Windows Mixer"))
                    .child(
                        Button::new("mic-open-mixer")
                            .xsmall()
                            .outline()
                            .icon(IconName::ExternalLink)
                            .label("Open Windows Volume Mixer")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_volume_mixer(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2p5()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Button::new("mic-mute")
                            .small()
                            .outline()
                            .toggled(self.mic_config.mute)
                            .icon(if self.mic_config.mute { IconName::VolumeX } else { IconName::Volume2 })
                            .tooltip("Mute / unmute stream (WASAPI)")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.mic_config.mute = !this.mic_config.mute;
                                this.save_mic_config();
                                this.push_live_mic_volume(window, cx);
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().min_w(px(160.0)).child(Slider::new(&self.mic_volume_slider).horizontal()))
                    .child(chip(
                        if self.mic_config.mute { theme::rose() } else { p.accent },
                        if self.mic_config.mute { "Muted".into() } else { format!("{}%", self.mic_config.volume) },
                    ))
                    .children(vol_pills),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_xs().text_color(p.text_dim).child("Output device"))
                    .child(select_opt(
                        "mic-output-select",
                        output_options,
                        current_out,
                        "Windows Default Playback Device",
                        auto_sar,
                        pick_out,
                    ))
                    .child(
                        Switch::new("mic-show-all-dev")
                            .label("Show all devices")
                            .checked(self.audio_show_all_devices)
                            .on_change(cx.listener(|this, on: &bool, window, cx| {
                                this.audio_show_all_devices = *on;
                                this.refresh_audio_environment(window, cx);
                                cx.notify();
                            })),
                    )
                    .when(auto_sar, |el| {
                        el.child(hint(
                            &p,
                            "Auto-routing to SAR virtual mic (turn off Auto-route above to pick a manual device).",
                        ))
                    }),
            )
            .into_any_element()
    }
}
