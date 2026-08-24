use core::fmt;

/// Identifies the coordinate system associated with an offset error.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum OffsetEncoding {
    /// UTF-8 code units (bytes).
    Utf8,
    /// UTF-16 code units.
    Utf16,
    /// Unicode scalar values.
    Char,
    /// Logical lines under Umark's configured line-ending policy.
    Line,
}

impl fmt::Display for OffsetEncoding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Utf8 => "UTF-8 byte",
            Self::Utf16 => "UTF-16 code-unit",
            Self::Char => "character",
            Self::Line => "line",
        })
    }
}

/// An error produced while validating document positions or ranges.
///
/// Every position-related variant carries both the requested coordinate and
/// the relevant document length. The error never contains a Ropey type, so
/// callers remain independent of the private storage backend.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DocumentError {
    /// An offset lies beyond the inclusive document-end position.
    #[error("{encoding} offset {requested} is out of bounds for length {length}")]
    OffsetOutOfBounds {
        /// The coordinate system used by `requested` and `length`.
        encoding: OffsetEncoding,
        /// The requested coordinate.
        requested: usize,
        /// The legal one-past-the-end coordinate.
        length: usize,
    },

    /// A UTF-8 byte offset lies inside a multi-byte encoded scalar value.
    #[error(
        "UTF-8 byte offset {requested} is not a character boundary (document byte length: {valid_length})"
    )]
    InvalidUtf8Boundary {
        /// The requested UTF-8 byte offset.
        requested: usize,
        /// The document's legal one-past-the-end UTF-8 offset.
        valid_length: usize,
    },

    /// A UTF-16 offset lies inside a surrogate pair.
    #[error(
        "UTF-16 code-unit offset {requested} is not a character boundary (document UTF-16 length: {valid_length})"
    )]
    InvalidUtf16Boundary {
        /// The requested UTF-16 code-unit offset.
        requested: usize,
        /// The document's legal one-past-the-end UTF-16 offset.
        valid_length: usize,
    },

    /// A character offset lies beyond the inclusive document-end position.
    #[error("character offset {requested} is invalid for character length {char_len}")]
    InvalidCharOffset {
        /// The requested Unicode scalar-value offset.
        requested: usize,
        /// The document's legal one-past-the-end character offset.
        char_len: usize,
    },

    /// A line index does not identify a real line in the document.
    #[error("line index {requested} is invalid for line count {line_count}")]
    InvalidLineIndex {
        /// The requested line index.
        requested: usize,
        /// The number of real lines in the document.
        line_count: usize,
    },

    /// A range's start is greater than its end.
    #[error("reversed UTF-8 range: start {start} is after end {end}")]
    ReversedRange {
        /// The requested range start.
        start: Utf8Offset,
        /// The requested range end.
        end: Utf8Offset,
    },

    /// The document revision cannot be advanced without overflowing.
    #[error("document revision {current} is exhausted")]
    RevisionExhausted {
        /// The current revision, which cannot be incremented.
        current: u64,
    },

    /// An atomic lifecycle operation was requested while input-method marked
    /// text was still transient.
    #[error("{operation} is unavailable while input-method composition is active")]
    CompositionInProgress {
        /// The blocked operation.
        operation: &'static str,
    },

    /// The private text backend violated an invariant expected by Umark.
    #[error("document backend invariant failed during {operation}")]
    BackendInvariant {
        /// The operation whose checked backend result was inconsistent.
        operation: &'static str,
    },
}

macro_rules! define_offset {
    ($(#[$metadata:meta])* $name:ident) => {
        $(#[$metadata])*
        #[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(usize);

        impl $name {
            /// Creates an offset from its explicitly selected coordinate.
            #[must_use]
            pub const fn new(value: usize) -> Self {
                Self(value)
            }

            /// Returns the underlying coordinate value.
            #[must_use]
            pub const fn get(self) -> usize {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(formatter)
            }
        }
    };
}

define_offset!(
    /// A byte offset in the document's UTF-8 text.
    ///
    /// Construction does not validate a boundary against a particular
    /// document. APIs that consume the offset perform that validation.
    Utf8Offset
);

define_offset!(
    /// A UTF-16 code-unit offset used at platform text-input boundaries.
    ///
    /// This is not a Unicode scalar-value index: supplementary characters
    /// occupy two UTF-16 code units.
    Utf16Offset
);

define_offset!(
    /// An offset counted in Unicode scalar values.
    ///
    /// This is intentionally distinct from both grapheme-cluster and byte
    /// coordinates.
    CharOffset
);

define_offset!(
    /// A zero-based logical line index.
    ///
    /// Unlike the other offset types, `LineIndex::new(document.len_lines())`
    /// is not a readable line; line APIs reject it as out of range.
    LineIndex
);

#[cfg(test)]
mod tests {
    use super::{CharOffset, LineIndex, OffsetEncoding, Utf8Offset, Utf16Offset};

    #[test]
    fn offset_types_preserve_explicit_coordinates() {
        assert_eq!(Utf8Offset::new(7).get(), 7);
        assert_eq!(Utf16Offset::new(8).get(), 8);
        assert_eq!(CharOffset::new(9).get(), 9);
        assert_eq!(LineIndex::new(10).get(), 10);
    }

    #[test]
    fn offset_types_order_only_within_their_coordinate_system() {
        assert!(Utf8Offset::new(3) < Utf8Offset::new(4));
        assert!(Utf16Offset::new(3) < Utf16Offset::new(4));
        assert!(CharOffset::new(3) < CharOffset::new(4));
        assert!(LineIndex::new(3) < LineIndex::new(4));
    }

    #[test]
    fn offset_encoding_names_are_unambiguous() {
        assert_eq!(OffsetEncoding::Utf8.to_string(), "UTF-8 byte");
        assert_eq!(OffsetEncoding::Utf16.to_string(), "UTF-16 code-unit");
        assert_eq!(OffsetEncoding::Char.to_string(), "character");
        assert_eq!(OffsetEncoding::Line.to_string(), "line");
    }
}
