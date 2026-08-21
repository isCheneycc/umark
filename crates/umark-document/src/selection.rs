use crate::{
    anchor::{AnchorBias, TextAnchor},
    offset::Utf8Offset,
    span::SourceSpan,
};

/// A directional text selection represented by independent anchors.
///
/// `anchor` and `head` are never permanently normalized to start/end. This
/// preserves both selection direction and insertion bias for composition and
/// undo restoration in later steps.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Selection {
    /// The fixed end from which the selection was extended.
    pub anchor: TextAnchor,
    /// The active caret end of the selection.
    pub head: TextAnchor,
}

impl Selection {
    /// Creates a directional selection without validating document bounds.
    #[must_use]
    pub const fn new(anchor: TextAnchor, head: TextAnchor) -> Self {
        Self { anchor, head }
    }

    /// Creates a collapsed selection from one complete anchor.
    #[must_use]
    pub const fn collapsed(at: TextAnchor) -> Self {
        Self::new(at, at)
    }

    /// Creates a collapsed selection at an offset with an explicit bias.
    #[must_use]
    pub const fn collapsed_at(offset: Utf8Offset, bias: AnchorBias) -> Self {
        Self::collapsed(TextAnchor::new(offset, bias))
    }

    /// Returns whether anchor and head have the same position.
    ///
    /// Equal positions are textually collapsed even if independently supplied
    /// anchors carry different biases.
    #[must_use]
    pub const fn is_collapsed(self) -> bool {
        self.anchor.offset.get() == self.head.offset.get()
    }

    /// Returns whether the active head precedes the fixed anchor.
    #[must_use]
    pub const fn is_reversed(self) -> bool {
        self.head.offset.get() < self.anchor.offset.get()
    }

    /// Returns the selection's ordered half-open text span.
    ///
    /// The returned span is a derived view. It does not modify or discard the
    /// original anchor/head direction or either bias.
    #[must_use]
    pub const fn ordered_span(self) -> SourceSpan {
        SourceSpan::ordered_between(self.anchor.offset, self.head.offset)
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        anchor::{AnchorBias, TextAnchor},
        offset::Utf8Offset,
        span::SourceSpan,
    };

    use super::Selection;

    #[test]
    fn collapsed_selection_preserves_bias() {
        let selection = Selection::collapsed_at(Utf8Offset::new(5), AnchorBias::After);
        assert!(selection.is_collapsed());
        assert!(!selection.is_reversed());
        assert_eq!(selection.anchor.bias, AnchorBias::After);
        assert_eq!(selection.head.bias, AnchorBias::After);
        assert_eq!(
            selection.ordered_span(),
            SourceSpan::empty_at(Utf8Offset::new(5))
        );
    }

    #[test]
    fn reversed_selection_keeps_direction_and_bias() {
        let anchor = TextAnchor::after(Utf8Offset::new(9));
        let head = TextAnchor::before(Utf8Offset::new(3));
        let selection = Selection::new(anchor, head);

        assert!(selection.is_reversed());
        assert_eq!(selection.anchor, anchor);
        assert_eq!(selection.head, head);
        assert_eq!(selection.ordered_span().start(), Utf8Offset::new(3));
        assert_eq!(selection.ordered_span().end(), Utf8Offset::new(9));
    }

    #[test]
    fn equal_positions_with_distinct_biases_are_textually_collapsed() {
        let selection = Selection::new(
            TextAnchor::before(Utf8Offset::new(4)),
            TextAnchor::after(Utf8Offset::new(4)),
        );

        assert!(selection.is_collapsed());
        assert!(!selection.is_reversed());
        assert_ne!(selection.anchor.bias, selection.head.bias);
    }
}
