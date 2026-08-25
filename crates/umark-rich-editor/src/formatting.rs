//! Pure, revision-checked planning for lossless inline Markdown formatting.

use umark_document::{
    CharOffset, DocumentBuffer, DocumentRevision, DocumentSnapshot, EditKind, EditTransaction,
    Selection, SourceSpan, TextAnchor, TextEdit, TransactionOutcome, Utf8Offset,
};
use umark_markdown::{
    Editability, MarkerKind, MarkerSpan, ParsedBlock, ParsedBlockKind, ParsedDocument,
    ParsedInline, ParsedInlineKind,
};
use umark_render_model::{RenderBlockKind, RenderInline, RenderInlineKind, RenderNodeId};

use crate::inline_code::{
    InlineCodePlanError, plan_inline_code_fence, plan_inline_code_fence_for_text,
};
use crate::link::{LinkDescriptorError, describe_link, is_simple_destination, label_is_safe};
use crate::pending_format::{
    PendingInlineFormat, PendingInlineFormatKind, PendingInlineFormatPhase, PendingInlineFormatSet,
};
use crate::projection::{ProjectionError, RichProjection, RichStyleKind, RichStyleRun};
use crate::projection_map::{
    ReplacementVisualKind, ReplacementVisualPart, VisualMapError, transformed_source_span,
};
use crate::reconciliation::OptimisticProjectionOutcome;
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

/// Input source retained by the single pending-format history transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingFormatInputKind {
    /// Ordinary keyboard or text-system insertion.
    Ordinary,
    /// Clipboard insertion, retained as a distinct unified-history kind.
    Paste,
    /// Final text committed by an input method.
    CompositionCommit,
}

impl PendingFormatInputKind {
    const fn edit_kind(self) -> EditKind {
        match self {
            Self::Ordinary => EditKind::Insert,
            Self::Paste => EditKind::Paste,
            Self::CompositionCommit => EditKind::CompositionCommit,
        }
    }
}

/// One user-visible inline formatting request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FormattingCommand {
    /// Toggle strong emphasis.
    ToggleBold,
    /// Toggle emphasis.
    ToggleItalic,
    /// Toggle GFM strikethrough.
    ToggleStrikethrough,
    /// Toggle a literal inline-code span.
    ToggleInlineCode,
    /// Wrap the selected label in a simple inline link.
    CreateLink {
        /// Destination preserved exactly without encoding or rewriting.
        destination: String,
    },
    /// Remove a simple inline link while retaining its label bytes.
    RemoveLink,
    /// Replace only a simple inline link destination.
    UpdateLinkDestination {
        /// New destination preserved exactly without rewriting.
        destination: String,
    },
    /// Commits ordinary or IME text through an armed or active collapsed-caret
    /// format. The input layer supplies text, never Markdown delimiters.
    ApplyPending {
        /// Complete pending state, including its exact armed/active geometry.
        pending: PendingInlineFormat,
        /// Committed replacement text, without formatting markers.
        replacement: String,
        /// Whether this is ordinary input or one IME commit history item.
        input_kind: PendingFormatInputKind,
    },
}

impl FormattingCommand {
    /// Returns the collapsed-caret pending format corresponding to a toggle.
    #[must_use]
    pub const fn pending_kind(&self) -> Option<PendingInlineFormatKind> {
        match self {
            Self::ToggleBold => Some(PendingInlineFormatKind::Bold),
            Self::ToggleItalic => Some(PendingInlineFormatKind::Italic),
            Self::ToggleStrikethrough => Some(PendingInlineFormatKind::Strikethrough),
            Self::ToggleInlineCode => Some(PendingInlineFormatKind::InlineCode),
            Self::CreateLink { .. }
            | Self::RemoveLink
            | Self::UpdateLinkDestination { .. }
            | Self::ApplyPending { .. } => None,
        }
    }
}

/// Semantic purpose of one bounded optimistic inline patch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InlineProjectionPatchKind {
    /// Install an inline marker pair.
    Add(PendingInlineFormatKind),
    /// Remove one parser-proven inline marker pair.
    Remove(PendingInlineFormatKind),
    /// Install a new simple inline link.
    CreateLink,
    /// Remove simple inline-link syntax but retain the label.
    RemoveLink,
    /// Replace only an existing destination.
    UpdateLinkDestination,
    /// Install the first visible text and all armed marker pairs.
    ActivatePending(PendingInlineFormatSet),
    /// Extend visible text already enclosed by active markers.
    ExtendPending(PendingInlineFormatSet),
}

/// Bounded source edits sufficient for an immediate inline projection patch.
///
/// The patch owns only marker/destination replacements and typed spans. It
/// never stores the document, a Rope, a parse tree, or a serialized paragraph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InlineProjectionPatch {
    data: Box<InlineProjectionPatchData>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct InlineProjectionPatchData {
    top_level_block: Option<RenderNodeId>,
    affected_source: SourceSpan,
    edits: Box<[TextEdit]>,
    replacement_parts: Box<[Box<[ReplacementVisualPart]>]>,
    kind: InlineProjectionPatchKind,
    inline_code_content: Option<InlineCodeContentPatch>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InlineCodeContentPatch {
    Install { semantic_after: SourceSpan },
    Extend { semantic_before: SourceSpan },
}

impl InlineProjectionPatch {
    /// Snapshot-local top-level block receiving the patch.
    #[must_use]
    pub const fn top_level_block(&self) -> Option<RenderNodeId> {
        self.data.top_level_block
    }

    /// Minimal pre-transaction source extent affected by the command.
    #[must_use]
    pub const fn affected_source(&self) -> SourceSpan {
        self.data.affected_source
    }

    /// Exact bounded source edits, in normalized transaction order.
    #[must_use]
    pub fn edits(&self) -> &[TextEdit] {
        &self.data.edits
    }

    /// Semantic patch purpose.
    #[must_use]
    pub const fn kind(&self) -> InlineProjectionPatchKind {
        self.data.kind
    }

    /// Applies this bounded patch after its transaction has committed.
    ///
    /// Only planner-proven replacement pieces are classified as visible or
    /// hidden. Unaffected visual segments and styles are migrated through the
    /// exact transaction transform; no Markdown bytes are reparsed here.
    pub fn apply(
        &self,
        current: &RichProjection,
        document: &DocumentBuffer,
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
        if !outcome.is_changed() {
            return Ok(OptimisticProjectionOutcome::Unchanged(current.clone()));
        }
        let mut candidates = current.blocks().iter().enumerate().filter(|(_, block)| {
            self.data.top_level_block.map_or_else(
                || {
                    block
                        .source_span
                        .contains_inclusive_end(self.data.affected_source.start())
                        && block
                            .source_span
                            .contains_inclusive_end(self.data.affected_source.end())
                        && block
                            .visual_map
                            .contains_editable_source_span(self.data.affected_source)
                },
                |node_id| block.node_id == Some(node_id),
            )
        });
        let Some((affected_index, block)) = candidates.next() else {
            return Err(ProjectionError::ZipperMismatch {
                node_id: self.data.top_level_block,
                reason: "formatting patch block is absent from the current projection".to_owned(),
            });
        };
        if candidates.next().is_some() {
            return Err(ProjectionError::ZipperMismatch {
                node_id: self.data.top_level_block,
                reason: "formatting patch block locator is ambiguous".to_owned(),
            });
        }
        if !block
            .source_span
            .contains_inclusive_end(self.data.affected_source.start())
            || !block
                .source_span
                .contains_inclusive_end(self.data.affected_source.end())
        {
            return Err(ProjectionError::ZipperMismatch {
                node_id: self.data.top_level_block,
                reason: "formatting patch escaped its planned top-level block".to_owned(),
            });
        }
        let transform = outcome.anchor_transform();
        let mut blocks = Vec::with_capacity(current.blocks().len());
        for (index, source_block) in current.blocks().iter().enumerate() {
            let mut transformed = source_block.clone();
            transformed.source_anchor = transform
                .transform_anchor(source_block.source_anchor)
                .map_err(crate::projection_map::VisualMapError::from)?;
            transformed.source_span = transformed_source_span(transform, source_block.source_span)?;
            transformed.content_span = source_block
                .content_span
                .map(|span| transformed_source_span(transform, span))
                .transpose()?;
            if index == affected_index {
                let mut visual_map = source_block.visual_map.apply_inline_replacements(
                    document,
                    transform,
                    &self.data.edits,
                    &self.data.replacement_parts,
                )?;
                if self.data.kind == InlineProjectionPatchKind::Add(PendingInlineFormatKind::Italic)
                {
                    let opening = self.data.edits.iter().find(|edit| {
                        edit.range().is_empty()
                            && edit.range().start() == self.data.affected_source.start()
                            && edit.replacement() == "*"
                    });
                    let closing = self.data.edits.iter().find(|edit| {
                        edit.range().is_empty()
                            && edit.range().start() == self.data.affected_source.end()
                            && edit.replacement() == "*"
                    });
                    if let (Some(opening), Some(closing)) = (opening, closing) {
                        visual_map = visual_map.repartition_equal_range_asterisk_markers(
                            document,
                            inserted_source_span(transform, opening)?,
                            inserted_source_span(transform, closing)?,
                        )?;
                    }
                }
                if self.data.kind
                    == InlineProjectionPatchKind::Remove(PendingInlineFormatKind::InlineCode)
                {
                    let literal = transformed_source_span(transform, self.data.affected_source)?;
                    visual_map =
                        visual_map.replace_complete_source_with_identity(document, literal)?;
                }
                if let Some(content) = self.data.inline_code_content {
                    let semantic = match content {
                        InlineCodeContentPatch::Install { semantic_after } => semantic_after,
                        InlineCodeContentPatch::Extend { semantic_before } => {
                            transformed_source_span(transform, semantic_before)?
                        }
                    };
                    visual_map =
                        visual_map.replace_complete_source_with_identity(document, semantic)?;
                }
                if self.data.kind == InlineProjectionPatchKind::UpdateLinkDestination {
                    let edit =
                        self.data
                            .edits
                            .first()
                            .ok_or_else(|| ProjectionError::ZipperMismatch {
                                node_id: self.data.top_level_block,
                                reason: "link destination patch omitted its source edit".to_owned(),
                            })?;
                    let mut suffixes =
                        source_block
                            .visual_map
                            .segments()
                            .iter()
                            .filter_map(|segment| {
                                let crate::projection_map::VisualSource::Span(span) =
                                    segment.source()
                                else {
                                    return None;
                                };
                                (segment.kind()
                                    == crate::projection_map::VisualSegmentKind::HiddenMarker
                                    && span.start() <= edit.range().start()
                                    && edit.range().end() <= span.end())
                                .then_some(span)
                            });
                    let suffix =
                        suffixes
                            .next()
                            .ok_or_else(|| ProjectionError::ZipperMismatch {
                                node_id: self.data.top_level_block,
                                reason: "link destination is not contained by one hidden suffix"
                                    .to_owned(),
                            })?;
                    if suffixes.next().is_some() {
                        return Err(ProjectionError::ZipperMismatch {
                            node_id: self.data.top_level_block,
                            reason: "link destination hidden suffix is ambiguous".to_owned(),
                        });
                    }
                    visual_map = visual_map.coalesce_untyped_hidden_source_within(
                        document,
                        transformed_source_span(transform, suffix)?,
                    )?;
                }
                transformed.style_runs =
                    self.patched_styles(source_block, &visual_map, document, outcome)?;
                transformed.visual_map = visual_map;
                if source_block.kind == crate::projection::RichBlockKind::SyntheticEmpty
                    && matches!(
                        self.data.kind,
                        InlineProjectionPatchKind::ActivatePending(_)
                    )
                {
                    transformed.kind = crate::projection::RichBlockKind::Paragraph;
                    transformed.content_span = Some(transformed.source_span);
                    if transformed.visual_map.len_utf8().get() != 0 {
                        transformed.style_runs.insert(
                            0,
                            style_run(
                                VisualRange::try_new(
                                    VisualUtf8Offset::new(0),
                                    transformed.visual_map.len_utf8(),
                                )?,
                                RichStyleKind::Paragraph,
                            )?,
                        );
                    }
                }
            } else {
                transformed.visual_map = source_block.visual_map.transformed(transform)?;
            }
            blocks.push(transformed);
        }
        let projection = current.rebuild_after_transaction(
            outcome.revision_after(),
            blocks,
            outcome.anchor_transform(),
            &[affected_index],
        )?;
        Ok(OptimisticProjectionOutcome::Patched {
            projection,
            block_index: affected_index,
        })
    }

    fn patched_styles(
        &self,
        block: &crate::projection::RichBlockProjection,
        patched_map: &crate::projection_map::VisualSourceMap,
        document: &DocumentBuffer,
        outcome: &TransactionOutcome,
    ) -> Result<Vec<RichStyleRun>, ProjectionError> {
        let effect = if self.data.kind
            == InlineProjectionPatchKind::Remove(PendingInlineFormatKind::InlineCode)
        {
            self.inline_code_removal_effect(block, patched_map, outcome)?
        } else {
            self.visual_effect(block)?
        };
        let range = effect.style_range;
        let mut styles = block.style_runs.clone();
        let removes_resized_inline_code = self.data.kind
            == InlineProjectionPatchKind::Remove(PendingInlineFormatKind::InlineCode)
            && effect.replaced_range != VisualRange::empty_at(effect.replaced_range.start());
        if removes_resized_inline_code {
            remove_one_style(&mut styles, RichStyleKind::InlineCode, range);
        }
        if visual_range_len(effect.replaced_range)? != effect.new_visible_len {
            styles = styles
                .into_iter()
                .map(|run| {
                    let extend_trailing = match self.data.kind {
                        InlineProjectionPatchKind::ExtendPending(formats) => {
                            is_block_style(run.kind)
                                || pending_set_contains_style(formats, run.kind)
                        }
                        InlineProjectionPatchKind::ActivatePending(_) => is_block_style(run.kind),
                        InlineProjectionPatchKind::Add(_)
                        | InlineProjectionPatchKind::Remove(_)
                        | InlineProjectionPatchKind::CreateLink
                        | InlineProjectionPatchKind::RemoveLink
                        | InlineProjectionPatchKind::UpdateLinkDestination => false,
                    };
                    shift_style_run(
                        run,
                        effect.replaced_range,
                        effect.new_visible_len,
                        extend_trailing,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
        }
        match self.data.kind {
            InlineProjectionPatchKind::Add(kind) => {
                let star_emphasis_outside_strong = kind == PendingInlineFormatKind::Italic
                    && self.wraps_existing_asterisk_strong(patched_map, document, outcome)?;
                insert_inline_style_with_order(
                    &mut styles,
                    style_run(range, style_for_pending(kind))?,
                    star_emphasis_outside_strong,
                );
            }
            InlineProjectionPatchKind::Remove(kind) => {
                if !removes_resized_inline_code {
                    let style = style_for_pending(kind);
                    remove_one_style(&mut styles, style, range);
                }
            }
            InlineProjectionPatchKind::CreateLink => {
                insert_inline_style(&mut styles, style_run(range, RichStyleKind::Link)?);
            }
            InlineProjectionPatchKind::RemoveLink => {
                styles.retain(|run| !(run.kind == RichStyleKind::Link && run.range == range));
            }
            InlineProjectionPatchKind::ActivatePending(formats) => {
                // Marker construction uses `**`, then `*`, then `~~`. CommonMark
                // parses the combined `***` run as Emphasis(Strong(...)), so
                // equal-range styles must be inserted outer-to-inner in this
                // exact order; `insert_inline_style` then stores AST postorder.
                for kind in [
                    PendingInlineFormatKind::Italic,
                    PendingInlineFormatKind::Bold,
                    PendingInlineFormatKind::Strikethrough,
                    PendingInlineFormatKind::InlineCode,
                ]
                .into_iter()
                .filter(|kind| formats.contains(*kind))
                {
                    insert_inline_style(&mut styles, style_run(range, style_for_pending(kind))?);
                }
            }
            InlineProjectionPatchKind::ExtendPending(_) => {}
            InlineProjectionPatchKind::UpdateLinkDestination => {}
        }
        Ok(styles)
    }

    fn wraps_existing_asterisk_strong(
        &self,
        patched_map: &crate::projection_map::VisualSourceMap,
        document: &DocumentBuffer,
        outcome: &TransactionOutcome,
    ) -> Result<bool, ProjectionError> {
        let opening_edit = self.data.edits.iter().find(|edit| {
            edit.range().is_empty()
                && edit.range().start() == self.data.affected_source.start()
                && edit.replacement() == "*"
        });
        let closing_edit = self.data.edits.iter().find(|edit| {
            edit.range().is_empty()
                && edit.range().start() == self.data.affected_source.end()
                && edit.replacement() == "*"
        });
        let (Some(opening_edit), Some(closing_edit)) = (opening_edit, closing_edit) else {
            return Ok(false);
        };
        let opening_inserted = inserted_source_span(outcome.anchor_transform(), opening_edit)?;
        let closing_inserted = inserted_source_span(outcome.anchor_transform(), closing_edit)?;
        let segments = patched_map.segments();
        let Some(opening_index) = segments.iter().rposition(|segment| {
            matches!(
                segment.source(),
                crate::projection_map::VisualSource::Span(span)
                    if segment.kind()
                        == crate::projection_map::VisualSegmentKind::HiddenMarker
                        && span.end() == opening_inserted.end()
            )
        }) else {
            return Ok(false);
        };
        let mut opening_start = match segments[opening_index].source() {
            crate::projection_map::VisualSource::Span(span) => span.start(),
            crate::projection_map::VisualSource::Anchor(_) => return Ok(false),
        };
        let mut cursor = opening_index;
        while let Some(previous_index) = cursor.checked_sub(1) {
            let previous = &segments[previous_index];
            let crate::projection_map::VisualSource::Span(span) = previous.source() else {
                break;
            };
            if previous.kind() != crate::projection_map::VisualSegmentKind::HiddenMarker
                || span.end() != opening_start
            {
                break;
            }
            opening_start = span.start();
            cursor = previous_index;
        }
        let Some(closing_index) = segments.iter().position(|segment| {
            matches!(
                segment.source(),
                crate::projection_map::VisualSource::Span(span)
                    if segment.kind()
                        == crate::projection_map::VisualSegmentKind::HiddenMarker
                        && span.start() == closing_inserted.start()
            )
        }) else {
            return Ok(false);
        };
        let mut closing_end = match segments[closing_index].source() {
            crate::projection_map::VisualSource::Span(span) => span.end(),
            crate::projection_map::VisualSource::Anchor(_) => return Ok(false),
        };
        let mut cursor = closing_index;
        while let Some(next_index) = cursor.checked_add(1) {
            let Some(next) = segments.get(next_index) else {
                break;
            };
            let crate::projection_map::VisualSource::Span(span) = next.source() else {
                break;
            };
            if next.kind() != crate::projection_map::VisualSegmentKind::HiddenMarker
                || span.start() != closing_end
            {
                break;
            }
            closing_end = span.end();
            cursor = next_index;
        }
        let opening = SourceSpan::try_new(opening_start, opening_inserted.end())?;
        let closing = SourceSpan::try_new(closing_inserted.start(), closing_end)?;
        Ok(document.slice_to_string(opening)? == "***"
            && document.slice_to_string(closing)? == "***")
    }

    fn inline_code_removal_effect(
        &self,
        block: &crate::projection::RichBlockProjection,
        patched_map: &crate::projection_map::VisualSourceMap,
        outcome: &TransactionOutcome,
    ) -> Result<FormattingVisualEffect, ProjectionError> {
        let invalid = || ProjectionError::ZipperMismatch {
            node_id: self.data.top_level_block,
            reason: "inline-code removal has invalid visual geometry".to_owned(),
        };
        let old_start = block
            .visual_map
            .source_boundary_to_visual_utf8(
                self.data.affected_source.start(),
                umark_document::AnchorBias::After,
            )
            .ok_or_else(invalid)?;
        let old_end = block
            .visual_map
            .source_boundary_to_visual_utf8(
                self.data.affected_source.end(),
                umark_document::AnchorBias::Before,
            )
            .ok_or_else(invalid)?;
        let literal =
            transformed_source_span(outcome.anchor_transform(), self.data.affected_source)?;
        let new_start = patched_map
            .source_boundary_to_visual_utf8(literal.start(), umark_document::AnchorBias::After)
            .ok_or_else(invalid)?;
        let new_end = patched_map
            .source_boundary_to_visual_utf8(literal.end(), umark_document::AnchorBias::After)
            .ok_or_else(invalid)?;
        let old_range = VisualRange::try_new(old_start, old_end)?;
        let new_visible_len = new_end
            .get()
            .checked_sub(new_start.get())
            .ok_or_else(invalid)?;
        Ok(FormattingVisualEffect {
            style_range: old_range,
            replaced_range: old_range,
            new_visible_len,
        })
    }

    fn visual_effect(
        &self,
        block: &crate::projection::RichBlockProjection,
    ) -> Result<FormattingVisualEffect, ProjectionError> {
        let invalid = || ProjectionError::ZipperMismatch {
            node_id: self.data.top_level_block,
            reason: "formatting patch has invalid visual geometry".to_owned(),
        };
        match self.data.kind {
            InlineProjectionPatchKind::Add(_) | InlineProjectionPatchKind::CreateLink => {
                let start = block
                    .visual_map
                    .source_boundary_to_visual_utf8(
                        self.data.affected_source.start(),
                        umark_document::AnchorBias::After,
                    )
                    .ok_or_else(invalid)?;
                let end = block
                    .visual_map
                    .source_boundary_to_visual_utf8(
                        self.data.affected_source.end(),
                        umark_document::AnchorBias::Before,
                    )
                    .ok_or_else(invalid)?;
                let range = VisualRange::try_new(start, end)?;
                Ok(FormattingVisualEffect {
                    style_range: range,
                    replaced_range: VisualRange::empty_at(start),
                    new_visible_len: 0,
                })
            }
            InlineProjectionPatchKind::Remove(_) | InlineProjectionPatchKind::RemoveLink => {
                let start = block
                    .visual_map
                    .source_boundary_to_visual_utf8(
                        self.data.affected_source.start(),
                        umark_document::AnchorBias::After,
                    )
                    .ok_or_else(invalid)?;
                let end = block
                    .visual_map
                    .source_boundary_to_visual_utf8(
                        self.data.affected_source.end(),
                        umark_document::AnchorBias::Before,
                    )
                    .ok_or_else(invalid)?;
                let range = VisualRange::try_new(start, end)?;
                Ok(FormattingVisualEffect {
                    style_range: range,
                    replaced_range: VisualRange::empty_at(start),
                    new_visible_len: 0,
                })
            }
            InlineProjectionPatchKind::ActivatePending(_)
            | InlineProjectionPatchKind::ExtendPending(_) => {
                let edit = self.data.edits.first().ok_or_else(invalid)?;
                let start = block
                    .visual_map
                    .source_boundary_to_visual_utf8(
                        edit.range().start(),
                        umark_document::AnchorBias::After,
                    )
                    .ok_or_else(invalid)?;
                let old_end = block
                    .visual_map
                    .source_boundary_to_visual_utf8(
                        edit.range().end(),
                        umark_document::AnchorBias::Before,
                    )
                    .ok_or_else(invalid)?;
                let visible = self
                    .data
                    .replacement_parts
                    .first()
                    .ok_or_else(invalid)?
                    .iter()
                    .filter(|part| part.kind == ReplacementVisualKind::Identity)
                    .try_fold(0usize, |total, part| {
                        total.checked_add(part.end.checked_sub(part.start)?)
                    })
                    .ok_or_else(invalid)?;
                let end = start
                    .get()
                    .checked_add(visible)
                    .map(VisualUtf8Offset::new)
                    .ok_or_else(invalid)?;
                Ok(FormattingVisualEffect {
                    style_range: VisualRange::try_new(start, end)?,
                    replaced_range: VisualRange::try_new(start, old_end)?,
                    new_visible_len: visible,
                })
            }
            InlineProjectionPatchKind::UpdateLinkDestination => {
                let empty = VisualRange::empty_at(VisualUtf8Offset::new(0));
                Ok(FormattingVisualEffect {
                    style_range: empty,
                    replaced_range: empty,
                    new_visible_len: 0,
                })
            }
        }
    }
}

fn inserted_source_span(
    transform: &umark_document::AnchorTransform,
    edit: &TextEdit,
) -> Result<SourceSpan, ProjectionError> {
    let start = transform
        .transform_anchor(TextAnchor::before(edit.range().start()))
        .map_err(VisualMapError::from)?
        .offset;
    let end = start
        .get()
        .checked_add(edit.replacement_len_bytes())
        .map(Utf8Offset::new)
        .ok_or(VisualMapError::LengthOverflow {
            coordinate: "UTF-8",
        })?;
    Ok(SourceSpan::try_new(start, end)?)
}

fn remove_one_style(
    styles: &mut Vec<RichStyleRun>,
    kind: RichStyleKind,
    range: VisualRange<VisualUtf8Offset>,
) {
    if let Some(index) = styles
        .iter()
        .position(|run| run.kind == kind && run.range == range)
    {
        styles.remove(index);
    }
}

fn insert_inline_style(styles: &mut Vec<RichStyleRun>, new_run: RichStyleRun) {
    insert_inline_style_with_order(styles, new_run, false);
}

fn insert_inline_style_with_order(
    styles: &mut Vec<RichStyleRun>,
    new_run: RichStyleRun,
    star_emphasis_outside_strong: bool,
) {
    let insertion = styles
        .iter()
        .position(|run| {
            if is_block_style(run.kind) {
                return false;
            }
            let same_range = run.range == new_run.range;
            let canonical_star_tie = star_emphasis_outside_strong
                && same_range
                && new_run.kind == RichStyleKind::Emphasis
                && run.kind == RichStyleKind::Strong;
            let new_is_child = !canonical_star_tie
                && run.range.start() <= new_run.range.start()
                && new_run.range.end() <= run.range.end();
            let new_is_earlier_sibling = new_run.range.end() <= run.range.start();
            new_is_child || new_is_earlier_sibling
        })
        .unwrap_or(styles.len());
    styles.insert(insertion, new_run);
}

#[derive(Clone, Copy)]
struct FormattingVisualEffect {
    style_range: VisualRange<VisualUtf8Offset>,
    replaced_range: VisualRange<VisualUtf8Offset>,
    new_visible_len: usize,
}

/// Applies a planner-issued inline patch after the matching transaction.
///
/// This free function keeps editor integration declarative: callers do not
/// inspect or recreate Markdown markers.
pub fn apply_inline_projection_patch(
    current: &RichProjection,
    document: &DocumentBuffer,
    patch: &InlineProjectionPatch,
    outcome: &TransactionOutcome,
) -> Result<OptimisticProjectionOutcome, ProjectionError> {
    patch.apply(current, document, outcome)
}

fn style_for_pending(kind: PendingInlineFormatKind) -> RichStyleKind {
    match kind {
        PendingInlineFormatKind::Bold => RichStyleKind::Strong,
        PendingInlineFormatKind::Italic => RichStyleKind::Emphasis,
        PendingInlineFormatKind::Strikethrough => RichStyleKind::Strikethrough,
        PendingInlineFormatKind::InlineCode => RichStyleKind::InlineCode,
    }
}

fn style_run(
    range: VisualRange<VisualUtf8Offset>,
    kind: RichStyleKind,
) -> Result<RichStyleRun, ProjectionError> {
    Ok(RichStyleRun { range, kind })
}

fn shift_style_run(
    run: RichStyleRun,
    replaced: VisualRange<VisualUtf8Offset>,
    replacement_len: usize,
    extend_trailing: bool,
) -> Result<RichStyleRun, ProjectionError> {
    let start = run.range.start();
    let end = run.range.end();
    let insertion_extends =
        extend_trailing && replaced.is_empty() && end == replaced.start() && start < end;
    let (start, end) = if insertion_extends {
        (
            start,
            shifted_visual(end, visual_range_len(replaced)?, replacement_len)?,
        )
    } else if end <= replaced.start() {
        (start, end)
    } else if start <= replaced.start() && replaced.end() <= end {
        (
            start,
            shifted_visual(end, visual_range_len(replaced)?, replacement_len)?,
        )
    } else if start >= replaced.end() {
        (
            shifted_visual(start, visual_range_len(replaced)?, replacement_len)?,
            shifted_visual(end, visual_range_len(replaced)?, replacement_len)?,
        )
    } else {
        return Err(ProjectionError::ZipperMismatch {
            node_id: None,
            reason: "formatting replacement partially overlaps an existing style run".to_owned(),
        });
    };
    Ok(RichStyleRun {
        range: VisualRange::try_new(start, end)?,
        kind: run.kind,
    })
}

const fn is_block_style(kind: RichStyleKind) -> bool {
    matches!(kind, RichStyleKind::Paragraph | RichStyleKind::Heading(_))
}

fn pending_set_contains_style(formats: PendingInlineFormatSet, style: RichStyleKind) -> bool {
    formats.iter().any(|kind| style_for_pending(kind) == style)
}

fn shifted_visual(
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

fn visual_range_len(range: VisualRange<VisualUtf8Offset>) -> Result<usize, ProjectionError> {
    range
        .end()
        .get()
        .checked_sub(range.start().get())
        .ok_or(ProjectionError::CoordinateUnderflow)
}

/// Applicable formatting work. Applying the transaction remains the owning
/// editor's responsibility.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FormattingPlan {
    /// One revision-guarded multi-edit history unit.
    pub transaction: EditTransaction,
    /// Directional marker-free selection after the transaction.
    pub selection_after: Selection,
    /// Bounded immediate projection update; matching parse still reconciles it.
    pub optimistic_patch: InlineProjectionPatch,
    /// Exact pending state after an `ApplyPending` transaction. Other
    /// formatting commands leave editor-owned pending state unchanged.
    pub pending_after: Option<PendingInlineFormat>,
}

/// Observable context for a conservative planner refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FormattingIssue {
    /// Stable operation name.
    pub operation: &'static str,
    /// Stable reason suitable for diagnostics and tests.
    pub reason: &'static str,
    /// Relevant canonical source extent when one is available.
    pub source_span: Option<SourceSpan>,
}

/// Complete planner result. No failure is silently converted into an edit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FormattingDecision {
    /// Exact lossless plan is ready to apply.
    Applicable(FormattingPlan),
    /// The request intentionally changes no source, such as an empty URL.
    NoOp,
    /// Source is valid but outside Rich mode's conservative formatting subset.
    RequiresSplit(FormattingIssue),
    /// Selection, revision, or transaction geometry is invalid.
    InvalidSelection(FormattingIssue),
    /// More than one exact parser marker could satisfy the command.
    AmbiguousMarkers(FormattingIssue),
}

/// Result of proving an armed pending-format composition context before the
/// first transient marked-text update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PendingCompositionPreparation {
    /// Bounded, Rope-free evidence that can finalize any later commit text.
    Prepared(PendingCompositionTemplate),
    /// The caret is in valid source that Rich mode cannot safely format.
    RequiresSplit(FormattingIssue),
    /// Revision, selection, or pending geometry is invalid.
    InvalidSelection(FormattingIssue),
}

/// Bounded evidence retained across one IME composition.
///
/// This value holds no snapshot, Rope, parsed tree, or source text. Dynamic
/// inline-code fences are chosen from the final committed fragment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PendingCompositionTemplate {
    revision_started: DocumentRevision,
    original_range: SourceSpan,
    selection_before: Selection,
    top_level_block: Option<RenderNodeId>,
    pending: PendingInlineFormat,
    boundary: PendingDelimiterBoundary,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PendingDelimiterBoundary {
    before: Option<char>,
    after: Option<char>,
    escaped: bool,
}

impl PendingCompositionTemplate {
    /// Committed revision from which composition began.
    #[must_use]
    pub const fn revision_started(&self) -> DocumentRevision {
        self.revision_started
    }

    /// Exact pre-composition range (collapsed for pending formatting).
    #[must_use]
    pub const fn original_range(&self) -> SourceSpan {
        self.original_range
    }

    /// Directional selection captured before marked text began.
    #[must_use]
    pub const fn selection_before(&self) -> Selection {
        self.selection_before
    }

    /// Finalizes against the active transient range and current revision.
    ///
    /// The returned transaction is a planner container for one exact
    /// `current_range -> formatted final` replacement. The input adapter must
    /// submit that replacement through `commit_composition`, not through
    /// `DocumentBuffer::apply_transaction`, so history remains one original-
    /// to-final IME unit.
    #[must_use]
    pub fn finalize(
        &self,
        current_range: SourceSpan,
        selection_current: Selection,
        revision_current: DocumentRevision,
        final_text: &str,
    ) -> FormattingDecision {
        match self.finalize_inner(
            current_range,
            selection_current,
            revision_current,
            final_text,
        ) {
            Ok(Some(plan)) => FormattingDecision::Applicable(plan),
            Ok(None) => FormattingDecision::NoOp,
            Err(failure) => failure.into_decision(),
        }
    }

    fn finalize_inner(
        &self,
        current_range: SourceSpan,
        selection_current: Selection,
        revision_current: DocumentRevision,
        final_text: &str,
    ) -> Result<Option<FormattingPlan>, PlanFailure> {
        const OPERATION: &str = "finalize pending composition format";
        if current_range.start() != self.original_range.start()
            || revision_current < self.revision_started
            || selection_current.anchor.offset < current_range.start()
            || selection_current.anchor.offset > current_range.end()
            || selection_current.head.offset < current_range.start()
            || selection_current.head.offset > current_range.end()
        {
            return Err(PlanFailure::invalid(
                OPERATION,
                "active composition no longer matches its bounded template",
                Some(current_range),
            ));
        }
        if final_text.is_empty() {
            return Ok(None);
        }
        if final_text.bytes().any(|byte| matches!(byte, b'\r' | b'\n')) {
            return Err(PlanFailure::requires(
                OPERATION,
                "pending inline format cannot cross a block boundary",
                current_range,
            ));
        }
        let formats = self.pending.formats();
        let inline_code = formats.contains(PendingInlineFormatKind::InlineCode);
        if inline_code
            && formats
                .iter()
                .any(|kind| kind != PendingInlineFormatKind::InlineCode)
        {
            return Err(PlanFailure::requires(
                OPERATION,
                "inline code cannot be combined with other inline formats",
                current_range,
            ));
        }
        if !pending_delimiters_are_safe(self.boundary, final_text, formats) {
            return Err(PlanFailure::requires(
                OPERATION,
                "final composition text cannot form a safe inline delimiter pair",
                current_range,
            ));
        }
        let (opening, closing) = if inline_code {
            let fence = plan_inline_code_fence_for_text(final_text).map_err(|_| {
                PlanFailure::invalid(
                    OPERATION,
                    "final inline-code fence geometry is invalid",
                    Some(current_range),
                )
            })?;
            (fence.opening, fence.closing)
        } else {
            pending_marker_pair(formats)
        };
        let visible_start = current_range
            .start()
            .get()
            .checked_add(opening.len())
            .ok_or_else(|| {
                PlanFailure::invalid(OPERATION, "composition coordinate overflow", None)
            })?;
        let visible_end = visible_start.checked_add(final_text.len()).ok_or_else(|| {
            PlanFailure::invalid(OPERATION, "composition coordinate overflow", None)
        })?;
        let content_span =
            SourceSpan::try_new(Utf8Offset::new(visible_start), Utf8Offset::new(visible_end))
                .map_err(|_| {
                    PlanFailure::invalid(OPERATION, "composition content span is invalid", None)
                })?;
        let pending_after = self
            .pending
            .activated(self.original_range.start(), content_span)
            .ok_or_else(|| {
                PlanFailure::invalid(OPERATION, "composition activation is invalid", None)
            })?;
        let capacity = opening
            .len()
            .checked_add(final_text.len())
            .and_then(|value| value.checked_add(closing.len()))
            .ok_or_else(|| {
                PlanFailure::invalid(OPERATION, "composition replacement overflow", None)
            })?;
        let mut replacement = String::with_capacity(capacity);
        replacement.push_str(&opening);
        replacement.push_str(final_text);
        replacement.push_str(&closing);
        let selection_after = Selection::collapsed(TextAnchor::after(Utf8Offset::new(visible_end)));
        let transaction = EditTransaction::try_new(
            [TextEdit::new(current_range, replacement)],
            selection_current,
            selection_after,
            EditKind::CompositionCommit,
            revision_current,
        )
        .map_err(|_| PlanFailure::invalid(OPERATION, "composition transaction is invalid", None))?;
        let full_len = source_replacement_len(&transaction);
        let kind = InlineProjectionPatchKind::ActivatePending(formats);
        let optimistic_patch = InlineProjectionPatch {
            data: Box::new(InlineProjectionPatchData {
                top_level_block: self.top_level_block,
                affected_source: current_range,
                edits: transaction.edits().to_vec().into_boxed_slice(),
                replacement_parts: pending_replacement_parts(
                    full_len,
                    opening.len(),
                    final_text.len(),
                    kind,
                )?,
                kind,
                inline_code_content: inline_code.then_some(InlineCodeContentPatch::Install {
                    semantic_after: content_span,
                }),
            }),
        };
        Ok(Some(FormattingPlan {
            transaction,
            selection_after,
            optimistic_patch,
            pending_after: Some(pending_after),
        }))
    }
}

/// Stateless formatting planner over one immutable committed revision.
pub struct FormattingPlanner;

impl FormattingPlanner {
    /// Plans one lossless inline command without mutating `DocumentBuffer`.
    #[must_use]
    pub fn plan(
        snapshot: &DocumentSnapshot,
        parsed: &ParsedDocument,
        selection: Selection,
        command: FormattingCommand,
    ) -> FormattingDecision {
        match plan_inner(snapshot, parsed, selection, command) {
            Ok(Some(plan)) => FormattingDecision::Applicable(plan),
            Ok(None) => FormattingDecision::NoOp,
            Err(failure) => failure.into_decision(),
        }
    }

    /// Proves and captures a Rope-free armed-format template before IME marked
    /// text mutates the document.
    #[must_use]
    pub fn begin_pending_composition(
        snapshot: &DocumentSnapshot,
        parsed: &ParsedDocument,
        selection: Selection,
        pending: PendingInlineFormat,
    ) -> PendingCompositionPreparation {
        const OPERATION: &str = "begin pending composition format";
        let selected = selection.ordered_span();
        let invalid = |reason| {
            PendingCompositionPreparation::InvalidSelection(FormattingIssue {
                operation: OPERATION,
                reason,
                source_span: Some(selected),
            })
        };
        if snapshot.revision() != parsed.revision || !snapshot.contains_only_committed_text() {
            return invalid("composition template requires the matching committed parse");
        }
        if !selection.is_collapsed()
            || snapshot.utf8_to_char(selection.head.offset).is_err()
            || !matches!(
                pending.phase(),
                PendingInlineFormatPhase::Armed { caret } if caret == selection.head.offset
            )
            || boundary_inside_marker(parsed, selection.head.offset)
        {
            return invalid("composition template requires its exact armed caret");
        }
        let block = containing_editable_block(parsed, selected);
        if block.is_none() && !(snapshot.is_empty() && parsed.block_tree.blocks.is_empty()) {
            return PendingCompositionPreparation::RequiresSplit(FormattingIssue {
                operation: OPERATION,
                reason: "armed caret is outside one editable rich block",
                source_span: Some(selected),
            });
        }
        let formats = pending.formats();
        if formats.contains(PendingInlineFormatKind::InlineCode)
            && formats
                .iter()
                .any(|kind| kind != PendingInlineFormatKind::InlineCode)
        {
            return PendingCompositionPreparation::RequiresSplit(FormattingIssue {
                operation: OPERATION,
                reason: "inline code cannot be combined with other inline formats",
                source_span: Some(selected),
            });
        }
        if block.is_some_and(|block| {
            !pending_ambient_is_safe(block, selection.head.offset, pending.formats())
        }) {
            return PendingCompositionPreparation::RequiresSplit(FormattingIssue {
                operation: OPERATION,
                reason: "pending format conflicts with the ambient inline style",
                source_span: Some(selected),
            });
        }
        if let Some(block) = block {
            match wrapper_add_context_is_stable(snapshot, parsed, block, selected, OPERATION) {
                Ok(true) => {}
                Ok(false) => {
                    return PendingCompositionPreparation::RequiresSplit(FormattingIssue {
                        operation: OPERATION,
                        reason: "pending markers could capture existing literal Markdown source",
                        source_span: Some(selected),
                    });
                }
                Err(failure) => {
                    return PendingCompositionPreparation::InvalidSelection(failure.issue);
                }
            }
        }
        let boundary = match pending_delimiter_boundary(snapshot, selection.head.offset, OPERATION)
        {
            Ok(value) => value,
            Err(failure) => {
                return PendingCompositionPreparation::InvalidSelection(failure.issue);
            }
        };
        PendingCompositionPreparation::Prepared(PendingCompositionTemplate {
            revision_started: snapshot.revision(),
            original_range: selected,
            selection_before: selection,
            top_level_block: block.map(|value| value.id),
            pending,
            boundary,
        })
    }

    /// Plans one mutation of text already enclosed by an active pending marker
    /// pair without consulting a stale parse tree.
    ///
    /// `original_range` is expressed in the active pending state's committed
    /// coordinate space. `current_range` is the exact range replaced by the
    /// imminent operation (for IME commit this is the transient marked range).
    /// The returned patch keeps existing hidden marker segments and style runs.
    #[must_use]
    pub fn plan_active_pending_replacement(
        pending: PendingInlineFormat,
        original_range: SourceSpan,
        current_range: SourceSpan,
        selection_current: Selection,
        revision_current: DocumentRevision,
        replacement: &str,
        input_kind: PendingFormatInputKind,
    ) -> FormattingDecision {
        match plan_active_pending_replacement_inner(
            pending,
            ActivePendingReplacementRequest {
                original_range,
                current_range,
                selection_current,
                revision_current,
                replacement,
                input_kind,
            },
            None,
        ) {
            Ok(Some(plan)) => FormattingDecision::Applicable(plan),
            Ok(None) => FormattingDecision::NoOp,
            Err(failure) => failure.into_decision(),
        }
    }
}

#[derive(Clone, Copy)]
enum FailureClass {
    RequiresSplit,
    InvalidSelection,
    AmbiguousMarkers,
}

#[derive(Clone, Copy)]
struct PlanFailure {
    class: FailureClass,
    issue: FormattingIssue,
}

impl PlanFailure {
    const fn requires(operation: &'static str, reason: &'static str, span: SourceSpan) -> Self {
        Self {
            class: FailureClass::RequiresSplit,
            issue: FormattingIssue {
                operation,
                reason,
                source_span: Some(span),
            },
        }
    }

    const fn invalid(
        operation: &'static str,
        reason: &'static str,
        span: Option<SourceSpan>,
    ) -> Self {
        Self {
            class: FailureClass::InvalidSelection,
            issue: FormattingIssue {
                operation,
                reason,
                source_span: span,
            },
        }
    }

    const fn ambiguous(operation: &'static str, span: SourceSpan) -> Self {
        Self {
            class: FailureClass::AmbiguousMarkers,
            issue: FormattingIssue {
                operation,
                reason: "multiple exact markers match one semantic node",
                source_span: Some(span),
            },
        }
    }

    fn into_decision(self) -> FormattingDecision {
        match self.class {
            FailureClass::RequiresSplit => FormattingDecision::RequiresSplit(self.issue),
            FailureClass::InvalidSelection => FormattingDecision::InvalidSelection(self.issue),
            FailureClass::AmbiguousMarkers => FormattingDecision::AmbiguousMarkers(self.issue),
        }
    }
}

fn plan_inner(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    selection: Selection,
    command: FormattingCommand,
) -> Result<Option<FormattingPlan>, PlanFailure> {
    let operation = operation_name(&command);
    if snapshot.revision() != parsed.revision || !snapshot.contains_only_committed_text() {
        return Err(PlanFailure::invalid(
            operation,
            "formatting requires the matching committed parse revision",
            Some(selection.ordered_span()),
        ));
    }
    snapshot
        .utf8_to_char(selection.anchor.offset)
        .map_err(|_| PlanFailure::invalid(operation, "invalid UTF-8 selection anchor", None))?;
    snapshot
        .utf8_to_char(selection.head.offset)
        .map_err(|_| PlanFailure::invalid(operation, "invalid UTF-8 selection head", None))?;
    let selected = selection.ordered_span();
    if boundary_inside_marker(parsed, selected.start())
        || boundary_inside_marker(parsed, selected.end())
    {
        return Err(PlanFailure::invalid(
            operation,
            "selection endpoint lies inside a Markdown marker",
            Some(selected),
        ));
    }
    let block = containing_editable_block(parsed, selected);
    if let FormattingCommand::ApplyPending {
        pending,
        replacement,
        input_kind,
    } = command
    {
        if block.is_none() && !(snapshot.is_empty() && parsed.block_tree.blocks.is_empty()) {
            return Err(PlanFailure::requires(
                operation,
                "pending format caret is not inside an editable block",
                selected,
            ));
        }
        return plan_pending_input(
            snapshot,
            parsed,
            block,
            selection,
            pending,
            replacement,
            input_kind,
        );
    }
    let block = block.ok_or_else(|| {
        PlanFailure::requires(
            operation,
            "selection is not inside one lossless paragraph or ATX heading",
            selected,
        )
    })?;
    match command {
        FormattingCommand::ToggleBold => {
            plan_toggle(snapshot, parsed, block, selection, ToggleKind::Bold)
        }
        FormattingCommand::ToggleItalic => {
            plan_toggle(snapshot, parsed, block, selection, ToggleKind::Italic)
        }
        FormattingCommand::ToggleStrikethrough => plan_toggle(
            snapshot,
            parsed,
            block,
            selection,
            ToggleKind::Strikethrough,
        ),
        FormattingCommand::ToggleInlineCode => {
            plan_toggle(snapshot, parsed, block, selection, ToggleKind::InlineCode)
        }
        FormattingCommand::CreateLink { destination } => {
            plan_create_link(snapshot, parsed, block, selection, destination)
        }
        FormattingCommand::RemoveLink => plan_remove_link(snapshot, parsed, block, selection),
        FormattingCommand::UpdateLinkDestination { destination } => {
            plan_update_link(snapshot, parsed, block, selection, destination)
        }
        FormattingCommand::ApplyPending { .. } => Err(PlanFailure::invalid(
            operation,
            "pending formatting command was not dispatched",
            Some(selected),
        )),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ToggleKind {
    Bold,
    Italic,
    Strikethrough,
    InlineCode,
}

impl ToggleKind {
    const fn parsed_kind(self) -> ParsedInlineKind {
        match self {
            Self::Bold => ParsedInlineKind::Strong,
            Self::Italic => ParsedInlineKind::Emphasis,
            Self::Strikethrough => ParsedInlineKind::Strikethrough,
            Self::InlineCode => ParsedInlineKind::InlineCode,
        }
    }

    const fn markers(self) -> (MarkerKind, MarkerKind) {
        match self {
            Self::Bold => (MarkerKind::StrongOpen, MarkerKind::StrongClose),
            Self::Italic => (MarkerKind::EmphasisOpen, MarkerKind::EmphasisClose),
            Self::Strikethrough => (
                MarkerKind::StrikethroughOpen,
                MarkerKind::StrikethroughClose,
            ),
            Self::InlineCode => (MarkerKind::InlineCodeOpen, MarkerKind::InlineCodeClose),
        }
    }

    const fn pending(self) -> PendingInlineFormatKind {
        match self {
            Self::Bold => PendingInlineFormatKind::Bold,
            Self::Italic => PendingInlineFormatKind::Italic,
            Self::Strikethrough => PendingInlineFormatKind::Strikethrough,
            Self::InlineCode => PendingInlineFormatKind::InlineCode,
        }
    }

    const fn operation(self) -> &'static str {
        match self {
            Self::Bold => "toggle bold",
            Self::Italic => "toggle italic",
            Self::Strikethrough => "toggle strikethrough",
            Self::InlineCode => "toggle inline code",
        }
    }

    const fn default_marker(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strikethrough => "~~",
            Self::InlineCode => "`",
        }
    }
}

fn plan_toggle(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selection: Selection,
    kind: ToggleKind,
) -> Result<Option<FormattingPlan>, PlanFailure> {
    let selected = selection.ordered_span();
    if selected.is_empty() {
        return Ok(None);
    }
    let exact = exact_containing_format(parsed, block, selected, kind)?;
    if let Some((node, open, close)) = exact {
        return remove_format(
            snapshot,
            parsed,
            block,
            selection,
            kind,
            node,
            (open, close),
        )
        .map(Some);
    }
    if selection_intersects_unsafe_inline(block, selected, kind) {
        return Err(PlanFailure::requires(
            kind.operation(),
            "selection intersects an atomic, raw, break, or code inline",
            selected,
        ));
    }
    if !selection_source_identity_proof(snapshot, parsed, block, selected)?.0 {
        return Err(PlanFailure::requires(
            kind.operation(),
            "formatting requires source-identical visible text",
            selected,
        ));
    }
    if kind == ToggleKind::InlineCode
        && parsed
            .marker_map
            .all()
            .iter()
            .any(|marker| spans_overlap(marker.span, selected))
    {
        return Err(PlanFailure::requires(
            kind.operation(),
            "inline code cannot absorb existing hidden Markdown markers",
            selected,
        ));
    }
    add_format(snapshot, parsed, block, selection, kind).map(Some)
}

fn add_format(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selection: Selection,
    kind: ToggleKind,
) -> Result<FormattingPlan, PlanFailure> {
    let selected = selection.ordered_span();
    if !wrapper_add_context_is_stable(snapshot, parsed, block, selected, kind.operation())? {
        return Err(PlanFailure::requires(
            kind.operation(),
            "inline wrapper could change adjacent Markdown semantics",
            selected,
        ));
    }
    if kind != ToggleKind::InlineCode
        && source_span_contains_any(snapshot, selected, b"@.:/", kind.operation())?
    {
        return Err(PlanFailure::requires(
            kind.operation(),
            "inline wrapper could activate a GFM autolink",
            selected,
        ));
    }
    let (opening, closing) = if kind == ToggleKind::InlineCode {
        if is_escaped_position(snapshot, selected.start(), kind.operation())?
            || char_before(snapshot, selected.start(), kind.operation())? == Some('`')
            || char_at(snapshot, selected.end(), kind.operation())? == Some('`')
        {
            return Err(PlanFailure::requires(
                kind.operation(),
                "inline-code fence would merge with or be escaped by adjacent source",
                selected,
            ));
        }
        let fence = plan_inline_code_fence(snapshot, selected).map_err(|error| match error {
            InlineCodePlanError::EmptySelection => PlanFailure::invalid(
                kind.operation(),
                "inline code requires non-empty selection",
                Some(selected),
            ),
            InlineCodePlanError::MultilineSelection => PlanFailure::requires(
                kind.operation(),
                "multiline inline code requires Split mode",
                selected,
            ),
            InlineCodePlanError::CoordinateOverflow | InlineCodePlanError::Document(_) => {
                PlanFailure::invalid(
                    kind.operation(),
                    "inline-code source geometry is invalid",
                    Some(selected),
                )
            }
        })?;
        (fence.opening, fence.closing)
    } else {
        if !delimiter_is_safe(snapshot, parsed, selected, kind)? {
            return Err(PlanFailure::requires(
                kind.operation(),
                "conservative delimiter flanking check rejected the selection",
                selected,
            ));
        }
        let marker = kind.default_marker().to_owned();
        (marker.clone(), marker)
    };
    let edits = vec![
        TextEdit::new(SourceSpan::empty_at(selected.start()), opening.clone()),
        TextEdit::new(SourceSpan::empty_at(selected.end()), closing),
    ];
    let selection_after = wrapped_selection(selection, opening.len()).ok_or_else(|| {
        PlanFailure::invalid(
            kind.operation(),
            "formatted selection coordinate overflow",
            Some(selected),
        )
    })?;
    build_plan(
        snapshot,
        selection,
        selection_after,
        edits,
        PlanPatch {
            block: Some(block.id),
            affected_source: selected,
            kind: InlineProjectionPatchKind::Add(kind.pending()),
            operation: kind.operation(),
            inline_code_content: (kind == ToggleKind::InlineCode).then_some(
                InlineCodeContentPatch::Install {
                    semantic_after: selection_after.ordered_span(),
                },
            ),
        },
    )
}

fn remove_format(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selection: Selection,
    kind: ToggleKind,
    node: &ParsedInline,
    markers: (MarkerSpan, MarkerSpan),
) -> Result<FormattingPlan, PlanFailure> {
    let (open, close) = markers;
    let content = SourceSpan::try_new(open.span.end(), close.span.start()).map_err(|_| {
        PlanFailure::invalid(
            kind.operation(),
            "inline marker content geometry is invalid",
            Some(node.span),
        )
    })?;
    if removed_marker_bridges_delimiter_runs(snapshot, open.span, kind.operation())?
        || removed_marker_bridges_delimiter_runs(snapshot, close.span, kind.operation())?
    {
        return Err(PlanFailure::requires(
            kind.operation(),
            "marker removal would join surviving delimiter runs",
            node.span,
        ));
    }
    if !wrapper_removal_inline_is_stable(
        snapshot,
        parsed,
        block,
        node,
        content,
        node.span,
        kind.operation(),
    )? {
        return Err(PlanFailure::requires(
            kind.operation(),
            "marker removal could change adjacent inline Markdown semantics",
            node.span,
        ));
    }
    if wrapper_removal_can_change_block_kind(snapshot, block, content, node.span, kind.operation())?
    {
        return Err(PlanFailure::requires(
            kind.operation(),
            "marker removal could change the containing Markdown block kind",
            node.span,
        ));
    }
    if kind == ToggleKind::InlineCode
        && !inline_code_unwrap_is_safe(snapshot, content, node.span, kind.operation())?
    {
        return Err(PlanFailure::requires(
            kind.operation(),
            "inline-code literal would become Markdown structure after marker removal",
            node.span,
        ));
    }
    let mut edits = vec![TextEdit::new(open.span, "")];
    edits.push(TextEdit::new(close.span, ""));
    let selection_after =
        transformed_selection(snapshot, selection, &edits, kind.operation(), node.span)?;
    build_plan(
        snapshot,
        selection,
        selection_after,
        edits,
        PlanPatch {
            block: Some(block.id),
            affected_source: node.span,
            kind: InlineProjectionPatchKind::Remove(kind.pending()),
            operation: kind.operation(),
            inline_code_content: None,
        },
    )
}

fn removed_marker_bridges_delimiter_runs(
    snapshot: &DocumentSnapshot,
    marker: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    let before = char_before(snapshot, marker.start(), operation)?;
    let after = char_at(snapshot, marker.end(), operation)?;
    Ok(before.is_some_and(is_inline_delimiter_character)
        && after.is_some_and(is_inline_delimiter_character))
}

fn is_inline_delimiter_character(character: char) -> bool {
    matches!(character, '*' | '_' | '~' | '`' | '[' | ']')
}

fn inline_code_unwrap_is_safe(
    snapshot: &DocumentSnapshot,
    content: SourceSpan,
    complete: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    if !inline_code_literal_is_plain_text(snapshot, content, operation)? {
        return Ok(false);
    }
    let before = char_before(snapshot, complete.start(), operation)?;
    let after = char_at(snapshot, complete.end(), operation)?;
    Ok(!matches!(
        before,
        Some('\\' | '`' | '*' | '_' | '~' | '[' | '!' | '<' | '&')
    ) && !matches!(after, Some('`' | '*' | '_' | '~' | ']' | '>' | ';')))
}

fn inline_code_literal_is_plain_text(
    snapshot: &DocumentSnapshot,
    span: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    let mut cursor = span.start().get();
    while cursor < span.end().get() {
        let (chunk, chunk_start) = snapshot
            .chunk_at_utf8(Utf8Offset::new(cursor))
            .map_err(|_| PlanFailure::invalid(operation, "cannot scan inline-code text", None))?;
        let local_start = cursor.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "inline-code text coordinate underflow", None)
        })?;
        let chunk_end = chunk_start.get().checked_add(chunk.len()).ok_or_else(|| {
            PlanFailure::invalid(operation, "inline-code text coordinate overflow", None)
        })?;
        let source_end = chunk_end.min(span.end().get());
        let local_end = source_end.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "inline-code text coordinate underflow", None)
        })?;
        let fragment = chunk.get(local_start..local_end).ok_or_else(|| {
            PlanFailure::invalid(operation, "inline-code text boundary is invalid", None)
        })?;
        if fragment.bytes().any(|byte| matches!(byte, b'\r' | b'\n'))
            || !fragment
                .chars()
                .all(|character| character.is_alphanumeric() || character.is_whitespace())
        {
            return Ok(false);
        }
        if fragment.is_empty() {
            return Err(PlanFailure::invalid(
                operation,
                "inline-code text scan made no progress",
                None,
            ));
        }
        cursor = source_end;
    }
    Ok(true)
}

fn wrapper_removal_can_change_block_kind(
    snapshot: &DocumentSnapshot,
    block: &ParsedBlock,
    content: SourceSpan,
    complete: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    if !matches!(
        block.kind,
        ParsedBlockKind::Paragraph | ParsedBlockKind::Heading { .. }
    ) {
        return Ok(true);
    }
    let line = snapshot.utf8_to_line(complete.start()).map_err(|_| {
        PlanFailure::invalid(
            operation,
            "cannot locate inline-code source line",
            Some(complete),
        )
    })?;
    let line_start = snapshot.line_start_utf8(line).map_err(|_| {
        PlanFailure::invalid(
            operation,
            "cannot locate inline-code line start",
            Some(complete),
        )
    })?;
    let line_prefix = SourceSpan::try_new(line_start, complete.start()).map_err(|_| {
        PlanFailure::invalid(
            operation,
            "inline-code line-prefix geometry is invalid",
            Some(complete),
        )
    })?;
    if !source_span_is_ascii_indentation(snapshot, line_prefix, operation)? {
        return Ok(false);
    }
    let prefix = source_prefix_bytes(snapshot, content, 32, operation)?;
    Ok(starts_markdown_block_trigger(&prefix))
}

fn starts_markdown_block_trigger(source: &[u8]) -> bool {
    let indentation = source
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count();
    if source.is_empty() || indentation > 0 {
        return true;
    }
    let source = &source[indentation..];
    let Some(first) = source.first().copied() else {
        return false;
    };
    if matches!(
        first,
        b'#' | b'>' | b'-' | b'+' | b'*' | b'=' | b'|' | b'<' | b'[' | b'`' | b'~' | b'_'
    ) {
        return true;
    }
    let digit_count = source
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    digit_count > 0
        && source
            .get(digit_count)
            .is_some_and(|byte| matches!(byte, b'.' | b')'))
        && source
            .get(digit_count + 1)
            .is_none_or(|byte| matches!(byte, b' ' | b'\t'))
}

fn source_span_is_ascii_indentation(
    snapshot: &DocumentSnapshot,
    span: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    let mut cursor = span.start().get();
    while cursor < span.end().get() {
        let (chunk, chunk_start) = snapshot
            .chunk_at_utf8(Utf8Offset::new(cursor))
            .map_err(|_| PlanFailure::invalid(operation, "cannot scan source indentation", None))?;
        let local_start = cursor.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source indentation coordinate underflow", None)
        })?;
        let chunk_end = chunk_start.get().checked_add(chunk.len()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source indentation coordinate overflow", None)
        })?;
        let source_end = chunk_end.min(span.end().get());
        let local_end = source_end.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source indentation coordinate underflow", None)
        })?;
        let fragment = chunk.get(local_start..local_end).ok_or_else(|| {
            PlanFailure::invalid(operation, "source indentation boundary is invalid", None)
        })?;
        if !fragment.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
            return Ok(false);
        }
        if fragment.is_empty() {
            return Err(PlanFailure::invalid(
                operation,
                "source indentation scan made no progress",
                None,
            ));
        }
        cursor = source_end;
    }
    Ok(true)
}

fn source_prefix_bytes(
    snapshot: &DocumentSnapshot,
    span: SourceSpan,
    limit: usize,
    operation: &'static str,
) -> Result<Vec<u8>, PlanFailure> {
    let mut prefix = Vec::with_capacity(limit.min(span.len_bytes()));
    let mut cursor = span.start().get();
    while cursor < span.end().get() && prefix.len() < limit {
        let (chunk, chunk_start) = snapshot
            .chunk_at_utf8(Utf8Offset::new(cursor))
            .map_err(|_| PlanFailure::invalid(operation, "cannot read source prefix", None))?;
        let local_start = cursor.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source prefix coordinate underflow", None)
        })?;
        let chunk_end = chunk_start.get().checked_add(chunk.len()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source prefix coordinate overflow", None)
        })?;
        let source_end = chunk_end.min(span.end().get());
        let local_end = source_end.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source prefix coordinate underflow", None)
        })?;
        let fragment = chunk.get(local_start..local_end).ok_or_else(|| {
            PlanFailure::invalid(operation, "source prefix boundary is invalid", None)
        })?;
        let remaining = limit.saturating_sub(prefix.len());
        prefix.extend(fragment.as_bytes().iter().copied().take(remaining));
        if fragment.is_empty() {
            return Err(PlanFailure::invalid(
                operation,
                "source prefix scan made no progress",
                None,
            ));
        }
        cursor = source_end;
    }
    Ok(prefix)
}

fn plan_create_link(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selection: Selection,
    destination: String,
) -> Result<Option<FormattingPlan>, PlanFailure> {
    let selected = selection.ordered_span();
    if destination.is_empty() {
        return Ok(None);
    }
    if selected.is_empty() {
        return Err(PlanFailure::invalid(
            "create link",
            "link creation requires a non-empty label selection",
            Some(selected),
        ));
    }
    if !is_simple_destination(&destination) {
        return Err(PlanFailure::requires(
            "create link",
            "destination is outside the simple inline-link subset",
            selected,
        ));
    }
    if describe_link(snapshot, parsed, selection)
        .map_err(|error| link_failure("create link", selected, error))?
        .is_some()
        || selection_intersects_link_or_unsafe(block, selected)
        || !selection_source_identity_proof(snapshot, parsed, block, selected)?.0
        || !label_is_safe(snapshot, selected)
        || source_span_contains_any(snapshot, selected, b"\\`*_~[]<>@.:/", "create link")?
        || char_before(snapshot, selected.start(), "create link")? == Some('!')
        || is_escaped_position(snapshot, selected.start(), "create link")?
        || !wrapper_add_context_is_stable(snapshot, parsed, block, selected, "create link")?
    {
        return Err(PlanFailure::requires(
            "create link",
            "selection cannot be represented as one simple inline link label",
            selected,
        ));
    }
    let suffix = format!("]({destination})");
    let edits = vec![
        TextEdit::new(SourceSpan::empty_at(selected.start()), "["),
        TextEdit::new(SourceSpan::empty_at(selected.end()), suffix),
    ];
    let selection_after = wrapped_selection(selection, 1).ok_or_else(|| {
        PlanFailure::invalid(
            "create link",
            "link label selection coordinate overflow",
            Some(selected),
        )
    })?;
    build_plan(
        snapshot,
        selection,
        selection_after,
        edits,
        PlanPatch {
            block: Some(block.id),
            affected_source: selected,
            kind: InlineProjectionPatchKind::CreateLink,
            operation: "create link",
            inline_code_content: None,
        },
    )
    .map(Some)
}

fn plan_remove_link(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selection: Selection,
) -> Result<Option<FormattingPlan>, PlanFailure> {
    let selected = selection.ordered_span();
    let Some(link) = describe_link(snapshot, parsed, selection)
        .map_err(|error| link_failure("remove link", selected, error))?
    else {
        return Ok(None);
    };
    if block_has_unstable_literal_source(snapshot, parsed, block)?
        || !link_label_exposure_is_safe(snapshot, parsed, block, &link)?
    {
        return Err(PlanFailure::requires(
            "remove link",
            "link label cannot be exposed as source-identical plain text",
            link.label_span,
        ));
    }
    if wrapper_removal_can_change_block_kind(
        snapshot,
        block,
        link.label_span,
        link.source_span,
        "remove link",
    )? {
        return Err(PlanFailure::requires(
            "remove link",
            "link removal could change the containing Markdown block kind",
            link.source_span,
        ));
    }
    if !wrapper_boundaries_are_stable(snapshot, parsed, link.source_span, "remove link")? {
        return Err(PlanFailure::requires(
            "remove link",
            "link removal could change adjacent inline Markdown semantics",
            link.source_span,
        ));
    }
    let label_open = SourceSpan::try_new(link.source_span.start(), link.label_span.start())
        .map_err(|_| {
            PlanFailure::invalid(
                "remove link",
                "invalid link label marker geometry",
                Some(link.source_span),
            )
        })?;
    let suffix =
        SourceSpan::try_new(link.label_span.end(), link.source_span.end()).map_err(|_| {
            PlanFailure::invalid(
                "remove link",
                "invalid link destination marker geometry",
                Some(link.source_span),
            )
        })?;
    let edits = vec![TextEdit::new(label_open, ""), TextEdit::new(suffix, "")];
    let selection_after =
        transformed_selection(snapshot, selection, &edits, "remove link", link.source_span)?;
    build_plan(
        snapshot,
        selection,
        selection_after,
        edits,
        PlanPatch {
            block: Some(block.id),
            affected_source: link.source_span,
            kind: InlineProjectionPatchKind::RemoveLink,
            operation: "remove link",
            inline_code_content: None,
        },
    )
    .map(Some)
}

fn link_label_exposure_is_safe(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    link: &crate::link::LinkEditDescriptor,
) -> Result<bool, PlanFailure> {
    let Some(link_node) = block
        .inlines
        .iter()
        .flat_map(ParsedInline::iter_depth_first)
        .find(|inline| inline.id == link.node_id && inline.kind == ParsedInlineKind::Link)
    else {
        return Ok(false);
    };
    if link_node.children.iter().any(|child| {
        child
            .iter_depth_first()
            .any(|descendant| descendant.kind != ParsedInlineKind::Text)
    }) {
        return Ok(false);
    }
    if !label_is_safe(snapshot, link.label_span)
        || source_span_contains_any(snapshot, link.label_span, b"\\`*_~[]<>", "remove link")?
    {
        return Ok(false);
    }
    Ok(selection_source_identity_proof(snapshot, parsed, block, link.label_span)?.0)
}

fn plan_update_link(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selection: Selection,
    destination: String,
) -> Result<Option<FormattingPlan>, PlanFailure> {
    let selected = selection.ordered_span();
    if destination.is_empty() {
        return Ok(None);
    }
    if !is_simple_destination(&destination) {
        return Err(PlanFailure::requires(
            "update link destination",
            "destination is outside the simple inline-link subset",
            selected,
        ));
    }
    let Some(link) = describe_link(snapshot, parsed, selection)
        .map_err(|error| link_failure("update link destination", selected, error))?
    else {
        return Ok(None);
    };
    if !inline_marker_topology_is_local(parsed, block, selected) {
        return Err(PlanFailure::requires(
            "update link destination",
            "link update is surrounded by an unproved sibling delimiter topology",
            selected,
        ));
    }
    if link.destination == destination {
        return Ok(None);
    }
    let edits = vec![TextEdit::new(link.destination_span, destination)];
    let selection_after = transformed_selection(
        snapshot,
        selection,
        &edits,
        "update link destination",
        link.source_span,
    )?;
    build_plan(
        snapshot,
        selection,
        selection_after,
        edits,
        PlanPatch {
            block: Some(block.id),
            affected_source: link.source_span,
            kind: InlineProjectionPatchKind::UpdateLinkDestination,
            operation: "update link destination",
            inline_code_content: None,
        },
    )
    .map(Some)
}

fn plan_pending_input(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: Option<&ParsedBlock>,
    selection: Selection,
    pending: PendingInlineFormat,
    replacement: String,
    input_kind: PendingFormatInputKind,
) -> Result<Option<FormattingPlan>, PlanFailure> {
    const OPERATION: &str = "apply pending inline format";
    let selected = selection.ordered_span();
    if !selection.is_collapsed() {
        return Err(PlanFailure::invalid(
            OPERATION,
            "pending inline format requires a collapsed selection",
            Some(selected),
        ));
    }
    if replacement.is_empty() {
        return Ok(None);
    }
    if replacement
        .bytes()
        .any(|byte| matches!(byte, b'\r' | b'\n'))
    {
        return Err(PlanFailure::requires(
            OPERATION,
            "pending inline format cannot cross a block boundary",
            selected,
        ));
    }
    let formats = pending.formats();
    if formats.is_empty() {
        return Err(PlanFailure::invalid(
            OPERATION,
            "pending inline format set is empty",
            Some(selected),
        ));
    }
    let inline_code = formats.contains(PendingInlineFormatKind::InlineCode);
    if inline_code
        && formats
            .iter()
            .any(|kind| kind != PendingInlineFormatKind::InlineCode)
    {
        return Err(PlanFailure::requires(
            OPERATION,
            "inline code cannot be combined with emphasis or strikethrough",
            selected,
        ));
    }

    if matches!(pending.phase(), PendingInlineFormatPhase::Active { .. }) {
        return plan_active_pending_replacement_inner(
            pending,
            ActivePendingReplacementRequest {
                original_range: selected,
                current_range: selected,
                selection_current: selection,
                revision_current: snapshot.revision(),
                replacement: &replacement,
                input_kind,
            },
            block.map(|value| value.id),
        );
    }
    if block
        .is_some_and(|block| !pending_ambient_is_safe(block, selected.start(), pending.formats()))
    {
        return Err(PlanFailure::requires(
            OPERATION,
            "pending format conflicts with the ambient inline style",
            selected,
        ));
    }
    if let Some(block) = block
        && !wrapper_add_context_is_stable(snapshot, parsed, block, selected, OPERATION)?
    {
        return Err(PlanFailure::requires(
            OPERATION,
            "pending markers could capture existing literal Markdown source",
            selected,
        ));
    }
    let boundary = pending_delimiter_boundary(snapshot, selected.start(), OPERATION)?;
    if !pending_delimiters_are_safe(boundary, &replacement, formats) {
        return Err(PlanFailure::requires(
            OPERATION,
            "replacement cannot form a safe inline delimiter pair at this caret",
            selected,
        ));
    }

    let (source_replacement, visible_prefix_len, patch_kind, pending_after) = match pending.phase()
    {
        PendingInlineFormatPhase::Armed { caret } => {
            if selection.head.offset != caret {
                return Err(PlanFailure::invalid(
                    OPERATION,
                    "selection no longer matches the armed format caret",
                    Some(selected),
                ));
            }
            let (opening, closing) = if inline_code {
                let fence =
                    plan_inline_code_fence_for_text(&replacement).map_err(|error| match error {
                        InlineCodePlanError::MultilineSelection => PlanFailure::requires(
                            OPERATION,
                            "multiline inline code requires Split mode",
                            selected,
                        ),
                        InlineCodePlanError::EmptySelection
                        | InlineCodePlanError::CoordinateOverflow
                        | InlineCodePlanError::Document(_) => PlanFailure::invalid(
                            OPERATION,
                            "pending inline-code geometry is invalid",
                            Some(selected),
                        ),
                    })?;
                (fence.opening, fence.closing)
            } else {
                pending_marker_pair(formats)
            };
            let visible_start = caret.get().checked_add(opening.len()).ok_or_else(|| {
                PlanFailure::invalid(
                    OPERATION,
                    "pending format coordinate overflow",
                    Some(selected),
                )
            })?;
            let visible_end = visible_start
                .checked_add(replacement.len())
                .ok_or_else(|| {
                    PlanFailure::invalid(
                        OPERATION,
                        "pending format coordinate overflow",
                        Some(selected),
                    )
                })?;
            let content_span =
                SourceSpan::try_new(Utf8Offset::new(visible_start), Utf8Offset::new(visible_end))
                    .map_err(|_| {
                    PlanFailure::invalid(
                        OPERATION,
                        "pending content span is invalid",
                        Some(selected),
                    )
                })?;
            let pending_after = pending.activated(caret, content_span).ok_or_else(|| {
                PlanFailure::invalid(
                    OPERATION,
                    "pending activation geometry is invalid",
                    Some(selected),
                )
            })?;
            let mut marked = String::with_capacity(
                opening
                    .len()
                    .checked_add(replacement.len())
                    .and_then(|value| value.checked_add(closing.len()))
                    .ok_or_else(|| {
                        PlanFailure::invalid(
                            OPERATION,
                            "pending replacement length overflow",
                            Some(selected),
                        )
                    })?,
            );
            marked.push_str(&opening);
            marked.push_str(&replacement);
            marked.push_str(&closing);
            (
                marked,
                opening.len(),
                InlineProjectionPatchKind::ActivatePending(formats),
                pending_after,
            )
        }
        PendingInlineFormatPhase::Active { .. } => {
            return Err(PlanFailure::invalid(
                OPERATION,
                "active pending format was not dispatched to its bounded planner",
                Some(selected),
            ));
        }
    };

    let caret = selected.start().get();
    let visible_start = caret.checked_add(visible_prefix_len).ok_or_else(|| {
        PlanFailure::invalid(
            OPERATION,
            "pending caret coordinate overflow",
            Some(selected),
        )
    })?;
    let visible_end = visible_start
        .checked_add(replacement.len())
        .ok_or_else(|| {
            PlanFailure::invalid(
                OPERATION,
                "pending caret coordinate overflow",
                Some(selected),
            )
        })?;
    let selection_after = Selection::collapsed(TextAnchor::after(Utf8Offset::new(visible_end)));
    let edits = vec![TextEdit::new(selected, source_replacement)];
    let transaction = EditTransaction::try_new(
        edits.clone(),
        selection,
        selection_after,
        input_kind.edit_kind(),
        snapshot.revision(),
    )
    .map_err(|_| {
        PlanFailure::invalid(
            OPERATION,
            "pending format transaction geometry is invalid",
            Some(selected),
        )
    })?;
    let optimistic_patch = InlineProjectionPatch {
        data: Box::new(InlineProjectionPatchData {
            top_level_block: block.map(|value| value.id),
            affected_source: selected,
            edits: transaction.edits().to_vec().into_boxed_slice(),
            replacement_parts: pending_replacement_parts(
                source_replacement_len(&transaction),
                visible_prefix_len,
                replacement.len(),
                patch_kind,
            )?,
            kind: patch_kind,
            inline_code_content: inline_code.then_some(InlineCodeContentPatch::Install {
                semantic_after: SourceSpan::try_new(
                    Utf8Offset::new(visible_start),
                    Utf8Offset::new(visible_end),
                )
                .map_err(|_| {
                    PlanFailure::invalid(
                        OPERATION,
                        "pending inline-code content span is invalid",
                        None,
                    )
                })?,
            }),
        }),
    };
    Ok(Some(FormattingPlan {
        transaction,
        selection_after,
        optimistic_patch,
        pending_after: Some(pending_after),
    }))
}

struct ActivePendingReplacementRequest<'a> {
    original_range: SourceSpan,
    current_range: SourceSpan,
    selection_current: Selection,
    revision_current: DocumentRevision,
    replacement: &'a str,
    input_kind: PendingFormatInputKind,
}

fn plan_active_pending_replacement_inner(
    pending: PendingInlineFormat,
    request: ActivePendingReplacementRequest<'_>,
    top_level_block: Option<RenderNodeId>,
) -> Result<Option<FormattingPlan>, PlanFailure> {
    const OPERATION: &str = "extend active pending inline format";
    let ActivePendingReplacementRequest {
        original_range,
        current_range,
        selection_current,
        revision_current,
        replacement,
        input_kind,
    } = request;
    let PendingInlineFormatPhase::Active { content_span } = pending.phase() else {
        return Err(PlanFailure::invalid(
            OPERATION,
            "active replacement requires installed pending markers",
            Some(original_range),
        ));
    };
    if current_range.start() != original_range.start()
        || !content_span.contains_inclusive_end(original_range.start())
        || !content_span.contains_inclusive_end(original_range.end())
        || selection_current.anchor.offset < current_range.start()
        || selection_current.anchor.offset > current_range.end()
        || selection_current.head.offset < current_range.start()
        || selection_current.head.offset > current_range.end()
    {
        return Err(PlanFailure::invalid(
            OPERATION,
            "replacement no longer matches the active marker content range",
            Some(current_range),
        ));
    }
    if replacement.is_empty() && original_range.is_empty() {
        return Ok(None);
    }
    if !original_range.is_empty() {
        return Err(PlanFailure::requires(
            OPERATION,
            "active formatted range replacement requires a fresh parse",
            original_range,
        ));
    }
    if pending
        .formats()
        .contains(PendingInlineFormatKind::InlineCode)
        && original_range.start() != content_span.start()
        && original_range.start() != content_span.end()
    {
        return Err(PlanFailure::requires(
            OPERATION,
            "interior inline-code edits can change CommonMark padding semantics",
            original_range,
        ));
    }
    if pending_replacement_is_structure_sensitive(replacement, pending.formats())
        || (original_range.start() == content_span.start()
            && replacement
                .chars()
                .next()
                .is_none_or(|character| !character.is_alphanumeric()))
        || (original_range.end() == content_span.end()
            && replacement
                .chars()
                .next_back()
                .is_none_or(|character| !character.is_alphanumeric()))
    {
        return Err(PlanFailure::requires(
            OPERATION,
            "replacement could invalidate the active delimiter run",
            original_range,
        ));
    }
    let pending_after = pending
        .after_committed_edit(original_range, replacement.len())
        .ok_or_else(|| {
            PlanFailure::invalid(
                OPERATION,
                "active pending-format geometry is invalid",
                Some(original_range),
            )
        })?;
    let source_end = current_range
        .start()
        .get()
        .checked_add(replacement.len())
        .ok_or_else(|| PlanFailure::invalid(OPERATION, "active pending caret overflow", None))?;
    let selection_after = Selection::collapsed(TextAnchor::after(Utf8Offset::new(source_end)));
    let transaction = EditTransaction::try_new(
        [TextEdit::new(current_range, replacement)],
        selection_current,
        selection_after,
        input_kind.edit_kind(),
        revision_current,
    )
    .map_err(|_| {
        PlanFailure::invalid(
            OPERATION,
            "active pending transaction geometry is invalid",
            Some(current_range),
        )
    })?;
    let kind = InlineProjectionPatchKind::ExtendPending(pending.formats());
    let replacement_parts = pending_replacement_parts(
        source_replacement_len(&transaction),
        0,
        replacement.len(),
        kind,
    )?;
    Ok(Some(FormattingPlan {
        optimistic_patch: InlineProjectionPatch {
            data: Box::new(InlineProjectionPatchData {
                top_level_block,
                affected_source: current_range,
                edits: transaction.edits().to_vec().into_boxed_slice(),
                replacement_parts,
                kind,
                inline_code_content: pending
                    .formats()
                    .contains(PendingInlineFormatKind::InlineCode)
                    .then_some(InlineCodeContentPatch::Extend {
                        semantic_before: content_span,
                    }),
            }),
        },
        transaction,
        selection_after,
        pending_after: Some(pending_after),
    }))
}

fn pending_ambient_is_safe(
    block: &ParsedBlock,
    caret: Utf8Offset,
    _requested: PendingInlineFormatSet,
) -> bool {
    block
        .inlines
        .iter()
        .flat_map(ParsedInline::iter_depth_first)
        .filter(|inline| inline.span.contains_inclusive_end(caret))
        .all(|inline| {
            !matches!(
                inline.kind,
                ParsedInlineKind::Strong
                    | ParsedInlineKind::Emphasis
                    | ParsedInlineKind::Strikethrough
                    | ParsedInlineKind::InlineCode
                    | ParsedInlineKind::Link
            )
        })
}

fn pending_delimiter_boundary(
    snapshot: &DocumentSnapshot,
    caret: Utf8Offset,
    operation: &'static str,
) -> Result<PendingDelimiterBoundary, PlanFailure> {
    snapshot
        .utf8_to_char(caret)
        .map_err(|_| PlanFailure::invalid(operation, "invalid pending caret boundary", None))?;
    Ok(PendingDelimiterBoundary {
        before: char_before(snapshot, caret, operation)?,
        after: char_at(snapshot, caret, operation)?,
        escaped: is_escaped_position(snapshot, caret, operation)?,
    })
}

fn pending_delimiters_are_safe(
    boundary: PendingDelimiterBoundary,
    replacement: &str,
    formats: PendingInlineFormatSet,
) -> bool {
    let Some(first) = replacement.chars().next() else {
        return false;
    };
    let Some(last) = replacement.chars().next_back() else {
        return false;
    };
    if boundary.escaped {
        return false;
    }
    if formats.contains(PendingInlineFormatKind::InlineCode) {
        return boundary.before != Some('`') && boundary.after != Some('`');
    }
    if pending_replacement_is_structure_sensitive(replacement, formats)
        || !left_flanking(boundary.before, first)
        || !right_flanking(last, boundary.after)
    {
        return false;
    }
    let has_asterisk = formats.contains(PendingInlineFormatKind::Bold)
        || formats.contains(PendingInlineFormatKind::Italic);
    let has_tilde = formats.contains(PendingInlineFormatKind::Strikethrough);
    !((has_asterisk && (boundary.before == Some('*') || boundary.after == Some('*')))
        || (has_tilde && (boundary.before == Some('~') || boundary.after == Some('~'))))
}

fn pending_marker_pair(formats: PendingInlineFormatSet) -> (String, String) {
    let mut opening = String::new();
    let mut closing = String::new();
    for kind in formats.iter() {
        let marker = match kind {
            PendingInlineFormatKind::Bold => "**",
            PendingInlineFormatKind::Italic => "*",
            PendingInlineFormatKind::Strikethrough => "~~",
            PendingInlineFormatKind::InlineCode => "`",
        };
        opening.push_str(marker);
        closing.insert_str(0, marker);
    }
    (opening, closing)
}

fn pending_replacement_is_structure_sensitive(
    replacement: &str,
    formats: PendingInlineFormatSet,
) -> bool {
    if formats.contains(PendingInlineFormatKind::InlineCode) {
        return replacement
            .bytes()
            .any(|byte| matches!(byte, b'\r' | b'\n' | b'`'));
    }
    replacement.bytes().any(|byte| {
        matches!(
            byte,
            b'\r'
                | b'\n'
                | b'\\'
                | b'['
                | b']'
                | b'('
                | b')'
                | b'<'
                | b'>'
                | b'!'
                | b'&'
                | b';'
                | b'*'
                | b'_'
                | b'~'
                | b'`'
                | b'@'
                | b'.'
                | b':'
                | b'/'
        )
    })
}

fn source_replacement_len(transaction: &EditTransaction) -> usize {
    transaction
        .edits()
        .first()
        .map_or(0, TextEdit::replacement_len_bytes)
}

fn pending_replacement_parts(
    full_len: usize,
    visible_start: usize,
    visible_len: usize,
    kind: InlineProjectionPatchKind,
) -> Result<Box<[Box<[ReplacementVisualPart]>]>, PlanFailure> {
    let visible_end = visible_start.checked_add(visible_len).ok_or_else(|| {
        PlanFailure::invalid(
            "apply pending inline format",
            "pending visual replacement length overflow",
            None,
        )
    })?;
    if visible_end > full_len {
        return Err(PlanFailure::invalid(
            "apply pending inline format",
            "pending visual replacement exceeds its source edit",
            None,
        ));
    }
    let mut parts = Vec::new();
    if let InlineProjectionPatchKind::ActivatePending(formats) = kind {
        let mut marker_cursor = 0usize;
        for length in pending_opening_marker_lengths(formats, visible_start) {
            let marker_end = marker_cursor.checked_add(length).ok_or_else(|| {
                PlanFailure::invalid(
                    "apply pending inline format",
                    "pending opening marker length overflow",
                    None,
                )
            })?;
            parts.push(ReplacementVisualPart {
                start: marker_cursor,
                end: marker_end,
                kind: ReplacementVisualKind::Hidden,
            });
            marker_cursor = marker_end;
        }
        if marker_cursor != visible_start {
            return Err(PlanFailure::invalid(
                "apply pending inline format",
                "pending opening marker geometry is inconsistent",
                None,
            ));
        }
    }
    parts.push(ReplacementVisualPart {
        start: visible_start,
        end: visible_end,
        kind: ReplacementVisualKind::Identity,
    });
    if let InlineProjectionPatchKind::ActivatePending(formats) = kind {
        let mut marker_cursor = visible_end;
        for length in pending_closing_marker_lengths(formats, full_len - visible_end) {
            let marker_end = marker_cursor.checked_add(length).ok_or_else(|| {
                PlanFailure::invalid(
                    "apply pending inline format",
                    "pending closing marker length overflow",
                    None,
                )
            })?;
            parts.push(ReplacementVisualPart {
                start: marker_cursor,
                end: marker_end,
                kind: ReplacementVisualKind::Hidden,
            });
            marker_cursor = marker_end;
        }
        if marker_cursor != full_len {
            return Err(PlanFailure::invalid(
                "apply pending inline format",
                "pending closing marker geometry is inconsistent",
                None,
            ));
        }
    }
    Ok(vec![parts.into_boxed_slice()].into_boxed_slice())
}

fn pending_opening_marker_lengths(
    formats: PendingInlineFormatSet,
    inline_code_total: usize,
) -> Vec<usize> {
    if formats.contains(PendingInlineFormatKind::InlineCode) {
        return vec![inline_code_total];
    }
    [
        (PendingInlineFormatKind::Italic, 1usize),
        (PendingInlineFormatKind::Bold, 2usize),
        (PendingInlineFormatKind::Strikethrough, 2usize),
    ]
    .into_iter()
    .filter_map(|(kind, length)| formats.contains(kind).then_some(length))
    .collect()
}

fn pending_closing_marker_lengths(
    formats: PendingInlineFormatSet,
    inline_code_total: usize,
) -> Vec<usize> {
    let mut lengths = pending_opening_marker_lengths(formats, inline_code_total);
    lengths.reverse();
    lengths
}

fn standard_replacement_parts(
    edits: &[TextEdit],
    kind: InlineProjectionPatchKind,
) -> Box<[Box<[ReplacementVisualPart]>]> {
    edits
        .iter()
        .map(|edit| {
            if edit.replacement_len_bytes() == 0 {
                Vec::new().into_boxed_slice()
            } else {
                let visual_kind = match kind {
                    InlineProjectionPatchKind::Add(_)
                    | InlineProjectionPatchKind::CreateLink
                    | InlineProjectionPatchKind::UpdateLinkDestination => {
                        ReplacementVisualKind::Hidden
                    }
                    InlineProjectionPatchKind::Remove(_)
                    | InlineProjectionPatchKind::RemoveLink
                    | InlineProjectionPatchKind::ActivatePending(_)
                    | InlineProjectionPatchKind::ExtendPending(_) => {
                        ReplacementVisualKind::Identity
                    }
                };
                vec![ReplacementVisualPart {
                    start: 0,
                    end: edit.replacement_len_bytes(),
                    kind: visual_kind,
                }]
                .into_boxed_slice()
            }
        })
        .collect::<Vec<_>>()
        .into_boxed_slice()
}

#[derive(Clone, Copy)]
struct PlanPatch {
    block: Option<RenderNodeId>,
    affected_source: SourceSpan,
    kind: InlineProjectionPatchKind,
    operation: &'static str,
    inline_code_content: Option<InlineCodeContentPatch>,
}

fn build_plan(
    snapshot: &DocumentSnapshot,
    selection_before: Selection,
    selection_after: Selection,
    edits: Vec<TextEdit>,
    patch: PlanPatch,
) -> Result<FormattingPlan, PlanFailure> {
    let transaction = EditTransaction::try_new(
        edits.clone(),
        selection_before,
        selection_after,
        EditKind::Format,
        snapshot.revision(),
    )
    .map_err(|_| {
        PlanFailure::invalid(
            patch.operation,
            "formatting edits overlap or have ambiguous order",
            Some(patch.affected_source),
        )
    })?;
    let optimistic_patch = InlineProjectionPatch {
        data: Box::new(InlineProjectionPatchData {
            top_level_block: patch.block,
            affected_source: patch.affected_source,
            edits: transaction.edits().to_vec().into_boxed_slice(),
            replacement_parts: standard_replacement_parts(transaction.edits(), patch.kind),
            kind: patch.kind,
            inline_code_content: patch.inline_code_content,
        }),
    };
    Ok(FormattingPlan {
        transaction,
        selection_after,
        optimistic_patch,
        pending_after: None,
    })
}

fn transformed_selection(
    snapshot: &DocumentSnapshot,
    selection: Selection,
    edits: &[TextEdit],
    operation: &'static str,
    affected: SourceSpan,
) -> Result<Selection, PlanFailure> {
    let provisional = EditTransaction::try_new(
        edits.to_vec(),
        selection,
        selection,
        EditKind::Format,
        snapshot.revision(),
    )
    .map_err(|_| {
        PlanFailure::invalid(
            operation,
            "formatting edits overlap or have ambiguous order",
            Some(affected),
        )
    })?;
    provisional.transform_selection(selection).map_err(|_| {
        PlanFailure::invalid(
            operation,
            "formatted selection coordinate overflow",
            Some(affected),
        )
    })
}

fn wrapped_selection(selection: Selection, opening_len: usize) -> Option<Selection> {
    let selected = selection.ordered_span();
    let start = selected.start().get().checked_add(opening_len)?;
    let end = selected.end().get().checked_add(opening_len)?;
    let (start_bias, end_bias) = if selection.is_reversed() {
        (selection.head.bias, selection.anchor.bias)
    } else {
        (selection.anchor.bias, selection.head.bias)
    };
    let ordered = (
        TextAnchor::new(Utf8Offset::new(start), start_bias),
        TextAnchor::new(Utf8Offset::new(end), end_bias),
    );
    Some(if selection.is_reversed() {
        Selection::new(ordered.1, ordered.0)
    } else {
        Selection::new(ordered.0, ordered.1)
    })
}

fn containing_editable_block(
    parsed: &ParsedDocument,
    selected: SourceSpan,
) -> Option<&ParsedBlock> {
    let mut matches = parsed.block_tree.blocks.iter().filter(|block| {
        block.editability == Editability::LosslessEditable
            && matches!(
                block.kind,
                ParsedBlockKind::Paragraph | ParsedBlockKind::Heading { .. }
            )
            && block
                .content_span
                .map_or(block.span, core::convert::identity)
                .contains_inclusive_end(selected.start())
            && block
                .content_span
                .map_or(block.span, core::convert::identity)
                .contains_inclusive_end(selected.end())
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn exact_containing_format<'a>(
    parsed: &ParsedDocument,
    block: &'a ParsedBlock,
    selected: SourceSpan,
    kind: ToggleKind,
) -> Result<Option<(&'a ParsedInline, MarkerSpan, MarkerSpan)>, PlanFailure> {
    let mut candidates = Vec::new();
    for inline in block
        .inlines
        .iter()
        .flat_map(ParsedInline::iter_depth_first)
        .filter(|inline| inline.kind == kind.parsed_kind())
    {
        let overlap = spans_overlap(inline.span, selected);
        if !overlap && !contains_span_inclusive(inline.span, selected) {
            continue;
        }
        let (open_kind, close_kind) = kind.markers();
        let open = exact_marker(parsed, inline, open_kind, kind.operation())?;
        let close = exact_marker(parsed, inline, close_kind, kind.operation())?;
        if open.span.end() > close.span.start() {
            return Err(PlanFailure::requires(
                kind.operation(),
                "inline marker pair is reversed",
                inline.span,
            ));
        }
        let content = SourceSpan::try_new(open.span.end(), close.span.start()).map_err(|_| {
            PlanFailure::invalid(
                kind.operation(),
                "inline marker content span is invalid",
                Some(inline.span),
            )
        })?;
        if contains_span_inclusive(content, selected) {
            candidates.push((inline, open, close));
        } else if overlap {
            return Err(PlanFailure::requires(
                kind.operation(),
                "selection partially overlaps an existing matching format",
                selected,
            ));
        }
    }
    candidates.sort_by_key(|(inline, _, _)| inline.span.len_bytes());
    let Some(first) = candidates.first().copied() else {
        return Ok(None);
    };
    if candidates
        .get(1)
        .is_some_and(|(inline, _, _)| inline.span.len_bytes() == first.0.span.len_bytes())
    {
        Err(PlanFailure::ambiguous(kind.operation(), selected))
    } else {
        Ok(Some(first))
    }
}

fn exact_marker(
    parsed: &ParsedDocument,
    inline: &ParsedInline,
    kind: MarkerKind,
    operation: &'static str,
) -> Result<MarkerSpan, PlanFailure> {
    let mut matches = parsed
        .marker_map
        .markers_for_owner(inline.id)
        .filter(|marker| marker.kind == kind);
    let first = matches.next().copied();
    if matches.next().is_some() {
        Err(PlanFailure::ambiguous(operation, inline.span))
    } else {
        first.ok_or_else(|| {
            PlanFailure::requires(
                operation,
                "parser did not provide an exact inline marker pair",
                inline.span,
            )
        })
    }
}

fn selection_intersects_unsafe_inline(
    block: &ParsedBlock,
    selected: SourceSpan,
    kind: ToggleKind,
) -> bool {
    block
        .inlines
        .iter()
        .flat_map(ParsedInline::iter_depth_first)
        .any(|inline| {
            spans_overlap(inline.span, selected)
                && (inline.editability != Editability::LosslessEditable
                    || matches!(
                        inline.kind,
                        ParsedInlineKind::Raw
                            | ParsedInlineKind::Image
                            | ParsedInlineKind::SoftBreak
                            | ParsedInlineKind::HardBreak
                    ))
                || (spans_overlap(inline.span, selected)
                    && inline.kind == ParsedInlineKind::InlineCode
                    && kind != ToggleKind::InlineCode)
        })
}

fn selection_source_identity_proof(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selected: SourceSpan,
) -> Result<(bool, usize), PlanFailure> {
    let Some(render_inlines) = render_inlines_for_block(parsed, block) else {
        return Ok((false, 0));
    };
    let mut compared_bytes = 0usize;
    let safe = inline_pairs_all(
        &block.inlines,
        render_inlines,
        0,
        &mut |inline, render_inline| {
            if !spans_overlap(inline.span, selected) {
                return Ok(true);
            }
            if inline.editability != Editability::LosslessEditable {
                return Ok(false);
            }
            if inline.kind != ParsedInlineKind::Text {
                return Ok(true);
            }
            let RenderInlineKind::Text(semantic) = &render_inline.kind else {
                return Ok(false);
            };
            if inline.span.len_bytes() != semantic.len() {
                return Ok(false);
            }
            let overlap = SourceSpan::try_new(
                inline.span.start().max(selected.start()),
                inline.span.end().min(selected.end()),
            )
            .map_err(|_| {
                PlanFailure::invalid(
                    "verify source-identical inline text",
                    "source identity overlap is invalid",
                    Some(inline.span),
                )
            })?;
            let local_start = overlap
                .start()
                .get()
                .checked_sub(inline.span.start().get())
                .ok_or_else(|| {
                    PlanFailure::invalid(
                        "verify source-identical inline text",
                        "source identity coordinate underflow",
                        Some(overlap),
                    )
                })?;
            let local_end = overlap
                .end()
                .get()
                .checked_sub(inline.span.start().get())
                .ok_or_else(|| {
                    PlanFailure::invalid(
                        "verify source-identical inline text",
                        "source identity coordinate underflow",
                        Some(overlap),
                    )
                })?;
            let Some(semantic_fragment) = semantic.get(local_start..local_end) else {
                return Ok(false);
            };
            let (matches, compared) = source_span_equals_bytes(
                snapshot,
                overlap,
                semantic_fragment.as_bytes(),
                "verify source-identical inline text",
            )?;
            compared_bytes = compared_bytes.checked_add(compared).ok_or_else(|| {
                PlanFailure::invalid(
                    "verify source-identical inline text",
                    "source identity byte counter overflow",
                    Some(overlap),
                )
            })?;
            Ok(matches)
        },
    )?;
    Ok((safe, compared_bytes))
}

fn source_span_equals_bytes(
    snapshot: &DocumentSnapshot,
    span: SourceSpan,
    expected: &[u8],
    operation: &'static str,
) -> Result<(bool, usize), PlanFailure> {
    if span.len_bytes() != expected.len() {
        return Ok((false, 0));
    }
    let mut cursor = span.start().get();
    let mut compared = 0usize;
    while cursor < span.end().get() {
        let (chunk, chunk_start) = snapshot
            .chunk_at_utf8(Utf8Offset::new(cursor))
            .map_err(|_| PlanFailure::invalid(operation, "cannot compare source bytes", None))?;
        let local_start = cursor.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source comparison coordinate underflow", None)
        })?;
        let chunk_end = chunk_start.get().checked_add(chunk.len()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source comparison coordinate overflow", None)
        })?;
        let source_end = chunk_end.min(span.end().get());
        let local_end = source_end.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source comparison coordinate underflow", None)
        })?;
        let fragment = chunk.get(local_start..local_end).ok_or_else(|| {
            PlanFailure::invalid(operation, "source comparison boundary is invalid", None)
        })?;
        let expected_end = compared.checked_add(fragment.len()).ok_or_else(|| {
            PlanFailure::invalid(operation, "source comparison length overflow", None)
        })?;
        let Some(expected_fragment) = expected.get(compared..expected_end) else {
            return Ok((false, compared));
        };
        if fragment.as_bytes() != expected_fragment {
            return Ok((false, expected_end));
        }
        if fragment.is_empty() {
            return Err(PlanFailure::invalid(
                operation,
                "source comparison made no progress",
                None,
            ));
        }
        cursor = source_end;
        compared = expected_end;
    }
    Ok((compared == expected.len(), compared))
}

#[cfg(test)]
pub(crate) fn selection_source_identity_compared_bytes_for_test(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    selected: SourceSpan,
) -> Option<usize> {
    let block = containing_editable_block(parsed, selected)?;
    selection_source_identity_proof(snapshot, parsed, block, selected)
        .ok()
        .and_then(|(safe, compared)| safe.then_some(compared))
}

#[cfg(test)]
pub(crate) fn formatting_proof_visit_counts_for_test(
    parsed: &ParsedDocument,
    selected: SourceSpan,
) -> Option<(usize, usize, usize)> {
    let block = containing_editable_block(parsed, selected)?;
    let rendered = render_inlines_for_block(parsed, block)?;
    let mut pair_visits = 0usize;
    let complete = inline_pairs_all(&block.inlines, rendered, 0, &mut |_,
                                                                       _|
     -> Result<bool, ()> {
        pair_visits = pair_visits.saturating_add(1);
        Ok(true)
    })
    .ok()?;
    if !complete {
        return None;
    }
    let mut topology_inline_visits = 0usize;
    let mut marker_visits = 0usize;
    if !inline_marker_topology_is_local_counted(
        parsed,
        block,
        selected,
        &mut topology_inline_visits,
        &mut marker_visits,
    ) {
        return None;
    }
    Some((pair_visits, topology_inline_visits, marker_visits))
}

const MAX_INLINE_PAIR_DEPTH: usize = 128;

fn render_inlines_for_block<'a>(
    parsed: &'a ParsedDocument,
    block: &ParsedBlock,
) -> Option<&'a [RenderInline]> {
    parsed
        .render_document
        .blocks
        .iter()
        .find(|render_block| render_block.id == block.id)
        .and_then(|render_block| match &render_block.kind {
            RenderBlockKind::Paragraph(paragraph) => Some(paragraph.inlines.as_slice()),
            RenderBlockKind::Heading(heading) => Some(heading.inlines.as_slice()),
            _ => None,
        })
}

/// Walks source-aware and renderer-neutral inline trees in lockstep.
///
/// The parser assigns the same IDs and child topology to both views. Formatting
/// proofs fail closed on any mismatch and cap recursive nesting, while sibling-
/// rich blocks remain one allocation-free O(N) traversal.
fn inline_pairs_all<E>(
    parsed: &[ParsedInline],
    rendered: &[RenderInline],
    depth: usize,
    visitor: &mut impl FnMut(&ParsedInline, &RenderInline) -> Result<bool, E>,
) -> Result<bool, E> {
    if depth > MAX_INLINE_PAIR_DEPTH || parsed.len() != rendered.len() {
        return Ok(false);
    }
    for (source, semantic) in parsed.iter().zip(rendered) {
        if source.id != semantic.id || !inline_kinds_match(source.kind, &semantic.kind) {
            return Ok(false);
        }
        if !visitor(source, semantic)? {
            return Ok(false);
        }
        let semantic_children = render_inline_children(&semantic.kind);
        if !inline_pairs_all(
            &source.children,
            semantic_children,
            depth.saturating_add(1),
            visitor,
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

const fn inline_kinds_match(parsed: ParsedInlineKind, rendered: &RenderInlineKind) -> bool {
    matches!(
        (parsed, rendered),
        (ParsedInlineKind::Text, RenderInlineKind::Text(_))
            | (ParsedInlineKind::Emphasis, RenderInlineKind::Emphasis(_))
            | (ParsedInlineKind::Strong, RenderInlineKind::Strong(_))
            | (
                ParsedInlineKind::Strikethrough,
                RenderInlineKind::Strikethrough(_)
            )
            | (
                ParsedInlineKind::InlineCode,
                RenderInlineKind::InlineCode(_)
            )
            | (ParsedInlineKind::Link, RenderInlineKind::Link(_))
            | (ParsedInlineKind::Image, RenderInlineKind::Image(_))
            | (ParsedInlineKind::SoftBreak, RenderInlineKind::SoftBreak)
            | (ParsedInlineKind::HardBreak, RenderInlineKind::HardBreak)
            | (ParsedInlineKind::Raw, RenderInlineKind::Raw(_))
    )
}

fn render_inline_children(kind: &RenderInlineKind) -> &[RenderInline] {
    match kind {
        RenderInlineKind::Emphasis(children)
        | RenderInlineKind::Strong(children)
        | RenderInlineKind::Strikethrough(children) => children,
        RenderInlineKind::Link(link) => &link.children,
        RenderInlineKind::Image(image) => &image.alt,
        RenderInlineKind::Text(_)
        | RenderInlineKind::InlineCode(_)
        | RenderInlineKind::SoftBreak
        | RenderInlineKind::HardBreak
        | RenderInlineKind::Raw(_) => &[],
    }
}

fn selection_intersects_link_or_unsafe(block: &ParsedBlock, selected: SourceSpan) -> bool {
    block
        .inlines
        .iter()
        .flat_map(ParsedInline::iter_depth_first)
        .any(|inline| {
            spans_overlap(inline.span, selected)
                && matches!(
                    inline.kind,
                    ParsedInlineKind::Link
                        | ParsedInlineKind::Image
                        | ParsedInlineKind::Raw
                        | ParsedInlineKind::InlineCode
                        | ParsedInlineKind::SoftBreak
                        | ParsedInlineKind::HardBreak
                )
        })
}

fn wrapper_removal_inline_is_stable(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    node: &ParsedInline,
    content: SourceSpan,
    complete: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    if node.children.iter().any(|child| {
        child.iter_depth_first().any(|descendant| {
            matches!(
                descendant.kind,
                ParsedInlineKind::Raw
                    | ParsedInlineKind::Image
                    | ParsedInlineKind::SoftBreak
                    | ParsedInlineKind::HardBreak
                    | ParsedInlineKind::InlineCode
            )
        })
    }) {
        return Ok(false);
    }
    if block_has_unstable_literal_source(snapshot, parsed, block)? {
        return Ok(false);
    }
    if !selection_source_identity_proof(snapshot, parsed, block, content)?.0 {
        return Ok(false);
    }
    wrapper_boundaries_are_stable(snapshot, parsed, complete, operation)
}

fn block_has_unstable_literal_source(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
) -> Result<bool, PlanFailure> {
    let Some(render_inlines) = render_inlines_for_block(parsed, block) else {
        return Ok(true);
    };
    let stable = inline_pairs_all(
        &block.inlines,
        render_inlines,
        0,
        &mut |inline, render_inline| match inline.kind {
            ParsedInlineKind::Raw => Ok(false),
            ParsedInlineKind::Text => {
                let RenderInlineKind::Text(semantic) = &render_inline.kind else {
                    return Ok(false);
                };
                if semantic
                    .bytes()
                    .any(markdown_literal_byte_is_removal_sensitive)
                {
                    return Ok(false);
                }
                let (identical, _) = source_span_equals_bytes(
                    snapshot,
                    inline.span,
                    semantic.as_bytes(),
                    "verify removable inline source",
                )?;
                Ok(identical)
            }
            ParsedInlineKind::Emphasis
            | ParsedInlineKind::Strong
            | ParsedInlineKind::Strikethrough
            | ParsedInlineKind::InlineCode
            | ParsedInlineKind::Link
            | ParsedInlineKind::Image
            | ParsedInlineKind::SoftBreak
            | ParsedInlineKind::HardBreak => Ok(true),
        },
    )?;
    Ok(!stable)
}

fn wrapper_add_context_is_stable(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selected: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    if !wrapper_boundaries_are_stable(snapshot, parsed, selected, operation)? {
        return Ok(false);
    }
    if !inline_marker_topology_is_local(parsed, block, selected) {
        return Ok(false);
    }
    let Some(render_inlines) = render_inlines_for_block(parsed, block) else {
        return Ok(false);
    };
    let mut enclosing_wrapper_count = 0usize;
    inline_pairs_all(
        &block.inlines,
        render_inlines,
        0,
        &mut |inline, render_inline| {
            if inline.span != selected
                && contains_span_inclusive(inline.span, selected)
                && matches!(
                    inline.kind,
                    ParsedInlineKind::Emphasis
                        | ParsedInlineKind::Strong
                        | ParsedInlineKind::Strikethrough
                        | ParsedInlineKind::Link
                )
            {
                enclosing_wrapper_count = enclosing_wrapper_count.saturating_add(1);
                if enclosing_wrapper_count > 1 {
                    return Ok(false);
                }
            }
            if inline.kind == ParsedInlineKind::Raw {
                return Ok(false);
            }
            if inline.kind == ParsedInlineKind::Text {
                let RenderInlineKind::Text(semantic) = &render_inline.kind else {
                    return Ok(false);
                };
                if inline.span.len_bytes() != semantic.len() {
                    return Ok(false);
                }
                let excluded_start = selected
                    .start()
                    .max(inline.span.start())
                    .min(inline.span.end())
                    .get()
                    .checked_sub(inline.span.start().get())
                    .ok_or_else(|| {
                        PlanFailure::invalid(operation, "inline context coordinate underflow", None)
                    })?;
                let excluded_end = selected
                    .end()
                    .max(inline.span.start())
                    .min(inline.span.end())
                    .get()
                    .checked_sub(inline.span.start().get())
                    .ok_or_else(|| {
                        PlanFailure::invalid(operation, "inline context coordinate underflow", None)
                    })?;
                let Some(prefix) = semantic.as_bytes().get(..excluded_start) else {
                    return Ok(false);
                };
                let Some(suffix) = semantic.as_bytes().get(excluded_end..) else {
                    return Ok(false);
                };
                let prefix_span = SourceSpan::try_new(
                    inline.span.start(),
                    Utf8Offset::new(inline.span.start().get().saturating_add(excluded_start)),
                )
                .map_err(|_| {
                    PlanFailure::invalid(operation, "inline prefix span is invalid", None)
                })?;
                let suffix_span = SourceSpan::try_new(
                    Utf8Offset::new(inline.span.start().get().saturating_add(excluded_end)),
                    inline.span.end(),
                )
                .map_err(|_| {
                    PlanFailure::invalid(operation, "inline suffix span is invalid", None)
                })?;
                let (prefix_matches, _) =
                    source_span_equals_bytes(snapshot, prefix_span, prefix, operation)?;
                let (suffix_matches, _) =
                    source_span_equals_bytes(snapshot, suffix_span, suffix, operation)?;
                if !prefix_matches || !suffix_matches {
                    return Ok(false);
                }
                if prefix
                    .iter()
                    .chain(suffix)
                    .copied()
                    .any(markdown_literal_byte_is_sensitive)
                    || gfm_autolink_context_is_sensitive(prefix)
                    || gfm_autolink_context_is_sensitive(suffix)
                {
                    return Ok(false);
                }
            }
            if contains_span_inclusive(inline.span, selected)
                && inline.span != selected
                && !ancestor_delimiters_survive_wrapper(
                    snapshot, parsed, inline, selected, operation,
                )?
            {
                return Ok(false);
            }
            Ok(true)
        },
    )
}

/// Proves that every inline-syntax marker in the owning block belongs to the
/// exact semantic ancestor chain around `selected`.
///
/// CommonMark delimiter runs can reassociate across siblings even when the
/// immediately adjacent characters look safe. A bounded optimistic patch does
/// not run the delimiter algorithm, so it may only preserve marker owners that
/// already enclose the edited selection. Any sibling marker makes the planner
/// fail closed into Split mode instead of guessing at the post-edit tree.
fn inline_marker_topology_is_local(
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selected: SourceSpan,
) -> bool {
    let mut inline_visits = 0usize;
    let mut marker_visits = 0usize;
    inline_marker_topology_is_local_counted(
        parsed,
        block,
        selected,
        &mut inline_visits,
        &mut marker_visits,
    )
}

fn inline_marker_topology_is_local_counted(
    parsed: &ParsedDocument,
    block: &ParsedBlock,
    selected: SourceSpan,
    inline_visits: &mut usize,
    marker_visits: &mut usize,
) -> bool {
    const MAX_PROVEN_ANCESTORS: usize = 16;
    let mut ancestors = [None; MAX_PROVEN_ANCESTORS];
    let mut ancestor_count = 0usize;
    if !collect_inline_marker_ancestors(
        &block.inlines,
        selected,
        0,
        &mut ancestors,
        &mut ancestor_count,
        inline_visits,
    ) {
        return false;
    }
    if ancestor_count == 0 {
        return true;
    }
    parsed
        .marker_map
        .all()
        .iter()
        .filter(|marker| contains_span_inclusive(block.span, marker.span))
        .filter(|marker| marker_is_inline_syntax(marker.kind))
        .all(|marker| {
            *marker_visits = marker_visits.saturating_add(1);
            ancestors[..ancestor_count].contains(&Some(marker.owner))
        })
}

fn collect_inline_marker_ancestors(
    inlines: &[ParsedInline],
    selected: SourceSpan,
    depth: usize,
    ancestors: &mut [Option<RenderNodeId>],
    ancestor_count: &mut usize,
    inline_visits: &mut usize,
) -> bool {
    if depth > MAX_INLINE_PAIR_DEPTH {
        return false;
    }
    for inline in inlines {
        *inline_visits = inline_visits.saturating_add(1);
        if inline_kind_owns_syntax_markers(inline.kind)
            && contains_span_inclusive(inline.span, selected)
        {
            let Some(slot) = ancestors.get_mut(*ancestor_count) else {
                return false;
            };
            *slot = Some(inline.id);
            *ancestor_count = ancestor_count.saturating_add(1);
        }
        if !collect_inline_marker_ancestors(
            &inline.children,
            selected,
            depth.saturating_add(1),
            ancestors,
            ancestor_count,
            inline_visits,
        ) {
            return false;
        }
    }
    true
}

const fn inline_kind_owns_syntax_markers(kind: ParsedInlineKind) -> bool {
    matches!(
        kind,
        ParsedInlineKind::Emphasis
            | ParsedInlineKind::Strong
            | ParsedInlineKind::Strikethrough
            | ParsedInlineKind::InlineCode
            | ParsedInlineKind::Link
            | ParsedInlineKind::Image
    )
}

const fn marker_is_inline_syntax(kind: MarkerKind) -> bool {
    matches!(
        kind,
        MarkerKind::EmphasisOpen
            | MarkerKind::EmphasisClose
            | MarkerKind::StrongOpen
            | MarkerKind::StrongClose
            | MarkerKind::StrikethroughOpen
            | MarkerKind::StrikethroughClose
            | MarkerKind::InlineCodeOpen
            | MarkerKind::InlineCodeClose
            | MarkerKind::LinkLabelOpen
            | MarkerKind::LinkLabelClose
            | MarkerKind::LinkDestinationOpen
            | MarkerKind::LinkDestinationClose
            | MarkerKind::ImageBang
    )
}

fn markdown_literal_byte_is_sensitive(byte: u8) -> bool {
    matches!(
        byte,
        b'\\' | b'`' | b'*' | b'_' | b'~' | b'[' | b']' | b'<' | b'>' | b'!' | b'&'
    )
}

fn gfm_autolink_context_is_sensitive(source: &[u8]) -> bool {
    source.contains(&b'@')
        || source.windows(3).any(|window| window == b"://")
        || source.windows(4).any(|window| {
            window[0].eq_ignore_ascii_case(&b'w')
                && window[1].eq_ignore_ascii_case(&b'w')
                && window[2].eq_ignore_ascii_case(&b'w')
                && window[3] == b'.'
        })
}

fn markdown_literal_byte_is_removal_sensitive(byte: u8) -> bool {
    markdown_literal_byte_is_sensitive(byte) || matches!(byte, b'@' | b'.' | b':' | b'/')
}

fn ancestor_delimiters_survive_wrapper(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    inline: &ParsedInline,
    selected: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    let marker_kinds = match inline.kind {
        ParsedInlineKind::Emphasis => Some((MarkerKind::EmphasisOpen, MarkerKind::EmphasisClose)),
        ParsedInlineKind::Strong => Some((MarkerKind::StrongOpen, MarkerKind::StrongClose)),
        ParsedInlineKind::Strikethrough => Some((
            MarkerKind::StrikethroughOpen,
            MarkerKind::StrikethroughClose,
        )),
        ParsedInlineKind::Link => Some((MarkerKind::LinkLabelOpen, MarkerKind::LinkLabelClose)),
        ParsedInlineKind::InlineCode => return Ok(false),
        ParsedInlineKind::Text
        | ParsedInlineKind::Image
        | ParsedInlineKind::SoftBreak
        | ParsedInlineKind::HardBreak
        | ParsedInlineKind::Raw => None,
    };
    let Some((open_kind, close_kind)) = marker_kinds else {
        return Ok(true);
    };
    let open = exact_marker(parsed, inline, open_kind, operation)?;
    let close = exact_marker(parsed, inline, close_kind, operation)?;
    if open.span.end() == selected.start()
        && !left_flanking(char_before(snapshot, inline.span.start(), operation)?, '*')
    {
        return Ok(false);
    }
    if close.span.start() == selected.end()
        && !right_flanking('*', char_at(snapshot, inline.span.end(), operation)?)
    {
        return Ok(false);
    }
    Ok(true)
}

fn wrapper_boundaries_are_stable(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    span: SourceSpan,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    let before = char_before(snapshot, span.start(), operation)?;
    if before.is_some_and(markdown_neighbor_is_sensitive)
        && !has_enclosing_marker_at(parsed, span, true)
    {
        return Ok(false);
    }
    let after = char_at(snapshot, span.end(), operation)?;
    if after.is_some_and(markdown_neighbor_is_sensitive)
        && !has_enclosing_marker_at(parsed, span, false)
    {
        return Ok(false);
    }
    Ok(true)
}

fn markdown_neighbor_is_sensitive(character: char) -> bool {
    !character.is_alphanumeric() && !character.is_whitespace()
}

fn has_enclosing_marker_at(parsed: &ParsedDocument, inner: SourceSpan, before: bool) -> bool {
    let position = if before { inner.start() } else { inner.end() };
    let marker_position = if before {
        let Some(value) = position.get().checked_sub(1) else {
            return false;
        };
        Utf8Offset::new(value)
    } else {
        position
    };
    parsed.marker_map.markers_at(marker_position).any(|marker| {
        let touches_boundary = if before {
            marker.span.end() == position
        } else {
            marker.span.start() == position
        };
        let encloses = matches!(
            (before, marker.kind),
            (
                true,
                MarkerKind::EmphasisOpen
                    | MarkerKind::StrongOpen
                    | MarkerKind::StrikethroughOpen
                    | MarkerKind::LinkLabelOpen,
            ) | (
                false,
                MarkerKind::EmphasisClose
                    | MarkerKind::StrongClose
                    | MarkerKind::StrikethroughClose
                    | MarkerKind::LinkLabelClose,
            )
        );
        let owner_contains_inner = parsed
            .block_tree
            .blocks
            .iter()
            .flat_map(|block| block.inlines.iter())
            .flat_map(ParsedInline::iter_depth_first)
            .find(|inline| inline.id == marker.owner)
            .is_some_and(|inline| {
                inline.span != inner && contains_span_inclusive(inline.span, inner)
            });
        touches_boundary && encloses && owner_contains_inner
    })
}

fn delimiter_is_safe(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    selected: SourceSpan,
    kind: ToggleKind,
) -> Result<bool, PlanFailure> {
    let forbidden = b"\\`*_~[]<>".as_slice();
    if source_span_contains_any(snapshot, selected, forbidden, kind.operation())? {
        return Ok(false);
    }
    let first = char_at(snapshot, selected.start(), kind.operation())?.ok_or_else(|| {
        PlanFailure::invalid(
            kind.operation(),
            "formatting selection is empty",
            Some(selected),
        )
    })?;
    let last = char_before(snapshot, selected.end(), kind.operation())?.ok_or_else(|| {
        PlanFailure::invalid(
            kind.operation(),
            "formatting selection is empty",
            Some(selected),
        )
    })?;
    let before = char_before(snapshot, selected.start(), kind.operation())?;
    let after = char_at(snapshot, selected.end(), kind.operation())?;
    if !left_flanking(before, first)
        || !right_flanking(last, after)
        || is_escaped_position(snapshot, selected.start(), kind.operation())?
        || is_escaped_position(snapshot, selected.end(), kind.operation())?
    {
        return Ok(false);
    }
    let delimiter = match kind {
        ToggleKind::Bold | ToggleKind::Italic => '*',
        ToggleKind::Strikethrough => '~',
        ToggleKind::InlineCode => '`',
    };
    if before == Some(delimiter) {
        let run = contiguous_delimiter_run_before(
            snapshot,
            selected.start(),
            delimiter,
            kind.operation(),
        )?;
        let safe = match kind {
            ToggleKind::Italic => {
                run == 2
                    && adjacent_parser_marker(
                        parsed,
                        selected.start(),
                        true,
                        delimiter,
                        ParsedInlineKind::Emphasis,
                    )
            }
            ToggleKind::Bold => {
                run == 1
                    && adjacent_parser_marker(
                        parsed,
                        selected.start(),
                        true,
                        delimiter,
                        ParsedInlineKind::Strong,
                    )
            }
            ToggleKind::Strikethrough | ToggleKind::InlineCode => false,
        };
        if !safe {
            return Ok(false);
        }
    }
    if after == Some(delimiter) {
        let run =
            contiguous_delimiter_run_after(snapshot, selected.end(), delimiter, kind.operation())?;
        let safe = match kind {
            ToggleKind::Italic => {
                run == 2
                    && adjacent_parser_marker(
                        parsed,
                        selected.end(),
                        false,
                        delimiter,
                        ParsedInlineKind::Emphasis,
                    )
            }
            ToggleKind::Bold => {
                run == 1
                    && adjacent_parser_marker(
                        parsed,
                        selected.end(),
                        false,
                        delimiter,
                        ParsedInlineKind::Strong,
                    )
            }
            ToggleKind::Strikethrough | ToggleKind::InlineCode => false,
        };
        if !safe {
            return Ok(false);
        }
    }
    Ok(true)
}

fn contiguous_delimiter_run_before(
    snapshot: &DocumentSnapshot,
    mut position: Utf8Offset,
    delimiter: char,
    operation: &'static str,
) -> Result<usize, PlanFailure> {
    let mut length = 0usize;
    while char_before(snapshot, position, operation)? == Some(delimiter) {
        length = length.checked_add(1).ok_or_else(|| {
            PlanFailure::invalid(operation, "delimiter run length overflow", None)
        })?;
        let previous = position
            .get()
            .checked_sub(delimiter.len_utf8())
            .ok_or_else(|| {
                PlanFailure::invalid(operation, "delimiter coordinate underflow", None)
            })?;
        position = Utf8Offset::new(previous);
        if length > 2 {
            break;
        }
    }
    Ok(length)
}

fn contiguous_delimiter_run_after(
    snapshot: &DocumentSnapshot,
    mut position: Utf8Offset,
    delimiter: char,
    operation: &'static str,
) -> Result<usize, PlanFailure> {
    let mut length = 0usize;
    while char_at(snapshot, position, operation)? == Some(delimiter) {
        length = length.checked_add(1).ok_or_else(|| {
            PlanFailure::invalid(operation, "delimiter run length overflow", None)
        })?;
        let next = position
            .get()
            .checked_add(delimiter.len_utf8())
            .ok_or_else(|| {
                PlanFailure::invalid(operation, "delimiter coordinate overflow", None)
            })?;
        position = Utf8Offset::new(next);
        if length > 2 {
            break;
        }
    }
    Ok(length)
}

fn source_span_contains_any(
    snapshot: &DocumentSnapshot,
    span: SourceSpan,
    needles: &[u8],
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    let mut cursor = span.start().get();
    while cursor < span.end().get() {
        let (chunk, chunk_start) = snapshot
            .chunk_at_utf8(Utf8Offset::new(cursor))
            .map_err(|_| PlanFailure::invalid(operation, "cannot scan selected source", None))?;
        let local_start = cursor.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "selected source coordinate underflow", None)
        })?;
        let chunk_end = chunk_start.get().checked_add(chunk.len()).ok_or_else(|| {
            PlanFailure::invalid(operation, "selected source coordinate overflow", None)
        })?;
        let source_end = chunk_end.min(span.end().get());
        let local_end = source_end.checked_sub(chunk_start.get()).ok_or_else(|| {
            PlanFailure::invalid(operation, "selected source coordinate underflow", None)
        })?;
        let fragment = chunk.get(local_start..local_end).ok_or_else(|| {
            PlanFailure::invalid(operation, "selected source chunk boundary is invalid", None)
        })?;
        if fragment.bytes().any(|byte| needles.contains(&byte)) {
            return Ok(true);
        }
        if fragment.is_empty() {
            return Err(PlanFailure::invalid(
                operation,
                "selected source scan made no progress",
                None,
            ));
        }
        cursor = source_end;
    }
    Ok(false)
}

fn adjacent_parser_marker(
    parsed: &ParsedDocument,
    position: Utf8Offset,
    before: bool,
    delimiter: char,
    target: ParsedInlineKind,
) -> bool {
    let marker_position = if before {
        let Some(value) = position.get().checked_sub(1) else {
            return false;
        };
        Utf8Offset::new(value)
    } else {
        position
    };
    parsed.marker_map.markers_at(marker_position).any(|marker| {
        let expected_edge = if before {
            marker.span.end() == position
        } else {
            marker.span.start() == position
        };
        let compatible_kind = match (before, marker.kind) {
            (true, MarkerKind::EmphasisOpen | MarkerKind::StrongOpen)
            | (false, MarkerKind::EmphasisClose | MarkerKind::StrongClose) => true,
            (true, MarkerKind::StrikethroughOpen) | (false, MarkerKind::StrikethroughClose) => {
                delimiter == '~'
            }
            _ => false,
        };
        let same_target = match target {
            ParsedInlineKind::Emphasis => matches!(
                marker.kind,
                MarkerKind::EmphasisOpen | MarkerKind::EmphasisClose
            ),
            ParsedInlineKind::Strong => matches!(
                marker.kind,
                MarkerKind::StrongOpen | MarkerKind::StrongClose
            ),
            ParsedInlineKind::Strikethrough => matches!(
                marker.kind,
                MarkerKind::StrikethroughOpen | MarkerKind::StrikethroughClose
            ),
            _ => false,
        };
        expected_edge && compatible_kind && !same_target
    })
}

fn char_at(
    snapshot: &DocumentSnapshot,
    offset: Utf8Offset,
    operation: &'static str,
) -> Result<Option<char>, PlanFailure> {
    if offset.get() == snapshot.len_bytes() {
        return Ok(None);
    }
    let character = snapshot
        .utf8_to_char(offset)
        .map_err(|_| PlanFailure::invalid(operation, "invalid UTF-8 character boundary", None))?;
    let next = character
        .get()
        .checked_add(1)
        .ok_or_else(|| PlanFailure::invalid(operation, "character coordinate overflow", None))?;
    let end = snapshot
        .char_to_utf8(CharOffset::new(next))
        .map_err(|_| PlanFailure::invalid(operation, "invalid character coordinate", None))?;
    let value =
        snapshot
            .slice_to_string(SourceSpan::try_new(offset, end).map_err(|_| {
                PlanFailure::invalid(operation, "invalid character source span", None)
            })?)
            .map_err(|_| PlanFailure::invalid(operation, "cannot read character boundary", None))?;
    Ok(value.chars().next())
}

fn char_before(
    snapshot: &DocumentSnapshot,
    offset: Utf8Offset,
    operation: &'static str,
) -> Result<Option<char>, PlanFailure> {
    let character = snapshot
        .utf8_to_char(offset)
        .map_err(|_| PlanFailure::invalid(operation, "invalid UTF-8 character boundary", None))?;
    let Some(previous) = character.get().checked_sub(1) else {
        return Ok(None);
    };
    let start = snapshot
        .char_to_utf8(CharOffset::new(previous))
        .map_err(|_| PlanFailure::invalid(operation, "invalid character coordinate", None))?;
    char_at(snapshot, start, operation)
}

fn is_escaped_position(
    snapshot: &DocumentSnapshot,
    position: Utf8Offset,
    operation: &'static str,
) -> Result<bool, PlanFailure> {
    let mut cursor = position;
    let mut slashes = 0usize;
    while let Some(character) = char_before(snapshot, cursor, operation)? {
        if character != '\\' {
            break;
        }
        let char_offset = snapshot.utf8_to_char(cursor).map_err(|_| {
            PlanFailure::invalid(operation, "invalid escape source coordinate", None)
        })?;
        let Some(previous) = char_offset.get().checked_sub(1) else {
            break;
        };
        cursor = snapshot
            .char_to_utf8(CharOffset::new(previous))
            .map_err(|_| {
                PlanFailure::invalid(operation, "invalid escape character coordinate", None)
            })?;
        slashes = slashes
            .checked_add(1)
            .ok_or_else(|| PlanFailure::invalid(operation, "escape run length overflow", None))?;
    }
    Ok(slashes % 2 == 1)
}

fn left_flanking(before: Option<char>, after: char) -> bool {
    match delimiter_character_class(after) {
        DelimiterCharacterClass::Whitespace => false,
        DelimiterCharacterClass::Word => true,
        DelimiterCharacterClass::AsciiPunctuation | DelimiterCharacterClass::Unknown => before
            .is_none_or(|character| {
                matches!(
                    delimiter_character_class(character),
                    DelimiterCharacterClass::Whitespace | DelimiterCharacterClass::AsciiPunctuation
                )
            }),
    }
}

fn right_flanking(before: char, after: Option<char>) -> bool {
    match delimiter_character_class(before) {
        DelimiterCharacterClass::Whitespace => false,
        DelimiterCharacterClass::Word => true,
        DelimiterCharacterClass::AsciiPunctuation | DelimiterCharacterClass::Unknown => after
            .is_none_or(|character| {
                matches!(
                    delimiter_character_class(character),
                    DelimiterCharacterClass::Whitespace | DelimiterCharacterClass::AsciiPunctuation
                )
            }),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DelimiterCharacterClass {
    Whitespace,
    AsciiPunctuation,
    Word,
    Unknown,
}

fn delimiter_character_class(character: char) -> DelimiterCharacterClass {
    if character.is_whitespace() {
        DelimiterCharacterClass::Whitespace
    } else if character.is_ascii_punctuation() {
        DelimiterCharacterClass::AsciiPunctuation
    } else if character.is_alphanumeric() {
        DelimiterCharacterClass::Word
    } else {
        DelimiterCharacterClass::Unknown
    }
}

fn boundary_inside_marker(parsed: &ParsedDocument, boundary: Utf8Offset) -> bool {
    parsed.marker_map.all().iter().any(|marker| {
        marker.span.start().get() < boundary.get() && boundary.get() < marker.span.end().get()
    })
}

fn link_failure(
    operation: &'static str,
    selected: SourceSpan,
    error: LinkDescriptorError,
) -> PlanFailure {
    match error {
        LinkDescriptorError::AmbiguousMarkers => PlanFailure::ambiguous(operation, selected),
        LinkDescriptorError::RevisionMismatch | LinkDescriptorError::InvalidSelection(_) => {
            PlanFailure::invalid(operation, "invalid link selection geometry", Some(selected))
        }
        LinkDescriptorError::MissingMarkers | LinkDescriptorError::RequiresSplit => {
            PlanFailure::requires(
                operation,
                "link is not a complete simple inline link",
                selected,
            )
        }
    }
}

const fn operation_name(command: &FormattingCommand) -> &'static str {
    match command {
        FormattingCommand::ToggleBold => "toggle bold",
        FormattingCommand::ToggleItalic => "toggle italic",
        FormattingCommand::ToggleStrikethrough => "toggle strikethrough",
        FormattingCommand::ToggleInlineCode => "toggle inline code",
        FormattingCommand::CreateLink { .. } => "create link",
        FormattingCommand::RemoveLink => "remove link",
        FormattingCommand::UpdateLinkDestination { .. } => "update link destination",
        FormattingCommand::ApplyPending { .. } => "apply pending inline format",
    }
}

const fn contains_span_inclusive(container: SourceSpan, requested: SourceSpan) -> bool {
    container.start().get() <= requested.start().get()
        && requested.end().get() <= container.end().get()
}

const fn spans_overlap(left: SourceSpan, right: SourceSpan) -> bool {
    left.start().get() < right.end().get() && right.start().get() < left.end().get()
}

#[cfg(test)]
mod private_tests {
    use super::*;

    #[test]
    fn link_marker_failures_keep_ambiguous_and_split_classes_distinct() {
        let selected = match SourceSpan::try_new(Utf8Offset::new(1), Utf8Offset::new(4)) {
            Ok(span) => span,
            Err(error) => panic!("test span failed: {error}"),
        };
        assert!(matches!(
            link_failure(
                "remove link",
                selected,
                LinkDescriptorError::AmbiguousMarkers,
            )
            .into_decision(),
            FormattingDecision::AmbiguousMarkers(_)
        ));
        assert!(matches!(
            link_failure("remove link", selected, LinkDescriptorError::MissingMarkers,)
                .into_decision(),
            FormattingDecision::RequiresSplit(_)
        ));
    }
}
