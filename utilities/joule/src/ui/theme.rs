//! Colour tokens for light and dark appearances.

use gpui::{Rgba, WindowAppearance, rgb, rgba};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub panel: Rgba,
    pub panel_border: Rgba,
    pub surface: Rgba,
    pub surface_hover: Rgba,
    pub divider: Rgba,
    pub track: Rgba,
    pub text: Rgba,
    pub text_muted: Rgba,
    pub text_faint: Rgba,
    /// Same as `text` / `text_muted`, as 0xRRGGBB for tinting SF Symbols.
    pub glyph: u32,
    pub glyph_muted: u32,
    pub green: Rgba,
    pub amber: Rgba,
    pub red: Rgba,
    pub other: Rgba,
}

/// Distinct, saturated hues that read well on both backgrounds. The order
/// matters: neighbours in the stacked bar should contrast.
pub const PALETTE: [u32; 8] = [
    0xFF9F0A, // amber
    0xBF5AF2, // purple
    0x0A84FF, // blue
    0xFF375F, // pink
    0x30D158, // green
    0x64D2FF, // cyan
    0xFFD60A, // yellow
    0x5E5CE6, // indigo
];

pub fn series(i: usize) -> Rgba {
    rgb(PALETTE[i % PALETTE.len()])
}

impl Theme {
    pub fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
        }
    }

    fn dark() -> Self {
        Self {
            dark: true,
            panel: rgba(0x1E1E20F5),
            panel_border: rgba(0xFFFFFF1F),
            surface: rgba(0xFFFFFF0F),
            surface_hover: rgba(0xFFFFFF1A),
            divider: rgba(0xFFFFFF14),
            track: rgba(0xFFFFFF14),
            text: rgb(0xF5F5F7),
            text_muted: rgba(0xEBEBF599),
            text_faint: rgba(0xEBEBF566),
            glyph: 0xF5F5F7,
            glyph_muted: 0x9A9AA0,
            green: rgb(0x30D158),
            amber: rgb(0xFFB340),
            red: rgb(0xFF453A),
            other: rgba(0xFFFFFF40),
        }
    }

    fn light() -> Self {
        Self {
            dark: false,
            panel: rgba(0xF6F6F8F7),
            panel_border: rgba(0x0000001A),
            surface: rgba(0x0000000A),
            surface_hover: rgba(0x00000012),
            divider: rgba(0x00000012),
            track: rgba(0x00000012),
            text: rgb(0x1D1D1F),
            text_muted: rgba(0x3C3C4399),
            text_faint: rgba(0x3C3C4366),
            glyph: 0x1D1D1F,
            glyph_muted: 0x8A8A8E,
            green: rgb(0x28A745),
            amber: rgb(0xE08600),
            red: rgb(0xE5342A),
            other: rgba(0x0000002E),
        }
    }

    /// Colour for a battery at `percent`.
    pub fn level(&self, percent: u8, charging: bool) -> Rgba {
        if charging || percent > 40 {
            self.green
        } else if percent > 20 {
            self.amber
        } else {
            self.red
        }
    }

}
