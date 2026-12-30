//! Small building blocks shared by every area.

use crate::app::DroidApp;
use crate::theme::{Palette, alpha};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Disableable as _, Icon, Side, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled,
    Window, div, px,
};
use std::rc::Rc;

/// A raised panel.
pub fn card(p: &Palette) -> Div {
    v_flex().gap_2().p_3().bg(p.surface).border_1().border_color(p.border).rounded(px(12.0))
}

/// A section heading with a leading Lucide icon.
pub fn section_heading(p: &Palette, icon: IconName, text: impl Into<SharedString>) -> Div {
    let text: SharedString = text.into();
    h_flex()
        .gap_1p5()
        .items_center()
        .child(Icon::new(icon).xsmall().text_color(p.accent))
        .child(div().text_xs().font_weight(FontWeight::BOLD).text_color(p.text_dim).child(text.to_uppercase()))
}

/// A solid circular status dot.
pub fn status_dot(color: Hsla, size: f32) -> Div {
    div().flex_none().w(px(size)).h(px(size)).rounded_full().bg(color)
}

/// Picks a matching battery icon for `level` (0..=100) and charging state.
pub fn battery_icon(level: u32, charging: bool) -> IconName {
    if charging {
        IconName::BatteryCharging
    } else if level <= 20 {
        IconName::BatteryLow
    } else if level <= 65 {
        IconName::BatteryMedium
    } else {
        IconName::BatteryFull
    }
}

/// Dim helper text.
pub fn hint(p: &Palette, text: impl Into<SharedString>) -> Div {
    div().text_xs().text_color(p.text_dim).child(text.into())
}

/// A coloured pill.
pub fn chip(color: Hsla, text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .px_2()
        .py(px(1.0))
        .rounded(px(999.0))
        .text_xs()
        .bg(alpha(color, 0.16))
        .text_color(color)
        .child(text.into())
}

/// Centred empty state with a prominent icon badge.
pub fn empty_with_icon(
    p: &Palette,
    icon: IconName,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
) -> Div {
    v_flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .p_6()
        .child(
            div()
                .w(px(48.0))
                .h(px(48.0))
                .rounded(px(14.0))
                .bg(alpha(p.accent, 0.14))
                .border_1()
                .border_color(alpha(p.accent, 0.25))
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.accent)
                .child(Icon::new(icon)),
        )
        .child(div().text_sm().font_weight(FontWeight::BOLD).text_color(p.text).child(title.into()))
        .child(div().text_xs().text_color(p.text_dim).max_w(px(360.0)).text_center().child(detail.into()))
}

/// A label + control row for forms.
pub fn row(p: &Palette, label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    h_flex().gap_2().justify_between().child(div().text_xs().text_color(p.text_dim).child(label.into())).child(control)
}

/// A callback that edits the root view from inside a menu or control.
pub type Pick = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Wrap a `DroidApp` method as a [`Pick`].
pub fn picker(
    cx: &Context<DroidApp>,
    f: impl Fn(&mut DroidApp, String, &mut Window, &mut Context<DroidApp>) + 'static,
) -> Pick {
    let weak = cx.entity().downgrade();
    let f = Rc::new(f);
    Rc::new(move |value: String, window: &mut Window, cx: &mut App| {
        let f = f.clone();
        let _ = weak.update(cx, |app, cx| {
            f(app, value, window, cx);
            cx.notify();
        });
    })
}

/// A dropdown: a button showing the current choice, a menu of `options`
/// (`(label, value)`), and `pick` called with the chosen value.
pub fn select(id: impl Into<ElementId>, options: Vec<(String, String)>, current: &str, pick: Pick) -> AnyElement {
    select_opt(id, options, current, "Default", false, pick)
}

/// Like [`select`], with a custom empty-value placeholder and disabled state.
pub fn select_opt(
    id: impl Into<ElementId>,
    options: Vec<(String, String)>,
    current: &str,
    placeholder: &str,
    disabled: bool,
    pick: Pick,
) -> AnyElement {
    select_inner(id, None, options, current, placeholder, disabled, pick)
}

/// Like [`select_opt`], with a leading icon on the trigger button.
pub fn select_with_icon(
    id: impl Into<ElementId>,
    icon: IconName,
    options: Vec<(String, String)>,
    current: &str,
    placeholder: &str,
    disabled: bool,
    pick: Pick,
) -> AnyElement {
    select_inner(id, Some(icon), options, current, placeholder, disabled, pick)
}

fn select_inner(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    options: Vec<(String, String)>,
    current: &str,
    placeholder: &str,
    disabled: bool,
    pick: Pick,
) -> AnyElement {
    let label = options
        .iter()
        .find(|(_, v)| v == current)
        .map(|(l, _)| l.clone())
        .unwrap_or_else(|| if current.is_empty() { placeholder.to_string() } else { current.to_string() });
    let current = current.to_string();
    let mut button = Button::new(id).small().outline().dropdown_caret(true).label(label).disabled(disabled);
    if let Some(icon) = icon {
        button = button.icon(icon);
    }
    if disabled {
        return button.into_any_element();
    }
    button
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu.min_w(px(176.0)).check_side(Side::Right).scrollable(true).max_h(px(380.0));
            for (label, value) in &options {
                let pick = pick.clone();
                let value = value.clone();
                let checked = value == current;
                menu = menu.item(
                    PopupMenuItem::new(label.clone())
                        .checked(checked)
                        .on_click(move |_, window, cx| pick(value.clone(), window, cx)),
                );
            }
            menu
        })
        .into_any_element()
}

/// A compact action button.
pub fn action(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id).small().label(label)
}

impl DroidApp {
    /// The app's real icon when the helper drew one for the selected device, else its colour badge.
    pub fn badge(&self, package: &str, label: &str, size: f32) -> AnyElement {
        self.badge_for(self.selected.as_deref().unwrap_or(""), package, label, size)
    }

    /// The app's real icon for a specific device `serial`, else its colour badge.
    pub fn badge_for(&self, serial: &str, package: &str, label: &str, size: f32) -> AnyElement {
        let icon = self.app_icons.get(serial).and_then(|icons| icons.get(package));
        match icon {
            Some(path) => gpui_kit::img(path.clone())
                .flex_none()
                .w(px(size))
                .h(px(size))
                .rounded(px(size * 0.28))
                .into_any_element(),
            None => app_badge(package, label, size).into_any_element(),
        }
    }
}

/// Two-letter app badge, coloured by package.
pub fn app_badge(package: &str, label: &str, size: f32) -> Div {
    const COLORS: [(u32, u32); 7] = [
        (0x38bdf8, 0x6366f1),
        (0xec4899, 0x8b5cf6),
        (0x10b981, 0x059669),
        (0xf59e0b, 0xef4444),
        (0x06b6d4, 0x3b82f6),
        (0xa855f7, 0xec4899),
        (0x14b8a6, 0x0ea5e9),
    ];
    let (from, to) = COLORS[droidiord_core::desktop::color_slot(package)];
    div()
        .flex_none()
        .w(px(size))
        .h(px(size))
        .rounded(px(size * 0.28))
        .bg(gpui_kit::linear_gradient(
            135.0,
            gpui_kit::linear_color_stop(crate::theme::hex(from), 0.0),
            gpui_kit::linear_color_stop(crate::theme::hex(to), 1.0),
        ))
        .flex()
        .items_center()
        .justify_center()
        .text_color(gpui_kit::white())
        .font_weight(FontWeight::BLACK)
        .text_size(px(size * 0.36))
        .child(droidiord_core::desktop::initials(label))
}
