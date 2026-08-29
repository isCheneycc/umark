//! Source-driven Rich Editor projection over one canonical document revision.

use core::fmt;

use umark_document::{
    AnchorBias, AnchorTransform, CharOffset, DocumentBuffer, DocumentError, DocumentRevision,
    Selection, SourceSpan, TextAnchor, Utf8Offset,
};
use umark_markdown::{Editability, ParsedBlockKind, ParsedDocument};
use umark_render_model::{HeadingLevel, ListKind, RawBlockKind, RenderBlockKind, RenderNodeId};

use crate::focused_syntax::{
    FocusedSyntaxPatch, FocusedSyntaxSegment, FocusedSyntaxUnit, SyntaxMarkerSegment,
};
use crate::heading::project_heading;
use crate::paragraph::project_paragraph;
use crate::projection_map::{
    VisualMapError, VisualSegmentKind, VisualSource, VisualSourceMap, VisualSourceMapBuilder,
    transformed_source_span,
};
use crate::semantic_projection::{
    RichSemanticRegion, image_regions_for_block, project_structured_block,
};
use crate::visual_text_index::{
    VisualDocumentIndex, VisualIndexError, VisualRange, VisualUtf8Offset, VisualUtf16Offset,
};

/// Rich block presentation supported by the current projection revision.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RichBlockKind {
    /// A normal editable paragraph.
    Paragraph,
    /// An ATX or conservatively read-only heading.
    Heading(HeadingLevel),
    /// A source-backed list container with semantic item regions.
    List {
        /// Bullet or ordered marker behavior.
        kind: ListKind,
        /// Tight versus loose paragraph spacing.
        tight: bool,
    },
    /// One or more exact block-quote levels.
    BlockQuote,
    /// A closed, exact fenced-code block.
    FencedCode,
    /// A read-only semantic thematic divider.
    ThematicBreak,
    /// A bounded, atomic native table.
    Table,
    /// Inert raw, metadata, or unsupported source.
    Raw(RawBlockKind),
    /// Structured Markdown that is visible but not safely editable yet.
    ReadOnlyStructured,
    /// Unsupported or raw source shown inertly.
    RawFallback,
    /// The zero-width insertion surface used when no parsed block exists.
    SyntheticEmpty,
    /// A source slice shown safely while a structural edit awaits parsing.
    PendingReparse,
}

/// Semantic style applied to a visual range without changing source bytes.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RichStyleKind {
    /// Normal paragraph typography.
    Paragraph,
    /// H1 through H6 typography.
    Heading(HeadingLevel),
    /// Emphasized inline content.
    Emphasis,
    /// Strong inline content.
    Strong,
    /// Struck-through inline content.
    Strikethrough,
    /// Inline-code typography.
    InlineCode,
    /// Link-label presentation.
    Link,
    /// Inert raw-inline presentation.
    Raw,
    /// Exact Markdown marker shown by the focused syntax unit.
    SyntaxMarker,
    /// Visible ordered or bullet marker.
    ListMarker,
    /// Atomic task checkbox.
    TaskCheckbox,
    /// Quote text and semantic quote bars.
    BlockQuote,
    /// Block-code monospace presentation.
    CodeBlock,
    /// Native table text.
    Table,
    /// Inert raw-block presentation.
    RawBlock,
    /// Atomic image placeholder.
    Image,
    /// Thematic-divider presentation.
    ThematicBreak,
}

/// One semantic style over a block-local virtual UTF-8 range.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RichStyleRun {
    /// Exact block-local visual range receiving the style.
    pub range: VisualRange<VisualUtf8Offset>,
    /// Semantic style token; renderer colors remain theme-derived.
    pub kind: RichStyleKind,
}

/// Source-aware projection of one top-level Markdown block.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RichBlockProjection {
    /// Snapshot-local parser/render identity; absent only for the empty surface.
    pub node_id: Option<RenderNodeId>,
    /// Stable source position used for reveal and scroll reconciliation.
    pub source_anchor: TextAnchor,
    /// Complete source extent for this block.
    pub source_span: SourceSpan,
    /// Content-only source extent when the parser proved one.
    pub content_span: Option<SourceSpan>,
    /// Visual block classification.
    pub kind: RichBlockKind,
    /// Parser-proven editing capability.
    pub editability: Editability,
    /// Exact source/visual mapping for this block.
    pub visual_map: VisualSourceMap,
    /// Semantic styling over virtual UTF-8 ranges.
    pub style_runs: Vec<RichStyleRun>,
}

impl RichBlockProjection {
    /// Returns whether ordinary replacement may target identity segments.
    #[must_use]
    pub fn permits_identity_editing(&self) -> bool {
        self.editability == Editability::LosslessEditable
            && matches!(
                self.kind,
                RichBlockKind::Paragraph
                    | RichBlockKind::Heading(_)
                    | RichBlockKind::List { .. }
                    | RichBlockKind::BlockQuote
                    | RichBlockKind::FencedCode
                    | RichBlockKind::SyntheticEmpty
            )
    }

    /// Returns the exact parser-proven ATX `HeadingPrefix` marker span.
    ///
    /// The span contains only the `#` bytes. Leading indentation and the
    /// whitespace separating the prefix from visible content are deliberately
    /// excluded. Setext headings, incomplete marker maps, and optimistic
    /// headings that have not yet received an accepted parse return `None`.
    #[must_use]
    pub fn heading_prefix_span(&self) -> Option<SourceSpan> {
        if !matches!(self.kind, RichBlockKind::Heading(_)) {
            return None;
        }
        self.visual_map.segments().iter().find_map(|segment| {
            (segment.kind() == VisualSegmentKind::HiddenMarker
                && segment.marker_kind() == Some(umark_markdown::MarkerKind::HeadingPrefix))
            .then(|| match segment.source() {
                VisualSource::Span(span) => Some(span),
                VisualSource::Anchor(_) => None,
            })
            .flatten()
        })
    }

    /// Returns the exact structural range removed by ATX Enter/Backspace.
    ///
    /// For an accepted ATX heading this begins at the parser-proven prefix,
    /// thereby preserving any leading indentation, and ends at visible content
    /// (or the block end for an empty heading). An immediately-triggered
    /// optimistic heading may use its one proven hidden trigger run until the
    /// matching parse supplies the exact marker classification.
    #[must_use]
    pub fn heading_prefix_edit_span(&self) -> Option<SourceSpan> {
        if !self.permits_identity_editing() {
            return None;
        }
        let content_start = self
            .content_span
            .map_or(self.source_span.end(), SourceSpan::start);
        let prefix_start = self
            .heading_prefix_span()
            .map(SourceSpan::start)
            .or_else(|| {
                self.visual_map
                    .segments()
                    .iter()
                    .filter_map(|segment| {
                        if segment.kind() != VisualSegmentKind::HiddenMarker
                            || segment.visual_utf16_range().start() != VisualUtf16Offset::new(0)
                        {
                            return None;
                        }
                        match segment.source() {
                            VisualSource::Span(span) if span.end() <= content_start => {
                                Some(span.start())
                            }
                            VisualSource::Span(_) | VisualSource::Anchor(_) => None,
                        }
                    })
                    .min()
            })?;
        SourceSpan::try_new(prefix_start, content_start).ok()
    }
}

/// Immutable projection geometry for one accepted document revision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RichProjection {
    revision: DocumentRevision,
    blocks: Vec<RichBlockProjection>,
    semantic_regions: Vec<Vec<RichSemanticRegion>>,
    visual_index: VisualDocumentIndex,
}

/// Parser-backed presentation retained while one unit reveals exact syntax.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FocusedSyntaxRestore {
    block: RichBlockProjection,
    semantic_regions: Vec<RichSemanticRegion>,
}

#[derive(Clone, Copy, Debug)]
struct FocusedVisualRemap {
    original: VisualRange<VisualUtf8Offset>,
    patched: VisualRange<VisualUtf8Offset>,
    atomic_source_override: bool,
}

impl RichProjection {
    /// Builds a strict parsed/render/source zipper without materializing the
    /// complete Markdown document.
    ///
    /// # Errors
    ///
    /// A stale parsed result, mismatched node identity, invalid source span, or
    /// mapping invariant fails closed instead of producing guessed geometry.
    pub fn build(
        document: &DocumentBuffer,
        parsed: &ParsedDocument,
    ) -> Result<Self, ProjectionError> {
        if parsed.revision != document.revision() {
            return Err(ProjectionError::RevisionMismatch {
                document: document.revision(),
                parsed: parsed.revision,
            });
        }
        let parsed_blocks = &parsed.block_tree.blocks;
        let render_blocks = &parsed.render_document.blocks;
        if parsed_blocks.len() != render_blocks.len() {
            return Err(ProjectionError::ZipperMismatch {
                node_id: None,
                reason: format!(
                    "top-level parsed/render counts differ: {} versus {}",
                    parsed_blocks.len(),
                    render_blocks.len()
                ),
            });
        }

        let mut blocks = Vec::with_capacity(parsed_blocks.len().max(1));
        let mut semantic_regions = Vec::with_capacity(parsed_blocks.len().max(1));
        let mut previous_end = None;
        for (parsed_block, render_block) in parsed_blocks.iter().zip(render_blocks) {
            if parsed_block.id != render_block.id {
                return Err(ProjectionError::ZipperMismatch {
                    node_id: Some(parsed_block.id),
                    reason: format!(
                        "parsed node {} was paired with render node {}",
                        parsed_block.id, render_block.id
                    ),
                });
            }
            if !block_kinds_match(parsed_block.kind, &render_block.kind) {
                return Err(ProjectionError::ZipperMismatch {
                    node_id: Some(parsed_block.id),
                    reason: "parsed and render block kinds disagree".to_owned(),
                });
            }
            validate_block_span(document, parsed_block.span)?;
            if previous_end.is_some_and(|end: Utf8Offset| end > parsed_block.span.start()) {
                return Err(ProjectionError::OverlappingTopLevelBlocks {
                    previous_end,
                    next_start: parsed_block.span.start(),
                });
            }
            previous_end = Some(parsed_block.span.end());

            let (projection, regions) = match (&parsed_block.kind, &render_block.kind) {
                (ParsedBlockKind::Paragraph, RenderBlockKind::Paragraph(paragraph)) => {
                    let projection = project_paragraph(
                        document,
                        parsed_block,
                        &paragraph.inlines,
                        &parsed.marker_map,
                    )?;
                    let Some(regions) = image_regions_for_block(
                        document,
                        parsed_block,
                        &paragraph.inlines,
                        &projection.visual_map,
                    )?
                    else {
                        let fallback = fallback_block(document, parsed_block)?;
                        blocks.push(fallback);
                        semantic_regions.push(Vec::new());
                        continue;
                    };
                    (projection, regions)
                }
                (
                    ParsedBlockKind::Heading {
                        level: parsed_level,
                    },
                    RenderBlockKind::Heading(heading),
                ) if *parsed_level == heading.level => {
                    let projection =
                        project_heading(document, parsed_block, heading, &parsed.marker_map)?;
                    let Some(regions) = image_regions_for_block(
                        document,
                        parsed_block,
                        &heading.inlines,
                        &projection.visual_map,
                    )?
                    else {
                        let fallback = fallback_block(document, parsed_block)?;
                        blocks.push(fallback);
                        semantic_regions.push(Vec::new());
                        continue;
                    };
                    (projection, regions)
                }
                _ => {
                    match project_structured_block(document, parsed_block, render_block, parsed)? {
                        Some(projected) => (projected.block, projected.regions),
                        None => (fallback_block(document, parsed_block)?, Vec::new()),
                    }
                }
            };
            blocks.push(projection);
            semantic_regions.push(regions);
        }

        if blocks.is_empty() {
            blocks.push(synthetic_empty_block(Utf8Offset::new(document.len_bytes())));
            semantic_regions.push(Vec::new());
        }
        if document_ends_with_line_break(document)? {
            blocks.push(synthetic_empty_block(Utf8Offset::new(document.len_bytes())));
            semantic_regions.push(Vec::new());
        }
        let separated_block_count = blocks.len().saturating_sub(1);
        for block in blocks.iter_mut().take(separated_block_count) {
            block
                .visual_map
                .append_block_separator(TextAnchor::after(block.source_span.end()))?;
        }
        Self::from_blocks_with_regions(document.revision(), blocks, semantic_regions)
    }

    /// Rebuilds optimistic block geometry while retaining semantic descriptors
    /// only where their parser proof is still valid.
    ///
    /// Every retained source span is migrated through the exact transaction
    /// anchor transform. Callers must invalidate every block whose source or
    /// structural interpretation was touched; those blocks deliberately carry
    /// no semantic regions until an accepted parse rebuilds them. A block-count
    /// change or an incorrectly retained region fails closed.
    pub(crate) fn rebuild_after_transaction(
        &self,
        revision: DocumentRevision,
        blocks: Vec<RichBlockProjection>,
        transform: &AnchorTransform,
        invalidated_blocks: &[usize],
    ) -> Result<Self, ProjectionError> {
        self.rebuild_with_semantic_regions(revision, blocks, Some(transform), invalidated_blocks)
    }

    /// Rebuilds projection-only geometry at the same document revision.
    ///
    /// This is used by exact visual rules such as the ATX heading trigger,
    /// which change no source bytes but invalidate semantic proof for the
    /// affected block.
    pub(crate) fn rebuild_invalidating_blocks(
        &self,
        blocks: Vec<RichBlockProjection>,
        invalidated_blocks: &[usize],
    ) -> Result<Self, ProjectionError> {
        self.rebuild_with_semantic_regions(self.revision, blocks, None, invalidated_blocks)
    }

    fn rebuild_with_semantic_regions(
        &self,
        revision: DocumentRevision,
        blocks: Vec<RichBlockProjection>,
        transform: Option<&AnchorTransform>,
        invalidated_blocks: &[usize],
    ) -> Result<Self, ProjectionError> {
        if blocks.len() != self.blocks.len() {
            return Err(ProjectionError::ZipperMismatch {
                node_id: None,
                reason: format!(
                    "optimistic rebuild changed block count: {} versus {}",
                    self.blocks.len(),
                    blocks.len()
                ),
            });
        }
        let mut invalidated = vec![false; blocks.len()];
        for &block_index in invalidated_blocks {
            let Some(slot) = invalidated.get_mut(block_index) else {
                return Err(ProjectionError::MissingBlockPrefix { block: block_index });
            };
            *slot = true;
        }

        let mut semantic_regions = Vec::with_capacity(self.semantic_regions.len());
        for (block_index, regions) in self.semantic_regions.iter().enumerate() {
            if invalidated[block_index] {
                semantic_regions.push(Vec::new());
                continue;
            }
            let block = &blocks[block_index];
            let mut migrated = Vec::with_capacity(regions.len());
            for region in regions {
                let mut region = region.clone();
                if let Some(transform) = transform {
                    region.source_span = transformed_source_span(transform, region.source_span)?;
                }
                if region.source_span.start() < block.source_span.start()
                    || region.source_span.end() > block.source_span.end()
                    || region.visual_range.end() > block.visual_map.len_utf8()
                {
                    return Err(ProjectionError::ZipperMismatch {
                        node_id: Some(region.node_id),
                        reason: format!(
                            "retained semantic region escaped optimistic block {block_index}"
                        ),
                    });
                }
                migrated.push(region);
            }
            semantic_regions.push(migrated);
        }
        Self::from_blocks_with_regions(revision, blocks, semantic_regions)
    }

    fn from_blocks_with_regions(
        revision: DocumentRevision,
        blocks: Vec<RichBlockProjection>,
        semantic_regions: Vec<Vec<RichSemanticRegion>>,
    ) -> Result<Self, ProjectionError> {
        if blocks.len() != semantic_regions.len() {
            return Err(ProjectionError::ZipperMismatch {
                node_id: None,
                reason: format!(
                    "projected block/semantic-region counts differ: {} versus {}",
                    blocks.len(),
                    semantic_regions.len()
                ),
            });
        }
        let visual_index = VisualDocumentIndex::try_from_block_lengths(
            blocks
                .iter()
                .map(|block| (block.visual_map.len_utf8(), block.visual_map.len_utf16())),
        )?;
        Ok(Self {
            revision,
            blocks,
            semantic_regions,
            visual_index,
        })
    }

    /// Returns the accepted document revision represented by this projection.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    /// Returns projected top-level blocks in source order.
    #[must_use]
    pub fn blocks(&self) -> &[RichBlockProjection] {
        &self.blocks
    }

    /// Returns one projected block.
    #[must_use]
    pub fn block(&self, index: usize) -> Option<&RichBlockProjection> {
        self.blocks.get(index)
    }

    /// Returns bounded typed semantic regions for one top-level block.
    #[must_use]
    pub fn semantic_regions(&self, block_index: usize) -> Option<&[RichSemanticRegion]> {
        self.semantic_regions.get(block_index).map(Vec::as_slice)
    }

    /// Finds the deepest semantic region containing a canonical source byte.
    #[must_use]
    pub fn semantic_region_at_source(
        &self,
        block_index: usize,
        offset: Utf8Offset,
    ) -> Option<&RichSemanticRegion> {
        self.semantic_regions(block_index)?
            .iter()
            .filter(|region| {
                if region.source_span.is_empty() {
                    region.source_span.start() == offset
                } else {
                    region.source_span.contains(offset)
                }
            })
            .max_by_key(|region| {
                (
                    region.depth,
                    core::cmp::Reverse(region.source_span.len_bytes()),
                )
            })
    }

    /// Finds the deepest semantic region containing a block-local visual byte.
    #[must_use]
    pub fn semantic_region_at_visual_utf8(
        &self,
        block_index: usize,
        offset: VisualUtf8Offset,
    ) -> Option<&RichSemanticRegion> {
        self.semantic_regions(block_index)?
            .iter()
            .filter(|region| {
                if region.visual_range.is_empty() {
                    region.visual_range.start() == offset
                } else {
                    region.visual_range.start() <= offset && offset < region.visual_range.end()
                }
            })
            .max_by_key(|region| {
                (
                    region.depth,
                    core::cmp::Reverse(
                        region.visual_range.end().get() - region.visual_range.start().get(),
                    ),
                )
            })
    }

    /// Returns the typed virtual document prefix index.
    #[must_use]
    pub const fn visual_index(&self) -> &VisualDocumentIndex {
        &self.visual_index
    }

    /// Reveals exact syntax in one unit while retaining Rich presentation.
    ///
    /// The patch owns no Markdown bytes. Hidden markers and atomic semantic
    /// spellings are read lazily from the canonical document, while existing
    /// style and semantic geometry is remapped onto the patched visual map.
    pub(crate) fn activate_focused_syntax(
        &mut self,
        document: &DocumentBuffer,
        unit: FocusedSyntaxUnit,
    ) -> Result<(FocusedSyntaxRestore, FocusedSyntaxPatch), ProjectionError> {
        self.ensure_document_revision(document)?;
        let original = self.blocks.get(unit.owner_block_index).cloned().ok_or(
            ProjectionError::MissingBlockPrefix {
                block: unit.owner_block_index,
            },
        )?;
        if unit.source_span.start() < original.source_span.start()
            || unit.source_span.end() > original.source_span.end()
        {
            return Err(ProjectionError::ZipperMismatch {
                node_id: original.node_id,
                reason: "focused syntax unit escaped its owner block".to_owned(),
            });
        }
        let semantic_regions = self
            .semantic_regions
            .get(unit.owner_block_index)
            .cloned()
            .ok_or(ProjectionError::MissingBlockPrefix {
                block: unit.owner_block_index,
            })?;
        let mut builder = crate::projection_map::VisualSourceMapBuilder::new();
        let mut remaps = Vec::with_capacity(original.visual_map.segments().len());
        let mut visible_markers = Vec::new();
        let mut source_overrides = Vec::new();
        for segment in original.visual_map.segments() {
            let revealed_span = match segment.source() {
                VisualSource::Span(span)
                    if !span.is_empty()
                        && unit.source_span.start() <= span.start()
                        && span.end() <= unit.source_span.end()
                        && matches!(
                            segment.kind(),
                            VisualSegmentKind::HiddenMarker | VisualSegmentKind::AtomicSemantic
                        ) =>
                {
                    Some(span)
                }
                VisualSource::Span(_) | VisualSource::Anchor(_) => None,
            };
            let (patched, atomic_source_override) = if let Some(span) = revealed_span {
                let range =
                    builder.push_source(document, span, VisualSegmentKind::EditableIdentity)?;
                match segment.kind() {
                    VisualSegmentKind::HiddenMarker => {
                        visible_markers.push(SyntaxMarkerSegment {
                            source_span: span,
                            visual_range: range,
                        });
                        (range, false)
                    }
                    VisualSegmentKind::AtomicSemantic => {
                        source_overrides.push(FocusedSyntaxSegment {
                            source_span: span,
                            visual_range: range,
                        });
                        (range, true)
                    }
                    VisualSegmentKind::EditableIdentity
                    | VisualSegmentKind::BlockSeparator
                    | VisualSegmentKind::SyntheticReadOnly => unreachable!(
                        "focused syntax reveal classification admitted a non-revealable segment"
                    ),
                }
            } else {
                (builder.push_preserved_segment(document, segment)?, false)
            };
            if !segment.visual_utf8_range().is_empty() {
                remaps.push(FocusedVisualRemap {
                    original: segment.visual_utf8_range(),
                    patched,
                    atomic_source_override,
                });
            }
        }
        let focused_map = builder.finish();
        let retained_style_runs = remap_focused_styles(&original.style_runs, &remaps)?;
        let mut patched_styles = retained_style_runs.clone();
        patched_styles.extend(
            visible_markers
                .iter()
                .map(|marker| RichStyleRun {
                    range: marker.visual_range,
                    kind: RichStyleKind::SyntaxMarker,
                })
                .chain(
                    source_overrides
                        .iter()
                        .map(|override_segment| RichStyleRun {
                            range: override_segment.visual_range,
                            kind: RichStyleKind::SyntaxMarker,
                        }),
                ),
        );
        let patched_regions =
            remap_focused_semantic_regions(document, &focused_map, &semantic_regions, unit)?;
        let block = self.blocks.get_mut(unit.owner_block_index).ok_or(
            ProjectionError::MissingBlockPrefix {
                block: unit.owner_block_index,
            },
        )?;
        block.visual_map = focused_map;
        block.style_runs = patched_styles;
        self.semantic_regions[unit.owner_block_index] = patched_regions;
        self.rebuild_visual_index()?;
        Ok((
            FocusedSyntaxRestore {
                block: original,
                semantic_regions,
            },
            FocusedSyntaxPatch {
                owner_block_index: unit.owner_block_index,
                source_span: unit.source_span,
                visible_markers,
                source_overrides,
                retained_style_runs,
            },
        ))
    }

    /// Restores one parser-backed presentation without parsing or mutation.
    pub(crate) fn restore_focused_syntax(
        &mut self,
        block_index: usize,
        restore: FocusedSyntaxRestore,
    ) -> Result<(), ProjectionError> {
        let block = self
            .blocks
            .get_mut(block_index)
            .ok_or(ProjectionError::MissingBlockPrefix { block: block_index })?;
        *block = restore.block;
        let regions = self
            .semantic_regions
            .get_mut(block_index)
            .ok_or(ProjectionError::MissingBlockPrefix { block: block_index })?;
        *regions = restore.semantic_regions;
        self.rebuild_visual_index()
    }

    fn rebuild_visual_index(&mut self) -> Result<(), ProjectionError> {
        self.visual_index = VisualDocumentIndex::try_from_block_lengths(
            self.blocks
                .iter()
                .map(|block| (block.visual_map.len_utf8(), block.visual_map.len_utf16())),
        )?;
        Ok(())
    }

    /// Finds the nearest mapped block for a canonical source position in
    /// logarithmic time.
    #[must_use]
    pub fn block_for_source(&self, offset: Utf8Offset) -> Option<usize> {
        let insertion = self
            .blocks
            .partition_point(|block| block.source_span.start() <= offset);
        if insertion > 0 {
            let candidate = insertion - 1;
            if self.blocks[candidate]
                .source_span
                .contains_inclusive_end(offset)
            {
                return Some(candidate);
            }
        }
        (insertion < self.blocks.len()).then_some(insertion)
    }

    /// Finds the block semantically entered by a Focused Syntax caret.
    ///
    /// Unlike [`Self::block_for_source`], this never assigns an unmapped gap
    /// or a virtual block separator to the following block. A terminal caret
    /// at the end of the final real block remains owned by that block so
    /// appending text at end-of-document keeps its editing presentation.
    #[must_use]
    pub(crate) fn block_for_focused_source(&self, offset: Utf8Offset) -> Option<usize> {
        let insertion = self
            .blocks
            .partition_point(|block| block.source_span.start() <= offset);
        let candidate = insertion.checked_sub(1)?;
        let block = self.blocks.get(candidate)?;
        if block.source_span.contains(offset)
            || (block.source_span.is_empty() && block.source_span.start() == offset)
            || (candidate + 1 == self.blocks.len() && block.source_span.end() == offset)
        {
            Some(candidate)
        } else {
            None
        }
    }

    /// Finds the block owned by an exact Selection head.
    ///
    /// Source spans are half-open, while a caret can sit on either side of one
    /// source boundary. `Before` at a following block start therefore stays
    /// outside that block, and `After` at a previous block's exclusive end is
    /// treated as separator/gap space. Mounted visual geometry may explicitly
    /// name a block when the caret has actually entered its rendered row.
    #[must_use]
    pub(crate) fn block_for_focused_head(&self, head: TextAnchor) -> Option<usize> {
        let insertion = self
            .blocks
            .partition_point(|block| block.source_span.start() <= head.offset);
        let candidate = insertion.checked_sub(1)?;
        let block = self.blocks.get(candidate)?;

        if block.source_span.contains(head.offset) {
            if candidate > 0 && block.source_span.start() == head.offset {
                let previous = self.blocks.get(candidate - 1)?;
                if previous.source_span.end() == head.offset {
                    return (head.bias == AnchorBias::Before).then_some(candidate - 1);
                }
                if head.bias == AnchorBias::Before {
                    return None;
                }
            }
            return Some(candidate);
        }
        if block.source_span.is_empty() && block.source_span.start() == head.offset {
            return Some(candidate);
        }
        if block.source_span.end() == head.offset
            && (candidate + 1 == self.blocks.len() || head.bias == AnchorBias::Before)
        {
            return Some(candidate);
        }
        None
    }

    /// Finds a projected block for a global virtual UTF-16 position.
    #[must_use]
    pub fn block_at_visual_utf16(&self, offset: VisualUtf16Offset) -> Option<usize> {
        self.visual_index
            .block_at_utf16(offset)
            .map(|prefix| prefix.block_index())
    }

    /// Finds a projected block for a global virtual UTF-8 position.
    #[must_use]
    pub fn block_at_visual_utf8(&self, offset: VisualUtf8Offset) -> Option<usize> {
        self.visual_index
            .block_at_utf8(offset)
            .map(|prefix| prefix.block_index())
    }

    /// Converts a canonical source anchor to a global visual UTF-8 position.
    pub fn source_anchor_to_visual_utf8(
        &self,
        document: &DocumentBuffer,
        anchor: TextAnchor,
    ) -> Result<VisualUtf8Offset, ProjectionError> {
        self.ensure_document_revision(document)?;
        document.utf8_to_char(anchor.offset)?;
        let insertion = self
            .blocks
            .partition_point(|block| block.source_span.start() <= anchor.offset);
        let mut candidates = [insertion.checked_sub(1), None];
        candidates[1] = (insertion < self.blocks.len()).then_some(insertion);
        if anchor.bias == AnchorBias::After {
            candidates.swap(0, 1);
        }
        for candidate in candidates.into_iter().flatten() {
            let block = &self.blocks[candidate];
            match block
                .visual_map
                .source_anchor_to_visual_utf8(document, anchor)
            {
                Ok(local) => {
                    let prefix = self
                        .visual_index
                        .block(candidate)
                        .ok_or(ProjectionError::MissingBlockPrefix { block: candidate })?;
                    return checked_add_visual_utf8(prefix.utf8_start(), local);
                }
                Err(VisualMapError::SourceOffsetNotMapped { .. }) => {}
                Err(error) => return Err(error.into()),
            }
        }
        match anchor.bias {
            AnchorBias::Before if insertion > 0 => {
                let prefix = self.visual_index.block(insertion - 1).ok_or(
                    ProjectionError::MissingBlockPrefix {
                        block: insertion - 1,
                    },
                )?;
                Ok(prefix.utf8_end())
            }
            AnchorBias::After if insertion < self.blocks.len() => {
                let prefix = self
                    .visual_index
                    .block(insertion)
                    .ok_or(ProjectionError::MissingBlockPrefix { block: insertion })?;
                Ok(prefix.utf8_start())
            }
            AnchorBias::Before => Ok(VisualUtf8Offset::new(0)),
            AnchorBias::After => Ok(self.visual_index.len_utf8()),
        }
    }

    /// Converts a global visual UTF-8 position to a canonical source anchor.
    pub fn visual_utf8_to_source_anchor(
        &self,
        document: &DocumentBuffer,
        offset: VisualUtf8Offset,
        bias: AnchorBias,
    ) -> Result<TextAnchor, ProjectionError> {
        self.ensure_document_revision(document)?;
        self.visual_index.validate_utf8(offset)?;
        let prefix = block_prefix_with_bias_utf8(&self.visual_index, offset, bias)
            .ok_or(ProjectionError::NoProjectedBlocks)?;
        let local = VisualUtf8Offset::new(
            offset
                .get()
                .checked_sub(prefix.utf8_start().get())
                .ok_or(ProjectionError::CoordinateUnderflow)?,
        );
        Ok(self.blocks[prefix.block_index()]
            .visual_map
            .visual_utf8_to_source_anchor(document, local, bias)?)
    }

    /// Converts a canonical source anchor to a global visual UTF-16 position.
    pub fn source_anchor_to_visual_utf16(
        &self,
        document: &DocumentBuffer,
        anchor: TextAnchor,
    ) -> Result<VisualUtf16Offset, ProjectionError> {
        self.ensure_document_revision(document)?;
        document.utf8_to_char(anchor.offset)?;
        let insertion = self
            .blocks
            .partition_point(|block| block.source_span.start() <= anchor.offset);
        let mut candidates = [None, None];
        candidates[0] = insertion.checked_sub(1);
        candidates[1] = (insertion < self.blocks.len()).then_some(insertion);
        if anchor.bias == AnchorBias::After {
            candidates.swap(0, 1);
        }
        for candidate in candidates.into_iter().flatten() {
            let block = &self.blocks[candidate];
            match block
                .visual_map
                .source_anchor_to_visual_utf16(document, anchor)
            {
                Ok(local) => {
                    let prefix = self
                        .visual_index
                        .block(candidate)
                        .ok_or(ProjectionError::MissingBlockPrefix { block: candidate })?;
                    return checked_add_visual_utf16(prefix.utf16_start(), local);
                }
                Err(VisualMapError::SourceOffsetNotMapped { .. }) => {}
                Err(error) => return Err(error.into()),
            }
        }

        // Blank source between parser blocks maps deterministically to the
        // adjacent virtual separator rather than inventing a visual span.
        match anchor.bias {
            AnchorBias::Before if insertion > 0 => {
                let prefix = self.visual_index.block(insertion - 1).ok_or(
                    ProjectionError::MissingBlockPrefix {
                        block: insertion - 1,
                    },
                )?;
                Ok(prefix.utf16_end())
            }
            AnchorBias::After if insertion < self.blocks.len() => {
                let prefix = self
                    .visual_index
                    .block(insertion)
                    .ok_or(ProjectionError::MissingBlockPrefix { block: insertion })?;
                Ok(prefix.utf16_start())
            }
            AnchorBias::Before => Ok(VisualUtf16Offset::new(0)),
            AnchorBias::After => Ok(self.visual_index.len_utf16()),
        }
    }

    /// Converts a global visual UTF-16 position to a canonical source anchor.
    pub fn visual_utf16_to_source_anchor(
        &self,
        document: &DocumentBuffer,
        offset: VisualUtf16Offset,
        bias: AnchorBias,
    ) -> Result<TextAnchor, ProjectionError> {
        self.ensure_document_revision(document)?;
        self.visual_index.validate_utf16(offset)?;
        let prefix = block_prefix_with_bias(&self.visual_index, offset, bias)
            .ok_or(ProjectionError::NoProjectedBlocks)?;
        let local = VisualUtf16Offset::new(
            offset
                .get()
                .checked_sub(prefix.utf16_start().get())
                .ok_or(ProjectionError::CoordinateUnderflow)?,
        );
        Ok(self.blocks[prefix.block_index()]
            .visual_map
            .visual_utf16_to_source_anchor(document, local, bias)?)
    }

    /// Converts a directional source selection to the ordered platform range.
    ///
    /// Selection direction and both biases remain stored in the canonical
    /// `Selection`; this derived GPUI range intentionally normalizes only the
    /// platform's range view.
    pub fn source_selection_to_visual_utf16(
        &self,
        document: &DocumentBuffer,
        selection: Selection,
    ) -> Result<VisualRange<VisualUtf16Offset>, ProjectionError> {
        let anchor = self.source_anchor_to_visual_utf16(document, selection.anchor)?;
        let head = self.source_anchor_to_visual_utf16(document, selection.head)?;
        if anchor <= head {
            Ok(VisualRange::try_new(anchor, head)?)
        } else {
            Ok(VisualRange::try_new(head, anchor)?)
        }
    }

    /// Converts an ordered platform UTF-16 range into a directional source
    /// selection with explicit endpoint affinities.
    pub fn visual_utf16_range_to_source(
        &self,
        document: &DocumentBuffer,
        range: VisualRange<VisualUtf16Offset>,
        anchor_bias: AnchorBias,
        head_bias: AnchorBias,
    ) -> Result<Selection, ProjectionError> {
        if range.is_empty() {
            let before =
                self.visual_utf16_to_source_anchor(document, range.start(), AnchorBias::Before)?;
            let after =
                self.visual_utf16_to_source_anchor(document, range.start(), AnchorBias::After)?;
            let before_editable = self.is_editable_insertion(before.offset);
            let after_editable = self.is_editable_insertion(after.offset);
            let preferred = match head_bias {
                AnchorBias::Before => before,
                AnchorBias::After => after,
            };
            let caret = match (before_editable, after_editable) {
                (true, false) => before,
                (false, true) => after,
                (true, true) | (false, false) => preferred,
            };
            return Ok(Selection::collapsed(caret));
        }
        Ok(Selection::new(
            self.visual_utf16_to_source_anchor(document, range.start(), anchor_bias)?,
            self.visual_utf16_to_source_anchor(document, range.end(), head_bias)?,
        ))
    }

    /// Materializes only the requested global virtual UTF-16 range.
    pub fn text_for_visual_utf16_range(
        &self,
        document: &DocumentBuffer,
        range: VisualRange<VisualUtf16Offset>,
    ) -> Result<String, ProjectionError> {
        self.ensure_document_revision(document)?;
        self.visual_index.validate_utf16(range.start())?;
        self.visual_index.validate_utf16(range.end())?;
        if range.is_empty() {
            return Ok(String::new());
        }

        let prefixes = self.visual_index.prefixes();
        let first = prefixes.partition_point(|prefix| prefix.utf16_end() <= range.start());
        let past_last = prefixes.partition_point(|prefix| prefix.utf16_start() < range.end());
        let overlapping = prefixes
            .get(first..past_last)
            .ok_or(ProjectionError::CoordinateUnderflow)?;
        let mut output = String::new();
        for prefix in overlapping {
            let start = range.start().get().max(prefix.utf16_start().get());
            let end = range.end().get().min(prefix.utf16_end().get());
            if start >= end {
                continue;
            }
            let local = VisualRange::try_new(
                VisualUtf16Offset::new(start - prefix.utf16_start().get()),
                VisualUtf16Offset::new(end - prefix.utf16_start().get()),
            )?;
            let block = self.blocks.get(prefix.block_index()).ok_or(
                ProjectionError::MissingBlockPrefix {
                    block: prefix.block_index(),
                },
            )?;
            output.push_str(&block.visual_map.text_for_utf16_range(document, local)?);
        }
        Ok(output)
    }

    fn ensure_document_revision(&self, document: &DocumentBuffer) -> Result<(), ProjectionError> {
        if self.revision == document.revision() {
            Ok(())
        } else {
            Err(ProjectionError::RevisionMismatch {
                document: document.revision(),
                parsed: self.revision,
            })
        }
    }

    fn is_editable_insertion(&self, offset: Utf8Offset) -> bool {
        let insertion = SourceSpan::empty_at(offset);
        self.blocks.iter().any(|block| {
            block.permits_identity_editing()
                && block.visual_map.contains_editable_source_span(insertion)
        })
    }
}

fn remap_focused_styles(
    styles: &[RichStyleRun],
    remaps: &[FocusedVisualRemap],
) -> Result<Vec<RichStyleRun>, ProjectionError> {
    let mut patched = Vec::with_capacity(styles.len());
    for style in styles {
        for remap in remaps {
            let start = style.range.start().max(remap.original.start());
            let end = style.range.end().min(remap.original.end());
            if start >= end {
                continue;
            }
            let range = if remap.atomic_source_override {
                remap.patched
            } else {
                let translated_start = remap
                    .patched
                    .start()
                    .get()
                    .checked_add(start.get() - remap.original.start().get())
                    .ok_or(ProjectionError::VisualIndex(
                        VisualIndexError::LengthOverflow {
                            coordinate: "UTF-8",
                        },
                    ))?;
                let translated_end = remap
                    .patched
                    .start()
                    .get()
                    .checked_add(end.get() - remap.original.start().get())
                    .ok_or(ProjectionError::VisualIndex(
                        VisualIndexError::LengthOverflow {
                            coordinate: "UTF-8",
                        },
                    ))?;
                VisualRange::try_new(
                    VisualUtf8Offset::new(translated_start),
                    VisualUtf8Offset::new(translated_end),
                )?
            };
            let run = RichStyleRun {
                range,
                kind: style.kind,
            };
            if patched.last() != Some(&run) {
                patched.push(run);
            }
        }
    }
    Ok(patched)
}

fn remap_focused_semantic_regions(
    document: &DocumentBuffer,
    map: &VisualSourceMap,
    regions: &[RichSemanticRegion],
    unit: FocusedSyntaxUnit,
) -> Result<Vec<RichSemanticRegion>, ProjectionError> {
    regions
        .iter()
        .filter(|region| {
            let inside_unit = unit.source_span.start() <= region.source_span.start()
                && region.source_span.end() <= unit.source_span.end();
            !(inside_unit
                && matches!(
                    region.kind,
                    crate::semantic_projection::RichSemanticRegionKind::BulletMarker
                        | crate::semantic_projection::RichSemanticRegionKind::TaskCheckbox(_)
                        | crate::semantic_projection::RichSemanticRegionKind::Image(_)
                        | crate::semantic_projection::RichSemanticRegionKind::ThematicBreak
                ))
        })
        .map(|region| {
            let mut remapped = region.clone();
            remapped.visual_range = crate::semantic_projection::visual_range_for_source_span(
                document,
                map,
                region.source_span,
            )?;
            if let crate::semantic_projection::RichSemanticRegionKind::FencedCode(code) =
                &mut remapped.kind
                && unit.source_span.start() <= region.source_span.start()
                && region.source_span.end() <= unit.source_span.end()
            {
                code.language = None;
                code.syntax_fences_visible = true;
            }
            Ok(remapped)
        })
        .collect()
}

fn synthetic_empty_block(offset: Utf8Offset) -> RichBlockProjection {
    let anchor = TextAnchor::before(offset);
    let mut builder = VisualSourceMapBuilder::new();
    builder.push_empty_identity(anchor);
    RichBlockProjection {
        node_id: None,
        source_anchor: anchor,
        source_span: SourceSpan::empty_at(anchor.offset),
        content_span: Some(SourceSpan::empty_at(anchor.offset)),
        kind: RichBlockKind::SyntheticEmpty,
        editability: Editability::LosslessEditable,
        visual_map: builder.finish(),
        style_runs: Vec::new(),
    }
}

fn document_ends_with_line_break(document: &DocumentBuffer) -> Result<bool, ProjectionError> {
    let Some(last_char_index) = document.len_chars().checked_sub(1) else {
        return Ok(false);
    };
    let start = document.char_to_utf8(CharOffset::new(last_char_index))?;
    let last = document.slice_to_string(SourceSpan::try_new(
        start,
        Utf8Offset::new(document.len_bytes()),
    )?)?;
    Ok(matches!(last.as_str(), "\n" | "\r"))
}

fn fallback_block(
    document: &DocumentBuffer,
    parsed: &umark_markdown::ParsedBlock,
) -> Result<RichBlockProjection, ProjectionError> {
    let mut builder = VisualSourceMapBuilder::new();
    if parsed.span.is_empty() {
        builder.push_empty_identity(TextAnchor::before(parsed.span.start()));
    } else {
        let _ = builder.push_source(document, parsed.span, VisualSegmentKind::SyntheticReadOnly)?;
    }
    Ok(RichBlockProjection {
        node_id: Some(parsed.id),
        source_anchor: TextAnchor::before(parsed.span.start()),
        source_span: parsed.span,
        content_span: parsed.content_span,
        kind: if parsed.editability == Editability::RawFallback {
            RichBlockKind::RawFallback
        } else {
            RichBlockKind::ReadOnlyStructured
        },
        editability: parsed.editability,
        visual_map: builder.finish(),
        style_runs: Vec::new(),
    })
}

fn validate_block_span(document: &DocumentBuffer, span: SourceSpan) -> Result<(), ProjectionError> {
    document.utf8_to_char(span.start())?;
    document.utf8_to_char(span.end())?;
    Ok(())
}

fn block_kinds_match(parsed: ParsedBlockKind, render: &RenderBlockKind) -> bool {
    matches!(
        (parsed, render),
        (ParsedBlockKind::Paragraph, RenderBlockKind::Paragraph(_))
            | (ParsedBlockKind::Heading { .. }, RenderBlockKind::Heading(_))
            | (ParsedBlockKind::BlockQuote, RenderBlockKind::BlockQuote(_))
            | (ParsedBlockKind::List, RenderBlockKind::List(_))
            | (ParsedBlockKind::CodeBlock, RenderBlockKind::CodeBlock(_))
            | (ParsedBlockKind::Table, RenderBlockKind::Table(_))
            | (
                ParsedBlockKind::ThematicBreak,
                RenderBlockKind::ThematicBreak
            )
            | (
                ParsedBlockKind::FrontMatter | ParsedBlockKind::Raw,
                RenderBlockKind::Raw(_)
            )
    )
}

fn checked_add_visual_utf16(
    left: VisualUtf16Offset,
    right: VisualUtf16Offset,
) -> Result<VisualUtf16Offset, ProjectionError> {
    Ok(VisualUtf16Offset::new(
        left.get()
            .checked_add(right.get())
            .ok_or(ProjectionError::CoordinateOverflow)?,
    ))
}

fn checked_add_visual_utf8(
    left: VisualUtf8Offset,
    right: VisualUtf8Offset,
) -> Result<VisualUtf8Offset, ProjectionError> {
    Ok(VisualUtf8Offset::new(
        left.get()
            .checked_add(right.get())
            .ok_or(ProjectionError::CoordinateOverflow)?,
    ))
}

fn block_prefix_with_bias(
    index: &VisualDocumentIndex,
    offset: VisualUtf16Offset,
    bias: AnchorBias,
) -> Option<crate::visual_text_index::VisualBlockPrefix> {
    let prefixes = index.prefixes();
    let first_at_or_after = prefixes.partition_point(|prefix| prefix.utf16_start() < offset);
    if bias == AnchorBias::After
        && prefixes
            .get(first_at_or_after)
            .is_some_and(|prefix| prefix.utf16_start() == offset)
    {
        return prefixes.get(first_at_or_after).copied();
    }
    let left = prefixes.partition_point(|prefix| prefix.utf16_end() < offset);
    prefixes
        .get(left)
        .copied()
        .or_else(|| prefixes.last().copied())
}

fn block_prefix_with_bias_utf8(
    index: &VisualDocumentIndex,
    offset: VisualUtf8Offset,
    bias: AnchorBias,
) -> Option<crate::visual_text_index::VisualBlockPrefix> {
    let prefixes = index.prefixes();
    let first_at_or_after = prefixes.partition_point(|prefix| prefix.utf8_start() < offset);
    if bias == AnchorBias::After
        && prefixes
            .get(first_at_or_after)
            .is_some_and(|prefix| prefix.utf8_start() == offset)
    {
        return prefixes.get(first_at_or_after).copied();
    }
    let left = prefixes.partition_point(|prefix| prefix.utf8_end() < offset);
    prefixes
        .get(left)
        .copied()
        .or_else(|| prefixes.last().copied())
}

/// Failure while projecting a parsed revision into safe rich geometry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectionError {
    /// Parsed input and canonical text do not describe the same revision.
    RevisionMismatch {
        /// Current canonical document revision.
        document: DocumentRevision,
        /// Revision represented by the parsed/projection input.
        parsed: DocumentRevision,
    },
    /// The canonical document rejected a source position.
    Document(DocumentError),
    /// A block-local visual mapping failed.
    VisualMap(VisualMapError),
    /// Global virtual prefix construction or validation failed.
    VisualIndex(VisualIndexError),
    /// Parsed and semantic render trees did not form a strict ID zipper.
    ZipperMismatch {
        /// Relevant snapshot-local node when known.
        node_id: Option<RenderNodeId>,
        /// Observable invariant failure.
        reason: String,
    },
    /// Top-level source spans overlap.
    OverlappingTopLevelBlocks {
        /// Previous exclusive end, when available.
        previous_end: Option<Utf8Offset>,
        /// Next block start.
        next_start: Utf8Offset,
    },
    /// A visual index omitted a corresponding block prefix.
    MissingBlockPrefix {
        /// Block index missing from the prefix table.
        block: usize,
    },
    /// A required query was made against no projected blocks.
    NoProjectedBlocks,
    /// Checked visual addition overflowed.
    CoordinateOverflow,
    /// A global-to-local coordinate subtraction underflowed.
    CoordinateUnderflow,
    /// A single pathological block must be edited through bounded Split mode.
    GiantBlockRequiresSplit {
        /// Projected UTF-8 bytes in the block.
        bytes: usize,
        /// Safe Rich shaping limit.
        limit: usize,
    },
}

impl From<DocumentError> for ProjectionError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<VisualMapError> for ProjectionError {
    fn from(error: VisualMapError) -> Self {
        Self::VisualMap(error)
    }
}

impl From<VisualIndexError> for ProjectionError {
    fn from(error: VisualIndexError) -> Self {
        Self::VisualIndex(error)
    }
}

impl fmt::Display for ProjectionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RevisionMismatch { document, parsed } => write!(
                formatter,
                "rich projection revision {} does not match document revision {}",
                parsed.get(),
                document.get()
            ),
            Self::Document(error) => error.fmt(formatter),
            Self::VisualMap(error) => error.fmt(formatter),
            Self::VisualIndex(error) => error.fmt(formatter),
            Self::ZipperMismatch { node_id, reason } => {
                write!(formatter, "rich parsed/render zipper failed")?;
                if let Some(id) = node_id {
                    write!(formatter, " at node {id}")?;
                }
                write!(formatter, ": {reason}")
            }
            Self::OverlappingTopLevelBlocks {
                previous_end,
                next_start,
            } => write!(
                formatter,
                "top-level source spans overlap before {next_start} (previous end: {previous_end:?})"
            ),
            Self::MissingBlockPrefix { block } => {
                write!(formatter, "visual prefix is missing for rich block {block}")
            }
            Self::NoProjectedBlocks => formatter.write_str("rich projection has no blocks"),
            Self::CoordinateOverflow => formatter.write_str("visual coordinate overflowed"),
            Self::CoordinateUnderflow => formatter.write_str("visual coordinate underflowed"),
            Self::GiantBlockRequiresSplit { bytes, limit } => write!(
                formatter,
                "rich block has {bytes} UTF-8 bytes, exceeding the {limit}-byte shaping limit; edit it in Split"
            ),
        }
    }
}

impl std::error::Error for ProjectionError {}
