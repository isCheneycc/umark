//! Fail-closed Rich Editor input-method state rules.
//!
//! This module classifies platform callbacks only. Document mutation remains
//! in [`crate::input`] so no second composition state can diverge from
//! [`umark_document::DocumentBuffer`].

use std::ops::Range;

/// Exact action selected for a marked-text callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkedTextAction {
    /// Begin one document-owned composition.
    Begin,
    /// Update the existing document-owned composition.
    Update,
    /// Explicit empty marked text cancels the active composition.
    Cancel,
    /// Empty marked text without an active composition changes nothing.
    Ignore,
}

/// Applies the verified macOS callback matrix without key/timer heuristics.
#[must_use]
pub const fn classify_marked_text(active: bool, text_is_empty: bool) -> MarkedTextAction {
    match (active, text_is_empty) {
        (false, false) => MarkedTextAction::Begin,
        (true, false) => MarkedTextAction::Update,
        (true, true) => MarkedTextAction::Cancel,
        (false, true) => MarkedTextAction::Ignore,
    }
}

/// Error in a selection expressed relative to newly supplied marked text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelativeSelectionError {
    /// Range order was reversed.
    Reversed {
        /// Requested start code unit.
        start: usize,
        /// Requested end code unit.
        end: usize,
    },
    /// One edge is outside the replacement.
    OutOfBounds {
        /// Requested code-unit offset.
        requested: usize,
        /// Replacement UTF-16 length.
        length: usize,
    },
    /// One edge lies inside a surrogate pair.
    InvalidSurrogateBoundary {
        /// Requested code-unit offset.
        requested: usize,
    },
}

impl core::fmt::Display for RelativeSelectionError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Reversed { start, end } => {
                write!(
                    formatter,
                    "reversed relative UTF-16 selection {start}..{end}"
                )
            }
            Self::OutOfBounds { requested, length } => write!(
                formatter,
                "relative UTF-16 offset {requested} exceeds replacement length {length}"
            ),
            Self::InvalidSurrogateBoundary { requested } => write!(
                formatter,
                "relative UTF-16 offset {requested} lies inside a surrogate pair"
            ),
        }
    }
}

impl std::error::Error for RelativeSelectionError {}

/// Converts an exact UTF-16 range within `replacement` to local UTF-8 bytes.
///
/// Unlike clamping adapters, this rejects offsets inside surrogate pairs and
/// positions beyond the supplied marked text.
pub fn relative_utf16_to_utf8(
    replacement: &str,
    range: Range<usize>,
) -> Result<Range<usize>, RelativeSelectionError> {
    if range.start > range.end {
        return Err(RelativeSelectionError::Reversed {
            start: range.start,
            end: range.end,
        });
    }
    let total = replacement.encode_utf16().count();
    let start = exact_utf16_edge(replacement, range.start, total)?;
    let end = exact_utf16_edge(replacement, range.end, total)?;
    Ok(start..end)
}

fn exact_utf16_edge(
    text: &str,
    requested: usize,
    total: usize,
) -> Result<usize, RelativeSelectionError> {
    if requested > total {
        return Err(RelativeSelectionError::OutOfBounds {
            requested,
            length: total,
        });
    }
    let mut units = 0usize;
    for (byte, character) in text.char_indices() {
        if units == requested {
            return Ok(byte);
        }
        let next = units + character.len_utf16();
        if requested < next {
            return Err(RelativeSelectionError::InvalidSurrogateBoundary { requested });
        }
        units = next;
    }
    if units == requested {
        Ok(text.len())
    } else {
        Err(RelativeSelectionError::OutOfBounds {
            requested,
            length: total,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_matrix_is_explicit() {
        assert_eq!(classify_marked_text(false, false), MarkedTextAction::Begin);
        assert_eq!(classify_marked_text(true, false), MarkedTextAction::Update);
        assert_eq!(classify_marked_text(true, true), MarkedTextAction::Cancel);
        assert_eq!(classify_marked_text(false, true), MarkedTextAction::Ignore);
    }

    #[test]
    fn relative_selection_rejects_surrogate_interior() {
        assert_eq!(
            relative_utf16_to_utf8("😀文", 1..2),
            Err(RelativeSelectionError::InvalidSurrogateBoundary { requested: 1 })
        );
        assert_eq!(relative_utf16_to_utf8("😀文", 2..3), Ok(4..7));
    }
}
