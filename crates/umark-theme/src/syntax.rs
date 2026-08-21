//! Source syntax highlight tokens for the Tree-sitter source mode.

use crate::color::Color;

/// Syntax color tokens for source-mode highlighting.
///
/// Tokens are semantic classes (keyword, string, heading marker, ...) rather
/// than Tree-sitter capture names; the highlighting layer maps captures onto
/// these classes so the theme never depends on a grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntaxTheme {
    /// Comments.
    pub comment: Color,
    /// Punctuation such as brackets and delimiters.
    pub punctuation: Color,
    /// Keywords.
    pub keyword: Color,
    /// String literals.
    pub string: Color,
    /// Numeric literals.
    pub number: Color,
    /// Boolean literals.
    pub boolean: Color,
    /// Function and method names.
    pub function: Color,
    /// Type and class names.
    pub type_name: Color,
    /// Plain identifiers.
    pub variable: Color,
    /// Object properties and fields.
    pub property: Color,
    /// Markup tags such as HTML elements.
    pub tag: Color,
    /// Tag attributes.
    pub attribute: Color,
    /// Escape sequences.
    pub escape: Color,
    /// Link and image destinations.
    pub link_destination: Color,
    /// Heading markers such as `#`.
    pub heading_marker: Color,
    /// List markers such as `-` and `1.`.
    pub list_marker: Color,
    /// Code fence markers and info strings.
    pub code_fence: Color,
    /// Emphasis (`*`) markers.
    pub emphasis_marker: Color,
    /// Strong (`**`) markers.
    pub strong_marker: Color,
    /// Strikethrough (`~~`) markers.
    pub strike_marker: Color,
}

impl SyntaxTheme {
    /// Returns the token names required by the semantic theme contract.
    pub const TOKEN_NAMES: [&'static str; 20] = [
        "comment",
        "punctuation",
        "keyword",
        "string",
        "number",
        "boolean",
        "function",
        "type_name",
        "variable",
        "property",
        "tag",
        "attribute",
        "escape",
        "link_destination",
        "heading_marker",
        "list_marker",
        "code_fence",
        "emphasis_marker",
        "strong_marker",
        "strike_marker",
    ];

    /// Iterates over every token color in declaration order.
    ///
    /// Used by validation and tests to assert that no token is missing or
    /// transparent.
    pub fn colors(&self) -> impl Iterator<Item = Color> + '_ {
        [
            self.comment,
            self.punctuation,
            self.keyword,
            self.string,
            self.number,
            self.boolean,
            self.function,
            self.type_name,
            self.variable,
            self.property,
            self.tag,
            self.attribute,
            self.escape,
            self.link_destination,
            self.heading_marker,
            self.list_marker,
            self.code_fence,
            self.emphasis_marker,
            self.strong_marker,
            self.strike_marker,
        ]
        .into_iter()
    }
}
