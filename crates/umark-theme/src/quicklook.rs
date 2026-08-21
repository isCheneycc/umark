//! Quick Look theme tokens.
//!
//! The tokens stay renderer-neutral; the CSS conversion lives in the future
//! `umark-render-html` Quick Look adapter, never in this crate.

use crate::color::Color;

/// Color tokens for the macOS Quick Look preview HTML surface.
///
/// The set is deliberately narrower than the full Markdown theme: a Quick Look
/// panel renders static content with no editor chrome. No function in this
/// crate generates CSS from these tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickLookTheme {
    /// Full-panel page background.
    pub page_background: Color,
    /// Content column background.
    pub content_background: Color,
    /// Body paragraph text.
    pub body_text: Color,
    /// Secondary text such as captions and metadata.
    pub secondary_text: Color,
    /// Heading text.
    pub heading_text: Color,
    /// Link text.
    pub link: Color,
    /// Hairline border color.
    pub border: Color,
    /// Block quote marker bar.
    pub quote_bar: Color,
    /// Inline code text.
    pub inline_code_text: Color,
    /// Inline code background pill.
    pub inline_code_background: Color,
    /// Fenced code text.
    pub code_text: Color,
    /// Fenced code block background.
    pub code_background: Color,
    /// Table border color.
    pub table_border: Color,
    /// Table header row background.
    pub table_header_background: Color,
    /// Checked task checkbox.
    pub task_checked: Color,
}

impl QuickLookTheme {
    /// Returns the token names required by the semantic theme contract.
    pub const TOKEN_NAMES: [&'static str; 15] = [
        "page_background",
        "content_background",
        "body_text",
        "secondary_text",
        "heading_text",
        "link",
        "border",
        "quote_bar",
        "inline_code_text",
        "inline_code_background",
        "code_text",
        "code_background",
        "table_border",
        "table_header_background",
        "task_checked",
    ];

    /// Iterates over every token color in declaration order.
    pub fn colors(&self) -> impl Iterator<Item = Color> + '_ {
        [
            self.page_background,
            self.content_background,
            self.body_text,
            self.secondary_text,
            self.heading_text,
            self.link,
            self.border,
            self.quote_bar,
            self.inline_code_text,
            self.inline_code_background,
            self.code_text,
            self.code_background,
            self.table_border,
            self.table_header_background,
            self.task_checked,
        ]
        .into_iter()
    }
}
