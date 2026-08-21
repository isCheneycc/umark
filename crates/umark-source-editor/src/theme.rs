//! GPUI theme adapter: the only place where `umark-theme` values become GPUI
//! types.
//!
//! `umark-theme` stays renderer-neutral; this module converts
//! [`umark_theme::Color`] into GPUI colors, [`umark_theme::TextWeight`] into
//! [`gpui::FontWeight`], and [`umark_theme::FontRole`] into GPUI font family
//! names. No conversion ever flows back into `umark-theme`.

use gpui::{Hsla, Rgba, SharedString};

use umark_theme::{Color, EditorTheme, FontRole, TextWeight, UmarkTheme};

/// Converts a theme color into a GPUI RGBA value.
#[must_use]
pub fn color_to_rgba(color: Color) -> Rgba {
    Rgba {
        r: f32::from(color.red) / 255.0,
        g: f32::from(color.green) / 255.0,
        b: f32::from(color.blue) / 255.0,
        a: f32::from(color.alpha) / 255.0,
    }
}

/// Converts a theme color into a GPUI HSLA value.
#[must_use]
pub fn color_to_hsla(color: Color) -> Hsla {
    Hsla::from(color_to_rgba(color))
}

/// Converts a semantic text weight into a GPUI font weight.
#[must_use]
pub const fn text_weight_to_font_weight(weight: TextWeight) -> gpui::FontWeight {
    match weight {
        TextWeight::Regular => gpui::FontWeight::NORMAL,
        TextWeight::Medium => gpui::FontWeight::MEDIUM,
        TextWeight::Semibold => gpui::FontWeight::SEMIBOLD,
        TextWeight::Bold => gpui::FontWeight::BOLD,
    }
}

/// Resolves a font role into the GPUI font family name.
#[must_use]
pub fn font_role_to_family(role: &FontRole) -> SharedString {
    match role {
        FontRole::SystemUi => SharedString::from(".SystemUIFont"),
        FontRole::SystemMonospace => SharedString::from("Menlo"),
        FontRole::Named(name) => SharedString::from(name.clone()),
    }
}

/// A snapshot of the editor-relevant derived colors for one theme.
///
/// The editor element reads this instead of converting tokens per frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorPalette {
    /// Editor background color.
    pub background: Hsla,
    /// Default text color.
    pub foreground: Hsla,
    /// Insertion caret color.
    pub caret: Hsla,
    /// Focused selection highlight color.
    pub selection_active: Hsla,
    /// Unfocused selection highlight color.
    pub selection_inactive: Hsla,
    /// Current-line highlight color.
    pub current_line: Hsla,
    /// Gutter background color.
    pub gutter_background: Hsla,
    /// Gutter divider color.
    pub gutter_border: Hsla,
    /// Line number color.
    pub line_number: Hsla,
    /// Active line number color.
    pub line_number_active: Hsla,
    /// Composition underline color.
    pub composition_underline: Hsla,
}

impl EditorPalette {
    /// Derives the palette from one theme.
    #[must_use]
    pub fn new(theme: &UmarkTheme) -> Self {
        let EditorTheme {
            background,
            foreground,
            caret,
            selection_active,
            selection_inactive,
            current_line,
            gutter_background,
            gutter_border,
            line_number,
            line_number_active,
            composition_underline,
            ..
        } = &theme.editor;
        Self {
            background: color_to_hsla(*background),
            foreground: color_to_hsla(*foreground),
            caret: color_to_hsla(*caret),
            selection_active: color_to_hsla(*selection_active),
            selection_inactive: color_to_hsla(*selection_inactive),
            current_line: color_to_hsla(*current_line),
            gutter_background: color_to_hsla(*gutter_background),
            gutter_border: color_to_hsla(*gutter_border),
            line_number: color_to_hsla(*line_number),
            line_number_active: color_to_hsla(*line_number_active),
            composition_underline: color_to_hsla(*composition_underline),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{color_to_hsla, color_to_rgba, font_role_to_family, text_weight_to_font_weight};
    use gpui::FontWeight;
    use umark_theme::{Color, FontRole, TextWeight};

    #[test]
    fn opaque_white_converts_exactly() {
        let white = Color::rgb(255, 255, 255);
        let rgba = color_to_rgba(white);
        assert!((rgba.r - 1.0).abs() < 1e-6);
        assert!((rgba.a - 1.0).abs() < 1e-6);
        let hsla = color_to_hsla(white);
        assert!((hsla.a - 1.0).abs() < 1e-6);
        assert!((hsla.l - 1.0).abs() < 1e-5, "white lightness {}", hsla.l);
    }

    #[test]
    fn alpha_scales_linearly() {
        let translucent = Color::rgba(0, 0, 0, 0x40);
        let rgba = color_to_rgba(translucent);
        assert!((rgba.a - 64.0 / 255.0).abs() < 1e-6);
        assert_eq!(rgba.r, 0.0);
    }

    #[test]
    fn accent_blue_keeps_channels() {
        let accent = Color::from_rgb_hex(0x00_7A_FF);
        let rgba = color_to_rgba(accent);
        assert!((rgba.b - 1.0).abs() < 1e-6);
        assert!(rgba.r.abs() < 1e-6);
        assert!((rgba.g - f32::from(0x7A_u8) / 255.0).abs() < 1e-6);
    }

    #[test]
    fn weights_map_to_gpui_constants() {
        assert_eq!(
            text_weight_to_font_weight(TextWeight::Regular),
            FontWeight::NORMAL
        );
        assert_eq!(
            text_weight_to_font_weight(TextWeight::Medium),
            FontWeight::MEDIUM
        );
        assert_eq!(
            text_weight_to_font_weight(TextWeight::Semibold),
            FontWeight::SEMIBOLD
        );
        assert_eq!(
            text_weight_to_font_weight(TextWeight::Bold),
            FontWeight::BOLD
        );
    }

    #[test]
    fn font_roles_resolve_to_families() {
        assert_eq!(font_role_to_family(&FontRole::SystemUi), ".SystemUIFont");
        assert_eq!(font_role_to_family(&FontRole::SystemMonospace), "Menlo");
        assert_eq!(
            font_role_to_family(&FontRole::Named(String::from("SF Pro"))),
            "SF Pro"
        );
    }

    #[test]
    fn palette_derives_from_builtin_theme() {
        let theme = umark_theme::umark_light();
        let palette = super::EditorPalette::new(&theme);
        let background_rgba = gpui::Rgba::from(palette.background);
        let expected = color_to_rgba(theme.editor.background);
        assert_eq!(background_rgba.r, expected.r);
        assert_eq!(background_rgba.a, expected.a);
    }
}
