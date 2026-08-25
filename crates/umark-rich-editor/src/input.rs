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
        /// Document-owned transaction result.
        outcome: TransactionOutcome,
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
    let removed = document.slice_to_string(range)?;
    let evidence =
        crate::reconciliation::OptimisticEditEvidence::committed(range, &removed, replacement);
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
        outcome: document.apply_transaction(transaction)?,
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
        outcome: document.apply_transaction(transaction)?,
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
            let edited_before = document
                .composition()
                .map(|composition| composition.current_range())
                .ok_or(RichInputError::NoActiveComposition)?;
            Ok(RichInputOutcome::Transaction {
                edited_before,
                evidence: crate::reconciliation::OptimisticEditEvidence::transient(edited_before),
                outcome: document.cancel_composition(document.revision())?,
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
                evidence: crate::reconciliation::OptimisticEditEvidence::transient(range),
                outcome,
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
    let removed = document.slice_to_string(range)?;
    let evidence =
        crate::reconciliation::OptimisticEditEvidence::committed(range, &removed, replacement);
    let after = collapsed_after(range, replacement)?;
    let edit = TransientEdit::new(
        TextEdit::new(range, replacement),
        after,
        document.revision(),
    );
    Ok(RichInputOutcome::Transaction {
        edited_before: range,
        evidence,
        outcome: document.commit_composition(edit)?,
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
    Err(RichInputError::SourceSpanNotEditable { span })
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
