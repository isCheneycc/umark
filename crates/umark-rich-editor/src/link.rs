//! Exact simple-inline-link geometry for Rich Editor link commands.

use umark_document::{DocumentError, DocumentSnapshot, Selection, SourceSpan, Utf8Offset};
use umark_markdown::{MarkerKind, MarkerSpan, ParsedDocument, ParsedInline, ParsedInlineKind};
use umark_render_model::RenderNodeId;

/// Exact, source-backed descriptor used by the Link editing UI.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LinkEditDescriptor {
    /// Snapshot-local semantic link identity.
    pub node_id: RenderNodeId,
    /// Complete `[label](destination)` source extent.
    pub source_span: SourceSpan,
    /// Marker-free label source extent.
    pub label_span: SourceSpan,
    /// Marker-free destination source extent.
    pub destination_span: SourceSpan,
    /// Destination copied only from its bounded source extent.
    pub destination: String,
}

/// Why an existing parsed link cannot be edited losslessly in Rich mode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LinkDescriptorError {
    /// Snapshot and parsed result describe different committed revisions.
    RevisionMismatch,
    /// A source offset was not an exact document boundary.
    InvalidSelection(DocumentError),
    /// A reference link, autolink, or degraded node has no complete inline
    /// marker quartet.
    MissingMarkers,
    /// More than one marker of a required kind was recorded for the link.
    AmbiguousMarkers,
    /// Marker order or destination syntax is outside the conservative simple
    /// inline-link subset.
    RequiresSplit,
}

/// Describes the deepest parsed link containing `selection`.
///
/// `Ok(None)` means the selection is not inside a link. Reference links,
/// autolinks, nested-parenthesis destinations, titles, and ambiguous marker
/// maps return a typed failure rather than guessed geometry.
pub fn describe_link(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    selection: Selection,
) -> Result<Option<LinkEditDescriptor>, LinkDescriptorError> {
    if snapshot.revision() != parsed.revision {
        return Err(LinkDescriptorError::RevisionMismatch);
    }
    snapshot
        .utf8_to_char(selection.anchor.offset)
        .map_err(LinkDescriptorError::InvalidSelection)?;
    snapshot
        .utf8_to_char(selection.head.offset)
        .map_err(LinkDescriptorError::InvalidSelection)?;
    let requested = selection.ordered_span();
    let mut matches = parsed
        .block_tree
        .blocks
        .iter()
        .flat_map(|block| block.inlines.iter())
        .flat_map(ParsedInline::iter_depth_first)
        .filter(|inline| {
            inline.kind == ParsedInlineKind::Link && contains_span_inclusive(inline.span, requested)
        })
        .collect::<Vec<_>>();
    matches.sort_by_key(|inline| inline.span.len_bytes());
    let Some(link) = matches.first().copied() else {
        return Ok(None);
    };
    if matches
        .get(1)
        .is_some_and(|other| other.span.len_bytes() == link.span.len_bytes())
    {
        return Err(LinkDescriptorError::AmbiguousMarkers);
    }
    describe_exact_link(snapshot, parsed, link).map(Some)
}

fn describe_exact_link(
    snapshot: &DocumentSnapshot,
    parsed: &ParsedDocument,
    link: &ParsedInline,
) -> Result<LinkEditDescriptor, LinkDescriptorError> {
    let label_open = exact_marker(parsed, link.id, MarkerKind::LinkLabelOpen)?;
    let label_close = exact_marker(parsed, link.id, MarkerKind::LinkLabelClose)?;
    let destination_open = exact_marker(parsed, link.id, MarkerKind::LinkDestinationOpen)?;
    let destination_close = exact_marker(parsed, link.id, MarkerKind::LinkDestinationClose)?;
    if label_open.span.start() != link.span.start()
        || label_open.span.end() > label_close.span.start()
        || label_close.span.end() != destination_open.span.start()
        || destination_open.span.end() > destination_close.span.start()
        || destination_close.span.end() != link.span.end()
    {
        return Err(LinkDescriptorError::RequiresSplit);
    }
    let label_span = SourceSpan::try_new(label_open.span.end(), label_close.span.start())
        .map_err(LinkDescriptorError::InvalidSelection)?;
    let destination_span =
        SourceSpan::try_new(destination_open.span.end(), destination_close.span.start())
            .map_err(LinkDescriptorError::InvalidSelection)?;
    let destination = snapshot
        .slice_to_string(destination_span)
        .map_err(LinkDescriptorError::InvalidSelection)?;
    if !is_simple_destination(&destination) {
        return Err(LinkDescriptorError::RequiresSplit);
    }
    Ok(LinkEditDescriptor {
        node_id: link.id,
        source_span: link.span,
        label_span,
        destination_span,
        destination,
    })
}

fn exact_marker(
    parsed: &ParsedDocument,
    owner: RenderNodeId,
    kind: MarkerKind,
) -> Result<MarkerSpan, LinkDescriptorError> {
    let mut matches = parsed
        .marker_map
        .markers_for_owner(owner)
        .filter(|marker| marker.kind == kind);
    let first = matches.next().copied();
    if matches.next().is_some() {
        Err(LinkDescriptorError::AmbiguousMarkers)
    } else {
        first.ok_or(LinkDescriptorError::MissingMarkers)
    }
}

pub(crate) fn is_simple_destination(destination: &str) -> bool {
    !destination.chars().any(|character| {
        character.is_control()
            || character.is_whitespace()
            || matches!(character, '(' | ')' | '<' | '>')
    }) && !has_odd_trailing_backslashes(destination)
}

fn has_odd_trailing_backslashes(text: &str) -> bool {
    text.bytes().rev().take_while(|byte| *byte == b'\\').count() % 2 == 1
}

pub(crate) fn label_is_safe(snapshot: &DocumentSnapshot, span: SourceSpan) -> bool {
    if snapshot.utf8_to_char(span.start()).is_err() || snapshot.utf8_to_char(span.end()).is_err() {
        return false;
    }
    let mut cursor = span.start().get();
    let mut escaped = false;
    while cursor < span.end().get() {
        let Ok((chunk, chunk_start)) = snapshot.chunk_at_utf8(Utf8Offset::new(cursor)) else {
            return false;
        };
        let Some(local_start) = cursor.checked_sub(chunk_start.get()) else {
            return false;
        };
        let Some(available_end) = chunk_start.get().checked_add(chunk.len()) else {
            return false;
        };
        let source_end = available_end.min(span.end().get());
        let Some(local_end) = source_end.checked_sub(chunk_start.get()) else {
            return false;
        };
        let Some(fragment) = chunk.get(local_start..local_end) else {
            return false;
        };
        if fragment.is_empty() {
            return false;
        }
        for character in fragment.chars() {
            if escaped {
                escaped = false;
                continue;
            }
            if character == '\\' {
                escaped = true;
            } else if matches!(character, '[' | ']') {
                return false;
            }
        }
        cursor = source_end;
    }
    !escaped
}

const fn contains_span_inclusive(container: SourceSpan, requested: SourceSpan) -> bool {
    container.start().get() <= requested.start().get()
        && requested.end().get() <= container.end().get()
}
