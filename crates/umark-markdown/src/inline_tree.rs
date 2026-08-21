//! Fully owned inline structure used by source-aware editors.

use umark_document::SourceSpan;
use umark_render_model::RenderNodeId;

use crate::block_tree::Editability;

/// Source-aware inline classification independent of Comrak's AST values.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ParsedInlineKind {
    /// Literal or decoded text.
    Text,
    /// Emphasized content.
    Emphasis,
    /// Strongly emphasized content.
    Strong,
    /// GFM strikethrough content.
    Strikethrough,
    /// Inline code span.
    InlineCode,
    /// Link label and destination.
    Link,
    /// Image label and destination.
    Image,
    /// Soft source line break.
    SoftBreak,
    /// Hard source line break.
    HardBreak,
    /// Raw HTML or conservative unsupported-source fallback.
    Raw,
}

/// A fully owned source-aware inline node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedInline {
    /// Snapshot-local ID shared with the render model and source maps.
    pub id: RenderNodeId,
    /// Inline classification.
    pub kind: ParsedInlineKind,
    /// Complete source extent as a half-open UTF-8 byte span.
    pub span: SourceSpan,
    /// Structural editing capability.
    pub editability: Editability,
    /// Nested inline children in source order.
    pub children: Vec<ParsedInline>,
}

impl ParsedInline {
    /// Iterates this inline and all descendants depth-first in source order.
    pub fn iter_depth_first(&self) -> Box<dyn Iterator<Item = &Self> + '_> {
        Box::new(
            core::iter::once(self).chain(
                self.children
                    .iter()
                    .flat_map(ParsedInline::iter_depth_first),
            ),
        )
    }
}
