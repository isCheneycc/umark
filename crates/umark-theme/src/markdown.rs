//! Markdown content theme tokens shared by editor, preview, and Quick Look.

use crate::color::Color;

/// Markdown semantic color tokens.
///
/// These tokens describe rendered Markdown constructs rather than syntax
/// classes: body and heading text, links, quotes, code spans and blocks,
/// tables, task checkboxes, thematic breaks, raw/HTML regions, and image
/// placeholders. The Rich Editor, Preview, and Quick Look adapters all consume
/// the same values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkdownTheme {
    /// Body paragraph text.
    pub body_text: Color,
    /// Heading text.
    pub heading_text: Color,
    /// Link text.
    pub link: Color,
    /// Link text while hovered.
    pub link_hover: Color,
    /// Block quote text.
    pub quote_text: Color,
    /// Block quote marker bar.
    pub quote_bar: Color,
    /// Block quote container background.
    pub quote_background: Color,
    /// Block quote container border.
    pub quote_border: Color,
    /// Inline code text.
    pub inline_code_text: Color,
    /// Inline code background pill.
    pub inline_code_background: Color,
    /// Fenced code text.
    pub code_text: Color,
    /// Fenced code block background.
    pub code_background: Color,
    /// Fenced code block border.
    pub code_border: Color,
    /// Table cell text.
    pub table_text: Color,
    /// Table border color.
    pub table_border: Color,
    /// Table header row background.
    pub table_header_background: Color,
    /// Alternating table row background.
    pub table_alternate_background: Color,
    /// Unchecked task checkbox.
    pub task_unchecked: Color,
    /// Checked task checkbox.
    pub task_checked: Color,
    /// Thematic break rule.
    pub thematic_break: Color,
    /// Raw (HTML/front matter) region text.
    pub raw_text: Color,
    /// Raw region background.
    pub raw_background: Color,
    /// Raw region border.
    pub raw_border: Color,
    /// Placeholder box for unloaded images.
    pub image_placeholder: Color,
}

impl MarkdownTheme {
    /// Returns the token names required by the semantic theme contract.
    pub const TOKEN_NAMES: [&'static str; 24] = [
        "body_text",
        "heading_text",
        "link",
        "link_hover",
        "quote_text",
        "quote_bar",
        "quote_background",
        "quote_border",
        "inline_code_text",
        "inline_code_background",
        "code_text",
        "code_background",
        "code_border",
        "table_text",
        "table_border",
        "table_header_background",
        "table_alternate_background",
        "task_unchecked",
        "task_checked",
        "thematic_break",
        "raw_text",
        "raw_background",
        "raw_border",
        "image_placeholder",
    ];
}
