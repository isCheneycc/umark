//! GPUI adapter for renderer-neutral Rich Editor theme tokens.

use gpui::{Hsla, Rgba, SharedString};
use umark_theme::{Color, FontRole, TextWeight, UmarkTheme};

use crate::presentation::RichPaletteToken;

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
    /// Markdown syntax revealed inside the active Rich editing unit.
    pub syntax_marker: Hsla,
    /// Link-label text.
    pub link: Hsla,
    /// Inline-code text.
    pub inline_code_text: Hsla,
    /// Inline-code background.
    pub inline_code_background: Hsla,
    /// Inert raw-inline text.
    pub raw_text: Hsla,
    /// Block-quote text.
    pub quote_text: Hsla,
    /// Block-quote rule.
    pub quote_bar: Hsla,
    /// Block-quote container background.
    pub quote_background: Hsla,
    /// Block-quote container border.
    pub quote_border: Hsla,
    /// Fenced-code text.
    pub code_block_text: Hsla,
    /// Fenced-code background.
    pub code_block_background: Hsla,
    /// Fenced-code border.
    pub code_block_border: Hsla,
    /// Native table text.
    pub table_text: Hsla,
    /// Native table grid.
    pub table_border: Hsla,
    /// Native table header background.
    pub table_header_background: Hsla,
    /// Native table alternating-row background.
    pub table_alternate_background: Hsla,
    /// Unchecked task control.
    pub task_unchecked: Hsla,
    /// Checked task control.
    pub task_checked: Hsla,
    /// Thematic divider.
    pub thematic_break: Hsla,
    /// Inert raw-block background.
    pub raw_background: Hsla,
    /// Inert raw-block border.
    pub raw_border: Hsla,
    /// Atomic image placeholder.
    pub image_placeholder: Hsla,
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
            syntax_marker: color_to_hsla(theme.syntax.punctuation),
            link: color_to_hsla(theme.markdown.link),
            inline_code_text: color_to_hsla(theme.markdown.inline_code_text),
            inline_code_background: color_to_hsla(theme.markdown.inline_code_background),
            raw_text: color_to_hsla(theme.markdown.raw_text),
            quote_text: color_to_hsla(theme.markdown.quote_text),
            quote_bar: color_to_hsla(theme.markdown.quote_bar),
            quote_background: color_to_hsla(theme.markdown.quote_background),
            quote_border: color_to_hsla(theme.markdown.quote_border),
            code_block_text: color_to_hsla(theme.markdown.code_text),
            code_block_background: color_to_hsla(theme.markdown.code_background),
            code_block_border: color_to_hsla(theme.markdown.code_border),
            table_text: color_to_hsla(theme.markdown.table_text),
            table_border: color_to_hsla(theme.markdown.table_border),
            table_header_background: color_to_hsla(theme.markdown.table_header_background),
            table_alternate_background: color_to_hsla(theme.markdown.table_alternate_background),
            task_unchecked: color_to_hsla(theme.markdown.task_unchecked),
            task_checked: color_to_hsla(theme.markdown.task_checked),
            thematic_break: color_to_hsla(theme.markdown.thematic_break),
            raw_background: color_to_hsla(theme.markdown.raw_background),
            raw_border: color_to_hsla(theme.markdown.raw_border),
            image_placeholder: color_to_hsla(theme.markdown.image_placeholder),
        }
    }

    /// Resolves a renderer-neutral structured-presentation token.
    ///
    /// Keeping this exhaustive mapping at the GPUI boundary prevents paint
    /// plans and views from scattering product RGB literals.
    #[must_use]
    pub const fn resolve(self, token: RichPaletteToken) -> Hsla {
        match token {
            RichPaletteToken::Body => self.body,
            RichPaletteToken::Muted => self.muted,
            RichPaletteToken::Accent => self.accent,
            RichPaletteToken::QuoteText => self.quote_text,
            RichPaletteToken::QuoteBar => self.quote_bar,
            RichPaletteToken::QuoteBackground => self.quote_background,
            RichPaletteToken::QuoteBorder => self.quote_border,
            RichPaletteToken::CodeText => self.code_block_text,
            RichPaletteToken::CodeBackground => self.code_block_background,
            RichPaletteToken::CodeBorder => self.code_block_border,
            RichPaletteToken::TableText => self.table_text,
            RichPaletteToken::TableBorder => self.table_border,
            RichPaletteToken::TableHeaderBackground => self.table_header_background,
            RichPaletteToken::TableAlternateBackground => self.table_alternate_background,
            RichPaletteToken::TaskUnchecked => self.task_unchecked,
            RichPaletteToken::TaskChecked => self.task_checked,
            RichPaletteToken::ThematicBreak => self.thematic_break,
            RichPaletteToken::RawBackground => self.raw_background,
            RichPaletteToken::RawBorder => self.raw_border,
            RichPaletteToken::ImagePlaceholder => self.image_placeholder,
        }
    }
}
