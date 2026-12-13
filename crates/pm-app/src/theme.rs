//! Pear Desktop-inspired dark and colorful GPUI themes.

use gpui::{Hsla, Rgba, rgb, rgba};
use pm_core::ThemeConfig;

/// Preset theme identifiers available in the UI.
pub const THEME_PRESETS: &[&str] = &[
    "YouTube Music",
    "Pear Dark",
    "Catppuccin Mocha",
    "Tokyo Night",
    "Midnight Rose",
];

/// Color tokens used across all GPUI surfaces and controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemePalette {
    pub name: &'static str,
    pub bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub surface_hover: Rgba,
    pub surface_active: Rgba,
    pub player_bar: Rgba,
    pub border: Rgba,
    pub text: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub success: Rgba,
    pub danger: Rgba,
}

impl ThemePalette {
    /// Resolves a preset palette and applies an optional custom hex override (`#RRGGBB`).
    pub fn from_config(config: &ThemeConfig) -> Self {
        let mut palette = match config.preset.as_str() {
            "Pear Dark" => Self::pear_dark(),
            "Catppuccin Mocha" => Self::catppuccin_mocha(),
            "Tokyo Night" => Self::tokyo_night(),
            "Midnight Rose" => Self::midnight_rose(),
            _ => Self::youtube_music(),
        };

        if let Some(hex) = config.custom_accent_hex.as_deref().and_then(parse_hex_rgb) {
            palette.accent = hex;
            palette.accent_soft = rgba((hex_to_u32(hex) << 8) | 0x33);
        }
        palette
    }

    pub fn youtube_music() -> Self {
        Self {
            name: "YouTube Music",
            bg: rgb(0x030303),
            sidebar: rgb(0x030303),
            surface: rgb(0x161616),
            surface_hover: rgb(0x272727),
            surface_active: rgb(0x2e2e2e),
            player_bar: rgb(0x212121),
            border: rgba(0xffffff1c),
            text: rgb(0xffffff),
            text_muted: rgb(0xaaaaaa),
            accent: rgb(0xff0033),
            accent_soft: rgba(0xff003329),
            success: rgb(0x2ba640),
            danger: rgb(0xff4e45),
        }
    }

    pub fn pear_dark() -> Self {
        Self {
            name: "Pear Dark",
            bg: rgb(0x0b0b0e),
            sidebar: rgb(0x111116),
            surface: rgb(0x181820),
            surface_hover: rgb(0x22222c),
            surface_active: rgb(0x292938),
            player_bar: rgb(0x131319),
            border: rgb(0x272733),
            text: rgb(0xf4f4f6),
            text_muted: rgb(0x9ca3af),
            accent: rgb(0xfacc15), // warm pineapple/pear gold
            accent_soft: rgba(0xfacc152e),
            success: rgb(0x34d399),
            danger: rgb(0xf87171),
        }
    }

    pub fn catppuccin_mocha() -> Self {
        Self {
            name: "Catppuccin Mocha",
            bg: rgb(0x11111b),
            sidebar: rgb(0x181825),
            surface: rgb(0x1e1e2e),
            surface_hover: rgb(0x313244),
            surface_active: rgb(0x45475a),
            player_bar: rgb(0x181825),
            border: rgb(0x313244),
            text: rgb(0xcdd6f4),
            text_muted: rgb(0xa6adc8),
            accent: rgb(0xcba6f7),
            accent_soft: rgba(0xcba6f733),
            success: rgb(0xa6e3a1),
            danger: rgb(0xf38ba8),
        }
    }

    pub fn tokyo_night() -> Self {
        Self {
            name: "Tokyo Night",
            bg: rgb(0x16161e),
            sidebar: rgb(0x1a1b26),
            surface: rgb(0x24283b),
            surface_hover: rgb(0x292e42),
            surface_active: rgb(0x3b4261),
            player_bar: rgb(0x1a1b26),
            border: rgb(0x2f3549),
            text: rgb(0xc0caf5),
            text_muted: rgb(0x7aa2f7),
            accent: rgb(0x7dcfff),
            accent_soft: rgba(0x7dcfff33),
            success: rgb(0x9ece6a),
            danger: rgb(0xf7768e),
        }
    }

    pub fn midnight_rose() -> Self {
        Self {
            name: "Midnight Rose",
            bg: rgb(0x0f0b10),
            sidebar: rgb(0x161018),
            surface: rgb(0x201724),
            surface_hover: rgb(0x2b1f31),
            surface_active: rgb(0x392940),
            player_bar: rgb(0x151018),
            border: rgb(0x33243a),
            text: rgb(0xf8edf6),
            text_muted: rgb(0xb89fc0),
            accent: rgb(0xfb7185),
            accent_soft: rgba(0xfb718533),
            success: rgb(0x4ade80),
            danger: rgb(0xf87171),
        }
    }

    pub fn text_hsla(self) -> Hsla {
        self.text.into()
    }

    pub fn muted_hsla(self) -> Hsla {
        self.text_muted.into()
    }
}

pub fn next_theme_preset(current: &str) -> &'static str {
    let idx = THEME_PRESETS
        .iter()
        .position(|&name| name == current)
        .unwrap_or(0);
    THEME_PRESETS[(idx + 1) % THEME_PRESETS.len()]
}

fn parse_hex_rgb(hex: &str) -> Option<Rgba> {
    let clean = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if clean.len() != 6 {
        return None;
    }
    u32::from_str_radix(clean, 16).ok().map(rgb)
}

fn hex_to_u32(color: Rgba) -> u32 {
    let r = (color.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (color.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (color.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 16) | (g << 8) | b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_presets_and_applies_custom_accent() {
        assert_eq!(next_theme_preset("YouTube Music"), "Pear Dark");
        assert_eq!(next_theme_preset("Pear Dark"), "Catppuccin Mocha");
        assert_eq!(next_theme_preset("Midnight Rose"), "YouTube Music");

        let cfg = ThemeConfig {
            preset: "Tokyo Night".to_owned(),
            dynamic_album_accent: false,
            custom_accent_hex: Some("#ff5500".to_owned()),
        };
        let palette = ThemePalette::from_config(&cfg);
        assert_eq!(palette.name, "Tokyo Night");
        assert!((palette.accent.r - 1.0).abs() < 0.01);
    }
}
