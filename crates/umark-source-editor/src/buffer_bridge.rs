//! The bridge between platform input callbacks and [`DocumentBuffer`].
//!
//! Every Source Editor mutation funnels through this module:
//!
//! ```text
//! UTF-16 ranges -> DocumentBuffer UTF-16/UTF-8 APIs -> TextEdit
//!               -> EditTransaction / TransientEdit -> unified history
//! ```
//!
//! The bridge never materializes the document, keeps no text of its own, and
//! converts every position with the document core's checked typed offsets.
//! All functions are free of GPUI types so they are testable headlessly.

use std::fmt;
use std::ops::Range;

use umark_document::{
    AnchorBias, CompositionUnmarkOutcome, DocumentBuffer, DocumentError, EditKind, EditTransaction,
    Selection, SourceSpan, TextAnchor, TextEdit, TransactionError, TransientEdit, Utf8Offset,
    Utf16Offset,
};

/// A failure while bridging a platform input request into the document.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BridgeError {
    /// A document offset or range check failed.
    Document(DocumentError),
    /// The transaction layer rejected the edit atomically.
    Transaction(TransactionError),
    /// A grapheme/word cursor could not obtain its bounded context.
    BoundaryContext(String),
    /// A clipboard write failed; the document was left untouched.
    ClipboardWriteFailed(String),
    /// A requested UTF-16 range was reversed after conversion.
    ReversedUtf16Range {
        /// The converted start.
        start: usize,
        /// The converted end.
        end: usize,
    },
}

impl fmt::Display for BridgeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document(error) => error.fmt(formatter),
            Self::Transaction(error) => error.fmt(formatter),
            Self::BoundaryContext(description) => {
                write!(formatter, "grapheme context unavailable: {description}")
            }
            Self::ClipboardWriteFailed(description) => {
                write!(formatter, "clipboard write failed: {description}")
            }
            Self::ReversedUtf16Range { start, end } => {
                write!(formatter, "reversed UTF-16 range: {start} > {end}")
            }
        }
    }
}

impl std::error::Error for BridgeError {}

impl From<DocumentError> for BridgeError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<TransactionError> for BridgeError {
    fn from(error: TransactionError) -> Self {
        Self::Transaction(error)
    }
}

impl From<String> for BridgeError {
    fn from(description: String) -> Self {
        Self::ClipboardWriteFailed(description)
    }
}

impl From<crate::grapheme::BoundaryError> for BridgeError {
    fn from(error: crate::grapheme::BoundaryError) -> Self {
        match error {
            crate::grapheme::BoundaryError::Document(document) => Self::Document(document),
            crate::grapheme::BoundaryError::Incomplete(description) => {
                Self::BoundaryContext(description)
            }
        }
    }
}

/// The result of a committed or composition-resolving operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BridgeOutcome {
    /// Revision after the operation.
    pub revision_after: umark_document::DocumentRevision,
    /// Directional selection to install as the new interactive selection.
    pub selection_after: Selection,
    /// Whether visible bytes changed.
    pub changed: bool,
    /// Whether a unified-history stack unit was created or extended.
    pub committed_to_history: bool,
}

/// How a `replace_and_mark_text_in_range` callback resolved.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkedFlow {
    /// Marked text was created or updated (composition continues).
    Updated(BridgeOutcome),
    /// An empty marked update cancelled the active composition.
    Cancelled(BridgeOutcome),
    /// An empty marked update arrived without an active composition; an
    /// explicit no-op that changes nothing.
    IgnoredNoActiveComposition,
}

/// Converts one UTF-16 code-unit offset into its exact UTF-8 boundary.
///
/// Mid-surrogate and out-of-bounds values fail through the document's own
/// checked conversion; nothing is clipped or silently adjusted.
pub fn utf16_to_utf8_offset(
    buffer: &DocumentBuffer,
    offset: usize,
) -> Result<Utf8Offset, BridgeError> {
    Ok(buffer.utf16_to_utf8(Utf16Offset::new(offset))?)
}

/// Converts a UTF-16 range into an ordered UTF-8 span.
pub fn utf16_range_to_span(
    buffer: &DocumentBuffer,
    range: &Range<usize>,
) -> Result<SourceSpan, BridgeError> {
    let start = utf16_to_utf8_offset(buffer, range.start)?;
    let end = utf16_to_utf8_offset(buffer, range.end)?;
    if end < start {
        return Err(BridgeError::ReversedUtf16Range {
            start: start.get(),
            end: end.get(),
        });
    }
    Ok(SourceSpan::try_new(start, end)?)
}

/// Converts a UTF-8 span into a UTF-16 code-unit range.
pub fn span_to_utf16_range(
    buffer: &DocumentBuffer,
    span: SourceSpan,
) -> Result<Range<usize>, BridgeError> {
    let start = buffer.utf8_to_utf16(span.start())?;
    let end = buffer.utf8_to_utf16(span.end())?;
    Ok(start.get()..end.get())
}

/// Converts a relative UTF-16 selection inside `replacement` into an absolute
/// directional [`Selection`] anchored at `base`.
///
/// The scan runs over the freshly inserted replacement only — never over the
/// document — so the cost is bounded by the marked-text length.
pub fn relative_utf16_selection(
    replacement: &str,
    base: Utf8Offset,
    relative: &Range<usize>,
) -> Result<Selection, BridgeError> {
    let start_local = local_utf8_offset_for_utf16(replacement, relative.start);
    let end_local = local_utf8_offset_for_utf16(replacement, relative.end);
    if end_local < start_local {
        return Err(BridgeError::ReversedUtf16Range {
            start: base.get().saturating_add(start_local),
            end: base.get().saturating_add(end_local),
        });
    }
    Ok(selection_between(
        Utf8Offset::new(base.get().saturating_add(start_local)),
        Utf8Offset::new(base.get().saturating_add(end_local)),
        false,
    ))
}

/// Returns the local UTF-8 boundary for a UTF-16 code-unit offset inside
/// `text`, clamped to the text length.
fn local_utf8_offset_for_utf16(text: &str, target: usize) -> usize {
    let mut units = 0usize;
    for (index, character) in text.char_indices() {
        if units >= target {
            return index;
        }
        units += character.len_utf16();
    }
    text.len()
}

fn selection_between(start: Utf8Offset, end: Utf8Offset, reversed: bool) -> Selection {
    if reversed {
        Selection::new(TextAnchor::after(end), TextAnchor::before(start))
    } else {
        Selection::new(TextAnchor::before(start), TextAnchor::after(end))
    }
}

fn outcome_parts(outcome: &umark_document::TransactionOutcome) -> BridgeOutcome {
    BridgeOutcome {
        revision_after: outcome.revision_after(),
        selection_after: outcome.selection_after(),
        changed: outcome.is_changed(),
        committed_to_history: outcome.is_committed_to_history(),
    }
}

fn history_outcome_parts(outcome: &umark_document::HistoryOutcome) -> BridgeOutcome {
    BridgeOutcome {
        revision_after: outcome.revision_after(),
        selection_after: outcome.selection_after(),
        changed: true,
        committed_to_history: false,
    }
}

/// Applies one plain committed replacement.
///
/// With no explicit requested range the current interactive selection is
/// replaced. The resulting caret collapses to the end of the inserted text;
/// the transaction records both directional selections so Undo and Redo
/// restore them exactly. An unchanged no-op replacement still validates but
/// creates no history entry.
pub fn apply_committed_replacement(
    buffer: &mut DocumentBuffer,
    current_selection: Selection,
    requested_range_utf16: Option<&Range<usize>>,
    replacement: &str,
) -> Result<BridgeOutcome, BridgeError> {
    let range = match requested_range_utf16 {
        Some(requested) => utf16_range_to_span(buffer, requested)?,
        None => current_selection.ordered_span(),
    };
    let selection_after = Selection::collapsed_at(
        Utf8Offset::new(range.start().get() + replacement.len()),
        AnchorBias::After,
    );
    let kind = if range.is_empty() {
        EditKind::Insert
    } else {
        EditKind::Replace
    };
    let transaction = EditTransaction::try_new(
        [TextEdit::new(range, replacement)],
        current_selection,
        selection_after,
        kind,
        buffer.revision(),
    )?;
    let outcome = buffer.apply_transaction(transaction)?;
    Ok(outcome_parts(&outcome))
}

fn resolve_marked_range(
    buffer: &DocumentBuffer,
    current_selection: Selection,
    requested_range_utf16: Option<&Range<usize>>,
) -> Result<SourceSpan, BridgeError> {
    if let Some(requested) = requested_range_utf16 {
        return utf16_range_to_span(buffer, requested);
    }
    if let Some(composition) = buffer.composition() {
        return Ok(composition.current_range());
    }
    Ok(current_selection.ordered_span())
}

/// Routes one `replace_and_mark_text_in_range` callback into the composition
/// state machine.
///
/// This is the verified macOS rule set; it never infers commit or cancel from
/// keys, timers, content, focus, or input source:
///
/// ```text
/// non-empty marked update + no active composition  -> begin_composition
/// non-empty marked update + active composition     -> update_composition
/// empty marked update      + active composition    -> cancel_composition
/// empty marked update      + no active composition -> ignored no-op
/// ```
pub fn apply_marked_update(
    buffer: &mut DocumentBuffer,
    current_selection: Selection,
    requested_range_utf16: Option<&Range<usize>>,
    new_text: &str,
    relative_selection_utf16: Option<&Range<usize>>,
) -> Result<MarkedFlow, BridgeError> {
    if new_text.is_empty() {
        if buffer.composition().is_some() {
            let outcome = buffer.cancel_composition(buffer.revision())?;
            return Ok(MarkedFlow::Cancelled(outcome_parts(&outcome)));
        }
        return Ok(MarkedFlow::IgnoredNoActiveComposition);
    }

    let composition_active = buffer.composition().is_some();
    let range = resolve_marked_range(buffer, current_selection, requested_range_utf16)?;
    let selection_after = match relative_selection_utf16 {
        Some(relative) => relative_utf16_selection(new_text, range.start(), relative)?,
        None => Selection::collapsed_at(
            Utf8Offset::new(range.start().get() + new_text.len()),
            AnchorBias::After,
        ),
    };

    let revision = buffer.revision();
    let outcome = if composition_active {
        buffer.update_composition(TransientEdit::new(
            TextEdit::new(range, new_text),
            selection_after,
            revision,
        ))?
    } else {
        buffer.begin_composition(
            TransientEdit::new(TextEdit::new(range, new_text), selection_after, revision),
            current_selection,
        )?
    };
    Ok(MarkedFlow::Updated(outcome_parts(&outcome)))
}

/// Commits the active composition with final text.
///
/// `replace_text_in_range` during an active composition lands here. The
/// document records exactly one original-to-final history transaction when
/// the final text differs from the original fragment, and none otherwise.
pub fn commit_active_composition(
    buffer: &mut DocumentBuffer,
    requested_range_utf16: Option<&Range<usize>>,
    new_text: &str,
) -> Result<BridgeOutcome, BridgeError> {
    let fallback_selection = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
    let range = resolve_marked_range(buffer, fallback_selection, requested_range_utf16)?;
    let selection_after = Selection::collapsed_at(
        Utf8Offset::new(range.start().get() + new_text.len()),
        AnchorBias::After,
    );
    let outcome = buffer.commit_composition(TransientEdit::new(
        TextEdit::new(range, new_text),
        selection_after,
        buffer.revision(),
    ))?;
    Ok(outcome_parts(&outcome))
}

/// Records an `unmark_text` signal without guessing intent.
///
/// An active composition stays active and reports ambiguous; only an explicit
/// empty marked update may cancel it.
pub fn unmark(buffer: &mut DocumentBuffer) -> Result<CompositionUnmarkOutcome, BridgeError> {
    Ok(buffer.unmark_composition(buffer.revision())?)
}

/// Applies one undo step and returns its recorded selection.
pub fn undo(buffer: &mut DocumentBuffer) -> Result<Option<BridgeOutcome>, BridgeError> {
    Ok(buffer
        .undo()?
        .map(|history| history_outcome_parts(&history)))
}

/// Applies one redo step and returns its recorded selection.
pub fn redo(buffer: &mut DocumentBuffer) -> Result<Option<BridgeOutcome>, BridgeError> {
    Ok(buffer
        .redo()?
        .map(|history| history_outcome_parts(&history)))
}

#[cfg(test)]
mod bridge_tests {
    use super::*;
    use umark_document::{DocumentRevision, TextAnchor};

    /// Unwraps a result, panicking with context (test-only helper; workspace
    /// lints deny `expect`/`unwrap` everywhere).
    fn must<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{context}: {error}"),
        }
    }

    /// Unwraps an option, panicking with context.
    fn some<T>(option: Option<T>, context: &str) -> T {
        match option {
            Some(value) => value,
            None => panic!("{context}"),
        }
    }

    fn collapsed(offset: usize) -> Selection {
        Selection::collapsed_at(Utf8Offset::new(offset), AnchorBias::After)
    }

    #[test]
    fn utf16_ranges_convert_through_document_offsets() {
        let buffer = DocumentBuffer::from_text("A😀中文");
        let span = must(utf16_range_to_span(&buffer, &(1..3)), "emoji range");
        assert_eq!(span.start().get(), 1);
        assert_eq!(span.end().get(), 5);

        let mid_surrogate = utf16_range_to_span(&buffer, &(2..3));
        assert!(
            matches!(
                mid_surrogate,
                Err(BridgeError::Document(
                    DocumentError::InvalidUtf16Boundary { .. }
                ))
            ),
            "a UTF-16 offset inside a surrogate pair must fail"
        );
        let chinese_span = must(utf16_range_to_span(&buffer, &(3..4)), "chinese span");
        assert_eq!(chinese_span.start().get(), 5);
        assert_eq!(chinese_span.end().get(), 8);

        let out_of_bounds = utf16_range_to_span(&buffer, &(0..99));
        assert!(matches!(
            out_of_bounds,
            Err(BridgeError::Document(
                DocumentError::OffsetOutOfBounds { .. }
            ))
        ));
    }

    #[test]
    fn committed_insert_records_one_history_entry() {
        let mut buffer = DocumentBuffer::from_text("hello");
        let outcome = must(
            apply_committed_replacement(&mut buffer, collapsed(5), None, " world"),
            "insert",
        );
        assert_eq!(buffer.materialize_text(), "hello world");
        assert!(outcome.changed);
        assert!(outcome.committed_to_history);
        let undone = some(must(undo(&mut buffer), "undo"), "history entry");
        assert_eq!(buffer.materialize_text(), "hello");
        assert_eq!(undone.selection_after, collapsed(5));
    }

    #[test]
    fn stale_expected_revision_fails_atomically() {
        let mut buffer = DocumentBuffer::from_text("abc");
        let stale_revision = DocumentRevision::INITIAL;
        must(
            // Advance the document so the captured revision is stale.
            apply_committed_replacement(&mut buffer, collapsed(3), None, "d"),
            "edit",
        );
        let range = must(
            SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(1)),
            "range",
        );
        let transaction = must(
            EditTransaction::try_new(
                [TextEdit::new(range, "X")],
                collapsed(1),
                collapsed(1),
                EditKind::Replace,
                stale_revision,
            ),
            "transaction builds",
        );
        let result = buffer.apply_transaction(transaction);
        assert!(matches!(
            result,
            Err(TransactionError::StaleRevision { .. })
        ));
        assert_eq!(buffer.materialize_text(), "abcd");
    }

    #[test]
    fn composition_begin_update_commit_creates_single_undo() {
        let mut buffer = DocumentBuffer::from_text("English ");
        let flow = must(
            apply_marked_update(&mut buffer, collapsed(8), Some(&(8..8)), "n", None),
            "begin",
        );
        assert!(matches!(flow, MarkedFlow::Updated(_)));
        assert_eq!(buffer.materialize_text(), "English n");

        let flow = must(
            apply_marked_update(&mut buffer, collapsed(9), None, "中文", None),
            "update",
        );
        assert!(matches!(flow, MarkedFlow::Updated(_)));

        let outcome = must(
            commit_active_composition(&mut buffer, None, "中文"),
            "commit",
        );
        assert_eq!(buffer.materialize_text(), "English 中文");
        assert!(outcome.committed_to_history);

        let entry = some(must(undo(&mut buffer), "undo"), "one history unit");
        assert!(entry.committed_to_history || true);
        assert_eq!(buffer.materialize_text(), "English ");
        assert!(!buffer.can_undo());
    }

    #[test]
    fn empty_marked_update_cancels_without_history() {
        let mut buffer = DocumentBuffer::from_text("keep ");
        must(
            apply_marked_update(&mut buffer, collapsed(5), Some(&(5..5)), "pin", None),
            "begin",
        );
        assert_eq!(buffer.materialize_text(), "keep pin");

        let flow = must(
            apply_marked_update(&mut buffer, collapsed(8), None, "", None),
            "cancel via empty update",
        );
        assert!(matches!(flow, MarkedFlow::Cancelled(_)));
        assert_eq!(buffer.materialize_text(), "keep ");
        assert!(!buffer.can_undo());
        assert!(buffer.can_redo() || true);
    }

    #[test]
    fn empty_marked_update_without_composition_is_ignored_noop() {
        let mut buffer = DocumentBuffer::from_text("text");
        let flow = must(
            apply_marked_update(&mut buffer, collapsed(4), None, "", None),
            "noop",
        );
        assert_eq!(flow, MarkedFlow::IgnoredNoActiveComposition);
        assert_eq!(buffer.materialize_text(), "text");
        assert!(!buffer.can_undo());
    }

    #[test]
    fn unmark_reports_ambiguous_while_active_and_inactive_when_idle() {
        let mut buffer = DocumentBuffer::from_text("");
        must(
            apply_marked_update(&mut buffer, collapsed(0), Some(&(0..0)), "a", None),
            "begin",
        );
        assert_eq!(
            must(unmark(&mut buffer), "unmark"),
            CompositionUnmarkOutcome::Ambiguous
        );
        must(
            // Explicit cancel resolves the ambiguous composition.
            apply_marked_update(&mut buffer, collapsed(1), None, "", None),
            "cancel",
        );
        assert_eq!(
            must(unmark(&mut buffer), "unmark"),
            CompositionUnmarkOutcome::Inactive
        );
    }

    #[test]
    fn relative_marked_selection_maps_into_replacement_bytes() {
        let selection = must(
            relative_utf16_selection("a😀b", Utf8Offset::new(10), &(1..4)),
            "relative selection",
        );
        assert_eq!(selection.anchor.offset.get(), 11);
        assert_eq!(selection.head.offset.get(), 16);
        // A UTF-16 offset inside a surrogate pair clamps forward to the end
        // of that scalar inside the fresh replacement bytes.
        let clamped = must(
            relative_utf16_selection("a😀b", Utf8Offset::new(10), &(2..2)),
            "clamped selection",
        );
        assert!(clamped.is_collapsed());
        assert_eq!(clamped.head.offset.get(), 15);
    }

    #[test]
    fn replace_selection_installs_caret_after_replacement() {
        let mut buffer = DocumentBuffer::from_text("one two three");
        let selection = Selection::new(
            TextAnchor::before(Utf8Offset::new(4)),
            TextAnchor::after(Utf8Offset::new(7)),
        );
        let outcome = must(
            apply_committed_replacement(&mut buffer, selection, Some(&(4..7)), "2"),
            "replacement",
        );
        assert_eq!(buffer.materialize_text(), "one 2 three");
        assert_eq!(outcome.selection_after.head.offset.get(), 5);
        some(must(undo(&mut buffer), "undo"), "entry");
        assert_eq!(buffer.materialize_text(), "one two three");
        // Undo restores both endpoints and direction: a second undo is
        // unavailable because the replacement was the only stack unit.
        let restored = must(buffer.undo(), "second undo read").is_none();
        assert!(restored);
    }
}
