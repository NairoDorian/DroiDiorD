//! Mirror tab: presets, the session card, every scrcpy option, the command preview.

use super::widgets::{card, chip, hint, picker, section_heading, select, select_opt, select_with_icon, status_dot};
use crate::app::{DroidApp, Modal};
use crate::theme::{self, alpha};
use droidiord_core::schema::{self, FieldKind, GroupDef};
use droidiord_core::session;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use serde_json::Value;

impl DroidApp {
    pub(crate) fn render_mirror(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        v_flex()
            .size_full()
            .child(self.render_preset_bar(cx))
            .child(
                Self::scroll_column("mirror-scroll")
                    .child(self.render_session_card(cx))
                    .child(self.render_options(window, cx)),
            )
            .child(self.render_command_bar(cx))
    }

    fn render_preset_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let mut options = vec![("Custom (unsaved)".to_string(), String::new())];
        options.extend(self.presets.iter().map(|p| {
            let dirty =
                if self.preset_dirty && self.selected_preset.as_deref() == Some(p.id.as_str()) { " *" } else { "" };
            (format!("{}{}{dirty}", if p.is_default { "★ " } else { "" }, p.name), p.id.clone())
        }));
        let load = picker(cx, |app, id, window, cx| {
            if let Some(preset) = app.presets.iter().find(|p| p.id == id).cloned() {
                app.load_config(preset.config, window, cx);
                app.selected_preset = Some(preset.id);
                app.preset_dirty = false;
                app.info(window, cx, format!("Loaded preset: {}", preset.name));
            } else {
                app.selected_preset = None;
                app.preset_dirty = false;
            }
        });

        let history: Vec<(String, String)> = self
            .history
            .iter()
            .enumerate()
            .map(|(i, h)| {
                let command = h.command.strip_prefix("scrcpy").unwrap_or(&h.command).trim();
                (
                    format!("{}× · {}", h.used_count, if command.is_empty() { "(defaults)" } else { command }),
                    i.to_string(),
                )
            })
            .collect();
        let recall = picker(cx, |app, index, window, cx| {
            let entry = index.parse::<usize>().ok().and_then(|i| app.history.get(i)).cloned();
            match entry.and_then(|e| e.config.map(|c| (c, e.used_count))) {
                Some((config, count)) => {
                    app.load_config(config, window, cx);
                    app.selected_preset = None;
                    app.info(window, cx, format!("Applied a previous session (used {count}×)"));
                }
                None => app.warn(window, cx, "This history entry has no saved settings."),
            }
        });

        let custom = self
            .selected_preset
            .as_ref()
            .and_then(|id| self.presets.iter().find(|p| &p.id == id))
            .filter(|p| !p.is_builtin())
            .cloned();
        let selected_id = self.selected_preset.clone();

        h_flex()
            .flex_none()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(section_heading(&p, IconName::Star, "Preset"))
            .child(select("preset-select", options, self.selected_preset.as_deref().unwrap_or(""), load))
            .when(!history.is_empty(), |el| {
                el.child(select_with_icon(
                    "history-select",
                    IconName::Clock,
                    history,
                    "",
                    "Recent sessions",
                    false,
                    recall,
                ))
            })
            .child(div().flex_1())
            .child(Button::new("preset-save").small().icon(IconName::Plus).label("Save as…").on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.open_modal(Modal::SavePreset, window, cx)),
            ))
            .when_some(selected_id.clone(), |el, id| {
                el.child(
                    Button::new("preset-default").small().ghost().icon(IconName::Star).label("Set default").on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| match this.store.set_default_preset(&id) {
                            Ok(()) => {
                                this.reload_presets();
                                this.success(window, cx, "Default preset changed.");
                            }
                            Err(e) => this.error(window, cx, e.to_string()),
                        }),
                    ),
                )
            })
            .when_some(custom, |el, preset| {
                let update_id = preset.id.clone();
                let rename_id = preset.id.clone();
                let delete_id = preset.id.clone();
                let name = preset.name.clone();
                el.child(Button::new("preset-update").small().icon(IconName::Check).label("Update").on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        match this.store.update_preset(&update_id, &this.config) {
                            Ok(()) => {
                                this.preset_dirty = false;
                                this.reload_presets();
                                this.success(window, cx, "Preset updated.");
                            }
                            Err(e) => this.error(window, cx, e.to_string()),
                        }
                    }),
                ))
                .child(Button::new("preset-rename").small().ghost().icon(IconName::Pencil).label("Rename").on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_modal(Modal::RenamePreset(rename_id.clone()), window, cx);
                    }),
                ))
                .child(
                    Button::new("preset-delete").small().danger().icon(IconName::Trash).label("Delete").on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            let id = delete_id.clone();
                            this.confirm(
                                window,
                                cx,
                                format!("Delete preset \"{name}\"?"),
                                "This cannot be undone.".into(),
                                "Delete",
                                move |app, window, cx| match app.store.delete_preset(&id) {
                                    Ok(()) => {
                                        app.selected_preset = None;
                                        app.reload_presets();
                                        app.info(window, cx, "Preset deleted.");
                                    }
                                    Err(e) => app.error(window, cx, e.to_string()),
                                },
                            );
                        }),
                    ),
                )
            })
    }

    fn render_session_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let device = self.selected_device().cloned();
        let serial = device.as_ref().map(|d| d.serial.clone());
        let running = serial.as_ref().is_some_and(|s| self.running.contains(s));
        let ready = device.as_ref().is_some_and(|d| d.is_online());
        let title = match &serial {
            Some(s) => format!("Target: {}", self.device_label(s)),
            None => "No device selected".into(),
        };
        let status = if running {
            "Mirroring now"
        } else if ready {
            "Ready to mirror"
        } else {
            "Waiting for a device"
        };
        let override_count = serial
            .as_ref()
            .and_then(|s| self.profiles.get(s))
            .and_then(|pr| pr.config_overrides.as_ref())
            .map(|o| o.count())
            .unwrap_or(0);
        let dot_color = if running {
            theme::emerald()
        } else if ready {
            theme::sky()
        } else {
            p.text_dim
        };
        let explicit_record = self.config.capture.record_path.as_deref().is_some_and(|p| !p.is_empty());

        let start_serial = serial.clone();
        let shot_serial = serial.clone();
        let scroll_serial = serial.clone();
        let send_serial = serial.clone();

        card(&p)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(status_dot(dot_color, 8.0))
                                    .child(div().text_base().font_weight(FontWeight::BOLD).child(title))
                                    .when(override_count > 0, |el| {
                                        el.child(chip(theme::amber(), format!("{override_count} device override(s)")))
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if running { theme::emerald() } else { p.text_dim })
                                    .child(status),
                            ),
                    )
                    .child(
                        Button::new("mirror-start")
                            .map(|b| {
                                if running {
                                    b.danger().icon(IconName::Square).label("Stop mirroring")
                                } else {
                                    b.primary().icon(IconName::Play).label("Start mirroring")
                                }
                            })
                            .disabled(!ready && !running)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let Some(serial) = start_serial.clone() else { return };
                                if this.running.contains(&serial) {
                                    this.stop_mirror(&serial, window, cx);
                                } else {
                                    this.start_mirror(&serial, window, cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("mirror-in-app")
                            .small()
                            .icon(IconName::AppWindow)
                            .label("Mirror in app window")
                            .tooltip(format!("Drawn by {} itself: no scrcpy.exe window", brand::NAME))
                            .disabled(!ready)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, window, cx| this.open_screen_in_app(window, cx)),
                            ),
                    )
                    .child(
                        Switch::new("record-quick")
                            .label(if explicit_record { "Recording to the set path" } else { "Record to Videos" })
                            .checked(self.record_quick || explicit_record)
                            .disabled(explicit_record)
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.record_quick = *checked;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("session-shot")
                            .small()
                            .icon(IconName::Camera)
                            .label("Screenshot")
                            .loading(self.is_busy("screenshot"))
                            .disabled(!ready)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if let Some(serial) = shot_serial.clone() {
                                    this.screenshot(serial, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("session-scroll-shot")
                            .small()
                            .icon(IconName::ScrollText)
                            .label("Scroll shot")
                            .tooltip("Capture up to 7 scrolled screens and stitch into one tall PNG")
                            .loading(self.is_busy("scroll-shot"))
                            .disabled(!ready)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                if let Some(serial) = scroll_serial.clone() {
                                    this.take_scroll_screenshot(serial, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("session-send")
                            .small()
                            .icon(IconName::Upload)
                            .label("Install APK / push file…")
                            .disabled(!ready)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let serials: Vec<String> = send_serial.iter().cloned().collect();
                                this.pick_and_send_files(serials, window, cx);
                            })),
                    ),
            )
            .child(hint(
                &p,
                "Drop APKs or files anywhere on this window to install or push them to the selected device.",
            ))
    }

    fn render_options(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let filter = self.input_text(&self.inputs.options_filter, cx);
        let filtering = !filter.is_empty();
        let probing = self.selected.as_ref().is_some_and(|s| self.probing.contains(s));

        let toolbar = h_flex()
            .gap_2()
            .child(
                div().flex_1().child(
                    Input::new(&self.inputs.options_filter)
                        .small()
                        .prefix(Icon::new(IconName::Search).xsmall())
                        .cleanable(true),
                ),
            )
            .child(Switch::new("show-advanced").label("Advanced").checked(self.show_advanced).on_change(cx.listener(
                |this, checked: &bool, _, cx| {
                    this.show_advanced = *checked;
                    let _ = this.store.set_setting("options.advanced", checked);
                    cx.notify();
                },
            )))
            .child(Button::new("options-reset").small().ghost().icon(IconName::RotateCcw).label("Reset").on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.load_config(Default::default(), window, cx);
                    this.selected_preset = None;
                    this.preset_dirty = false;
                }),
            ))
            .child(
                Button::new("options-probe")
                    .small()
                    .ghost()
                    .icon(IconName::RefreshCw)
                    .label("Re-probe device")
                    .loading(probing)
                    .disabled(!self.selected_device().is_some_and(|d| d.is_online()))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if let Some(serial) = this.selected.clone() {
                            this.probe_device(&serial, true, window, cx);
                            cx.notify();
                        }
                    })),
            );

        let mut groups = v_flex().gap_3();
        let mut shown_groups = 0usize;
        for group in schema::GROUPS {
            if let Some(element) = self.render_group(group, &filter, filtering, cx) {
                shown_groups += 1;
                groups = groups.child(element);
            }
        }
        if shown_groups == 0 {
            let p = theme::palette(cx);
            groups = groups.child(
                card(&p).child(
                    h_flex()
                        .justify_between()
                        .items_center()
                        .child(hint(&p, format!("No options match \"{filter}\".")))
                        .child(Button::new("options-clear-filter").xsmall().ghost().label("Clear filter").on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                let input = this.inputs.options_filter.clone();
                                this.set_input(&input, "", window, cx);
                            }),
                        )),
                ),
            );
        }
        v_flex().gap_3().child(toolbar).child(groups)
    }

    fn render_group(
        &self,
        group: &'static GroupDef,
        filter: &str,
        filtering: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = theme::palette(cx);
        let fields: Vec<_> = group
            .fields
            .iter()
            .filter(|f| filtering || self.show_advanced || !f.advanced)
            .filter(|f| f.matches(filter))
            .collect();
        if fields.is_empty() {
            return None;
        }
        let open = filtering || !self.collapsed.contains(group.id);
        let active = schema::active_field_count(group, &self.config);
        let id = group.id;

        let header = h_flex()
            .id(gpui_kit::ElementId::Name(format!("group-{id}").into()))
            .gap_2()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.collapsed.remove(id) {
                    this.collapsed.insert(id.to_string());
                }
                let collapsed: Vec<&String> = this.collapsed.iter().collect();
                let _ = this.store.set_setting("options.collapsed", &collapsed);
                cx.notify();
            }))
            .child(div().text_xs().text_color(p.text_dim).child(if open { "▾" } else { "▸" }))
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(group.title))
            .when(active > 0, |el| el.child(chip(p.accent, format!("{active} set"))));

        let mut body = div().flex().flex_wrap().gap_3();
        if open {
            for field in fields {
                body = body.child(self.render_field(field, cx));
            }
        }
        Some(
            card(&p)
                .child(header)
                .when(open && !group.description.is_empty(), |el| el.child(hint(&p, group.description)))
                .when(open, |el| el.child(body))
                .into_any_element(),
        )
    }

    fn render_field(&self, field: &'static schema::FieldDef, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let disabled = field.is_disabled(&self.config);
        let label =
            if field.unit.is_empty() { field.label.to_string() } else { format!("{} ({})", field.label, field.unit) };
        let path = field.path;

        let control: AnyElement = match field.kind {
            FieldKind::Switch => Switch::new(gpui_kit::ElementId::Name(format!("opt-{path}").into()))
                .label(field.label)
                .checked(schema::get_bool(&self.config, path))
                .disabled(disabled)
                .tooltip(field.tooltip())
                .on_change(cx.listener(move |this, checked: &bool, _, cx| {
                    this.set_option_value(path, Value::Bool(*checked));
                    cx.notify();
                }))
                .into_any_element(),
            FieldKind::Select { numeric } => {
                let caps = self.selected.as_ref().and_then(|s| self.caps.get(s));
                let options = schema::select_options(field, caps, &self.config);
                let current = schema::get_text(&self.config, path);
                let pick = picker(cx, move |app, value, _, _| {
                    let json = if value.is_empty() {
                        Value::Null
                    } else if numeric {
                        value.parse::<i64>().map(Value::from).unwrap_or(Value::Null)
                    } else {
                        Value::String(value)
                    };
                    app.set_option_value(path, json);
                });
                select_opt(
                    gpui_kit::ElementId::Name(format!("opt-{path}").into()),
                    options,
                    &current,
                    "Default",
                    disabled,
                    pick,
                )
            }
            FieldKind::Number { .. } | FieldKind::Text | FieldKind::Color => {
                match self.option_inputs.iter().find(|(p, _)| *p == path) {
                    Some((_, input)) => Input::new(input).small().disabled(disabled).into_any_element(),
                    None => div().into_any_element(),
                }
            }
        };

        let is_switch = matches!(field.kind, FieldKind::Switch);
        v_flex()
            .id(gpui_kit::ElementId::Name(format!("field-{path}").into()))
            .w(px(if field.wide { 520.0 } else { 250.0 }))
            .gap_1()
            .when(disabled, |el| el.opacity(0.45))
            .when(!is_switch, |el| {
                let tip = field.tooltip();
                el.child(
                    h_flex()
                        .gap_1()
                        .child(div().text_xs().text_color(p.text_dim).child(label))
                        .child(div().text_xs().text_color(alpha(p.text_dim, 0.6)).truncate().child(field.flag)),
                )
                .when(!tip.is_empty(), |el| {
                    el.tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                })
            })
            .child(control)
            .when(is_switch, |el| el.child(div().text_xs().text_color(alpha(p.text_dim, 0.6)).child(field.flag)))
            .into_any_element()
    }

    fn render_command_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let preview = match &self.selected {
            Some(serial) => self.preview_config_for(serial),
            None => self.config.clone(),
        };
        let line = session::preview_command_line(&preview);
        let copy_line = line.clone();
        let bat_line = line.clone();
        let sh_line = line.clone();
        let mono = gpui_kit::component::ActiveTheme::theme(&**cx).mono_font_family.clone();

        h_flex()
            .flex_none()
            .gap_2()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(p.border)
            .bg(p.surface)
            .child(section_heading(&p, IconName::Terminal, "CLI"))
            .child(div().flex_1().min_w_0().truncate().text_xs().font_family(mono).text_color(p.accent).child(line))
            .child(Button::new("cli-copy").xsmall().icon(IconName::Copy).label("Copy").on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_line.clone()));
                    this.success(window, cx, "Command copied.");
                },
            )))
            .child(Button::new("cli-bat").xsmall().ghost().icon(IconName::FileCode).label(".bat").on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let body = format!("@echo off\r\nREM Generated by {}\r\n{bat_line}\r\n", brand::NAME);
                    this.save_text_file(&format!("{}_session.bat", brand::SLUG), body, window, cx);
                }),
            ))
            .child(Button::new("cli-sh").xsmall().ghost().icon(IconName::FileCode).label(".sh").on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    let body = format!("#!/usr/bin/env sh\n# Generated by {}\n{sh_line}\n", brand::NAME);
                    this.save_text_file(&format!("{}_session.sh", brand::SLUG), body, window, cx);
                },
            )))
    }

    /// Ask where to save `body`, then write it.
    pub(crate) fn save_text_file(
        &mut self,
        suggested: &str,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let directory = directories::UserDirs::new()
            .and_then(|d| d.document_dir().map(std::path::Path::to_path_buf))
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let chosen = cx.prompt_for_new_path(&directory, Some(suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else { return };
            let target = path.clone();
            let result =
                this.read_with(cx, |app, _| app.core.spawn_blocking(move || std::fs::write(&target, body))).ok();
            let result = match result {
                Some(handle) => handle.await.unwrap_or_else(|e| Err(std::io::Error::other(e.to_string()))),
                None => return,
            };
            let _ = this.update_in(cx, |app, window, cx| match result {
                Ok(()) => app.success(window, cx, format!("Saved {}", path.display())),
                Err(e) => app.error(window, cx, format!("Could not save {}: {e}", path.display())),
            });
        })
        .detach();
    }
}
