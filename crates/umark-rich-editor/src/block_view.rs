//! Bounded presentation planning for one mounted rich block.

use umark_document::{DocumentBuffer, SourceSpan};
use umark_markdown::Editability;

use crate::projection::{ProjectionError, RichBlockKind, RichBlockProjection};
use crate::visual_text_index::{VisualRange, VisualUtf16Offset};

/// A single exceptionally large editable block is not shaped in full.
pub const GIANT_RICH_BLOCK_UTF8_BYTES: usize = 1024 * 1024;

/// Renderer-neutral decision for one mounted block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichBlockPresentation {
    /// Shape and paint the projected block normally.
    Projected,
    /// Keep the source safe and offer editing through the bounded Split view.
    EditInSplitFallback,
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
}

impl RichBlockViewModel {
    /// Plans one block without allocating its text.
    #[must_use]
    pub fn from_projection(block_index: usize, block: &RichBlockProjection) -> Self {
        Self {
            block_index,
            source_span: block.source_span,
            kind: block.kind,
            editability: block.editability,
            visual_utf16_len: block.visual_map.len_utf16(),
            presentation: if block.visual_map.len_utf8().get() > GIANT_RICH_BLOCK_UTF8_BYTES {
                RichBlockPresentation::EditInSplitFallback
            } else {
                RichBlockPresentation::Projected
            },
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
    if block.visual_map.len_utf8().get() > GIANT_RICH_BLOCK_UTF8_BYTES {
        return Err(ProjectionError::GiantBlockRequiresSplit {
            bytes: block.visual_map.len_utf8().get(),
            limit: GIANT_RICH_BLOCK_UTF8_BYTES,
        });
    }
    Ok(block.visual_map.text_for_utf16_range(
        document,
        VisualRange::try_new(VisualUtf16Offset::new(0), block.visual_map.len_utf16())?,
    )?)
}
