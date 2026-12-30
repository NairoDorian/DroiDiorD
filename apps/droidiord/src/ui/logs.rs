//! The log dock: app/scrcpy logs and a virtualized live `adb logcat` viewer (`uniform_list`).

use super::widgets::{chip, picker, section_heading, select};
use crate::app::{DroidApp, LogDockTab};
use crate::theme;
use droidiord_core::logbook::{Level, Logbook};
use droidiord_core::logcat::LogcatLevel;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    ClickEvent, ClipboardItem, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, px,
};

/// Rows drawn at most in the App logs tab; older matching lines stay in the buffer (and in Copy).
const DRAWN_ROWS: usize = 400;

fn level_color(level: Level) -> gpui_kit::Hsla {
    match level {
        Level::Error => theme::rose(),
        Level::Warn => theme::amber(),
        Level::Debug => theme::purple(),
        Level::Info => theme::sky(),
    }
}

fn logcat_color(level: LogcatLevel) -> gpui_kit::Hsla {
    match level {
        LogcatLevel::Fatal | LogcatLevel::Error => theme::rose(),
        LogcatLevel::Warn => theme::amber(),
        LogcatLevel::Info => theme::emerald(),
        LogcatLevel::Debug => theme::sky(),
        LogcatLevel::Verbose => theme::purple(),
    }
}

impl DroidApp {
    fn render_log_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active_app = self.log_tab == LogDockTab::App;
        let active_lc = self.log_tab == LogDockTab::Logcat;
        h_flex()
            .gap_1()
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(Button::new("log-tab-app").xsmall().ghost().toggled(active_app).label("App logs").on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.log_tab = LogDockTab::App;
                    this.log_open = true;
                    cx.notify();
                }),
            ))
            .child(
                Button::new("log-tab-logcat")
                    .xsmall()
                    .ghost()
                    .toggled(active_lc)
                    .icon(IconName::Activity)
                    .label("Logcat")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.log_tab = LogDockTab::Logcat;
                        this.log_open = true;
                        cx.notify();
                    })),
            )
    }

    fn render_app_log_body(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let query = self.input_text(&self.inputs.log_search, cx);
        let lines = self.logs.filtered(self.log_level, &query);
        let count = lines.len();
        let mono = gpui_kit::component::ActiveTheme::theme(&**cx).mono_font_family.clone();
        let levels: Vec<(String, String)> = std::iter::once(("All levels".to_string(), String::new()))
            .chain(Level::ALL.iter().map(|l| (format!("{} only", l.as_str()), l.as_str().to_string())))
            .collect();
        let current = self.log_level.map(|l| l.as_str()).unwrap_or("");
        let set_level = picker(cx, |app, value, _, _| {
            app.log_level = Level::ALL.iter().copied().find(|l| l.as_str() == value);
        });
        let tools = h_flex()
            .gap_2()
            .px_3()
            .pb_2()
            .child(select("log-level", levels, current, set_level))
            .child(
                div().w(px(280.0)).child(
                    Input::new(&self.inputs.log_search)
                        .small()
                        .prefix(Icon::new(IconName::Search).xsmall())
                        .cleanable(true),
                ),
            )
            .child(div().flex_1())
            .child(Button::new("log-copy").xsmall().icon(IconName::Copy).label(format!("Copy {count}")).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let query = this.input_text(&this.inputs.log_search, cx);
                    let lines = this.logs.filtered(this.log_level, &query);
                    let copied = lines.len();
                    let export = Logbook::export(lines.iter().copied());
                    cx.write_to_clipboard(ClipboardItem::new_string(export));
                    this.success(window, cx, format!("Copied {copied} log lines."));
                }),
            ))
            .child(Button::new("log-clear").xsmall().ghost().icon(IconName::Trash).label("Clear").on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.logs.clear();
                    cx.notify();
                }),
            ));

        let mut rows = v_flex().gap(px(1.0));
        let skip = count.saturating_sub(DRAWN_ROWS);
        for line in lines.iter().skip(skip) {
            rows = rows.child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .text_xs()
                    .font_family(mono.clone())
                    .child(div().flex_none().text_color(p.text_dim).child(line.time.clone()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.text_dim)
                            .child(format!("[{}]", if line.source.is_empty() { "app" } else { &line.source })),
                    )
                    .child(div().flex_none().text_color(level_color(line.level)).child(line.level.as_str()))
                    .child(div().flex_1().min_w_0().child(line.line.clone())),
            );
        }
        v_flex().flex_1().min_h_0().child(tools).child(
            div()
                .id("log-rows")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_3()
                .pb_2()
                .when(count == 0, |el| el.child(div().text_xs().text_color(p.text_dim).child("No log lines match.")))
                .child(rows),
        )
    }

    fn render_logcat_body(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let online = self.selected_device().is_some_and(|d| d.is_online());
        let streaming = self.logcat_handle.is_some();
        let query = self.input_text(&self.inputs.logcat_search, cx);
        let matches = self.logcat.matching_indices(self.logcat_level, &query);
        let count = matches.len();
        let mono = gpui_kit::component::ActiveTheme::theme(&**cx).mono_font_family.clone();
        let levels: Vec<(String, String)> = std::iter::once(("All".to_string(), String::new()))
            .chain(LogcatLevel::ALL.iter().map(|l| (format!("{}+", l.as_str()), l.as_char().to_string())))
            .collect();
        let current = self.logcat_level.map(|l| l.as_char().to_string()).unwrap_or_default();
        let set_level = picker(cx, |app, value, _, _| {
            app.logcat_level = value.chars().next().and_then(LogcatLevel::from_char);
        });

        let tools = h_flex()
            .gap_1p5()
            .px_3()
            .pb_2()
            .items_center()
            .child(
                Button::new("lc-start-stop")
                    .xsmall()
                    .map(|b| {
                        if streaming {
                            b.danger().icon(IconName::Square).label("Stop")
                        } else {
                            b.primary().icon(IconName::Play).label("Start")
                        }
                    })
                    .disabled(!online && !streaming)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if streaming {
                            this.stop_logcat();
                        } else {
                            this.start_logcat(window, cx);
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("lc-pause")
                    .xsmall()
                    .ghost()
                    .toggled(self.logcat_paused)
                    .icon(IconName::Pause)
                    .label(if self.logcat_paused { "Resume" } else { "Pause" })
                    .disabled(!streaming)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.logcat_paused = !this.logcat_paused;
                        cx.notify();
                    })),
            )
            .child(select("lc-level", levels, &current, set_level))
            .child(
                div().w(px(260.0)).child(
                    Input::new(&self.inputs.logcat_search)
                        .small()
                        .prefix(Icon::new(IconName::Search).xsmall())
                        .cleanable(true),
                ),
            )
            .child(div().flex_1())
            .child(Button::new("lc-copy").xsmall().icon(IconName::Copy).label(format!("Copy {count}")).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let query = this.input_text(&this.inputs.logcat_search, cx);
                    let indices = this.logcat.matching_indices(this.logcat_level, &query);
                    let export = this.logcat.export(&indices);
                    cx.write_to_clipboard(ClipboardItem::new_string(export));
                    this.success(window, cx, format!("Copied {} logcat lines.", indices.len()));
                }),
            ))
            .child(Button::new("lc-clear").xsmall().ghost().icon(IconName::Trash).label("Clear").on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.logcat.clear();
                    cx.notify();
                },
            )))
            .child(
                Button::new("lc-clear-device")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Eraser)
                    .tooltip("Clear the Android device logcat ring buffer (adb logcat -c)")
                    .disabled(!online)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.clear_device_logcat(window, cx))),
            );

        let text_dim = p.text_dim;
        let text_col = p.text;
        let mono_row = mono;
        let list = gpui_kit::uniform_list(
            "logcat-list",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let query = this.input_text(&this.inputs.logcat_search, cx);
                let indices = this.logcat.matching_indices(this.logcat_level, &query);
                let range = range.start.min(indices.len())..range.end.min(indices.len());
                range
                    .filter_map(|pos| {
                        let entry = this.logcat.get(indices[pos])?;
                        Some(
                            h_flex()
                                .h(px(22.0))
                                .w_full()
                                .px_3()
                                .gap_2()
                                .items_center()
                                .overflow_hidden()
                                .text_xs()
                                .font_family(mono_row.clone())
                                .child(
                                    div()
                                        .w(px(116.0))
                                        .flex_none()
                                        .truncate()
                                        .text_color(text_dim)
                                        .child(entry.timestamp.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(46.0))
                                        .flex_none()
                                        .text_right()
                                        .truncate()
                                        .text_color(text_dim)
                                        .child(entry.pid.to_string()),
                                )
                                .child(
                                    div()
                                        .w(px(14.0))
                                        .flex_none()
                                        .text_color(logcat_color(entry.level))
                                        .child(entry.level.as_char().to_string()),
                                )
                                .child(
                                    div()
                                        .w(px(140.0))
                                        .flex_none()
                                        .truncate()
                                        .text_color(text_dim)
                                        .child(entry.tag.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(text_col)
                                        .child(entry.message.clone()),
                                )
                                .into_any_element(),
                        )
                    })
                    .collect()
            }),
        );
        v_flex()
            .flex_1()
            .min_h_0()
            .child(tools)
            .when(count == 0, |el| {
                el.child(div().px_3().text_xs().text_color(p.text_dim).child(if streaming {
                    "Waiting for matching logcat lines…"
                } else {
                    "Press Start to stream live adb logcat (-v threadtime)."
                }))
            })
            .when(count > 0, |el| el.child(div().flex_1().min_h_0().w_full().pb_2().child(list.size_full())))
    }

    pub(crate) fn render_log_dock(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let (lines, errors, warns) = match self.log_tab {
            LogDockTab::App => (self.logs.len(), self.logs.error_count(), self.logs.warn_count()),
            LogDockTab::Logcat => (self.logcat.len(), self.logcat.error_count(), self.logcat.warn_count()),
        };
        let header = h_flex()
            .id("log-header")
            .h(px(34.0))
            .flex_none()
            .px_3()
            .gap_2()
            .items_center()
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.log_open = !this.log_open;
                cx.notify();
            }))
            .child(section_heading(&p, IconName::Terminal, "Logs & console"))
            .child(self.render_log_tabs(cx))
            .child(chip(p.text_dim, format!("{lines} lines")))
            .when(errors > 0, |el| el.child(chip(theme::rose(), format!("{errors} err"))))
            .when(warns > 0, |el| el.child(chip(theme::amber(), format!("{warns} warn"))))
            .when(self.logcat_handle.is_some(), |el| el.child(chip(theme::emerald(), "live")))
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .text_xs()
                    .text_color(p.text_dim)
                    .child(if self.log_open { "Hide" } else { "Open" })
                    .child(Icon::new(if self.log_open { IconName::ChevronDown } else { IconName::ChevronUp }).xsmall()),
            );

        let mut dock = v_flex().flex_none().bg(p.surface).border_t_1().border_color(p.border).child(header);
        if self.log_open {
            dock = dock.h(px(260.0));
            match self.log_tab {
                LogDockTab::App => dock = dock.child(self.render_app_log_body(cx)),
                LogDockTab::Logcat => dock = dock.child(self.render_logcat_body(cx)),
            }
        }
        dock
    }
}
