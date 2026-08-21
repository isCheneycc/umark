use crate::{offset::Utf8Offset, span::SourceSpan};

/// Resolves an anchor's affinity when an edit touches its position.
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

    /// Migrates this anchor through one replacement expressed in pre-edit
    /// UTF-8 coordinates.
    ///
    /// Positions before `replaced` remain fixed and positions after it shift
    /// by the replacement's byte delta. At a pure insertion point,
    /// [`AnchorBias::Before`] stays before the inserted bytes while
    /// [`AnchorBias::After`] follows them. For a non-empty replacement, a
    /// biased anchor at the start or inside the removed range resolves to the
    /// corresponding edge of the replacement. An anchor at the old exclusive
    /// end resolves to the new exclusive end while retaining its bias.
    ///
    /// # Errors
    ///
    /// Returns [`AnchorTransformError::OffsetOverflow`] when the transformed
    /// UTF-8 coordinate cannot be represented by `usize`.
    pub fn transformed_by(
        self,
        replaced: SourceSpan,
        replacement_len_bytes: usize,
    ) -> Result<Self, AnchorTransformError> {
        let start = replaced.start().get();
        let end = replaced.end().get();
        let position = self.offset.get();
        let new_end = start.checked_add(replacement_len_bytes).ok_or(
            AnchorTransformError::OffsetOverflow {
                offset: self.offset,
                replaced,
                replacement_len_bytes,
            },
        )?;

        let transformed = if position < start {
            position
        } else if position > end {
            position
                .checked_sub(replaced.len_bytes())
                .and_then(|shifted| shifted.checked_add(replacement_len_bytes))
                .ok_or(AnchorTransformError::OffsetOverflow {
                    offset: self.offset,
                    replaced,
                    replacement_len_bytes,
                })?
        } else if replaced.is_empty() {
            match self.bias {
                AnchorBias::Before => start,
                AnchorBias::After => new_end,
            }
        } else if position == end {
            new_end
        } else {
            match self.bias {
                AnchorBias::Before => start,
                AnchorBias::After => new_end,
            }
        };

        Ok(Self::new(Utf8Offset::new(transformed), self.bias))
    }
}

/// An arithmetic failure while migrating an anchor through a UTF-8 edit.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AnchorTransformError {
    /// The transformed UTF-8 byte coordinate would exceed `usize::MAX`.
    #[error(
        "anchor at {offset} overflows while replacing {replaced:?} with {replacement_len_bytes} UTF-8 bytes"
    )]
    OffsetOverflow {
        /// The anchor position before the edit.
        offset: Utf8Offset,
        /// The replaced range in pre-edit coordinates.
        replaced: SourceSpan,
        /// The UTF-8 byte length of the inserted text.
        replacement_len_bytes: usize,
    },
}

/// The exact changed replacement geometry produced by a document operation.
///
/// Each retained replacement stores only its pre-edit [`SourceSpan`] and the
/// inserted UTF-8 byte length. Replacements are ordered exactly as the rope
/// mutations occurred, so grouped undo/redo and right-to-left multi-edits can
/// migrate anchors without retaining text or exposing Ropey. Content no-ops
/// are absent.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AnchorTransform {
    replacements: Box<[AnchorReplacement]>,
}

impl AnchorTransform {
    /// Creates an identity transform with no changed replacements.
    #[must_use]
    pub fn identity() -> Self {
        Self::default()
    }

    /// Returns whether the operation changed no source bytes.
    #[must_use]
    pub const fn is_identity(&self) -> bool {
        self.replacements.is_empty()
    }

    /// Returns whether no changed primitive replacements are retained.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.replacements.is_empty()
    }

    /// Returns the number of changed primitive replacements.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.replacements.len()
    }

    /// Migrates an anchor through the exact changed replacements.
    ///
    /// # Errors
    ///
    /// Returns [`AnchorTransformError::OffsetOverflow`] when any intermediate
    /// UTF-8 coordinate cannot be represented by `usize`.
    pub fn transform_anchor(
        &self,
        mut anchor: TextAnchor,
    ) -> Result<TextAnchor, AnchorTransformError> {
        for replacement in &self.replacements {
            anchor = anchor.transformed_by(replacement.range, replacement.replacement_len_bytes)?;
        }
        Ok(anchor)
    }

    /// Migrates both endpoints while preserving selection direction and bias.
    ///
    /// # Errors
    ///
    /// Returns the same arithmetic failure as [`Self::transform_anchor`].
    pub fn transform_selection(
        &self,
        selection: crate::selection::Selection,
    ) -> Result<crate::selection::Selection, AnchorTransformError> {
        Ok(crate::selection::Selection::new(
            self.transform_anchor(selection.anchor)?,
            self.transform_anchor(selection.head)?,
        ))
    }

    pub(crate) fn from_replacements(
        replacements: impl IntoIterator<Item = (SourceSpan, usize)>,
    ) -> Self {
        Self {
            replacements: replacements
                .into_iter()
                .map(|(range, replacement_len_bytes)| AnchorReplacement {
                    range,
                    replacement_len_bytes,
                })
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AnchorReplacement {
    range: SourceSpan,
    replacement_len_bytes: usize,
}

#[cfg(test)]
mod tests {
    use crate::offset::Utf8Offset;

    use crate::span::SourceSpan;

    use crate::selection::Selection;

    use super::{AnchorBias, AnchorTransform, AnchorTransformError, TextAnchor};

    fn span(start: usize, end: usize) -> SourceSpan {
        match SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
            Ok(value) => value,
            Err(error) => unreachable!("test span must be ordered: {error}"),
        }
    }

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

    #[test]
    fn insertion_bias_controls_an_anchor_at_the_insertion_point() {
        let inserted_at_four = span(4, 4);

        assert_eq!(
            TextAnchor::before(Utf8Offset::new(4)).transformed_by(inserted_at_four, 3),
            Ok(TextAnchor::before(Utf8Offset::new(4)))
        );
        assert_eq!(
            TextAnchor::after(Utf8Offset::new(4)).transformed_by(inserted_at_four, 3),
            Ok(TextAnchor::after(Utf8Offset::new(7)))
        );
    }

    #[test]
    fn replacement_bias_controls_start_and_interior_anchors() {
        let replaced = span(4, 9);

        for position in [4, 6] {
            assert_eq!(
                TextAnchor::before(Utf8Offset::new(position)).transformed_by(replaced, 2),
                Ok(TextAnchor::before(Utf8Offset::new(4)))
            );
            assert_eq!(
                TextAnchor::after(Utf8Offset::new(position)).transformed_by(replaced, 2),
                Ok(TextAnchor::after(Utf8Offset::new(6)))
            );
        }
    }

    #[test]
    fn replacement_end_and_following_anchors_shift_to_exact_boundaries() {
        let replaced = span(4, 9);

        assert_eq!(
            TextAnchor::before(Utf8Offset::new(9)).transformed_by(replaced, 2),
            Ok(TextAnchor::before(Utf8Offset::new(6)))
        );
        assert_eq!(
            TextAnchor::after(Utf8Offset::new(12)).transformed_by(replaced, 2),
            Ok(TextAnchor::after(Utf8Offset::new(9)))
        );
        assert_eq!(
            TextAnchor::before(Utf8Offset::new(2)).transformed_by(replaced, 2),
            Ok(TextAnchor::before(Utf8Offset::new(2)))
        );
    }

    #[test]
    fn overflowing_replacement_is_reported() {
        let anchor = TextAnchor::after(Utf8Offset::new(usize::MAX));
        let replaced = SourceSpan::empty_at(Utf8Offset::new(usize::MAX));

        assert_eq!(
            anchor.transformed_by(replaced, 1),
            Err(AnchorTransformError::OffsetOverflow {
                offset: Utf8Offset::new(usize::MAX),
                replaced,
                replacement_len_bytes: 1,
            })
        );
    }

    #[test]
    fn exact_transform_applies_primitive_geometry_in_chronological_order() {
        let transform = AnchorTransform::from_replacements([(span(8, 10), 1), (span(2, 4), 4)]);
        let reversed = Selection::new(
            TextAnchor::after(Utf8Offset::new(12)),
            TextAnchor::before(Utf8Offset::new(3)),
        );

        assert_eq!(transform.len(), 2);
        assert!(!transform.is_identity());
        assert_eq!(
            transform.transform_selection(reversed),
            Ok(Selection::new(
                TextAnchor::after(Utf8Offset::new(13)),
                TextAnchor::before(Utf8Offset::new(2)),
            ))
        );
    }

    #[test]
    fn identity_transform_preserves_anchor_and_selection() {
        let transform = AnchorTransform::identity();
        let anchor = TextAnchor::after(Utf8Offset::new(7));
        let selection = Selection::collapsed(anchor);

        assert!(transform.is_identity());
        assert!(transform.is_empty());
        assert_eq!(transform.len(), 0);
        assert_eq!(transform.transform_anchor(anchor), Ok(anchor));
        assert_eq!(transform.transform_selection(selection), Ok(selection));
    }
}
