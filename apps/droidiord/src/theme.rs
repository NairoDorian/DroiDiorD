//! The ten themes, applied to gpui-kit's theme tokens plus a small
//! palette the app's own surfaces read.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Global, Hsla, px, rgb};

#[derive(Debug, Clone, Copy)]
pub struct ThemeDef {
    pub id: &'static str,
    pub name: &'static str,
    pub accent: u32,
    pub accent2: u32,
    pub bg: u32,
    pub surface: u32,
    pub surface2: u32,
    pub border: u32,
    pub text: u32,
    pub text_dim: u32,
}

pub const THEMES: [ThemeDef; 10] = [
    ThemeDef {
        id: "amoled",
        name: "AMOLED Black",
        accent: 0x38bdf8,
        accent2: 0x818cf8,
        bg: 0x000000,
        surface: 0x070709,
        surface2: 0x111116,
        border: 0x22222a,
        text: 0xffffff,
        text_dim: 0x8b8b9e,
    },
    ThemeDef {
        id: "ultraviolet",
        name: "Ultraviolet",
        accent: 0xa78bfa,
        accent2: 0x38bdf8,
        bg: 0x090814,
        surface: 0x110e24,
        surface2: 0x191538,
        border: 0x282255,
        text: 0xf1f0fb,
        text_dim: 0x8e8aa8,
    },
    ThemeDef {
        id: "emerald",
        name: "Emerald Matrix",
        accent: 0x10b981,
        accent2: 0x06b6d4,
        bg: 0x02110c,
        surface: 0x062017,
        surface2: 0x0b3024,
        border: 0x144d3b,
        text: 0xecfdf5,
        text_dim: 0x6ee7b7,
    },
    ThemeDef {
        id: "amber",
        name: "Solar Amber",
        accent: 0xf59e0b,
        accent2: 0xef4444,
        bg: 0x140c03,
        surface: 0x241707,
        surface2: 0x36230b,
        border: 0x543712,
        text: 0xfffbeb,
        text_dim: 0xfcd34d,
    },
    ThemeDef {
        id: "ocean",
        name: "Deep Ocean",
        accent: 0x06b6d4,
        accent2: 0x3b82f6,
        bg: 0x020d1a,
        surface: 0x06192e,
        surface2: 0x0c2747,
        border: 0x143c6b,
        text: 0xecfeff,
        text_dim: 0x67e8f9,
    },
    ThemeDef {
        id: "rose",
        name: "Cyber Rose",
        accent: 0xf43f5e,
        accent2: 0xd946ef,
        bg: 0x140409,
        surface: 0x240a13,
        surface2: 0x381020,
        border: 0x571832,
        text: 0xfff1f2,
        text_dim: 0xfda4af,
    },
    ThemeDef {
        id: "dracula",
        name: "Dracula Dark",
        accent: 0xbd93f9,
        accent2: 0xff79c6,
        bg: 0x1e1f29,
        surface: 0x282a36,
        surface2: 0x343746,
        border: 0x44475a,
        text: 0xf8f8f2,
        text_dim: 0x6272a4,
    },
    ThemeDef {
        id: "desert",
        name: "Desert Teal",
        accent: 0x2dd4bf,
        accent2: 0xfb923c,
        bg: 0x0f1719,
        surface: 0x152226,
        surface2: 0x1e3036,
        border: 0x2a434b,
        text: 0xf0fdfa,
        text_dim: 0x99f6e4,
    },
    ThemeDef {
        id: "fluent",
        name: "Fluent Mica",
        accent: 0x60a5fa,
        accent2: 0xa78bfa,
        bg: 0x18181b,
        surface: 0x27272a,
        surface2: 0x3f3f46,
        border: 0x52525b,
        text: 0xfafafa,
        text_dim: 0xa1a1aa,
    },
    ThemeDef {
        id: "monochrome",
        name: "Monochrome Pro",
        accent: 0xe4e4e7,
        accent2: 0xa1a1aa,
        bg: 0x09090b,
        surface: 0x18181b,
        surface2: 0x27272a,
        border: 0x3f3f46,
        text: 0xffffff,
        text_dim: 0x71717a,
    },
];

/// Colours the app's own surfaces use.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub accent: Hsla,
    pub accent2: Hsla,
    pub bg: Hsla,
    pub surface: Hsla,
    pub surface2: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub text_dim: Hsla,
}

struct ActivePalette(Palette, &'static str);
impl Global for ActivePalette {}

pub fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

pub fn alpha(color: Hsla, a: f32) -> Hsla {
    Hsla { a, ..color }
}

// Status colours (Tailwind 400 shades).
pub fn sky() -> Hsla {
    hex(0x38bdf8)
}
pub fn emerald() -> Hsla {
    hex(0x34d399)
}
pub fn rose() -> Hsla {
    hex(0xfb7185)
}
pub fn amber() -> Hsla {
    hex(0xfbbf24)
}
pub fn purple() -> Hsla {
    hex(0xc084fc)
}

pub fn find(id: &str) -> ThemeDef {
    THEMES.iter().copied().find(|t| t.id == id).unwrap_or(THEMES[0])
}

pub fn palette(cx: &App) -> Palette {
    cx.try_global::<ActivePalette>().map(|p| p.0).unwrap_or_else(|| palette_of(&THEMES[0]))
}

pub fn current_id(cx: &App) -> &'static str {
    cx.try_global::<ActivePalette>().map(|p| p.1).unwrap_or(THEMES[0].id)
}

fn palette_of(t: &ThemeDef) -> Palette {
    Palette {
        accent: hex(t.accent),
        accent2: hex(t.accent2),
        bg: hex(t.bg),
        surface: hex(t.surface),
        surface2: hex(t.surface2),
        border: hex(t.border),
        text: hex(t.text),
        text_dim: hex(t.text_dim),
    }
}

/// Install theme `id`: the palette global and gpui-kit's colour tokens.
pub fn apply(id: &str, cx: &mut App) {
    let def = find(id);
    let p = palette_of(&def);
    cx.set_global(ActivePalette(p, def.id));
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        theme.radius = px(8.0);
        theme.radius_lg = px(12.0);
        let c = &mut theme.colors;
        c.background = p.bg;
        c.foreground = p.text;
        c.border = p.border;
        c.input = p.border;
        c.ring = p.accent;
        c.caret = p.accent;
        c.selection = alpha(p.accent, 0.35);
        c.muted = p.surface2;
        c.muted_foreground = p.text_dim;
        c.accent = alpha(p.accent, 0.22);
        c.accent_foreground = p.text;
        c.primary = p.accent;
        c.primary_hover = alpha(p.accent, 0.85);
        c.primary_active = alpha(p.accent, 0.7);
        c.primary_foreground = hex(0x000000);
        c.secondary = p.surface2;
        c.secondary_hover = p.border;
        c.secondary_active = p.border;
        c.secondary_foreground = p.text;
        c.button = p.surface2;
        c.button_hover = p.border;
        c.button_active = p.border;
        c.button_foreground = p.text;
        c.button_primary = p.accent;
        c.button_primary_hover = alpha(p.accent, 0.85);
        c.button_primary_active = alpha(p.accent, 0.7);
        c.button_primary_foreground = hex(0x000000);
        c.danger = rose();
        c.danger_hover = alpha(rose(), 0.85);
        c.danger_active = alpha(rose(), 0.72);
        c.danger_foreground = hex(0xffffff);
        c.warning = amber();
        c.success = emerald();
        c.info = sky();
        c.popover = p.surface2;
        c.popover_foreground = p.text;
        c.list = p.surface;
        c.list_hover = alpha(p.text, 0.08);
        c.list_active = alpha(p.accent, 0.20);
        c.list_active_border = p.accent;
        c.tab_bar = p.surface;
        c.tab = p.surface;
        c.tab_active = p.surface2;
        c.tab_active_foreground = p.accent;
        c.tab_foreground = p.text_dim;
        c.sidebar = p.surface;
        c.sidebar_foreground = p.text;
        c.sidebar_border = p.border;
        c.title_bar = p.surface;
        c.title_bar_border = p.border;
        c.status_bar = p.surface;
        c.status_bar_border = p.border;
        c.switch = p.border;
        c.progress_bar = p.accent;
        c.slider_bar = p.accent;
        c.slider_thumb = p.text;
        c.scrollbar_thumb = alpha(p.text, 0.18);
        c.scrollbar_thumb_hover = alpha(p.text, 0.32);
        c.link = p.accent;
    });
}
