use std::{fmt, ops::Range};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Utf8Offset(usize);

impl Utf8Offset {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Utf16Offset(usize);

impl Utf16Offset {
    pub const fn new(value: usize) -> Self {
        Self(value)
    }

    pub const fn get(self) -> usize {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Utf8Range {
    pub start: Utf8Offset,
    pub end: Utf8Offset,
}

impl Utf8Range {
    pub fn new(start: Utf8Offset, end: Utf8Offset) -> Result<Self, OffsetError> {
        if start > end {
            return Err(OffsetError::ReversedRange {
                start: start.get(),
                end: end.get(),
                encoding: Encoding::Utf8,
            });
        }
        Ok(Self { start, end })
    }

    pub fn is_empty(self) -> bool {
        self.start == self.end
    }

    pub fn as_std(self) -> Range<usize> {
        self.start.get()..self.end.get()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Utf16Range {
    pub start: Utf16Offset,
    pub end: Utf16Offset,
}

impl Utf16Range {
    pub fn new(start: Utf16Offset, end: Utf16Offset) -> Result<Self, OffsetError> {
        if start > end {
            return Err(OffsetError::ReversedRange {
                start: start.get(),
                end: end.get(),
                encoding: Encoding::Utf16,
            });
        }
        Ok(Self { start, end })
    }

    pub fn from_std(range: Range<usize>) -> Result<Self, OffsetError> {
        Self::new(Utf16Offset::new(range.start), Utf16Offset::new(range.end))
    }

    pub fn as_std(self) -> Range<usize> {
        self.start.get()..self.end.get()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16,
}

impl fmt::Display for Encoding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Utf8 => formatter.write_str("UTF-8"),
            Self::Utf16 => formatter.write_str("UTF-16"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OffsetError {
    OutOfBounds {
        offset: usize,
        length: usize,
        encoding: Encoding,
    },
    InvalidBoundary {
        offset: usize,
        encoding: Encoding,
    },
    ReversedRange {
        start: usize,
        end: usize,
        encoding: Encoding,
    },
}

impl fmt::Display for OffsetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfBounds {
                offset,
                length,
                encoding,
            } => write!(
                formatter,
                "{encoding} offset {offset} is outside document length {length}"
            ),
            Self::InvalidBoundary { offset, encoding } => {
                write!(
                    formatter,
                    "{encoding} offset {offset} is not a character boundary"
                )
            }
            Self::ReversedRange {
                start,
                end,
                encoding,
            } => write!(formatter, "{encoding} range is reversed: {start}..{end}"),
        }
    }
}

impl std::error::Error for OffsetError {}

pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

pub fn utf16_to_utf8(text: &str, offset: Utf16Offset) -> Result<Utf8Offset, OffsetError> {
    let requested = offset.get();
    let total = utf16_len(text);
    if requested > total {
        return Err(OffsetError::OutOfBounds {
            offset: requested,
            length: total,
            encoding: Encoding::Utf16,
        });
    }

    let mut utf16_cursor = 0;
    for (utf8_cursor, character) in text.char_indices() {
        if utf16_cursor == requested {
            return Ok(Utf8Offset::new(utf8_cursor));
        }
        let next = utf16_cursor + character.len_utf16();
        if requested < next {
            return Err(OffsetError::InvalidBoundary {
                offset: requested,
                encoding: Encoding::Utf16,
            });
        }
        utf16_cursor = next;
    }

    Ok(Utf8Offset::new(text.len()))
}

pub fn utf8_to_utf16(text: &str, offset: Utf8Offset) -> Result<Utf16Offset, OffsetError> {
    let requested = offset.get();
    if requested > text.len() {
        return Err(OffsetError::OutOfBounds {
            offset: requested,
            length: text.len(),
            encoding: Encoding::Utf8,
        });
    }
    if !text.is_char_boundary(requested) {
        return Err(OffsetError::InvalidBoundary {
            offset: requested,
            encoding: Encoding::Utf8,
        });
    }

    Ok(Utf16Offset::new(text[..requested].encode_utf16().count()))
}

pub fn utf16_range_to_utf8(text: &str, range: Utf16Range) -> Result<Utf8Range, OffsetError> {
    Utf8Range::new(
        utf16_to_utf8(text, range.start)?,
        utf16_to_utf8(text, range.end)?,
    )
}

pub fn utf8_range_to_utf16(text: &str, range: Utf8Range) -> Result<Utf16Range, OffsetError> {
    Utf16Range::new(
        utf8_to_utf16(text, range.start)?,
        utf8_to_utf16(text, range.end)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_valid_boundary_in_required_samples() {
        let samples = ["abc", "中文", "😀", "🇨🇳", "👨‍👩‍👧‍👦", "é", "e\u{301}"];

        for sample in samples {
            let mut utf16_boundary = 0;
            assert_eq!(
                utf16_to_utf8(sample, Utf16Offset::new(0)),
                Ok(Utf8Offset::new(0))
            );
            for (utf8_boundary, character) in sample.char_indices() {
                assert_eq!(
                    utf8_to_utf16(sample, Utf8Offset::new(utf8_boundary)),
                    Ok(Utf16Offset::new(utf16_boundary))
                );
                assert_eq!(
                    utf16_to_utf8(sample, Utf16Offset::new(utf16_boundary)),
                    Ok(Utf8Offset::new(utf8_boundary))
                );
                utf16_boundary += character.len_utf16();
            }
            assert_eq!(
                utf8_to_utf16(sample, Utf8Offset::new(sample.len())),
                Ok(Utf16Offset::new(utf16_boundary))
            );
            assert_eq!(
                utf16_to_utf8(sample, Utf16Offset::new(utf16_boundary)),
                Ok(Utf8Offset::new(sample.len()))
            );
        }
    }

    #[test]
    fn maps_chinese_and_surrogate_pair_ranges() {
        let text = "A😀中";
        let emoji = Utf16Range::new(Utf16Offset::new(1), Utf16Offset::new(3));
        let chinese = Utf16Range::new(Utf16Offset::new(3), Utf16Offset::new(4));

        assert_eq!(
            emoji.and_then(|range| utf16_range_to_utf8(text, range)),
            Utf8Range::new(Utf8Offset::new(1), Utf8Offset::new(5))
        );
        assert_eq!(
            chinese.and_then(|range| utf16_range_to_utf8(text, range)),
            Utf8Range::new(Utf8Offset::new(5), Utf8Offset::new(8))
        );
    }

    #[test]
    fn rejects_utf16_offsets_inside_surrogate_pairs() {
        assert_eq!(
            utf16_to_utf8("😀", Utf16Offset::new(1)),
            Err(OffsetError::InvalidBoundary {
                offset: 1,
                encoding: Encoding::Utf16,
            })
        );
    }

    #[test]
    fn rejects_non_boundary_and_out_of_bounds_utf8_offsets_without_panicking() {
        assert!(matches!(
            utf8_to_utf16("😀", Utf8Offset::new(1)),
            Err(OffsetError::InvalidBoundary { .. })
        ));
        assert!(matches!(
            utf8_to_utf16("😀", Utf8Offset::new(5)),
            Err(OffsetError::OutOfBounds { .. })
        ));
    }

    #[test]
    fn rejects_reversed_and_out_of_bounds_utf16_ranges() {
        assert!(matches!(
            Utf16Range::new(Utf16Offset::new(2), Utf16Offset::new(1)),
            Err(OffsetError::ReversedRange { .. })
        ));
        let range = Utf16Range::new(Utf16Offset::new(0), Utf16Offset::new(3));
        assert!(matches!(
            range.and_then(|range| utf16_range_to_utf8("😀", range)),
            Err(OffsetError::OutOfBounds { .. })
        ));
    }
}
