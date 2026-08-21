//! Fully owned renderer-neutral inline semantics.

use crate::document::RenderNodeId;
use crate::image::ImageInline;

/// A semantic inline node with snapshot-local identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RenderInline {
    /// Identity unique within the containing render document.
    pub id: RenderNodeId,
    /// Semantic inline content.
    pub kind: RenderInlineKind,
}

impl RenderInline {
    /// Appends this node's textual meaning using an explicit extraction policy.
    ///
    /// Link destinations and image destinations are never appended. Raw content is
    /// inert and is included only when the policy explicitly requests its source.
    pub fn append_plain_text(&self, output: &mut String, options: PlainTextOptions) {
        match &self.kind {
            RenderInlineKind::Text(text) | RenderInlineKind::InlineCode(text) => {
                output.push_str(text);
            }
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => {
                append_children(children, output, options);
            }
            RenderInlineKind::Link(link) => append_children(&link.children, output, options),
            RenderInlineKind::Image(image) => append_children(&image.alt, output, options),
            RenderInlineKind::SoftBreak | RenderInlineKind::HardBreak => {
                output.push(options.breaks.as_char());
            }
            RenderInlineKind::Raw(raw) => {
                if options.raw == RawTextPolicy::IncludeSource {
                    output.push_str(&raw.source);
                }
            }
        }
    }
}

/// Inline semantics shared by Preview, Quick Look, and export renderers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RenderInlineKind {
    /// Literal text.
    Text(String),
    /// Emphasized children.
    Emphasis(Vec<RenderInline>),
    /// Strongly emphasized children.
    Strong(Vec<RenderInline>),
    /// Struck-through children.
    Strikethrough(Vec<RenderInline>),
    /// Literal inline-code content.
    InlineCode(String),
    /// Link semantics; URL safety remains a renderer responsibility.
    Link(LinkInline),
    /// Image semantics with structured alternative content.
    Image(ImageInline),
    /// A source soft line break.
    SoftBreak,
    /// A source hard line break.
    HardBreak,
    /// Inert raw source retained according to an explicit policy.
    Raw(RawInline),
}

/// A semantic link and its label children.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkInline {
    /// Destination exactly as parsed; no scheme is executed or rewritten here.
    pub destination: String,
    /// Optional Markdown title represented as an owned string.
    pub title: String,
    /// Label nodes shown to the user.
    pub children: Vec<RenderInline>,
    /// Whether Markdown recognized this as an autolink.
    pub autolink: bool,
}

/// Classification for inert raw inline content.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RawInlineKind {
    /// Raw HTML retained as source and never executed by this model.
    Html,
    /// Syntax belonging to an unsupported extension.
    UnsupportedExtension,
    /// Parser fallback that could not be represented structurally.
    ParseFallback,
}

/// Inert, fully owned raw inline source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RawInline {
    /// Why the raw source is present.
    pub kind: RawInlineKind,
    /// Exact owned source; consumers must not execute it implicitly.
    pub source: String,
}

/// Text emitted for a semantic soft or hard break.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum BreakText {
    /// Emit one ASCII space.
    Space,
    /// Emit one line-feed character.
    Newline,
}

impl BreakText {
    const fn as_char(self) -> char {
        match self {
            Self::Space => ' ',
            Self::Newline => '\n',
        }
    }
}

/// Explicit treatment of inert raw source during plain-text extraction.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RawTextPolicy {
    /// Ignore raw source.
    Omit,
    /// Append raw source verbatim without executing it.
    IncludeSource,
}

/// Explicit policy for extracting plain text from semantic nodes.
///
/// No `Default` implementation is provided so every call site chooses how raw
/// source and line breaks should be represented.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PlainTextOptions {
    /// Representation used for both soft and hard breaks.
    pub breaks: BreakText,
    /// Treatment of raw source.
    pub raw: RawTextPolicy,
}

impl PlainTextOptions {
    /// Creates an explicit extraction policy.
    #[must_use]
    pub const fn new(breaks: BreakText, raw: RawTextPolicy) -> Self {
        Self { breaks, raw }
    }
}

fn append_children(children: &[RenderInline], output: &mut String, options: PlainTextOptions) {
    for child in children {
        child.append_plain_text(output, options);
    }
}
