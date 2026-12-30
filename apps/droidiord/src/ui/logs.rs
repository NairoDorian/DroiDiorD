//! The log dock: scrcpy and adb output, app notes.

use super::widgets::{chip, picker, section_heading, select};
use crate::app::DroidApp;
use crate::theme;
use droidiord_core::logbook::{Level, Logbook};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    ClickEvent, ClipboardItem, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Window, div, px,
};

/// Rows drawn at most; older matching lines stay in the buffer (and in Copy).
const DRAWN_ROWS: usize = 400;

fn level_color(level: Level) -> gpui_kit::Hsla {
    match level {
        Level::Error => theme::rose(),
        Level::Warn => theme::amber(),
        Level::Debug => theme::purple(),
        Level::Info => theme::sky(),
    }
}

impl DroidApp {
    pub(crate) fn render_log_dock(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);

        let errors = self.logs.error_count();
        let warns = self.logs.warn_count();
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
            .child(chip(p.text_dim, format!("{} lines", self.logs.len())))
            .when(errors > 0, |el| el.child(chip(theme::rose(), format!("{errors} err"))))
            .when(warns > 0, |el| el.child(chip(theme::amber(), format!("{warns} warn"))))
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
            dock = dock.h(px(260.0)).child(tools).child(
                div()
                    .id("log-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_3()
                    .pb_2()
                    .when(count == 0, |el| {
                        el.child(div().text_xs().text_color(p.text_dim).child("No log lines match."))
                    })
                    .child(rows),
            );
        }
        dock
    }
}
