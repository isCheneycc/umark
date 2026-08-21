use crate::offset::Utf8Offset;

/// Resolves an anchor's affinity when text is inserted at its position.
///
/// Step 4B stores this value but deliberately does not transform anchors. The
/// transformation rules belong to Step 4C's transaction system.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AnchorBias {
    /// Keep the anchor before text inserted at its position.
    Before,
    /// Keep the anchor after text inserted at its position.
    After,
}

/// A UTF-8 document position together with its insertion affinity.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TextAnchor {
    /// The anchor's canonical UTF-8 byte position.
    pub offset: Utf8Offset,
    /// The anchor's affinity for future edits at the same position.
    pub bias: AnchorBias,
}

impl TextAnchor {
    /// Creates an anchor without validating it against a particular document.
    #[must_use]
    pub const fn new(offset: Utf8Offset, bias: AnchorBias) -> Self {
        Self { offset, bias }
    }

    /// Creates an anchor that stays before a future insertion at `offset`.
    #[must_use]
    pub const fn before(offset: Utf8Offset) -> Self {
        Self::new(offset, AnchorBias::Before)
    }

    /// Creates an anchor that stays after a future insertion at `offset`.
    #[must_use]
    pub const fn after(offset: Utf8Offset) -> Self {
        Self::new(offset, AnchorBias::After)
    }

    /// Returns the anchor's canonical UTF-8 byte position.
    #[must_use]
    pub const fn offset(self) -> Utf8Offset {
        self.offset
    }
}

#[cfg(test)]
mod tests {
    use crate::offset::Utf8Offset;

    use super::{AnchorBias, TextAnchor};

    #[test]
    fn helpers_preserve_position_and_bias() {
        let before = TextAnchor::before(Utf8Offset::new(4));
        let after = TextAnchor::after(Utf8Offset::new(4));

        assert_eq!(before.offset(), Utf8Offset::new(4));
        assert_eq!(before.bias, AnchorBias::Before);
        assert_eq!(after.offset(), Utf8Offset::new(4));
        assert_eq!(after.bias, AnchorBias::After);
        assert_ne!(before, after);
    }
}
