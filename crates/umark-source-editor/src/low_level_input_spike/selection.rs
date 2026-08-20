use super::offset::{Utf8Offset, Utf8Range};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpikeSelection {
    pub anchor: Utf8Offset,
    pub head: Utf8Offset,
}

impl SpikeSelection {
    pub const fn new(anchor: Utf8Offset, head: Utf8Offset) -> Self {
        Self { anchor, head }
    }

    pub const fn collapsed(at: Utf8Offset) -> Self {
        Self::new(at, at)
    }

    pub fn ordered_range(self) -> Utf8Range {
        if self.anchor <= self.head {
            Utf8Range {
                start: self.anchor,
                end: self.head,
            }
        } else {
            Utf8Range {
                start: self.head,
                end: self.anchor,
            }
        }
    }

    pub fn is_reversed(self) -> bool {
        self.head < self.anchor
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.head
    }
}
