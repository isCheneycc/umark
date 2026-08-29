//! Source-anchored state for one Rich editing unit with visible Markdown syntax.
//!
//! The active unit retains its parser-backed Rich presentation. Only exact
//! source markers and atomic source spellings inside the unit become visible.
//! Canonical bytes remain exclusively in the shared `DocumentBuffer`.

use core::fmt;

use gpui::{Bounds, Pixels};
use umark_document::{AnchorBias, DocumentRevision, SourceSpan, TextAnchor, Utf8Offset};

use crate::projection::{RichBlockKind, RichProjection, RichStyleRun};
use crate::semantic_projection::RichSemanticRegionKind;
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

/// Presentation selected for one Rich Editor block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichBlockDisplayMode {
    /// Parser-backed Rich presentation with Markdown syntax suppressed.
    Rich,
    /// Rich presentation with exact syntax visible in one editing unit.
    FocusedSyntax,
}

/// Smallest parser-proven unit that may reveal and edit exact Markdown syntax.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FocusedSyntaxUnitKind {
    /// One top-level paragraph.
    Paragraph,
    /// One heading with its original typography.
    Heading,
    /// One item inside a top-level or nested list.
    ListItem,
    /// One paragraph inside a block quote.
    QuoteParagraph,
    /// One complete fenced-code block.
    FencedCode,
    /// One exact thematic-break marker (`---`, `***`, `___`, or spaced equivalents).
    ThematicBreak,
}

/// Pure source-qualified editing-unit decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusedSyntaxUnit {
    /// Projection-local owner block.
    pub owner_block_index: usize,
    /// Exact source extent whose syntax becomes visible and editable.
    pub source_span: SourceSpan,
    /// Product-level editing-unit classification.
    pub unit_kind: FocusedSyntaxUnitKind,
}

/// Typed product decision for one focused-syntax activation request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusedSyntaxActivation {
    /// Activate one parser-proven editable unit.
    Activate(FocusedSyntaxUnit),
    /// Mounted geometry did not identify an editable semantic unit.
    NoEditableUnit,
    /// The exact owning structure requires an explicit Split-editing intent.
    RequiresSplit {
        /// Exact canonical span to reveal after an explicit mode change.
        source_span: SourceSpan,
    },
}

/// One frame-local semantic row target derived from mounted shaped geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusedSyntaxHitTarget {
    /// Projection-local owner block.
    pub owner_block_index: usize,
    /// Exact parser-proven editing unit.
    pub source_span: SourceSpan,
    /// Product-level editing-unit classification.
    pub unit_kind: FocusedSyntaxUnitKind,
    /// Semantic nesting depth used to prefer the deepest list/quote unit.
    pub depth: u32,
    /// Window-space bounds of exactly one shaped visual line.
    pub bounds: Bounds<Pixels>,
}

impl FocusedSyntaxHitTarget {
    /// Returns the source-qualified unit represented by this shaped row.
    #[must_use]
    pub const fn unit(self) -> FocusedSyntaxUnit {
        FocusedSyntaxUnit {
            owner_block_index: self.owner_block_index,
            source_span: self.source_span,
            unit_kind: self.unit_kind,
        }
    }
}

/// One exact source marker made visible by a focused syntax patch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SyntaxMarkerSegment {
    /// Canonical source spelling; no source bytes are retained here.
    pub source_span: SourceSpan,
    /// Patched block-local visual range.
    pub visual_range: VisualRange<VisualUtf8Offset>,
}

/// One semantic atomic segment replaced by its exact source spelling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusedSyntaxSegment {
    /// Canonical source spelling; no source bytes are retained here.
    pub source_span: SourceSpan,
    /// Patched block-local visual range.
    pub visual_range: VisualRange<VisualUtf8Offset>,
}

/// Bounded presentation-only result of revealing syntax in one editing unit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FocusedSyntaxPatch {
    /// Projection-local owner block.
    pub owner_block_index: usize,
    /// Exact active editing-unit source extent.
    pub source_span: SourceSpan,
    /// Hidden Markdown markers that became visible.
    pub visible_markers: Vec<SyntaxMarkerSegment>,
    /// Atomic semantic visuals replaced by exact source spelling.
    pub source_overrides: Vec<FocusedSyntaxSegment>,
    /// Rich styles remapped onto the patched visual geometry.
    pub retained_style_runs: Vec<RichStyleRun>,
}

/// Stable identity for the one Rich unit currently exposing Markdown syntax.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FocusedSyntaxRegion {
    /// Projection-local owner block.
    pub owner_block_index: usize,
    /// Exact current editing-unit source extent.
    pub source_span: SourceSpan,
    /// Source anchor used to relocate the unit after an accepted parse.
    pub source_anchor: TextAnchor,
    /// Document revision represented by `source_span`.
    pub revision: DocumentRevision,
    /// Product-level editing-unit classification.
    pub unit_kind: FocusedSyntaxUnitKind,
    pub(crate) restore: Option<crate::projection::FocusedSyntaxRestore>,
}

impl FocusedSyntaxRegion {
    pub(crate) const fn new(
        unit: FocusedSyntaxUnit,
        source_anchor: TextAnchor,
        revision: DocumentRevision,
        restore: crate::projection::FocusedSyntaxRestore,
    ) -> Self {
        Self {
            owner_block_index: unit.owner_block_index,
            source_span: unit.source_span,
            source_anchor,
            revision,
            unit_kind: unit.unit_kind,
            restore: Some(restore),
        }
    }

    /// Current projection-local owner block index.
    #[must_use]
    pub const fn block_index(&self) -> usize {
        self.owner_block_index
    }
}

/// Why a source position cannot become a focused syntax editing unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusedSyntaxError {
    /// No projection block owns the requested source position.
    MissingOwner { offset: Utf8Offset },
    /// The owning block is deliberately routed to Split editing.
    UnsupportedStructure {
        block_index: usize,
        source_span: SourceSpan,
    },
    /// A structured block had no safe semantic child at the source position.
    MissingSemanticUnit {
        block_index: usize,
        offset: Utf8Offset,
    },
}

impl fmt::Display for FocusedSyntaxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingOwner { offset } => {
                write!(
                    formatter,
                    "no Rich block owns source offset {}",
                    offset.get()
                )
            }
            Self::UnsupportedStructure {
                block_index,
                source_span,
            } => write!(
                formatter,
                "block {block_index} at {}..{} requires Split editing",
                source_span.start().get(),
                source_span.end().get()
            ),
            Self::MissingSemanticUnit {
                block_index,
                offset,
            } => write!(
                formatter,
                "block {block_index} has no safe syntax unit at source offset {}",
                offset.get()
            ),
        }
    }
}

impl std::error::Error for FocusedSyntaxError {}

/// Resolves the smallest safe syntax editing unit at a canonical source offset.
///
/// This function is deliberately UI-neutral. Pointer handlers provide only an
/// exact source offset and never reconstruct Markdown structure themselves.
pub fn focused_syntax_unit_at_source(
    projection: &RichProjection,
    source_offset: Utf8Offset,
) -> Result<FocusedSyntaxUnit, FocusedSyntaxError> {
    let block_index = projection.block_for_focused_source(source_offset).ok_or(
        FocusedSyntaxError::MissingOwner {
            offset: source_offset,
        },
    )?;
    let block = projection
        .block(block_index)
        .ok_or(FocusedSyntaxError::MissingOwner {
            offset: source_offset,
        })?;
    let whole_block = |unit_kind| FocusedSyntaxUnit {
        owner_block_index: block_index,
        source_span: block.source_span,
        unit_kind,
    };
    match block.kind {
        RichBlockKind::Paragraph | RichBlockKind::SyntheticEmpty => {
            Ok(whole_block(FocusedSyntaxUnitKind::Paragraph))
        }
        RichBlockKind::Heading(_) => Ok(whole_block(FocusedSyntaxUnitKind::Heading)),
        RichBlockKind::FencedCode => Ok(whole_block(FocusedSyntaxUnitKind::FencedCode)),
        RichBlockKind::List { .. } => deepest_region_unit(
            projection,
            block_index,
            source_offset,
            |kind| matches!(kind, RichSemanticRegionKind::ListItem { .. }),
            FocusedSyntaxUnitKind::ListItem,
        ),
        RichBlockKind::BlockQuote => deepest_region_unit(
            projection,
            block_index,
            source_offset,
            |kind| matches!(kind, RichSemanticRegionKind::QuoteParagraph),
            FocusedSyntaxUnitKind::QuoteParagraph,
        ),
        RichBlockKind::ThematicBreak => thematic_break_unit(projection, block_index),
        RichBlockKind::Table
        | RichBlockKind::Raw(_)
        | RichBlockKind::ReadOnlyStructured
        | RichBlockKind::RawFallback
        | RichBlockKind::PendingReparse => Err(FocusedSyntaxError::UnsupportedStructure {
            block_index,
            source_span: block.source_span,
        }),
    }
}

/// Resolves the smallest safe syntax unit owned by an exact Selection head.
///
/// Unlike source-offset lookup, this preserves the caret side of a half-open
/// boundary. A head resting on a previous exclusive end, blank source gap, or
/// virtual block separator cannot activate the following unit.
pub fn focused_syntax_unit_at_head(
    projection: &RichProjection,
    head: TextAnchor,
) -> Result<FocusedSyntaxUnit, FocusedSyntaxError> {
    let block_index =
        projection
            .block_for_focused_head(head)
            .ok_or(FocusedSyntaxError::MissingOwner {
                offset: head.offset,
            })?;
    focused_syntax_unit_in_block_at_head(projection, block_index, head)
}

pub(crate) fn focused_syntax_unit_in_block_at_head(
    projection: &RichProjection,
    block_index: usize,
    head: TextAnchor,
) -> Result<FocusedSyntaxUnit, FocusedSyntaxError> {
    let block = projection
        .block(block_index)
        .ok_or(FocusedSyntaxError::MissingOwner {
            offset: head.offset,
        })?;
    let whole_block = |unit_kind| FocusedSyntaxUnit {
        owner_block_index: block_index,
        source_span: block.source_span,
        unit_kind,
    };
    match block.kind {
        RichBlockKind::Paragraph | RichBlockKind::SyntheticEmpty => {
            Ok(whole_block(FocusedSyntaxUnitKind::Paragraph))
        }
        RichBlockKind::Heading(_) => Ok(whole_block(FocusedSyntaxUnitKind::Heading)),
        RichBlockKind::FencedCode => Ok(whole_block(FocusedSyntaxUnitKind::FencedCode)),
        RichBlockKind::List { .. } => deepest_region_unit_at_head(
            projection,
            block_index,
            head,
            |kind| matches!(kind, RichSemanticRegionKind::ListItem { .. }),
            FocusedSyntaxUnitKind::ListItem,
        ),
        RichBlockKind::BlockQuote => deepest_region_unit_at_head(
            projection,
            block_index,
            head,
            |kind| matches!(kind, RichSemanticRegionKind::QuoteParagraph),
            FocusedSyntaxUnitKind::QuoteParagraph,
        ),
        RichBlockKind::ThematicBreak => {
            let unit = thematic_break_unit(projection, block_index)?;
            if head_enters_span(head, unit.source_span) {
                Ok(unit)
            } else {
                Err(FocusedSyntaxError::MissingSemanticUnit {
                    block_index,
                    offset: head.offset,
                })
            }
        }
        RichBlockKind::Table
        | RichBlockKind::Raw(_)
        | RichBlockKind::ReadOnlyStructured
        | RichBlockKind::RawFallback
        | RichBlockKind::PendingReparse => Err(FocusedSyntaxError::UnsupportedStructure {
            block_index,
            source_span: block.source_span,
        }),
    }
}

/// Separates a geometry miss from a genuinely unsupported Rich structure.
///
/// This resolver is pure and never requests a product mode change.
#[must_use]
pub fn focused_syntax_activation_at_source(
    projection: &RichProjection,
    source_offset: Utf8Offset,
) -> FocusedSyntaxActivation {
    match focused_syntax_unit_at_source(projection, source_offset) {
        Ok(unit) => FocusedSyntaxActivation::Activate(unit),
        Err(
            FocusedSyntaxError::MissingOwner { .. }
            | FocusedSyntaxError::MissingSemanticUnit { .. },
        ) => FocusedSyntaxActivation::NoEditableUnit,
        Err(FocusedSyntaxError::UnsupportedStructure { source_span, .. }) => {
            FocusedSyntaxActivation::RequiresSplit { source_span }
        }
    }
}

/// Separates a Selection-head boundary miss from an unsupported Rich unit.
#[must_use]
pub fn focused_syntax_activation_at_head(
    projection: &RichProjection,
    head: TextAnchor,
) -> FocusedSyntaxActivation {
    match focused_syntax_unit_at_head(projection, head) {
        Ok(unit) => FocusedSyntaxActivation::Activate(unit),
        Err(
            FocusedSyntaxError::MissingOwner { .. }
            | FocusedSyntaxError::MissingSemanticUnit { .. },
        ) => FocusedSyntaxActivation::NoEditableUnit,
        Err(FocusedSyntaxError::UnsupportedStructure { source_span, .. }) => {
            FocusedSyntaxActivation::RequiresSplit { source_span }
        }
    }
}

/// Exact thematic-break marker span (`---`, `***`, `___`, or spaced equivalents).
///
/// The owning block may include a leading blank or trailing newline. Those
/// bytes are not the editing unit; only the marker should become visible.
pub(crate) fn thematic_break_marker_span(
    projection: &RichProjection,
    block_index: usize,
) -> Option<SourceSpan> {
    let block = projection.block(block_index)?;
    if !matches!(block.kind, RichBlockKind::ThematicBreak) {
        return None;
    }
    projection
        .semantic_regions(block_index)
        .into_iter()
        .flatten()
        .find_map(|region| {
            matches!(
                region.kind,
                crate::semantic_projection::RichSemanticRegionKind::ThematicBreak
            )
            .then_some(region.source_span)
        })
        .or(Some(block.source_span))
}

fn thematic_break_unit(
    projection: &RichProjection,
    block_index: usize,
) -> Result<FocusedSyntaxUnit, FocusedSyntaxError> {
    let source_span = thematic_break_marker_span(projection, block_index).ok_or(
        FocusedSyntaxError::MissingOwner {
            offset: Utf8Offset::new(0),
        },
    )?;
    Ok(FocusedSyntaxUnit {
        owner_block_index: block_index,
        source_span,
        unit_kind: FocusedSyntaxUnitKind::ThematicBreak,
    })
}

fn head_enters_span(head: TextAnchor, span: SourceSpan) -> bool {
    if span.contains(head.offset) {
        return span.start() != head.offset || head.bias != AnchorBias::Before;
    }
    span.end() == head.offset && head.bias == AnchorBias::Before
}

fn deepest_region_unit(
    projection: &RichProjection,
    block_index: usize,
    source_offset: Utf8Offset,
    accepts: impl Fn(&RichSemanticRegionKind) -> bool,
    unit_kind: FocusedSyntaxUnitKind,
) -> Result<FocusedSyntaxUnit, FocusedSyntaxError> {
    let region = projection
        .semantic_regions(block_index)
        .into_iter()
        .flatten()
        .filter(|region| {
            accepts(&region.kind)
                && (region.source_span.contains(source_offset)
                    || region.source_span.end() == source_offset)
        })
        .max_by_key(|region| {
            (
                region.source_span.contains(source_offset),
                region.depth,
                core::cmp::Reverse(region.source_span.len_bytes()),
            )
        })
        .ok_or(FocusedSyntaxError::MissingSemanticUnit {
            block_index,
            offset: source_offset,
        })?;
    Ok(FocusedSyntaxUnit {
        owner_block_index: block_index,
        source_span: region.source_span,
        unit_kind,
    })
}

fn deepest_region_unit_at_head(
    projection: &RichProjection,
    block_index: usize,
    head: TextAnchor,
    accepts: impl Fn(&RichSemanticRegionKind) -> bool,
    unit_kind: FocusedSyntaxUnitKind,
) -> Result<FocusedSyntaxUnit, FocusedSyntaxError> {
    let regions = projection
        .semantic_regions(block_index)
        .into_iter()
        .flatten()
        .filter(|region| accepts(&region.kind));
    let region = match head.bias {
        umark_document::AnchorBias::Before => regions
            .filter(|region| {
                region.source_span.end() == head.offset
                    || (region.source_span.contains(head.offset)
                        && region.source_span.start() != head.offset)
            })
            .max_by_key(|region| {
                (
                    region.source_span.end() == head.offset,
                    region.depth,
                    core::cmp::Reverse(region.source_span.len_bytes()),
                )
            }),
        umark_document::AnchorBias::After => regions
            .filter(|region| region.source_span.contains(head.offset))
            .max_by_key(|region| {
                (
                    region.depth,
                    core::cmp::Reverse(region.source_span.len_bytes()),
                )
            }),
    }
    .ok_or(FocusedSyntaxError::MissingSemanticUnit {
        block_index,
        offset: head.offset,
    })?;
    Ok(FocusedSyntaxUnit {
        owner_block_index: block_index,
        source_span: region.source_span,
        unit_kind,
    })
}
