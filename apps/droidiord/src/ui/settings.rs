//! Settings tab: appearance, tools, updates and lanes, install, data, diagnostics.

use super::widgets::{card, chip, hint, picker, row, section_heading, select, select_opt};
use crate::app::DroidApp;
use crate::theme::{self, THEMES, alpha, hex};
use crate::updates::UpdatePhase;
use droidiord_core::backup;
use droidiord_core::hotkeys::Hotkey;
use droidiord_core::store::Store;
use droidiord_update::{LANES_FOR_PEOPLE, lane_label, lane_name};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use std::time::Duration;

/// scrcpy's own window shortcuts (MOD = left Alt or left Super by default).
const SCRCPY_SHORTCUTS: [(&str, &str); 16] = [
    ("MOD+f", "Fullscreen"),
    ("MOD+w", "Resize to remove black borders"),
    ("MOD+g", "Resize to 1:1 pixels"),
    ("MOD+←/→", "Rotate display"),
    ("MOD+h", "Home"),
    ("MOD+b", "Back"),
    ("MOD+s", "Recent apps"),
    ("MOD+p", "Power"),
    ("MOD+o", "Turn device screen off, keep mirroring"),
    ("MOD+r", "Rotate device"),
    ("MOD+↑/↓", "Volume up / down"),
    ("MOD+n", "Expand notifications"),
    ("MOD+c / MOD+v", "Copy device clipboard / paste computer clipboard"),
    ("MOD+i", "FPS counter"),
    ("MOD+z", "Pause / resume video"),
    ("Ctrl+drag", "Pinch to zoom, rotate"),
];

/// DroiDiorD's own shortcuts.
const APP_SHORTCUTS: [(&str, &str); 20] = [
    ("Ctrl+Shift+M", "Start mirroring the selected device"),
    ("Ctrl+Shift+X", "Stop mirroring the selected device"),
    ("Ctrl+Shift+S", "Screenshot of the selected device"),
    ("Ctrl+K / Ctrl+Shift+P", "Command palette"),
    ("Ctrl+B", "Toggle device sidebar"),
    ("Ctrl+1–7", "Switch tabs"),
    ("Ctrl+Shift+D", "Toggle desktop mode"),
    ("Alt+`", "Next desktop window"),
    ("Alt+Shift+←/→", "Snap front desktop window left / right"),
    ("Alt+Shift+↑", "Maximize front desktop window"),
    ("Alt+Shift+↓", "Restore or minimize front desktop window"),
    ("Alt+C", "Copy screen text with OCR in phone window"),
    ("Alt+R", "Reset OCR scroll-merge buffer in phone window"),
    ("Alt+K", "Cycle gaming keymap overlay in phone window"),
    ("Ctrl+Alt+Shift+G", "Exit Ghost click-through mode (global)"),
    ("Ctrl+Alt+Shift+N", "Switch to next connected Android device (global)"),
    ("Ctrl+Wheel", "Pinch to zoom in phone window"),
    ("Ctrl+`", "Open or hide the log dock"),
    ("Ctrl+,", "Settings"),
    ("Esc", "Close active overlay, menu, or dialog"),
];

impl DroidApp {
    fn export_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match backup::export(&self.store, &self.config).and_then(|b| Ok(serde_json::to_string_pretty(&b)?)) {
            Ok(json) => self.save_text_file(&backup::file_name(), json, window, cx),
            Err(e) => self.error(window, cx, format!("Backup failed: {e}")),
        }
    }

    fn sync_profile_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile = self.selected.as_deref().and_then(|s| self.profiles.get(s)).cloned();
        if let Some(preset_id) = profile
            .as_ref()
            .and_then(|p| p.default_preset_id.as_ref())
            .filter(|id| self.presets.iter().any(|p| &p.id == *id))
            .cloned()
        {
            self.selected_preset = Some(preset_id);
            self.preset_dirty = false;
        } else if self.selected_preset.as_deref().is_some_and(|id| !self.presets.iter().any(|p| p.id == id)) {
            self.selected_preset = None;
            self.preset_dirty = false;
        }
        let alias = profile.as_ref().and_then(|p| p.alias.clone()).unwrap_or_default();
        let encoder = profile
            .as_ref()
            .and_then(|p| p.config_overrides.as_ref())
            .and_then(|o| o.video_encoder.clone())
            .unwrap_or_default();
        let alias_input = self.inputs.alias.clone();
        let encoder_input = self.inputs.encoder_override.clone();
        self.set_input(&alias_input, &alias, window, cx);
        self.set_input(&encoder_input, &encoder, window, cx);
    }

    fn import_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(format!("Restore a {} or OMEGUI backup", brand::NAME).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |app, window, cx| {
                let store = app.store.clone();
                let core = app.core.clone();
                app.run_busy(
                    "data-import",
                    window,
                    cx,
                    async move {
                        core.spawn_blocking(move || {
                            let text = std::fs::read_to_string(&path)?;
                            let b = backup::parse(&text)?;
                            let report = backup::restore(&store, &b)?;
                            Ok::<_, droidiord_core::Error>((b, report))
                        })
                        .await
                        .map_err(|e| droidiord_core::Error::other(format!("restore task failed: {e}")))?
                    },
                    |app, result, window, cx| match result {
                        Ok((b, report)) => {
                            app.reload_presets();
                            app.profiles = app.store.profiles().unwrap_or_default();
                            app.shell = app.store.shell_for(app.selected.as_deref());
                            if let Some(config) = b.active_config {
                                app.load_config(config, window, cx);
                            }
                            app.sync_profile_ui(window, cx);
                            app.success(window, cx, report.summary());
                        }
                        Err(e) => app.error(window, cx, format!("Restore failed: {e}")),
                    },
                );
            });
        })
        .detach();
    }

    fn import_omegui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.omegui_db_path.clone().or_else(Store::omegui_database_path) else {
            self.warn(window, cx, "No OMEGUI database was found on this computer.");
            return;
        };
        let store = self.store.clone();
        let core = self.core.clone();
        self.run_busy(
            "data-import",
            window,
            cx,
            async move {
                core.spawn_blocking(move || store.import_omegui(&path))
                    .await
                    .map_err(|e| droidiord_core::Error::other(format!("import task failed: {e}")))?
            },
            |app, result, window, cx| match result {
                Ok(r) => {
                    app.reload_presets();
                    app.profiles = app.store.profiles().unwrap_or_default();
                    app.history = app.store.history(15).unwrap_or_default();
                    app.shell = app.store.shell_for(app.selected.as_deref());
                    app.sync_profile_ui(window, cx);
                    app.success(
                        window,
                        cx,
                        format!(
                            "Imported from OMEGUI: {} presets, {} profiles, {} history entries, {} desktop layouts.",
                            r.presets, r.profiles, r.history, r.shells
                        ),
                    );
                }
                Err(e) => app.error(window, cx, format!("Import failed: {e}")),
            },
        );
    }

    pub(crate) fn apply_bin_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.input_text(&self.inputs.bin_dir, cx);
        let value = (!dir.is_empty()).then_some(dir);
        droidiord_core::scrcpy::set_custom_bin_dir(value.clone());
        let _ = self.store.set_setting("bin_dir", &value);
        self.refresh_tools(window, cx);
        self.check_tools_update(false, window, cx);
        self.refresh_devices(window, cx);
    }

    fn browse_bin_path(&mut self, pick_file: bool, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: pick_file,
            directories: !pick_file,
            multiple: false,
            prompt: Some(if pick_file {
                "Select scrcpy executable (scrcpy.exe)".into()
            } else {
                "Select folder containing scrcpy and adb".into()
            }),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let text = path.display().to_string();
            let _ = this.update_in(cx, |app, window, cx| {
                let input = app.inputs.bin_dir.clone();
                app.set_input(&input, &text, window, cx);
                app.apply_bin_dir(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn reset_bin_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.inputs.bin_dir.clone();
        self.set_input(&input, "", window, cx);
        self.apply_bin_dir(window, cx);
        cx.notify();
    }

    pub(crate) fn run_doctor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let devices = self.devices.clone();
        self.run_busy(
            "doctor",
            window,
            cx,
            async move { Ok::<_, droidiord_core::Error>(droidiord_core::system::run_doctor(&devices).await) },
            |app, result, _, _| {
                if let Ok(checks) = result {
                    app.doctor_checks = Some(checks);
                }
            },
        );
    }

    pub(crate) fn run_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let program = self.console_program;
        let args: Vec<String> = droidiord_core::scrcpy::tokenize(&self.input_text(&self.inputs.console_args, cx));
        self.run_busy(
            "console",
            window,
            cx,
            async move {
                tokio::time::timeout(Duration::from_secs(30), droidiord_core::system::run_command(program, &args))
                    .await
                    .map_err(|_| droidiord_core::Error::other("Command timed out after 30 s."))?
            },
            |app, result, window, cx| match result {
                Ok(out) => app.console_output = Some(out),
                Err(e) => app.error(window, cx, e.to_string()),
            },
        );
    }

    pub(crate) fn render_settings(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        Self::scroll_column("settings-scroll")
            .child(self.render_appearance(cx))
            .child(self.render_tools(cx))
            .child(self.render_updates(cx))
            .child(self.render_data(cx))
            .child(self.render_diagnostics(cx))
            .child(self.render_shortcuts(cx))
    }

    fn render_appearance(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let current = theme::current_id(cx);
        let mut swatches = div().flex().flex_wrap().gap_2();
        for t in THEMES {
            let selected = t.id == current;
            swatches = swatches.child(
                v_flex()
                    .id(gpui_kit::ElementId::Name(format!("theme-{}", t.id).into()))
                    .w(px(148.0))
                    .overflow_hidden()
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .bg(hex(t.surface))
                    .border_2()
                    .border_color(if selected { hex(t.accent) } else { hex(t.border) })
                    .hover(|s| s.border_color(hex(t.accent)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        theme::apply(t.id, cx);
                        let _ = this.store.set_setting("theme", t.id);
                        cx.notify();
                    }))
                    .child(
                        // Mini window preview strip showing bg, surface, and accent bar.
                        v_flex()
                            .h(px(40.0))
                            .bg(hex(t.bg))
                            .border_b_1()
                            .border_color(hex(t.border))
                            .child(
                                h_flex()
                                    .h(px(10.0))
                                    .px_1p5()
                                    .gap_1()
                                    .items_center()
                                    .bg(hex(t.surface2))
                                    .child(div().w(px(18.0)).h(px(3.0)).rounded(px(2.0)).bg(hex(t.accent)))
                                    .child(div().w(px(10.0)).h(px(3.0)).rounded(px(2.0)).bg(hex(t.accent2))),
                            )
                            .child(
                                h_flex()
                                    .flex_1()
                                    .p_1p5()
                                    .gap_1()
                                    .child(div().w(px(24.0)).h_full().rounded(px(3.0)).bg(hex(t.surface)))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(2.0))
                                            .child(div().h(px(5.0)).w_full().rounded(px(2.0)).bg(hex(t.surface2)))
                                            .child(div().h(px(5.0)).w(px(42.0)).rounded(px(2.0)).bg(hex(t.accent))),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .px_2()
                            .py_1p5()
                            .gap_1()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hex(t.text))
                                    .truncate()
                                    .child(t.name),
                            )
                            .when(selected, |el| {
                                el.child(Icon::new(IconName::Check).xsmall().text_color(hex(t.accent)))
                            }),
                    ),
            );
        }
        card(&p).child(section_heading(&p, IconName::Palette, "Appearance")).child(swatches)
    }

    fn render_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let tool = |name: &str, info: &Option<droidiord_core::system::ToolInfo>| -> AnyElement {
            match info {
                None => row(&p, name.to_string(), chip(p.text_dim, "checking…")).into_any_element(),
                Some(i) if i.found => v_flex()
                    .child(row(
                        &p,
                        name.to_string(),
                        h_flex()
                            .gap_1p5()
                            .when_some(i.source, |el, src| {
                                let color = if src == droidiord_core::scrcpy::BinarySource::Custom {
                                    theme::sky()
                                } else {
                                    p.text_dim
                                };
                                el.child(chip(color, src.label()))
                            })
                            .child(chip(theme::emerald(), i.version.clone().unwrap_or_else(|| "found".into()))),
                    ))
                    .children(i.path.clone().map(|path| hint(&p, path)))
                    .into_any_element(),
                Some(_) => row(&p, name.to_string(), chip(theme::rose(), "missing")).into_any_element(),
            }
        };
        let custom_active = droidiord_core::scrcpy::custom_bin_dir().is_some();
        let update_badge: Option<AnyElement> = self.tools_update.as_ref().map(|u| {
            if u.update_available {
                let cur = u.current.as_deref().unwrap_or("missing");
                chip(theme::sky(), format!("Update available: {cur} → {}", u.latest)).into_any_element()
            } else {
                chip(theme::emerald(), format!("Up to date ({})", u.latest)).into_any_element()
            }
        });
        card(&p)
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .flex_wrap()
                    .child(section_heading(&p, IconName::Wrench, "scrcpy, adb & SAR"))
                    .children(update_badge),
            )
            .child(tool("scrcpy", &self.scrcpy_info))
            .child(tool("adb", &self.adb_info))
            .when_some(self.download.clone(), |el, (stage, percent)| {
                el.child(
                    v_flex()
                        .gap_1()
                        .child(hint(&p, format!("{stage} {percent}%")))
                        .child(Progress::new("tools-dl").value(f32::from(percent))),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("tools-install")
                            .small()
                            .primary()
                            .icon(IconName::Download)
                            .label("Install / update scrcpy + adb")
                            .loading(self.is_busy("tools"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.install_tools(window, cx))),
                    )
                    .child(
                        Button::new("tools-check-upd")
                            .small()
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label("Check for updates")
                            .loading(self.is_busy("tools-check"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.refresh_tools(window, cx);
                                this.check_tools_update(false, window, cx);
                                #[cfg(windows)]
                                this.check_sar_update(window, cx);
                            })),
                    )
                    .child(
                        Switch::new("tools-auto-upd")
                            .label("Auto-update managed scrcpy on start")
                            .checked(self.auto_update_scrcpy)
                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                this.auto_update_scrcpy = *on;
                                let _ = this.store.set_setting("tools.auto_update_scrcpy", on);
                                cx.notify();
                            })),
                    ),
            )
            .when(custom_active, |el| {
                el.child(hint(
                    &p,
                    "A custom path is active and overrides the managed install until cleared with Reset.",
                ))
            })
            .child(hint(
                &p,
                format!(
                    "Downloads the official static build from GitHub (checked against SHA256SUMS.txt) into {}'s data folder.",
                    brand::NAME
                ),
            ))
            .child(
                v_flex()
                    .gap_1()
                    .child(hint(&p, "Custom folder or direct path to scrcpy.exe (empty = managed install, then PATH):"))
                    .child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(div().flex_1().min_w(px(220.0)).child(Input::new(&self.inputs.bin_dir).small()))
                            .child(
                                Button::new("bin-pick-exe")
                                    .small()
                                    .outline()
                                    .icon(IconName::File)
                                    .label("Browse scrcpy…")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.browse_bin_path(true, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("bin-pick-dir")
                                    .small()
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .label("Browse folder…")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.browse_bin_path(false, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("bin-dir-save").small().primary().label("Apply").on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| {
                                        this.apply_bin_dir(window, cx);
                                    },
                                )),
                            )
                            .when(custom_active, |el| {
                                el.child(Button::new("bin-dir-reset").small().ghost().label("Reset").on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.reset_bin_dir(window, cx);
                                    }),
                                ))
                            }),
                    ),
            )
            .child(self.render_tools_sar_section(cx))
    }

    fn render_tools_sar_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let badge = match (self.sar_available, self.sar_version.as_deref(), self.sar_update.as_ref()) {
            (Some(true), Some(v), Some(u)) if u.update_available => {
                chip(theme::amber(), format!("v{v} → v{}", u.latest_version))
            }
            (Some(true), Some(v), _) => chip(theme::emerald(), format!("v{v} ready")),
            (Some(true), None, _) => chip(theme::emerald(), "installed"),
            (Some(false), _, Some(u)) => chip(theme::amber(), format!("not installed (latest v{})", u.latest_version)),
            (Some(false), _, None) => chip(theme::amber(), "not installed"),
            (None, _, _) => chip(p.text_dim, "checking…"),
        };
        let needs_install = self.sar_available == Some(false);
        let has_update = self.sar_update.as_ref().is_some_and(|u| u.update_available);
        let action_label = match self.sar_update.as_ref() {
            Some(u) if needs_install => format!("Install SAR v{}", u.latest_version),
            Some(u) if u.update_available => format!("Update SAR v{}", u.latest_version),
            Some(u) => format!("Reinstall SAR v{}", u.latest_version),
            None if needs_install => "Install SAR driver".to_string(),
            None => "Install / update SAR".to_string(),
        };
        v_flex()
            .gap_1p5()
            .pt_2()
            .border_t_1()
            .border_color(p.border)
            .child(row(&p, "Synchronous Audio Router (virtual mic)", badge))
            .when_some(self.sar_download.clone(), |el, (stage, percent)| {
                el.child(
                    v_flex()
                        .gap_1()
                        .child(hint(&p, format!("SAR: {stage} {percent}%")))
                        .child(Progress::new("settings-sar-dl").value(f32::from(percent))),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("settings-sar-install")
                            .small()
                            .icon(IconName::Download)
                            .label(action_label)
                            .loading(self.is_busy("sar-install"))
                            .when(needs_install || has_update, |b| b.primary())
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                #[cfg(windows)]
                                this.install_or_update_sar(window, cx);
                            })),
                    )
                    .child(
                        Button::new("settings-sar-check")
                            .small()
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .label("Check")
                            .loading(self.is_busy("sar-check"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                #[cfg(windows)]
                                this.check_sar_update(window, cx);
                            })),
                    ),
            )
            .child(hint(
                &p,
                "Official WHCP-signed Windows 10 2004+ / 11 driver (SHA-256 verified, Secure Boot compatible).",
            ))
            .into_any_element()
    }

    fn render_updates(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let lane = self.lane();
        let lanes: Vec<(String, String)> =
            LANES_FOR_PEOPLE.iter().map(|l| (format!("{}: {}", lane_name(l), lane_label(l)), l.to_string())).collect();
        let set_lane = picker(cx, |app, lane, window, cx| {
            app.set_lane(lane);
            app.check_updates(window, cx);
        });

        let status: AnyElement = match &self.update {
            UpdatePhase::NotChecked => hint(&p, "Not checked yet.").into_any_element(),
            UpdatePhase::Checking => hint(&p, format!("Checking the {} lane…", lane_name(lane))).into_any_element(),
            UpdatePhase::Failed(e) => div().text_xs().text_color(theme::rose()).child(e.clone()).into_any_element(),
            UpdatePhase::UpToDate => {
                div().text_xs().text_color(theme::emerald()).child("Up to date.").into_any_element()
            }
            UpdatePhase::LocalBuild(m) => hint(
                &p,
                format!(
                    "This is a local build; it does not update itself. Newest {}: {} ({}).",
                    lane_name(lane),
                    m.version,
                    m.short_commit()
                ),
            )
            .into_any_element(),
            UpdatePhase::Older(m) => {
                let manifest = m.clone();
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(hint(
                        &p,
                        format!(
                            "The {} lane offers an older build ({} · {}).",
                            lane_name(lane),
                            m.version,
                            m.short_commit()
                        ),
                    ))
                    .child(Button::new("upd-switch-older").small().label("Switch to this build").on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| this.download_update(manifest.clone(), window, cx),
                    )))
                    .into_any_element()
            }
            UpdatePhase::NoBuildForThisComputer => {
                hint(&p, format!("The {} lane has no build for {}.", lane_name(lane), self.build.target))
                    .into_any_element()
            }
            UpdatePhase::Available(m) => {
                let manifest = m.clone();
                h_flex()
                    .gap_2()
                    .child(div().text_xs().child(format!("Version {} ({}) is available.", m.version, m.short_commit())))
                    .child(Button::new("upd-download").small().primary().label("Download").on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| this.download_update(manifest.clone(), window, cx),
                    )))
                    .into_any_element()
            }
            UpdatePhase::Downloading { done, total } => {
                let percent = if *total == 0 { 0.0 } else { (*done as f32 / *total as f32 * 100.0).min(100.0) };
                v_flex()
                    .gap_1()
                    .child(hint(&p, format!("Downloading… {:.0}%", percent)))
                    .child(Progress::new("upd-progress").value(percent))
                    .into_any_element()
            }
            UpdatePhase::Ready(staged) => {
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::emerald())
                            .child(format!("Version {} is ready.", staged.manifest.version)),
                    )
                    .child(
                        Button::new("upd-restart").small().primary().label("Restart to update").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.restart_to_update(window, cx)),
                        ),
                    )
                    .into_any_element()
            }
            UpdatePhase::Installing => hint(&p, "Updating…").into_any_element(),
        };

        let installed = self.is_installed_copy();
        let lane_busy = matches!(self.update, UpdatePhase::Downloading { .. } | UpdatePhase::Installing);
        card(&p)
            .child(section_heading(&p, IconName::Download, "Updates"))
            .child(row(&p, "This build", div().text_xs().child(crate::build_info::describe(&self.build))))
            .child(row(&p, "Lane", select_opt("lane", lanes, lane, "Default", lane_busy, set_lane)))
            .child(status)
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("upd-check").small().label("Check now").disabled(matches!(self.update, UpdatePhase::Checking | UpdatePhase::Downloading { .. } | UpdatePhase::Installing)).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.check_updates(window, cx))))
                    .child(Switch::new("upd-on-start").label("Check at start").checked(self.update_settings.check_on_start).on_change(cx.listener(|this, v: &bool, _, cx| {
                        this.update_settings.check_on_start = *v;
                        this.save_update_settings();
                        cx.notify();
                    })))
                    .child(Switch::new("upd-background").label("Download in background").checked(self.update_settings.download_in_background).on_change(cx.listener(|this, v: &bool, _, cx| {
                        this.update_settings.download_in_background = *v;
                        this.save_update_settings();
                        cx.notify();
                    }))),
            )
            .child(hint(&p, "Every download must match the lane manifest's SHA-256 and carry a release signature from a key built into this app; otherwise it is refused."))
            .child(div().h(px(1.0)).bg(p.border))
            .child(row(
                &p,
                if installed { "Installed for this user" } else { "Running from this folder" },
                Button::new("install-here")
                    .small()
                    .label("Install on this computer")
                    .loading(self.is_busy("install"))
                    .disabled(installed)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.install_here(window, cx))),
            ))
            .child(hint(&p, format!("Per-user, no administrator rights: {}", droidiord_update::install::default_install_dir().display())))
    }

    fn render_data(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let omegui = self.omegui_db_path.is_some();
        let data_dir = self.cached_data_dir.clone();
        let importing = self.is_busy("data-import");
        card(&p)
            .child(section_heading(&p, IconName::HardDrive, "Data"))
            .child(hint(
                &p,
                format!(
                    "Folder: {}{}",
                    data_dir.display(),
                    if droidiord_core::portable::is_portable() { " (portable)" } else { "" }
                ),
            ))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("data-backup")
                            .small()
                            .label("Back up settings…")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.export_backup(window, cx))),
                    )
                    .child(
                        Button::new("data-restore")
                            .small()
                            .label("Restore…")
                            .loading(importing)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.import_backup(window, cx))),
                    )
                    .child(
                        Button::new("data-open")
                            .small()
                            .ghost()
                            .label("Open data folder")
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_with_system(&data_dir))),
                    )
                    .child(Button::new("data-pictures").small().ghost().label("Open screenshots").on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| {
                            cx.open_with_system(&droidiord_core::paths::pictures_dir())
                        }),
                    ))
                    .when(omegui, |el| {
                        el.child(
                            Button::new("data-omegui")
                                .small()
                                .primary()
                                .label("Import from OMEGUI")
                                .loading(importing)
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| this.import_omegui(window, cx)),
                                ),
                        )
                    }),
            )
            .child(hint(&p, "Backups use OMEGUI's format, so OMEGUI backups restore here too."))
    }

    fn render_doctor_checks(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        use droidiord_core::system::DoctorLevel;
        let p = theme::palette(cx);
        let checks = self.doctor_checks.as_ref()?;
        let mut list = v_flex()
            .gap_1p5()
            .p_2()
            .rounded(px(8.0))
            .bg(alpha(gpui_kit::black(), 0.25))
            .border_1()
            .border_color(alpha(p.border, 0.8));
        for c in checks {
            let (icon, color) = match c.level {
                DoctorLevel::Ok => (IconName::CircleCheck, theme::emerald()),
                DoctorLevel::Warn => (IconName::TriangleAlert, theme::amber()),
                DoctorLevel::Fail => (IconName::CircleX, theme::rose()),
            };
            list = list.child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(div().pt(px(1.0)).flex_none().child(Icon::new(icon).xsmall().text_color(color)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.0))
                            .child(div().text_xs().text_color(p.text).child(c.title.clone()))
                            .when_some(c.hint.clone(), |el, h| el.child(hint(&p, h))),
                    ),
            );
        }
        Some(list)
    }

    fn render_diagnostics(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let programs = vec![("adb".to_string(), "adb".to_string()), ("scrcpy".to_string(), "scrcpy".to_string())];
        let set_program = picker(cx, |app, v, _, _| app.console_program = if v == "scrcpy" { "scrcpy" } else { "adb" });
        let mono = gpui_kit::component::ActiveTheme::theme(&**cx).mono_font_family.clone();
        let doctor_view = self.render_doctor_checks(cx);
        card(&p)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(section_heading(&p, IconName::Terminal, "Diagnostics console"))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Button::new("mcp-copy-config")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Bot)
                                    .label("Copy MCP config")
                                    .tooltip("Copy ready-to-paste mcpServers JSON for AI coding assistants (--mcp --readonly)")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let exe = std::env::current_exe()
                                            .map(|p| p.display().to_string())
                                            .unwrap_or_else(|_| brand::SLUG.to_string());
                                        let cfg = serde_json::json!({
                                            "mcpServers": {
                                                brand::SLUG: {
                                                    "command": exe,
                                                    "args": ["--mcp", "--readonly"]
                                                }
                                            }
                                        });
                                        let json = serde_json::to_string_pretty(&cfg).unwrap_or_default();
                                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(json));
                                        this.success(
                                            window,
                                            cx,
                                            "Copied read-only MCP config. Remove \"--readonly\" to allow device control.",
                                        );
                                    })),
                            )
                            .child(
                                Button::new("doctor-copy")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::ClipboardCopy)
                                    .label("Copy redacted report")
                                    .tooltip("Copy OS, build, and Doctor report with paths, IPs, and serials scrubbed")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let mut raw = format!(
                                            "{} {}\nOS: {} ({})\n",
                                            brand::NAME,
                                            crate::build_info::describe(&this.build),
                                            std::env::consts::OS,
                                            std::env::consts::ARCH
                                        );
                                        if let Some(checks) = &this.doctor_checks {
                                            raw.push('\n');
                                            raw.push_str(&droidiord_core::system::format_doctor_report(checks));
                                        }
                                        let serials: Vec<String> =
                                            this.devices.iter().map(|d| d.serial.clone()).collect();
                                        let clean = droidiord_core::system::redact_diagnostics(&raw, &serials);
                                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(clean));
                                        this.success(
                                            window,
                                            cx,
                                            "Copied privacy-redacted diagnostics report to clipboard.",
                                        );
                                    })),
                            )
                            .child(
                                Button::new("doctor-run")
                                    .xsmall()
                                    .icon(IconName::Stethoscope)
                                    .label("Run Doctor")
                                    .loading(self.is_busy("doctor"))
                                    .tooltip(
                                        "Check scrcpy, Platform Tools, adb port 5037, data folder, and connected devices",
                                    )
                                    .on_click(
                                        cx.listener(|this, _: &ClickEvent, window, cx| this.run_doctor(window, cx)),
                                    ),
                            ),
                    ),
            )
            .children(doctor_view)
            .child(
                h_flex()
                    .gap_2()
                    .child(select("console-program", programs, self.console_program, set_program))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.inputs.console_args)
                                .small()
                                .prefix(Icon::new(IconName::Terminal).xsmall())
                                .cleanable(true),
                        ),
                    )
                    .child(
                        Button::new("console-run")
                            .small()
                            .primary()
                            .icon(IconName::Play)
                            .label("Run")
                            .loading(self.is_busy("console"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.run_console(window, cx))),
                    )
                    .child(Button::new("console-kill").small().danger().label("Restart adb").on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.confirm(
                                window,
                                cx,
                                "Restart the adb server?".to_string(),
                                "Active mirror sessions and file copies will disconnect while adb restarts."
                                    .to_string(),
                                "Restart",
                                |app, window, cx| {
                                    app.run(window, cx, droidiord_core::adb::kill_server(), |app, _, window, cx| {
                                        app.info(window, cx, "adb server stopped; it restarts on the next command.");
                                        app.refresh_devices(window, cx);
                                    });
                                },
                            );
                        },
                    ))),
            )
            .child(hint(&p, "Runs only the managed adb or scrcpy, never another program."))
            .when_some(self.console_output.clone(), |el, out| {
                el.child(
                    v_flex()
                        .id("console-output")
                        .max_h(px(260.0))
                        .overflow_y_scroll()
                        .gap_1()
                        .p_2()
                        .rounded(px(8.0))
                        .bg(alpha(gpui_kit::black(), 0.4))
                        .text_xs()
                        .font_family(mono)
                        .child(div().text_color(p.text_dim).child(format!(
                            "exit code: {}",
                            out.code.map(|c| c.to_string()).unwrap_or_else(|| "none".into())
                        )))
                        .when(!out.stdout.is_empty(), |el| {
                            el.child(div().text_color(theme::emerald()).child(out.stdout.clone()))
                        })
                        .when(!out.stderr.is_empty(), |el| {
                            el.child(div().text_color(theme::rose()).child(out.stderr.clone()))
                        }),
                )
            })
    }

    fn render_shortcuts(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let list = |items: &[(&str, &str)]| {
            let mut col = v_flex().gap_1();
            for (keys, action) in items {
                col = col.child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(div().w(px(164.0)).flex_none().child(Kbd::label(keys.to_string())))
                        .child(div().text_xs().child(action.to_string())),
                );
            }
            col
        };
        let global: Vec<(String, &str)> = Hotkey::ALL.iter().map(|k| (k.keys(), k.label())).collect();
        let global: Vec<(&str, &str)> = global.iter().map(|(keys, label)| (keys.as_str(), *label)).collect();
        card(&p)
            .child(section_heading(&p, IconName::Keyboard, "Keyboard shortcuts"))
            .child(hint(&p, "Anywhere in Windows, even when another program has the focus:"))
            .child(list(&global))
            .child(hint(&p, format!("{} (window focused):", brand::NAME)))
            .child(list(&APP_SHORTCUTS))
            .child(hint(&p, "In a scrcpy window (MOD = left Alt or left Super):"))
            .child(list(&SCRCPY_SHORTCUTS))
    }
}
