//! Typed global coordinates for Rich Editor's virtual platform text.

use core::fmt;

macro_rules! define_visual_offset {
    ($(#[$metadata:meta])* $name:ident) => {
        $(#[$metadata])*
        #[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(usize);

        impl $name {
            /// Creates an offset in the explicitly named visual coordinate system.
            #[must_use]
            pub const fn new(value: usize) -> Self {
                Self(value)
            }

            /// Returns the underlying code-unit coordinate.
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

define_visual_offset!(
    /// A byte offset in the virtual UTF-8 text exposed by Rich Editor.
    VisualUtf8Offset
);

define_visual_offset!(
    /// A UTF-16 code-unit offset in the virtual text exposed to the platform.
    VisualUtf16Offset
);

/// An ordered half-open range in one explicitly typed visual coordinate system.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct VisualRange<T> {
    start: T,
    end: T,
}

impl<T> VisualRange<T>
where
    T: Copy + Ord,
{
    /// Creates an ordered half-open visual range.
    ///
    /// # Errors
    ///
    /// Returns [`VisualIndexError::ReversedRange`] rather than silently
    /// changing the caller's selection direction.
    pub fn try_new(start: T, end: T) -> Result<Self, VisualIndexError> {
        if start <= end {
            Ok(Self { start, end })
        } else {
            Err(VisualIndexError::ReversedRange)
        }
    }

    /// Creates a collapsed range at one visual position.
    #[must_use]
    pub const fn empty_at(offset: T) -> Self {
        Self {
            start: offset,
            end: offset,
        }
    }

    /// Returns the inclusive range start.
    #[must_use]
    pub const fn start(self) -> T {
        self.start
    }

    /// Returns the exclusive range end.
    #[must_use]
    pub const fn end(self) -> T {
        self.end
    }

    /// Returns whether the range contains no code units.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.start == self.end
    }
}

/// Prefix geometry for one projected block in the virtual document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VisualBlockPrefix {
    block_index: usize,
    utf8_start: VisualUtf8Offset,
    utf8_end: VisualUtf8Offset,
    utf16_start: VisualUtf16Offset,
    utf16_end: VisualUtf16Offset,
}

impl VisualBlockPrefix {
    /// Returns the block's stable index within its projection revision.
    #[must_use]
    pub const fn block_index(self) -> usize {
        self.block_index
    }

    /// Returns the block's global virtual UTF-8 start.
    #[must_use]
    pub const fn utf8_start(self) -> VisualUtf8Offset {
        self.utf8_start
    }

    /// Returns the block's global virtual UTF-8 exclusive end.
    #[must_use]
    pub const fn utf8_end(self) -> VisualUtf8Offset {
        self.utf8_end
    }

    /// Returns the block's global virtual UTF-16 start.
    #[must_use]
    pub const fn utf16_start(self) -> VisualUtf16Offset {
        self.utf16_start
    }

    /// Returns the block's global virtual UTF-16 exclusive end.
    #[must_use]
    pub const fn utf16_end(self) -> VisualUtf16Offset {
        self.utf16_end
    }

    /// Returns the block-local UTF-8 length.
    #[must_use]
    pub const fn len_utf8(self) -> usize {
        self.utf8_end.get() - self.utf8_start.get()
    }

    /// Returns the block-local UTF-16 length.
    #[must_use]
    pub const fn len_utf16(self) -> usize {
        self.utf16_end.get() - self.utf16_start.get()
    }
}

/// A prefix-only index over projected blocks.
///
/// The index stores two integers per block. It never concatenates or retains a
/// complete virtual document string.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VisualDocumentIndex {
    prefixes: Vec<VisualBlockPrefix>,
    len_utf8: VisualUtf8Offset,
    len_utf16: VisualUtf16Offset,
}

impl VisualDocumentIndex {
    /// Builds checked block prefixes from local UTF-8 and UTF-16 lengths.
    ///
    /// # Errors
    ///
    /// Returns [`VisualIndexError::LengthOverflow`] when a virtual coordinate
    /// cannot fit in `usize`.
    pub fn try_from_block_lengths(
        lengths: impl IntoIterator<Item = (VisualUtf8Offset, VisualUtf16Offset)>,
    ) -> Result<Self, VisualIndexError> {
        let mut prefixes = Vec::new();
        let mut utf8_cursor = 0usize;
        let mut utf16_cursor = 0usize;

        for (block_index, (utf8_length, utf16_length)) in lengths.into_iter().enumerate() {
            let utf8_end = utf8_cursor.checked_add(utf8_length.get()).ok_or(
                VisualIndexError::LengthOverflow {
                    coordinate: "UTF-8",
                },
            )?;
            let utf16_end = utf16_cursor.checked_add(utf16_length.get()).ok_or(
                VisualIndexError::LengthOverflow {
                    coordinate: "UTF-16",
                },
            )?;
            prefixes.push(VisualBlockPrefix {
                block_index,
                utf8_start: VisualUtf8Offset::new(utf8_cursor),
                utf8_end: VisualUtf8Offset::new(utf8_end),
                utf16_start: VisualUtf16Offset::new(utf16_cursor),
                utf16_end: VisualUtf16Offset::new(utf16_end),
            });
            utf8_cursor = utf8_end;
            utf16_cursor = utf16_end;
        }

        Ok(Self {
            prefixes,
            len_utf8: VisualUtf8Offset::new(utf8_cursor),
            len_utf16: VisualUtf16Offset::new(utf16_cursor),
        })
    }

    /// Returns all per-block prefixes without any projected text.
    #[must_use]
    pub fn prefixes(&self) -> &[VisualBlockPrefix] {
        &self.prefixes
    }

    /// Returns one checked block prefix.
    #[must_use]
    pub fn block(&self, block_index: usize) -> Option<VisualBlockPrefix> {
        self.prefixes.get(block_index).copied()
    }

    /// Returns the complete virtual UTF-8 length.
    #[must_use]
    pub const fn len_utf8(&self) -> VisualUtf8Offset {
        self.len_utf8
    }

    /// Returns the complete virtual UTF-16 length exposed to GPUI.
    #[must_use]
    pub const fn len_utf16(&self) -> VisualUtf16Offset {
        self.len_utf16
    }

    /// Finds a block containing a virtual UTF-16 position.
    ///
    /// At a shared block boundary this returns the block on the left. Callers
    /// that own insertion affinity can explicitly select the right block.
    #[must_use]
    pub fn block_at_utf16(&self, offset: VisualUtf16Offset) -> Option<VisualBlockPrefix> {
        if offset > self.len_utf16 {
            return None;
        }
        let position = self
            .prefixes
            .partition_point(|prefix| prefix.utf16_end < offset);
        self.prefixes
            .get(position)
            .copied()
            .or_else(|| self.prefixes.last().copied())
    }

    /// Finds a block containing a virtual UTF-8 position in logarithmic time.
    ///
    /// At a shared block boundary this returns the block on the left. Callers
    /// that own insertion affinity can explicitly select the right block.
    #[must_use]
    pub fn block_at_utf8(&self, offset: VisualUtf8Offset) -> Option<VisualBlockPrefix> {
        if offset > self.len_utf8 {
            return None;
        }
        let position = self
            .prefixes
            .partition_point(|prefix| prefix.utf8_end < offset);
        self.prefixes
            .get(position)
            .copied()
            .or_else(|| self.prefixes.last().copied())
    }

    /// Validates a global virtual UTF-16 position including one-past-the-end.
    pub fn validate_utf16(&self, offset: VisualUtf16Offset) -> Result<(), VisualIndexError> {
        if offset <= self.len_utf16 {
            Ok(())
        } else {
            Err(VisualIndexError::OffsetOutOfBounds {
                coordinate: "UTF-16",
                requested: offset.get(),
                length: self.len_utf16.get(),
            })
        }
    }

    /// Validates a global virtual UTF-8 position including one-past-the-end.
    pub fn validate_utf8(&self, offset: VisualUtf8Offset) -> Result<(), VisualIndexError> {
        if offset <= self.len_utf8 {
            Ok(())
        } else {
            Err(VisualIndexError::OffsetOutOfBounds {
                coordinate: "UTF-8",
                requested: offset.get(),
                length: self.len_utf8.get(),
            })
        }
    }
}

/// Failure while creating or querying virtual block prefixes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VisualIndexError {
    /// A caller supplied an end before its start.
    ReversedRange,
    /// Checked prefix accumulation overflowed.
    LengthOverflow {
        /// Coordinate system that overflowed.
        coordinate: &'static str,
    },
    /// A position lies beyond the virtual document end.
    OffsetOutOfBounds {
        /// Coordinate system used by the request.
        coordinate: &'static str,
        /// Requested code-unit offset.
        requested: usize,
        /// Legal one-past-the-end offset.
        length: usize,
    },
}

impl fmt::Display for VisualIndexError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReversedRange => formatter.write_str("visual range is reversed"),
            Self::LengthOverflow { coordinate } => {
                write!(formatter, "virtual {coordinate} length overflowed")
            }
            Self::OffsetOutOfBounds {
                coordinate,
                requested,
                length,
            } => write!(
                formatter,
                "virtual {coordinate} offset {requested} is out of bounds for length {length}"
            ),
        }
    }
}

impl std::error::Error for VisualIndexError {}
