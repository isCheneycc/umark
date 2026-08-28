//! Transaction bridge from projected visual coordinates to source edits.
//!
//! Every range is converted by [`crate::RichProjection`] and then validated
//! again by [`umark_document::DocumentBuffer`]. The bridge never clips an
//! atomic/hidden segment, UTF-8 scalar, or UTF-16 surrogate boundary.

use std::ops::Range;

use umark_document::{
    AnchorBias, CompositionUnmarkOutcome, DocumentBuffer, DocumentError, EditKind, EditTransaction,
    HistoryDirection, Selection, SourceSpan, TextEdit, TransactionError, TransactionOutcome,
    TransientEdit, Utf8Offset,
};

use crate::ime::{
    MarkedTextAction, RelativeSelectionError, classify_marked_text, relative_utf16_to_utf8,
};
use crate::projection::{ProjectionError, RichProjection};
use crate::visual_text_index::VisualIndexError;
use crate::visual_text_index::{VisualRange, VisualUtf16Offset};

/// Failure while converting or applying platform input.
#[derive(Debug)]
pub enum RichInputError {
    /// Visual/source mapping rejected the request.
    Projection(ProjectionError),
    /// The document rejected source geometry.
    Document(DocumentError),
    /// Unified history or composition rejected the mutation.
    Transaction(TransactionError),
    /// Marked-text relative selection was not exact.
    RelativeSelection(RelativeSelectionError),
    /// A virtual range was reversed or outside the indexed document.
    VisualIndex(VisualIndexError),
    /// Committed text was requested while no composition existed.
    NoActiveComposition,
    /// Replacement-relative byte arithmetic overflowed.
    CoordinateOverflow,
    /// Mapped source geometry crossed hidden, atomic, or read-only syntax.
    SourceSpanNotEditable {
        /// Rejected canonical source span.
        span: SourceSpan,
    },
    /// Ordinary input would change parser-proven inline delimiter flanking.
    ReplacementWouldInvalidateStructure {
        /// Rejected canonical source span.
        span: SourceSpan,
    },
    /// A core formatting plan disagreed with its own transaction metadata.
    FormattingPlanMismatch,
    /// A pure block plan contained no edits or escaped its owning block.
    BlockPlanMismatch,
    /// A parser-proven block planner declined an unsafe rich edit.
    BlockPlanRejected(crate::input_rules::BlockPlanIssue),
}

impl core::fmt::Display for RichInputError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Projection(error) => error.fmt(formatter),
            Self::Document(error) => error.fmt(formatter),
            Self::Transaction(error) => error.fmt(formatter),
            Self::RelativeSelection(error) => error.fmt(formatter),
            Self::VisualIndex(error) => error.fmt(formatter),
            Self::NoActiveComposition => formatter.write_str("no active input-method composition"),
            Self::CoordinateOverflow => {
                formatter.write_str("rich input source coordinate overflow")
            }
            Self::SourceSpanNotEditable { span } => {
                write!(formatter, "source span {span:?} is not identity-editable")
            }
            Self::ReplacementWouldInvalidateStructure { span } => write!(
                formatter,
                "replacement at source span {span:?} would invalidate inline Markdown structure"
            ),
            Self::FormattingPlanMismatch => {
                formatter.write_str("formatting plan selection metadata mismatch")
            }
            Self::BlockPlanMismatch => {
                formatter.write_str("block edit plan does not match its owning projection block")
            }
            Self::BlockPlanRejected(issue) => write!(
                formatter,
                "{} requires Split editing: {}",
                issue.operation, issue.reason
            ),
        }
    }
}

impl std::error::Error for RichInputError {}

impl From<ProjectionError> for RichInputError {
    fn from(error: ProjectionError) -> Self {
        Self::Projection(error)
    }
}

impl From<DocumentError> for RichInputError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<TransactionError> for RichInputError {
    fn from(error: TransactionError) -> Self {
        Self::Transaction(error)
    }
}

impl From<RelativeSelectionError> for RichInputError {
    fn from(error: RelativeSelectionError) -> Self {
        Self::RelativeSelection(error)
    }
}

impl From<VisualIndexError> for RichInputError {
    fn from(error: VisualIndexError) -> Self {
        Self::VisualIndex(error)
    }
}

/// Result of a platform input callback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RichInputOutcome {
    /// A committed or transient transaction changed (or validated) source.
    Transaction {
        /// Exact source span edited in the pre-operation coordinate space.
        edited_before: SourceSpan,
        /// Bounded evidence captured before mutation for optimistic safety.
        evidence: crate::reconciliation::OptimisticEditEvidence,
        /// Optional parser-proven inline patch associated with this exact
        /// transaction.
        inline_patch: Option<crate::formatting::InlineProjectionPatch>,
        /// Exact post-transaction pending state for `ApplyPending`.
        pending_after: Option<crate::pending_format::PendingInlineFormat>,
        /// Document-owned transaction result.
        outcome: Box<TransactionOutcome>,
    },
    /// Empty marked text arrived without an active composition.
    IgnoredNoActiveComposition,
    /// `unmark_text` had no active composition.
    UnmarkInactive,
    /// `unmark_text` was deliberately left unresolved.
    UnmarkAmbiguous,
    /// Undo/redo had no available history item.
    NoHistory,
    /// Undo/redo applied and produced a new canonical selection.
    History {
        /// New document revision.
        revision: umark_document::DocumentRevision,
        /// Exact selection stored in unified history.
        selection: Selection,
        /// Exact anchor migration produced by history replay.
        anchor_transform: umark_document::AnchorTransform,
    },
}

fn visual_range(range: Range<usize>) -> Result<VisualRange<VisualUtf16Offset>, RichInputError> {
    VisualRange::try_new(
        VisualUtf16Offset::new(range.start),
        VisualUtf16Offset::new(range.end),
    )
    .map_err(RichInputError::from)
}

/// Converts an optional platform visual range to an exact source selection.
pub(crate) fn resolve_visual_selection(
    document: &DocumentBuffer,
    projection: &RichProjection,
    range: Option<Range<usize>>,
    fallback: Selection,
) -> Result<Selection, RichInputError> {
    match range {
        Some(range) => Ok(projection.visual_utf16_range_to_source(
            document,
            visual_range(range)?,
            AnchorBias::Before,
            AnchorBias::After,
        )?),
        None => Ok(fallback),
    }
}

fn collapsed_after(range: SourceSpan, replacement: &str) -> Result<Selection, RichInputError> {
    let end = range
        .start()
        .get()
        .checked_add(replacement.len())
        .ok_or(RichInputError::CoordinateOverflow)?;
    Ok(Selection::collapsed_at(
        Utf8Offset::new(end),
        AnchorBias::After,
    ))
}

/// Applies one committed platform replacement through unified history.
pub(crate) fn replace_committed(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    current_selection: Selection,
    requested_visual_utf16: Option<Range<usize>>,
    replacement: &str,
    kind: EditKind,
) -> Result<RichInputOutcome, RichInputError> {
    let selection = resolve_visual_selection(
        document,
        projection,
        requested_visual_utf16,
        current_selection,
    )?;
    let range = selection.ordered_span();
    authorize_identity_span(document, projection, range)?;
    authorize_structure_safe_replacement(document, projection, range, replacement)?;
    let context_requires_reparse = crate::clipboard::replacement_context_requires_reparse(
        document,
        projection,
        range,
        replacement,
    );
    let removed = document.slice_to_string(range)?;
    let evidence = crate::reconciliation::OptimisticEditEvidence::committed(
        range,
        &removed,
        replacement,
        context_requires_reparse,
    );
    let after = collapsed_after(range, replacement)?;
    let transaction = EditTransaction::try_new(
        [TextEdit::new(range, replacement)],
        current_selection,
        after,
        kind,
        document.revision(),
    )?;
    Ok(RichInputOutcome::Transaction {
        edited_before: range,
        evidence,
        outcome: Box::new(document.apply_transaction(transaction)?),
        inline_patch: None,
        pending_after: None,
    })
}

/// Applies one exact source replacement inside the active focused block.
///
/// Unlike ordinary Rich input this deliberately permits Markdown markers.
/// The owning top-level span, revision, scalar boundaries, and grapheme edges
/// are still revalidated immediately before the unified transaction.
pub(crate) fn replace_focused_syntax(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    focused_target: (usize, SourceSpan),
    current_selection: Selection,
    requested_visual_utf16: Option<Range<usize>>,
    replacement: &str,
    kind: EditKind,
) -> Result<RichInputOutcome, RichInputError> {
    let (owning_block_index, focused_span) = focused_target;
    let selection = resolve_visual_selection(
        document,
        projection,
        requested_visual_utf16,
        current_selection,
    )?;
    let range = selection.ordered_span();
    authorize_focused_syntax_span(
        document,
        projection,
        owning_block_index,
        focused_span,
        range,
    )?;
    let removed = document.slice_to_string(range)?;
    let context_requires_reparse = crate::clipboard::replacement_context_requires_reparse(
        document,
        projection,
        range,
        replacement,
    );
    let evidence = crate::reconciliation::OptimisticEditEvidence::committed(
        range,
        &removed,
        replacement,
        context_requires_reparse,
    );
    let after = collapsed_after(range, replacement)?;
    let transaction = EditTransaction::try_new(
        [TextEdit::new(range, replacement)],
        current_selection,
        after,
        kind,
        document.revision(),
    )?;
    Ok(RichInputOutcome::Transaction {
        edited_before: range,
        evidence,
        outcome: Box::new(document.apply_transaction(transaction)?),
        inline_patch: None,
        pending_after: None,
    })
}

/// Applies one already projection-authorized source replacement.
///
/// Structural commands (heading Enter/backspace and later formatting) use
/// this after deriving `range` exclusively from accepted parser markers.
pub(crate) fn replace_source_span(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    owning_block_index: usize,
    selection_before: Selection,
    range: SourceSpan,
    replacement: &str,
    kind: EditKind,
) -> Result<RichInputOutcome, RichInputError> {
    authorize_parser_block_span(document, projection, owning_block_index, range)?;
    authorize_fenced_code_replacement(document, projection, range, replacement)?;
    document.utf8_to_char(range.start())?;
    document.utf8_to_char(range.end())?;
    let evidence = crate::reconciliation::OptimisticEditEvidence::structural(range);
    let after = collapsed_after(range, replacement)?;
    let transaction = EditTransaction::try_new(
        [TextEdit::new(range, replacement)],
        selection_before,
        after,
        kind,
        document.revision(),
    )?;
    Ok(RichInputOutcome::Transaction {
        edited_before: range,
        evidence,
        outcome: Box::new(document.apply_transaction(transaction)?),
        inline_patch: None,
        pending_after: None,
    })
}

/// Applies one pure block-edit plan as one revision-checked history unit.
///
/// Every edit is re-authorized against the same parser-proven top-level block
/// before the document sees the transaction. The resulting projection always
/// waits for the matching background parse; block structure is never guessed
/// by an optimistic inline patch.
pub(crate) fn apply_block_plan(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    owning_block_index: usize,
    selection_before: Selection,
    plan: &crate::input_rules::BlockEditPlan,
) -> Result<RichInputOutcome, RichInputError> {
    let Some(block) = projection.block(owning_block_index) else {
        return Err(RichInputError::BlockPlanMismatch);
    };
    if plan.edits().is_empty() {
        return Err(RichInputError::BlockPlanMismatch);
    }
    for edit in plan.edits() {
        authorize_parser_block_span(document, projection, owning_block_index, edit.range())?;
        document.utf8_to_char(edit.range().start())?;
        document.utf8_to_char(edit.range().end())?;
    }
    let transaction =
        plan.try_transaction(selection_before, EditKind::Rich, document.revision())?;
    let outcome = document.apply_transaction(transaction)?;
    Ok(RichInputOutcome::Transaction {
        edited_before: block.source_span,
        evidence: crate::reconciliation::OptimisticEditEvidence::structural(block.source_span),
        outcome: Box::new(outcome),
        inline_patch: None,
        pending_after: None,
    })
}

/// Applies a revision-scoped paragraph input-rule plan after revalidating its
/// exact prefix and bounded operation extent against the live document.
///
/// This path exists for syntax such as an unclosed code fence or thematic
/// break that the Markdown parser may already classify as non-caret-bearing
/// before the user presses Enter. The editor retains only typed geometry and
/// the exact small prefix; no stale parser node identity is trusted.
pub(crate) struct BlockInputApplication<'a> {
    pub(crate) selection_before: Selection,
    pub(crate) operation_span: SourceSpan,
    pub(crate) prefix_span: SourceSpan,
    pub(crate) prefix_source: &'a str,
    pub(crate) event: crate::input_rules::BlockInputEvent,
    pub(crate) context: crate::input_rules::BlockInputContext,
    pub(crate) expected_candidate: &'a crate::input_rules::BlockInputRuleCandidate,
    pub(crate) plan: &'a crate::input_rules::BlockEditPlan,
}

pub(crate) fn apply_block_input_plan(
    document: &mut DocumentBuffer,
    application: BlockInputApplication<'_>,
) -> Result<RichInputOutcome, RichInputError> {
    let BlockInputApplication {
        selection_before,
        operation_span,
        prefix_span,
        prefix_source,
        event,
        context,
        expected_candidate,
        plan,
    } = application;
    if plan.edits().is_empty()
        || prefix_span.len_bytes() != prefix_source.len()
        || operation_span.start() > prefix_span.start()
        || prefix_span.end() > operation_span.end()
        || document.slice_to_string(prefix_span)? != prefix_source
        || crate::input_rules::block_input_rule_candidate(prefix_source, event, context)
            != crate::input_rules::BlockInputRuleDecision::Candidate(expected_candidate.clone())
    {
        return Err(RichInputError::BlockPlanMismatch);
    }
    for edit in plan.edits() {
        let range = edit.range();
        if !operation_span.contains_inclusive_end(range.start())
            || !operation_span.contains_inclusive_end(range.end())
        {
            return Err(RichInputError::BlockPlanMismatch);
        }
        document.utf8_to_char(range.start())?;
        document.utf8_to_char(range.end())?;
    }
    let transaction =
        plan.try_transaction(selection_before, EditKind::Rich, document.revision())?;
    let outcome = document.apply_transaction(transaction)?;
    Ok(RichInputOutcome::Transaction {
        edited_before: operation_span,
        evidence: crate::reconciliation::OptimisticEditEvidence::structural(operation_span),
        outcome: Box::new(outcome),
        inline_patch: None,
        pending_after: None,
    })
}

fn relative_source_selection(
    replacement: &str,
    base: Utf8Offset,
    requested: Option<Range<usize>>,
) -> Result<Selection, RichInputError> {
    let local = match requested {
        Some(range) => relative_utf16_to_utf8(replacement, range)?,
        None => replacement.len()..replacement.len(),
    };
    let start = base
        .get()
        .checked_add(local.start)
        .ok_or(RichInputError::CoordinateOverflow)?;
    let end = base
        .get()
        .checked_add(local.end)
        .ok_or(RichInputError::CoordinateOverflow)?;
    Ok(Selection::new(
        umark_document::TextAnchor::before(Utf8Offset::new(start)),
        umark_document::TextAnchor::after(Utf8Offset::new(end)),
    ))
}

/// Applies `replace_and_mark_text_in_range` through the exact composition
/// matrix. Transient updates never enter Undo or trigger parsing/autosave.
pub(crate) fn replace_marked(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    current_selection: Selection,
    requested_visual_utf16: Option<Range<usize>>,
    replacement: &str,
    relative_selection_utf16: Option<Range<usize>>,
) -> Result<RichInputOutcome, RichInputError> {
    let action = classify_marked_text(document.composition().is_some(), replacement.is_empty());
    match action {
        MarkedTextAction::Ignore => Ok(RichInputOutcome::IgnoredNoActiveComposition),
        MarkedTextAction::Cancel => {
            let (edited_before, restored) = document
                .composition()
                .map(|composition| {
                    (
                        composition.current_range(),
                        composition.original_text().to_owned(),
                    )
                })
                .ok_or(RichInputError::NoActiveComposition)?;
            Ok(RichInputOutcome::Transaction {
                edited_before,
                evidence: crate::reconciliation::OptimisticEditEvidence::transient(
                    edited_before,
                    &restored,
                ),
                outcome: Box::new(document.cancel_composition(document.revision())?),
                inline_patch: None,
                pending_after: None,
            })
        }
        MarkedTextAction::Begin | MarkedTextAction::Update => {
            let range = if action == MarkedTextAction::Update && requested_visual_utf16.is_none() {
                document
                    .composition()
                    .map(|composition| composition.current_range())
                    .ok_or(RichInputError::NoActiveComposition)?
            } else {
                resolve_visual_selection(
                    document,
                    projection,
                    requested_visual_utf16,
                    current_selection,
                )?
                .ordered_span()
            };
            authorize_identity_span(document, projection, range)?;
            authorize_locally_structure_safe_replacement(document, projection, range, replacement)?;
            let after =
                relative_source_selection(replacement, range.start(), relative_selection_utf16)?;
            let transient = TransientEdit::new(
                TextEdit::new(range, replacement),
                after,
                document.revision(),
            );
            let outcome = if action == MarkedTextAction::Begin {
                document.begin_composition(transient, current_selection)?
            } else {
                document.update_composition(transient)?
            };
            Ok(RichInputOutcome::Transaction {
                edited_before: range,
                evidence: crate::reconciliation::OptimisticEditEvidence::transient(
                    range,
                    replacement,
                ),
                outcome: Box::new(outcome),
                inline_patch: None,
                pending_after: None,
            })
        }
    }
}

/// Applies transient marked text inside the exact focused syntax unit.
pub(crate) fn replace_marked_focused_syntax(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    focused_target: (usize, SourceSpan),
    current_selection: Selection,
    requested_visual_utf16: Option<Range<usize>>,
    replacement: &str,
    relative_selection_utf16: Option<Range<usize>>,
) -> Result<RichInputOutcome, RichInputError> {
    let (owning_block_index, focused_span) = focused_target;
    let action = classify_marked_text(document.composition().is_some(), replacement.is_empty());
    match action {
        MarkedTextAction::Ignore => Ok(RichInputOutcome::IgnoredNoActiveComposition),
        MarkedTextAction::Cancel => {
            let (edited_before, restored) = document
                .composition()
                .map(|composition| {
                    (
                        composition.current_range(),
                        composition.original_text().to_owned(),
                    )
                })
                .ok_or(RichInputError::NoActiveComposition)?;
            Ok(RichInputOutcome::Transaction {
                edited_before,
                evidence: crate::reconciliation::OptimisticEditEvidence::transient(
                    edited_before,
                    &restored,
                ),
                outcome: Box::new(document.cancel_composition(document.revision())?),
                inline_patch: None,
                pending_after: None,
            })
        }
        MarkedTextAction::Begin | MarkedTextAction::Update => {
            let range = if action == MarkedTextAction::Update && requested_visual_utf16.is_none() {
                document
                    .composition()
                    .map(|composition| composition.current_range())
                    .ok_or(RichInputError::NoActiveComposition)?
            } else {
                resolve_visual_selection(
                    document,
                    projection,
                    requested_visual_utf16,
                    current_selection,
                )?
                .ordered_span()
            };
            authorize_focused_syntax_span(
                document,
                projection,
                owning_block_index,
                focused_span,
                range,
            )?;
            let after =
                relative_source_selection(replacement, range.start(), relative_selection_utf16)?;
            let transient = TransientEdit::new(
                TextEdit::new(range, replacement),
                after,
                document.revision(),
            );
            let outcome = if action == MarkedTextAction::Begin {
                document.begin_composition(transient, current_selection)?
            } else {
                document.update_composition(transient)?
            };
            Ok(RichInputOutcome::Transaction {
                edited_before: range,
                evidence: crate::reconciliation::OptimisticEditEvidence::transient(
                    range,
                    replacement,
                ),
                outcome: Box::new(outcome),
                inline_patch: None,
                pending_after: None,
            })
        }
    }
}

/// Commits the currently active composition from `replace_text_in_range`.
pub(crate) fn commit_marked(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    current_selection: Selection,
    requested_visual_utf16: Option<Range<usize>>,
    replacement: &str,
) -> Result<RichInputOutcome, RichInputError> {
    let range = match requested_visual_utf16 {
        Some(range) => {
            resolve_visual_selection(document, projection, Some(range), current_selection)?
                .ordered_span()
        }
        None => document
            .composition()
            .map(|composition| composition.current_range())
            .ok_or(RichInputError::NoActiveComposition)?,
    };
    authorize_identity_span(document, projection, range)?;
    authorize_locally_structure_safe_replacement(document, projection, range, replacement)?;
    let context_requires_reparse = crate::clipboard::replacement_context_requires_reparse(
        document,
        projection,
        range,
        replacement,
    );
    let exact_heading_rule =
        composition_commit_is_exact_heading_rule(projection, range, replacement);
    let evidence = crate::reconciliation::OptimisticEditEvidence::composition_commit(
        range,
        replacement,
        context_requires_reparse,
        exact_heading_rule,
    );
    let after = collapsed_after(range, replacement)?;
    let edit = TransientEdit::new(
        TextEdit::new(range, replacement),
        after,
        document.revision(),
    );
    Ok(RichInputOutcome::Transaction {
        edited_before: range,
        evidence,
        outcome: Box::new(document.commit_composition(edit)?),
        inline_patch: None,
        pending_after: None,
    })
}

/// Commits the active composition inside the exact focused syntax unit.
pub(crate) fn commit_marked_focused_syntax(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    owning_block_index: usize,
    focused_span: SourceSpan,
    current_selection: Selection,
    requested_visual_utf16: Option<Range<usize>>,
    replacement: &str,
) -> Result<RichInputOutcome, RichInputError> {
    let range = match requested_visual_utf16 {
        Some(range) => {
            resolve_visual_selection(document, projection, Some(range), current_selection)?
                .ordered_span()
        }
        None => document
            .composition()
            .map(|composition| composition.current_range())
            .ok_or(RichInputError::NoActiveComposition)?,
    };
    authorize_focused_syntax_span(
        document,
        projection,
        owning_block_index,
        focused_span,
        range,
    )?;
    let context_requires_reparse = crate::clipboard::replacement_context_requires_reparse(
        document,
        projection,
        range,
        replacement,
    );
    let evidence = crate::reconciliation::OptimisticEditEvidence::composition_commit(
        range,
        replacement,
        context_requires_reparse,
        false,
    );
    let after = collapsed_after(range, replacement)?;
    let edit = TransientEdit::new(
        TextEdit::new(range, replacement),
        after,
        document.revision(),
    );
    Ok(RichInputOutcome::Transaction {
        edited_before: range,
        evidence,
        outcome: Box::new(document.commit_composition(edit)?),
        inline_patch: None,
        pending_after: None,
    })
}

fn authorize_focused_syntax_span(
    document: &DocumentBuffer,
    projection: &RichProjection,
    owning_block_index: usize,
    focused_span: SourceSpan,
    requested: SourceSpan,
) -> Result<(), RichInputError> {
    if projection.revision() != document.revision() {
        return Err(ProjectionError::RevisionMismatch {
            document: document.revision(),
            parsed: projection.revision(),
        }
        .into());
    }
    let Some(block) = projection.block(owning_block_index) else {
        return Err(RichInputError::SourceSpanNotEditable { span: requested });
    };
    if focused_span.start() < block.source_span.start()
        || focused_span.end() > block.source_span.end()
        || !focused_span.contains_inclusive_end(requested.start())
        || !focused_span.contains_inclusive_end(requested.end())
        || crate::virtualization::fallback_for_source_len(focused_span.len_bytes()).is_some()
    {
        return Err(RichInputError::SourceSpanNotEditable { span: requested });
    }
    let fragment = document.slice_to_string(focused_span)?;
    if crate::selection::first_invalid_grapheme_edge(&fragment, focused_span, requested).is_some() {
        return Err(RichInputError::SourceSpanNotEditable { span: requested });
    }
    Ok(())
}

/// Applies one pure formatting plan as exactly one document history unit.
pub(crate) fn apply_formatting_plan(
    document: &mut DocumentBuffer,
    plan: crate::formatting::FormattingPlan,
) -> Result<RichInputOutcome, RichInputError> {
    if plan.transaction.selection_after() != plan.selection_after {
        return Err(RichInputError::FormattingPlanMismatch);
    }
    let edited_before = plan.optimistic_patch.affected_source();
    let evidence = crate::reconciliation::OptimisticEditEvidence::structural(edited_before);
    let pending_after = plan.pending_after;
    let outcome = document.apply_transaction(plan.transaction)?;
    Ok(RichInputOutcome::Transaction {
        edited_before,
        evidence,
        inline_patch: Some(plan.optimistic_patch),
        pending_after,
        outcome: Box::new(outcome),
    })
}

/// Commits an armed pending-format plan through the active IME composition as
/// one original-to-final history item. The adapter interprets no Markdown; it
/// only proves the planner issued one replacement for the composition's exact
/// original range.
pub(crate) fn commit_formatting_composition(
    document: &mut DocumentBuffer,
    plan: crate::formatting::FormattingPlan,
) -> Result<RichInputOutcome, RichInputError> {
    if plan.transaction.selection_after() != plan.selection_after {
        return Err(RichInputError::FormattingPlanMismatch);
    }
    let composition = document
        .composition()
        .ok_or(RichInputError::NoActiveComposition)?;
    let current_range = composition.current_range();
    let edits = plan.transaction.edits();
    let [planned] = edits else {
        return Err(RichInputError::FormattingPlanMismatch);
    };
    if planned.range() != current_range
        || plan.transaction.selection_before() != composition.selection_current()
        || plan.transaction.expected_revision() != composition.revision_current()
        || plan.transaction.kind() != EditKind::CompositionCommit
        || plan.optimistic_patch.affected_source() != current_range
    {
        return Err(RichInputError::FormattingPlanMismatch);
    }
    let replacement = planned.replacement().to_owned();
    let edit = TransientEdit::new(
        TextEdit::new(current_range, replacement),
        plan.selection_after,
        document.revision(),
    );
    let pending_after = plan.pending_after;
    let outcome = document.commit_composition(edit)?;
    Ok(RichInputOutcome::Transaction {
        edited_before: current_range,
        evidence: crate::reconciliation::OptimisticEditEvidence::structural(current_range),
        inline_patch: Some(plan.optimistic_patch),
        pending_after,
        outcome: Box::new(outcome),
    })
}

/// Records `unmark_text` without guessing commit versus cancel.
pub(crate) fn unmark(document: &DocumentBuffer) -> Result<RichInputOutcome, RichInputError> {
    Ok(match document.unmark_composition(document.revision())? {
        CompositionUnmarkOutcome::Inactive => RichInputOutcome::UnmarkInactive,
        CompositionUnmarkOutcome::Ambiguous => RichInputOutcome::UnmarkAmbiguous,
    })
}

/// Applies Undo/Redo from the shared document history.
pub(crate) fn history(
    document: &mut DocumentBuffer,
    direction: HistoryDirection,
) -> Result<RichInputOutcome, RichInputError> {
    let outcome = match direction {
        HistoryDirection::Undo => document.undo()?,
        HistoryDirection::Redo => document.redo()?,
    };
    Ok(match outcome {
        Some(outcome) => RichInputOutcome::History {
            revision: outcome.revision_after(),
            selection: outcome.selection_after(),
            anchor_transform: outcome.anchor_transform().clone(),
        },
        None => RichInputOutcome::NoHistory,
    })
}

fn authorize_identity_span(
    document: &DocumentBuffer,
    projection: &RichProjection,
    span: SourceSpan,
) -> Result<(), RichInputError> {
    for block in projection.blocks() {
        if !block.permits_identity_editing()
            || crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
                .is_some()
            || !block.visual_map.contains_editable_source_span(span)
        {
            continue;
        }
        let fragment = document.slice_to_string(block.source_span)?;
        if crate::selection::first_invalid_grapheme_edge(&fragment, block.source_span, span)
            .is_none()
        {
            return Ok(());
        }
    }
    if crate::clipboard::adjacent_plain_block_deletion_is_structure_safe(document, projection, span)
    {
        return Ok(());
    }
    Err(RichInputError::SourceSpanNotEditable { span })
}

fn authorize_structure_safe_replacement(
    document: &DocumentBuffer,
    projection: &RichProjection,
    span: SourceSpan,
    replacement: &str,
) -> Result<(), RichInputError> {
    if authorize_fenced_code_replacement(document, projection, span, replacement)? {
        return Ok(());
    }
    if crate::clipboard::replacement_is_structure_safe(document, projection, span, replacement) {
        Ok(())
    } else {
        Err(RichInputError::ReplacementWouldInvalidateStructure { span })
    }
}

fn authorize_locally_structure_safe_replacement(
    document: &DocumentBuffer,
    projection: &RichProjection,
    span: SourceSpan,
    replacement: &str,
) -> Result<(), RichInputError> {
    if authorize_fenced_code_replacement(document, projection, span, replacement)? {
        return Ok(());
    }
    if crate::clipboard::replacement_is_locally_structure_safe(
        document,
        projection,
        span,
        replacement,
    ) {
        Ok(())
    } else {
        Err(RichInputError::ReplacementWouldInvalidateStructure { span })
    }
}

fn authorize_fenced_code_replacement(
    document: &DocumentBuffer,
    projection: &RichProjection,
    span: SourceSpan,
    replacement: &str,
) -> Result<bool, RichInputError> {
    let Some(block_index) = projection.block_for_source(span.start()) else {
        return Ok(false);
    };
    let Some(block) = projection.block(block_index) else {
        return Err(RichInputError::BlockPlanMismatch);
    };
    let fenced_regions = projection
        .semantic_regions(block_index)
        .unwrap_or_default()
        .iter()
        .filter(|region| {
            matches!(
                &region.kind,
                crate::semantic_projection::RichSemanticRegionKind::FencedCode(_)
            )
        });
    let region = fenced_regions
        .clone()
        .filter(|region| {
            region.source_span.contains_inclusive_end(span.start())
                && region.source_span.contains_inclusive_end(span.end())
        })
        .max_by_key(|region| {
            (
                region.depth,
                core::cmp::Reverse(region.source_span.len_bytes()),
            )
        });
    let intersects_fenced_code = fenced_regions.clone().any(|region| {
        if span.is_empty() {
            region.source_span.contains_inclusive_end(span.start())
        } else {
            span.start() < region.source_span.end() && region.source_span.start() < span.end()
        }
    });
    let Some(region) = region else {
        if block.kind == crate::projection::RichBlockKind::FencedCode || intersects_fenced_code {
            return Err(RichInputError::BlockPlanMismatch);
        }
        return Ok(false);
    };
    if projection.revision() != document.revision()
        || !region.source_span.contains_inclusive_end(span.start())
        || !region.source_span.contains_inclusive_end(span.end())
    {
        return Err(RichInputError::BlockPlanMismatch);
    }
    let mut opening = None;
    let mut closing = None;
    let mut info = None;
    let mut content = None;
    let mut empty_content_anchor = None;
    for segment in block.visual_map.segments() {
        let source = segment.source();
        let source_is_within_region = match source {
            crate::projection_map::VisualSource::Span(source_span) => {
                region
                    .source_span
                    .contains_inclusive_end(source_span.start())
                    && region.source_span.contains_inclusive_end(source_span.end())
            }
            crate::projection_map::VisualSource::Anchor(anchor) => {
                region.source_span.contains_inclusive_end(anchor.offset)
            }
        };
        if !source_is_within_region {
            continue;
        }
        match segment.marker_kind() {
            Some(umark_markdown::MarkerKind::CodeFenceOpen) => {
                let crate::projection_map::VisualSource::Span(marker_span) = source else {
                    return Err(RichInputError::BlockPlanMismatch);
                };
                if opening.replace(marker_span).is_some() {
                    return Err(RichInputError::BlockPlanMismatch);
                }
            }
            Some(umark_markdown::MarkerKind::CodeFenceClose) => {
                let crate::projection_map::VisualSource::Span(marker_span) = source else {
                    return Err(RichInputError::BlockPlanMismatch);
                };
                if closing.replace(marker_span).is_some() {
                    return Err(RichInputError::BlockPlanMismatch);
                }
            }
            Some(umark_markdown::MarkerKind::CodeFenceInfo) if info.is_some() => {
                return Err(RichInputError::BlockPlanMismatch);
            }
            Some(umark_markdown::MarkerKind::CodeFenceInfo) => {
                let crate::projection_map::VisualSource::Span(marker_span) = source else {
                    return Err(RichInputError::BlockPlanMismatch);
                };
                info = Some(marker_span);
            }
            _ if segment.kind() == crate::projection_map::VisualSegmentKind::EditableIdentity => {
                match source {
                    crate::projection_map::VisualSource::Span(content_span) => {
                        if content.replace(content_span).is_some() {
                            return Err(RichInputError::BlockPlanMismatch);
                        }
                    }
                    crate::projection_map::VisualSource::Anchor(anchor) => {
                        if empty_content_anchor.replace(anchor.offset).is_some() {
                            return Err(RichInputError::BlockPlanMismatch);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let opening = opening.ok_or(RichInputError::BlockPlanMismatch)?;
    let closing = closing.ok_or(RichInputError::BlockPlanMismatch)?;
    let content_span = match (content, empty_content_anchor) {
        (Some(content), None) => content,
        (None, Some(anchor)) => SourceSpan::empty_at(anchor),
        (Some(_), Some(_)) | (None, None) => return Err(RichInputError::BlockPlanMismatch),
    };
    if opening.end() > content_span.start()
        || content_span.end() > closing.start()
        || opening.start() < region.source_span.start()
        || closing.end() > region.source_span.end()
    {
        return Err(RichInputError::BlockPlanMismatch);
    }
    let opening_source = document.slice_to_string(opening)?;
    let closing_source = document.slice_to_string(closing)?;
    let content_source = document.slice_to_string(content_span)?;
    let info_source = match info {
        Some(info) => document.slice_to_string(info)?,
        None => String::new(),
    };
    let decision = crate::code_block::plan_fenced_code_edit(
        crate::code_block::FencedCodeEvidence {
            opening_fence_span: opening,
            opening_fence_source: &opening_source,
            content_span,
            content_source: &content_source,
            closing_fence_span: Some(closing),
            closing_fence_source: Some(&closing_source),
            info: &info_source,
            fenced: true,
            closed: true,
        },
        crate::code_block::CodeBlockEdit::Replace {
            range: span,
            replacement,
        },
    );
    match decision {
        crate::input_rules::BlockEditDecision::Apply(plan) => {
            let [edit] = plan.edits() else {
                return Err(RichInputError::BlockPlanMismatch);
            };
            if edit.range() == span && edit.replacement() == replacement {
                Ok(true)
            } else {
                Err(RichInputError::BlockPlanMismatch)
            }
        }
        crate::input_rules::BlockEditDecision::NoOp => {
            if document.slice_to_string(span)? == replacement {
                Ok(true)
            } else {
                Err(RichInputError::BlockPlanMismatch)
            }
        }
        crate::input_rules::BlockEditDecision::RequiresSplit(issue) => {
            Err(RichInputError::BlockPlanRejected(issue))
        }
    }
}

/// Returns whether the deepest semantic owner at `offset` is fenced code.
///
/// This is shared by non-text commands such as Tab so a code block nested in
/// a list cannot accidentally route through the surrounding list planner.
pub(crate) fn source_is_in_fenced_code(projection: &RichProjection, offset: Utf8Offset) -> bool {
    let Some(block_index) = projection.block_for_source(offset) else {
        return false;
    };
    projection
        .semantic_regions(block_index)
        .unwrap_or_default()
        .iter()
        .filter(|region| region.source_span.contains_inclusive_end(offset))
        .max_by_key(|region| {
            (
                region.depth,
                core::cmp::Reverse(region.source_span.len_bytes()),
            )
        })
        .is_some_and(|region| {
            matches!(
                &region.kind,
                crate::semantic_projection::RichSemanticRegionKind::FencedCode(_)
            )
        })
}

fn composition_commit_is_exact_heading_rule(
    projection: &RichProjection,
    range: SourceSpan,
    replacement: &str,
) -> bool {
    crate::input_rules::heading_trigger(replacement).is_some()
        && projection.blocks().iter().any(|block| {
            block.kind == crate::projection::RichBlockKind::Paragraph
                && block.source_span.start() == range.start()
                && block.visual_map.contains_editable_source_span(range)
        })
}

fn authorize_parser_block_span(
    document: &DocumentBuffer,
    projection: &RichProjection,
    owning_block_index: usize,
    span: SourceSpan,
) -> Result<(), RichInputError> {
    let Some(block) = projection.block(owning_block_index) else {
        return Err(RichInputError::SourceSpanNotEditable { span });
    };
    let within_block = block.source_span.contains_inclusive_end(span.start())
        && block.source_span.contains_inclusive_end(span.end());
    if within_block
        && block.permits_identity_editing()
        && crate::virtualization::fallback_for_source_len(block.source_span.len_bytes()).is_none()
    {
        let fragment = document.slice_to_string(block.source_span)?;
        if crate::selection::first_invalid_grapheme_edge(&fragment, block.source_span, span)
            .is_none()
        {
            Ok(())
        } else {
            Err(RichInputError::SourceSpanNotEditable { span })
        }
    } else {
        Err(RichInputError::SourceSpanNotEditable { span })
    }
}
