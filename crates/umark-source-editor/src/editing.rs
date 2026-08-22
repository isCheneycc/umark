//! Grapheme-safe deletion through the unified transaction layer.
//!
//! Backspace and Delete always remove whole Extended Grapheme Clusters (or
//! the entire ordered selection). Every operation is one `EditTransaction`
//! — therefore exactly one history unit — and Undo restores text and
//! selection exactly. Deletion is refused while an input-method composition
//! is active; the IME owns those keys.

use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection, SourceSpan, TextEdit,
    TransactionError, Utf8Offset,
};

use crate::buffer_bridge::{BridgeError, BridgeOutcome};
use crate::grapheme::GraphemeEngine;

/// Deletes one grapheme cluster (or the whole ordered selection) before the
/// caret.
///
/// A collapsed caret at the document start is a no-op that changes nothing.
pub fn delete_backwards(
    buffer: &mut DocumentBuffer,
    selection: Selection,
) -> Result<BridgeOutcome, BridgeError> {
    let ordered = selection.ordered_span();
    let range = if ordered.is_empty() {
        let head = ordered.start().get();
        if head == 0 {
            return no_op(buffer, selection);
        }
        let snapshot = buffer.snapshot();
        let engine = GraphemeEngine::new(&snapshot);
        let head_offset = Utf8Offset::new(head);
        let at_or_before = engine
            .boundary_at_or_before(head_offset)
            .map_err(BridgeError::from)?;
        let start = if at_or_before.get() < head {
            at_or_before
        } else {
            engine
                .prev_boundary(head_offset)
                .map_err(BridgeError::from)?
                .unwrap_or(Utf8Offset::new(0))
        };
        SourceSpan::try_new(start, ordered.start())?
    } else {
        ordered
    };
    replace_span_with_nothing(buffer, selection, range)
}

/// Deletes one grapheme cluster (or the whole ordered selection) after the
/// caret.
pub fn delete_forwards(
    buffer: &mut DocumentBuffer,
    selection: Selection,
) -> Result<BridgeOutcome, BridgeError> {
    let ordered = selection.ordered_span();
    let range = if ordered.is_empty() {
        let head = ordered.start().get();
        if head >= buffer.len_bytes() {
            return no_op(buffer, selection);
        }
        let snapshot = buffer.snapshot();
        let engine = GraphemeEngine::new(&snapshot);
        let at_or_after = engine
            .boundary_at_or_after(ordered.start())
            .map_err(BridgeError::from)?;
        let end = if at_or_after.get() > ordered.start().get() {
            at_or_after
        } else {
            engine
                .next_boundary(ordered.start())
                .map_err(BridgeError::from)?
                .unwrap_or(Utf8Offset::new(buffer.len_bytes()))
        };
        SourceSpan::try_new(ordered.start(), end)?
    } else {
        ordered
    };
    replace_span_with_nothing(buffer, selection, range)
}

fn replace_span_with_nothing(
    buffer: &mut DocumentBuffer,
    selection: Selection,
    range: SourceSpan,
) -> Result<BridgeOutcome, BridgeError> {
    if buffer.composition().is_some() {
        // The platform IME owns deletion during composition; a normal delete
        // action must not interleave with marked text.
        return Err(BridgeError::Transaction(
            TransactionError::CompositionInProgress {
                operation: "grapheme deletion",
            },
        ));
    }
    let caret = Utf8Offset::new(range.start().get());
    let selection_after = Selection::collapsed_at(caret, AnchorBias::After);
    let transaction = EditTransaction::try_new(
        [TextEdit::new(range, "")],
        selection,
        selection_after,
        EditKind::Delete,
        buffer.revision(),
    )?;
    let outcome = buffer.apply_transaction(transaction)?;
    Ok(BridgeOutcome {
        revision_after: outcome.revision_after(),
        selection_after: outcome.selection_after(),
        changed: outcome.is_changed(),
        committed_to_history: outcome.is_committed_to_history(),
    })
}

fn no_op(buffer: &mut DocumentBuffer, selection: Selection) -> Result<BridgeOutcome, BridgeError> {
    Ok(BridgeOutcome {
        revision_after: buffer.revision(),
        selection_after: selection,
        changed: false,
        committed_to_history: false,
    })
}
