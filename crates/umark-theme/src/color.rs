//! Renderer-neutral RGBA color used by every Umark theme token.
//!
//! [`Color`] stores eight-bit sRGB channels with linear alpha coverage. It has
//! no dependency on GPUI, Core Graphics, or CSS: renderer adapters convert it
//! into their own color types at their own boundary.

use std::fmt;

/// An eight-bit-per-channel sRGB color with alpha coverage.
///
/// Channels are stored as `u8` so themes can be compared, hashed, and
/// serialized without floating-point drift. Alpha is straight (not
/// premultiplied) coverage where `255` is fully opaque.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Color {
    /// Red channel.
    pub red: u8,
    /// Green channel.
    pub green: u8,
    /// Blue channel.
    pub blue: u8,
    /// Straight alpha coverage where `255` is fully opaque.
    pub alpha: u8,
}

impl Color {
    /// Creates a fully opaque color from the three sRGB channels.
    #[must_use]
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self::rgba(red, green, blue, 255)
    }

    /// Creates a color from the three sRGB channels and explicit alpha.
    #[must_use]
    pub const fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    /// Creates an opaque color from a packed `0xRRGGBB` value.
    ///
    /// Values above `0x00FF_FFFF` keep only the low three bytes, matching the
    /// usual hex-literal spelling `0x007AFF`.
    #[must_use]
    pub const fn from_rgb_hex(value: u32) -> Self {
        Self::rgb(
            (value >> 16) as u8,
            ((value >> 8) & 0xFF) as u8,
            (value & 0xFF) as u8,
        )
    }

    /// Creates a color from a packed `0xRRGGBBAA` value.
    #[must_use]
    pub const fn from_rgba_hex(value: u32) -> Self {
        Self::rgba(
            (value >> 24) as u8,
            ((value >> 16) & 0xFF) as u8,
            ((value >> 8) & 0xFF) as u8,
            (value & 0xFF) as u8,
        )
    }

    /// Returns this color with the alpha channel replaced.
    #[must_use]
    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self {
            red: self.red,
            green: self.green,
            blue: self.blue,
            alpha,
        }
    }

    /// Reports whether the color is fully opaque.
    #[must_use]
    pub const fn is_opaque(self) -> bool {
        self.alpha == 255
    }

    /// Formats the color as a lowercase CSS hex string.
    ///
    /// Opaque colors render as `#rrggbb`; colors with any transparency render
    /// as eight-digit `#rrggbbaa`.
    #[must_use]
    pub fn to_css_hex(self) -> String {
        if self.alpha == 255 {
            format!("#{:02x}{:02x}{:02x}", self.red, self.green, self.blue)
        } else {
            format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                self.red, self.green, self.blue, self.alpha
            )
        }
    }

    /// Returns the WCAG relative luminance of the color in `[0.0, 1.0]`.
    ///
    /// The computation uses the WCAG 2.x sRGB coefficients and transfer
    /// function. Alpha does not participate; callers composite transparent
    /// tokens over their real background first when the distinction matters.
    #[must_use]
    pub fn relative_luminance(self) -> f64 {
        let red = linear_channel(f64::from(self.red) / 255.0);
        let green = linear_channel(f64::from(self.green) / 255.0);
        let blue = linear_channel(f64::from(self.blue) / 255.0);
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    }

    /// Returns the WCAG contrast ratio between two colors in `[1.0, 21.0]`.
    ///
    /// The lighter of the two luminances always becomes the numerator, so the
    /// result is symmetric: `a.contrast_ratio(b) == b.contrast_ratio(a)`.
    #[must_use]
    pub fn contrast_ratio(self, other: Self) -> f64 {
        let lighter = self.relative_luminance().max(other.relative_luminance());
        let darker = self.relative_luminance().min(other.relative_luminance());
        (lighter + 0.05) / (darker + 0.05)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_css_hex())
    }
}

fn linear_channel(channel: f64) -> f64 {
    if channel <= 0.040_45 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::Color;

    #[test]
    fn rgb_constructs_opaque_colors() {
        let accent = Color::rgb(0x00, 0x7A, 0xFF);
        assert!(accent.is_opaque());
        assert_eq!((accent.red, accent.green, accent.blue), (0x00, 0x7A, 0xFF));
        assert_eq!(accent.alpha, 255);
    }

    #[test]
    fn rgba_preserves_explicit_alpha() {
        let translucent = Color::rgba(0x00, 0x7A, 0xFF, 0x33);
        assert!(!translucent.is_opaque());
        assert_eq!(translucent.alpha, 0x33);
        assert_eq!(translucent.with_alpha(255), Color::rgb(0x00, 0x7A, 0xFF));
    }

    #[test]
    fn hex_constructors_match_channel_spelling() {
        assert_eq!(Color::from_rgb_hex(0x007AFF), Color::rgb(0x00, 0x7A, 0xFF));
        assert_eq!(
            Color::from_rgba_hex(0x24273AFF),
            Color::rgba(0x24, 0x27, 0x3A, 0xFF)
        );
    }

    #[test]
    fn css_hex_round_trips_opaque_and_translucent_values() {
        let opaque = Color::rgb(0xF5, 0xF5, 0xF7);
        assert_eq!(opaque.to_css_hex(), "#f5f5f7");
        let translucent = Color::rgba(0x00, 0x7A, 0xFF, 0x2E);
        assert_eq!(translucent.to_css_hex(), "#007aff2e");
        assert_eq!(opaque.to_string(), "#f5f5f7");
    }

    #[test]
    fn white_and_black_anchor_the_luminance_scale() {
        let white = Color::rgb(255, 255, 255);
        let black = Color::rgb(0, 0, 0);
        assert!((white.relative_luminance() - 1.0).abs() < 1e-9);
        assert!(black.relative_luminance().abs() < 1e-9);
    }

    #[test]
    fn mid_gray_luminance_stays_between_the_extremes() {
        let gray = Color::rgb(128, 128, 128);
        let luminance = gray.relative_luminance();
        assert!(luminance > 0.1 && luminance < 0.3, "got {luminance}");
    }

    #[test]
    fn contrast_ratio_is_symmetric_and_bounded() {
        let white = Color::rgb(255, 255, 255);
        let black = Color::rgb(0, 0, 0);
        let forward = white.contrast_ratio(black);
        let backward = black.contrast_ratio(white);
        assert!((forward - backward).abs() < 1e-12);
        assert!((forward - 21.0).abs() < 1e-6, "got {forward}");
        assert!((white.contrast_ratio(white) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn body_text_against_white_exceeds_wcag_aa() {
        let body = Color::rgb(0x1D, 0x1D, 0x1F);
        let background = Color::rgb(0xFF, 0xFF, 0xFF);
        assert!(body.contrast_ratio(background) >= 4.5);
    }
}
