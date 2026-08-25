//! Plain visual clipboard staging for the source-driven Rich Editor.
//!
//! Copy exports projected text, not hidden Markdown markers. Cut is split into
//! an immutable staging phase and a later transaction; callers must complete
//! the single clipboard write before applying deletion.

use umark_document::{
    CharOffset, DocumentBuffer, Selection, SourceSpan, TransactionError, Utf8Offset,
};

use crate::projection::{ProjectionError, RichBlockKind, RichProjection};
use crate::projection_map::{VisualSegment, VisualSegmentKind, VisualSource};

/// A fallible clipboard writer used to prove cut atomicity in tests.
pub trait ClipboardWrite {
    /// Writes one plain-text payload exactly once.
    fn write_plain_text(&self, text: String) -> Result<(), String>;
}

/// A plain-text clipboard reader.
pub trait ClipboardRead {
    /// Reads a platform plain-text payload.
    fn read_plain_text(&self) -> Option<String>;
}

/// GPUI clipboard adapter.
pub struct GpuiClipboard<'a> {
    app: &'a gpui::App,
}

impl<'a> GpuiClipboard<'a> {
    /// Binds the adapter to the current application context.
    #[must_use]
    pub const fn new(app: &'a gpui::App) -> Self {
        Self { app }
    }
}

impl ClipboardWrite for GpuiClipboard<'_> {
    fn write_plain_text(&self, text: String) -> Result<(), String> {
        self.app
            .write_to_clipboard(gpui::ClipboardItem::new_string(text));
        Ok(())
    }
}

impl ClipboardRead for GpuiClipboard<'_> {
    fn read_plain_text(&self) -> Option<String> {
        self.app.read_from_clipboard().and_then(|item| item.text())
    }
}

/// Clipboard preparation failure.
#[derive(Debug)]
pub enum RichClipboardError {
    /// Projection mapping was stale or not exact.
    Projection(ProjectionError),
    /// Marked text owns mutation/selection until explicitly resolved.
    CompositionActive,
    /// Cut crossed hidden, atomic, or read-only source geometry.
    CutNotIdentityEditable {
        /// Requested canonical source span.
        span: SourceSpan,
        /// Already staged visible text for the required copy-only fallback.
        copy: StagedCopy,
    },
    /// The platform clipboard write failed before any source mutation.
    WriteFailed(String),
    /// Unified transaction validation failed after staging.
    Transaction(TransactionError),
}

impl core::fmt::Display for RichClipboardError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Projection(error) => error.fmt(formatter),
            Self::CompositionActive => {
                formatter.write_str("clipboard operation unavailable during composition")
            }
            Self::CutNotIdentityEditable { span, .. } => {
                write!(
                    formatter,
                    "cut range {span:?} is not wholly identity-editable"
                )
            }
            Self::WriteFailed(error) => write!(formatter, "clipboard write failed: {error}"),
            Self::Transaction(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for RichClipboardError {}

impl From<ProjectionError> for RichClipboardError {
    fn from(error: ProjectionError) -> Self {
        Self::Projection(error)
    }
}

impl From<TransactionError> for RichClipboardError {
    fn from(error: TransactionError) -> Self {
        Self::Transaction(error)
    }
}

impl RichClipboardError {
    /// Returns marker-free text that must still be copied when structural
    /// deletion is rejected.
    #[must_use]
    pub const fn copy_only_fallback(&self) -> Option<&StagedCopy> {
        match self {
            Self::CutNotIdentityEditable { copy, .. } => Some(copy),
            _ => None,
        }
    }
}

/// Prepared visual text for a clipboard write.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagedCopy {
    text: String,
}

impl StagedCopy {
    /// Plain visual text without hidden Markdown markers.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Consumes the staged payload for exactly one platform write.
    #[must_use]
    pub fn into_text(self) -> String {
        self.text
    }
}

/// Prepared cut retaining only affected text and source geometry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagedCut {
    copy: StagedCopy,
    source_span: SourceSpan,
}

impl StagedCut {
    /// Visual plain text to write before deletion.
    #[must_use]
    pub fn text(&self) -> &str {
        self.copy.text()
    }

    /// Exact source span eligible for deletion after the write succeeds.
    #[must_use]
    pub const fn source_span(&self) -> SourceSpan {
        self.source_span
    }
}

/// Stages visual plain text for Copy without touching the platform clipboard.
pub fn stage_copy(
    document: &DocumentBuffer,
    projection: &RichProjection,
    selection: Selection,
) -> Result<Option<StagedCopy>, RichClipboardError> {
    if document.composition().is_some() {
        return Err(RichClipboardError::CompositionActive);
    }
    if selection.is_collapsed() {
        return Ok(None);
    }
    let visual = projection.source_selection_to_visual_utf16(document, selection)?;
    let text = projection.text_for_visual_utf16_range(document, visual)?;
    Ok(Some(StagedCopy { text }))
}

/// Stages a Cut and proves its complete source range is identity-editable.
///
/// This function performs no clipboard write and no mutation.
pub fn stage_cut(
    document: &DocumentBuffer,
    projection: &RichProjection,
    selection: Selection,
) -> Result<Option<StagedCut>, RichClipboardError> {
    let Some(copy) = stage_copy(document, projection, selection)? else {
        return Ok(None);
    };
    let source_span = selection.ordered_span();
    if !deletion_is_structure_safe(document, projection, source_span) {
        return Err(RichClipboardError::CutNotIdentityEditable {
            span: source_span,
            copy,
        });
    }
    Ok(Some(StagedCut { copy, source_span }))
}

/// Proves a deletion preserves every inline delimiter boundary in its block.
///
/// The range must be one exact editable-identity segment. Marker-adjacent
/// edges preserve their whitespace/punctuation class, and all other identity
/// source in the owning block must be free of literal Markdown delimiter
/// bytes. Parser-proven markers are separate hidden segments and therefore do
/// not trigger this conservative whole-block gate. This prevents a deletion
/// from pairing previously literal remote delimiters.
#[must_use]
pub(crate) fn deletion_is_structure_safe(
    document: &DocumentBuffer,
    projection: &RichProjection,
    source_span: SourceSpan,
) -> bool {
    !source_span.is_empty() && replacement_is_structure_safe(document, projection, source_span, "")
}

/// Proves one ordinary identity replacement cannot change inline-delimiter
/// flanking before the next accepted parse.
///
/// This is the single pre-mutation guard shared by typing, paste, IME, Delete,
/// and Cut. Structural commands bypass it only through an exact parser-proven
/// source span.
#[must_use]
pub(crate) fn replacement_is_structure_safe(
    document: &DocumentBuffer,
    projection: &RichProjection,
    source_span: SourceSpan,
    replacement: &str,
) -> bool {
    replacement_is_structure_safe_inner(document, projection, source_span, replacement, true)
}

pub(crate) fn replacement_is_locally_structure_safe(
    document: &DocumentBuffer,
    projection: &RichProjection,
    source_span: SourceSpan,
    replacement: &str,
) -> bool {
    replacement_is_structure_safe_inner(document, projection, source_span, replacement, false)
}

fn replacement_is_structure_safe_inner(
    document: &DocumentBuffer,
    projection: &RichProjection,
    source_span: SourceSpan,
    replacement: &str,
    require_stable_block_context: bool,
) -> bool {
    if source_span.is_empty() {
        let mut insertion_surfaces = projection.blocks().iter().filter_map(|block| {
            if !block.permits_identity_editing()
                || crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
                    .is_some()
            {
                return None;
            }
            block
                .visual_map
                .segments()
                .iter()
                .enumerate()
                .find_map(|(index, segment)| {
                    matches!(
                        segment.source(),
                        VisualSource::Anchor(anchor)
                            if segment.kind() == VisualSegmentKind::EditableIdentity
                                && anchor.offset == source_span.start()
                    )
                    .then_some((block, index))
                })
        });
        if let Some((block, index)) = insertion_surfaces.next() {
            if insertion_surfaces.next().is_some() {
                return false;
            }
            let segments = block.visual_map.segments();
            let inline_before = index
                .checked_sub(1)
                .and_then(|previous| segments.get(previous))
                .is_some_and(|segment| is_inline_marker(block, segment));
            let inline_after = segments
                .get(index.saturating_add(1))
                .is_some_and(|segment| is_inline_marker(block, segment));
            return !inline_before && !inline_after;
        }
    }
    let mut candidates = projection.blocks().iter().filter_map(|block| {
        if !block.permits_identity_editing()
            || crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
                .is_some()
        {
            return None;
        }
        block
            .visual_map
            .segments()
            .iter()
            .enumerate()
            .find_map(|(index, segment)| {
                let VisualSource::Span(identity_span) = segment.source() else {
                    return None;
                };
                (segment.kind() == VisualSegmentKind::EditableIdentity
                    && identity_span.contains_inclusive_end(source_span.start())
                    && identity_span.contains_inclusive_end(source_span.end()))
                .then_some((block, index, identity_span))
            })
    });
    let Some((block, index, identity_span)) = candidates.next() else {
        return require_stable_block_context
            && replacement.is_empty()
            && adjacent_plain_block_deletion_is_structure_safe(document, projection, source_span);
    };
    if candidates.next().is_some() {
        return false;
    }
    let segments = block.visual_map.segments();
    let inline_before = index
        .checked_sub(1)
        .and_then(|previous| segments.get(previous))
        .is_some_and(|segment| is_inline_marker(block, segment));
    let inline_after = segments
        .get(index.saturating_add(1))
        .is_some_and(|segment| is_inline_marker(block, segment));
    if inline_before
        && source_span.start() == identity_span.start()
        && !boundary_is_preserved(
            char_at(document, identity_span.start()),
            replacement.chars().next().or_else(|| {
                (source_span.end() < identity_span.end())
                    .then(|| char_at(document, source_span.end()))
                    .flatten()
            }),
        )
    {
        return false;
    }
    if inline_after
        && source_span.end() == identity_span.end()
        && !boundary_is_preserved(
            char_before(document, identity_span.end()),
            replacement.chars().next_back().or_else(|| {
                (source_span.start() > identity_span.start())
                    .then(|| char_before(document, source_span.start()))
                    .flatten()
            }),
        )
    {
        return false;
    }
    if require_stable_block_context
        && !source_span.is_empty()
        && source_span.start() == block.source_span.start()
        && replacement_exposes_line_indentation(document, source_span, replacement)
    {
        return false;
    }
    source_span.is_empty()
        || !require_stable_block_context
        || block_identity_context_is_stable(document, block, source_span)
}

/// Proves one exact deletion can join two adjacent plain top-level text blocks.
///
/// This deliberately supports only Paragraph/Heading blocks whose complete
/// content extents are editable identity. The sole structural bytes removed
/// between them are physical line endings and, for a second heading, its
/// complete parser-proven ATX prefix. Lists, quotes, raw/table/atomic content,
/// inline markers, and non-adjacent selections all fail closed.
#[must_use]
pub(crate) fn adjacent_plain_block_deletion_is_structure_safe(
    document: &DocumentBuffer,
    projection: &RichProjection,
    source_span: SourceSpan,
) -> bool {
    if source_span.is_empty() {
        return false;
    }
    let blocks = projection.blocks();
    let Some(start_index) = blocks.iter().position(|block| {
        source_span.start() < block.source_span.end()
            && editable_identity_contains(block, source_span.start())
    }) else {
        return false;
    };
    let Some(end_index) = blocks.iter().position(|block| {
        block.source_span.start() < source_span.end()
            && editable_identity_contains(block, source_span.end())
    }) else {
        return false;
    };
    if start_index.checked_add(1) != Some(end_index) {
        return false;
    }
    let Some(first) = blocks.get(start_index) else {
        return false;
    };
    let Some(second) = blocks.get(end_index) else {
        return false;
    };
    if !plain_top_level_text_block(first) || !plain_top_level_text_block(second) {
        return false;
    }
    let Some(first_content) = exact_plain_content_extent(first) else {
        return false;
    };
    let Some(second_content) = exact_plain_content_extent(second) else {
        return false;
    };
    if !first_content.contains_inclusive_end(source_span.start())
        || !second_content.contains_inclusive_end(source_span.end())
        || source_span.start() >= first_content.end()
        || source_span.end() <= second_content.start()
    {
        return false;
    }
    if crate::selection::first_invalid_grapheme_edge(
        &match document.slice_to_string(first.source_span) {
            Ok(source) => source,
            Err(_) => return false,
        },
        first.source_span,
        SourceSpan::empty_at(source_span.start()),
    )
    .is_some()
        || crate::selection::first_invalid_grapheme_edge(
            &match document.slice_to_string(second.source_span) {
                Ok(source) => source,
                Err(_) => return false,
            },
            second.source_span,
            SourceSpan::empty_at(source_span.end()),
        )
        .is_some()
    {
        return false;
    }
    let Ok(boundary_gap) = SourceSpan::try_new(first.source_span.end(), second.source_span.start())
    else {
        return false;
    };
    if boundary_gap.is_empty() || !source_span_bytes_are_line_endings(document, boundary_gap) {
        return false;
    }
    let Ok(first_retained) = SourceSpan::try_new(first_content.start(), source_span.start()) else {
        return false;
    };
    let Ok(second_retained) = SourceSpan::try_new(source_span.end(), second_content.end()) else {
        return false;
    };
    if source_span_contains_sensitive(document, first_retained)
        || source_span_contains_sensitive(document, second_retained)
    {
        return false;
    }
    matches!(
        (
            boundary_class(char_before(document, source_span.start())),
            boundary_class(char_at(document, source_span.end())),
        ),
        (
            Some(BoundaryClass::Whitespace | BoundaryClass::Word),
            Some(BoundaryClass::Whitespace | BoundaryClass::Word)
        )
    )
}

fn plain_top_level_text_block(block: &crate::projection::RichBlockProjection) -> bool {
    block.permits_identity_editing()
        && crate::virtualization::fallback_for_source_len(block.source_span.len_bytes()).is_none()
        && matches!(
            block.kind,
            RichBlockKind::Paragraph | RichBlockKind::Heading(_)
        )
}

fn editable_identity_contains(
    block: &crate::projection::RichBlockProjection,
    offset: Utf8Offset,
) -> bool {
    block.visual_map.segments().iter().any(|segment| {
        matches!(
            segment.source(),
            VisualSource::Span(span)
                if segment.kind() == VisualSegmentKind::EditableIdentity
                    && span.contains_inclusive_end(offset)
        )
    })
}

fn exact_plain_content_extent(
    block: &crate::projection::RichBlockProjection,
) -> Option<SourceSpan> {
    let content = block.content_span?;
    match block.kind {
        RichBlockKind::Paragraph if block.source_span.start() != content.start() => return None,
        RichBlockKind::Heading(_) => {
            let prefix = block.heading_prefix_edit_span()?;
            if prefix.start() != block.source_span.start() || prefix.end() != content.start() {
                return None;
            }
        }
        RichBlockKind::Paragraph => {}
        _ => return None,
    }
    if block.source_span.end() != content.end() {
        return None;
    }
    let mut cursor = content.start();
    for segment in block.visual_map.segments() {
        let VisualSource::Span(span) = segment.source() else {
            continue;
        };
        if span.end() <= content.start() || content.end() <= span.start() {
            continue;
        }
        if segment.kind() != VisualSegmentKind::EditableIdentity || span.start() != cursor {
            return None;
        }
        cursor = span.end();
    }
    (cursor == content.end()).then_some(content)
}

fn source_span_bytes_are_line_endings(document: &DocumentBuffer, span: SourceSpan) -> bool {
    let mut cursor = span.start().get();
    while cursor < span.end().get() {
        let Ok((chunk, chunk_start)) = document.chunk_at_utf8(Utf8Offset::new(cursor)) else {
            return false;
        };
        let Some(local_start) = cursor.checked_sub(chunk_start.get()) else {
            return false;
        };
        let Some(chunk_end) = chunk_start.get().checked_add(chunk.len()) else {
            return false;
        };
        let source_end = chunk_end.min(span.end().get());
        let Some(local_end) = source_end.checked_sub(chunk_start.get()) else {
            return false;
        };
        let Some(fragment) = chunk.get(local_start..local_end) else {
            return false;
        };
        if fragment.is_empty() || fragment.bytes().any(|byte| !matches!(byte, b'\r' | b'\n')) {
            return false;
        }
        cursor = source_end;
    }
    true
}

/// Returns whether the current identity token requires a matching parse after
/// an otherwise-authorized committed replacement.
#[must_use]
pub(crate) fn replacement_context_requires_reparse(
    document: &DocumentBuffer,
    projection: &RichProjection,
    source_span: SourceSpan,
    replacement: &str,
) -> bool {
    let replacement_starts_indent = replacement
        .chars()
        .next()
        .is_some_and(|character| matches!(character, ' ' | '\t'));
    let line_start = document
        .utf8_to_line(source_span.start())
        .and_then(|line| document.line_start_utf8(line));
    match line_start {
        Ok(line_start) => {
            let leading = SourceSpan::try_new(line_start, source_span.start());
            if leading.is_ok_and(|span| {
                source_span_is_ascii_indent(document, span)
                    && (!span.is_empty() || replacement_starts_indent)
            }) {
                return true;
            }
        }
        Err(_) => return true,
    }
    let mut candidates = projection.blocks().iter().flat_map(|block| {
        block
            .visual_map
            .segments()
            .iter()
            .enumerate()
            .filter_map(move |(index, segment)| {
                let VisualSource::Span(identity) = segment.source() else {
                    return None;
                };
                (segment.kind() == VisualSegmentKind::EditableIdentity
                    && identity.contains_inclusive_end(source_span.start())
                    && identity.contains_inclusive_end(source_span.end()))
                .then_some((block, index, identity))
            })
    });
    let Some((block, index, identity)) = candidates.next() else {
        return false;
    };
    if candidates.next().is_some() {
        return true;
    }
    let segments = block.visual_map.segments();
    let mut identity_start = identity.start();
    let mut left = index;
    while let Some(previous_index) = left.checked_sub(1) {
        let Some(previous) = segments.get(previous_index).and_then(identity_segment_span) else {
            break;
        };
        if previous.end() != identity_start {
            break;
        }
        identity_start = previous.start();
        left = previous_index;
    }
    let mut identity_end = identity.end();
    let mut right = index;
    while let Some(next) = segments
        .get(right.saturating_add(1))
        .and_then(identity_segment_span)
    {
        if next.start() != identity_end {
            break;
        }
        identity_end = next.end();
        right = right.saturating_add(1);
    }
    let mut start = source_span.start();
    while start > identity_start {
        let Some(previous) = previous_char_start(document, start) else {
            return true;
        };
        let Some(character) = char_at(document, previous) else {
            return true;
        };
        if character.is_whitespace() {
            break;
        }
        start = previous;
    }
    let mut end = source_span.end();
    while end < identity_end {
        let Some(character) = char_at(document, end) else {
            return true;
        };
        if character.is_whitespace() {
            break;
        }
        let Some(next) = next_char_end(document, end) else {
            return true;
        };
        end = next;
    }
    let Ok(token) = SourceSpan::try_new(start, end) else {
        return true;
    };
    let prefix = SourceSpan::try_new(token.start(), source_span.start()).ok();
    let suffix = SourceSpan::try_new(source_span.end(), token.end()).ok();
    prefix
        .into_iter()
        .chain(suffix)
        .any(|ambient| source_span_contains_sensitive(document, ambient))
}

fn source_span_is_ascii_indent(document: &DocumentBuffer, span: SourceSpan) -> bool {
    let mut cursor = span.start().get();
    while cursor < span.end().get() {
        let Ok((chunk, chunk_start)) = document.chunk_at_utf8(Utf8Offset::new(cursor)) else {
            return false;
        };
        let Some(local_start) = cursor.checked_sub(chunk_start.get()) else {
            return false;
        };
        let Some(chunk_end) = chunk_start.get().checked_add(chunk.len()) else {
            return false;
        };
        let source_end = chunk_end.min(span.end().get());
        let Some(local_end) = source_end.checked_sub(chunk_start.get()) else {
            return false;
        };
        let Some(fragment) = chunk.get(local_start..local_end) else {
            return false;
        };
        if fragment.is_empty() || fragment.bytes().any(|byte| !matches!(byte, b' ' | b'\t')) {
            return false;
        }
        cursor = source_end;
    }
    true
}

fn identity_segment_span(segment: &crate::projection_map::VisualSegment) -> Option<SourceSpan> {
    match segment.source() {
        VisualSource::Span(span) if segment.kind() == VisualSegmentKind::EditableIdentity => {
            Some(span)
        }
        VisualSource::Span(_) | VisualSource::Anchor(_) => None,
    }
}

fn replacement_exposes_line_indentation(
    document: &DocumentBuffer,
    replaced: SourceSpan,
    replacement: &str,
) -> bool {
    replacement
        .chars()
        .next()
        .or_else(|| char_at(document, replaced.end()))
        .is_some_and(|character| matches!(character, ' ' | '\t'))
}

fn block_identity_context_is_stable(
    document: &DocumentBuffer,
    block: &crate::projection::RichBlockProjection,
    replaced: SourceSpan,
) -> bool {
    block.visual_map.segments().iter().all(|segment| {
        let VisualSource::Span(span) = segment.source() else {
            return true;
        };
        if segment.kind() != VisualSegmentKind::EditableIdentity {
            return true;
        }
        let before = SourceSpan::try_new(span.start(), span.end().min(replaced.start())).ok();
        let after = SourceSpan::try_new(span.start().max(replaced.end()), span.end()).ok();
        before
            .into_iter()
            .chain(after)
            .all(|part| !source_span_contains_sensitive(document, part))
    })
}

fn source_span_contains_sensitive(document: &DocumentBuffer, span: SourceSpan) -> bool {
    let mut cursor = span.start().get();
    while cursor < span.end().get() {
        let Ok((chunk, chunk_start)) = document.chunk_at_utf8(Utf8Offset::new(cursor)) else {
            return true;
        };
        let Some(local_start) = cursor.checked_sub(chunk_start.get()) else {
            return true;
        };
        let Some(chunk_end) = chunk_start.get().checked_add(chunk.len()) else {
            return true;
        };
        let source_end = chunk_end.min(span.end().get());
        let Some(local_end) = source_end.checked_sub(chunk_start.get()) else {
            return true;
        };
        let Some(fragment) = chunk.get(local_start..local_end) else {
            return true;
        };
        if fragment.bytes().any(markdown_literal_byte_is_sensitive) {
            return true;
        }
        if fragment.is_empty() {
            return true;
        }
        cursor = source_end;
    }
    false
}

fn markdown_literal_byte_is_sensitive(byte: u8) -> bool {
    matches!(
        byte,
        b'\\'
            | b'`'
            | b'*'
            | b'_'
            | b'~'
            | b'['
            | b']'
            | b'('
            | b')'
            | b'<'
            | b'>'
            | b'!'
            | b'&'
            | b';'
            | b'@'
            | b'.'
            | b':'
            | b'/'
            | b'|'
            | b'-'
            | b'+'
            | b'='
            | b'#'
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BoundaryClass {
    Whitespace,
    AsciiPunctuation,
    Word,
    Other,
}

fn boundary_class(character: Option<char>) -> Option<BoundaryClass> {
    character.map(|character| {
        if character.is_whitespace() {
            BoundaryClass::Whitespace
        } else if character.is_ascii_punctuation() {
            BoundaryClass::AsciiPunctuation
        } else if character.is_alphanumeric() {
            BoundaryClass::Word
        } else {
            BoundaryClass::Other
        }
    })
}

fn boundary_is_preserved(before: Option<char>, after: Option<char>) -> bool {
    match (boundary_class(before), boundary_class(after)) {
        (Some(BoundaryClass::Other), _) | (_, Some(BoundaryClass::Other)) => false,
        (Some(before), Some(after)) => before == after,
        (None, _) | (_, None) => false,
    }
}

fn is_inline_marker(
    block: &crate::projection::RichBlockProjection,
    segment: &VisualSegment,
) -> bool {
    if segment.kind() != VisualSegmentKind::HiddenMarker {
        return false;
    }
    if segment.marker_kind() == Some(umark_markdown::MarkerKind::HeadingPrefix) {
        return false;
    }
    if matches!(block.kind, RichBlockKind::Heading(_))
        && block.heading_prefix_edit_span().is_some_and(|prefix| {
            matches!(
                segment.source(),
                VisualSource::Span(span)
                    if prefix.start() <= span.start() && span.end() <= prefix.end()
            )
        })
    {
        return false;
    }
    true
}

fn char_at(document: &DocumentBuffer, offset: Utf8Offset) -> Option<char> {
    let character = document.utf8_to_char(offset).ok()?;
    if character.get() >= document.len_chars() {
        return None;
    }
    let next = character.get().checked_add(1)?;
    let end = document.char_to_utf8(CharOffset::new(next)).ok()?;
    document
        .slice_to_string(SourceSpan::try_new(offset, end).ok()?)
        .ok()?
        .chars()
        .next()
}

fn char_before(document: &DocumentBuffer, offset: Utf8Offset) -> Option<char> {
    let character = document.utf8_to_char(offset).ok()?;
    let previous = character.get().checked_sub(1)?;
    char_at(
        document,
        document.char_to_utf8(CharOffset::new(previous)).ok()?,
    )
}

fn previous_char_start(document: &DocumentBuffer, offset: Utf8Offset) -> Option<Utf8Offset> {
    let character = document.utf8_to_char(offset).ok()?;
    let previous = character.get().checked_sub(1)?;
    document.char_to_utf8(CharOffset::new(previous)).ok()
}

fn next_char_end(document: &DocumentBuffer, offset: Utf8Offset) -> Option<Utf8Offset> {
    let character = document.utf8_to_char(offset).ok()?;
    let next = character.get().checked_add(1)?;
    document.char_to_utf8(CharOffset::new(next)).ok()
}

/// Writes a prepared payload once. Cut callers invoke this before applying
/// their deletion transaction.
pub fn write_staged<W: ClipboardWrite>(
    writer: &W,
    staged: &StagedCopy,
) -> Result<(), RichClipboardError> {
    writer
        .write_plain_text(staged.text.clone())
        .map_err(RichClipboardError::WriteFailed)
}

/// Writes the visual payload of a staged Cut exactly once before deletion.
pub fn write_staged_cut<W: ClipboardWrite>(
    writer: &W,
    staged: &StagedCut,
) -> Result<(), RichClipboardError> {
    writer
        .write_plain_text(staged.copy.text.clone())
        .map_err(RichClipboardError::WriteFailed)
}
