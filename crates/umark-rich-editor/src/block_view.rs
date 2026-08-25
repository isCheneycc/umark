//! Bounded presentation planning for one mounted rich block.

use umark_document::{DocumentBuffer, SourceSpan};
use umark_markdown::Editability;

use crate::projection::{ProjectionError, RichBlockKind, RichBlockProjection, RichProjection};
use crate::visual_text_index::{VisualRange, VisualUtf16Offset};

/// A single exceptionally large block is not shaped in full.
///
/// This is the same invariant used by virtualization and input authorization;
/// presentation must never advertise a larger interactive limit.
pub const GIANT_RICH_BLOCK_UTF8_BYTES: usize = crate::virtualization::MAX_INTERACTIVE_BLOCK_BYTES;

/// Renderer-neutral decision for one mounted block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichBlockPresentation {
    /// Shape and paint the projected block normally.
    Projected,
    /// Keep the source safe and offer editing through the bounded Split view.
    EditInSplitFallback,
}

/// Interaction policy derived without reading or copying block text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichBlockInteraction {
    /// Exact identity regions may be edited in Rich mode.
    Editable,
    /// Semantic content is whole-select/copy only.
    ReadOnly,
    /// The block is intentionally routed to bounded Split editing.
    EditInSplit,
}

/// Small immutable descriptor consumed by the GPUI block element.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RichBlockViewModel {
    /// Block index within the current projection revision.
    pub block_index: usize,
    /// Canonical source geometry used for reveal requests.
    pub source_span: SourceSpan,
    /// Semantic block presentation.
    pub kind: RichBlockKind,
    /// Parser-proven editing capability.
    pub editability: Editability,
    /// Block-local virtual UTF-16 length.
    pub visual_utf16_len: VisualUtf16Offset,
    /// Bounded rendering decision.
    pub presentation: RichBlockPresentation,
    /// Interaction policy for hit-testing and accessibility.
    pub interaction: RichBlockInteraction,
    /// Number of typed semantic regions retained for this block.
    pub semantic_region_count: usize,
}

impl RichBlockViewModel {
    /// Plans one block without allocating its text.
    #[must_use]
    pub fn from_projection(block_index: usize, block: &RichBlockProjection) -> Self {
        Self::from_projection_with_region_count(block_index, block, 0)
    }

    /// Plans one block together with its typed semantic-region count.
    #[must_use]
    pub fn from_rich_projection(block_index: usize, projection: &RichProjection) -> Option<Self> {
        let block = projection.block(block_index)?;
        let region_count = projection
            .semantic_regions(block_index)
            .map_or(0, <[crate::semantic_projection::RichSemanticRegion]>::len);
        Some(Self::from_projection_with_region_count(
            block_index,
            block,
            region_count,
        ))
    }

    fn from_projection_with_region_count(
        block_index: usize,
        block: &RichBlockProjection,
        semantic_region_count: usize,
    ) -> Self {
        let giant = block.visual_map.len_utf8().get() > GIANT_RICH_BLOCK_UTF8_BYTES
            || block.source_span.len_bytes() > GIANT_RICH_BLOCK_UTF8_BYTES;
        let presentation = if giant {
            RichBlockPresentation::EditInSplitFallback
        } else {
            RichBlockPresentation::Projected
        };
        Self {
            block_index,
            source_span: block.source_span,
            kind: block.kind,
            editability: block.editability,
            visual_utf16_len: block.visual_map.len_utf16(),
            presentation,
            interaction: if giant
                || matches!(
                    block.kind,
                    RichBlockKind::Raw(_)
                        | RichBlockKind::RawFallback
                        | RichBlockKind::ThematicBreak
                ) {
                RichBlockInteraction::EditInSplit
            } else if block.permits_identity_editing() {
                RichBlockInteraction::Editable
            } else {
                RichBlockInteraction::ReadOnly
            },
            semantic_region_count,
        }
    }
}

/// Materializes exactly one mounted non-giant block for shaping.
///
/// Callers must inspect [`RichBlockViewModel::presentation`] first. This helper
/// never concatenates multiple blocks or creates a second document string.
pub fn text_for_mounted_block(
    document: &DocumentBuffer,
    block: &RichBlockProjection,
) -> Result<String, ProjectionError> {
    if block.visual_map.len_utf8().get() > GIANT_RICH_BLOCK_UTF8_BYTES
        || block.source_span.len_bytes() > GIANT_RICH_BLOCK_UTF8_BYTES
    {
        return Err(ProjectionError::GiantBlockRequiresSplit {
            bytes: block
                .visual_map
                .len_utf8()
                .get()
                .max(block.source_span.len_bytes()),
            limit: GIANT_RICH_BLOCK_UTF8_BYTES,
        });
    }
    Ok(block.visual_map.text_for_utf16_range(
        document,
        VisualRange::try_new(VisualUtf16Offset::new(0), block.visual_map.len_utf16())?,
    )?)
}
