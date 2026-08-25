//! Read-only thematic-break policy.

use umark_document::SourceSpan;

use crate::input_rules::{BlockEditDecision, requires_split};

/// Exact supported thematic-break source spelling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThematicBreakMarker {
    /// Three hyphens.
    Hyphens,
    /// Three asterisks.
    Asterisks,
    /// Three underscores.
    Underscores,
}

impl ThematicBreakMarker {
    /// Parses only the deterministic first-version spellings.
    #[must_use]
    pub const fn from_source(source: &str) -> Option<Self> {
        match source.as_bytes() {
            b"---" => Some(Self::Hyphens),
            b"***" => Some(Self::Asterisks),
            b"___" => Some(Self::Underscores),
            _ => None,
        }
    }
}

/// Validates that a parser marker covers one supported exact spelling.
#[must_use]
pub fn thematic_break_marker(
    marker_span: SourceSpan,
    marker_source: &str,
) -> Option<ThematicBreakMarker> {
    (marker_span.len_bytes() == marker_source.len())
        .then(|| ThematicBreakMarker::from_source(marker_source))
        .flatten()
}

/// Routes Backspace, double-click, or direct mutation to Split.
///
/// A thematic break has no caret-bearing Rich representation, so converting
/// it back into paragraph source would be a structural guess.
#[must_use]
pub fn request_thematic_break_edit(
    marker_span: SourceSpan,
    marker_source: &str,
) -> BlockEditDecision {
    let reason = if thematic_break_marker(marker_span, marker_source).is_some() {
        "thematic breaks are read-only structured blocks"
    } else {
        "thematic-break marker evidence is not exact"
    };
    requires_split("thematic break edit", reason, Some(marker_span))
}
