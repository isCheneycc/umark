use std::fmt;

use super::{
    composition::{CompositionOutcome, CompositionPhase, CompositionState},
    offset::{
        OffsetError, Utf8Offset, Utf8Range, Utf16Range, utf8_range_to_utf16, utf16_len,
        utf16_range_to_utf8,
    },
    selection::SpikeSelection,
    transaction::{SpikeEditKind, SpikeTransaction},
    undo::UndoHistory,
};

#[derive(Debug)]
pub enum SpikeBufferError {
    Offset(OffsetError),
    CompositionActive,
    CompositionRangeChanged {
        expected: Utf8Range,
        actual: Utf8Range,
    },
    HistoryTextMismatch {
        transaction_id: u64,
        operation: SpikeEditKind,
    },
}

impl fmt::Display for SpikeBufferError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offset(error) => error.fmt(formatter),
            Self::CompositionActive => {
                formatter.write_str("operation is unavailable while composition is active")
            }
            Self::CompositionRangeChanged { expected, actual } => write!(
                formatter,
                "composition replacement changed from {}..{} to {}..{} UTF-8",
                expected.start.get(),
                expected.end.get(),
                actual.start.get(),
                actual.end.get()
            ),
            Self::HistoryTextMismatch {
                transaction_id,
                operation,
            } => write!(
                formatter,
                "transaction {transaction_id} cannot be replayed during {operation}: affected text does not match history"
            ),
        }
    }
}

impl std::error::Error for SpikeBufferError {}

impl From<OffsetError> for SpikeBufferError {
    fn from(error: OffsetError) -> Self {
        Self::Offset(error)
    }
}

#[derive(Debug)]
pub struct SpikeBuffer {
    text: String,
    utf16_units: usize,
    revision: u64,
    selection: SpikeSelection,
    marked_range: Option<Utf8Range>,
    composition: Option<CompositionState>,
    composition_phase: CompositionPhase,
    history: UndoHistory,
    next_transaction_id: u64,
    last_transaction_id: Option<u64>,
}

impl SpikeBuffer {
    pub fn new(text: &str) -> Self {
        let end = Utf8Offset::new(text.len());
        Self {
            text: text.to_string(),
            utf16_units: utf16_len(text),
            revision: 0,
            selection: SpikeSelection::collapsed(end),
            marked_range: None,
            composition: None,
            composition_phase: CompositionPhase::Idle,
            history: UndoHistory::default(),
            next_transaction_id: 1,
            last_transaction_id: None,
        }
    }

    pub fn new_at_start(text: &str) -> Self {
        let mut buffer = Self::new(text);
        buffer.selection = SpikeSelection::collapsed(Utf8Offset::new(0));
        buffer
    }

    pub fn reset(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
        self.utf16_units = utf16_len(text);
        self.revision = 0;
        self.selection = SpikeSelection::collapsed(Utf8Offset::new(text.len()));
        self.marked_range = None;
        self.composition = None;
        self.composition_phase = CompositionPhase::Idle;
        self.history.clear();
        self.next_transaction_id = 1;
        self.last_transaction_id = None;
    }

    pub fn reset_at_start(&mut self, text: &str) {
        self.reset(text);
        self.selection = SpikeSelection::collapsed(Utf8Offset::new(0));
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn utf16_units(&self) -> usize {
        self.utf16_units
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn selection(&self) -> SpikeSelection {
        self.selection
    }

    pub fn marked_range(&self) -> Option<Utf8Range> {
        self.marked_range
    }

    pub fn composition_active(&self) -> bool {
        self.composition.is_some()
    }

    pub fn composition_range(&self) -> Option<Utf8Range> {
        self.composition
            .as_ref()
            .map(|composition| composition.current_range)
    }

    pub fn composition_phase(&self) -> CompositionPhase {
        self.composition_phase
    }

    pub fn undo_len(&self) -> usize {
        self.history.undo_len()
    }

    pub fn redo_len(&self) -> usize {
        self.history.redo_len()
    }

    pub fn last_transaction_id(&self) -> Option<u64> {
        self.last_transaction_id
    }

    pub fn selection_utf16(&self) -> Result<(Utf16Range, bool), SpikeBufferError> {
        let range = utf8_range_to_utf16(&self.text, self.selection.ordered_range())?;
        Ok((range, self.selection.is_reversed()))
    }

    pub fn marked_range_utf16(&self) -> Result<Option<Utf16Range>, SpikeBufferError> {
        self.marked_range
            .map(|range| utf8_range_to_utf16(&self.text, range).map_err(Into::into))
            .transpose()
    }

    pub fn text_for_utf16_range(
        &self,
        range: Utf16Range,
    ) -> Result<(Utf16Range, String), SpikeBufferError> {
        let utf8 = utf16_range_to_utf8(&self.text, range)?;
        let text = self.checked_slice(utf8)?.to_string();
        Ok((utf8_range_to_utf16(&self.text, utf8)?, text))
    }

    pub fn set_selection_utf16(
        &mut self,
        range: Utf16Range,
        reversed: bool,
    ) -> Result<(), SpikeBufferError> {
        let range = utf16_range_to_utf8(&self.text, range)?;
        self.selection = if reversed {
            SpikeSelection::new(range.end, range.start)
        } else {
            SpikeSelection::new(range.start, range.end)
        };
        Ok(())
    }

    pub fn set_selection(&mut self, selection: SpikeSelection) -> Result<(), SpikeBufferError> {
        self.validate_range(selection.ordered_range())?;
        self.selection = selection;
        Ok(())
    }

    pub fn set_caret(&mut self, offset: Utf8Offset) -> Result<(), SpikeBufferError> {
        self.set_selection(SpikeSelection::collapsed(offset))
    }

    pub fn replace_committed(
        &mut self,
        requested_range: Option<Utf16Range>,
        replacement: &str,
    ) -> Result<SpikeTransaction, SpikeBufferError> {
        if self.composition.is_some() {
            self.commit_composition(requested_range, replacement)
        } else {
            let range = self.resolve_range(requested_range)?;
            self.apply_new_transaction(range, replacement, None)
        }
    }

    pub fn replace_and_mark(
        &mut self,
        requested_range: Option<Utf16Range>,
        replacement: &str,
        relative_selection: Option<Utf16Range>,
    ) -> Result<CompositionOutcome, SpikeBufferError> {
        if replacement.is_empty() {
            return self.cancel_composition();
        }

        let existing = self.composition.clone();
        let range = match (&existing, requested_range) {
            (_, Some(range)) => utf16_range_to_utf8(&self.text, range)?,
            (Some(composition), None) => composition.current_range,
            (None, None) => self.selection.ordered_range(),
        };
        self.validate_range(range)?;

        if let Some(composition) = &existing
            && range != composition.current_range
        {
            return Err(SpikeBufferError::CompositionRangeChanged {
                expected: composition.current_range,
                actual: range,
            });
        }

        let relative_selection = relative_selection
            .map(|selection| {
                utf16_range_to_utf8(replacement, selection).map_err(SpikeBufferError::from)
            })
            .transpose()?;
        let selection_before = self.selection;
        let next_composition = match existing {
            Some(mut composition) => {
                composition.current_range = Utf8Range {
                    start: range.start,
                    end: Utf8Offset::new(range.start.get() + replacement.len()),
                };
                composition.current_text.clear();
                composition.current_text.push_str(replacement);
                composition
            }
            None => CompositionState {
                original_range: range,
                original_text: self.checked_slice(range)?.to_string(),
                selection_before,
                current_range: Utf8Range {
                    start: range.start,
                    end: Utf8Offset::new(range.start.get() + replacement.len()),
                },
                current_text: replacement.to_string(),
            },
        };

        self.replace_raw(range, replacement)?;
        let marked_range = Utf8Range {
            start: range.start,
            end: Utf8Offset::new(range.start.get() + replacement.len()),
        };
        self.selection = relative_selection.map_or_else(
            || SpikeSelection::collapsed(marked_range.end),
            |selection| {
                SpikeSelection::new(
                    Utf8Offset::new(range.start.get() + selection.start.get()),
                    Utf8Offset::new(range.start.get() + selection.end.get()),
                )
            },
        );
        self.marked_range = Some(marked_range);
        self.composition = Some(next_composition);
        self.composition_phase = CompositionPhase::Marked;

        Ok(CompositionOutcome::Updated)
    }

    pub fn unmark_composition(&mut self) -> Result<Option<CompositionOutcome>, SpikeBufferError> {
        let Some(composition) = self.composition.clone() else {
            self.marked_range = None;
            return Ok(None);
        };
        self.ensure_text_matches(
            composition.current_range,
            &composition.current_text,
            0,
            SpikeEditKind::CompositionCommit,
        )?;
        self.marked_range = None;
        self.composition_phase = CompositionPhase::AmbiguousTermination;
        Ok(Some(CompositionOutcome::AmbiguousTermination))
    }

    pub fn cancel_composition(&mut self) -> Result<CompositionOutcome, SpikeBufferError> {
        let Some(composition) = self.composition.clone() else {
            return Ok(CompositionOutcome::IgnoredNoActiveComposition);
        };
        self.ensure_text_matches(
            composition.current_range,
            &composition.current_text,
            0,
            SpikeEditKind::CompositionCommit,
        )?;
        self.replace_raw(composition.current_range, &composition.original_text)?;
        self.selection = composition.selection_before;
        self.marked_range = None;
        self.composition = None;
        self.composition_phase = CompositionPhase::Cancelled;
        Ok(CompositionOutcome::Cancelled)
    }

    pub fn undo(&mut self) -> Result<Option<SpikeTransaction>, SpikeBufferError> {
        if self.composition.is_some() {
            return Err(SpikeBufferError::CompositionActive);
        }
        let Some(transaction) = self.history.pop_undo() else {
            return Ok(None);
        };
        let range = transaction.inserted_range();
        if let Err(error) = self.ensure_text_matches(
            range,
            &transaction.inserted_text,
            transaction.id,
            SpikeEditKind::Undo,
        ) {
            self.history.push_undo(transaction);
            return Err(error);
        }
        self.replace_raw(range, &transaction.deleted_text)?;
        self.selection = transaction.selection_before;
        self.marked_range = None;
        self.last_transaction_id = Some(transaction.id);
        self.history.push_redo(transaction.clone());
        Ok(Some(transaction))
    }

    pub fn redo(&mut self) -> Result<Option<SpikeTransaction>, SpikeBufferError> {
        if self.composition.is_some() {
            return Err(SpikeBufferError::CompositionActive);
        }
        let Some(transaction) = self.history.pop_redo() else {
            return Ok(None);
        };
        let range = transaction.deleted_range_after_undo();
        if let Err(error) = self.ensure_text_matches(
            range,
            &transaction.deleted_text,
            transaction.id,
            SpikeEditKind::Redo,
        ) {
            self.history.push_redo(transaction);
            return Err(error);
        }
        self.replace_raw(range, &transaction.inserted_text)?;
        self.selection = transaction.selection_after;
        self.marked_range = None;
        self.last_transaction_id = Some(transaction.id);
        self.history.push_undo(transaction.clone());
        Ok(Some(transaction))
    }

    pub fn move_left(&mut self) -> Result<(), SpikeBufferError> {
        if self.composition.is_some() {
            return Err(SpikeBufferError::CompositionActive);
        }
        let ordered = self.selection.ordered_range();
        let target = if !ordered.is_empty() {
            ordered.start
        } else {
            let before = &self.text[..self.selection.head.get()];
            before
                .char_indices()
                .next_back()
                .map_or(Utf8Offset::new(0), |(index, _)| Utf8Offset::new(index))
        };
        self.selection = SpikeSelection::collapsed(target);
        Ok(())
    }

    pub fn move_right(&mut self) -> Result<(), SpikeBufferError> {
        if self.composition.is_some() {
            return Err(SpikeBufferError::CompositionActive);
        }
        let ordered = self.selection.ordered_range();
        let target = if !ordered.is_empty() {
            ordered.end
        } else {
            let head = self.selection.head.get();
            self.text[head..]
                .chars()
                .next()
                .map_or(Utf8Offset::new(self.text.len()), |character| {
                    Utf8Offset::new(head + character.len_utf8())
                })
        };
        self.selection = SpikeSelection::collapsed(target);
        Ok(())
    }

    pub fn move_vertical(&mut self, direction: i8) -> Result<(), SpikeBufferError> {
        if self.composition.is_some() {
            return Err(SpikeBufferError::CompositionActive);
        }
        let head = self.selection.head.get();
        let line_start = self.text[..head].rfind('\n').map_or(0, |index| index + 1);
        let column = head - line_start;
        let target = if direction < 0 {
            if line_start == 0 {
                head
            } else {
                let previous_end = line_start - 1;
                let previous_start = self.text[..previous_end]
                    .rfind('\n')
                    .map_or(0, |index| index + 1);
                self.valid_boundary_at_or_before(
                    previous_start + column.min(previous_end - previous_start),
                )
            }
        } else {
            let current_end = self.text[head..]
                .find('\n')
                .map_or(self.text.len(), |relative| head + relative);
            if current_end == self.text.len() {
                head
            } else {
                let next_start = current_end + 1;
                let next_end = self.text[next_start..]
                    .find('\n')
                    .map_or(self.text.len(), |relative| next_start + relative);
                self.valid_boundary_at_or_before(next_start + column.min(next_end - next_start))
            }
        };
        self.selection = SpikeSelection::collapsed(Utf8Offset::new(target));
        Ok(())
    }

    pub fn backspace(&mut self) -> Result<Option<SpikeTransaction>, SpikeBufferError> {
        if self.composition.is_some() {
            return Err(SpikeBufferError::CompositionActive);
        }
        let selection = self.selection.ordered_range();
        let range = if selection.is_empty() {
            let head = self.selection.head.get();
            let Some((start, _)) = self.text[..head].char_indices().next_back() else {
                return Ok(None);
            };
            Utf8Range {
                start: Utf8Offset::new(start),
                end: Utf8Offset::new(head),
            }
        } else {
            selection
        };
        self.apply_new_transaction(range, "", Some(SpikeEditKind::Delete))
            .map(Some)
    }

    pub fn delete_forward(&mut self) -> Result<Option<SpikeTransaction>, SpikeBufferError> {
        if self.composition.is_some() {
            return Err(SpikeBufferError::CompositionActive);
        }
        let selection = self.selection.ordered_range();
        let range = if selection.is_empty() {
            let head = self.selection.head.get();
            let Some(character) = self.text[head..].chars().next() else {
                return Ok(None);
            };
            Utf8Range {
                start: Utf8Offset::new(head),
                end: Utf8Offset::new(head + character.len_utf8()),
            }
        } else {
            selection
        };
        self.apply_new_transaction(range, "", Some(SpikeEditKind::Delete))
            .map(Some)
    }

    fn commit_composition(
        &mut self,
        requested_range: Option<Utf16Range>,
        replacement: &str,
    ) -> Result<SpikeTransaction, SpikeBufferError> {
        let composition = self
            .composition
            .clone()
            .ok_or(SpikeBufferError::CompositionActive)?;
        let range = requested_range
            .map(|range| utf16_range_to_utf8(&self.text, range))
            .transpose()?
            .unwrap_or(composition.current_range);
        if range != composition.current_range {
            return Err(SpikeBufferError::CompositionRangeChanged {
                expected: composition.current_range,
                actual: range,
            });
        }
        self.ensure_text_matches(
            range,
            &composition.current_text,
            0,
            SpikeEditKind::CompositionCommit,
        )?;
        self.replace_raw(range, replacement)?;
        let selection_after = SpikeSelection::collapsed(Utf8Offset::new(
            composition.original_range.start.get() + replacement.len(),
        ));
        self.selection = selection_after;
        self.marked_range = None;
        self.composition = None;
        self.composition_phase = CompositionPhase::Committed;
        let transaction = self.composition_transaction(&composition, replacement, selection_after);
        self.history.push_new(transaction.clone());
        self.last_transaction_id = Some(transaction.id);
        Ok(transaction)
    }

    fn composition_transaction(
        &mut self,
        composition: &CompositionState,
        replacement: &str,
        selection_after: SpikeSelection,
    ) -> SpikeTransaction {
        SpikeTransaction {
            id: self.take_transaction_id(),
            replaced_range_before: composition.original_range,
            deleted_text: composition.original_text.clone(),
            inserted_text: replacement.to_string(),
            selection_before: composition.selection_before,
            selection_after,
            kind: SpikeEditKind::CompositionCommit,
        }
    }

    fn apply_new_transaction(
        &mut self,
        range: Utf8Range,
        replacement: &str,
        forced_kind: Option<SpikeEditKind>,
    ) -> Result<SpikeTransaction, SpikeBufferError> {
        let deleted_text = self.checked_slice(range)?.to_string();
        let selection_before = self.selection;
        let selection_after =
            SpikeSelection::collapsed(Utf8Offset::new(range.start.get() + replacement.len()));
        let kind = forced_kind.unwrap_or_else(|| {
            if range.is_empty() && !replacement.is_empty() {
                SpikeEditKind::Insert
            } else if replacement.is_empty() {
                SpikeEditKind::Delete
            } else {
                SpikeEditKind::ReplaceSelection
            }
        });
        let transaction = SpikeTransaction {
            id: self.take_transaction_id(),
            replaced_range_before: range,
            deleted_text,
            inserted_text: replacement.to_string(),
            selection_before,
            selection_after,
            kind,
        };
        self.replace_raw(range, replacement)?;
        self.selection = selection_after;
        self.marked_range = None;
        self.composition_phase = CompositionPhase::Idle;
        self.history.push_new(transaction.clone());
        self.last_transaction_id = Some(transaction.id);
        Ok(transaction)
    }

    fn resolve_range(
        &self,
        requested_range: Option<Utf16Range>,
    ) -> Result<Utf8Range, SpikeBufferError> {
        requested_range.map_or_else(
            || Ok(self.selection.ordered_range()),
            |range| utf16_range_to_utf8(&self.text, range).map_err(Into::into),
        )
    }

    fn replace_raw(&mut self, range: Utf8Range, replacement: &str) -> Result<(), SpikeBufferError> {
        let deleted_utf16 = utf16_len(self.checked_slice(range)?);
        let replacement_utf16 = utf16_len(replacement);
        self.text.replace_range(range.as_std(), replacement);
        self.utf16_units = self.utf16_units - deleted_utf16 + replacement_utf16;
        self.revision = self.revision.saturating_add(1);
        Ok(())
    }

    fn ensure_text_matches(
        &self,
        range: Utf8Range,
        expected: &str,
        transaction_id: u64,
        operation: SpikeEditKind,
    ) -> Result<(), SpikeBufferError> {
        if self.checked_slice(range)? == expected {
            Ok(())
        } else {
            Err(SpikeBufferError::HistoryTextMismatch {
                transaction_id,
                operation,
            })
        }
    }

    fn checked_slice(&self, range: Utf8Range) -> Result<&str, SpikeBufferError> {
        self.validate_range(range)?;
        self.text
            .get(range.as_std())
            .ok_or_else(|| OffsetError::InvalidBoundary {
                offset: range.start.get(),
                encoding: super::offset::Encoding::Utf8,
            })
            .map_err(Into::into)
    }

    fn validate_range(&self, range: Utf8Range) -> Result<(), SpikeBufferError> {
        if range.end.get() > self.text.len() {
            return Err(OffsetError::OutOfBounds {
                offset: range.end.get(),
                length: self.text.len(),
                encoding: super::offset::Encoding::Utf8,
            }
            .into());
        }
        for offset in [range.start, range.end] {
            if !self.text.is_char_boundary(offset.get()) {
                return Err(OffsetError::InvalidBoundary {
                    offset: offset.get(),
                    encoding: super::offset::Encoding::Utf8,
                }
                .into());
            }
        }
        Ok(())
    }

    fn valid_boundary_at_or_before(&self, requested: usize) -> usize {
        let mut offset = requested.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset = offset.saturating_sub(1);
        }
        offset
    }

    fn take_transaction_id(&mut self) -> u64 {
        let id = self.next_transaction_id;
        self.next_transaction_id = self.next_transaction_id.saturating_add(1);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    enum ModeledImeCallback {
        Mark(&'static str),
        Commit(&'static str),
        Cancel,
        Unmark,
    }

    fn replay_modeled_sequence(
        buffer: &mut SpikeBuffer,
        callbacks: &[ModeledImeCallback],
    ) -> Result<(), SpikeBufferError> {
        for callback in callbacks {
            match callback {
                ModeledImeCallback::Mark(text) => {
                    buffer.replace_and_mark(None, text, None)?;
                }
                ModeledImeCallback::Commit(text) => {
                    buffer.replace_committed(None, text)?;
                }
                ModeledImeCallback::Cancel => {
                    buffer.cancel_composition()?;
                }
                ModeledImeCallback::Unmark => {
                    buffer.unmark_composition()?;
                }
            }
        }
        Ok(())
    }

    fn selection(start: usize, end: usize) -> SpikeSelection {
        SpikeSelection::new(Utf8Offset::new(start), Utf8Offset::new(end))
    }

    fn replace(buffer: &mut SpikeBuffer, text: &str) -> SpikeTransaction {
        match buffer.replace_committed(None, text) {
            Ok(transaction) => transaction,
            Err(error) => panic!("test replacement failed: {error}"),
        }
    }

    #[test]
    fn insert_undo_restores_text_and_selection_before() {
        let mut buffer = SpikeBuffer::new("a");
        let before = buffer.selection();
        replace(&mut buffer, "b");
        let result = buffer.undo();

        assert!(result.is_ok());
        assert_eq!(buffer.text(), "a");
        assert_eq!(buffer.selection(), before);
    }

    #[test]
    fn insert_redo_restores_text_and_selection_after() {
        let mut buffer = SpikeBuffer::new("a");
        let transaction = replace(&mut buffer, "b");
        assert!(buffer.undo().is_ok());
        assert!(buffer.redo().is_ok());

        assert_eq!(buffer.text(), "ab");
        assert_eq!(buffer.selection(), transaction.selection_after);
    }

    #[test]
    fn replace_selection_round_trips() {
        let mut buffer = SpikeBuffer::new("English");
        assert!(buffer.set_selection(selection(0, 7)).is_ok());
        let transaction = replace(&mut buffer, "现在");
        assert_eq!(buffer.text(), "现在");
        assert!(buffer.undo().is_ok());
        assert_eq!(buffer.text(), "English");
        assert_eq!(buffer.selection(), selection(0, 7));
        assert!(buffer.redo().is_ok());
        assert_eq!(buffer.text(), "现在");
        assert_eq!(buffer.selection(), transaction.selection_after);
    }

    #[test]
    fn delete_undo_restores_deleted_fragment() {
        let mut buffer = SpikeBuffer::new("abc");
        assert!(buffer.backspace().is_ok());
        assert_eq!(buffer.text(), "ab");
        assert!(buffer.undo().is_ok());
        assert_eq!(buffer.text(), "abc");
    }

    #[test]
    fn undo_ignores_current_caret_and_uses_transaction_range() {
        let mut buffer = SpikeBuffer::new("");
        replace(&mut buffer, "a");
        replace(&mut buffer, "b");
        replace(&mut buffer, "c");
        assert!(buffer.set_caret(Utf8Offset::new(0)).is_ok());
        assert!(buffer.undo().is_ok());

        assert_eq!(buffer.text(), "ab");
        assert_eq!(buffer.selection(), selection(2, 2));
    }

    #[test]
    fn new_input_after_undo_clears_redo() {
        let mut buffer = SpikeBuffer::new("");
        replace(&mut buffer, "a");
        assert!(buffer.undo().is_ok());
        replace(&mut buffer, "b");

        assert_eq!(buffer.redo_len(), 0);
        assert!(matches!(buffer.redo(), Ok(None)));
    }

    #[test]
    fn transaction_stores_only_affected_fragments() {
        let mut buffer = SpikeBuffer::new("prefix OLD suffix");
        assert!(buffer.set_selection(selection(7, 10)).is_ok());
        let transaction = replace(&mut buffer, "NEW");

        assert_eq!(transaction.deleted_text, "OLD");
        assert_eq!(transaction.inserted_text, "NEW");
        assert_ne!(transaction.deleted_text, "prefix OLD suffix");
    }

    #[test]
    fn marked_updates_create_one_transaction_only_at_commit() {
        let mut buffer = SpikeBuffer::new("");
        assert!(matches!(
            buffer.replace_and_mark(None, "z", None),
            Ok(CompositionOutcome::Updated)
        ));
        assert!(matches!(
            buffer.replace_and_mark(None, "zhong", None),
            Ok(CompositionOutcome::Updated)
        ));
        assert_eq!(buffer.undo_len(), 0);
        assert!(buffer.replace_committed(None, "中").is_ok());

        assert_eq!(buffer.undo_len(), 1);
        assert_eq!(buffer.text(), "中");
    }

    #[test]
    fn modeled_marked_updates_then_commit_create_one_undo_entry() {
        let mut buffer = SpikeBuffer::new("");
        let result = replay_modeled_sequence(
            &mut buffer,
            &[
                ModeledImeCallback::Mark("z"),
                ModeledImeCallback::Mark("zhong"),
                ModeledImeCallback::Commit("中"),
            ],
        );

        assert!(result.is_ok());
        assert_eq!(buffer.text(), "中");
        assert_eq!(buffer.undo_len(), 1);
        assert_eq!(buffer.marked_range(), None);
        assert_eq!(buffer.composition_phase(), CompositionPhase::Committed);
    }

    #[test]
    fn modeled_cancel_restores_original_selection_without_history() {
        let mut buffer = SpikeBuffer::new("English");
        assert!(buffer.set_selection(selection(0, 7)).is_ok());
        let result = replay_modeled_sequence(
            &mut buffer,
            &[ModeledImeCallback::Mark("xian"), ModeledImeCallback::Cancel],
        );

        assert!(result.is_ok());
        assert_eq!(buffer.text(), "English");
        assert_eq!(buffer.selection(), selection(0, 7));
        assert_eq!(buffer.undo_len(), 0);
        assert_eq!(buffer.marked_range(), None);
        assert_eq!(buffer.composition_phase(), CompositionPhase::Cancelled);
    }

    #[test]
    fn modeled_unmark_is_ambiguous_and_does_not_choose_commit_or_cancel() {
        let mut buffer = SpikeBuffer::new("");
        let result = replay_modeled_sequence(
            &mut buffer,
            &[
                ModeledImeCallback::Mark("zhong"),
                ModeledImeCallback::Unmark,
            ],
        );

        assert!(result.is_ok());
        assert_eq!(buffer.text(), "zhong");
        assert_eq!(buffer.undo_len(), 0);
        assert_eq!(buffer.marked_range(), None);
        assert_eq!(
            buffer.composition_phase(),
            CompositionPhase::AmbiguousTermination
        );
    }

    #[test]
    fn modeled_selected_composition_commit_undo_and_redo_round_trip() {
        let mut buffer = SpikeBuffer::new("English");
        assert!(buffer.set_selection(selection(0, 7)).is_ok());
        assert!(
            replay_modeled_sequence(
                &mut buffer,
                &[
                    ModeledImeCallback::Mark("xian"),
                    ModeledImeCallback::Commit("现在"),
                ],
            )
            .is_ok()
        );
        let committed_selection = buffer.selection();

        assert!(buffer.undo().is_ok());
        assert_eq!(buffer.text(), "English");
        assert_eq!(buffer.selection(), selection(0, 7));
        assert!(buffer.redo().is_ok());
        assert_eq!(buffer.text(), "现在");
        assert_eq!(buffer.selection(), committed_selection);
    }

    #[test]
    fn composition_commit_undo_restores_original_text_and_selection() {
        let mut buffer = SpikeBuffer::new("English");
        assert!(buffer.set_selection(selection(0, 7)).is_ok());
        assert!(buffer.replace_and_mark(None, "xian", None).is_ok());
        assert!(buffer.replace_committed(None, "现在").is_ok());
        assert!(buffer.undo().is_ok());

        assert_eq!(buffer.text(), "English");
        assert_eq!(buffer.selection(), selection(0, 7));
        assert_eq!(buffer.marked_range(), None);
    }

    #[test]
    fn composition_cancel_restores_original_without_history() {
        let mut buffer = SpikeBuffer::new("English");
        assert!(buffer.set_selection(selection(0, 7)).is_ok());
        assert!(buffer.replace_and_mark(None, "xian", None).is_ok());
        assert!(matches!(
            buffer.cancel_composition(),
            Ok(CompositionOutcome::Cancelled)
        ));

        assert_eq!(buffer.text(), "English");
        assert_eq!(buffer.selection(), selection(0, 7));
        assert_eq!(buffer.undo_len(), 0);
        assert_eq!(buffer.marked_range(), None);
    }

    #[test]
    fn composition_commit_redo_restores_committed_selection() {
        let mut buffer = SpikeBuffer::new("");
        assert!(buffer.replace_and_mark(None, "zhong", None).is_ok());
        let transaction = match buffer.replace_committed(None, "中") {
            Ok(transaction) => transaction,
            Err(error) => panic!("test composition commit failed: {error}"),
        };
        assert!(buffer.undo().is_ok());
        assert!(buffer.redo().is_ok());

        assert_eq!(buffer.text(), "中");
        assert_eq!(buffer.selection(), transaction.selection_after);
        assert_eq!(buffer.marked_range(), None);
    }

    #[test]
    fn unmark_enters_ambiguous_state_without_silent_transaction() {
        let mut buffer = SpikeBuffer::new("");
        assert!(buffer.replace_and_mark(None, "zhong", None).is_ok());
        assert!(matches!(
            buffer.unmark_composition(),
            Ok(Some(CompositionOutcome::AmbiguousTermination))
        ));

        assert_eq!(buffer.text(), "zhong");
        assert_eq!(buffer.undo_len(), 0);
        assert_eq!(buffer.marked_range(), None);
        assert_eq!(
            buffer.composition_phase(),
            CompositionPhase::AmbiguousTermination
        );
        assert!(buffer.composition_active());
        assert!(matches!(
            buffer.undo(),
            Err(SpikeBufferError::CompositionActive)
        ));
    }

    #[test]
    fn explicit_commit_after_ambiguous_unmark_still_creates_one_transaction() {
        let mut buffer = SpikeBuffer::new("English");
        assert!(buffer.set_selection(selection(0, 7)).is_ok());
        assert!(buffer.replace_and_mark(None, "xian", None).is_ok());
        assert!(buffer.unmark_composition().is_ok());
        assert_eq!(buffer.undo_len(), 0);
        assert!(buffer.replace_committed(None, "现在").is_ok());

        assert_eq!(buffer.text(), "现在");
        assert_eq!(buffer.undo_len(), 1);
        assert!(buffer.undo().is_ok());
        assert_eq!(buffer.text(), "English");
        assert_eq!(buffer.selection(), selection(0, 7));
    }

    #[test]
    fn real_escape_fingerprint_restores_original_selection_without_history() {
        // Evidence-derived from the Step 3C-2A/2B real macOS trace. This is
        // intentionally scoped to the locked GPUI/macOS Simplified Pinyin matrix.
        let original = "Line 01 — English 中文 input test";
        let original_selection = selection(12, 19);
        let mut buffer = SpikeBuffer::new(original);
        assert!(buffer.set_selection(original_selection).is_ok());

        for marked in ["x", "xi", "xian", "xian z", "xian zai"] {
            assert!(matches!(
                buffer.replace_and_mark(None, marked, None),
                Ok(CompositionOutcome::Updated)
            ));
        }
        let last_transaction_before = buffer.last_transaction_id();
        let result = buffer.replace_and_mark(None, "", None);

        assert!(matches!(result, Ok(CompositionOutcome::Cancelled)));
        assert_eq!(buffer.text(), original);
        assert_eq!(buffer.selection(), original_selection);
        assert_eq!(buffer.marked_range(), None);
        assert!(!buffer.composition_active());
        assert_eq!(buffer.composition_phase(), CompositionPhase::Cancelled);
        assert_eq!(buffer.undo_len(), 0);
        assert_eq!(buffer.redo_len(), 0);
        assert_eq!(buffer.last_transaction_id(), last_transaction_before);
    }

    #[test]
    fn real_escape_fingerprint_restores_insertion_caret_without_history() {
        // Evidence-derived from the same real empty-marked Escape Fingerprint,
        // applied to an insertion rather than an existing Selection.
        let original = "prefix suffix";
        let original_selection = selection(7, 7);
        let mut buffer = SpikeBuffer::new(original);
        assert!(buffer.set_selection(original_selection).is_ok());

        for marked in ["x", "xia", "xian", "xian zai"] {
            assert!(buffer.replace_and_mark(None, marked, None).is_ok());
        }
        let result = buffer.replace_and_mark(None, "", None);

        assert!(matches!(result, Ok(CompositionOutcome::Cancelled)));
        assert_eq!(buffer.text(), original);
        assert_eq!(buffer.selection(), original_selection);
        assert_eq!(buffer.marked_range(), None);
        assert!(!buffer.composition_active());
        assert_eq!(buffer.composition_phase(), CompositionPhase::Cancelled);
        assert_eq!(buffer.undo_len(), 0);
    }

    #[test]
    fn repeated_marked_updates_cancel_once_without_residue() {
        let mut buffer = SpikeBuffer::new_at_start("original");
        for marked in ["z", "zh", "zho", "zhong"] {
            assert!(buffer.replace_and_mark(None, marked, None).is_ok());
            assert_eq!(buffer.undo_len(), 0);
        }

        assert!(matches!(
            buffer.replace_and_mark(None, "", None),
            Ok(CompositionOutcome::Cancelled)
        ));
        assert_eq!(buffer.text(), "original");
        assert_eq!(buffer.selection(), selection(0, 0));
        assert_eq!(buffer.undo_len(), 0);
        assert_eq!(buffer.marked_range(), None);
        assert!(!buffer.composition_active());
    }

    #[test]
    fn empty_marked_cancel_restores_reversed_selection_direction() {
        let original_selection = selection(7, 0);
        let mut buffer = SpikeBuffer::new("English");
        assert!(buffer.set_selection(original_selection).is_ok());
        assert!(buffer.replace_and_mark(None, "xian zai", None).is_ok());

        assert!(matches!(
            buffer.replace_and_mark(None, "", None),
            Ok(CompositionOutcome::Cancelled)
        ));
        assert_eq!(buffer.text(), "English");
        assert_eq!(buffer.selection(), original_selection);
        assert!(buffer.selection().is_reversed());
    }

    #[test]
    fn empty_marked_cancel_preserves_existing_history_and_last_transaction() {
        let mut buffer = SpikeBuffer::new("");
        let first = replace(&mut buffer, "a");
        let second = replace(&mut buffer, "b");
        assert!(buffer.undo().is_ok());
        assert_eq!(buffer.text(), "a");
        assert_eq!(buffer.undo_len(), 1);
        assert_eq!(buffer.redo_len(), 1);
        let last_transaction_before = buffer.last_transaction_id();

        assert!(buffer.replace_and_mark(None, "xian", None).is_ok());
        assert!(matches!(
            buffer.replace_and_mark(None, "", None),
            Ok(CompositionOutcome::Cancelled)
        ));
        assert_eq!(buffer.text(), "a");
        assert_eq!(buffer.undo_len(), 1);
        assert_eq!(buffer.redo_len(), 1);
        assert_eq!(buffer.last_transaction_id(), last_transaction_before);

        assert_eq!(
            buffer.undo().ok().flatten().map(|item| item.id),
            Some(first.id)
        );
        assert_eq!(buffer.text(), "");
        assert_eq!(
            buffer.redo().ok().flatten().map(|item| item.id),
            Some(first.id)
        );
        assert_eq!(buffer.text(), "a");
        assert_eq!(
            buffer.redo().ok().flatten().map(|item| item.id),
            Some(second.id)
        );
        assert_eq!(buffer.text(), "ab");
    }

    #[test]
    fn ordinary_input_and_history_work_after_empty_marked_cancel() {
        let mut buffer = SpikeBuffer::new("base");
        let original_selection = buffer.selection();
        assert!(buffer.replace_and_mark(None, "xian", None).is_ok());
        assert!(matches!(
            buffer.replace_and_mark(None, "", None),
            Ok(CompositionOutcome::Cancelled)
        ));

        let transaction = replace(&mut buffer, "X");
        assert_eq!(buffer.text(), "baseX");
        assert!(buffer.undo().is_ok());
        assert_eq!(buffer.text(), "base");
        assert_eq!(buffer.selection(), original_selection);
        assert!(buffer.redo().is_ok());
        assert_eq!(buffer.text(), "baseX");
        assert_eq!(buffer.selection(), transaction.selection_after);
    }

    #[test]
    fn empty_marked_callback_without_composition_is_explicit_no_op() {
        let mut buffer = SpikeBuffer::new("English");
        assert!(buffer.set_selection(selection(0, 7)).is_ok());
        let transaction = replace(&mut buffer, "Now");
        let selection_before = buffer.selection();
        let phase_before = buffer.composition_phase();
        assert!(matches!(
            buffer.replace_and_mark(None, "", None),
            Ok(CompositionOutcome::IgnoredNoActiveComposition)
        ));

        assert_eq!(buffer.text(), "Now");
        assert_eq!(buffer.selection(), selection_before);
        assert_eq!(buffer.undo_len(), 1);
        assert_eq!(buffer.redo_len(), 0);
        assert_eq!(buffer.last_transaction_id(), Some(transaction.id));
        assert!(!buffer.composition_active());
        assert_eq!(buffer.composition_phase(), phase_before);
    }

    #[test]
    fn no_active_empty_marked_update_preserves_committed_phase() {
        let mut buffer = SpikeBuffer::new("");
        assert!(buffer.replace_and_mark(None, "zhong", None).is_ok());
        assert!(buffer.replace_committed(None, "中").is_ok());
        let selection_before = buffer.selection();
        let transaction_before = buffer.last_transaction_id();

        assert!(matches!(
            buffer.replace_and_mark(None, "", None),
            Ok(CompositionOutcome::IgnoredNoActiveComposition)
        ));
        assert_eq!(buffer.text(), "中");
        assert_eq!(buffer.selection(), selection_before);
        assert_eq!(buffer.composition_phase(), CompositionPhase::Committed);
        assert_eq!(buffer.undo_len(), 1);
        assert_eq!(buffer.last_transaction_id(), transaction_before);
    }

    #[test]
    fn failed_empty_marked_cancel_leaves_composition_and_history_unchanged() {
        let mut buffer = SpikeBuffer::new_at_start("original");
        assert!(buffer.replace_and_mark(None, "zhong", None).is_ok());
        buffer.text.replace_range(0..5, "other");
        let selection_before = buffer.selection();
        let marked_before = buffer.marked_range();

        let result = buffer.replace_and_mark(None, "", None);

        assert!(matches!(
            result,
            Err(SpikeBufferError::HistoryTextMismatch { .. })
        ));
        assert_eq!(buffer.text(), "otheroriginal");
        assert_eq!(buffer.selection(), selection_before);
        assert_eq!(buffer.marked_range(), marked_before);
        assert!(buffer.composition_active());
        assert_eq!(buffer.composition_phase(), CompositionPhase::Marked);
        assert_eq!(buffer.undo_len(), 0);
        assert_eq!(buffer.redo_len(), 0);
    }

    #[test]
    fn explicit_commit_fingerprints_remain_single_transactions() {
        for (marked, committed) in [("zhongwen", "中文"), ("zhongwen", "zhongwen")] {
            let mut buffer = SpikeBuffer::new("");
            assert!(buffer.replace_and_mark(None, marked, None).is_ok());
            let transaction = match buffer.replace_committed(None, committed) {
                Ok(transaction) => transaction,
                Err(error) => panic!("test composition commit failed: {error}"),
            };
            assert_eq!(transaction.kind, SpikeEditKind::CompositionCommit);
            assert_eq!(buffer.composition_phase(), CompositionPhase::Committed);
            assert_eq!(buffer.undo_len(), 1);
            assert_eq!(buffer.redo_len(), 0);
            assert!(buffer.undo().is_ok());
            assert_eq!(buffer.text(), "");
            assert_eq!(buffer.selection(), selection(0, 0));
            assert!(buffer.redo().is_ok());
            assert_eq!(buffer.text(), committed);
            assert_eq!(buffer.selection(), transaction.selection_after);
        }

        let mut replacement = SpikeBuffer::new("English");
        let original_selection = selection(0, 7);
        assert!(replacement.set_selection(original_selection).is_ok());
        assert!(replacement.replace_and_mark(None, "xian zai", None).is_ok());
        let transaction = match replacement.replace_committed(None, "现在") {
            Ok(transaction) => transaction,
            Err(error) => panic!("test Selection composition commit failed: {error}"),
        };
        assert_eq!(replacement.composition_phase(), CompositionPhase::Committed);
        assert_eq!(replacement.undo_len(), 1);
        assert!(replacement.undo().is_ok());
        assert_eq!(replacement.text(), "English");
        assert_eq!(replacement.selection(), original_selection);
        assert!(replacement.redo().is_ok());
        assert_eq!(replacement.text(), "现在");
        assert_eq!(replacement.selection(), transaction.selection_after);
    }
}
