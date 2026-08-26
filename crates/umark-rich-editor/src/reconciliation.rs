//! Accepted-parse and optimistic projection reconciliation.

use umark_document::{
    AnchorBias, DocumentBuffer, Selection, SourceSpan, TextAnchor, TransactionOutcome,
};
use umark_markdown::{Editability, ParsedDocument};
use umark_render_model::HeadingLevel;

use crate::projection::{
    ProjectionError, RichBlockKind, RichBlockProjection, RichProjection, RichStyleKind,
    RichStyleRun,
};
use crate::projection_map::{
    ReplacementVisualKind, ReplacementVisualPart, VisualSegmentKind, VisualSourceMapBuilder,
    transformed_source_span,
};

/// The editor owns only its current projection. Reconciliation consumes or
/// replaces it and never retains a revision history of semantic trees.
pub const MAX_RETAINED_PROJECTIONS: usize = 1;
use crate::visual_text_index::{VisualRange, VisualUtf8Offset, VisualUtf16Offset};

/// Result of updating a projection immediately after one document operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OptimisticProjectionOutcome {
    /// The document operation changed no bytes or projection geometry.
    Unchanged(RichProjection),
    /// One identity segment was updated without guessing structural syntax.
    Patched {
        /// Updated projection at the operation's resulting revision.
        projection: RichProjection,
        /// Top-level block whose local text projection changed.
        block_index: usize,
    },
    /// Structural or atomic geometry awaits an accepted background parse.
    PendingReparse {
        /// Safe source-backed fallback projection at the resulting revision.
        projection: RichProjection,
        /// Top-level block displayed through the pending fallback.
        block_index: usize,
    },
}

/// Bounded pre-mutation evidence used to decide whether an optimistic patch
/// can preserve parser-derived structure without guessing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct OptimisticEditEvidence {
    edited_before: SourceSpan,
    structure_sensitive: bool,
    replacement: Option<String>,
}

impl OptimisticEditEvidence {
    /// Classifies one committed replacement from its bounded removed and
    /// inserted fragments before the document mutation occurs.
    #[must_use]
    pub(crate) fn committed(
        edited_before: SourceSpan,
        removed: &str,
        replacement: &str,
        context_requires_reparse: bool,
    ) -> Self {
        Self {
            edited_before,
            // Removing even plain text can join parser delimiters that were
            // previously separated by the removed bytes. Without bounded
            // left/right parser context that edit must await a real parse.
            structure_sensitive: context_requires_reparse
                || !removed.is_empty()
                || markdown_structure_sensitive(replacement),
            replacement: Some(replacement.to_owned()),
        }
    }

    /// Classifies an explicit IME commit after transient marked text.
    ///
    /// Plain marked text is already represented by a bounded identity patch;
    /// only prospective Markdown/GFM context requires reparsing. The exact
    /// paragraph-start ATX rule remains identity-backed until its dedicated
    /// post-commit projection step runs.
    #[must_use]
    pub(crate) fn composition_commit(
        edited_before: SourceSpan,
        replacement: &str,
        context_requires_reparse: bool,
        exact_heading_rule: bool,
    ) -> Self {
        let structure_sensitive = context_requires_reparse
            || (!exact_heading_rule && markdown_structure_sensitive(replacement));
        Self {
            edited_before,
            structure_sensitive,
            replacement: Some(replacement.to_owned()),
        }
    }

    /// Marked text remains an identity projection until the explicit commit;
    /// parsing and structural interpretation are deliberately deferred.
    #[must_use]
    pub(crate) fn transient(edited_before: SourceSpan, replacement: &str) -> Self {
        Self {
            edited_before,
            structure_sensitive: false,
            replacement: Some(replacement.to_owned()),
        }
    }

    /// Parser-proven structural commands must always await a matching parse.
    #[must_use]
    pub(crate) const fn structural(edited_before: SourceSpan) -> Self {
        Self {
            edited_before,
            structure_sensitive: true,
            replacement: None,
        }
    }
}

fn markdown_structure_sensitive(text: &str) -> bool {
    text.bytes().any(|byte| {
        matches!(
            byte,
            b'\r'
                | b'\n'
                | b'*'
                | b'_'
                | b'['
                | b']'
                | b'('
                | b')'
                | b'`'
                | b'~'
                | b'\\'
                | b'<'
                | b'>'
                | b'!'
                | b'|'
                | b'-'
                | b'+'
                | b'='
                | b':'
                | b'&'
                | b';'
                | b'.'
                | b'#'
                | b'@'
                | b'/'
        )
    })
}

impl OptimisticProjectionOutcome {
    /// Returns the updated projection regardless of optimistic classification.
    #[must_use]
    pub const fn projection(&self) -> &RichProjection {
        match self {
            Self::Unchanged(projection)
            | Self::Patched { projection, .. }
            | Self::PendingReparse { projection, .. } => projection,
        }
    }

    /// Consumes the outcome and returns its updated projection.
    #[must_use]
    pub fn into_projection(self) -> RichProjection {
        match self {
            Self::Unchanged(projection)
            | Self::Patched { projection, .. }
            | Self::PendingReparse { projection, .. } => projection,
        }
    }
}

/// Applies only the safe immediate part of one completed document operation.
///
/// The caller supplies the operation's pre-edit source extent because
/// `TransactionOutcome` deliberately exposes anchor migration rather than a
/// copy of edit payloads. A single replacement wholly inside one
/// `EditableIdentity` segment is rebuilt from only the affected new source
/// slice. Every structural, cross-block, atomic, or ambiguous edit becomes a
/// visible `PendingReparse` block instead of being guessed.
#[cfg(test)]
pub(crate) fn apply_optimistic_edit(
    current: &RichProjection,
    document: &DocumentBuffer,
    edited_before: SourceSpan,
    outcome: &TransactionOutcome,
) -> Result<OptimisticProjectionOutcome, ProjectionError> {
    let replacement_span = transformed_source_span(outcome.anchor_transform(), edited_before)?;
    let replacement = document.slice_to_string(replacement_span)?;
    apply_optimistic_edit_with_evidence(
        current,
        document,
        OptimisticEditEvidence::transient(edited_before, &replacement),
        outcome,
    )
}

/// Applies an optimistic edit only when bounded pre-mutation evidence proves
/// that neither removed nor inserted bytes can change Markdown structure.
pub(crate) fn apply_optimistic_edit_with_evidence(
    current: &RichProjection,
    document: &DocumentBuffer,
    evidence: OptimisticEditEvidence,
    outcome: &TransactionOutcome,
) -> Result<OptimisticProjectionOutcome, ProjectionError> {
    if current.revision() != outcome.revision_before() {
        return Err(ProjectionError::RevisionMismatch {
            document: outcome.revision_before(),
            parsed: current.revision(),
        });
    }
    if document.revision() != outcome.revision_after() {
        return Err(ProjectionError::RevisionMismatch {
            document: document.revision(),
            parsed: outcome.revision_after(),
        });
    }
    if !outcome.is_changed() && !evidence.structure_sensitive {
        return Ok(OptimisticProjectionOutcome::Unchanged(current.clone()));
    }

    let edited_before = evidence.edited_before;
    let mut editable_candidates =
        current
            .blocks()
            .iter()
            .enumerate()
            .filter_map(|(index, block)| {
                (outcome.changed_edit_count() == 1
                    && !evidence.structure_sensitive
                    && evidence.replacement.is_some()
                    && block.permits_identity_editing()
                    && block
                        .visual_map
                        .contains_editable_source_span(edited_before))
                .then_some(index)
            });
    let editable = editable_candidates.next();
    let ambiguous_boundary = editable_candidates.next().is_some();
    let fallback = match current.block_for_source(edited_before.start()) {
        Some(index) => index,
        None => current
            .blocks()
            .len()
            .checked_sub(1)
            .ok_or(ProjectionError::NoProjectedBlocks)?,
    };
    let affected = match editable {
        Some(index) => index,
        None => fallback,
    };
    let pending = editable.is_none() || ambiguous_boundary;
    let mut invalidated_blocks = current
        .blocks()
        .iter()
        .enumerate()
        .filter_map(|(index, block)| {
            let intersects = if edited_before.is_empty() {
                index == affected
                    || block
                        .source_span
                        .contains_inclusive_end(edited_before.start())
            } else {
                block.source_span.start() < edited_before.end()
                    && edited_before.start() < block.source_span.end()
                    || block
                        .source_span
                        .contains_inclusive_end(edited_before.start())
                    || block
                        .source_span
                        .contains_inclusive_end(edited_before.end())
            };
            intersects.then_some(index)
        })
        .collect::<Vec<_>>();
    if !invalidated_blocks.contains(&affected) {
        invalidated_blocks.push(affected);
    }
    let mut blocks = Vec::with_capacity(current.blocks().len());

    for (index, block) in current.blocks().iter().enumerate() {
        let mut transformed = transform_block_geometry(block, outcome)?;
        if index == affected {
            transformed = if pending {
                pending_block(document, transformed)?
            } else {
                patch_identity_replacement(block, transformed, document, &evidence, outcome)?
            };
        }
        blocks.push(transformed);
    }

    let projection = current.rebuild_after_transaction(
        outcome.revision_after(),
        blocks,
        outcome.anchor_transform(),
        &invalidated_blocks,
    )?;
    if pending {
        Ok(OptimisticProjectionOutcome::PendingReparse {
            projection,
            block_index: affected,
        })
    } else {
        Ok(OptimisticProjectionOutcome::Patched {
            projection,
            block_index: affected,
        })
    }
}

/// Projection-only result of an exact paragraph-start ATX input rule.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HeadingTriggerProjection {
    /// Updated projection at the already committed document revision.
    pub projection: RichProjection,
    /// Paragraph block converted to an optimistic heading presentation.
    pub block_index: usize,
    /// Exact H1 through H6 level derived from source bytes.
    pub level: HeadingLevel,
}

/// Applies the visual half of the exact `# ` through `###### ` input rule.
///
/// The caller invokes this only after the trigger space has been committed as
/// its own document transaction. This function re-reads at most seven bytes
/// from the affected block start, proves the complete trigger spelling, hides
/// exactly that span, and leaves all following source as identity text. It
/// returns `Ok(None)` for `####### `, non-start positions, stale geometry, or
/// non-paragraph blocks; it never guesses a marker or changes the document.
pub fn apply_heading_trigger(
    current: &RichProjection,
    document: &DocumentBuffer,
    caret_after_space: TextAnchor,
) -> Result<Option<HeadingTriggerProjection>, ProjectionError> {
    if current.revision() != document.revision() {
        return Err(ProjectionError::RevisionMismatch {
            document: document.revision(),
            parsed: current.revision(),
        });
    }
    document.utf8_to_char(caret_after_space.offset)?;
    let Some(block_index) = current.block_for_source(caret_after_space.offset) else {
        return Ok(None);
    };
    let Some(block) = current.block(block_index) else {
        return Err(ProjectionError::MissingBlockPrefix { block: block_index });
    };
    if block.kind != RichBlockKind::Paragraph
        || block.editability != Editability::LosslessEditable
        || caret_after_space.offset < block.source_span.start()
        || caret_after_space.offset > block.source_span.end()
    {
        return Ok(None);
    }
    let trigger_length = caret_after_space
        .offset
        .get()
        .checked_sub(block.source_span.start().get())
        .ok_or(ProjectionError::CoordinateUnderflow)?;
    if !(2..=7).contains(&trigger_length) {
        return Ok(None);
    }
    let trigger_span = SourceSpan::try_new(block.source_span.start(), caret_after_space.offset)?;
    let trigger = document.slice_to_string(trigger_span)?;
    let Some(level) = heading_level_for_trigger(trigger.as_bytes()) else {
        return Ok(None);
    };

    let content = SourceSpan::try_new(caret_after_space.offset, block.source_span.end())?;
    let mut builder = VisualSourceMapBuilder::new();
    builder.push_hidden(trigger_span)?;
    if content.is_empty() {
        builder.push_empty_identity(TextAnchor::after(content.start()));
    } else {
        let _ = builder.push_source(document, content, VisualSegmentKind::EditableIdentity)?;
    }
    let visual_end = builder.current_utf8();
    let had_separator = block.visual_map.has_block_separator();
    let visual_map =
        finish_with_optional_separator(builder, block.source_span.end(), had_separator)?;
    let mut updated_block = block.clone();
    updated_block.kind = RichBlockKind::Heading(level);
    updated_block.content_span = Some(content);
    updated_block.visual_map = visual_map;
    updated_block.style_runs.clear();
    if visual_end.get() != 0 {
        updated_block.style_runs.push(RichStyleRun {
            range: VisualRange::try_new(VisualUtf8Offset::new(0), visual_end)?,
            kind: RichStyleKind::Heading(level),
        });
    }
    let mut blocks = current.blocks().to_vec();
    let Some(slot) = blocks.get_mut(block_index) else {
        return Err(ProjectionError::MissingBlockPrefix { block: block_index });
    };
    *slot = updated_block;
    Ok(Some(HeadingTriggerProjection {
        projection: current.rebuild_invalidating_blocks(blocks, &[block_index])?,
        block_index,
        level,
    }))
}

fn heading_level_for_trigger(trigger: &[u8]) -> Option<HeadingLevel> {
    let (&last, hashes) = trigger.split_last()?;
    if last != b' ' || hashes.is_empty() || hashes.len() > 6 {
        return None;
    }
    if !hashes.iter().all(|byte| *byte == b'#') {
        return None;
    }
    match hashes.len() {
        1 => Some(HeadingLevel::H1),
        2 => Some(HeadingLevel::H2),
        3 => Some(HeadingLevel::H3),
        4 => Some(HeadingLevel::H4),
        5 => Some(HeadingLevel::H5),
        6 => Some(HeadingLevel::H6),
        _ => None,
    }
}

/// Source-based scroll identity retained across a complete accepted parse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectionScrollAnchor {
    /// Canonical top-visible source position.
    pub source_anchor: TextAnchor,
    /// Previous visual position within its top-level block, used as a hint.
    pub visual_utf16_within_block: VisualUtf16Offset,
}

/// Scroll position resolved against a newly accepted projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReconciledScrollAnchor {
    /// New nearest top-level block.
    pub block_index: usize,
    /// Exact global virtual UTF-16 coordinate for the retained source anchor.
    pub visual_utf16: VisualUtf16Offset,
}

/// Complete state produced when a matching parsed result is accepted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectionReconciliation {
    /// Fresh source-driven projection. The editor/document entities are reused.
    pub projection: RichProjection,
    /// Directional source selection retained exactly.
    pub selection: Selection,
    /// Best matching scroll anchor in the new block sequence.
    pub scroll_anchor: Option<ReconciledScrollAnchor>,
    /// Whether snapshot-local node IDs differ from the previous parse.
    pub block_identity_changed: bool,
}

/// Decision made when background parsing fails instead of producing geometry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseFailureDisposition {
    /// Failure belongs to a revision older than the displayed last-good parse.
    StaleIgnored,
    /// Keep the last-good semantic structure and its canonical source anchors.
    RetainLastGood {
        /// Revision of the structure that remains visible.
        last_good_revision: umark_document::DocumentRevision,
        /// Revision whose parser job failed.
        failed_revision: umark_document::DocumentRevision,
    },
}

/// Classifies a parse failure without clearing the last-good projection.
///
/// The editor may keep an already-created `PendingReparse` block for affected
/// optimistic source while preserving all unaffected last-good structure.
#[must_use]
pub fn retain_last_good_after_parse_failure(
    current: &RichProjection,
    failed_revision: umark_document::DocumentRevision,
) -> ParseFailureDisposition {
    if failed_revision < current.revision() {
        ParseFailureDisposition::StaleIgnored
    } else {
        ParseFailureDisposition::RetainLastGood {
            last_good_revision: current.revision(),
            failed_revision,
        }
    }
}

/// Rebuilds projection geometry for one accepted matching parse revision.
///
/// Snapshot-local render IDs are compared for diagnostics only and are never
/// reused across revisions. Canonical source anchors remain the sole selection
/// and scroll identity.
pub fn reconcile_projection(
    current: &RichProjection,
    document: &DocumentBuffer,
    parsed: &ParsedDocument,
    selection: Selection,
    scroll_anchor: Option<ProjectionScrollAnchor>,
) -> Result<ProjectionReconciliation, ProjectionError> {
    document.utf8_to_char(selection.anchor.offset)?;
    document.utf8_to_char(selection.head.offset)?;
    let projection = RichProjection::build(document, parsed)?;
    let block_identity_changed = current
        .blocks()
        .iter()
        .map(|block| block.node_id)
        .ne(projection.blocks().iter().map(|block| block.node_id));
    let scroll_anchor = scroll_anchor
        .map(|anchor| {
            document.utf8_to_char(anchor.source_anchor.offset)?;
            let block_index = projection
                .block_for_source(anchor.source_anchor.offset)
                .ok_or(ProjectionError::NoProjectedBlocks)?;
            let visual_utf16 =
                projection.source_anchor_to_visual_utf16(document, anchor.source_anchor)?;
            Ok::<ReconciledScrollAnchor, ProjectionError>(ReconciledScrollAnchor {
                block_index,
                visual_utf16,
            })
        })
        .transpose()?;
    Ok(ProjectionReconciliation {
        projection,
        selection,
        scroll_anchor,
        block_identity_changed,
    })
}

fn transform_block_geometry(
    block: &RichBlockProjection,
    outcome: &TransactionOutcome,
) -> Result<RichBlockProjection, ProjectionError> {
    let transform = outcome.anchor_transform();
    let mut transformed = block.clone();
    transformed.source_anchor = transform
        .transform_anchor(block.source_anchor)
        .map_err(crate::projection_map::VisualMapError::from)?;
    transformed.source_span = transformed_source_span(transform, block.source_span)?;
    transformed.content_span = block
        .content_span
        .map(|span| transformed_source_span(transform, span))
        .transpose()?;
    transformed.visual_map = block.visual_map.transformed(transform)?;
    Ok(transformed)
}

fn patch_identity_replacement(
    original: &RichBlockProjection,
    mut transformed: RichBlockProjection,
    document: &DocumentBuffer,
    evidence: &OptimisticEditEvidence,
    outcome: &TransactionOutcome,
) -> Result<RichBlockProjection, ProjectionError> {
    let replacement =
        evidence
            .replacement
            .as_deref()
            .ok_or_else(|| ProjectionError::ZipperMismatch {
                node_id: original.node_id,
                reason: "identity patch omitted its bounded replacement".to_owned(),
            })?;
    let edit = umark_document::TextEdit::new(evidence.edited_before, replacement);
    let parts = [vec![ReplacementVisualPart {
        start: 0,
        end: replacement.len(),
        kind: ReplacementVisualKind::Identity,
    }]
    .into_boxed_slice()];
    transformed.visual_map = original.visual_map.apply_inline_replacements(
        document,
        outcome.anchor_transform(),
        core::slice::from_ref(&edit),
        &parts,
    )?;
    transformed.style_runs = migrate_identity_styles(
        original,
        evidence.edited_before,
        replacement.len(),
        outcome.selection_before().head.bias,
    )?;
    if transformed.kind == RichBlockKind::SyntheticEmpty && !replacement.is_empty() {
        transformed.kind = RichBlockKind::Paragraph;
        transformed.content_span = Some(transformed.source_span);
    }
    if transformed.style_runs.is_empty() && transformed.visual_map.len_utf8().get() != 0 {
        let visual_end = transformed
            .visual_map
            .len_utf8()
            .get()
            .checked_sub(usize::from(transformed.visual_map.has_block_separator()))
            .ok_or(ProjectionError::CoordinateUnderflow)?;
        if visual_end != 0 {
            let kind = match transformed.kind {
                RichBlockKind::Heading(level) => RichStyleKind::Heading(level),
                _ => RichStyleKind::Paragraph,
            };
            transformed.style_runs.push(RichStyleRun {
                range: VisualRange::try_new(
                    VisualUtf8Offset::new(0),
                    VisualUtf8Offset::new(visual_end),
                )?,
                kind,
            });
        }
    }
    Ok(transformed)
}

fn migrate_identity_styles(
    block: &RichBlockProjection,
    replaced: SourceSpan,
    replacement_len: usize,
    insertion_bias: AnchorBias,
) -> Result<Vec<RichStyleRun>, ProjectionError> {
    let start = block
        .visual_map
        .source_boundary_to_visual_utf8(replaced.start(), AnchorBias::After)
        .ok_or_else(|| ProjectionError::ZipperMismatch {
            node_id: block.node_id,
            reason: "identity patch start is not visually mapped".to_owned(),
        })?;
    let end = block
        .visual_map
        .source_boundary_to_visual_utf8(replaced.end(), AnchorBias::Before)
        .ok_or_else(|| ProjectionError::ZipperMismatch {
            node_id: block.node_id,
            reason: "identity patch end is not visually mapped".to_owned(),
        })?;
    let removed = end
        .get()
        .checked_sub(start.get())
        .ok_or(ProjectionError::CoordinateUnderflow)?;
    block
        .style_runs
        .iter()
        .copied()
        .map(|run| {
            let run_start = run.range.start();
            let run_end = run.range.end();
            let insertion_at_end_extends = replaced.is_empty()
                && insertion_bias == AnchorBias::After
                && run_end == start
                && run_start < run_end;
            let (next_start, next_end) =
                if run_end < start || (run_end == start && !insertion_at_end_extends) {
                    (run_start, run_end)
                } else if insertion_at_end_extends || (run_start <= start && end <= run_end) {
                    (run_start, shift_visual(run_end, removed, replacement_len)?)
                } else if run_start >= end {
                    (
                        shift_visual(run_start, removed, replacement_len)?,
                        shift_visual(run_end, removed, replacement_len)?,
                    )
                } else {
                    return Err(ProjectionError::ZipperMismatch {
                        node_id: block.node_id,
                        reason: "identity patch partially overlaps a style run".to_owned(),
                    });
                };
            Ok(RichStyleRun {
                range: VisualRange::try_new(next_start, next_end)?,
                kind: run.kind,
            })
        })
        .collect()
}

fn shift_visual(
    offset: VisualUtf8Offset,
    removed: usize,
    inserted: usize,
) -> Result<VisualUtf8Offset, ProjectionError> {
    offset
        .get()
        .checked_sub(removed)
        .and_then(|value| value.checked_add(inserted))
        .map(VisualUtf8Offset::new)
        .ok_or(ProjectionError::CoordinateOverflow)
}

fn pending_block(
    document: &DocumentBuffer,
    mut block: RichBlockProjection,
) -> Result<RichBlockProjection, ProjectionError> {
    let had_separator = block.visual_map.has_block_separator();
    let mut builder = VisualSourceMapBuilder::new();
    if block.source_span.is_empty() {
        builder.push_empty_identity(TextAnchor::before(block.source_span.start()));
    } else {
        let _ = builder.push_source(
            document,
            block.source_span,
            VisualSegmentKind::SyntheticReadOnly,
        )?;
    }
    block.visual_map =
        finish_with_optional_separator(builder, block.source_span.end(), had_separator)?;
    block.kind = RichBlockKind::PendingReparse;
    block.editability = Editability::ReadOnlyStructured;
    block.style_runs.clear();
    Ok(block)
}

fn finish_with_optional_separator(
    builder: VisualSourceMapBuilder,
    source_end: umark_document::Utf8Offset,
    separator: bool,
) -> Result<crate::projection_map::VisualSourceMap, ProjectionError> {
    let mut map = builder.finish();
    if separator {
        map.append_block_separator(TextAnchor::after(source_end))?;
    }
    Ok(map)
}

/// Creates the canonical forward-affinity scroll anchor for a source position.
#[must_use]
pub const fn scroll_anchor_at(source_span: SourceSpan) -> ProjectionScrollAnchor {
    ProjectionScrollAnchor {
        source_anchor: TextAnchor::new(source_span.start(), AnchorBias::After),
        visual_utf16_within_block: VisualUtf16Offset::new(0),
    }
}
