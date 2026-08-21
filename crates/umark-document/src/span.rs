use crate::offset::{DocumentError, Utf8Offset};

/// A half-open UTF-8 byte range in document text.
///
/// The range is always ordered as `[start, end)`. It validates only ordering;
/// a [`DocumentBuffer`](crate::buffer::DocumentBuffer) validates bounds and
/// UTF-8 character boundaries when consuming the span.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct SourceSpan {
    start: Utf8Offset,
    end: Utf8Offset,
}

impl SourceSpan {
    /// Creates an ordered half-open span.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentError::ReversedRange`] instead of silently sorting a
    /// reversed range.
    pub const fn try_new(start: Utf8Offset, end: Utf8Offset) -> Result<Self, DocumentError> {
        if start.get() <= end.get() {
            Ok(Self { start, end })
        } else {
            Err(DocumentError::ReversedRange { start, end })
        }
    }

    /// Creates an empty span at `offset`.
    #[must_use]
    pub const fn empty_at(offset: Utf8Offset) -> Self {
        Self {
            start: offset,
            end: offset,
        }
    }

    /// Returns the inclusive start of the span.
    #[must_use]
    pub const fn start(self) -> Utf8Offset {
        self.start
    }

    /// Returns the exclusive end of the span.
    #[must_use]
    pub const fn end(self) -> Utf8Offset {
        self.end
    }

    /// Returns whether the span contains no bytes.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.start.get() == self.end.get()
    }

    /// Returns the span length in UTF-8 bytes.
    #[must_use]
    pub const fn len_bytes(self) -> usize {
        self.end.get() - self.start.get()
    }

    /// Returns whether `offset` belongs to the half-open span.
    #[must_use]
    pub const fn contains(self, offset: Utf8Offset) -> bool {
        self.start.get() <= offset.get() && offset.get() < self.end.get()
    }

    /// Returns whether `offset` lies between both span endpoints, inclusive.
    ///
    /// This is useful for caret positions, where the exclusive text endpoint
    /// is still a valid collapsed document position.
    #[must_use]
    pub const fn contains_inclusive_end(self, offset: Utf8Offset) -> bool {
        self.start.get() <= offset.get() && offset.get() <= self.end.get()
    }

    /// Returns the ordered extent between two selection endpoints.
    ///
    /// This is crate-private because public range construction must reject,
    /// rather than normalize, reversed input. Selection ordering is an explicit
    /// derived-view operation and cannot create an invalid span.
    pub(crate) const fn ordered_between(first: Utf8Offset, second: Utf8Offset) -> Self {
        if first.get() <= second.get() {
            Self {
                start: first,
                end: second,
            }
        } else {
            Self {
                start: second,
                end: first,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::offset::{DocumentError, Utf8Offset};

    use super::SourceSpan;

    #[test]
    fn ordered_span_is_half_open() {
        let result = SourceSpan::try_new(Utf8Offset::new(2), Utf8Offset::new(5));
        let expected = SourceSpan::ordered_between(Utf8Offset::new(2), Utf8Offset::new(5));
        assert_eq!(result, Ok(expected));
        assert_eq!(expected.start(), Utf8Offset::new(2));
        assert_eq!(expected.end(), Utf8Offset::new(5));
        assert_eq!(expected.len_bytes(), 3);
        assert!(expected.contains(Utf8Offset::new(2)));
        assert!(expected.contains(Utf8Offset::new(4)));
        assert!(!expected.contains(Utf8Offset::new(5)));
        assert!(expected.contains_inclusive_end(Utf8Offset::new(5)));
    }

    #[test]
    fn empty_span_is_a_valid_caret_position() {
        let span = SourceSpan::empty_at(Utf8Offset::new(3));
        assert!(span.is_empty());
        assert_eq!(span.len_bytes(), 0);
        assert!(!span.contains(Utf8Offset::new(3)));
        assert!(span.contains_inclusive_end(Utf8Offset::new(3)));
    }

    #[test]
    fn reversed_span_is_rejected_without_reordering() {
        assert_eq!(
            SourceSpan::try_new(Utf8Offset::new(9), Utf8Offset::new(4)),
            Err(DocumentError::ReversedRange {
                start: Utf8Offset::new(9),
                end: Utf8Offset::new(4),
            })
        );
    }
}
