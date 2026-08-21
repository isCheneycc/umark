//! Source editor theme tokens.

use crate::color::Color;

/// Source-editor color tokens for text, caret, selection, gutter, and
/// diagnostic underlines.
///
/// The editor consumes these tokens through its GPUI adapter; the tokens
/// themselves stay renderer-neutral.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditorTheme {
    /// Editor background.
    pub background: Color,
    /// Default text color.
    pub foreground: Color,
    /// Insertion caret color.
    pub caret: Color,
    /// Selection highlight while the editor has focus.
    pub selection_active: Color,
    /// Selection highlight while the editor lost focus.
    pub selection_inactive: Color,
    /// Current-line highlight behind the caret.
    pub current_line: Color,
    /// Gutter column background.
    pub gutter_background: Color,
    /// Divider between the gutter and the text area.
    pub gutter_border: Color,
    /// Line number color.
    pub line_number: Color,
    /// Active (caret) line number color.
    pub line_number_active: Color,
    /// Rendered whitespace glyph color.
    pub whitespace: Color,
    /// Indent guide color.
    pub indent_guide: Color,
    /// Non-current search match highlight.
    pub find_match: Color,
    /// Current search match highlight.
    pub find_match_current: Color,
    /// Input-method composition underline color.
    pub composition_underline: Color,
    /// Error squiggle/underline color.
    pub error_underline: Color,
    /// Warning squiggle/underline color.
    pub warning_underline: Color,
}

impl EditorTheme {
    /// Returns the token names required by the semantic theme contract.
    pub const TOKEN_NAMES: [&'static str; 17] = [
        "background",
        "foreground",
        "caret",
        "selection_active",
        "selection_inactive",
        "current_line",
        "gutter_background",
        "gutter_border",
        "line_number",
        "line_number_active",
        "whitespace",
        "indent_guide",
        "find_match",
        "find_match_current",
        "composition_underline",
        "error_underline",
        "warning_underline",
    ];
}
