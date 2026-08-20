use std::fmt;

use super::{offset::Utf8Range, selection::SpikeSelection};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpikeEditKind {
    Insert,
    Delete,
    ReplaceSelection,
    CompositionCommit,
    Undo,
    Redo,
}

impl fmt::Display for SpikeEditKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Insert => "Insert",
            Self::Delete => "Delete",
            Self::ReplaceSelection => "ReplaceSelection",
            Self::CompositionCommit => "CompositionCommit",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
        };
        formatter.write_str(name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpikeTransaction {
    pub id: u64,
    pub replaced_range_before: Utf8Range,
    pub deleted_text: String,
    pub inserted_text: String,
    pub selection_before: SpikeSelection,
    pub selection_after: SpikeSelection,
    pub kind: SpikeEditKind,
}

impl SpikeTransaction {
    pub fn inserted_range(&self) -> Utf8Range {
        Utf8Range {
            start: self.replaced_range_before.start,
            end: super::offset::Utf8Offset::new(
                self.replaced_range_before.start.get() + self.inserted_text.len(),
            ),
        }
    }

    pub fn deleted_range_after_undo(&self) -> Utf8Range {
        Utf8Range {
            start: self.replaced_range_before.start,
            end: super::offset::Utf8Offset::new(
                self.replaced_range_before.start.get() + self.deleted_text.len(),
            ),
        }
    }
}
