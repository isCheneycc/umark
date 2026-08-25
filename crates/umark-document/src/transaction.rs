//! Public transaction values and crate-internal applied edit records.

use core::fmt;

use crate::{
    anchor::{AnchorTransform, AnchorTransformError, TextAnchor},
    buffer::DocumentRevision,
    offset::{DocumentError, Utf8Offset},
    selection::Selection,
    span::SourceSpan,
    undo::ContentStateId,
};

/// Describes the user-visible intent behind an edit transaction.
///
/// Every editor surface submits the same transaction type. The kind is
/// descriptive metadata for history, diagnostics, and future grouping; it
/// never selects a separate mutation implementation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum EditKind {
    /// Direct text insertion, including ordinary typing.
    Insert,
    /// Deletion initiated by a text command.
    Delete,
    /// Replacement of an existing source span.
    Replace,
    /// Clipboard paste.
    Paste,
    /// A formatting command represented as source edits.
    Format,
    /// An edit originating from the Markdown source editor.
    Source,
    /// An edit originating from the rich editor.
    Rich,
    /// Image source insertion or replacement.
    Image,
    /// Internal URI replacement during first-save attachment migration.
    AttachmentMigration,
    /// A file-conflict or collaboration merge result.
    Merge,
    /// The single committed history item produced by an input-method
    /// composition.
    CompositionCommit,
}

impl fmt::Display for EditKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Insert => "insert",
            Self::Delete => "delete",
            Self::Replace => "replace",
            Self::Paste => "paste",
            Self::Format => "format",
            Self::Source => "source",
            Self::Rich => "rich",
            Self::Image => "image",
            Self::AttachmentMigration => "attachment migration",
            Self::Merge => "merge",
            Self::CompositionCommit => "composition commit",
        })
    }
}

/// One replacement expressed in the document coordinates before a
/// transaction begins.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextEdit {
    range: SourceSpan,
    replacement: String,
}

impl TextEdit {
    /// Creates a replacement of `range` with `replacement`.
    #[must_use]
    pub fn new(range: SourceSpan, replacement: impl Into<String>) -> Self {
        Self {
            range,
            replacement: replacement.into(),
        }
    }

    /// Returns the half-open UTF-8 range in pre-transaction coordinates.
    #[must_use]
    pub const fn range(&self) -> SourceSpan {
        self.range
    }

    /// Returns the replacement text without allocating.
    #[must_use]
    pub fn replacement(&self) -> &str {
        &self.replacement
    }

    /// Returns the UTF-8 byte length of the replacement.
    #[must_use]
    pub fn replacement_len_bytes(&self) -> usize {
        self.replacement.len()
    }

    pub(crate) fn into_parts(self) -> (SourceSpan, String) {
        (self.range, self.replacement)
    }
}

/// An explicit token that combines adjacent committed transactions into one
/// undo/redo stack unit.
///
/// Transactions with the same non-`None` token are grouped only while they
/// remain adjacent in the undo history. An ungrouped transaction always forms
/// its own stack unit. Callers should allocate a fresh token for each logical
/// command rather than reuse a global constant.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TransactionGroup(u64);

impl TransactionGroup {
    /// Creates an explicit group token.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the caller-managed token value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A validated, revision-guarded set of non-overlapping source replacements.
///
/// Edits are normalized into ascending pre-transaction UTF-8 order. Applying
/// them from last to first keeps every range valid without rebasing later
/// coordinates. Two edits with the same start coordinate are rejected because
/// the ordering between an insertion and a replacement would otherwise depend
/// on an implicit tie-break rule.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditTransaction {
    edits: Box<[TextEdit]>,
    original_indices: Box<[usize]>,
    selection_before: Selection,
    selection_after: Selection,
    kind: EditKind,
    expected_revision: DocumentRevision,
    group: Option<TransactionGroup>,
}

impl EditTransaction {
    /// Validates and creates an ungrouped transaction.
    ///
    /// The transaction may contain zero edits; applying such a transaction is
    /// a no-op and must not create history. Bounds and exact UTF-8 boundaries
    /// are validated by the receiving document because they depend on its
    /// current contents.
    ///
    /// # Errors
    ///
    /// Returns [`TransactionError::OverlappingEdits`] for overlapping source
    /// ranges and [`TransactionError::AmbiguousEditOrder`] when two edits have
    /// the same start coordinate.
    pub fn try_new(
        edits: impl IntoIterator<Item = TextEdit>,
        selection_before: Selection,
        selection_after: Selection,
        kind: EditKind,
        expected_revision: DocumentRevision,
    ) -> Result<Self, TransactionError> {
        let mut indexed = edits.into_iter().enumerate().collect::<Vec<_>>();
        indexed.sort_by(|(left_index, left), (right_index, right)| {
            left.range
                .start()
                .cmp(&right.range.start())
                .then_with(|| left.range.end().cmp(&right.range.end()))
                .then_with(|| left_index.cmp(right_index))
        });

        validate_ordered_edits(&indexed)?;

        let mut normalized = Vec::with_capacity(indexed.len());
        let mut original_indices = Vec::with_capacity(indexed.len());
        for (original_index, edit) in indexed {
            normalized.push(edit);
            original_indices.push(original_index);
        }

        Ok(Self {
            edits: normalized.into_boxed_slice(),
            original_indices: original_indices.into_boxed_slice(),
            selection_before,
            selection_after,
            kind,
            expected_revision,
            group: None,
        })
    }

    /// Assigns an explicit undo grouping token.
    #[must_use]
    pub fn with_group(mut self, group: TransactionGroup) -> Self {
        self.group = Some(group);
        self
    }

    /// Returns normalized edits in ascending pre-transaction byte order.
    #[must_use]
    pub fn edits(&self) -> &[TextEdit] {
        &self.edits
    }

    /// Returns the directional selection expected before the transaction.
    #[must_use]
    pub const fn selection_before(&self) -> Selection {
        self.selection_before
    }

    /// Returns the directional selection requested after the transaction.
    #[must_use]
    pub const fn selection_after(&self) -> Selection {
        self.selection_after
    }

    /// Returns the edit's descriptive intent.
    #[must_use]
    pub const fn kind(&self) -> EditKind {
        self.kind
    }

    /// Returns the document revision that must still be current when applied.
    #[must_use]
    pub const fn expected_revision(&self) -> DocumentRevision {
        self.expected_revision
    }

    /// Returns the optional explicit undo group token.
    #[must_use]
    pub const fn group(&self) -> Option<TransactionGroup> {
        self.group
    }

    /// Migrates one anchor through every requested edit in this transaction.
    ///
    /// Each edit is interpreted in the original pre-transaction coordinate
    /// space. Internally, later ranges are rebased with checked arithmetic
    /// before applying the single-edit anchor rule. This is prospective request
    /// geometry and cannot know whether replacement text already equals the
    /// document fragment. Use the [`AnchorTransform`] returned by the applied
    /// [`TransactionOutcome`] when migrating durable anchors; it excludes
    /// content no-ops.
    ///
    /// # Errors
    ///
    /// Returns [`TransactionError::AnchorTransform`] when a transformed
    /// coordinate overflows.
    pub fn transform_anchor(&self, anchor: TextAnchor) -> Result<TextAnchor, TransactionError> {
        let mut transformed = anchor;
        let mut removed_prefix = 0usize;
        let mut inserted_prefix = 0usize;

        for edit in &self.edits {
            let shifted_start = rebase_coordinate(
                edit.range.start(),
                removed_prefix,
                inserted_prefix,
                edit.range,
                edit.replacement.len(),
            )?;
            let shifted_end = rebase_coordinate(
                edit.range.end(),
                removed_prefix,
                inserted_prefix,
                edit.range,
                edit.replacement.len(),
            )?;
            let shifted_span = SourceSpan::try_new(shifted_start, shifted_end)?;
            transformed = transformed.transformed_by(shifted_span, edit.replacement.len())?;

            removed_prefix = removed_prefix.checked_add(edit.range.len_bytes()).ok_or(
                TransactionError::CoordinateOverflow {
                    range: edit.range,
                    replacement_len_bytes: edit.replacement.len(),
                },
            )?;
            inserted_prefix = inserted_prefix.checked_add(edit.replacement.len()).ok_or(
                TransactionError::CoordinateOverflow {
                    range: edit.range,
                    replacement_len_bytes: edit.replacement.len(),
                },
            )?;
        }

        Ok(transformed)
    }

    /// Migrates both selection endpoints while preserving direction and bias.
    ///
    /// # Errors
    ///
    /// Returns the same checked arithmetic errors as [`Self::transform_anchor`].
    pub fn transform_selection(&self, selection: Selection) -> Result<Selection, TransactionError> {
        Ok(Selection::new(
            self.transform_anchor(selection.anchor)?,
            self.transform_anchor(selection.head)?,
        ))
    }

    pub(crate) fn into_parts(self) -> EditTransactionParts {
        EditTransactionParts {
            edits: self.edits,
            original_indices: self.original_indices,
            selection_before: self.selection_before,
            selection_after: self.selection_after,
            kind: self.kind,
            expected_revision: self.expected_revision,
            group: self.group,
        }
    }
}

/// A marked-text replacement that must not enter committed undo history.
///
/// A document applies this request only while managing an input-method
/// composition. Each update is transient: downstream parse and autosave work
/// waits until an explicit composition commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransientEdit {
    edit: TextEdit,
    selection_after: Selection,
    expected_revision: DocumentRevision,
}

impl TransientEdit {
    /// Creates a revision-guarded marked-text update.
    #[must_use]
    pub fn new(
        edit: TextEdit,
        selection_after: Selection,
        expected_revision: DocumentRevision,
    ) -> Self {
        Self {
            edit,
            selection_after,
            expected_revision,
        }
    }

    /// Returns the marked range replacement.
    #[must_use]
    pub const fn edit(&self) -> &TextEdit {
        &self.edit
    }

    /// Returns the selection requested after the marked update.
    #[must_use]
    pub const fn selection_after(&self) -> Selection {
        self.selection_after
    }

    /// Returns the revision that must still be current when applied.
    #[must_use]
    pub const fn expected_revision(&self) -> DocumentRevision {
        self.expected_revision
    }

    pub(crate) fn into_parts(self) -> (TextEdit, Selection, DocumentRevision) {
        (self.edit, self.selection_after, self.expected_revision)
    }
}

/// Read-only state for an active input-method composition.
///
/// The original and current text are only the affected fragments, never a
/// materialized copy of the document. Construction and mutation are
/// crate-private so only [`crate::buffer::DocumentBuffer`] can maintain the
/// invariants between this value and the rope.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompositionTransaction {
    original_range: SourceSpan,
    current_range: SourceSpan,
    original_text: String,
    current_text: String,
    selection_before: Selection,
    selection_current: Selection,
    revision_started: DocumentRevision,
    revision_current: DocumentRevision,
}

/// Result of a platform `unmark_text` signal with no explicit commit intent.
///
/// Umark never guesses that unmark means commit or cancel. An active
/// composition remains active and reports [`Self::Ambiguous`]; an idle
/// document reports [`Self::Inactive`]. The Source Editor adapter must wait
/// for an explicit commit/cancel signal.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CompositionUnmarkOutcome {
    /// No composition was active, so the signal changed nothing.
    Inactive,
    /// Marked text remains active until an explicit resolution arrives.
    Ambiguous,
}

impl CompositionTransaction {
    /// Returns the range replaced when composition began.
    #[must_use]
    pub const fn original_range(&self) -> SourceSpan {
        self.original_range
    }

    /// Returns the range occupied by the current marked text.
    #[must_use]
    pub const fn current_range(&self) -> SourceSpan {
        self.current_range
    }

    /// Returns the source fragment that existed before composition began.
    #[must_use]
    pub fn original_text(&self) -> &str {
        &self.original_text
    }

    /// Returns the current marked-text fragment.
    #[must_use]
    pub fn current_text(&self) -> &str {
        &self.current_text
    }

    /// Returns the selection that existed before composition began.
    #[must_use]
    pub const fn selection_before(&self) -> Selection {
        self.selection_before
    }

    /// Returns the selection belonging to the current marked text.
    #[must_use]
    pub const fn selection_current(&self) -> Selection {
        self.selection_current
    }

    /// Returns the document revision at composition start.
    #[must_use]
    pub const fn revision_started(&self) -> DocumentRevision {
        self.revision_started
    }

    /// Returns the revision after the latest transient update.
    #[must_use]
    pub const fn revision_current(&self) -> DocumentRevision {
        self.revision_current
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "composition captures two exact fragment states and their revisions"
    )]
    pub(crate) fn begin(
        original_range: SourceSpan,
        original_text: String,
        current_range: SourceSpan,
        current_text: String,
        selection_before: Selection,
        selection_current: Selection,
        revision_started: DocumentRevision,
        revision_current: DocumentRevision,
    ) -> Self {
        Self {
            original_range,
            current_range,
            original_text,
            current_text,
            selection_before,
            selection_current,
            revision_started,
            revision_current,
        }
    }

    pub(crate) fn update(
        &mut self,
        current_range: SourceSpan,
        current_text: String,
        selection_current: Selection,
        revision_current: DocumentRevision,
    ) {
        self.current_range = current_range;
        self.current_text = current_text;
        self.selection_current = selection_current;
        self.revision_current = revision_current;
    }

    pub(crate) fn into_parts(self) -> CompositionTransactionParts {
        CompositionTransactionParts {
            original_range: self.original_range,
            original_text: self.original_text,
            selection_before: self.selection_before,
        }
    }
}

/// Result metadata for a newly submitted edit or transient composition update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TransactionOutcome {
    changed: bool,
    committed_to_history: bool,
    changed_edit_count: usize,
    revision_before: DocumentRevision,
    revision_after: DocumentRevision,
    selection_before: Selection,
    selection_after: Selection,
    anchor_transform: AnchorTransform,
}

impl TransactionOutcome {
    /// Reports whether document bytes changed.
    #[must_use]
    pub const fn is_changed(&self) -> bool {
        self.changed
    }

    /// Reports whether this operation created or extended an undo stack unit.
    ///
    /// Transient composition updates always return `false` even when they
    /// changed the visible rope.
    #[must_use]
    pub const fn is_committed_to_history(&self) -> bool {
        self.committed_to_history
    }

    /// Reports whether downstream Markdown parsing should observe the result.
    ///
    /// Transient composition updates and cancels return `false`; a committed
    /// transaction or composition commit returns `true`.
    #[must_use]
    pub const fn should_parse(&self) -> bool {
        self.committed_to_history
    }

    /// Reports whether autosave scheduling should observe the result.
    ///
    /// This intentionally follows the committed-history boundary used by
    /// [`Self::should_parse`].
    #[must_use]
    pub const fn should_autosave(&self) -> bool {
        self.committed_to_history
    }

    /// Returns the number of primitive replacements that changed bytes.
    #[must_use]
    pub const fn changed_edit_count(&self) -> usize {
        self.changed_edit_count
    }

    /// Returns the revision before the operation.
    #[must_use]
    pub const fn revision_before(&self) -> DocumentRevision {
        self.revision_before
    }

    /// Returns the revision after the operation.
    #[must_use]
    pub const fn revision_after(&self) -> DocumentRevision {
        self.revision_after
    }

    /// Returns the directional selection before the operation.
    #[must_use]
    pub const fn selection_before(&self) -> Selection {
        self.selection_before
    }

    /// Returns the directional selection after the operation.
    #[must_use]
    pub const fn selection_after(&self) -> Selection {
        self.selection_after
    }

    /// Returns exact changed edit geometry for anchor migration.
    #[must_use]
    pub const fn anchor_transform(&self) -> &AnchorTransform {
        &self.anchor_transform
    }

    pub(crate) fn new(parts: TransactionOutcomeParts) -> Self {
        Self {
            changed: parts.changed,
            committed_to_history: parts.committed_to_history,
            changed_edit_count: parts.changed_edit_count,
            revision_before: parts.revision_before,
            revision_after: parts.revision_after,
            selection_before: parts.selection_before,
            selection_after: parts.selection_after,
            anchor_transform: parts.anchor_transform,
        }
    }
}

/// Identifies which history direction produced a [`HistoryOutcome`].
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HistoryDirection {
    /// A committed stack unit was reverted.
    Undo,
    /// A previously reverted stack unit was reapplied.
    Redo,
}

/// Result metadata for one undo or redo stack unit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryOutcome {
    direction: HistoryDirection,
    kind: EditKind,
    transaction_count: usize,
    changed_edit_count: usize,
    revision_before: DocumentRevision,
    revision_after: DocumentRevision,
    selection_before: Selection,
    selection_after: Selection,
    anchor_transform: AnchorTransform,
}

impl HistoryOutcome {
    /// Returns whether history moved backward or forward.
    #[must_use]
    pub const fn direction(&self) -> HistoryDirection {
        self.direction
    }

    /// Returns the primary edit intent of the replayed stack unit.
    ///
    /// An explicitly grouped unit uses the kind of its first committed
    /// transaction as the logical command's primary kind.
    #[must_use]
    pub const fn kind(&self) -> EditKind {
        self.kind
    }

    /// Returns the number of committed transactions in the stack unit.
    #[must_use]
    pub const fn transaction_count(&self) -> usize {
        self.transaction_count
    }

    /// Returns the number of primitive replacements replayed.
    #[must_use]
    pub const fn changed_edit_count(&self) -> usize {
        self.changed_edit_count
    }

    /// Returns the revision before history replay.
    #[must_use]
    pub const fn revision_before(&self) -> DocumentRevision {
        self.revision_before
    }

    /// Returns the revision after history replay.
    #[must_use]
    pub const fn revision_after(&self) -> DocumentRevision {
        self.revision_after
    }

    /// Returns the selection before history replay.
    #[must_use]
    pub const fn selection_before(&self) -> Selection {
        self.selection_before
    }

    /// Returns the restored selection after history replay.
    #[must_use]
    pub const fn selection_after(&self) -> Selection {
        self.selection_after
    }

    /// Returns exact replay geometry for migrating anchors through undo/redo.
    #[must_use]
    pub const fn anchor_transform(&self) -> &AnchorTransform {
        &self.anchor_transform
    }

    /// Reports that undo/redo changed committed content and should be parsed.
    #[must_use]
    pub const fn should_parse(&self) -> bool {
        true
    }

    /// Reports that undo/redo changed committed content and may be autosaved.
    #[must_use]
    pub const fn should_autosave(&self) -> bool {
        true
    }

    pub(crate) fn new(parts: HistoryOutcomeParts) -> Self {
        Self {
            direction: parts.direction,
            kind: parts.kind,
            transaction_count: parts.transaction_count,
            changed_edit_count: parts.changed_edit_count,
            revision_before: parts.revision_before,
            revision_after: parts.revision_after,
            selection_before: parts.selection_before,
            selection_after: parts.selection_after,
            anchor_transform: parts.anchor_transform,
        }
    }
}

/// A failure to validate, apply, replay, or compose a document transaction.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum TransactionError {
    /// A document offset or backend check failed.
    #[error(transparent)]
    Document(#[from] DocumentError),

    /// Checked anchor migration failed.
    #[error(transparent)]
    AnchorTransform(#[from] AnchorTransformError),

    /// The document changed after the transaction was prepared.
    #[error("stale transaction revision: expected {expected:?}, actual {actual:?}")]
    StaleRevision {
        /// The revision captured when the transaction was prepared.
        expected: DocumentRevision,
        /// The revision present when application was attempted.
        actual: DocumentRevision,
    },

    /// Two transaction edits replace intersecting source bytes.
    #[error("transaction edits {first_index} ({first:?}) and {second_index} ({second:?}) overlap")]
    OverlappingEdits {
        /// The first edit's caller-supplied index.
        first_index: usize,
        /// The first edit's range.
        first: SourceSpan,
        /// The second edit's caller-supplied index.
        second_index: usize,
        /// The second edit's range.
        second: SourceSpan,
    },

    /// Two edits share a start coordinate and therefore have no unique order.
    #[error("transaction edits {first_index} and {second_index} both start at UTF-8 byte {at}")]
    AmbiguousEditOrder {
        /// The first edit's caller-supplied index.
        first_index: usize,
        /// The second edit's caller-supplied index.
        second_index: usize,
        /// Their shared start coordinate.
        at: Utf8Offset,
    },

    /// Checked coordinate rebasing overflowed.
    #[error(
        "transaction coordinate overflow while replacing {range:?} with {replacement_len_bytes} UTF-8 bytes"
    )]
    CoordinateOverflow {
        /// The edit whose transformed coordinate overflowed.
        range: SourceSpan,
        /// The edit's replacement byte length.
        replacement_len_bytes: usize,
    },

    /// The current bytes do not match the fragment recorded in history.
    #[error(
        "transaction edit {edit_index} content mismatch at {range:?}: expected {expected:?}, found {actual:?}"
    )]
    HistoryContentMismatch {
        /// The caller-supplied edit index retained by committed history.
        edit_index: usize,
        /// The range inspected during undo or redo.
        range: SourceSpan,
        /// The exact fragment history expected.
        expected: String,
        /// The exact fragment currently in the document.
        actual: String,
    },

    /// A history entry does not begin at the document's committed content
    /// state.
    #[error("history entry does not start at the current committed content state")]
    HistoryStateMismatch,

    /// A monotonic transaction or content-state identifier was exhausted.
    #[error("{identifier} identifier {current} is exhausted")]
    IdentifierExhausted {
        /// The identifier namespace that overflowed.
        identifier: &'static str,
        /// The exhausted identifier value.
        current: u64,
    },

    /// A save candidate created by another document was acknowledged here.
    #[error("save point belongs to a different document")]
    SavePointDocumentMismatch,

    /// A composition was started while another composition remained active.
    #[error("an input-method composition is already active")]
    CompositionAlreadyActive,

    /// A composition-only operation was requested without an active
    /// composition.
    #[error("no input-method composition is active")]
    NoActiveComposition,

    /// An update attempted to replace a range other than the active marked
    /// range.
    #[error("composition update range {requested:?} does not match active range {active:?}")]
    CompositionRangeMismatch {
        /// The active marked-text range.
        active: SourceSpan,
        /// The range requested by the update.
        requested: SourceSpan,
    },

    /// Committed editing or history replay was attempted during marked-text
    /// composition.
    #[error("{operation} is unavailable while input-method composition is active")]
    CompositionInProgress {
        /// The blocked operation.
        operation: &'static str,
    },

    /// Ordinary mutation was attempted while a first-save migration candidate
    /// is frozen for atomic persistence.
    #[error("{operation} is unavailable while attachment migration is active")]
    InternalMigrationInProgress {
        /// The blocked operation.
        operation: &'static str,
    },

    /// A second internal migration was started before the first settled.
    #[error("an attachment migration is already active")]
    InternalMigrationAlreadyActive,

    /// Commit or rollback was requested without an active migration.
    #[error("no attachment migration is active")]
    NoActiveInternalMigration,

    /// A migration token from another document or generation was supplied.
    #[error("attachment migration token does not match the active candidate")]
    InternalMigrationTokenMismatch,

    /// A migration transaction must replace at least one internal URI.
    #[error("attachment migration transaction made no changes")]
    InternalMigrationNoChanges,
}

fn validate_ordered_edits(indexed: &[(usize, TextEdit)]) -> Result<(), TransactionError> {
    for pair in indexed.windows(2) {
        let [(first_index, first), (second_index, second)] = pair else {
            continue;
        };

        if first.range.start() == second.range.start() {
            return Err(TransactionError::AmbiguousEditOrder {
                first_index: *first_index,
                second_index: *second_index,
                at: first.range.start(),
            });
        }

        if first.range.end() > second.range.start() {
            return Err(TransactionError::OverlappingEdits {
                first_index: *first_index,
                first: first.range,
                second_index: *second_index,
                second: second.range,
            });
        }
    }

    Ok(())
}

fn rebase_coordinate(
    coordinate: Utf8Offset,
    removed_prefix: usize,
    inserted_prefix: usize,
    range: SourceSpan,
    replacement_len_bytes: usize,
) -> Result<Utf8Offset, TransactionError> {
    coordinate
        .get()
        .checked_sub(removed_prefix)
        .and_then(|value| value.checked_add(inserted_prefix))
        .map(Utf8Offset::new)
        .ok_or(TransactionError::CoordinateOverflow {
            range,
            replacement_len_bytes,
        })
}

pub(crate) struct EditTransactionParts {
    pub(crate) edits: Box<[TextEdit]>,
    pub(crate) original_indices: Box<[usize]>,
    pub(crate) selection_before: Selection,
    pub(crate) selection_after: Selection,
    pub(crate) kind: EditKind,
    pub(crate) expected_revision: DocumentRevision,
    pub(crate) group: Option<TransactionGroup>,
}

pub(crate) struct TransactionOutcomeParts {
    pub(crate) changed: bool,
    pub(crate) committed_to_history: bool,
    pub(crate) changed_edit_count: usize,
    pub(crate) revision_before: DocumentRevision,
    pub(crate) revision_after: DocumentRevision,
    pub(crate) selection_before: Selection,
    pub(crate) selection_after: Selection,
    pub(crate) anchor_transform: AnchorTransform,
}

pub(crate) struct HistoryOutcomeParts {
    pub(crate) direction: HistoryDirection,
    pub(crate) kind: EditKind,
    pub(crate) transaction_count: usize,
    pub(crate) changed_edit_count: usize,
    pub(crate) revision_before: DocumentRevision,
    pub(crate) revision_after: DocumentRevision,
    pub(crate) selection_before: Selection,
    pub(crate) selection_after: Selection,
    pub(crate) anchor_transform: AnchorTransform,
}

pub(crate) struct CompositionTransactionParts {
    pub(crate) original_range: SourceSpan,
    pub(crate) original_text: String,
    pub(crate) selection_before: Selection,
}

/// One changed fragment retained for exact undo and redo.
///
/// This stores only deleted and inserted bytes, not a document snapshot.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct AppliedEdit {
    before_range: SourceSpan,
    after_range: SourceSpan,
    deleted_text: String,
    inserted_text: String,
    original_index: usize,
}

impl AppliedEdit {
    pub(crate) fn new(
        before_range: SourceSpan,
        after_range: SourceSpan,
        deleted_text: String,
        inserted_text: String,
        original_index: usize,
    ) -> Self {
        Self {
            before_range,
            after_range,
            deleted_text,
            inserted_text,
            original_index,
        }
    }

    pub(crate) const fn before_range(&self) -> SourceSpan {
        self.before_range
    }

    pub(crate) const fn after_range(&self) -> SourceSpan {
        self.after_range
    }

    pub(crate) fn deleted_text(&self) -> &str {
        &self.deleted_text
    }

    pub(crate) fn inserted_text(&self) -> &str {
        &self.inserted_text
    }

    pub(crate) const fn original_index(&self) -> usize {
        self.original_index
    }

    pub(crate) fn retained_text_bytes(&self) -> Option<usize> {
        self.deleted_text
            .len()
            .checked_add(self.inserted_text.len())
    }
}

/// A committed transaction retained by document-owned history.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct AppliedTransaction {
    edits: Box<[AppliedEdit]>,
    selection_before: Selection,
    selection_after: Selection,
    kind: EditKind,
    group: Option<TransactionGroup>,
    state_before: ContentStateId,
    state_after: ContentStateId,
}

impl AppliedTransaction {
    pub(crate) fn new(
        edits: Box<[AppliedEdit]>,
        selection_before: Selection,
        selection_after: Selection,
        kind: EditKind,
        group: Option<TransactionGroup>,
        state_before: ContentStateId,
        state_after: ContentStateId,
    ) -> Self {
        Self {
            edits,
            selection_before,
            selection_after,
            kind,
            group,
            state_before,
            state_after,
        }
    }

    pub(crate) fn edits(&self) -> &[AppliedEdit] {
        &self.edits
    }

    pub(crate) const fn selection_before(&self) -> Selection {
        self.selection_before
    }

    pub(crate) const fn selection_after(&self) -> Selection {
        self.selection_after
    }

    pub(crate) const fn kind(&self) -> EditKind {
        self.kind
    }

    pub(crate) fn retained_text_bytes(&self) -> Option<usize> {
        self.edits.iter().try_fold(0usize, |total, edit| {
            total.checked_add(edit.retained_text_bytes()?)
        })
    }

    pub(crate) const fn group(&self) -> Option<TransactionGroup> {
        self.group
    }

    pub(crate) const fn state_before(&self) -> ContentStateId {
        self.state_before
    }

    pub(crate) const fn state_after(&self) -> ContentStateId {
        self.state_after
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        anchor::{AnchorBias, TextAnchor},
        buffer::DocumentRevision,
        offset::Utf8Offset,
        selection::Selection,
        span::SourceSpan,
    };

    use super::{
        EditKind, EditTransaction, TextEdit, TransactionError, TransactionGroup, TransientEdit,
    };

    fn span(start: usize, end: usize) -> SourceSpan {
        match SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
            Ok(value) => value,
            Err(error) => unreachable!("test span must be ordered: {error}"),
        }
    }

    fn selection(anchor: usize, head: usize) -> Selection {
        Selection::new(
            TextAnchor::new(Utf8Offset::new(anchor), AnchorBias::Before),
            TextAnchor::new(Utf8Offset::new(head), AnchorBias::After),
        )
    }

    fn transaction(edits: Vec<TextEdit>) -> Result<EditTransaction, TransactionError> {
        EditTransaction::try_new(
            edits,
            selection(0, 0),
            selection(0, 0),
            EditKind::Replace,
            DocumentRevision::INITIAL,
        )
    }

    #[test]
    fn constructor_normalizes_disjoint_edits_and_preserves_original_indices() {
        let result = transaction(vec![
            TextEdit::new(span(8, 9), "z"),
            TextEdit::new(span(1, 2), "x"),
        ]);
        let value = match result {
            Ok(value) => value,
            Err(error) => unreachable!("disjoint edits must validate: {error}"),
        };

        assert_eq!(value.edits()[0].range(), span(1, 2));
        assert_eq!(value.edits()[1].range(), span(8, 9));
        assert_eq!(value.original_indices.as_ref(), &[1, 0]);
    }

    #[test]
    fn overlapping_edits_are_rejected() {
        assert_eq!(
            transaction(vec![
                TextEdit::new(span(1, 5), "a"),
                TextEdit::new(span(3, 7), "b")
            ]),
            Err(TransactionError::OverlappingEdits {
                first_index: 0,
                first: span(1, 5),
                second_index: 1,
                second: span(3, 7),
            })
        );
    }

    #[test]
    fn shared_starts_are_rejected_but_distinct_boundary_insertions_are_allowed() {
        assert_eq!(
            transaction(vec![
                TextEdit::new(span(3, 3), "a"),
                TextEdit::new(span(3, 3), "b")
            ]),
            Err(TransactionError::AmbiguousEditOrder {
                first_index: 0,
                second_index: 1,
                at: Utf8Offset::new(3),
            })
        );
        assert_eq!(
            transaction(vec![
                TextEdit::new(span(3, 3), "a"),
                TextEdit::new(span(3, 5), "b")
            ]),
            Err(TransactionError::AmbiguousEditOrder {
                first_index: 0,
                second_index: 1,
                at: Utf8Offset::new(3),
            })
        );
        assert!(
            transaction(vec![
                TextEdit::new(span(1, 3), "a"),
                TextEdit::new(span(3, 3), "b")
            ])
            .is_ok()
        );
    }

    #[test]
    fn multi_edit_anchor_transform_uses_original_coordinates() {
        let value = match transaction(vec![
            TextEdit::new(span(2, 4), "long"),
            TextEdit::new(span(8, 10), "x"),
        ]) {
            Ok(value) => value,
            Err(error) => unreachable!("disjoint edits must validate: {error}"),
        };

        assert_eq!(
            value.transform_anchor(TextAnchor::after(Utf8Offset::new(12))),
            Ok(TextAnchor::after(Utf8Offset::new(13)))
        );
        assert_eq!(
            value.transform_anchor(TextAnchor::before(Utf8Offset::new(3))),
            Ok(TextAnchor::before(Utf8Offset::new(2)))
        );
    }

    #[test]
    fn selection_transform_preserves_reversed_direction_and_biases() {
        let value = match transaction(vec![TextEdit::new(span(4, 6), "four")]) {
            Ok(value) => value,
            Err(error) => unreachable!("edit must validate: {error}"),
        };
        let reversed = Selection::new(
            TextAnchor::after(Utf8Offset::new(8)),
            TextAnchor::before(Utf8Offset::new(2)),
        );

        assert_eq!(
            value.transform_selection(reversed),
            Ok(Selection::new(
                TextAnchor::after(Utf8Offset::new(10)),
                TextAnchor::before(Utf8Offset::new(2)),
            ))
        );
    }

    #[test]
    fn grouping_and_transient_edit_values_retain_all_input() {
        let group = TransactionGroup::new(42);
        let grouped = match transaction(vec![TextEdit::new(span(0, 0), "x")]) {
            Ok(value) => value.with_group(group),
            Err(error) => unreachable!("edit must validate: {error}"),
        };
        assert_eq!(grouped.group(), Some(group));
        assert_eq!(group.get(), 42);

        let selected = selection(1, 1);
        let transient = TransientEdit::new(
            TextEdit::new(span(0, 1), "文"),
            selected,
            DocumentRevision::INITIAL,
        );
        assert_eq!(transient.edit().replacement(), "文");
        assert_eq!(transient.selection_after(), selected);
        assert_eq!(transient.expected_revision(), DocumentRevision::INITIAL);
    }
}
