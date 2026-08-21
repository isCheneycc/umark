//! Document-owned committed history and save-point identity.

use std::sync::Arc;

use crate::{
    selection::Selection,
    transaction::{AppliedTransaction, TransactionError, TransactionGroup},
};

/// An opaque identity for one committed document-content state.
///
/// IDs are never reused, including after an undo followed by a new edit. This
/// branch uniqueness lets a save point distinguish byte-identical-looking
/// history positions without treating document revision as a dirty flag.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct ContentStateId(u64);

impl ContentStateId {
    const INITIAL: Self = Self(0);
}

/// An opaque marker for the committed content state last saved to storage.
///
/// A save point deliberately does not contain a mutable boolean. A document is
/// dirty exactly when its current committed content-state identity differs
/// from the marker. Undo can therefore return to the saved state, and a new
/// edit after undo receives a distinct branch identity.
#[derive(Clone, Debug)]
pub struct DocumentSavePoint {
    document_identity: Arc<()>,
    state: ContentStateId,
}

impl DocumentSavePoint {
    pub(crate) fn at(document_identity: &Arc<()>, state: ContentStateId) -> Self {
        Self {
            document_identity: Arc::clone(document_identity),
            state,
        }
    }

    pub(crate) const fn state(&self) -> ContentStateId {
        self.state
    }

    pub(crate) fn belongs_to(&self, document_identity: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.document_identity, document_identity)
    }
}

impl PartialEq for DocumentSavePoint {
    fn eq(&self, other: &Self) -> bool {
        self.state == other.state && Arc::ptr_eq(&self.document_identity, &other.document_identity)
    }
}

impl Eq for DocumentSavePoint {}

/// Document-owned undo and redo stacks.
///
/// Public methods expose only history availability and stack-unit counts.
/// Mutation remains crate-private so editor views cannot create competing undo
/// histories or replay entries without validating them against the document.
#[derive(Debug)]
pub struct UndoHistory {
    undo_stack: Vec<HistoryEntry>,
    redo_stack: Vec<HistoryEntry>,
    current_state: ContentStateId,
    state_high_water: ContentStateId,
    grouping_barrier: bool,
    document_identity: Arc<()>,
}

impl Default for UndoHistory {
    fn default() -> Self {
        Self::new()
    }
}

impl UndoHistory {
    /// Creates empty history at the initial committed content state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            current_state: ContentStateId::INITIAL,
            state_high_water: ContentStateId::INITIAL,
            grouping_barrier: false,
            document_identity: Arc::new(()),
        }
    }

    /// Returns the number of undo stack units.
    ///
    /// A unit can contain multiple transactions sharing an explicit
    /// [`TransactionGroup`].
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Returns the number of redo stack units.
    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Reports whether at least one committed stack unit can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Reports whether at least one reverted stack unit can be redone.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Returns the total UTF-8 payload bytes retained by undo and redo.
    ///
    /// The count includes only each changed edit's deleted and inserted
    /// fragments. It excludes Rope storage and confirms that history does not
    /// retain a materialized document copy. `None` reports an arithmetic
    /// overflow instead of silently wrapping or saturating the diagnostic.
    #[must_use]
    pub fn retained_text_bytes(&self) -> Option<usize> {
        self.undo_stack
            .iter()
            .chain(&self.redo_stack)
            .try_fold(0usize, |total, entry| {
                total.checked_add(entry.retained_text_bytes()?)
            })
    }

    pub(crate) const fn current_state(&self) -> ContentStateId {
        self.current_state
    }

    pub(crate) fn allocate_state(&mut self) -> Result<ContentStateId, TransactionError> {
        let next = self.state_high_water.0.checked_add(1).ok_or(
            TransactionError::IdentifierExhausted {
                identifier: "content state",
                current: self.state_high_water.0,
            },
        )?;
        let allocated = ContentStateId(next);
        self.state_high_water = allocated;
        Ok(allocated)
    }

    pub(crate) fn mark_current_state_unsaved(&mut self) -> Result<(), TransactionError> {
        self.current_state = self.allocate_state()?;
        self.grouping_barrier = true;
        Ok(())
    }

    pub(crate) fn save_point(&self) -> DocumentSavePoint {
        DocumentSavePoint::at(&self.document_identity, self.current_state)
    }

    pub(crate) const fn document_identity(&self) -> &Arc<()> {
        &self.document_identity
    }

    pub(crate) fn validate_save_point(
        &self,
        save_point: &DocumentSavePoint,
    ) -> Result<(), TransactionError> {
        if save_point.belongs_to(&self.document_identity) {
            Ok(())
        } else {
            Err(TransactionError::SavePointDocumentMismatch)
        }
    }

    pub(crate) fn is_dirty(&self, save_point: &DocumentSavePoint) -> bool {
        self.current_state.0 != save_point.state().0
    }

    pub(crate) fn record_new(
        &mut self,
        transaction: AppliedTransaction,
    ) -> Result<(), TransactionError> {
        if transaction.state_before() != self.current_state {
            return Err(TransactionError::HistoryStateMismatch);
        }

        let group = transaction.group();
        if !self.grouping_barrier
            && let (Some(group), Some(last)) = (group, self.undo_stack.last())
            && last.group() == Some(group)
            && last.state_after() != transaction.state_before()
        {
            return Err(TransactionError::HistoryStateMismatch);
        }

        let after = transaction.state_after();
        let mut pending = Some(transaction);
        self.redo_stack.clear();

        if !self.grouping_barrier
            && let (Some(group), Some(last)) = (group, self.undo_stack.last_mut())
            && last.group() == Some(group)
            && let Some(transaction) = pending.take()
        {
            last.push_grouped(transaction);
        }

        if let Some(transaction) = pending {
            self.undo_stack.push(HistoryEntry::single(transaction));
        }

        self.current_state = after;
        self.grouping_barrier = false;
        Ok(())
    }

    pub(crate) fn break_grouping(&mut self) {
        self.grouping_barrier = true;
    }

    pub(crate) fn take_undo(&mut self) -> Option<HistoryEntry> {
        self.undo_stack.pop()
    }

    pub(crate) fn restore_undo(&mut self, entry: HistoryEntry) {
        self.undo_stack.push(entry);
    }

    pub(crate) fn commit_undo(&mut self, entry: HistoryEntry) -> Result<(), TransactionError> {
        if entry.state_after() != self.current_state {
            return Err(TransactionError::HistoryStateMismatch);
        }
        self.current_state = entry.state_before();
        self.redo_stack.push(entry);
        self.grouping_barrier = true;
        Ok(())
    }

    pub(crate) fn take_redo(&mut self) -> Option<HistoryEntry> {
        self.redo_stack.pop()
    }

    pub(crate) fn restore_redo(&mut self, entry: HistoryEntry) {
        self.redo_stack.push(entry);
    }

    pub(crate) fn commit_redo(&mut self, entry: HistoryEntry) -> Result<(), TransactionError> {
        if entry.state_before() != self.current_state {
            return Err(TransactionError::HistoryStateMismatch);
        }
        self.current_state = entry.state_after();
        self.undo_stack.push(entry);
        self.grouping_barrier = true;
        Ok(())
    }
}

/// One movable undo/redo stack unit.
///
/// It contains either one ungrouped transaction or adjacent transactions that
/// share a non-empty group token. Replay moves this value between stacks; it
/// does not clone text payloads.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct HistoryEntry {
    transactions: Vec<AppliedTransaction>,
    group: Option<TransactionGroup>,
    state_before: ContentStateId,
    state_after: ContentStateId,
    selection_before: Selection,
    selection_after: Selection,
    primary_kind: crate::transaction::EditKind,
}

impl HistoryEntry {
    fn single(transaction: AppliedTransaction) -> Self {
        let group = transaction.group();
        let state_before = transaction.state_before();
        let state_after = transaction.state_after();
        let selection_before = transaction.selection_before();
        let selection_after = transaction.selection_after();
        let primary_kind = transaction.kind();
        Self {
            transactions: vec![transaction],
            group,
            state_before,
            state_after,
            selection_before,
            selection_after,
            primary_kind,
        }
    }

    fn push_grouped(&mut self, transaction: AppliedTransaction) {
        self.state_after = transaction.state_after();
        self.selection_after = transaction.selection_after();
        self.transactions.push(transaction);
    }

    pub(crate) fn transactions_forward(&self) -> impl Iterator<Item = &AppliedTransaction> {
        self.transactions.iter()
    }

    pub(crate) fn transactions_reverse(&self) -> impl Iterator<Item = &AppliedTransaction> {
        self.transactions.iter().rev()
    }

    pub(crate) fn transaction_count(&self) -> usize {
        self.transactions.len()
    }

    pub(crate) fn edit_count(&self) -> usize {
        self.transactions
            .iter()
            .map(|transaction| transaction.edits().len())
            .sum()
    }

    pub(crate) fn retained_text_bytes(&self) -> Option<usize> {
        self.transactions
            .iter()
            .try_fold(0usize, |total, transaction| {
                total.checked_add(transaction.retained_text_bytes()?)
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

    pub(crate) const fn selection_before(&self) -> Selection {
        self.selection_before
    }

    pub(crate) const fn selection_after(&self) -> Selection {
        self.selection_after
    }

    pub(crate) const fn primary_kind(&self) -> crate::transaction::EditKind {
        self.primary_kind
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        anchor::{AnchorBias, TextAnchor},
        offset::Utf8Offset,
        selection::Selection,
        span::SourceSpan,
        transaction::{AppliedEdit, AppliedTransaction, EditKind, TransactionGroup},
    };

    use super::{ContentStateId, UndoHistory};

    fn selection(offset: usize) -> Selection {
        Selection::collapsed(TextAnchor::new(Utf8Offset::new(offset), AnchorBias::After))
    }

    fn applied(
        before: ContentStateId,
        after: ContentStateId,
        group: Option<TransactionGroup>,
        marker: &str,
    ) -> AppliedTransaction {
        let range = SourceSpan::empty_at(Utf8Offset::new(0));
        let edit = AppliedEdit::new(range, range, String::new(), marker.to_owned(), 0);
        AppliedTransaction::new(
            vec![edit].into_boxed_slice(),
            selection(0),
            selection(marker.len()),
            EditKind::Insert,
            group,
            before,
            after,
        )
    }

    fn allocate(history: &mut UndoHistory) -> ContentStateId {
        match history.allocate_state() {
            Ok(state) => state,
            Err(error) => unreachable!("test state must allocate: {error}"),
        }
    }

    fn record(history: &mut UndoHistory, transaction: AppliedTransaction) {
        if let Err(error) = history.record_new(transaction) {
            unreachable!("test transaction must record: {error}");
        }
    }

    #[test]
    fn new_transactions_clear_redo_and_use_branch_unique_states() {
        let mut history = UndoHistory::new();
        let initial = history.current_state();
        let first = allocate(&mut history);
        record(&mut history, applied(initial, first, None, "a"));

        let undone = match history.take_undo() {
            Some(entry) => entry,
            None => unreachable!("recorded history must be undoable"),
        };
        if let Err(error) = history.commit_undo(undone) {
            unreachable!("undo transition must be valid: {error}");
        }
        assert!(history.can_redo());

        let branch = allocate(&mut history);
        assert_ne!(branch, first);
        record(&mut history, applied(initial, branch, None, "b"));
        assert_eq!(history.redo_len(), 0);
        assert_eq!(history.current_state(), branch);
    }

    #[test]
    fn adjacent_matching_group_tokens_form_one_stack_unit() {
        let mut history = UndoHistory::new();
        let group = Some(TransactionGroup::new(7));
        let initial = history.current_state();
        let first = allocate(&mut history);
        let second = allocate(&mut history);

        record(&mut history, applied(initial, first, group, "a"));
        record(&mut history, applied(first, second, group, "b"));

        assert_eq!(history.undo_len(), 1);
        let entry = match history.take_undo() {
            Some(entry) => entry,
            None => unreachable!("grouped history must be undoable"),
        };
        assert_eq!(entry.transaction_count(), 2);
        assert_eq!(entry.edit_count(), 2);
        assert_eq!(entry.group(), group);
        assert_eq!(entry.state_before(), initial);
        assert_eq!(entry.state_after(), second);
        assert_eq!(entry.retained_text_bytes(), Some(2));
        history.restore_undo(entry);
        assert_eq!(history.retained_text_bytes(), Some(2));
    }

    #[test]
    fn ungrouped_and_different_groups_remain_separate_units() {
        let mut history = UndoHistory::new();
        let initial = history.current_state();
        let first = allocate(&mut history);
        let second = allocate(&mut history);
        let third = allocate(&mut history);

        record(
            &mut history,
            applied(initial, first, Some(TransactionGroup::new(1)), "a"),
        );
        record(
            &mut history,
            applied(first, second, Some(TransactionGroup::new(2)), "b"),
        );
        record(&mut history, applied(second, third, None, "c"));

        assert_eq!(history.undo_len(), 3);
    }

    #[test]
    fn save_point_tracks_committed_state_across_undo_and_redo() {
        let mut history = UndoHistory::new();
        let saved = history.save_point();
        let initial = history.current_state();
        let edited = allocate(&mut history);
        record(&mut history, applied(initial, edited, None, "a"));
        assert!(history.is_dirty(&saved));

        let entry = match history.take_undo() {
            Some(entry) => entry,
            None => unreachable!("recorded history must be undoable"),
        };
        if let Err(error) = history.commit_undo(entry) {
            unreachable!("undo transition must be valid: {error}");
        }
        assert!(!history.is_dirty(&saved));

        let entry = match history.take_redo() {
            Some(entry) => entry,
            None => unreachable!("undone history must be redoable"),
        };
        if let Err(error) = history.commit_redo(entry) {
            unreachable!("redo transition must be valid: {error}");
        }
        assert!(history.is_dirty(&saved));
    }

    #[test]
    fn taking_and_restoring_an_entry_moves_it_without_changing_state() {
        let mut history = UndoHistory::new();
        let initial = history.current_state();
        let edited = allocate(&mut history);
        record(&mut history, applied(initial, edited, None, "payload"));

        let entry = match history.take_undo() {
            Some(entry) => entry,
            None => unreachable!("recorded history must be undoable"),
        };
        assert_eq!(history.undo_len(), 0);
        assert_eq!(history.current_state(), edited);
        history.restore_undo(entry);
        assert_eq!(history.undo_len(), 1);
        assert_eq!(history.current_state(), edited);
    }

    #[test]
    fn rejected_new_history_entry_does_not_clear_redo_or_mutate_stacks() {
        let mut history = UndoHistory::new();
        let initial = history.current_state();
        let first = allocate(&mut history);
        let second = allocate(&mut history);
        record(&mut history, applied(initial, first, None, "a"));
        record(&mut history, applied(first, second, None, "b"));

        let entry = match history.take_undo() {
            Some(entry) => entry,
            None => unreachable!("recorded history must be undoable"),
        };
        if let Err(error) = history.commit_undo(entry) {
            unreachable!("undo transition must be valid: {error}");
        }
        let undo_len = history.undo_len();
        let redo_len = history.redo_len();
        let current = history.current_state();
        let unrelated = allocate(&mut history);
        let unrelated_after = allocate(&mut history);

        assert_eq!(
            history.record_new(applied(unrelated, unrelated_after, None, "invalid")),
            Err(crate::transaction::TransactionError::HistoryStateMismatch)
        );
        assert_eq!(history.undo_len(), undo_len);
        assert_eq!(history.redo_len(), redo_len);
        assert_eq!(history.current_state(), current);
    }

    #[test]
    fn content_state_identifier_exhaustion_is_explicit_and_non_mutating() {
        let mut history = UndoHistory::new();
        history.state_high_water = ContentStateId(u64::MAX);
        let before_state = history.current_state();

        assert_eq!(
            history.allocate_state(),
            Err(crate::transaction::TransactionError::IdentifierExhausted {
                identifier: "content state",
                current: u64::MAX,
            })
        );
        assert_eq!(history.state_high_water, ContentStateId(u64::MAX));
        assert_eq!(history.current_state(), before_state);
        assert_eq!(history.undo_len(), 0);
        assert_eq!(history.redo_len(), 0);
    }
}
