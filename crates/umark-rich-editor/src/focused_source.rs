//! Source-anchored state for the one Rich block shown as exact Markdown.
//!
//! This state owns geometry and projection metadata only. Source bytes remain
//! exclusively in the shared `DocumentBuffer` and are read lazily for paint or
//! platform input.

use umark_document::{DocumentRevision, SourceSpan, TextAnchor};

/// Presentation selected for one Rich Editor block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichBlockDisplayMode {
    /// Parser-backed rich presentation with Markdown markers suppressed.
    Rich,
    /// Exact source spelling for the one active top-level block.
    FocusedSource,
}

/// Stable identity and current geometry for the one source-focused block.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FocusedSourceBlock {
    /// Source anchor used to relocate the block after an accepted parse.
    pub source_anchor: TextAnchor,
    /// Exact current top-level source extent.
    pub source_span: SourceSpan,
    /// Document revision represented by `source_span`.
    pub revision: DocumentRevision,
    pub(crate) block_index: usize,
    pub(crate) restore: Option<crate::projection::FocusedSourceRestore>,
}

impl FocusedSourceBlock {
    pub(crate) const fn new(
        source_anchor: TextAnchor,
        source_span: SourceSpan,
        revision: DocumentRevision,
        block_index: usize,
        restore: crate::projection::FocusedSourceRestore,
    ) -> Self {
        Self {
            source_anchor,
            source_span,
            revision,
            block_index,
            restore: Some(restore),
        }
    }

    /// Current projection-local block index.
    #[must_use]
    pub const fn block_index(&self) -> usize {
        self.block_index
    }
}
