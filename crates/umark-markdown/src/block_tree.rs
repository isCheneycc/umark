//! Fully owned block structure used by source-aware editors.

use umark_document::SourceSpan;
use umark_render_model::{HeadingLevel, RenderNodeId};

use crate::inline_tree::ParsedInline;

/// Describes how safely a parsed node can participate in structural editing.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Editability {
    /// Source markers and content ranges are complete enough for lossless edits.
    LosslessEditable,
    /// The node is semantically structured but must not be rewritten yet.
    ReadOnlyStructured,
    /// The node preserves raw source because no lossless structure is available.
    RawFallback,
}

/// Source-aware block classification independent of Comrak's AST values.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ParsedBlockKind {
    /// Paragraph.
    Paragraph,
    /// ATX or Setext heading.
    Heading {
        /// Semantic heading level.
        level: HeadingLevel,
    },
    /// Block quotation.
    BlockQuote,
    /// Ordered or bullet list container.
    List,
    /// One item within a list.
    ListItem,
    /// Fenced or indented code block.
    CodeBlock,
    /// GFM table.
    Table,
    /// Thematic break.
    ThematicBreak,
    /// Front matter retained as inert raw source.
    FrontMatter,
    /// Raw HTML, unsupported syntax, or a conservative parser fallback.
    Raw,
}

/// A fully owned source-aware block node.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedBlock {
    /// Snapshot-local ID shared with the render model and source maps.
    pub id: RenderNodeId,
    /// Block classification.
    pub kind: ParsedBlockKind,
    /// Complete source extent as a half-open UTF-8 byte span.
    pub span: SourceSpan,
    /// Optional content-only extent after excluding structural markers.
    pub content_span: Option<SourceSpan>,
    /// Structural editing capability.
    pub editability: Editability,
    /// Nested block children in source order.
    pub children: Vec<ParsedBlock>,
    /// Inline children for blocks that own inline content.
    pub inlines: Vec<ParsedInline>,
}

/// Top-level parsed block tree for one document snapshot.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BlockTree {
    /// Top-level blocks in source order.
    pub blocks: Vec<ParsedBlock>,
}

impl BlockTree {
    /// Creates a block tree from owned top-level blocks.
    #[must_use]
    pub const fn new(blocks: Vec<ParsedBlock>) -> Self {
        Self { blocks }
    }

    /// Iterates every block depth-first in source order.
    pub fn iter_depth_first(&self) -> impl Iterator<Item = &ParsedBlock> {
        self.blocks.iter().flat_map(ParsedBlock::iter_depth_first)
    }
}

impl ParsedBlock {
    fn iter_depth_first(&self) -> Box<dyn Iterator<Item = &Self> + '_> {
        Box::new(
            core::iter::once(self)
                .chain(self.children.iter().flat_map(ParsedBlock::iter_depth_first)),
        )
    }
}
