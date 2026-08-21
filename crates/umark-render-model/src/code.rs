//! Renderer-neutral fenced and indented code blocks.

/// Semantic code-block content without syntax-highlighting state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodeBlock {
    /// Literal code text, including Unicode, NUL, and line endings.
    pub literal: String,
    /// Complete fence info string exactly as supplied by the parse layer.
    pub info: String,
    /// First non-empty whitespace-delimited token from `info`.
    pub language: Option<String>,
    /// Whether the source used a fenced rather than indented block.
    pub fenced: bool,
    /// Whether a fenced block has a closing fence.
    pub closed: bool,
}

impl CodeBlock {
    /// Creates a code block and derives its language while retaining full info.
    #[must_use]
    pub fn new(literal: String, info: String, fenced: bool, closed: bool) -> Self {
        let language = derive_language(&info);
        Self {
            literal,
            info,
            language,
            fenced,
            closed,
        }
    }

    pub(crate) fn derived_language(&self) -> Option<String> {
        derive_language(&self.info)
    }
}

fn derive_language(info: &str) -> Option<String> {
    info.split_whitespace().next().map(str::to_owned)
}
