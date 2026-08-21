//! Exact source marker spans retained separately from semantic nodes.

use std::error::Error;
use std::fmt;

use umark_document::{SourceSpan, Utf8Offset};
use umark_render_model::RenderNodeId;

/// Structural Markdown marker classification.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum MarkerKind {
    /// Opening ATX heading prefix, such as `##`.
    HeadingPrefix,
    /// Optional closing ATX heading sequence.
    HeadingClosingSequence,
    /// Setext heading underline.
    SetextUnderline,
    /// Opening emphasis delimiter.
    EmphasisOpen,
    /// Closing emphasis delimiter.
    EmphasisClose,
    /// Opening strong-emphasis delimiter.
    StrongOpen,
    /// Closing strong-emphasis delimiter.
    StrongClose,
    /// Opening strikethrough delimiter.
    StrikethroughOpen,
    /// Closing strikethrough delimiter.
    StrikethroughClose,
    /// Opening inline-code delimiter.
    InlineCodeOpen,
    /// Closing inline-code delimiter.
    InlineCodeClose,
    /// Opening link or image label bracket.
    LinkLabelOpen,
    /// Closing link or image label bracket.
    LinkLabelClose,
    /// Opening inline-link destination parenthesis.
    LinkDestinationOpen,
    /// Closing inline-link destination parenthesis.
    LinkDestinationClose,
    /// Image `!` marker.
    ImageBang,
    /// Ordered or bullet list marker.
    ListMarker,
    /// Task-list checkbox.
    TaskCheckbox,
    /// Block-quote `>` marker.
    BlockQuoteMarker,
    /// Opening code fence.
    CodeFenceOpen,
    /// Fenced-code info string.
    CodeFenceInfo,
    /// Closing code fence.
    CodeFenceClose,
    /// Complete thematic-break marker.
    ThematicBreak,
    /// GFM table delimiter row.
    TableDelimiterRow,
}

/// Exact source extent for one structural marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MarkerSpan {
    /// Semantic node that owns the marker.
    pub owner: RenderNodeId,
    /// Marker classification.
    pub kind: MarkerKind,
    /// Exact non-empty source extent.
    pub span: SourceSpan,
}

/// Fully owned source marker index.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MarkerMap {
    markers: Vec<MarkerSpan>,
}

impl MarkerMap {
    /// Creates an empty marker map.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            markers: Vec::new(),
        }
    }

    /// Returns the number of exact marker spans.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.markers.len()
    }

    /// Returns whether the map contains no markers.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.markers.is_empty()
    }

    /// Returns all markers ordered by source position, kind, and owner.
    #[must_use]
    pub fn all(&self) -> &[MarkerSpan] {
        &self.markers
    }

    /// Iterates markers owned by `owner` in source order.
    pub fn markers_for_owner(&self, owner: RenderNodeId) -> impl Iterator<Item = &MarkerSpan> {
        self.markers
            .iter()
            .filter(move |marker| marker.owner == owner)
    }

    /// Iterates marker spans containing `offset` under half-open semantics.
    pub fn markers_at(&self, offset: Utf8Offset) -> impl Iterator<Item = &MarkerSpan> {
        self.markers
            .iter()
            .filter(move |marker| marker.span.contains(offset))
    }

    /// Inserts one exact marker, rejecting empty and duplicate entries.
    pub(crate) fn push(&mut self, marker: MarkerSpan) -> Result<(), MarkerMapError> {
        if marker.span.is_empty() {
            return Err(MarkerMapError::EmptySpan {
                owner: marker.owner,
                kind: marker.kind,
            });
        }
        if self.markers.contains(&marker) {
            return Err(MarkerMapError::Duplicate { marker });
        }
        self.markers.push(marker);
        self.markers.sort_by_key(|entry| {
            (
                entry.span.start(),
                entry.span.end(),
                entry.kind,
                entry.owner,
            )
        });
        Ok(())
    }
}

/// Failure while constructing an exact marker map.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MarkerMapError {
    /// A structural marker cannot have an empty source extent.
    EmptySpan {
        /// Owning node.
        owner: RenderNodeId,
        /// Rejected marker classification.
        kind: MarkerKind,
    },
    /// The exact same marker was inserted twice.
    Duplicate {
        /// Duplicate marker entry.
        marker: MarkerSpan,
    },
}

impl fmt::Display for MarkerMapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySpan { owner, kind } => {
                write!(
                    formatter,
                    "marker {kind:?} for node {owner} has an empty span"
                )
            }
            Self::Duplicate { marker } => write!(
                formatter,
                "duplicate marker {:?} for node {} at {:?}",
                marker.kind, marker.owner, marker.span
            ),
        }
    }
}

impl Error for MarkerMapError {}

#[cfg(test)]
mod tests {
    use umark_document::{SourceSpan, Utf8Offset};
    use umark_render_model::RenderNodeId;

    use super::{MarkerKind, MarkerMap, MarkerMapError, MarkerSpan};

    fn node_id(value: u64) -> RenderNodeId {
        match RenderNodeId::try_new(value) {
            Ok(id) => id,
            Err(error) => panic!("test node ID must be valid: {error}"),
        }
    }

    fn span(start: usize, end: usize) -> SourceSpan {
        match SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
            Ok(span) => span,
            Err(error) => panic!("test span must be ordered: {error}"),
        }
    }

    #[test]
    fn markers_are_sorted_and_queryable() {
        let mut map = MarkerMap::new();
        assert_eq!(
            map.push(MarkerSpan {
                owner: node_id(1),
                kind: MarkerKind::EmphasisClose,
                span: span(4, 5),
            }),
            Ok(())
        );
        assert_eq!(
            map.push(MarkerSpan {
                owner: node_id(1),
                kind: MarkerKind::EmphasisOpen,
                span: span(0, 1),
            }),
            Ok(())
        );
        assert_eq!(map.all()[0].kind, MarkerKind::EmphasisOpen);
        assert_eq!(map.markers_for_owner(node_id(1)).count(), 2);
        assert_eq!(map.markers_at(Utf8Offset::new(4)).count(), 1);
    }

    #[test]
    fn empty_marker_is_rejected() {
        let mut map = MarkerMap::new();
        assert_eq!(
            map.push(MarkerSpan {
                owner: node_id(1),
                kind: MarkerKind::ImageBang,
                span: span(0, 0),
            }),
            Err(MarkerMapError::EmptySpan {
                owner: node_id(1),
                kind: MarkerKind::ImageBang,
            })
        );
    }
}
