//! GPUI adapter for renderer-neutral Rich Editor theme tokens.

use gpui::{Hsla, Rgba, SharedString};
use umark_theme::{Color, FontRole, TextWeight, UmarkTheme};

/// Converts a renderer-neutral color to GPUI RGBA.
#[must_use]
pub fn color_to_rgba(color: Color) -> Rgba {
    Rgba {
        r: f32::from(color.red) / 255.0,
        g: f32::from(color.green) / 255.0,
        b: f32::from(color.blue) / 255.0,
        a: f32::from(color.alpha) / 255.0,
    }
}

/// Converts a renderer-neutral color to GPUI HSLA.
#[must_use]
pub fn color_to_hsla(color: Color) -> Hsla {
    Hsla::from(color_to_rgba(color))
}

/// Converts semantic weight to GPUI weight.
#[must_use]
pub const fn font_weight(weight: TextWeight) -> gpui::FontWeight {
    match weight {
        TextWeight::Regular => gpui::FontWeight::NORMAL,
        TextWeight::Medium => gpui::FontWeight::MEDIUM,
        TextWeight::Semibold => gpui::FontWeight::SEMIBOLD,
        TextWeight::Bold => gpui::FontWeight::BOLD,
    }
}

/// Resolves a renderer-neutral font role.
#[must_use]
pub fn font_family(role: &FontRole) -> SharedString {
    match role {
        FontRole::SystemUi => SharedString::from(".SystemUIFont"),
        FontRole::SystemMonospace => SharedString::from("Menlo"),
        FontRole::Named(name) => SharedString::from(name.clone()),
    }
}

/// Derived Rich Editor colors for one complete theme value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichPalette {
    /// Document surface background.
    pub background: Hsla,
    /// Body text.
    pub body: Hsla,
    /// Heading text.
    pub heading: Hsla,
    /// Insertion caret.
    pub caret: Hsla,
    /// Focused selection.
    pub selection_active: Hsla,
    /// Unfocused selection.
    pub selection_inactive: Hsla,
    /// Marked-text underline.
    pub composition_underline: Hsla,
    /// Read-only fallback text.
    pub muted: Hsla,
    /// Lightweight divider.
    pub divider: Hsla,
    /// Link and primary action accent.
    pub accent: Hsla,
    /// Link-label text.
    pub link: Hsla,
    /// Inline-code text.
    pub inline_code_text: Hsla,
    /// Inline-code background.
    pub inline_code_background: Hsla,
    /// Inert raw-inline text.
    pub raw_text: Hsla,
}

impl RichPalette {
    /// Derives every product color from semantic theme tokens.
    #[must_use]
    pub fn new(theme: &UmarkTheme) -> Self {
        Self {
            background: color_to_hsla(theme.editor.background),
            body: color_to_hsla(theme.markdown.body_text),
            heading: color_to_hsla(theme.markdown.heading_text),
            caret: color_to_hsla(theme.editor.caret),
            selection_active: color_to_hsla(theme.editor.selection_active),
            selection_inactive: color_to_hsla(theme.editor.selection_inactive),
            composition_underline: color_to_hsla(theme.editor.composition_underline),
            muted: color_to_hsla(theme.chrome.text_secondary),
            divider: color_to_hsla(theme.chrome.border_subtle),
            accent: color_to_hsla(theme.chrome.accent),
            link: color_to_hsla(theme.markdown.link),
            inline_code_text: color_to_hsla(theme.markdown.inline_code_text),
            inline_code_background: color_to_hsla(theme.markdown.inline_code_background),
            raw_text: color_to_hsla(theme.markdown.raw_text),
        }
    }
}
