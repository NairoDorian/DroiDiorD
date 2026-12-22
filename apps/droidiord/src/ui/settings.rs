//! Settings tab: appearance, tools, updates and lanes, install, data, diagnostics.

use super::widgets::{card, chip, heading, hint, picker, row, select};
use crate::app::DroidApp;
use crate::theme::{self, THEMES, alpha, hex};
use crate::updates::UpdatePhase;
use droidiord_core::backup;
use droidiord_core::hotkeys::Hotkey;
use droidiord_core::store::Store;
use droidiord_update::{LANES_FOR_PEOPLE, lane_label, lane_name};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};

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
const APP_SHORTCUTS: [(&str, &str); 5] = [
    ("Ctrl+Shift+M", "Start mirroring the selected device"),
    ("Ctrl+Shift+X", "Stop mirroring the selected device"),
    ("Ctrl+Shift+S", "Screenshot of the selected device"),
    ("Ctrl+`", "Open or hide the log dock"),
    ("Ctrl+,", "Settings"),
];

impl DroidApp {
    fn export_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match backup::export(&self.store, &self.config).and_then(|b| Ok(serde_json::to_string_pretty(&b)?)) {
            Ok(json) => self.save_text_file(&backup::file_name(), json, window, cx),
            Err(e) => self.error(window, cx, format!("Backup failed: {e}")),
        }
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
            let text = std::fs::read_to_string(&path);
            let _ = this.update_in(cx, |app, window, cx| {
                let result = text.map_err(droidiord_core::Error::from).and_then(|t| backup::parse(&t)).and_then(|b| {
                    let report = backup::restore(&app.store, &b)?;
                    Ok((b, report))
                });
                match result {
                    Ok((b, report)) => {
                        app.reload_presets();
                        app.profiles = app.store.profiles().unwrap_or_default();
                        app.shell = app.store.shell_for(app.selected.as_deref());
                        if let Some(config) = b.active_config {
                            app.load_config(config, window, cx);
                        }
                        app.success(window, cx, report.summary());
                    }
                    Err(e) => app.error(window, cx, format!("Restore failed: {e}")),
                }
            });
        })
        .detach();
    }

    fn import_omegui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = Store::omegui_database_path() else {
            self.warn(window, cx, "No OMEGUI database was found on this computer.");
            return;
        };
        match self.store.import_omegui(&path) {
            Ok(r) => {
                self.reload_presets();
                self.profiles = self.store.profiles().unwrap_or_default();
                self.history = self.store.history(15).unwrap_or_default();
                self.success(
                    window,
                    cx,
                    format!(
                        "Imported from OMEGUI: {} presets, {} profiles, {} history entries, {} desktop layouts.",
                        r.presets, r.profiles, r.history, r.shells
                    ),
                );
            }
            Err(e) => self.error(window, cx, format!("Import failed: {e}")),
        }
    }

    fn run_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let program = self.console_program;
        let args: Vec<String> = droidiord_core::scrcpy::tokenize(&self.input_text(&self.inputs.console_args, cx));
        self.run_busy(
            "console",
            window,
            cx,
            async move { droidiord_core::system::run_command(program, &args).await },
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
                    .w(px(130.0))
                    .gap_1()
                    .p_2()
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .bg(hex(t.surface))
                    .border_2()
                    .border_color(if selected { hex(t.accent) } else { hex(t.border) })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        theme::apply(t.id, cx);
                        let _ = this.store.set_setting("theme", t.id);
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(div().w(px(18.0)).h(px(18.0)).rounded(px(9.0)).bg(hex(t.accent)))
                            .child(div().w(px(18.0)).h(px(18.0)).rounded(px(9.0)).bg(hex(t.accent2)))
                            .child(div().w(px(18.0)).h(px(18.0)).rounded(px(9.0)).bg(hex(t.bg))),
                    )
                    .child(div().text_xs().text_color(hex(t.text)).child(t.name)),
            );
        }
        card(&p).child(heading(&p, "Appearance")).child(swatches)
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
                        chip(theme::emerald(), i.version.clone().unwrap_or_else(|| "found".into())),
                    ))
                    .children(i.path.clone().map(|path| hint(&p, path)))
                    .into_any_element(),
                Some(_) => row(&p, name.to_string(), chip(theme::rose(), "missing")).into_any_element(),
            }
        };
        card(&p)
            .child(heading(&p, "scrcpy and adb"))
            .child(tool("scrcpy", &self.scrcpy_info))
            .child(tool("adb", &self.adb_info))
            .when_some(self.download.clone(), |el, (stage, percent)| {
                el.child(v_flex().gap_1().child(hint(&p, format!("{stage} {percent}%"))).child(Progress::new("tools-dl").value(f32::from(percent))))
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("tools-install").small().primary().label("Install / update scrcpy + adb").loading(self.is_busy("tools")).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.install_tools(window, cx))))
                    .child(Button::new("tools-check").small().ghost().label("Check again").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.refresh_tools(window, cx)))),
            )
            .child(hint(
                &p,
                format!(
                    "Downloads the official static build from GitHub (checked against its SHA256SUMS) into {}'s data folder.",
                    brand::NAME
                ),
            ))
            .child(v_flex().gap_1().child(hint(&p, "Use another folder instead (empty = the managed install, then PATH):")).child(
                h_flex().gap_2().child(div().flex_1().child(Input::new(&self.inputs.bin_dir).small())).child(Button::new("bin-dir-save").small().label("Apply").on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    let dir = this.input_text(&this.inputs.bin_dir, cx);
                    let value = (!dir.is_empty()).then_some(dir);
                    droidiord_core::scrcpy::set_custom_bin_dir(value.clone());
                    let _ = this.store.set_setting("bin_dir", &value);
                    this.refresh_tools(window, cx);
                }))),
            ))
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
            UpdatePhase::Older(m) => hint(
                &p,
                format!(
                    "The {} lane offers an older build ({} · {}). Switch lanes to go back to it.",
                    lane_name(lane),
                    m.version,
                    m.short_commit()
                ),
            )
            .into_any_element(),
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
        card(&p)
            .child(heading(&p, "Updates"))
            .child(row(&p, "This build", div().text_xs().child(crate::build_info::describe(&self.build))))
            .child(row(&p, "Lane", select("lane", lanes, lane, set_lane)))
            .child(status)
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("upd-check").small().label("Check now").disabled(matches!(self.update, UpdatePhase::Checking | UpdatePhase::Downloading { .. })).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.check_updates(window, cx))))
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
                    .disabled(installed)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.install_here(window, cx))),
            ))
            .child(hint(&p, format!("Per-user, no administrator rights: {}", droidiord_update::install::default_install_dir().display())))
    }

    fn render_data(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let omegui = Store::omegui_database_path();
        card(&p)
            .child(heading(&p, "Data"))
            .child(hint(
                &p,
                format!(
                    "Folder: {}{}",
                    droidiord_core::paths::data_dir().display(),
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
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.import_backup(window, cx))),
                    )
                    .child(Button::new("data-open").small().ghost().label("Open data folder").on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.open_with_system(&droidiord_core::paths::data_dir())),
                    ))
                    .child(Button::new("data-pictures").small().ghost().label("Open screenshots").on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| {
                            cx.open_with_system(&droidiord_core::paths::pictures_dir())
                        }),
                    ))
                    .when(omegui.is_some(), |el| {
                        el.child(
                            Button::new("data-omegui").small().primary().label("Import from OMEGUI").on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| this.import_omegui(window, cx)),
                            ),
                        )
                    }),
            )
            .child(hint(&p, "Backups use OMEGUI's format, so OMEGUI backups restore here too."))
    }

    fn render_diagnostics(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let programs = vec![("adb".to_string(), "adb".to_string()), ("scrcpy".to_string(), "scrcpy".to_string())];
        let set_program = picker(cx, |app, v, _, _| app.console_program = if v == "scrcpy" { "scrcpy" } else { "adb" });
        let mono = gpui_kit::component::ActiveTheme::theme(&**cx).mono_font_family.clone();
        card(&p)
            .child(heading(&p, "Diagnostics console"))
            .child(
                h_flex()
                    .gap_2()
                    .child(select("console-program", programs, self.console_program, set_program))
                    .child(div().flex_1().child(Input::new(&self.inputs.console_args).small()))
                    .child(
                        Button::new("console-run")
                            .small()
                            .primary()
                            .label("Run")
                            .loading(self.is_busy("console"))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.run_console(window, cx))),
                    )
                    .child(Button::new("console-kill").small().danger().label("Restart adb").on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.run(window, cx, droidiord_core::adb::kill_server(), |app, _, window, cx| {
                                app.info(window, cx, "adb server stopped; it restarts on the next command.");
                                app.refresh_devices(window, cx);
                            });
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
                        .child(
                            div()
                                .w(px(140.0))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(p.accent)
                                .child(keys.to_string()),
                        )
                        .child(div().text_xs().child(action.to_string())),
                );
            }
            col
        };
        let global: Vec<(String, &str)> = Hotkey::ALL.iter().map(|k| (k.keys(), k.label())).collect();
        let global: Vec<(&str, &str)> = global.iter().map(|(keys, label)| (keys.as_str(), *label)).collect();
        card(&p)
            .child(heading(&p, "Keyboard shortcuts"))
            .child(hint(&p, "Anywhere in Windows, even when another program has the focus:"))
            .child(list(&global))
            .child(hint(&p, format!("{} (window focused):", brand::NAME)))
            .child(list(&APP_SHORTCUTS))
            .child(hint(&p, "In a scrcpy window (MOD = left Alt or left Super):"))
            .child(list(&SCRCPY_SHORTCUTS))
    }
}
