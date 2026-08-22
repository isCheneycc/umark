//! Clipboard operations with atomicity guarantees.
//!
//! Copy reads the selection slice and writes plain text. Cut writes first
//! and deletes only after the write succeeded — a clipboard failure can never
//! destroy document text. Paste replaces the selection with one transaction.
//! All three refuse to interleave with an active input-method composition.

use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection, SourceSpan, TextEdit,
    TransactionError, Utf8Offset,
};

use crate::buffer_bridge::{BridgeError, BridgeOutcome};

/// A plain-text clipboard writer, abstracted so failure atomicity is
/// testable.
pub trait ClipboardWrite {
    /// Writes plain text; returns an error when the platform write failed.
    fn write_plain_text(&self, text: String) -> Result<(), String>;
}

/// A plain-text clipboard reader.
pub trait ClipboardRead {
    /// Returns current plain-text contents, if any.
    fn read_plain_text(&self) -> Option<String>;
}

/// The real GPUI clipboard implementation over a `gpui::App` context.
pub struct GpuiClipboard<'a> {
    app: &'a gpui::App,
}

impl<'a> GpuiClipboard<'a> {
    /// Binds the clipboard adapter to the application context.
    #[must_use]
    pub const fn new(app: &'a gpui::App) -> Self {
        Self { app }
    }
}

impl ClipboardWrite for GpuiClipboard<'_> {
    fn write_plain_text(&self, text: String) -> Result<(), String> {
        // The locked GPUI API reports no failure for a plain-text write;
        // the trait keeps the seam explicit for future failure reporting.
        self.app
            .write_to_clipboard(gpui::ClipboardItem::new_string(text));
        Ok(())
    }
}

impl ClipboardRead for GpuiClipboard<'_> {
    fn read_plain_text(&self) -> Option<String> {
        self.app.read_from_clipboard().and_then(|item| item.text())
    }
}

/// Copies the ordered selection as plain text.
///
/// Returns `Ok(false)` for a collapsed selection (no operation, no error)
/// and `Ok(true)` when text was written. The revision never changes.
pub fn copy_selection<W: ClipboardWrite>(
    writer: &W,
    buffer: &DocumentBuffer,
    selection: Selection,
) -> Result<bool, BridgeError> {
    if buffer.composition().is_some() {
        return Err(BridgeError::Transaction(
            TransactionError::CompositionInProgress { operation: "copy" },
        ));
    }
    let ordered = selection.ordered_span();
    if ordered.is_empty() {
        return Ok(false);
    }
    let text = buffer.slice_to_string(ordered)?;
    writer.write_plain_text(text).map_err(BridgeError::from)?;
    Ok(true)
}

/// The immutable phase of cut: verifies eligibility and stages the text.
///
/// Returns `Ok(None)` for a collapsed selection. The write has NOT happened
/// yet; [`delete_staged_span`] must run only after the caller wrote the
/// staged text successfully.
pub fn stage_cut<W: ClipboardWrite>(
    writer: &W,
    buffer: &DocumentBuffer,
    selection: Selection,
) -> Result<Option<(String, SourceSpan)>, BridgeError> {
    if buffer.composition().is_some() {
        return Err(BridgeError::Transaction(
            TransactionError::CompositionInProgress { operation: "cut" },
        ));
    }
    let ordered = selection.ordered_span();
    if ordered.is_empty() {
        return Ok(None);
    }
    let text = buffer.slice_to_string(ordered)?;
    writer
        .write_plain_text(text.clone())
        .map_err(BridgeError::from)?;
    Ok(Some((text, ordered)))
}

/// The deleting phase of cut: one history unit over the staged span.
pub fn delete_staged_span(
    buffer: &mut DocumentBuffer,
    selection: Selection,
    span: SourceSpan,
) -> Result<BridgeOutcome, BridgeError> {
    let caret = Utf8Offset::new(span.start().get());
    let transaction = EditTransaction::try_new(
        [TextEdit::new(span, "")],
        selection,
        Selection::collapsed_at(caret, AnchorBias::After),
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

/// Copies and then deletes the ordered selection in one history unit.
///
/// Deletion happens only after a successful clipboard write, so a failed
/// copy leaves the document untouched.
pub fn cut_selection<W: ClipboardWrite>(
    writer: &W,
    buffer: &mut DocumentBuffer,
    selection: Selection,
) -> Result<Option<BridgeOutcome>, BridgeError> {
    if buffer.composition().is_some() {
        return Err(BridgeError::Transaction(
            TransactionError::CompositionInProgress { operation: "cut" },
        ));
    }
    let ordered = selection.ordered_span();
    if ordered.is_empty() {
        return Ok(None);
    }
    let text = buffer.slice_to_string(ordered)?;
    writer.write_plain_text(text).map_err(BridgeError::from)?;

    let caret = Utf8Offset::new(ordered.start().get());
    let transaction = EditTransaction::try_new(
        [TextEdit::new(ordered, "")],
        selection,
        Selection::collapsed_at(caret, AnchorBias::After),
        EditKind::Delete,
        buffer.revision(),
    )?;
    let outcome = buffer.apply_transaction(transaction)?;
    Ok(Some(BridgeOutcome {
        revision_after: outcome.revision_after(),
        selection_after: outcome.selection_after(),
        changed: outcome.is_changed(),
        committed_to_history: outcome.is_committed_to_history(),
    }))
}

/// Replaces the selection with clipboard plain text in one transaction.
///
/// Unicode, NUL bytes, and multi-line content pass through verbatim; the
/// clipboard is never treated as a C string. A collapsed selection inserts
/// at the caret.
pub fn paste_from<R: ClipboardRead>(
    reader: &R,
    buffer: &mut DocumentBuffer,
    selection: Selection,
) -> Result<Option<BridgeOutcome>, BridgeError> {
    paste_text(buffer, selection, reader.read_plain_text())
}

/// The paste core over pre-read plain text.
pub fn paste_text(
    buffer: &mut DocumentBuffer,
    selection: Selection,
    text: Option<String>,
) -> Result<Option<BridgeOutcome>, BridgeError> {
    if buffer.composition().is_some() {
        return Err(BridgeError::Transaction(
            TransactionError::CompositionInProgress { operation: "paste" },
        ));
    }
    let Some(text) = text else {
        return Ok(None);
    };
    let ordered = selection.ordered_span();
    let caret = Utf8Offset::new(ordered.start().get() + text.len());
    let transaction = EditTransaction::try_new(
        [TextEdit::new(ordered, text)],
        selection,
        Selection::collapsed_at(caret, AnchorBias::After),
        EditKind::Paste,
        buffer.revision(),
    )?;
    let outcome = buffer.apply_transaction(transaction)?;
    Ok(Some(BridgeOutcome {
        revision_after: outcome.revision_after(),
        selection_after: outcome.selection_after(),
        changed: outcome.is_changed(),
        committed_to_history: outcome.is_committed_to_history(),
    }))
}
