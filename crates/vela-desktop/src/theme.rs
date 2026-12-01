use gpui::{Rgba, WindowAppearance, rgb, rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn is_dark(self, system: WindowAppearance) -> bool {
        match self {
            Self::Light => false,
            Self::Dark => true,
            Self::System => matches!(
                system,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        }
    }
}

/// Modern QQNT-inspired neutral light & dark palette.
#[derive(Debug, Clone, Copy)]
pub struct ThemePalette {
    pub rail_bg: Rgba,
    pub sidebar_bg: Rgba,
    pub canvas_bg: Rgba,
    pub surface_bg: Rgba,
    pub surface_hover: Rgba,
    pub surface_active: Rgba,
    pub input_bg: Rgba,
    pub modal_bg: Rgba,
    pub overlay_bg: Rgba,
    pub border: Rgba,
    pub border_subtle: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub accent_text: Rgba,
    pub bubble_self_bg: Rgba,
    pub bubble_self_text: Rgba,
    pub bubble_peer_bg: Rgba,
    pub code_bg: Rgba,
    pub code_text: Rgba,
    pub inline_code_bg: Rgba,
    pub quote_bg: Rgba,
    pub online_dot: Rgba,
    pub owner_badge_bg: Rgba,
    pub owner_badge_text: Rgba,
}

impl ThemePalette {
    pub fn for_mode(mode: ThemeMode, system: WindowAppearance) -> Self {
        if mode.is_dark(system) {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn light() -> Self {
        Self {
            rail_bg: rgb(0xebecef),
            sidebar_bg: rgb(0xffffff),
            canvas_bg: rgb(0xf2f3f5),
            surface_bg: rgb(0xffffff),
            surface_hover: rgb(0xf3f4f6),
            surface_active: rgb(0xe8f3ff),
            input_bg: rgb(0xf2f3f5),
            modal_bg: rgb(0xffffff),
            overlay_bg: rgba(0x0f172a52),
            border: rgb(0xe5e7eb),
            border_subtle: rgb(0xeff0f2),
            text_primary: rgb(0x111827),
            text_secondary: rgb(0x4b5563),
            text_muted: rgb(0x9ca3af),
            accent: rgb(0x0099ff),
            accent_soft: rgb(0xe6f4ff),
            accent_text: rgb(0x0077cc),
            bubble_self_bg: rgb(0x0099ff),
            bubble_self_text: rgb(0xffffff),
            bubble_peer_bg: rgb(0xffffff),
            code_bg: rgb(0xf6f8fa),
            code_text: rgb(0x1f2937),
            inline_code_bg: rgba(0x0f172a12),
            quote_bg: rgb(0xf3f4f6),
            online_dot: rgb(0x10b981),
            owner_badge_bg: rgb(0xfef3c7),
            owner_badge_text: rgb(0xb45309),
        }
    }

    pub fn dark() -> Self {
        Self {
            rail_bg: rgb(0x171717),
            sidebar_bg: rgb(0x1e1e1e),
            canvas_bg: rgb(0x141414),
            surface_bg: rgb(0x1e1e1e),
            surface_hover: rgb(0x282828),
            surface_active: rgb(0x1b314a),
            input_bg: rgb(0x262626),
            modal_bg: rgb(0x222222),
            overlay_bg: rgba(0x0000008f),
            border: rgb(0x2c2c2c),
            border_subtle: rgb(0x242424),
            text_primary: rgb(0xf3f4f6),
            text_secondary: rgb(0xa1a1aa),
            text_muted: rgb(0x71717a),
            accent: rgb(0x0091ff),
            accent_soft: rgb(0x17304d),
            accent_text: rgb(0x60b8ff),
            bubble_self_bg: rgb(0x007acc),
            bubble_self_text: rgb(0xffffff),
            bubble_peer_bg: rgb(0x262626),
            code_bg: rgb(0x111317),
            code_text: rgb(0xd4d4d8),
            inline_code_bg: rgba(0xffffff1a),
            quote_bg: rgb(0x1c1c1e),
            online_dot: rgb(0x10b981),
            owner_badge_bg: rgb(0x451a03),
            owner_badge_text: rgb(0xfcd34d),
        }
    }
}

/// Deterministic pleasant avatar color derived from an identifier.
pub fn avatar_color_for(seed: &str) -> Rgba {
    const PALETTE: &[u32] = &[
        0x0099ff, 0x0ea5e9, 0x10b981, 0x6366f1, 0x8b5cf6, 0xf59e0b, 0xec4899, 0x14b8a6,
    ];
    let sum: usize = seed.bytes().fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    rgb(PALETTE[sum % PALETTE.len()])
}
