use crate::models::ThemeMode;
use gpui::{Background, Hsla, linear_color_stop, linear_gradient, rgb, rgba};
use std::sync::atomic::{AtomicU8, Ordering};

/// Bundled color specification for a single VVP theme (Default Midnight, Light Studio, Discord Slate).
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    // Base Surfaces
    pub bg_app: u32,
    pub bg_sidebar: u32,
    pub bg_surface: u32,
    pub bg_surface_elevated: u32,
    pub bg_surface_hover: u32,
    pub bg_surface_active: u32,
    pub bg_stage: u32,
    pub bg_input: u32,
    pub bg_overlay: u32,
    pub bg_floating: u32,
    pub hero_gradient_start: u32,
    pub hero_gradient_end: u32,
    pub welcome_gradient_start: u32,
    pub welcome_gradient_end: u32,
    pub welcome_card_bg: u32,

    // Borders
    pub border_subtle: u32,
    pub border_strong: u32,
    pub border_hover: u32,
    pub border_accent: u32,

    // Brand & Semantic Accents
    pub primary_indigo: u32,
    pub primary_indigo_hover: u32,
    pub primary_indigo_soft: u32,
    pub primary_indigo_border: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_soft: u32,
    pub watched: u32,
    pub watched_soft: u32,
    pub watched_border: u32,
    pub yt_red: u32,
    pub yt_red_hover: u32,
    pub info: u32,
    pub info_soft: u32,
    pub danger: u32,
    pub danger_soft: u32,

    // Typography
    pub text_primary: u32,
    pub text_secondary: u32,
    pub text_muted: u32,

    // Controls / Scrollbars / Tracks
    pub scrollbar_thumb: u32,
    pub scrollbar_track: u32,
    pub track_buffered: u32,
    pub surface_subtle: u32,

    // Preview Card Swatch Colors (Options -> General -> Themes)
    pub swatch_bg: u32,
    pub swatch_surface: u32,
    pub swatch_accent: u32,
    pub swatch_border: u32,
}

/// 1. Standard: Modern Dark Cinema / Midnight Indigo (original signature VVP theme).
const PALETTE_DEFAULT: ThemePalette = ThemePalette {
    bg_app: 0x09090d,
    bg_sidebar: 0x0f1016,
    bg_surface: 0x14151e,
    bg_surface_elevated: 0x1b1d29,
    bg_surface_hover: 0x222534,
    bg_surface_active: 0x282334,
    bg_stage: 0x060609,
    bg_input: 0x101119,
    bg_overlay: 0x050508cc,
    bg_floating: 0x161824f5,
    hero_gradient_start: 0x1a1b2eff,
    hero_gradient_end: 0x14151eff,
    welcome_gradient_start: 0x161728ff,
    welcome_gradient_end: 0x09090dff,
    welcome_card_bg: 0x14151ee8,

    border_subtle: 0x212331,
    border_strong: 0x32364a,
    border_hover: 0x525878,
    border_accent: 0xff3b5c77,

    primary_indigo: 0x6d5efc,
    primary_indigo_hover: 0x8275ff,
    primary_indigo_soft: 0x6d5efc28,
    primary_indigo_border: 0x6d5efc77,
    accent: 0xff3b5c,
    accent_hover: 0xff5472,
    accent_soft: 0xff3b5c26,
    watched: 0x22c55e,
    watched_soft: 0x22c55e24,
    watched_border: 0x22c55e66,
    yt_red: 0xe24455,
    yt_red_hover: 0xf05666,
    info: 0x60a5fa,
    info_soft: 0x60a5fa22,
    danger: 0xf43f5e,
    danger_soft: 0xf43f5e24,

    text_primary: 0xf4f5fa,
    text_secondary: 0xa3a8be,
    text_muted: 0x6c728a,

    scrollbar_thumb: 0x7c829e88,
    scrollbar_track: 0xffffff0f,
    track_buffered: 0xffffff28,
    surface_subtle: 0xffffff0d,

    swatch_bg: 0x09090d,
    swatch_surface: 0x1b1d29,
    swatch_accent: 0x6d5efc,
    swatch_border: 0x6d5efc,
};

/// 2. Light: Crisp Daylight Studio theme with balanced contrast and clean paper elevation.
const PALETTE_LIGHT: ThemePalette = ThemePalette {
    bg_app: 0xf1f4f9,
    bg_sidebar: 0xe8edf5,
    bg_surface: 0xffffff,
    bg_surface_elevated: 0xf4f6fb,
    bg_surface_hover: 0xe6ebf4,
    bg_surface_active: 0xe4e2fd,
    bg_stage: 0x09090d,
    bg_input: 0xf7f9fc,
    bg_overlay: 0x0f172a66,
    bg_floating: 0xfffffff7,
    hero_gradient_start: 0xeeecffff,
    hero_gradient_end: 0xffffffff,
    welcome_gradient_start: 0xe8ecf7ff,
    welcome_gradient_end: 0xf1f4f9ff,
    welcome_card_bg: 0xfffffff2,

    border_subtle: 0xd8e0ec,
    border_strong: 0xbac6d9,
    border_hover: 0x8d9db8,
    border_accent: 0xe11d4866,

    primary_indigo: 0x5b4df0,
    primary_indigo_hover: 0x4c3ee0,
    primary_indigo_soft: 0x5b4df01c,
    primary_indigo_border: 0x5b4df06e,
    accent: 0xe11d48,
    accent_hover: 0xbe123c,
    accent_soft: 0xe11d481a,
    watched: 0x16a34a,
    watched_soft: 0x16a34a1c,
    watched_border: 0x16a34a59,
    yt_red: 0xdc2626,
    yt_red_hover: 0xb91c1c,
    info: 0x2563eb,
    info_soft: 0x2563eb1a,
    danger: 0xe11d48,
    danger_soft: 0xe11d481a,

    text_primary: 0x0f172a,
    text_secondary: 0x475569,
    text_muted: 0x64748b,

    scrollbar_thumb: 0x64748b77,
    scrollbar_track: 0x0f172a0f,
    track_buffered: 0x0f172a24,
    surface_subtle: 0x0f172a0a,

    swatch_bg: 0xf1f4f9,
    swatch_surface: 0xffffff,
    swatch_accent: 0x5b4df0,
    swatch_border: 0xcbd5e1,
};

/// 3. Slate: Discord-inspired Charcoal / Ash dark theme with Blurple accents and crisp contrast.
const PALETTE_SLATE: ThemePalette = ThemePalette {
    bg_app: 0x2b2d31,
    bg_sidebar: 0x1e1f22,
    bg_surface: 0x313338,
    bg_surface_elevated: 0x383a40,
    bg_surface_hover: 0x404249,
    bg_surface_active: 0x3c3f58,
    bg_stage: 0x111214,
    bg_input: 0x1e1f22,
    bg_overlay: 0x000000b8,
    bg_floating: 0x232428f7,
    hero_gradient_start: 0x383a4eff,
    hero_gradient_end: 0x313338ff,
    welcome_gradient_start: 0x2b2d31ff,
    welcome_gradient_end: 0x1e1f22ff,
    welcome_card_bg: 0x313338f0,

    border_subtle: 0x3f4147,
    border_strong: 0x4e5058,
    border_hover: 0x6d6f78,
    border_accent: 0xf23f4277,

    primary_indigo: 0x5865f2,
    primary_indigo_hover: 0x7983f5,
    primary_indigo_soft: 0x5865f22e,
    primary_indigo_border: 0x5865f280,
    accent: 0xf23f42,
    accent_hover: 0xff5a5d,
    accent_soft: 0xf23f4226,
    watched: 0x23a55a,
    watched_soft: 0x23a55a26,
    watched_border: 0x23a55a66,
    yt_red: 0xda373c,
    yt_red_hover: 0xeb4c51,
    info: 0x00a8fc,
    info_soft: 0x00a8fc22,
    danger: 0xf23f42,
    danger_soft: 0xf23f4226,

    text_primary: 0xf2f3f5,
    text_secondary: 0xb5bac1,
    text_muted: 0x949ba4,

    scrollbar_thumb: 0x1a1b1ecc,
    scrollbar_track: 0xffffff12,
    track_buffered: 0xffffff28,
    surface_subtle: 0xffffff0e,

    swatch_bg: 0x1e1f22,
    swatch_surface: 0x313338,
    swatch_accent: 0x5865f2,
    swatch_border: 0x4e5058,
};

static ACTIVE_THEME: AtomicU8 = AtomicU8::new(0);

/// Zero-allocation global theme accessor backed by all 3 bundled palettes (`Default`, `Light`, `Slate`).
pub struct Theme;

impl Theme {
    pub fn set_mode(mode: ThemeMode) {
        let idx = match mode {
            ThemeMode::Default => 0,
            ThemeMode::Light => 1,
            ThemeMode::Slate => 2,
        };
        ACTIVE_THEME.store(idx, Ordering::Relaxed);
    }

    pub fn mode() -> ThemeMode {
        match ACTIVE_THEME.load(Ordering::Relaxed) {
            1 => ThemeMode::Light,
            2 => ThemeMode::Slate,
            _ => ThemeMode::Default,
        }
    }

    pub const fn palette(mode: ThemeMode) -> &'static ThemePalette {
        match mode {
            ThemeMode::Default => &PALETTE_DEFAULT,
            ThemeMode::Light => &PALETTE_LIGHT,
            ThemeMode::Slate => &PALETTE_SLATE,
        }
    }

    #[inline]
    fn current() -> &'static ThemePalette {
        Self::palette(Self::mode())
    }

    // Base Surfaces
    pub fn bg_app() -> Hsla {
        rgb(Self::current().bg_app).into()
    }

    pub fn bg_sidebar() -> Hsla {
        rgb(Self::current().bg_sidebar).into()
    }

    pub fn bg_surface() -> Hsla {
        rgb(Self::current().bg_surface).into()
    }

    pub fn bg_surface_elevated() -> Hsla {
        rgb(Self::current().bg_surface_elevated).into()
    }

    pub fn bg_surface_hover() -> Hsla {
        rgb(Self::current().bg_surface_hover).into()
    }

    pub fn bg_surface_active() -> Hsla {
        rgb(Self::current().bg_surface_active).into()
    }

    pub fn bg_stage() -> Hsla {
        rgb(Self::current().bg_stage).into()
    }

    pub fn bg_input() -> Hsla {
        rgb(Self::current().bg_input).into()
    }

    pub fn bg_overlay() -> Hsla {
        rgba(Self::current().bg_overlay).into()
    }

    pub fn bg_floating() -> Hsla {
        rgba(Self::current().bg_floating).into()
    }

    pub fn hero_gradient_start() -> Hsla {
        rgba(Self::current().hero_gradient_start).into()
    }

    pub fn hero_gradient_end() -> Hsla {
        rgba(Self::current().hero_gradient_end).into()
    }

    pub fn welcome_gradient_start() -> Hsla {
        rgba(Self::current().welcome_gradient_start).into()
    }

    pub fn welcome_gradient_end() -> Hsla {
        rgba(Self::current().welcome_gradient_end).into()
    }

    pub fn welcome_card_bg() -> Hsla {
        rgba(Self::current().welcome_card_bg).into()
    }

    // Borders
    pub fn border_subtle() -> Hsla {
        rgb(Self::current().border_subtle).into()
    }

    pub fn border_strong() -> Hsla {
        rgb(Self::current().border_strong).into()
    }

    pub fn border_hover() -> Hsla {
        rgb(Self::current().border_hover).into()
    }

    pub fn border_accent() -> Hsla {
        rgba(Self::current().border_accent).into()
    }

    // Brand & Semantic Accents
    pub fn primary_indigo() -> Hsla {
        rgb(Self::current().primary_indigo).into()
    }

    pub fn primary_indigo_hover() -> Hsla {
        rgb(Self::current().primary_indigo_hover).into()
    }

    pub fn primary_indigo_soft() -> Hsla {
        rgba(Self::current().primary_indigo_soft).into()
    }

    pub fn primary_indigo_border() -> Hsla {
        rgba(Self::current().primary_indigo_border).into()
    }

    pub fn accent() -> Hsla {
        rgb(Self::current().accent).into()
    }

    pub fn accent_hover() -> Hsla {
        rgb(Self::current().accent_hover).into()
    }

    pub fn accent_soft() -> Hsla {
        rgba(Self::current().accent_soft).into()
    }

    pub fn watched() -> Hsla {
        rgb(Self::current().watched).into()
    }

    pub fn watched_soft() -> Hsla {
        rgba(Self::current().watched_soft).into()
    }

    pub fn watched_border() -> Hsla {
        rgba(Self::current().watched_border).into()
    }

    pub fn yt_red() -> Hsla {
        rgb(Self::current().yt_red).into()
    }

    pub fn yt_red_hover() -> Hsla {
        rgb(Self::current().yt_red_hover).into()
    }

    pub fn info() -> Hsla {
        rgb(Self::current().info).into()
    }

    pub fn info_soft() -> Hsla {
        rgba(Self::current().info_soft).into()
    }

    pub fn danger() -> Hsla {
        rgb(Self::current().danger).into()
    }

    pub fn danger_soft() -> Hsla {
        rgba(Self::current().danger_soft).into()
    }

    // Typography
    pub fn text_primary() -> Hsla {
        rgb(Self::current().text_primary).into()
    }

    pub fn text_secondary() -> Hsla {
        rgb(Self::current().text_secondary).into()
    }

    pub fn text_muted() -> Hsla {
        rgb(Self::current().text_muted).into()
    }

    // Controls / Scrollbars / Gradients
    pub fn scrollbar_thumb() -> Hsla {
        rgba(Self::current().scrollbar_thumb).into()
    }

    pub fn scrollbar_track() -> Hsla {
        rgba(Self::current().scrollbar_track).into()
    }

    pub fn track_buffered() -> Hsla {
        rgba(Self::current().track_buffered).into()
    }

    pub fn surface_subtle() -> Hsla {
        rgba(Self::current().surface_subtle).into()
    }

    pub fn tab_active_gradient() -> Background {
        let accent = Self::primary_indigo();
        linear_gradient(
            90.0,
            linear_color_stop(accent.opacity(0.22), 0.0),
            linear_color_stop(accent.opacity(0.06), 1.0),
        )
    }

    pub fn btn_success_gradient() -> Background {
        let green = Self::watched();
        linear_gradient(
            135.0,
            linear_color_stop(green.opacity(0.24), 0.0),
            linear_color_stop(green.opacity(0.09), 1.0),
        )
    }

    pub fn btn_success_hover_gradient() -> Background {
        let green = Self::watched();
        linear_gradient(
            135.0,
            linear_color_stop(green.opacity(0.36), 0.0),
            linear_color_stop(green.opacity(0.16), 1.0),
        )
    }
}
