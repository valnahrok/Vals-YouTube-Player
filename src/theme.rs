use gpui::{Hsla, rgb, rgba};

/// Modern Dark Cinema / Studio design palette for Val's YouTube Player.
pub struct Theme;

impl Theme {
    // Base Surfaces
    pub fn bg_app() -> Hsla {
        rgb(0x09090d).into()
    }

    pub fn bg_sidebar() -> Hsla {
        rgb(0x0f1016).into()
    }

    pub fn bg_surface() -> Hsla {
        rgb(0x14151e).into()
    }

    pub fn bg_surface_elevated() -> Hsla {
        rgb(0x1b1d29).into()
    }

    pub fn bg_surface_hover() -> Hsla {
        rgb(0x222534).into()
    }

    pub fn bg_surface_active() -> Hsla {
        rgb(0x282334).into()
    }

    pub fn bg_stage() -> Hsla {
        rgb(0x060609).into()
    }

    pub fn bg_input() -> Hsla {
        rgb(0x101119).into()
    }

    pub fn bg_overlay() -> Hsla {
        rgba(0x050508cc).into()
    }

    // Borders
    pub fn border_subtle() -> Hsla {
        rgb(0x212331).into()
    }

    pub fn border_strong() -> Hsla {
        rgb(0x32364a).into()
    }

    pub fn border_hover() -> Hsla {
        rgb(0x525878).into()
    }

    pub fn border_accent() -> Hsla {
        rgba(0xff3b5c77).into()
    }

    // Brand & Semantic Accents
    pub fn primary_indigo() -> Hsla {
        rgb(0x6d5efc).into()
    }

    pub fn primary_indigo_hover() -> Hsla {
        rgb(0x8275ff).into()
    }

    pub fn primary_indigo_soft() -> Hsla {
        rgba(0x6d5efc28).into()
    }

    pub fn primary_indigo_border() -> Hsla {
        rgba(0x6d5efc77).into()
    }

    pub fn accent() -> Hsla {
        rgb(0xff3b5c).into()
    }

    pub fn accent_hover() -> Hsla {
        rgb(0xff5472).into()
    }

    pub fn accent_soft() -> Hsla {
        rgba(0xff3b5c26).into()
    }

    pub fn watched() -> Hsla {
        rgb(0x22c55e).into()
    }

    pub fn watched_soft() -> Hsla {
        rgba(0x22c55e24).into()
    }

    pub fn watched_border() -> Hsla {
        rgba(0x22c55e66).into()
    }

    pub fn yt_red() -> Hsla {
        rgb(0xe24455).into()
    }

    pub fn yt_red_hover() -> Hsla {
        rgb(0xf05666).into()
    }

    pub fn info() -> Hsla {
        rgb(0x60a5fa).into()
    }

    pub fn info_soft() -> Hsla {
        rgba(0x60a5fa22).into()
    }

    pub fn danger() -> Hsla {
        rgb(0xf43f5e).into()
    }

    pub fn danger_soft() -> Hsla {
        rgba(0xf43f5e24).into()
    }

    // Typography
    pub fn text_primary() -> Hsla {
        rgb(0xf4f5fa).into()
    }

    pub fn text_secondary() -> Hsla {
        rgb(0xa3a8be).into()
    }

    pub fn text_muted() -> Hsla {
        rgb(0x6c728a).into()
    }
}

