//! Rope-backed document storage and immutable snapshots.

use std::fmt;
use std::sync::Arc;

use ropey::{Rope, RopeSlice};

use crate::anchor::{AnchorTransform, TextAnchor};
use crate::encoding::DocumentMetadata;
use crate::file_io::{FileRevision, LoadedDocument};
use crate::line_ending::LineEnding;
use crate::offset::{
    CharOffset, DocumentError, LineIndex, OffsetEncoding, Utf8Offset, Utf16Offset,
};
use crate::selection::Selection;
use crate::span::SourceSpan;
use crate::transaction::{
    AppliedEdit, AppliedTransaction, CompositionTransaction, CompositionUnmarkOutcome, EditKind,
    EditTransaction, HistoryDirection, HistoryOutcome, HistoryOutcomeParts, TextEdit,
    TransactionError, TransactionOutcome, TransactionOutcomeParts, TransientEdit,
};
use crate::undo::{DocumentSavePoint, HistoryEntry, UndoHistory};

/// Opaque process-local identity shared by one committed document lifecycle.
///
/// This identity distinguishes independent document sessions whose numeric
/// revisions may coincide. It is neither persisted nor derived from document
/// text, and callers cannot construct or inspect its underlying value.
#[derive(Clone)]
pub struct DocumentIdentity(Arc<()>);

impl DocumentIdentity {
    fn from_shared(identity: &Arc<()>) -> Self {
        Self(Arc::clone(identity))
    }
}

/// Opaque authority for one frozen first-save attachment migration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InternalMigrationToken {
    document_identity: DocumentIdentity,
    generation: u64,
}

struct InternalMigrationState {
    generation: u64,
    rope_before: Rope,
}

impl fmt::Debug for DocumentIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DocumentIdentity(..)")
    }
}

impl PartialEq for DocumentIdentity {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for DocumentIdentity {}

/// A monotonically increasing version of a document's text.
///
/// Revision zero identifies newly constructed documents. A revision changes
/// exactly once for each successful primitive mutation or accepted external
/// reload, and never wraps.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DocumentRevision(u64);

impl DocumentRevision {
    /// The revision assigned to a newly constructed document.
    pub const INITIAL: Self = Self(0);

    /// Returns the numeric revision value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    pub(crate) const fn from_raw(value: u64) -> Self {
        Self(value)
    }

    fn checked_next(self) -> Result<Self, DocumentError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or(DocumentError::RevisionExhausted { current: self.0 })
    }

    fn checked_advance(self, steps: u64) -> Result<Self, DocumentError> {
        self.0
            .checked_add(steps)
            .map(Self)
            .ok_or(DocumentError::RevisionExhausted { current: self.0 })
    }
}

/// Result metadata for an explicit replacement from a freshly loaded file.
///
/// Reload is a document-lifecycle boundary rather than a user edit. The
/// returned selection is a best-effort projection into the new committed
/// text, and the exact file revision lets the caller update its persistence
/// precondition without sampling the file again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentReloadOutcome {
    revision_before: DocumentRevision,
    revision_after: DocumentRevision,
    file_revision: FileRevision,
    selection_suggestion: Selection,
}

impl DocumentReloadOutcome {
    /// Returns the live document revision before reload.
    #[must_use]
    pub const fn revision_before(self) -> DocumentRevision {
        self.revision_before
    }

    /// Returns the live document revision after reload.
    #[must_use]
    pub const fn revision_after(self) -> DocumentRevision {
        self.revision_after
    }

    /// Returns the exact physical revision of the loaded file.
    #[must_use]
    pub const fn file_revision(self) -> FileRevision {
        self.file_revision
    }

    /// Returns a directional selection projected into the reloaded text.
    #[must_use]
    pub const fn selection_suggestion(self) -> Selection {
        self.selection_suggestion
    }
}

/// The result of a crate-internal primitive text replacement.
///
/// Step 4C consumes this value while building the public transaction layer.
/// It intentionally remains crate-private so callers cannot bypass that
/// transaction layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PrimitiveEditOutcome {
    changed: bool,
    before_revision: DocumentRevision,
    after_revision: DocumentRevision,
}

#[cfg_attr(
    not(test),
    allow(dead_code, reason = "Step 4C will consume the primitive edit result")
)]
impl PrimitiveEditOutcome {
    const fn unchanged(revision: DocumentRevision) -> Self {
        Self {
            changed: false,
            before_revision: revision,
            after_revision: revision,
        }
    }

    const fn changed(before_revision: DocumentRevision, after_revision: DocumentRevision) -> Self {
        Self {
            changed: true,
            before_revision,
            after_revision,
        }
    }

    /// Reports whether the replacement changed the document text.
    pub(crate) const fn is_changed(self) -> bool {
        self.changed
    }

    /// Returns the revision observed before the replacement.
    pub(crate) const fn before_revision(self) -> DocumentRevision {
        self.before_revision
    }

    /// Returns the revision after the replacement.
    pub(crate) const fn after_revision(self) -> DocumentRevision {
        self.after_revision
    }
}

/// Mutable UTF-8 document text backed by a private Ropey rope.
///
/// Ropey is an implementation detail: all positions crossing this API are
/// typed Umark offsets, and no Ropey type appears in a public signature.
pub struct DocumentBuffer {
    rope: Rope,
    revision: DocumentRevision,
    metadata: DocumentMetadata,
    history: UndoHistory,
    saved_state: DocumentSavePoint,
    composition: Option<CompositionTransaction>,
    internal_migration_generation: u64,
    internal_migration: Option<InternalMigrationState>,
}

impl Default for DocumentBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentBuffer {
    /// Creates an empty UTF-8 document with default metadata.
    #[must_use]
    pub fn new() -> Self {
        Self::from_text("")
    }

    /// Creates a document containing `text` without normalization.
    ///
    /// CR, LF, CRLF, trailing line endings, and in-text U+FEFF characters are
    /// retained exactly as supplied.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        Self::from_text_with_metadata(text, DocumentMetadata::default())
    }

    /// Creates a document containing `text` and the supplied metadata.
    ///
    /// Metadata describes the source and future insertion preference; it does
    /// not transform the text. The file I/O boundary strips only a physical
    /// leading UTF-8 BOM before calling this constructor.
    #[must_use]
    pub fn from_text_with_metadata(text: &str, metadata: DocumentMetadata) -> Self {
        let history = UndoHistory::new();
        let saved_state = history.save_point();
        Self {
            rope: Rope::from_str(text),
            revision: DocumentRevision::INITIAL,
            metadata,
            history,
            saved_state,
            composition: None,
            internal_migration_generation: 0,
            internal_migration: None,
        }
    }

    pub(crate) fn from_recovered_text_with_metadata(
        text: &str,
        metadata: DocumentMetadata,
    ) -> Result<Self, TransactionError> {
        let mut document = Self::from_text_with_metadata(text, metadata);
        document.history.mark_current_state_unsaved()?;
        Ok(document)
    }

    /// Reports whether the document has no text bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// Returns the UTF-8 byte length.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Returns the Unicode scalar-value count used by Ropey's char indexing.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Returns the length in UTF-16 code units.
    #[must_use]
    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    /// Returns Ropey's real line count.
    ///
    /// Empty documents contain one empty line. A document ending in a line
    /// break contains a final empty line.
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Returns the current document revision.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    /// Returns the document metadata.
    #[must_use]
    pub const fn metadata(&self) -> DocumentMetadata {
        self.metadata
    }

    /// Returns the preferred line ending for future insertions.
    #[must_use]
    pub const fn preferred_line_ending(&self) -> LineEnding {
        self.metadata.preferred_line_ending()
    }

    /// Iterates over borrowed Ropey storage chunks without materializing the
    /// complete document.
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.rope.chunks()
    }

    /// Returns the storage chunk containing `offset`, with its start offset.
    ///
    /// This is the narrow, renderer-neutral chunk access required by
    /// bounded-context consumers such as grapheme cursors. It never
    /// materializes text and exposes no Ropey type. An `offset` equal to the
    /// document length resolves to the final chunk.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::OffsetOutOfBounds`] when `offset` exceeds the
    /// document length.
    pub fn chunk_at_utf8(&self, offset: Utf8Offset) -> Result<(&str, Utf8Offset), DocumentError> {
        chunk_at_utf8(&self.rope, offset)
    }

    /// Returns the chunk beginning exactly at `offset`, if one exists.
    ///
    /// Callers pass the end of a previously consumed chunk to walk forward in
    /// O(log N) per step. Returns `None` at or past the document end.
    pub fn chunk_beginning_at_utf8(&self, offset: Utf8Offset) -> Option<(&str, Utf8Offset)> {
        chunk_beginning_at_utf8(&self.rope, offset)
    }

    /// Allocates and returns the complete document text.
    ///
    /// This is O(n), allocates a full `String`, and must not be used for each
    /// keystroke, layout, or render. It is intended for background parsing,
    /// debugging, tests, and explicit export boundaries.
    #[must_use]
    pub fn materialize_text(&self) -> String {
        materialize_rope(&self.rope)
    }

    /// Allocates the text in the half-open UTF-8 byte `span`.
    pub fn slice_to_string(&self, span: SourceSpan) -> Result<String, DocumentError> {
        slice_to_string(&self.rope, span)
    }

    /// Allocates one line, including its line ending when present.
    pub fn line_to_string(&self, line: LineIndex) -> Result<String, DocumentError> {
        let span = line_span(&self.rope, line)?;
        slice_to_string(&self.rope, span)
    }

    /// Creates a cheap immutable snapshot that initially shares Ropey storage.
    ///
    /// A snapshot captured while input-method composition is active reflects
    /// the visible marked text, but persistence APIs reject it because those
    /// bytes are not committed document state. Use [`Self::committed_snapshot`]
    /// for background parsing and recovery, or [`Self::snapshot_for_save`] for
    /// a durable file save.
    #[must_use]
    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            rope: self.rope.clone(),
            revision: self.revision,
            metadata: self.metadata,
            contains_only_committed_text: self.composition.is_none(),
            document_identity: DocumentIdentity::from_shared(self.history.document_identity()),
        }
    }

    /// Converts an exact UTF-8 byte boundary to a char offset.
    pub fn utf8_to_char(&self, offset: Utf8Offset) -> Result<CharOffset, DocumentError> {
        utf8_to_char(&self.rope, offset)
    }

    /// Converts a char offset to its UTF-8 byte boundary.
    pub fn char_to_utf8(&self, offset: CharOffset) -> Result<Utf8Offset, DocumentError> {
        char_to_utf8(&self.rope, offset)
    }

    /// Converts a char offset to its UTF-16 code-unit boundary.
    pub fn char_to_utf16(&self, offset: CharOffset) -> Result<Utf16Offset, DocumentError> {
        char_to_utf16(&self.rope, offset)
    }

    /// Converts an exact UTF-16 code-unit boundary to a char offset.
    pub fn utf16_to_char(&self, offset: Utf16Offset) -> Result<CharOffset, DocumentError> {
        utf16_to_char(&self.rope, offset)
    }

    /// Converts an exact UTF-8 byte boundary to a UTF-16 boundary.
    pub fn utf8_to_utf16(&self, offset: Utf8Offset) -> Result<Utf16Offset, DocumentError> {
        utf8_to_utf16(&self.rope, offset)
    }

    /// Converts an exact UTF-16 code-unit boundary to a UTF-8 boundary.
    pub fn utf16_to_utf8(&self, offset: Utf16Offset) -> Result<Utf8Offset, DocumentError> {
        utf16_to_utf8(&self.rope, offset)
    }

    /// Returns the real line containing an exact UTF-8 byte boundary.
    pub fn utf8_to_line(&self, offset: Utf8Offset) -> Result<LineIndex, DocumentError> {
        utf8_to_line(&self.rope, offset)
    }

    /// Returns the real line containing a char boundary.
    pub fn char_to_line(&self, offset: CharOffset) -> Result<LineIndex, DocumentError> {
        char_to_line(&self.rope, offset)
    }

    /// Returns the UTF-8 byte offset at the start of a real line.
    pub fn line_start_utf8(&self, line: LineIndex) -> Result<Utf8Offset, DocumentError> {
        line_start_utf8(&self.rope, line)
    }

    /// Returns the char offset at the start of a real line.
    pub fn line_start_char(&self, line: LineIndex) -> Result<CharOffset, DocumentError> {
        line_start_char(&self.rope, line)
    }

    /// Returns a line's half-open UTF-8 span, including its line ending.
    pub fn line_span(&self, line: LineIndex) -> Result<SourceSpan, DocumentError> {
        line_span(&self.rope, line)
    }

    /// Returns a line's half-open UTF-8 span without LF, CRLF, or CR.
    pub fn line_content_span(&self, line: LineIndex) -> Result<SourceSpan, DocumentError> {
        line_content_span(&self.rope, line)
    }

    /// Returns read-only undo/redo availability and stack-unit counts.
    #[must_use]
    pub const fn undo_history(&self) -> &UndoHistory {
        &self.history
    }

    /// Reports whether a committed edit can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Reports whether a reverted edit can be redone.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Reports whether committed content differs from the current save point.
    ///
    /// Revision numbers are deliberately not used for this decision: replay
    /// and cancelled composition can advance a revision while returning to
    /// the exact saved content state.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty(&self.saved_state)
    }

    /// Returns the save point against which [`Self::is_dirty`] is evaluated.
    #[must_use]
    pub fn save_point(&self) -> DocumentSavePoint {
        self.saved_state.clone()
    }

    /// Captures committed bytes and their exact save candidate together.
    ///
    /// A background writer must retain the returned candidate and pass it to
    /// [`Self::acknowledge_saved`] only after those snapshot bytes are safely
    /// stored. If editing continues during I/O, acknowledging the older point
    /// leaves the newer document dirty. Capture immediately closes the current
    /// transaction group so Undo can always return to the candidate state if
    /// the write succeeds later.
    ///
    /// # Errors
    ///
    /// Returns [`TransactionError::CompositionInProgress`] while marked text
    /// is active, so transient bytes cannot enter a file write.
    pub fn snapshot_for_save(
        &mut self,
    ) -> Result<(DocumentSnapshot, DocumentSavePoint), TransactionError> {
        self.ensure_no_composition("capture save snapshot")?;
        let snapshot = self.snapshot();
        let point = self.history.save_point();
        self.history.break_grouping();
        Ok((snapshot, point))
    }

    /// Acknowledges that one previously captured save candidate reached
    /// durable storage.
    ///
    /// This never samples the document's current state. A candidate captured
    /// before later edits therefore cannot incorrectly mark those edits clean.
    ///
    /// # Errors
    ///
    /// Returns [`TransactionError::SavePointDocumentMismatch`] when the point
    /// came from another document.
    pub fn acknowledge_saved(&mut self, point: &DocumentSavePoint) -> Result<(), TransactionError> {
        self.history.validate_save_point(point)?;
        self.saved_state = point.clone();
        self.history.break_grouping();
        Ok(())
    }

    /// Applies an internal-URI replacement as a frozen, reversible save
    /// candidate without adding it to user Undo history.
    ///
    /// Ordinary editing, Undo, Redo, and composition remain blocked until the
    /// caller either commits the candidate after a durable save or rolls it
    /// back after failure. Commit deliberately establishes the migrated bytes
    /// as a new clean history baseline so Undo can never resurrect deleted
    /// temporary URIs.
    pub fn begin_internal_migration(
        &mut self,
        transaction: EditTransaction,
    ) -> Result<(InternalMigrationToken, TransactionOutcome), TransactionError> {
        self.ensure_no_composition("begin attachment migration")?;
        if self.internal_migration.is_some() {
            return Err(TransactionError::InternalMigrationAlreadyActive);
        }
        let parts = transaction.into_parts();
        self.ensure_revision(parts.expected_revision)?;
        validate_selection(&self.rope, parts.selection_before)?;
        let revision_before = self.revision;
        let applied_edits = prepare_applied_edits(&self.rope, parts.edits, parts.original_indices)?;
        if applied_edits.is_empty() {
            return Err(TransactionError::InternalMigrationNoChanges);
        }
        let (candidate, revision_after) =
            apply_forward_edits(&self.rope, self.revision, &applied_edits)?;
        validate_selection(&candidate, parts.selection_after)?;
        let generation = self.internal_migration_generation.checked_add(1).ok_or(
            TransactionError::IdentifierExhausted {
                identifier: "internal attachment migration",
                current: self.internal_migration_generation,
            },
        )?;
        let changed_edit_count = applied_edits.len();
        let anchor_transform = AnchorTransform::from_replacements(
            applied_edits
                .iter()
                .rev()
                .map(|edit| (edit.before_range(), edit.inserted_text().len())),
        );
        self.internal_migration_generation = generation;
        self.internal_migration = Some(InternalMigrationState {
            generation,
            rope_before: self.rope.clone(),
        });
        self.rope = candidate;
        self.revision = revision_after;
        let token = InternalMigrationToken {
            document_identity: DocumentIdentity::from_shared(self.history.document_identity()),
            generation,
        };
        Ok((
            token,
            TransactionOutcome::new(TransactionOutcomeParts {
                changed: true,
                committed_to_history: false,
                changed_edit_count,
                revision_before,
                revision_after,
                selection_before: parts.selection_before,
                selection_after: parts.selection_after,
                anchor_transform,
            }),
        ))
    }

    /// Commits the active migration as a clean history baseline after its
    /// exact save candidate reaches durable storage.
    pub fn commit_internal_migration(
        &mut self,
        token: &InternalMigrationToken,
    ) -> Result<(), TransactionError> {
        self.validate_internal_migration_token(token)?;
        let history = UndoHistory::new();
        self.saved_state = history.save_point();
        self.history = history;
        self.internal_migration = None;
        Ok(())
    }

    /// Restores the exact pre-migration bytes and history after save failure.
    /// The document revision still advances so no ticket for either temporary
    /// candidate can be accepted later.
    pub fn rollback_internal_migration(
        &mut self,
        token: &InternalMigrationToken,
    ) -> Result<(), TransactionError> {
        self.validate_internal_migration_token(token)?;
        let revision = self.revision.checked_next()?;
        let state = self
            .internal_migration
            .take()
            .ok_or(TransactionError::NoActiveInternalMigration)?;
        self.rope = state.rope_before;
        self.revision = revision;
        Ok(())
    }

    /// Returns the active composition state, when marked text is present.
    #[must_use]
    pub const fn composition(&self) -> Option<&CompositionTransaction> {
        self.composition.as_ref()
    }

    /// Records an unmark signal without guessing commit or cancellation.
    ///
    /// An active composition remains active and is reported as ambiguous.
    /// Only [`Self::commit_composition`], [`Self::cancel_composition`], or an
    /// empty marked-text update may resolve it.
    ///
    /// # Errors
    ///
    /// Returns [`TransactionError::StaleRevision`] when the platform signal
    /// was prepared against older marked text.
    pub fn unmark_composition(
        &self,
        expected_revision: DocumentRevision,
    ) -> Result<CompositionUnmarkOutcome, TransactionError> {
        self.ensure_revision(expected_revision)?;
        Ok(if self.composition.is_some() {
            CompositionUnmarkOutcome::Ambiguous
        } else {
            CompositionUnmarkOutcome::Inactive
        })
    }

    /// Creates a snapshot only when the rope contains committed content.
    ///
    /// Background Markdown parsing and autosave should use this boundary, not
    /// [`Self::snapshot`], so transient input-method text cannot be published
    /// as a committed document state.
    ///
    /// # Errors
    ///
    /// Returns [`TransactionError::CompositionInProgress`] while marked text
    /// is active.
    pub fn committed_snapshot(&self) -> Result<DocumentSnapshot, TransactionError> {
        self.ensure_no_composition("create committed snapshot")?;
        Ok(self.snapshot())
    }

    /// Atomically replaces this document with freshly loaded committed bytes.
    ///
    /// This is the narrow external-reload boundary. It keeps the same
    /// `DocumentBuffer` allocation while replacing text and metadata, clearing
    /// composition and Undo/Redo, and establishing the loaded state as clean.
    /// Reload never creates a user Undo entry. Even byte-identical explicit
    /// reloads advance the document revision once and replace the process-local
    /// document identity so stale parse, save, and Recovery candidates cannot
    /// be acknowledged against the new lifecycle.
    ///
    /// `selection_before` is projected without materializing text: each anchor
    /// retains its bias and direction, is capped at the new EOF, and, when it
    /// lands inside a multi-byte scalar, moves to that scalar's preceding UTF-8
    /// boundary.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::CompositionInProgress`] while either the live
    /// document or the loaded replacement contains transient marked text.
    /// Returns [`DocumentError::RevisionExhausted`] without changing any live
    /// document state when the next revision cannot be represented.
    pub fn reload_from_loaded_document(
        &mut self,
        loaded: LoadedDocument,
        selection_before: Selection,
    ) -> Result<DocumentReloadOutcome, DocumentError> {
        if self.internal_migration.is_some() {
            return Err(DocumentError::CompositionInProgress {
                operation: "reload during attachment migration",
            });
        }
        if self.composition.is_some() || loaded.document().composition().is_some() {
            return Err(DocumentError::CompositionInProgress {
                operation: "reload from disk",
            });
        }
        let revision_before = self.revision;
        let revision_after = revision_before.checked_next()?;
        let history = UndoHistory::new();
        let saved_state = history.save_point();
        let (loaded_document, file_revision) = loaded.into_parts();
        let selection = clamp_selection_to_rope(&loaded_document.rope, selection_before);
        let DocumentBuffer { rope, metadata, .. } = loaded_document;

        self.rope = rope;
        self.revision = revision_after;
        self.metadata = metadata;
        self.history = history;
        self.saved_state = saved_state;
        self.composition = None;

        Ok(DocumentReloadOutcome {
            revision_before,
            revision_after,
            file_revision,
            selection_suggestion: selection,
        })
    }

    /// Begins an input-method composition with one transient marked-text edit.
    ///
    /// The affected original fragment and full directional selection are
    /// retained without entering undo history. A changed update reserves
    /// enough revision space for an explicit commit or cancel. An empty
    /// no-active marked-text callback is an explicit ignored no-op.
    ///
    /// # Errors
    ///
    /// Returns an error for an existing composition, a stale revision,
    /// invalid UTF-8 range or selection, or insufficient revision space. No
    /// error changes document state.
    pub fn begin_composition(
        &mut self,
        edit: TransientEdit,
        selection_before: Selection,
    ) -> Result<TransactionOutcome, TransactionError> {
        self.ensure_no_internal_migration("begin input-method composition")?;
        if self.composition.is_some() {
            return Err(TransactionError::CompositionAlreadyActive);
        }

        let (edit, selection_after, expected_revision) = edit.into_parts();
        self.ensure_revision(expected_revision)?;
        validate_selection(&self.rope, selection_before)?;
        if edit.replacement().is_empty() {
            return Ok(TransactionOutcome::new(TransactionOutcomeParts {
                changed: false,
                committed_to_history: false,
                changed_edit_count: 0,
                revision_before: self.revision,
                revision_after: self.revision,
                selection_before,
                selection_after: selection_before,
                anchor_transform: AnchorTransform::identity(),
            }));
        }
        let range = edit.range();
        let original_text = slice_to_string(&self.rope, range)?;
        let replacement_len = edit.replacement_len_bytes();
        let current_end = range.start().get().checked_add(replacement_len).ok_or(
            TransactionError::CoordinateOverflow {
                range,
                replacement_len_bytes: replacement_len,
            },
        )?;
        let current_range = SourceSpan::try_new(range.start(), Utf8Offset::new(current_end))?;
        if original_text != edit.replacement() {
            self.revision.checked_advance(2)?;
        }

        let revision_before = self.revision;
        let (_, current_text) = edit.into_parts();
        let (candidate, outcome) =
            replaced_rope_candidate(&self.rope, self.revision, range, &current_text)?;
        validate_selection(&candidate, selection_after)?;
        let revision_after = outcome.after_revision();
        let composition = CompositionTransaction::begin(
            range,
            original_text,
            current_range,
            current_text,
            selection_before,
            selection_after,
            revision_before,
            revision_after,
        );

        self.rope = candidate;
        self.revision = revision_after;
        self.composition = Some(composition);
        Ok(TransactionOutcome::new(TransactionOutcomeParts {
            changed: outcome.is_changed(),
            committed_to_history: false,
            changed_edit_count: usize::from(outcome.is_changed()),
            revision_before,
            revision_after,
            selection_before,
            selection_after,
            anchor_transform: anchor_transform_for_primitive(outcome, range, replacement_len),
        }))
    }

    /// Replaces the current marked range without committing undo history.
    /// An empty marked-text update cancels an active composition; without an
    /// active composition it is an ignored no-op. This preserves the verified
    /// macOS input-state behavior without making empty text a committed edit.
    ///
    /// # Errors
    ///
    /// The request must target the exact active marked span and current
    /// revision. Failures are atomic and leave the active composition intact.
    pub fn update_composition(
        &mut self,
        edit: TransientEdit,
    ) -> Result<TransactionOutcome, TransactionError> {
        let (edit, selection_after, expected_revision) = edit.into_parts();
        self.ensure_revision(expected_revision)?;
        if edit.replacement().is_empty() {
            if self.composition.is_some() {
                return self.cancel_composition(expected_revision);
            }
            validate_selection(&self.rope, selection_after)?;
            return Ok(TransactionOutcome::new(TransactionOutcomeParts {
                changed: false,
                committed_to_history: false,
                changed_edit_count: 0,
                revision_before: self.revision,
                revision_after: self.revision,
                selection_before: selection_after,
                selection_after,
                anchor_transform: AnchorTransform::identity(),
            }));
        }
        let composition = self
            .composition
            .as_ref()
            .ok_or(TransactionError::NoActiveComposition)?;
        let range = edit.range();
        if range != composition.current_range() {
            return Err(TransactionError::CompositionRangeMismatch {
                active: composition.current_range(),
                requested: range,
            });
        }
        ensure_fragment(&self.rope, range, composition.current_text(), 0)?;
        let selection_before = composition.selection_current();
        let replacement_len = edit.replacement_len_bytes();
        let current_end = range.start().get().checked_add(replacement_len).ok_or(
            TransactionError::CoordinateOverflow {
                range,
                replacement_len_bytes: replacement_len,
            },
        )?;
        let current_range = SourceSpan::try_new(range.start(), Utf8Offset::new(current_end))?;
        if composition.current_text() != edit.replacement() {
            self.revision.checked_advance(2)?;
        }

        let revision_before = self.revision;
        let (_, current_text) = edit.into_parts();
        let (candidate, outcome) =
            replaced_rope_candidate(&self.rope, self.revision, range, &current_text)?;
        validate_selection(&candidate, selection_after)?;
        let revision_after = outcome.after_revision();

        let composition = self
            .composition
            .as_mut()
            .ok_or(TransactionError::NoActiveComposition)?;
        composition.update(current_range, current_text, selection_after, revision_after);
        self.rope = candidate;
        self.revision = revision_after;
        Ok(TransactionOutcome::new(TransactionOutcomeParts {
            changed: outcome.is_changed(),
            committed_to_history: false,
            changed_edit_count: usize::from(outcome.is_changed()),
            revision_before,
            revision_after,
            selection_before,
            selection_after,
            anchor_transform: anchor_transform_for_primitive(outcome, range, replacement_len),
        }))
    }

    /// Commits the active composition as one original-to-final transaction.
    ///
    /// All prior marked-text updates remain transient. If final committed text
    /// differs from the original fragment, exactly one history transaction is
    /// recorded even when the final marked update already installed those
    /// bytes. Returning to the original bytes creates no history and preserves
    /// redo.
    ///
    /// # Errors
    ///
    /// The final edit must target the exact current marked range and revision.
    /// Validation, content-state allocation, and candidate mutation complete
    /// before visible document state changes.
    pub fn commit_composition(
        &mut self,
        edit: TransientEdit,
    ) -> Result<TransactionOutcome, TransactionError> {
        let (edit, selection_after, expected_revision) = edit.into_parts();
        self.ensure_revision(expected_revision)?;
        let composition = self
            .composition
            .as_ref()
            .ok_or(TransactionError::NoActiveComposition)?;
        let range = edit.range();
        if range != composition.current_range() {
            return Err(TransactionError::CompositionRangeMismatch {
                active: composition.current_range(),
                requested: range,
            });
        }
        ensure_fragment(&self.rope, range, composition.current_text(), 0)?;
        let selection_before = composition.selection_current();
        let original_range = composition.original_range();
        let final_len = edit.replacement_len_bytes();
        let final_end = original_range.start().get().checked_add(final_len).ok_or(
            TransactionError::CoordinateOverflow {
                range: original_range,
                replacement_len_bytes: final_len,
            },
        )?;
        let final_range = SourceSpan::try_new(original_range.start(), Utf8Offset::new(final_end))?;
        let net_changed = composition.original_text() != edit.replacement();
        let revision_before = self.revision;
        let (_, final_text) = edit.into_parts();
        let (candidate, primitive) =
            replaced_rope_candidate(&self.rope, self.revision, range, &final_text)?;
        validate_selection(&candidate, selection_after)?;
        let revision_after = primitive.after_revision();

        if !net_changed {
            self.rope = candidate;
            self.revision = revision_after;
            self.composition = None;
            return Ok(TransactionOutcome::new(TransactionOutcomeParts {
                changed: primitive.is_changed(),
                committed_to_history: false,
                changed_edit_count: usize::from(primitive.is_changed()),
                revision_before,
                revision_after,
                selection_before,
                selection_after,
                anchor_transform: anchor_transform_for_primitive(primitive, range, final_len),
            }));
        }

        let state_before = self.history.current_state();
        let state_after = self.history.allocate_state()?;
        let composition = self
            .composition
            .take()
            .ok_or(TransactionError::NoActiveComposition)?;
        let composition = composition.into_parts();
        let applied_edit = AppliedEdit::new(
            composition.original_range,
            final_range,
            composition.original_text,
            final_text,
            0,
        );
        let applied = AppliedTransaction::new(
            vec![applied_edit].into_boxed_slice(),
            composition.selection_before,
            selection_after,
            EditKind::CompositionCommit,
            None,
            state_before,
            state_after,
        );
        self.history.record_new(applied)?;
        self.rope = candidate;
        self.revision = revision_after;

        Ok(TransactionOutcome::new(TransactionOutcomeParts {
            changed: primitive.is_changed(),
            committed_to_history: true,
            changed_edit_count: usize::from(primitive.is_changed()),
            revision_before,
            revision_after,
            selection_before,
            selection_after,
            anchor_transform: anchor_transform_for_primitive(primitive, range, final_len),
        }))
    }

    /// Cancels marked text, restoring the exact original fragment and
    /// selection without adding or clearing history.
    ///
    /// # Errors
    ///
    /// Returns an error for a stale revision, missing composition, mismatched
    /// live fragment, or exhausted revision. Failure preserves the active
    /// composition and every document state field.
    pub fn cancel_composition(
        &mut self,
        expected_revision: DocumentRevision,
    ) -> Result<TransactionOutcome, TransactionError> {
        self.ensure_revision(expected_revision)?;
        let composition = self
            .composition
            .as_ref()
            .ok_or(TransactionError::NoActiveComposition)?;
        ensure_fragment(
            &self.rope,
            composition.current_range(),
            composition.current_text(),
            0,
        )?;
        let selection_before = composition.selection_current();
        let selection_after = composition.selection_before();
        let current_range = composition.current_range();
        let replacement_len = composition.original_text().len();
        let revision_before = self.revision;
        let (candidate, outcome) = replaced_rope_candidate(
            &self.rope,
            self.revision,
            current_range,
            composition.original_text(),
        )?;
        validate_selection(&candidate, selection_after)?;

        self.rope = candidate;
        self.revision = outcome.after_revision();
        self.composition = None;
        Ok(TransactionOutcome::new(TransactionOutcomeParts {
            changed: outcome.is_changed(),
            committed_to_history: false,
            changed_edit_count: usize::from(outcome.is_changed()),
            revision_before,
            revision_after: outcome.after_revision(),
            selection_before,
            selection_after,
            anchor_transform: anchor_transform_for_primitive(
                outcome,
                current_range,
                replacement_len,
            ),
        }))
    }

    /// Applies one revision-guarded, non-overlapping edit transaction.
    ///
    /// Every range is interpreted in the document coordinates that existed at
    /// `transaction.expected_revision()`. The complete operation is validated
    /// and applied to a shared Rope candidate before document state or history
    /// changes. Changed edits are replayed from right to left, so callers may
    /// submit them in any order without rebasing later coordinates.
    ///
    /// # Errors
    ///
    /// Returns a [`TransactionError`] for stale revisions, invalid UTF-8
    /// boundaries, invalid selections, history state mismatch, revision or
    /// content-state exhaustion, or an active input-method composition. Every
    /// error leaves text, revision, dirty state, and both history stacks
    /// unchanged.
    pub fn apply_transaction(
        &mut self,
        transaction: EditTransaction,
    ) -> Result<TransactionOutcome, TransactionError> {
        self.ensure_no_composition("apply transaction")?;
        self.ensure_no_internal_migration("apply transaction")?;
        let parts = transaction.into_parts();
        self.ensure_revision(parts.expected_revision)?;
        validate_selection(&self.rope, parts.selection_before)?;

        let revision_before = self.revision;
        let applied_edits = prepare_applied_edits(&self.rope, parts.edits, parts.original_indices)?;

        if applied_edits.is_empty() {
            validate_selection(&self.rope, parts.selection_after)?;
            return Ok(TransactionOutcome::new(TransactionOutcomeParts {
                changed: false,
                committed_to_history: false,
                changed_edit_count: 0,
                revision_before,
                revision_after: revision_before,
                selection_before: parts.selection_before,
                selection_after: parts.selection_after,
                anchor_transform: AnchorTransform::identity(),
            }));
        }

        let (candidate, revision_after) =
            apply_forward_edits(&self.rope, self.revision, &applied_edits)?;
        validate_selection(&candidate, parts.selection_after)?;

        let state_before = self.history.current_state();
        let state_after = self.history.allocate_state()?;
        let changed_edit_count = applied_edits.len();
        let anchor_transform = AnchorTransform::from_replacements(
            applied_edits
                .iter()
                .rev()
                .map(|edit| (edit.before_range(), edit.inserted_text().len())),
        );
        let applied = AppliedTransaction::new(
            applied_edits.into_boxed_slice(),
            parts.selection_before,
            parts.selection_after,
            parts.kind,
            parts.group,
            state_before,
            state_after,
        );
        self.history.record_new(applied)?;
        self.rope = candidate;
        self.revision = revision_after;

        Ok(TransactionOutcome::new(TransactionOutcomeParts {
            changed: true,
            committed_to_history: true,
            changed_edit_count,
            revision_before,
            revision_after,
            selection_before: parts.selection_before,
            selection_after: parts.selection_after,
            anchor_transform,
        }))
    }

    /// Reverts the latest undo stack unit and returns its recorded selection.
    ///
    /// The operation never reads a view's current caret. The returned
    /// selection is the exact directional, bias-preserving value captured
    /// before the committed transaction or transaction group.
    ///
    /// # Errors
    ///
    /// Returns an error without changing the document or history if recorded
    /// state or affected bytes no longer match, a revision is exhausted, or a
    /// composition is active.
    pub fn undo(&mut self) -> Result<Option<HistoryOutcome>, TransactionError> {
        self.replay_history(HistoryDirection::Undo)
    }

    /// Reapplies the latest redo stack unit exactly as originally committed.
    ///
    /// # Errors
    ///
    /// Uses the same atomic validation as [`Self::undo`] and rejects replay
    /// while a composition is active.
    pub fn redo(&mut self) -> Result<Option<HistoryOutcome>, TransactionError> {
        self.replay_history(HistoryDirection::Redo)
    }

    fn replay_history(
        &mut self,
        direction: HistoryDirection,
    ) -> Result<Option<HistoryOutcome>, TransactionError> {
        self.ensure_no_composition(match direction {
            HistoryDirection::Undo => "undo",
            HistoryDirection::Redo => "redo",
        })?;
        self.ensure_no_internal_migration(match direction {
            HistoryDirection::Undo => "undo",
            HistoryDirection::Redo => "redo",
        })?;

        let entry = match direction {
            HistoryDirection::Undo => self.history.take_undo(),
            HistoryDirection::Redo => self.history.take_redo(),
        };
        let Some(entry) = entry else {
            return Ok(None);
        };

        let result = self.prepare_history_replay(&entry, direction);
        let (candidate, revision_after, selection_before, selection_after, anchor_transform) =
            match result {
                Ok(prepared) => prepared,
                Err(error) => {
                    match direction {
                        HistoryDirection::Undo => self.history.restore_undo(entry),
                        HistoryDirection::Redo => self.history.restore_redo(entry),
                    }
                    return Err(error);
                }
            };

        let transaction_count = entry.transaction_count();
        let changed_edit_count = entry.edit_count();
        let kind = entry.primary_kind();
        let revision_before = self.revision;
        match direction {
            HistoryDirection::Undo => self.history.commit_undo(entry)?,
            HistoryDirection::Redo => self.history.commit_redo(entry)?,
        }
        self.rope = candidate;
        self.revision = revision_after;

        Ok(Some(HistoryOutcome::new(HistoryOutcomeParts {
            direction,
            kind,
            transaction_count,
            changed_edit_count,
            revision_before,
            revision_after,
            selection_before,
            selection_after,
            anchor_transform,
        })))
    }

    fn prepare_history_replay(
        &self,
        entry: &HistoryEntry,
        direction: HistoryDirection,
    ) -> Result<
        (
            Rope,
            DocumentRevision,
            Selection,
            Selection,
            AnchorTransform,
        ),
        TransactionError,
    > {
        let state_matches = match direction {
            HistoryDirection::Undo => entry.state_after() == self.history.current_state(),
            HistoryDirection::Redo => entry.state_before() == self.history.current_state(),
        };
        if !state_matches {
            return Err(TransactionError::HistoryStateMismatch);
        }

        let selection_before = match direction {
            HistoryDirection::Undo => entry.selection_after(),
            HistoryDirection::Redo => entry.selection_before(),
        };
        let selection_after = match direction {
            HistoryDirection::Undo => entry.selection_before(),
            HistoryDirection::Redo => entry.selection_after(),
        };

        let mut candidate = self.rope.clone();
        let mut revision = self.revision;
        let mut replacements = Vec::with_capacity(entry.edit_count());
        match direction {
            HistoryDirection::Undo => {
                for transaction in entry.transactions_reverse() {
                    for edit in transaction.edits().iter().rev() {
                        ensure_fragment(
                            &candidate,
                            edit.after_range(),
                            edit.inserted_text(),
                            edit.original_index(),
                        )?;
                        let (next, outcome) = replaced_rope_candidate(
                            &candidate,
                            revision,
                            edit.after_range(),
                            edit.deleted_text(),
                        )?;
                        ensure_history_edit_changed(outcome)?;
                        replacements.push((edit.after_range(), edit.deleted_text().len()));
                        candidate = next;
                        revision = outcome.after_revision();
                    }
                }
            }
            HistoryDirection::Redo => {
                for transaction in entry.transactions_forward() {
                    for edit in transaction.edits().iter().rev() {
                        ensure_fragment(
                            &candidate,
                            edit.before_range(),
                            edit.deleted_text(),
                            edit.original_index(),
                        )?;
                        let (next, outcome) = replaced_rope_candidate(
                            &candidate,
                            revision,
                            edit.before_range(),
                            edit.inserted_text(),
                        )?;
                        ensure_history_edit_changed(outcome)?;
                        replacements.push((edit.before_range(), edit.inserted_text().len()));
                        candidate = next;
                        revision = outcome.after_revision();
                    }
                }
            }
        }
        validate_selection(&candidate, selection_after)?;
        Ok((
            candidate,
            revision,
            selection_before,
            selection_after,
            AnchorTransform::from_replacements(replacements),
        ))
    }

    fn ensure_revision(&self, expected: DocumentRevision) -> Result<(), TransactionError> {
        if expected == self.revision {
            Ok(())
        } else {
            Err(TransactionError::StaleRevision {
                expected,
                actual: self.revision,
            })
        }
    }

    fn ensure_no_composition(&self, operation: &'static str) -> Result<(), TransactionError> {
        if self.composition.is_none() {
            Ok(())
        } else {
            Err(TransactionError::CompositionInProgress { operation })
        }
    }

    fn ensure_no_internal_migration(
        &self,
        operation: &'static str,
    ) -> Result<(), TransactionError> {
        if self.internal_migration.is_some() {
            Err(TransactionError::InternalMigrationInProgress { operation })
        } else {
            Ok(())
        }
    }

    fn validate_internal_migration_token(
        &self,
        token: &InternalMigrationToken,
    ) -> Result<(), TransactionError> {
        let Some(state) = &self.internal_migration else {
            return Err(TransactionError::NoActiveInternalMigration);
        };
        let identity = DocumentIdentity::from_shared(self.history.document_identity());
        if state.generation != token.generation || identity != token.document_identity {
            return Err(TransactionError::InternalMigrationTokenMismatch);
        }
        Ok(())
    }

    /// Replaces a UTF-8 span as the raw mutation foundation for Step 4C.
    ///
    /// This method is deliberately crate-private. It validates the complete
    /// operation, detects no-ops, prepares the next revision, and mutates a
    /// cloned rope before committing either all state or none of it.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "Step 4C will be the public mutation entry point")
    )]
    pub(crate) fn replace_primitive(
        &mut self,
        span: SourceSpan,
        replacement: &str,
    ) -> Result<PrimitiveEditOutcome, DocumentError> {
        let (next_rope, outcome) =
            replaced_rope_candidate(&self.rope, self.revision, span, replacement)?;
        if outcome.is_changed() {
            self.rope = next_rope;
            self.revision = outcome.after_revision();
        }
        Ok(outcome)
    }
}

/// An immutable, cheaply cloned view of document text at a fixed revision.
///
/// Snapshot construction clones Ropey's shared tree rather than materializing
/// a `String`. Later buffer edits use copy-on-write and cannot change an
/// existing snapshot.
#[derive(Clone)]
pub struct DocumentSnapshot {
    rope: Rope,
    revision: DocumentRevision,
    metadata: DocumentMetadata,
    contains_only_committed_text: bool,
    document_identity: DocumentIdentity,
}

impl DocumentSnapshot {
    /// Reports whether the snapshot has no text bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// Returns the UTF-8 byte length captured by this snapshot.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Returns the char length captured by this snapshot.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Returns the UTF-16 code-unit length captured by this snapshot.
    #[must_use]
    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    /// Returns the Ropey line count captured by this snapshot.
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Returns the revision captured by this snapshot.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    /// Returns the metadata captured by this snapshot.
    #[must_use]
    pub const fn metadata(&self) -> DocumentMetadata {
        self.metadata
    }

    /// Reports whether this snapshot excludes transient input-method text.
    ///
    /// Persistence and background-processing boundaries use this provenance
    /// to reject a snapshot captured from ordinary [`DocumentBuffer::snapshot`]
    /// while composition was active. Callers should normally obtain a
    /// committed snapshot directly from [`DocumentBuffer::committed_snapshot`]
    /// instead of inspecting this value themselves.
    #[must_use]
    pub const fn contains_only_committed_text(&self) -> bool {
        self.contains_only_committed_text
    }

    /// Returns the opaque identity of the document that produced this snapshot.
    ///
    /// Background coordinators use this value to reject a snapshot from a
    /// different document even when both documents have the same numeric
    /// revision. The identity is process-local and must not be persisted.
    #[must_use]
    pub const fn document_identity(&self) -> &DocumentIdentity {
        &self.document_identity
    }

    /// Returns the preferred line ending captured by this snapshot.
    #[must_use]
    pub const fn preferred_line_ending(&self) -> LineEnding {
        self.metadata.preferred_line_ending()
    }

    /// Iterates over borrowed Ropey storage chunks without materializing the
    /// complete snapshot.
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.rope.chunks()
    }

    /// Returns the storage chunk containing `offset`, with its start offset.
    ///
    /// The snapshot counterpart of [`DocumentBuffer::chunk_at_utf8`]; an
    /// `offset` equal to the snapshot length resolves to the final chunk.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::OffsetOutOfBounds`] when `offset` exceeds the
    /// snapshot length.
    pub fn chunk_at_utf8(&self, offset: Utf8Offset) -> Result<(&str, Utf8Offset), DocumentError> {
        chunk_at_utf8(&self.rope, offset)
    }

    /// Returns the chunk beginning exactly at `offset`, if one exists.
    ///
    /// The snapshot counterpart of
    /// [`DocumentBuffer::chunk_beginning_at_utf8`].
    pub fn chunk_beginning_at_utf8(&self, offset: Utf8Offset) -> Option<(&str, Utf8Offset)> {
        chunk_beginning_at_utf8(&self.rope, offset)
    }

    /// Allocates and returns all snapshot text.
    ///
    /// This is an explicit O(n) allocation boundary and is not suitable for
    /// per-keystroke, layout, or render paths.
    #[must_use]
    pub fn materialize_text(&self) -> String {
        materialize_rope(&self.rope)
    }

    /// Allocates the snapshot text in a half-open UTF-8 byte span.
    pub fn slice_to_string(&self, span: SourceSpan) -> Result<String, DocumentError> {
        slice_to_string(&self.rope, span)
    }

    /// Allocates one snapshot line, including its line ending when present.
    pub fn line_to_string(&self, line: LineIndex) -> Result<String, DocumentError> {
        let span = line_span(&self.rope, line)?;
        slice_to_string(&self.rope, span)
    }

    /// Converts an exact UTF-8 byte boundary to a char offset.
    pub fn utf8_to_char(&self, offset: Utf8Offset) -> Result<CharOffset, DocumentError> {
        utf8_to_char(&self.rope, offset)
    }

    /// Converts a char offset to its UTF-8 byte boundary.
    pub fn char_to_utf8(&self, offset: CharOffset) -> Result<Utf8Offset, DocumentError> {
        char_to_utf8(&self.rope, offset)
    }

    /// Returns the UTF-8 boundary immediately before `offset`.
    ///
    /// `offset` must itself be an exact UTF-8 boundary. At the start of the
    /// snapshot there is no earlier character, so the start boundary is
    /// returned unchanged. The conversion moves through the character index;
    /// it never assumes that one byte is one character.
    pub fn previous_utf8_boundary(&self, offset: Utf8Offset) -> Result<Utf8Offset, DocumentError> {
        let char_offset = self.utf8_to_char(offset)?;
        let previous = char_offset.get().saturating_sub(1);
        self.char_to_utf8(CharOffset::new(previous))
    }

    /// Converts a char offset to its UTF-16 code-unit boundary.
    pub fn char_to_utf16(&self, offset: CharOffset) -> Result<Utf16Offset, DocumentError> {
        char_to_utf16(&self.rope, offset)
    }

    /// Converts an exact UTF-16 code-unit boundary to a char offset.
    pub fn utf16_to_char(&self, offset: Utf16Offset) -> Result<CharOffset, DocumentError> {
        utf16_to_char(&self.rope, offset)
    }

    /// Converts an exact UTF-8 byte boundary to a UTF-16 boundary.
    pub fn utf8_to_utf16(&self, offset: Utf8Offset) -> Result<Utf16Offset, DocumentError> {
        utf8_to_utf16(&self.rope, offset)
    }

    /// Converts an exact UTF-16 code-unit boundary to a UTF-8 boundary.
    pub fn utf16_to_utf8(&self, offset: Utf16Offset) -> Result<Utf8Offset, DocumentError> {
        utf16_to_utf8(&self.rope, offset)
    }

    /// Returns the real line containing an exact UTF-8 byte boundary.
    pub fn utf8_to_line(&self, offset: Utf8Offset) -> Result<LineIndex, DocumentError> {
        utf8_to_line(&self.rope, offset)
    }

    /// Returns the real line containing a char boundary.
    pub fn char_to_line(&self, offset: CharOffset) -> Result<LineIndex, DocumentError> {
        char_to_line(&self.rope, offset)
    }

    /// Returns the UTF-8 byte offset at the start of a real line.
    pub fn line_start_utf8(&self, line: LineIndex) -> Result<Utf8Offset, DocumentError> {
        line_start_utf8(&self.rope, line)
    }

    /// Returns the char offset at the start of a real line.
    pub fn line_start_char(&self, line: LineIndex) -> Result<CharOffset, DocumentError> {
        line_start_char(&self.rope, line)
    }

    /// Returns a line's half-open UTF-8 span, including its line ending.
    pub fn line_span(&self, line: LineIndex) -> Result<SourceSpan, DocumentError> {
        line_span(&self.rope, line)
    }

    /// Returns a line's half-open UTF-8 span without LF, CRLF, or CR.
    pub fn line_content_span(&self, line: LineIndex) -> Result<SourceSpan, DocumentError> {
        line_content_span(&self.rope, line)
    }
}

fn validate_selection(rope: &Rope, selection: Selection) -> Result<(), DocumentError> {
    utf8_to_char(rope, selection.anchor.offset)?;
    utf8_to_char(rope, selection.head.offset)?;
    Ok(())
}

fn prepare_applied_edits(
    rope: &Rope,
    edits: Box<[TextEdit]>,
    original_indices: Box<[usize]>,
) -> Result<Vec<AppliedEdit>, TransactionError> {
    let mut removed_prefix = 0usize;
    let mut inserted_prefix = 0usize;
    let mut prepared = Vec::with_capacity(edits.len());

    for (edit, original_index) in edits
        .into_vec()
        .into_iter()
        .zip(original_indices.into_vec())
    {
        let before_range = edit.range();
        let deleted_text = slice_to_string(rope, before_range)?;
        if deleted_text == edit.replacement() {
            continue;
        }

        let replacement_len = edit.replacement_len_bytes();
        let after_start = before_range
            .start()
            .get()
            .checked_sub(removed_prefix)
            .and_then(|value| value.checked_add(inserted_prefix))
            .ok_or(TransactionError::CoordinateOverflow {
                range: before_range,
                replacement_len_bytes: replacement_len,
            })?;
        let after_end = after_start.checked_add(replacement_len).ok_or(
            TransactionError::CoordinateOverflow {
                range: before_range,
                replacement_len_bytes: replacement_len,
            },
        )?;
        let after_range =
            SourceSpan::try_new(Utf8Offset::new(after_start), Utf8Offset::new(after_end))?;

        removed_prefix = removed_prefix.checked_add(before_range.len_bytes()).ok_or(
            TransactionError::CoordinateOverflow {
                range: before_range,
                replacement_len_bytes: replacement_len,
            },
        )?;
        inserted_prefix = inserted_prefix.checked_add(replacement_len).ok_or(
            TransactionError::CoordinateOverflow {
                range: before_range,
                replacement_len_bytes: replacement_len,
            },
        )?;
        let (_, inserted_text) = edit.into_parts();
        prepared.push(AppliedEdit::new(
            before_range,
            after_range,
            deleted_text,
            inserted_text,
            original_index,
        ));
    }

    Ok(prepared)
}

fn apply_forward_edits(
    rope: &Rope,
    revision: DocumentRevision,
    edits: &[AppliedEdit],
) -> Result<(Rope, DocumentRevision), TransactionError> {
    let mut candidate = rope.clone();
    let mut next_revision = revision;
    for edit in edits.iter().rev() {
        ensure_fragment(
            &candidate,
            edit.before_range(),
            edit.deleted_text(),
            edit.original_index(),
        )?;
        let (next, outcome) = replaced_rope_candidate(
            &candidate,
            next_revision,
            edit.before_range(),
            edit.inserted_text(),
        )?;
        ensure_history_edit_changed(outcome)?;
        candidate = next;
        next_revision = outcome.after_revision();
    }
    Ok((candidate, next_revision))
}

fn ensure_fragment(
    rope: &Rope,
    range: SourceSpan,
    expected: &str,
    edit_index: usize,
) -> Result<(), TransactionError> {
    let (start, end) = validate_span(rope, range)?;
    let current = rope
        .get_slice(start..end)
        .ok_or(DocumentError::BackendInvariant {
            operation: "read transaction fragment",
        })?;
    if current == expected {
        Ok(())
    } else {
        Err(TransactionError::HistoryContentMismatch {
            edit_index,
            range,
            expected: expected.to_owned(),
            actual: materialize_slice(current),
        })
    }
}

fn ensure_history_edit_changed(outcome: PrimitiveEditOutcome) -> Result<(), TransactionError> {
    if outcome.is_changed() {
        Ok(())
    } else {
        Err(DocumentError::BackendInvariant {
            operation: "replay a changed transaction fragment",
        }
        .into())
    }
}

fn anchor_transform_for_primitive(
    outcome: PrimitiveEditOutcome,
    range: SourceSpan,
    replacement_len: usize,
) -> AnchorTransform {
    if outcome.is_changed() {
        AnchorTransform::from_replacements([(range, replacement_len)])
    } else {
        AnchorTransform::identity()
    }
}

fn replaced_rope_candidate(
    rope: &Rope,
    revision: DocumentRevision,
    span: SourceSpan,
    replacement: &str,
) -> Result<(Rope, PrimitiveEditOutcome), DocumentError> {
    let (start_char, end_char) = validate_span(rope, span)?;
    let current = rope
        .get_slice(start_char..end_char)
        .ok_or(DocumentError::BackendInvariant {
            operation: "read validated replacement span",
        })?;

    if current == replacement {
        return Ok((rope.clone(), PrimitiveEditOutcome::unchanged(revision)));
    }

    let next_revision = revision.checked_next()?;
    let mut candidate = rope.clone();
    map_backend(
        candidate.try_remove(start_char..end_char),
        "remove validated replacement span",
    )?;
    map_backend(
        candidate.try_insert(start_char, replacement),
        "insert replacement text",
    )?;

    Ok((
        candidate,
        PrimitiveEditOutcome::changed(revision, next_revision),
    ))
}

fn map_backend<T>(result: ropey::Result<T>, operation: &'static str) -> Result<T, DocumentError> {
    result.map_err(|_| DocumentError::BackendInvariant { operation })
}

fn materialize_rope(rope: &Rope) -> String {
    let mut text = String::with_capacity(rope.len_bytes());
    for chunk in rope.chunks() {
        text.push_str(chunk);
    }
    text
}

fn materialize_slice(slice: RopeSlice<'_>) -> String {
    let mut text = String::with_capacity(slice.len_bytes());
    for chunk in slice.chunks() {
        text.push_str(chunk);
    }
    text
}

fn validate_span(rope: &Rope, span: SourceSpan) -> Result<(usize, usize), DocumentError> {
    if span.start() > span.end() {
        return Err(DocumentError::ReversedRange {
            start: span.start(),
            end: span.end(),
        });
    }

    let start = utf8_to_char(rope, span.start())?.get();
    let end = utf8_to_char(rope, span.end())?.get();
    Ok((start, end))
}

fn slice_to_string(rope: &Rope, span: SourceSpan) -> Result<String, DocumentError> {
    let (start, end) = validate_span(rope, span)?;
    let slice = rope
        .get_slice(start..end)
        .ok_or(DocumentError::BackendInvariant {
            operation: "read validated UTF-8 span",
        })?;
    Ok(materialize_slice(slice))
}

fn utf8_to_char(rope: &Rope, offset: Utf8Offset) -> Result<CharOffset, DocumentError> {
    let requested = offset.get();
    let length = rope.len_bytes();
    if requested > length {
        return Err(DocumentError::OffsetOutOfBounds {
            encoding: OffsetEncoding::Utf8,
            requested,
            length,
        });
    }

    let char_offset = map_backend(rope.try_byte_to_char(requested), "convert UTF-8 to char")?;
    let roundtrip = map_backend(
        rope.try_char_to_byte(char_offset),
        "validate UTF-8 boundary",
    )?;
    if roundtrip != requested {
        return Err(DocumentError::InvalidUtf8Boundary {
            requested,
            valid_length: length,
        });
    }

    Ok(CharOffset::new(char_offset))
}

fn clamp_selection_to_rope(rope: &Rope, selection: Selection) -> Selection {
    Selection::new(
        clamp_anchor_to_rope(rope, selection.anchor),
        clamp_anchor_to_rope(rope, selection.head),
    )
}

fn clamp_anchor_to_rope(rope: &Rope, anchor: TextAnchor) -> TextAnchor {
    let requested = anchor.offset.get().min(rope.len_bytes());
    let char_offset = rope.byte_to_char(requested);
    let byte_offset = rope.char_to_byte(char_offset);
    TextAnchor::new(Utf8Offset::new(byte_offset), anchor.bias)
}

fn char_to_utf8(rope: &Rope, offset: CharOffset) -> Result<Utf8Offset, DocumentError> {
    let requested = offset.get();
    let char_len = rope.len_chars();
    if requested > char_len {
        return Err(DocumentError::InvalidCharOffset {
            requested,
            char_len,
        });
    }

    let byte_offset = map_backend(rope.try_char_to_byte(requested), "convert char to UTF-8")?;
    Ok(Utf8Offset::new(byte_offset))
}

fn char_to_utf16(rope: &Rope, offset: CharOffset) -> Result<Utf16Offset, DocumentError> {
    let requested = offset.get();
    let char_len = rope.len_chars();
    if requested > char_len {
        return Err(DocumentError::InvalidCharOffset {
            requested,
            char_len,
        });
    }

    let utf16_offset = map_backend(
        rope.try_char_to_utf16_cu(requested),
        "convert char to UTF-16",
    )?;
    Ok(Utf16Offset::new(utf16_offset))
}

fn utf16_to_char(rope: &Rope, offset: Utf16Offset) -> Result<CharOffset, DocumentError> {
    let requested = offset.get();
    let length = rope.len_utf16_cu();
    if requested > length {
        return Err(DocumentError::OffsetOutOfBounds {
            encoding: OffsetEncoding::Utf16,
            requested,
            length,
        });
    }

    let char_offset = map_backend(
        rope.try_utf16_cu_to_char(requested),
        "convert UTF-16 to char",
    )?;
    let roundtrip = map_backend(
        rope.try_char_to_utf16_cu(char_offset),
        "validate UTF-16 boundary",
    )?;
    if roundtrip != requested {
        return Err(DocumentError::InvalidUtf16Boundary {
            requested,
            valid_length: length,
        });
    }

    Ok(CharOffset::new(char_offset))
}

fn utf8_to_utf16(rope: &Rope, offset: Utf8Offset) -> Result<Utf16Offset, DocumentError> {
    let char_offset = utf8_to_char(rope, offset)?;
    char_to_utf16(rope, char_offset)
}

fn utf16_to_utf8(rope: &Rope, offset: Utf16Offset) -> Result<Utf8Offset, DocumentError> {
    let char_offset = utf16_to_char(rope, offset)?;
    char_to_utf8(rope, char_offset)
}

fn chunk_at_utf8(rope: &Rope, offset: Utf8Offset) -> Result<(&str, Utf8Offset), DocumentError> {
    let requested = offset.get();
    let length = rope.len_bytes();
    if requested > length {
        return Err(DocumentError::OffsetOutOfBounds {
            encoding: OffsetEncoding::Utf8,
            requested,
            length,
        });
    }
    // Ropey resolves a one-past-the-end index to the final chunk.
    let (chunk, chunk_start, _, _) = rope.chunk_at_byte(requested);
    Ok((chunk, Utf8Offset::new(chunk_start)))
}

fn chunk_beginning_at_utf8(rope: &Rope, offset: Utf8Offset) -> Option<(&str, Utf8Offset)> {
    let requested = offset.get();
    if requested >= rope.len_bytes() {
        return None;
    }
    let (chunk, chunk_start, _, _) = rope.chunk_at_byte(requested);
    if chunk_start != requested {
        return None;
    }
    Some((chunk, Utf8Offset::new(chunk_start)))
}

fn utf8_to_line(rope: &Rope, offset: Utf8Offset) -> Result<LineIndex, DocumentError> {
    let char_offset = utf8_to_char(rope, offset)?;
    char_to_line(rope, char_offset)
}

fn char_to_line(rope: &Rope, offset: CharOffset) -> Result<LineIndex, DocumentError> {
    let requested = offset.get();
    let char_len = rope.len_chars();
    if requested > char_len {
        return Err(DocumentError::InvalidCharOffset {
            requested,
            char_len,
        });
    }

    let line = map_backend(rope.try_char_to_line(requested), "convert char to line")?;
    if line >= rope.len_lines() {
        return Err(DocumentError::BackendInvariant {
            operation: "map document position to a real line",
        });
    }
    Ok(LineIndex::new(line))
}

fn validate_line(rope: &Rope, line: LineIndex) -> Result<usize, DocumentError> {
    let requested = line.get();
    let line_count = rope.len_lines();
    if requested >= line_count {
        Err(DocumentError::InvalidLineIndex {
            requested,
            line_count,
        })
    } else {
        Ok(requested)
    }
}

fn line_start_utf8(rope: &Rope, line: LineIndex) -> Result<Utf8Offset, DocumentError> {
    let requested = validate_line(rope, line)?;
    let byte = map_backend(rope.try_line_to_byte(requested), "convert line to UTF-8")?;
    Ok(Utf8Offset::new(byte))
}

fn line_start_char(rope: &Rope, line: LineIndex) -> Result<CharOffset, DocumentError> {
    let requested = validate_line(rope, line)?;
    let char_offset = map_backend(rope.try_line_to_char(requested), "convert line to char")?;
    Ok(CharOffset::new(char_offset))
}

fn line_span(rope: &Rope, line: LineIndex) -> Result<SourceSpan, DocumentError> {
    let requested = validate_line(rope, line)?;
    let start = line_start_utf8(rope, line)?;
    let next = requested
        .checked_add(1)
        .ok_or(DocumentError::BackendInvariant {
            operation: "advance validated line index",
        })?;
    let end = if next < rope.len_lines() {
        Utf8Offset::new(map_backend(
            rope.try_line_to_byte(next),
            "find next line start",
        )?)
    } else {
        Utf8Offset::new(rope.len_bytes())
    };

    SourceSpan::try_new(start, end)
}

fn line_content_span(rope: &Rope, line: LineIndex) -> Result<SourceSpan, DocumentError> {
    let complete = line_span(rope, line)?;
    let start = complete.start().get();
    let mut content_end = complete.end().get();

    if content_end > start {
        let last_index = content_end
            .checked_sub(1)
            .ok_or(DocumentError::BackendInvariant {
                operation: "inspect line ending",
            })?;
        let last = rope
            .get_byte(last_index)
            .ok_or(DocumentError::BackendInvariant {
                operation: "read final line-ending byte",
            })?;

        if last == b'\n' {
            content_end = last_index;
            if content_end > start {
                let previous_index =
                    content_end
                        .checked_sub(1)
                        .ok_or(DocumentError::BackendInvariant {
                            operation: "inspect CRLF line ending",
                        })?;
                let previous =
                    rope.get_byte(previous_index)
                        .ok_or(DocumentError::BackendInvariant {
                            operation: "read CRLF prefix byte",
                        })?;
                if previous == b'\r' {
                    content_end = previous_index;
                }
            }
        } else if last == b'\r' {
            content_end = last_index;
        }
    }

    SourceSpan::try_new(complete.start(), Utf8Offset::new(content_end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anchor::{AnchorBias, TextAnchor};
    use crate::encoding::{TextEncoding, Utf8Bom};
    use crate::file_io::FileContentHash;

    fn must_ok<T, E: core::fmt::Debug>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("expected success, got {error:?}"),
        }
    }

    fn span(start: usize, end: usize) -> SourceSpan {
        must_ok(SourceSpan::try_new(
            Utf8Offset::new(start),
            Utf8Offset::new(end),
        ))
    }

    fn replace(
        buffer: &mut DocumentBuffer,
        start: usize,
        end: usize,
        replacement: &str,
    ) -> PrimitiveEditOutcome {
        must_ok(buffer.replace_primitive(span(start, end), replacement))
    }

    fn collapsed(offset: usize, bias: AnchorBias) -> Selection {
        Selection::collapsed(TextAnchor::new(Utf8Offset::new(offset), bias))
    }

    fn transaction(
        buffer: &DocumentBuffer,
        edits: Vec<TextEdit>,
        selection_before: Selection,
        selection_after: Selection,
        kind: EditKind,
    ) -> EditTransaction {
        must_ok(EditTransaction::try_new(
            edits,
            selection_before,
            selection_after,
            kind,
            buffer.revision(),
        ))
    }

    fn acknowledge_current_state_as_saved(buffer: &mut DocumentBuffer) {
        let (_, candidate) = must_ok(buffer.snapshot_for_save());
        must_ok(buffer.acknowledge_saved(&candidate));
    }

    fn transient(
        buffer: &DocumentBuffer,
        start: usize,
        end: usize,
        replacement: &str,
        selection_after: Selection,
    ) -> TransientEdit {
        TransientEdit::new(
            TextEdit::new(span(start, end), replacement),
            selection_after,
            buffer.revision(),
        )
    }

    fn assert_send_sync<T: Send + Sync>() {}

    fn loaded_document(
        text: &str,
        metadata: DocumentMetadata,
        revision_marker: u8,
    ) -> LoadedDocument {
        let physical_len = text.len()
            + if metadata.bom() == Utf8Bom::Present {
                3
            } else {
                0
            };
        let file_revision = FileRevision::new(
            FileContentHash::from_bytes([revision_marker; 32]),
            physical_len as u64,
        );
        LoadedDocument::from_parts(
            DocumentBuffer::from_text_with_metadata(text, metadata),
            file_revision,
        )
    }

    #[test]
    fn construction_preserves_text_and_reports_lengths() {
        let samples = [
            "",
            "abc",
            "中文",
            "😀",
            "🇨🇳",
            "👨‍👩‍👧‍👦",
            "é",
            "e\u{301}",
            "中文 English 😀",
            "a\r\nb\n",
            "\u{feff}content",
        ];

        for text in samples {
            let buffer = DocumentBuffer::from_text(text);
            assert_eq!(buffer.is_empty(), text.is_empty());
            assert_eq!(buffer.len_bytes(), text.len());
            assert_eq!(buffer.len_chars(), text.chars().count());
            assert_eq!(buffer.len_utf16(), text.encode_utf16().count());
            assert_eq!(buffer.materialize_text(), text);
            assert_eq!(buffer.chunks().collect::<String>(), text);
            assert_eq!(buffer.revision(), DocumentRevision::INITIAL);
        }
    }

    #[test]
    fn loaded_reload_replaces_committed_lifecycle_and_projects_selection() {
        let mut buffer = DocumentBuffer::from_text("abcdefgh");
        let edit = transaction(
            &buffer,
            vec![TextEdit::new(span(8, 8), "!")],
            collapsed(8, AnchorBias::Before),
            collapsed(9, AnchorBias::After),
            EditKind::Insert,
        );
        must_ok(buffer.apply_transaction(edit));
        must_ok(buffer.undo());
        assert!(buffer.can_redo());

        let old_snapshot = buffer.snapshot();
        let old_save_point = buffer.save_point();
        let revision_before = buffer.revision();
        let metadata =
            DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Present, LineEnding::CrLf);
        let loaded = loaded_document("中😀z", metadata, 7);
        let selection_before = Selection::new(
            TextAnchor::after(Utf8Offset::new(5)),
            TextAnchor::before(Utf8Offset::new(2)),
        );

        let outcome = must_ok(buffer.reload_from_loaded_document(loaded, selection_before));

        assert_eq!(outcome.revision_before(), revision_before);
        assert_eq!(outcome.revision_after().get(), revision_before.get() + 1);
        assert_eq!(outcome.file_revision().content_hash().as_bytes(), &[7; 32]);
        assert_eq!(outcome.file_revision().byte_len(), 11);
        assert_eq!(
            outcome.selection_suggestion(),
            Selection::new(
                TextAnchor::after(Utf8Offset::new(3)),
                TextAnchor::before(Utf8Offset::new(0)),
            )
        );
        assert!(outcome.selection_suggestion().is_reversed());
        assert_eq!(buffer.materialize_text(), "中😀z");
        assert_eq!(buffer.metadata(), metadata);
        assert_eq!(buffer.revision(), outcome.revision_after());
        assert!(buffer.composition().is_none());
        assert!(!buffer.can_undo());
        assert!(!buffer.can_redo());
        assert_eq!(buffer.undo_history().retained_text_bytes(), Some(0));
        assert!(!buffer.is_dirty());
        assert_eq!(old_snapshot.materialize_text(), "abcdefgh");
        let new_snapshot = must_ok(buffer.committed_snapshot());
        assert_ne!(
            old_snapshot.document_identity(),
            new_snapshot.document_identity()
        );
        assert!(matches!(
            buffer.acknowledge_saved(&old_save_point),
            Err(TransactionError::SavePointDocumentMismatch)
        ));
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn byte_identical_explicit_reload_still_advances_and_invalidates_old_candidates() {
        let mut buffer = DocumentBuffer::from_text("same");
        let revision_before = buffer.revision();
        let old_snapshot = buffer.snapshot();
        let old_save_point = buffer.save_point();
        let selection = Selection::new(
            TextAnchor::before(Utf8Offset::new(1)),
            TextAnchor::after(Utf8Offset::new(4)),
        );

        let outcome = must_ok(buffer.reload_from_loaded_document(
            loaded_document("same", DocumentMetadata::default(), 8),
            selection,
        ));

        assert_eq!(outcome.revision_before(), revision_before);
        assert_eq!(outcome.revision_after().get(), revision_before.get() + 1);
        assert_eq!(outcome.selection_suggestion(), selection);
        assert_eq!(buffer.materialize_text(), "same");
        assert!(!buffer.is_dirty());
        assert!(!buffer.can_undo());
        assert!(matches!(
            buffer.acknowledge_saved(&old_save_point),
            Err(TransactionError::SavePointDocumentMismatch)
        ));
        assert_ne!(
            old_snapshot.document_identity(),
            buffer.snapshot().document_identity()
        );
    }

    #[test]
    fn reload_revision_exhaustion_is_atomic() {
        let metadata = DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Absent, LineEnding::Cr);
        let mut buffer = DocumentBuffer::from_text_with_metadata("local", metadata);
        buffer.revision = DocumentRevision(u64::MAX);
        let before = buffer.snapshot();
        let save_point = buffer.save_point();

        let result = buffer.reload_from_loaded_document(
            loaded_document("disk", DocumentMetadata::default(), 9),
            collapsed(0, AnchorBias::Before),
        );

        assert!(matches!(
            result,
            Err(DocumentError::RevisionExhausted { current: u64::MAX })
        ));
        assert_eq!(buffer.materialize_text(), before.materialize_text());
        assert_eq!(buffer.revision(), DocumentRevision(u64::MAX));
        assert_eq!(buffer.metadata(), metadata);
        assert!(buffer.composition().is_none());
        assert_eq!(buffer.save_point(), save_point);
        assert_eq!(
            buffer.snapshot().document_identity(),
            before.document_identity()
        );
    }

    #[test]
    fn reload_rejects_active_composition_without_discarding_transient_text() {
        let mut buffer = DocumentBuffer::from_text("local");
        let composition = transient(&buffer, 0, 1, "L", collapsed(1, AnchorBias::After));
        must_ok(buffer.begin_composition(composition, collapsed(0, AnchorBias::Before)));
        let before = buffer.snapshot();
        let save_point = buffer.save_point();

        let result = buffer.reload_from_loaded_document(
            loaded_document("disk", DocumentMetadata::default(), 9),
            collapsed(0, AnchorBias::Before),
        );

        assert!(matches!(
            result,
            Err(DocumentError::CompositionInProgress {
                operation: "reload from disk"
            })
        ));
        assert_eq!(buffer.materialize_text(), before.materialize_text());
        assert_eq!(buffer.revision(), before.revision());
        assert!(buffer.composition().is_some());
        assert_eq!(buffer.save_point(), save_point);
        assert_eq!(
            buffer.snapshot().document_identity(),
            before.document_identity()
        );
    }

    #[test]
    fn ten_megabyte_loaded_reload_keeps_one_buffer_and_clean_history() {
        const TEN_MIB: usize = 10 * 1024 * 1024;

        let mut buffer = DocumentBuffer::from_text("old");
        let text = "x".repeat(TEN_MIB);
        let loaded = loaded_document(&text, DocumentMetadata::default(), 10);
        drop(text);
        let outcome = must_ok(buffer.reload_from_loaded_document(
            loaded,
            Selection::collapsed_at(Utf8Offset::new(usize::MAX), AnchorBias::After),
        ));

        assert_eq!(buffer.len_bytes(), TEN_MIB);
        assert_eq!(
            outcome.selection_suggestion().head.offset,
            Utf8Offset::new(TEN_MIB)
        );
        assert_eq!(
            must_ok(buffer.slice_to_string(span(TEN_MIB / 2, TEN_MIB / 2 + 4))),
            "xxxx"
        );
        assert_eq!(buffer.revision(), DocumentRevision(1));
        assert!(!buffer.is_dirty());
        assert!(!buffer.can_undo());
        assert!(!buffer.can_redo());
    }

    #[test]
    fn metadata_is_descriptive_and_never_normalizes_text() {
        let metadata =
            DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Present, LineEnding::CrLf);
        let text = "\u{feff}a\r\nb\rc\n";
        let buffer = DocumentBuffer::from_text_with_metadata(text, metadata);

        assert_eq!(buffer.metadata(), metadata);
        assert_eq!(buffer.preferred_line_ending(), LineEnding::CrLf);
        assert_eq!(buffer.materialize_text(), text);
    }

    #[test]
    fn every_legal_offset_roundtrips_for_representative_text() {
        let samples = [
            "",
            "abc",
            "中文",
            "😀",
            "🇨🇳",
            "👨‍👩‍👧‍👦",
            "é",
            "e\u{301}",
            "中文 English 😀",
        ];

        for text in samples {
            let buffer = DocumentBuffer::from_text(text);
            let mut utf16 = 0;

            for (char_index, (byte_index, character)) in text.char_indices().enumerate() {
                let byte = Utf8Offset::new(byte_index);
                let char_offset = CharOffset::new(char_index);
                let utf16_offset = Utf16Offset::new(utf16);

                assert_eq!(must_ok(buffer.utf8_to_char(byte)), char_offset);
                assert_eq!(must_ok(buffer.char_to_utf8(char_offset)), byte);
                assert_eq!(must_ok(buffer.char_to_utf16(char_offset)), utf16_offset);
                assert_eq!(must_ok(buffer.utf16_to_char(utf16_offset)), char_offset);
                assert_eq!(must_ok(buffer.utf8_to_utf16(byte)), utf16_offset);
                assert_eq!(must_ok(buffer.utf16_to_utf8(utf16_offset)), byte);

                utf16 += character.len_utf16();
            }

            let end_char = CharOffset::new(text.chars().count());
            let end_utf8 = Utf8Offset::new(text.len());
            let end_utf16 = Utf16Offset::new(text.encode_utf16().count());
            assert_eq!(must_ok(buffer.utf8_to_char(end_utf8)), end_char);
            assert_eq!(must_ok(buffer.char_to_utf8(end_char)), end_utf8);
            assert_eq!(must_ok(buffer.char_to_utf16(end_char)), end_utf16);
            assert_eq!(must_ok(buffer.utf16_to_char(end_utf16)), end_char);
            assert_eq!(must_ok(buffer.utf8_to_utf16(end_utf8)), end_utf16);
            assert_eq!(must_ok(buffer.utf16_to_utf8(end_utf16)), end_utf8);
        }
    }

    #[test]
    fn snapshot_previous_utf8_boundary_moves_by_character_not_byte() {
        let buffer = DocumentBuffer::from_text("A中😀e\u{301}");
        let snapshot = buffer.snapshot();

        for (offset, expected) in [(0, 0), (1, 0), (4, 1), (8, 4), (9, 8), (11, 9)] {
            assert_eq!(
                must_ok(snapshot.previous_utf8_boundary(Utf8Offset::new(offset))),
                Utf8Offset::new(expected)
            );
        }
        assert!(matches!(
            snapshot.previous_utf8_boundary(Utf8Offset::new(2)),
            Err(DocumentError::InvalidUtf8Boundary {
                requested: 2,
                valid_length: 11
            })
        ));
    }

    #[test]
    fn invalid_utf8_utf16_char_and_line_offsets_are_rejected() {
        let buffer = DocumentBuffer::from_text("中😀");

        for invalid_byte in [1, 2, 4, 5, 6] {
            assert!(matches!(
                buffer.utf8_to_char(Utf8Offset::new(invalid_byte)),
                Err(DocumentError::InvalidUtf8Boundary {
                    requested,
                    valid_length: 7
                }) if requested == invalid_byte
            ));
        }

        assert!(matches!(
            buffer.utf16_to_char(Utf16Offset::new(2)),
            Err(DocumentError::InvalidUtf16Boundary {
                requested: 2,
                valid_length: 3
            })
        ));
        assert!(matches!(
            buffer.utf8_to_char(Utf8Offset::new(8)),
            Err(DocumentError::OffsetOutOfBounds {
                encoding: OffsetEncoding::Utf8,
                requested: 8,
                length: 7
            })
        ));
        assert!(matches!(
            buffer.utf16_to_char(Utf16Offset::new(4)),
            Err(DocumentError::OffsetOutOfBounds {
                encoding: OffsetEncoding::Utf16,
                requested: 4,
                length: 3
            })
        ));
        assert!(matches!(
            buffer.char_to_utf8(CharOffset::new(3)),
            Err(DocumentError::InvalidCharOffset {
                requested: 3,
                char_len: 2
            })
        ));
        assert!(matches!(
            buffer.line_start_utf8(LineIndex::new(buffer.len_lines())),
            Err(DocumentError::InvalidLineIndex {
                requested: 1,
                line_count: 1
            })
        ));
    }

    #[test]
    fn slicing_requires_ordered_exact_utf8_boundaries() {
        let buffer = DocumentBuffer::from_text("a中文😀z");

        assert_eq!(must_ok(buffer.slice_to_string(span(1, 7))), "中文");
        assert_eq!(must_ok(buffer.slice_to_string(span(7, 11))), "😀");
        assert!(matches!(
            buffer.slice_to_string(span(2, 7)),
            Err(DocumentError::InvalidUtf8Boundary { requested: 2, .. })
        ));
        assert!(matches!(
            buffer.slice_to_string(span(0, 13)),
            Err(DocumentError::OffsetOutOfBounds {
                encoding: OffsetEncoding::Utf8,
                requested: 13,
                length: 12
            })
        ));
        assert!(matches!(
            SourceSpan::try_new(Utf8Offset::new(2), Utf8Offset::new(1)),
            Err(DocumentError::ReversedRange { .. })
        ));
    }

    #[test]
    fn line_endings_and_last_empty_line_follow_markdown_policy() {
        let cases: [(&str, &[(&str, &str)]); 11] = [
            ("a\nb", &[("a\n", "a"), ("b", "b")]),
            ("a\r\nb", &[("a\r\n", "a"), ("b", "b")]),
            ("a\rb", &[("a\r", "a"), ("b", "b")]),
            ("a\n", &[("a\n", "a"), ("", "")]),
            ("a\r\n", &[("a\r\n", "a"), ("", "")]),
            ("a\r", &[("a\r", "a"), ("", "")]),
            ("", &[("", "")]),
            ("\n", &[("\n", ""), ("", "")]),
            ("\r\n", &[("\r\n", ""), ("", "")]),
            ("\r", &[("\r", ""), ("", "")]),
            (
                "mixed\r\nline\nend",
                &[("mixed\r\n", "mixed"), ("line\n", "line"), ("end", "end")],
            ),
        ];

        for (text, expected_lines) in cases {
            let buffer = DocumentBuffer::from_text(text);
            assert_eq!(buffer.len_lines(), expected_lines.len(), "text: {text:?}");

            for (index, (with_ending, content)) in expected_lines.iter().enumerate() {
                let line = LineIndex::new(index);
                assert_eq!(must_ok(buffer.line_to_string(line)), *with_ending);
                let content_span = must_ok(buffer.line_content_span(line));
                assert_eq!(must_ok(buffer.slice_to_string(content_span)), *content);
                assert_eq!(
                    must_ok(buffer.line_start_utf8(line)),
                    must_ok(buffer.char_to_utf8(must_ok(buffer.line_start_char(line))))
                );
            }

            assert!(matches!(
                buffer.line_span(LineIndex::new(expected_lines.len())),
                Err(DocumentError::InvalidLineIndex { .. })
            ));
        }
    }

    #[test]
    fn unicode_line_separator_is_not_a_markdown_line_ending() {
        let text = "a\u{2028}b\u{2029}c";
        let buffer = DocumentBuffer::from_text(text);

        assert_eq!(buffer.len_lines(), 1);
        assert_eq!(must_ok(buffer.line_to_string(LineIndex::new(0))), text);
        assert_eq!(
            must_ok(buffer.line_content_span(LineIndex::new(0))),
            span(0, text.len())
        );
    }

    #[test]
    fn document_positions_map_to_lines_without_fabricating_line_indices() {
        let buffer = DocumentBuffer::from_text("a\r\nb\n");
        let expectations = [(0, 0), (1, 0), (2, 0), (3, 1), (4, 1), (5, 2)];

        for (byte, expected_line) in expectations {
            assert_eq!(
                must_ok(buffer.utf8_to_line(Utf8Offset::new(byte))),
                LineIndex::new(expected_line)
            );
        }

        assert_eq!(buffer.len_lines(), 3);
        assert_eq!(must_ok(buffer.line_start_utf8(LineIndex::new(2))).get(), 5);
        assert_eq!(buffer.len_bytes(), 5);
        assert!(matches!(
            buffer.line_start_utf8(LineIndex::new(3)),
            Err(DocumentError::InvalidLineIndex { .. })
        ));
    }

    #[test]
    fn primitive_insert_delete_and_replace_are_precise() {
        let mut start = DocumentBuffer::from_text("bc");
        let first = replace(&mut start, 0, 0, "a");
        assert!(first.is_changed());
        assert_eq!(start.materialize_text(), "abc");

        let second = replace(&mut start, 1, 1, "中");
        assert_eq!(start.materialize_text(), "a中bc");
        assert_eq!(second.before_revision().get(), 1);
        assert_eq!(second.after_revision().get(), 2);

        let end = start.len_bytes();
        replace(&mut start, end, end, "😀");
        assert_eq!(start.materialize_text(), "a中bc😀");

        let mut delete = DocumentBuffer::from_text("a中文b");
        replace(&mut delete, 1, 7, "");
        assert_eq!(delete.materialize_text(), "ab");

        let mut replace_ascii = DocumentBuffer::from_text("hello world");
        replace(&mut replace_ascii, 6, 11, "Umark");
        assert_eq!(replace_ascii.materialize_text(), "hello Umark");

        let mut replace_unicode = DocumentBuffer::from_text("a中文😀z");
        replace(&mut replace_unicode, 1, 7, "汉字");
        assert_eq!(replace_unicode.materialize_text(), "a汉字😀z");
        replace(&mut replace_unicode, 7, 11, "🙂");
        assert_eq!(replace_unicode.materialize_text(), "a汉字🙂z");
    }

    #[test]
    fn primitive_edit_preserves_untouched_crlf_bytes() {
        let mut buffer = DocumentBuffer::from_text("first\r\nsecond\r\nthird");
        replace(&mut buffer, 7, 13, "middle");

        assert_eq!(buffer.materialize_text(), "first\r\nmiddle\r\nthird");
        assert_eq!(buffer.len_lines(), 3);
        assert_eq!(
            must_ok(buffer.line_to_string(LineIndex::new(0))),
            "first\r\n"
        );
        assert_eq!(
            must_ok(buffer.line_to_string(LineIndex::new(1))),
            "middle\r\n"
        );
    }

    #[test]
    fn primitive_no_ops_do_not_increment_revision() {
        let mut buffer = DocumentBuffer::from_text("中文😀");
        let document_end = buffer.len_bytes();
        let same = replace(&mut buffer, 0, document_end, "中文😀");
        assert!(!same.is_changed());
        assert_eq!(same.before_revision(), DocumentRevision::INITIAL);
        assert_eq!(same.after_revision(), DocumentRevision::INITIAL);

        let empty = replace(&mut buffer, 0, 0, "");
        assert!(!empty.is_changed());
        assert_eq!(buffer.revision(), DocumentRevision::INITIAL);
        assert_eq!(buffer.materialize_text(), "中文😀");
    }

    #[test]
    fn invalid_and_exhausted_primitive_edits_are_atomic() {
        let mut invalid = DocumentBuffer::from_text("中😀");
        let before = invalid.materialize_text();
        let before_revision = invalid.revision();
        let result = invalid.replace_primitive(span(1, 3), "x");

        assert!(matches!(
            result,
            Err(DocumentError::InvalidUtf8Boundary { requested: 1, .. })
        ));
        assert_eq!(invalid.materialize_text(), before);
        assert_eq!(invalid.revision(), before_revision);

        let mut exhausted = DocumentBuffer::from_text("abc");
        exhausted.revision = DocumentRevision(u64::MAX);
        let no_op = must_ok(exhausted.replace_primitive(span(0, 3), "abc"));
        assert!(!no_op.is_changed());
        assert_eq!(no_op.after_revision().get(), u64::MAX);

        let result = exhausted.replace_primitive(span(0, 1), "z");
        assert_eq!(
            result,
            Err(DocumentError::RevisionExhausted { current: u64::MAX })
        );
        assert_eq!(exhausted.materialize_text(), "abc");
        assert_eq!(exhausted.revision().get(), u64::MAX);
    }

    #[test]
    fn snapshot_shares_then_isolates_storage_and_revision() {
        assert_send_sync::<DocumentSnapshot>();

        let mut buffer = DocumentBuffer::from_text("before\r\n中文😀");
        let snapshot = buffer.snapshot();
        let snapshot_clone = snapshot.clone();
        assert!(buffer.rope.is_instance(&snapshot.rope));
        assert!(snapshot.rope.is_instance(&snapshot_clone.rope));
        assert_eq!(snapshot.revision(), DocumentRevision::INITIAL);

        replace(&mut buffer, 0, 6, "after");

        assert_eq!(buffer.materialize_text(), "after\r\n中文😀");
        assert_eq!(buffer.revision().get(), 1);
        assert_eq!(snapshot.materialize_text(), "before\r\n中文😀");
        assert_eq!(snapshot.revision(), DocumentRevision::INITIAL);
        assert!(!buffer.rope.is_instance(&snapshot.rope));
        assert_eq!(snapshot.len_bytes(), "before\r\n中文😀".len());
        assert_eq!(
            must_ok(snapshot.utf8_to_utf16(Utf8Offset::new(snapshot.len_bytes()))).get(),
            "before\r\n中文😀".encode_utf16().count()
        );
        assert_eq!(
            must_ok(snapshot.line_to_string(LineIndex::new(0))),
            "before\r\n"
        );
        assert_eq!(snapshot.chunks().collect::<String>(), "before\r\n中文😀");
    }

    #[test]
    fn constructs_and_queries_one_megabyte_document() {
        const ONE_MIB: usize = 1024 * 1024;
        let text = "a".repeat(ONE_MIB);
        let buffer = DocumentBuffer::from_text(&text);
        drop(text);

        assert_eq!(buffer.len_bytes(), ONE_MIB);
        assert_eq!(buffer.len_chars(), ONE_MIB);
        assert_eq!(buffer.len_utf16(), ONE_MIB);
        assert_eq!(buffer.len_lines(), 1);
        assert_eq!(
            must_ok(buffer.utf8_to_char(Utf8Offset::new(ONE_MIB))),
            CharOffset::new(ONE_MIB)
        );
    }

    #[test]
    fn ten_megabyte_document_supports_conversion_edit_snapshot_and_lines() {
        const TEN_MIB: usize = 10 * 1024 * 1024;
        const UNIT: &str = "0123456789abcdef😀\r\n";
        let repeat_count = (TEN_MIB / UNIT.len()) + 1;
        let text = UNIT.repeat(repeat_count);
        let expected_len = text.len();
        let chars_per_unit = UNIT.chars().count();
        let utf16_per_unit = UNIT.encode_utf16().count();
        let middle_unit = repeat_count / 2;
        let middle_byte = middle_unit * UNIT.len();
        let middle_char = middle_unit * chars_per_unit;
        let middle_utf16 = middle_unit * utf16_per_unit;
        let mut buffer = DocumentBuffer::from_text(&text);
        drop(text);

        assert!(buffer.len_bytes() >= TEN_MIB);
        assert_eq!(buffer.len_bytes(), expected_len);
        assert_eq!(
            must_ok(buffer.utf8_to_char(Utf8Offset::new(middle_byte))).get(),
            middle_char
        );
        assert_eq!(
            must_ok(buffer.utf8_to_utf16(Utf8Offset::new(middle_byte))).get(),
            middle_utf16
        );
        assert_eq!(
            must_ok(buffer.utf8_to_line(Utf8Offset::new(middle_byte))).get(),
            middle_unit
        );
        assert_eq!(
            must_ok(buffer.line_start_utf8(LineIndex::new(middle_unit))).get(),
            middle_byte
        );

        let snapshot = buffer.snapshot();
        assert!(buffer.rope.is_instance(&snapshot.rope));
        let outcome = replace(&mut buffer, middle_byte, middle_byte, "中");
        assert!(outcome.is_changed());
        assert_eq!(buffer.len_bytes(), expected_len + "中".len());
        assert_eq!(snapshot.len_bytes(), expected_len);
        assert_eq!(snapshot.revision(), DocumentRevision::INITIAL);
        assert_eq!(buffer.revision().get(), 1);
        assert!(!buffer.rope.is_instance(&snapshot.rope));
        assert_eq!(
            must_ok(buffer.slice_to_string(span(middle_byte, middle_byte + "中".len()))),
            "中"
        );
    }

    #[test]
    fn committed_transaction_undo_and_redo_restore_exact_directional_selections() {
        let mut buffer = DocumentBuffer::from_text("hello world");
        let selection_before = Selection::new(
            TextAnchor::after(Utf8Offset::new(11)),
            TextAnchor::before(Utf8Offset::new(6)),
        );
        let replacement = "中文😀";
        let selection_after = Selection::new(
            TextAnchor::after(Utf8Offset::new(6 + replacement.len())),
            TextAnchor::before(Utf8Offset::new(6)),
        );
        let edit = transaction(
            &buffer,
            vec![TextEdit::new(span(6, 11), replacement)],
            selection_before,
            selection_after,
            EditKind::Replace,
        );

        let applied = must_ok(buffer.apply_transaction(edit));
        assert!(applied.is_changed());
        assert!(applied.is_committed_to_history());
        assert_eq!(buffer.materialize_text(), "hello 中文😀");
        assert_eq!(buffer.undo_history().undo_len(), 1);
        assert!(buffer.is_dirty());

        let undone = must_ok(buffer.undo());
        let undone = match undone {
            Some(value) => value,
            None => unreachable!("committed transaction must be undoable"),
        };
        assert_eq!(undone.direction(), HistoryDirection::Undo);
        assert_eq!(undone.selection_after(), selection_before);
        assert!(undone.selection_after().is_reversed());
        assert_eq!(buffer.materialize_text(), "hello world");
        assert!(!buffer.is_dirty());

        let redone = must_ok(buffer.redo());
        let redone = match redone {
            Some(value) => value,
            None => unreachable!("undone transaction must be redoable"),
        };
        assert_eq!(redone.direction(), HistoryDirection::Redo);
        assert_eq!(redone.selection_after(), selection_after);
        assert!(redone.selection_after().is_reversed());
        assert_eq!(buffer.materialize_text(), "hello 中文😀");
    }

    #[test]
    fn unordered_multi_edit_applies_right_to_left_and_undoes_as_one_unit() {
        let mut buffer = DocumentBuffer::from_text("abcdef");
        let before = collapsed(0, AnchorBias::Before);
        let after = collapsed(7, AnchorBias::After);
        let edit = transaction(
            &buffer,
            vec![
                TextEdit::new(span(4, 6), "XY"),
                TextEdit::new(span(1, 3), "中"),
            ],
            before,
            after,
            EditKind::Replace,
        );

        let outcome = must_ok(buffer.apply_transaction(edit));
        assert_eq!(outcome.changed_edit_count(), 2);
        assert_eq!(buffer.revision().get(), 2);
        assert_eq!(buffer.materialize_text(), "a中dXY");
        assert_eq!(buffer.undo_history().undo_len(), 1);

        let undo = must_ok(buffer.undo());
        assert!(undo.is_some());
        assert_eq!(buffer.materialize_text(), "abcdef");
        assert_eq!(buffer.revision().get(), 4);
        let redo = must_ok(buffer.redo());
        assert!(redo.is_some());
        assert_eq!(buffer.materialize_text(), "a中dXY");
        assert_eq!(buffer.revision().get(), 6);
    }

    #[test]
    fn adjacent_deletions_with_converged_after_ranges_undo_in_original_order() {
        let mut buffer = DocumentBuffer::from_text("abcdef");
        let edit = transaction(
            &buffer,
            vec![TextEdit::new(span(1, 3), ""), TextEdit::new(span(3, 5), "")],
            collapsed(5, AnchorBias::After),
            collapsed(1, AnchorBias::After),
            EditKind::Delete,
        );

        must_ok(buffer.apply_transaction(edit));
        assert_eq!(buffer.materialize_text(), "af");
        must_ok(buffer.undo());
        assert_eq!(buffer.materialize_text(), "abcdef");
        must_ok(buffer.redo());
        assert_eq!(buffer.materialize_text(), "af");
    }

    #[test]
    fn no_op_transaction_preserves_revision_dirty_state_and_redo() {
        let mut buffer = DocumentBuffer::from_text("abc");
        let inserted = transaction(
            &buffer,
            vec![TextEdit::new(span(3, 3), "x")],
            collapsed(3, AnchorBias::Before),
            collapsed(4, AnchorBias::After),
            EditKind::Insert,
        );
        must_ok(buffer.apply_transaction(inserted));
        must_ok(buffer.undo());
        assert!(buffer.can_redo());
        assert!(!buffer.is_dirty());
        let revision = buffer.revision();

        let no_op = transaction(
            &buffer,
            vec![TextEdit::new(span(0, 3), "abc")],
            collapsed(0, AnchorBias::Before),
            collapsed(3, AnchorBias::After),
            EditKind::Replace,
        );
        let outcome = must_ok(buffer.apply_transaction(no_op));
        assert!(!outcome.is_changed());
        assert!(!outcome.is_committed_to_history());
        assert_eq!(buffer.revision(), revision);
        assert!(buffer.can_redo());
        assert!(!buffer.is_dirty());
        assert_eq!(buffer.undo_history().undo_len(), 0);
    }

    #[test]
    fn actual_anchor_transform_excludes_content_no_op_edits() {
        let mut buffer = DocumentBuffer::from_text("abcdef");
        let request = transaction(
            &buffer,
            vec![
                TextEdit::new(span(1, 3), "bc"),
                TextEdit::new(span(6, 6), "X"),
            ],
            collapsed(2, AnchorBias::After),
            collapsed(2, AnchorBias::After),
            EditKind::Replace,
        );
        let outcome = must_ok(buffer.apply_transaction(request));
        let inside_no_op = TextAnchor::after(Utf8Offset::new(2));
        let migrated = must_ok(outcome.anchor_transform().transform_anchor(inside_no_op));

        assert_eq!(buffer.materialize_text(), "abcdefX");
        assert_eq!(outcome.changed_edit_count(), 1);
        assert_eq!(outcome.anchor_transform().len(), 1);
        assert_eq!(migrated, inside_no_op);
    }

    #[test]
    fn invalid_transaction_is_atomic_and_does_not_clear_redo() {
        let mut buffer = DocumentBuffer::from_text("中😀");
        let valid = transaction(
            &buffer,
            vec![TextEdit::new(span(7, 7), "x")],
            collapsed(7, AnchorBias::Before),
            collapsed(8, AnchorBias::After),
            EditKind::Insert,
        );
        must_ok(buffer.apply_transaction(valid));
        must_ok(buffer.undo());
        let revision = buffer.revision();
        assert!(buffer.can_redo());

        let invalid = transaction(
            &buffer,
            vec![TextEdit::new(span(1, 3), "x")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Replace,
        );
        assert!(matches!(
            buffer.apply_transaction(invalid),
            Err(TransactionError::Document(
                DocumentError::InvalidUtf8Boundary { requested: 1, .. }
            ))
        ));
        assert_eq!(buffer.materialize_text(), "中😀");
        assert_eq!(buffer.revision(), revision);
        assert!(buffer.can_redo());
        assert_eq!(buffer.undo_history().undo_len(), 0);
    }

    #[test]
    fn history_fragment_mismatch_fails_atomically_and_restores_stack_entry() {
        let mut buffer = DocumentBuffer::from_text("abc");
        let edit = transaction(
            &buffer,
            vec![TextEdit::new(span(1, 2), "X")],
            collapsed(1, AnchorBias::Before),
            collapsed(2, AnchorBias::After),
            EditKind::Replace,
        );
        must_ok(buffer.apply_transaction(edit));
        replace(&mut buffer, 1, 2, "Y");
        let revision = buffer.revision();

        assert!(matches!(
            buffer.undo(),
            Err(TransactionError::HistoryContentMismatch { edit_index: 0, .. })
        ));
        assert_eq!(buffer.materialize_text(), "aYc");
        assert_eq!(buffer.revision(), revision);
        assert!(buffer.can_undo());
        assert!(!buffer.can_redo());
    }

    #[test]
    fn explicit_transaction_group_undoes_and_redoes_as_one_stack_unit() {
        let mut buffer = DocumentBuffer::new();
        let group = crate::transaction::TransactionGroup::new(42);
        let first = transaction(
            &buffer,
            vec![TextEdit::new(span(0, 0), "a")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Insert,
        )
        .with_group(group);
        must_ok(buffer.apply_transaction(first));
        let second = transaction(
            &buffer,
            vec![TextEdit::new(span(1, 1), "b")],
            collapsed(1, AnchorBias::After),
            collapsed(2, AnchorBias::After),
            EditKind::Insert,
        )
        .with_group(group);
        must_ok(buffer.apply_transaction(second));

        assert_eq!(buffer.materialize_text(), "ab");
        assert_eq!(buffer.undo_history().undo_len(), 1);
        let undo = match must_ok(buffer.undo()) {
            Some(value) => value,
            None => unreachable!("group must be undoable"),
        };
        assert_eq!(undo.transaction_count(), 2);
        assert_eq!(undo.selection_after(), collapsed(0, AnchorBias::Before));
        assert_eq!(buffer.materialize_text(), "");
        let redo = match must_ok(buffer.redo()) {
            Some(value) => value,
            None => unreachable!("group must be redoable"),
        };
        assert_eq!(redo.transaction_count(), 2);
        assert_eq!(buffer.materialize_text(), "ab");
    }

    #[test]
    fn save_point_breaks_explicit_grouping_so_undo_can_return_to_saved_state() {
        let mut buffer = DocumentBuffer::new();
        let group = crate::transaction::TransactionGroup::new(9);
        let first = transaction(
            &buffer,
            vec![TextEdit::new(span(0, 0), "a")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Insert,
        )
        .with_group(group);
        must_ok(buffer.apply_transaction(first));
        acknowledge_current_state_as_saved(&mut buffer);

        let second = transaction(
            &buffer,
            vec![TextEdit::new(span(1, 1), "b")],
            collapsed(1, AnchorBias::Before),
            collapsed(2, AnchorBias::After),
            EditKind::Insert,
        )
        .with_group(group);
        must_ok(buffer.apply_transaction(second));
        assert_eq!(buffer.undo_history().undo_len(), 2);
        assert!(buffer.is_dirty());

        must_ok(buffer.undo());
        assert_eq!(buffer.materialize_text(), "a");
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn save_point_identity_handles_undo_redo_and_branching() {
        let mut buffer = DocumentBuffer::new();
        assert!(!buffer.is_dirty());
        let first = transaction(
            &buffer,
            vec![TextEdit::new(span(0, 0), "a")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Insert,
        );
        must_ok(buffer.apply_transaction(first));
        assert!(buffer.is_dirty());
        must_ok(buffer.undo());
        assert!(!buffer.is_dirty());
        must_ok(buffer.redo());
        assert!(buffer.is_dirty());
        acknowledge_current_state_as_saved(&mut buffer);
        assert!(!buffer.is_dirty());

        must_ok(buffer.undo());
        assert!(buffer.is_dirty());
        let branch = transaction(
            &buffer,
            vec![TextEdit::new(span(0, 0), "b")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Insert,
        );
        must_ok(buffer.apply_transaction(branch));
        assert_eq!(buffer.materialize_text(), "b");
        assert!(buffer.is_dirty());
        assert!(!buffer.can_redo());
    }

    #[test]
    fn asynchronous_save_acknowledges_the_captured_state_not_later_edits() {
        let mut buffer = DocumentBuffer::from_text("state A");
        let (snapshot, candidate) = must_ok(buffer.snapshot_for_save());
        let later = transaction(
            &buffer,
            vec![TextEdit::new(span(6, 7), "B")],
            collapsed(6, AnchorBias::Before),
            collapsed(7, AnchorBias::After),
            EditKind::Replace,
        );
        must_ok(buffer.apply_transaction(later));
        assert_eq!(buffer.materialize_text(), "state B");

        must_ok(buffer.acknowledge_saved(&candidate));
        assert_eq!(snapshot.materialize_text(), "state A");
        assert!(buffer.is_dirty());

        let mut other = DocumentBuffer::from_text("other");
        let (_, foreign) = must_ok(other.snapshot_for_save());
        let saved_before = buffer.save_point();
        assert_eq!(
            buffer.acknowledge_saved(&foreign),
            Err(TransactionError::SavePointDocumentMismatch)
        );
        assert_eq!(buffer.save_point(), saved_before);
        assert!(buffer.is_dirty());
    }

    #[test]
    fn save_snapshot_capture_breaks_grouping_before_background_io() {
        let mut buffer = DocumentBuffer::new();
        let group = crate::transaction::TransactionGroup::new(77);
        let first = transaction(
            &buffer,
            vec![TextEdit::new(span(0, 0), "a")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Insert,
        )
        .with_group(group);
        must_ok(buffer.apply_transaction(first));
        let (snapshot, candidate) = must_ok(buffer.snapshot_for_save());

        let second = transaction(
            &buffer,
            vec![TextEdit::new(span(1, 1), "b")],
            collapsed(1, AnchorBias::Before),
            collapsed(2, AnchorBias::After),
            EditKind::Insert,
        )
        .with_group(group);
        must_ok(buffer.apply_transaction(second));
        assert_eq!(buffer.undo_history().undo_len(), 2);
        must_ok(buffer.acknowledge_saved(&candidate));
        assert_eq!(snapshot.materialize_text(), "a");
        assert!(buffer.is_dirty());

        must_ok(buffer.undo());
        assert_eq!(buffer.materialize_text(), "a");
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn composition_updates_are_transient_and_commit_creates_one_history_item() {
        let mut buffer = DocumentBuffer::from_text("abc");
        let prior = transaction(
            &buffer,
            vec![TextEdit::new(span(3, 3), "X")],
            collapsed(3, AnchorBias::Before),
            collapsed(4, AnchorBias::After),
            EditKind::Insert,
        );
        must_ok(buffer.apply_transaction(prior));
        must_ok(buffer.undo());
        assert!(buffer.can_redo());
        let original_selection = collapsed(1, AnchorBias::After);
        let first = transient(&buffer, 1, 1, "中", collapsed(4, AnchorBias::After));
        let begin = must_ok(buffer.begin_composition(first, original_selection));
        assert!(begin.is_changed());
        assert!(!begin.is_committed_to_history());
        assert!(!buffer.is_dirty());
        assert!(!buffer.can_undo());
        assert!(matches!(
            buffer.committed_snapshot(),
            Err(TransactionError::CompositionInProgress { .. })
        ));

        let second = transient(&buffer, 1, 4, "中文", collapsed(7, AnchorBias::After));
        must_ok(buffer.update_composition(second));
        assert_eq!(buffer.materialize_text(), "a中文bc");
        assert!(!buffer.is_dirty());
        assert_eq!(buffer.undo_history().undo_len(), 0);

        let commit = transient(&buffer, 1, 7, "中文", collapsed(7, AnchorBias::After));
        let committed = must_ok(buffer.commit_composition(commit));
        assert!(!committed.is_changed());
        assert!(committed.is_committed_to_history());
        assert!(buffer.composition().is_none());
        assert!(buffer.is_dirty());
        assert_eq!(buffer.undo_history().undo_len(), 1);
        assert!(!buffer.can_redo());
        assert_eq!(buffer.materialize_text(), "a中文bc");

        let undo = match must_ok(buffer.undo()) {
            Some(value) => value,
            None => unreachable!("composition commit must be undoable"),
        };
        assert_eq!(undo.selection_after(), original_selection);
        assert_eq!(buffer.materialize_text(), "abc");
        assert!(!buffer.is_dirty());
        must_ok(buffer.redo());
        assert_eq!(buffer.materialize_text(), "a中文bc");
    }

    #[test]
    fn composition_cancel_restores_bytes_selection_and_existing_redo() {
        let mut buffer = DocumentBuffer::from_text("abc");
        let committed = transaction(
            &buffer,
            vec![TextEdit::new(span(3, 3), "X")],
            collapsed(3, AnchorBias::Before),
            collapsed(4, AnchorBias::After),
            EditKind::Insert,
        );
        must_ok(buffer.apply_transaction(committed));
        must_ok(buffer.undo());
        assert!(buffer.can_redo());
        assert!(!buffer.is_dirty());

        let original_selection = Selection::new(
            TextAnchor::after(Utf8Offset::new(2)),
            TextAnchor::before(Utf8Offset::new(1)),
        );
        let begin = transient(&buffer, 1, 2, "中", collapsed(4, AnchorBias::After));
        must_ok(buffer.begin_composition(begin, original_selection));
        let update = transient(&buffer, 1, 4, "😀", collapsed(5, AnchorBias::After));
        must_ok(buffer.update_composition(update));
        let cancelled = must_ok(buffer.cancel_composition(buffer.revision()));
        assert_eq!(cancelled.selection_after(), original_selection);
        assert_eq!(buffer.materialize_text(), "abc");
        assert!(buffer.can_redo());
        assert!(!buffer.can_undo());
        assert!(!buffer.is_dirty());
        assert!(buffer.composition().is_none());
    }

    #[test]
    fn empty_marked_text_cancels_active_composition_and_is_ignored_when_inactive() {
        let mut buffer = DocumentBuffer::from_text("abc");
        assert_eq!(
            must_ok(buffer.unmark_composition(buffer.revision())),
            CompositionUnmarkOutcome::Inactive
        );
        let original_selection = Selection::new(
            TextAnchor::after(Utf8Offset::new(2)),
            TextAnchor::before(Utf8Offset::new(1)),
        );
        let ignored = transient(&buffer, 1, 2, "", collapsed(2, AnchorBias::After));
        let ignored = must_ok(buffer.begin_composition(ignored, original_selection));
        assert!(!ignored.is_changed());
        assert_eq!(ignored.selection_after(), original_selection);
        assert!(buffer.composition().is_none());
        assert_eq!(buffer.materialize_text(), "abc");

        let begin = transient(&buffer, 1, 2, "中", collapsed(4, AnchorBias::After));
        must_ok(buffer.begin_composition(begin, original_selection));
        assert_eq!(
            must_ok(buffer.unmark_composition(buffer.revision())),
            CompositionUnmarkOutcome::Ambiguous
        );
        assert!(buffer.composition().is_some());
        let empty = transient(&buffer, 1, 4, "", collapsed(1, AnchorBias::After));
        let cancelled = must_ok(buffer.update_composition(empty));
        assert!(cancelled.is_changed());
        assert_eq!(cancelled.selection_after(), original_selection);
        assert_eq!(buffer.materialize_text(), "abc");
        assert!(buffer.composition().is_none());
        assert!(!buffer.can_undo());
        assert!(!buffer.is_dirty());

        let inactive = transient(&buffer, 0, 0, "", collapsed(0, AnchorBias::Before));
        let inactive = must_ok(buffer.update_composition(inactive));
        assert!(!inactive.is_changed());
        assert!(!inactive.should_parse());
        assert_eq!(buffer.materialize_text(), "abc");
    }

    #[test]
    fn composition_returning_to_original_text_does_not_pollute_history() {
        let mut buffer = DocumentBuffer::from_text("abc");
        let prior = transaction(
            &buffer,
            vec![TextEdit::new(span(3, 3), "X")],
            collapsed(3, AnchorBias::Before),
            collapsed(4, AnchorBias::After),
            EditKind::Insert,
        );
        must_ok(buffer.apply_transaction(prior));
        must_ok(buffer.undo());
        assert!(buffer.can_redo());
        let begin = transient(&buffer, 1, 2, "中", collapsed(4, AnchorBias::After));
        must_ok(buffer.begin_composition(begin, collapsed(1, AnchorBias::Before)));
        let commit = transient(&buffer, 1, 4, "b", collapsed(2, AnchorBias::After));
        let outcome = must_ok(buffer.commit_composition(commit));

        assert!(outcome.is_changed());
        assert!(!outcome.is_committed_to_history());
        assert_eq!(buffer.materialize_text(), "abc");
        assert!(!buffer.is_dirty());
        assert!(!buffer.can_undo());
        assert!(buffer.can_redo());
    }

    #[test]
    fn active_composition_blocks_committed_edit_history_and_save_boundaries() {
        let mut buffer = DocumentBuffer::from_text("abc");
        let begin = transient(&buffer, 0, 0, "中", collapsed(3, AnchorBias::After));
        must_ok(buffer.begin_composition(begin, collapsed(0, AnchorBias::Before)));
        let ordinary = transaction(
            &buffer,
            vec![TextEdit::new(span(0, 0), "x")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Insert,
        );

        assert!(matches!(
            buffer.apply_transaction(ordinary),
            Err(TransactionError::CompositionInProgress { .. })
        ));
        assert!(matches!(
            buffer.undo(),
            Err(TransactionError::CompositionInProgress { .. })
        ));
        assert!(matches!(
            buffer.redo(),
            Err(TransactionError::CompositionInProgress { .. })
        ));
        assert!(matches!(
            buffer.snapshot_for_save(),
            Err(TransactionError::CompositionInProgress { .. })
        ));
        assert_eq!(buffer.materialize_text(), "中abc");
    }

    #[test]
    fn stale_revision_and_revision_exhaustion_leave_transactions_atomic() {
        let mut stale = DocumentBuffer::from_text("abc");
        let request = must_ok(EditTransaction::try_new(
            vec![TextEdit::new(span(0, 1), "x")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Replace,
            DocumentRevision::INITIAL,
        ));
        replace(&mut stale, 3, 3, "z");
        let before = stale.materialize_text();
        assert!(matches!(
            stale.apply_transaction(request),
            Err(TransactionError::StaleRevision { .. })
        ));
        assert_eq!(stale.materialize_text(), before);
        assert!(!stale.can_undo());

        let mut exhausted = DocumentBuffer::from_text("abc");
        exhausted.revision = DocumentRevision(u64::MAX);
        let request = transaction(
            &exhausted,
            vec![TextEdit::new(span(0, 1), "x")],
            collapsed(0, AnchorBias::Before),
            collapsed(1, AnchorBias::After),
            EditKind::Replace,
        );
        assert!(matches!(
            exhausted.apply_transaction(request),
            Err(TransactionError::Document(
                DocumentError::RevisionExhausted { .. }
            ))
        ));
        assert_eq!(exhausted.materialize_text(), "abc");
        assert!(!exhausted.can_undo());
        assert!(!exhausted.is_dirty());

        let mut multi = DocumentBuffer::from_text("ab");
        multi.revision = DocumentRevision(u64::MAX - 1);
        let request = transaction(
            &multi,
            vec![
                TextEdit::new(span(0, 1), "x"),
                TextEdit::new(span(1, 2), "y"),
            ],
            collapsed(0, AnchorBias::Before),
            collapsed(2, AnchorBias::After),
            EditKind::Replace,
        );
        assert!(matches!(
            multi.apply_transaction(request),
            Err(TransactionError::Document(
                DocumentError::RevisionExhausted { current: u64::MAX }
            ))
        ));
        assert_eq!(multi.materialize_text(), "ab");
        assert_eq!(multi.revision().get(), u64::MAX - 1);
        assert!(!multi.can_undo());

        let mut composition = DocumentBuffer::from_text("abc");
        composition.revision = DocumentRevision(u64::MAX - 1);
        let begin = transient(&composition, 0, 1, "x", collapsed(1, AnchorBias::After));
        assert!(matches!(
            composition.begin_composition(begin, collapsed(0, AnchorBias::Before)),
            Err(TransactionError::Document(
                DocumentError::RevisionExhausted { current }
            )) if current == u64::MAX - 1
        ));
        assert_eq!(composition.materialize_text(), "abc");
        assert!(composition.composition().is_none());
    }

    #[test]
    fn ten_megabyte_transaction_retains_only_affected_history_fragments() {
        const TEN_MIB: usize = 10 * 1024 * 1024;
        let text = "a".repeat(TEN_MIB);
        let mut buffer = DocumentBuffer::from_text(&text);
        drop(text);
        let snapshot = buffer.snapshot();
        assert!(buffer.rope.is_instance(&snapshot.rope));
        let middle = TEN_MIB / 2;
        let edit = transaction(
            &buffer,
            vec![TextEdit::new(span(middle, middle), "中")],
            collapsed(middle, AnchorBias::Before),
            collapsed(middle + "中".len(), AnchorBias::After),
            EditKind::Insert,
        );

        must_ok(buffer.apply_transaction(edit));
        assert_eq!(buffer.len_bytes(), TEN_MIB + "中".len());
        assert_eq!(
            buffer.undo_history().retained_text_bytes(),
            Some("中".len())
        );
        assert_eq!(snapshot.len_bytes(), TEN_MIB);
        assert!(!buffer.rope.is_instance(&snapshot.rope));
        must_ok(buffer.undo());
        assert_eq!(buffer.len_bytes(), TEN_MIB);
        must_ok(buffer.redo());
        assert_eq!(buffer.len_bytes(), TEN_MIB + "中".len());
    }

    #[test]
    fn internal_attachment_migration_freezes_edits_and_rolls_back_exact_bytes() {
        let temporary = "![image](umark-temp-asset://aaaaaaaaaaaaaaaa/1111111111111111)";
        let mut buffer = DocumentBuffer::from_text(temporary);
        let migration = transaction(
            &buffer,
            vec![TextEdit::new(
                span(9, temporary.len().saturating_sub(1)),
                "./assets/Saved/image.png",
            )],
            collapsed(temporary.len(), AnchorBias::After),
            collapsed(33, AnchorBias::After),
            EditKind::AttachmentMigration,
        );
        let (token, outcome) = must_ok(buffer.begin_internal_migration(migration));
        assert!(outcome.is_changed());
        assert!(!outcome.is_committed_to_history());
        assert!(
            buffer
                .materialize_text()
                .contains("./assets/Saved/image.png")
        );
        let blocked = transaction(
            &buffer,
            vec![TextEdit::new(span(0, 0), "new edit")],
            collapsed(0, AnchorBias::Before),
            collapsed(8, AnchorBias::After),
            EditKind::Insert,
        );
        assert!(matches!(
            buffer.apply_transaction(blocked),
            Err(TransactionError::InternalMigrationInProgress { .. })
        ));
        let migrated_revision = buffer.revision();
        must_ok(buffer.rollback_internal_migration(&token));
        assert_eq!(buffer.materialize_text(), temporary);
        assert!(buffer.revision() > migrated_revision);
        assert!(!buffer.is_dirty());
        assert!(!buffer.can_undo());
    }

    #[test]
    fn committed_attachment_migration_is_a_clean_non_undoable_save_baseline() {
        let temporary = "umark-temp-asset://aaaaaaaaaaaaaaaa/1111111111111111";
        let mut buffer = DocumentBuffer::from_text(temporary);
        let migration = transaction(
            &buffer,
            vec![TextEdit::new(
                span(0, temporary.len()),
                "./assets/Saved/image.png",
            )],
            collapsed(0, AnchorBias::Before),
            collapsed(24, AnchorBias::After),
            EditKind::AttachmentMigration,
        );
        let (token, _) = must_ok(buffer.begin_internal_migration(migration));
        must_ok(buffer.commit_internal_migration(&token));
        assert_eq!(buffer.materialize_text(), "./assets/Saved/image.png");
        assert!(!buffer.is_dirty());
        assert!(!buffer.can_undo());
        assert!(!buffer.can_redo());
    }

    #[test]
    fn ten_mib_markdown_with_temporary_image_migrates_without_partial_history() {
        const TEN_MIB: usize = 10 * 1024 * 1024;
        let temporary = "umark-temp-asset://aaaaaaaaaaaaaaaa/1111111111111111";
        let prefix_len = TEN_MIB.saturating_sub(temporary.len());
        let mut text = "x".repeat(prefix_len);
        text.push_str(temporary);
        let mut buffer = DocumentBuffer::from_text(&text);
        drop(text);
        let replacement = "./assets/Saved/image.png";
        let migration = transaction(
            &buffer,
            vec![TextEdit::new(span(prefix_len, TEN_MIB), replacement)],
            collapsed(TEN_MIB, AnchorBias::After),
            collapsed(prefix_len + replacement.len(), AnchorBias::After),
            EditKind::AttachmentMigration,
        );
        let (token, _) = must_ok(buffer.begin_internal_migration(migration));
        assert_eq!(buffer.len_bytes(), prefix_len + replacement.len());
        assert_eq!(
            buffer.snapshot().len_bytes(),
            prefix_len + replacement.len()
        );
        assert!(!buffer.can_undo());
        must_ok(buffer.rollback_internal_migration(&token));
        assert_eq!(buffer.len_bytes(), TEN_MIB);
        assert!(buffer.materialize_text().ends_with(temporary));
        assert!(!buffer.is_dirty());
    }
}
