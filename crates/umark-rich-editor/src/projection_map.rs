//! Exact source geometry for one projected Rich Editor block.

use core::fmt;
use std::sync::Arc;

use umark_document::{
    AnchorBias, AnchorTransform, AnchorTransformError, DocumentBuffer, DocumentError, SourceSpan,
    TextAnchor, Utf8Offset, Utf16Offset,
};
use umark_markdown::MarkerKind;

use crate::visual_text_index::{
    VisualIndexError, VisualRange, VisualUtf8Offset, VisualUtf16Offset,
};

/// How one visual segment relates to lossless Markdown source.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum VisualSegmentKind {
    /// Visible UTF-8 bytes are exactly the corresponding source bytes.
    EditableIdentity,
    /// One semantic glyph or string represents a different source spelling.
    AtomicSemantic,
    /// Exact Markdown syntax retained in source but omitted from visual text.
    HiddenMarker,
    /// A virtual newline between adjacent top-level blocks.
    BlockSeparator,
    /// Visible source retained as a non-editable safety fallback.
    SyntheticReadOnly,
}

/// Typed source geometry associated with one visual segment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VisualSource {
    /// A concrete half-open range of Markdown source bytes.
    Span(SourceSpan),
    /// A zero-width source position with insertion affinity.
    Anchor(TextAnchor),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum SegmentText {
    SourceSlice,
    Owned(Arc<str>),
    Empty,
}

/// One exact, non-overlapping segment in a block's virtual text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VisualSegment {
    visual_utf8: VisualRange<VisualUtf8Offset>,
    visual_utf16: VisualRange<VisualUtf16Offset>,
    source: VisualSource,
    kind: VisualSegmentKind,
    marker_kind: Option<MarkerKind>,
    text: SegmentText,
}

impl VisualSegment {
    /// Returns this segment's block-local virtual UTF-8 range.
    #[must_use]
    pub const fn visual_utf8_range(&self) -> VisualRange<VisualUtf8Offset> {
        self.visual_utf8
    }

    /// Returns this segment's block-local virtual UTF-16 range.
    #[must_use]
    pub const fn visual_utf16_range(&self) -> VisualRange<VisualUtf16Offset> {
        self.visual_utf16
    }

    /// Returns the segment's source span or anchor.
    #[must_use]
    pub const fn source(&self) -> VisualSource {
        self.source
    }

    /// Returns the mapping behavior used at this segment.
    #[must_use]
    pub const fn kind(&self) -> VisualSegmentKind {
        self.kind
    }

    pub(crate) const fn marker_kind(&self) -> Option<MarkerKind> {
        self.marker_kind
    }
}

/// A block-local mapping between virtual text and canonical Markdown source.
///
/// Source-backed segments retain only typed spans. Their text is read lazily
/// from the one `DocumentBuffer` for the exact requested range. Only semantic
/// atomic values and the one-character block separator own display text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct VisualSourceMap {
    segments: Vec<VisualSegment>,
    len_utf8: VisualUtf8Offset,
    len_utf16: VisualUtf16Offset,
}

impl VisualSourceMap {
    /// Returns the ordered segments without exposing a complete visual string.
    #[must_use]
    pub fn segments(&self) -> &[VisualSegment] {
        &self.segments
    }

    /// Returns the block-local virtual UTF-8 length.
    #[must_use]
    pub const fn len_utf8(&self) -> VisualUtf8Offset {
        self.len_utf8
    }

    /// Returns the block-local virtual UTF-16 length.
    #[must_use]
    pub const fn len_utf16(&self) -> VisualUtf16Offset {
        self.len_utf16
    }

    /// Returns whether this map ends with a virtual block separator.
    #[must_use]
    pub fn has_block_separator(&self) -> bool {
        self.segments
            .last()
            .is_some_and(|segment| segment.kind == VisualSegmentKind::BlockSeparator)
    }

    /// Converts an exact source anchor into block-local virtual UTF-8.
    pub fn source_anchor_to_visual_utf8(
        &self,
        document: &DocumentBuffer,
        anchor: TextAnchor,
    ) -> Result<VisualUtf8Offset, VisualMapError> {
        document.utf8_to_char(anchor.offset)?;
        for segment in &self.segments {
            match segment.source {
                VisualSource::Span(span) if span.contains_inclusive_end(anchor.offset) => {
                    return source_in_segment_to_visual_utf8(segment, span, anchor);
                }
                VisualSource::Anchor(source_anchor) if source_anchor.offset == anchor.offset => {
                    return Ok(match anchor.bias {
                        AnchorBias::Before => segment.visual_utf8.start(),
                        AnchorBias::After => segment.visual_utf8.end(),
                    });
                }
                _ => {}
            }
        }
        Err(VisualMapError::SourceOffsetNotMapped {
            requested: anchor.offset,
        })
    }

    /// Converts an exact source anchor into block-local virtual UTF-16.
    pub fn source_anchor_to_visual_utf16(
        &self,
        document: &DocumentBuffer,
        anchor: TextAnchor,
    ) -> Result<VisualUtf16Offset, VisualMapError> {
        document.utf8_to_char(anchor.offset)?;
        for segment in &self.segments {
            match segment.source {
                VisualSource::Span(span) if span.contains_inclusive_end(anchor.offset) => {
                    return source_in_segment_to_visual_utf16(document, segment, span, anchor);
                }
                VisualSource::Anchor(source_anchor) if source_anchor.offset == anchor.offset => {
                    return Ok(match anchor.bias {
                        AnchorBias::Before => segment.visual_utf16.start(),
                        AnchorBias::After => segment.visual_utf16.end(),
                    });
                }
                _ => {}
            }
        }
        Err(VisualMapError::SourceOffsetNotMapped {
            requested: anchor.offset,
        })
    }

    /// Converts a block-local virtual UTF-8 position into a source anchor.
    pub fn visual_utf8_to_source_anchor(
        &self,
        document: &DocumentBuffer,
        offset: VisualUtf8Offset,
        bias: AnchorBias,
    ) -> Result<TextAnchor, VisualMapError> {
        validate_visual_utf8(self.len_utf8, offset)?;
        if let Some(anchor) = hidden_anchor_at_utf8(&self.segments, offset, bias) {
            return Ok(anchor);
        }
        let segment = segment_at_utf8(&self.segments, offset, bias).ok_or(
            VisualMapError::VisualOffsetNotMapped {
                coordinate: "UTF-8",
                requested: offset.get(),
            },
        )?;
        let anchor = visual_in_segment_to_source_utf8(segment, offset, bias)?;
        document.utf8_to_char(anchor.offset)?;
        Ok(anchor)
    }

    /// Converts a block-local virtual UTF-16 position into a source anchor.
    ///
    /// A position inside a surrogate pair or atomic semantic segment is
    /// rejected. Callers may snap only by choosing one of that segment's exact
    /// endpoints themselves.
    pub fn visual_utf16_to_source_anchor(
        &self,
        document: &DocumentBuffer,
        offset: VisualUtf16Offset,
        bias: AnchorBias,
    ) -> Result<TextAnchor, VisualMapError> {
        validate_visual_utf16(self.len_utf16, offset)?;
        if let Some(anchor) = hidden_anchor_at_utf16(&self.segments, offset, bias) {
            return Ok(anchor);
        }
        let segment = segment_at_utf16(&self.segments, offset, bias).ok_or(
            VisualMapError::VisualOffsetNotMapped {
                coordinate: "UTF-16",
                requested: offset.get(),
            },
        )?;
        visual_in_segment_to_source_utf16(document, segment, offset, bias)
    }

    /// Materializes only a requested block-local virtual UTF-16 range.
    pub fn text_for_utf16_range(
        &self,
        document: &DocumentBuffer,
        range: VisualRange<VisualUtf16Offset>,
    ) -> Result<String, VisualMapError> {
        validate_visual_utf16(self.len_utf16, range.start())?;
        validate_visual_utf16(self.len_utf16, range.end())?;
        if range.is_empty() {
            return Ok(String::new());
        }

        let mut output = String::new();
        for segment in &self.segments {
            let segment_range = segment.visual_utf16;
            let start = range.start().get().max(segment_range.start().get());
            let end = range.end().get().min(segment_range.end().get());
            if start >= end {
                continue;
            }
            append_segment_utf16(
                &mut output,
                document,
                segment,
                start - segment_range.start().get(),
                end - segment_range.start().get(),
            )?;
        }
        Ok(output)
    }

    /// Materializes only a requested block-local virtual UTF-8 range.
    pub fn text_for_utf8_range(
        &self,
        document: &DocumentBuffer,
        range: VisualRange<VisualUtf8Offset>,
    ) -> Result<String, VisualMapError> {
        validate_visual_utf8(self.len_utf8, range.start())?;
        validate_visual_utf8(self.len_utf8, range.end())?;
        if range.is_empty() {
            return Ok(String::new());
        }

        let mut output = String::new();
        for segment in &self.segments {
            let segment_range = segment.visual_utf8;
            let start = range.start().get().max(segment_range.start().get());
            let end = range.end().get().min(segment_range.end().get());
            if start >= end {
                continue;
            }
            append_segment_utf8(
                &mut output,
                document,
                segment,
                start - segment_range.start().get(),
                end - segment_range.start().get(),
            )?;
        }
        Ok(output)
    }

    /// Reports whether a requested source edit is wholly inside one identity
    /// segment, including a collapsed insertion at either exact endpoint.
    #[must_use]
    pub fn contains_editable_source_span(&self, requested: SourceSpan) -> bool {
        self.segments.iter().any(|segment| {
            if segment.kind != VisualSegmentKind::EditableIdentity {
                return false;
            }
            match segment.source {
                VisualSource::Span(span) => {
                    span.contains_inclusive_end(requested.start())
                        && span.contains_inclusive_end(requested.end())
                }
                VisualSource::Anchor(anchor) => {
                    requested.is_empty() && requested.start() == anchor.offset
                }
            }
        })
    }

    /// Migrates source geometry through an exact document anchor transform.
    pub(crate) fn transformed(&self, transform: &AnchorTransform) -> Result<Self, VisualMapError> {
        let mut transformed = self.clone();
        for segment in &mut transformed.segments {
            segment.source = match segment.source {
                VisualSource::Span(span) => {
                    VisualSource::Span(transformed_source_span(transform, span)?)
                }
                VisualSource::Anchor(anchor) => {
                    VisualSource::Anchor(transform.transform_anchor(anchor)?)
                }
            };
        }
        Ok(transformed)
    }

    pub(crate) fn append_block_separator(
        &mut self,
        anchor: TextAnchor,
    ) -> Result<(), VisualMapError> {
        if self.has_block_separator() {
            return Err(VisualMapError::DuplicateBlockSeparator);
        }
        let mut builder = VisualSourceMapBuilder::from_map(self.clone());
        builder.push_owned(
            VisualSource::Anchor(anchor),
            VisualSegmentKind::BlockSeparator,
            "\n",
        )?;
        *self = builder.finish();
        Ok(())
    }
}

pub(crate) struct VisualSourceMapBuilder {
    segments: Vec<VisualSegment>,
    utf8_cursor: usize,
    utf16_cursor: usize,
}

impl VisualSourceMapBuilder {
    pub(crate) const fn new() -> Self {
        Self {
            segments: Vec::new(),
            utf8_cursor: 0,
            utf16_cursor: 0,
        }
    }

    pub(crate) const fn current_utf8(&self) -> VisualUtf8Offset {
        VisualUtf8Offset::new(self.utf8_cursor)
    }

    fn from_map(map: VisualSourceMap) -> Self {
        Self {
            segments: map.segments,
            utf8_cursor: map.len_utf8.get(),
            utf16_cursor: map.len_utf16.get(),
        }
    }

    pub(crate) fn push_source(
        &mut self,
        document: &DocumentBuffer,
        span: SourceSpan,
        kind: VisualSegmentKind,
    ) -> Result<VisualRange<VisualUtf8Offset>, VisualMapError> {
        if matches!(
            kind,
            VisualSegmentKind::AtomicSemantic
                | VisualSegmentKind::HiddenMarker
                | VisualSegmentKind::BlockSeparator
        ) {
            return Err(VisualMapError::InvalidSegmentKind { kind });
        }
        document.utf8_to_char(span.start())?;
        document.utf8_to_char(span.end())?;
        let start_utf16 = document.utf8_to_utf16(span.start())?.get();
        let end_utf16 = document.utf8_to_utf16(span.end())?.get();
        self.push(
            VisualSource::Span(span),
            kind,
            SegmentText::SourceSlice,
            span.len_bytes(),
            end_utf16 - start_utf16,
        )
    }

    pub(crate) fn push_owned(
        &mut self,
        source: VisualSource,
        kind: VisualSegmentKind,
        text: &str,
    ) -> Result<VisualRange<VisualUtf8Offset>, VisualMapError> {
        if kind == VisualSegmentKind::HiddenMarker {
            return Err(VisualMapError::InvalidSegmentKind { kind });
        }
        self.push(
            source,
            kind,
            SegmentText::Owned(Arc::from(text)),
            text.len(),
            text.encode_utf16().count(),
        )
    }

    pub(crate) fn push_hidden(&mut self, span: SourceSpan) -> Result<(), VisualMapError> {
        self.push_hidden_with_marker(span, None)
    }

    pub(crate) fn push_hidden_marker(
        &mut self,
        span: SourceSpan,
        marker_kind: MarkerKind,
    ) -> Result<(), VisualMapError> {
        self.push_hidden_with_marker(span, Some(marker_kind))
    }

    fn push_hidden_with_marker(
        &mut self,
        span: SourceSpan,
        marker_kind: Option<MarkerKind>,
    ) -> Result<(), VisualMapError> {
        let utf8 = VisualRange::empty_at(VisualUtf8Offset::new(self.utf8_cursor));
        let utf16 = VisualRange::empty_at(VisualUtf16Offset::new(self.utf16_cursor));
        self.segments.push(VisualSegment {
            visual_utf8: utf8,
            visual_utf16: utf16,
            source: VisualSource::Span(span),
            kind: VisualSegmentKind::HiddenMarker,
            marker_kind,
            text: SegmentText::Empty,
        });
        Ok(())
    }

    pub(crate) fn push_empty_identity(&mut self, anchor: TextAnchor) {
        self.segments.push(VisualSegment {
            visual_utf8: VisualRange::empty_at(VisualUtf8Offset::new(self.utf8_cursor)),
            visual_utf16: VisualRange::empty_at(VisualUtf16Offset::new(self.utf16_cursor)),
            source: VisualSource::Anchor(anchor),
            kind: VisualSegmentKind::EditableIdentity,
            marker_kind: None,
            text: SegmentText::Empty,
        });
    }

    fn push(
        &mut self,
        source: VisualSource,
        kind: VisualSegmentKind,
        text: SegmentText,
        utf8_length: usize,
        utf16_length: usize,
    ) -> Result<VisualRange<VisualUtf8Offset>, VisualMapError> {
        let utf8_end =
            self.utf8_cursor
                .checked_add(utf8_length)
                .ok_or(VisualMapError::LengthOverflow {
                    coordinate: "UTF-8",
                })?;
        let utf16_end =
            self.utf16_cursor
                .checked_add(utf16_length)
                .ok_or(VisualMapError::LengthOverflow {
                    coordinate: "UTF-16",
                })?;
        let utf8 = VisualRange::try_new(
            VisualUtf8Offset::new(self.utf8_cursor),
            VisualUtf8Offset::new(utf8_end),
        )?;
        let utf16 = VisualRange::try_new(
            VisualUtf16Offset::new(self.utf16_cursor),
            VisualUtf16Offset::new(utf16_end),
        )?;
        self.segments.push(VisualSegment {
            visual_utf8: utf8,
            visual_utf16: utf16,
            source,
            kind,
            marker_kind: None,
            text,
        });
        self.utf8_cursor = utf8_end;
        self.utf16_cursor = utf16_end;
        Ok(utf8)
    }

    pub(crate) fn finish(self) -> VisualSourceMap {
        VisualSourceMap {
            segments: self.segments,
            len_utf8: VisualUtf8Offset::new(self.utf8_cursor),
            len_utf16: VisualUtf16Offset::new(self.utf16_cursor),
        }
    }
}

fn source_in_segment_to_visual_utf8(
    segment: &VisualSegment,
    span: SourceSpan,
    anchor: TextAnchor,
) -> Result<VisualUtf8Offset, VisualMapError> {
    match segment.kind {
        VisualSegmentKind::EditableIdentity | VisualSegmentKind::SyntheticReadOnly => {
            let local = anchor.offset.get() - span.start().get();
            Ok(VisualUtf8Offset::new(
                segment.visual_utf8.start().get() + local,
            ))
        }
        VisualSegmentKind::AtomicSemantic => {
            Ok(match (anchor.offset == span.start(), anchor.bias) {
                (true, _) | (_, AnchorBias::Before) => segment.visual_utf8.start(),
                _ => segment.visual_utf8.end(),
            })
        }
        VisualSegmentKind::HiddenMarker => Ok(match anchor.bias {
            AnchorBias::Before => segment.visual_utf8.start(),
            AnchorBias::After => segment.visual_utf8.end(),
        }),
        VisualSegmentKind::BlockSeparator => Err(VisualMapError::InvalidSegmentSource),
    }
}

fn source_in_segment_to_visual_utf16(
    document: &DocumentBuffer,
    segment: &VisualSegment,
    span: SourceSpan,
    anchor: TextAnchor,
) -> Result<VisualUtf16Offset, VisualMapError> {
    match segment.kind {
        VisualSegmentKind::EditableIdentity | VisualSegmentKind::SyntheticReadOnly => {
            let source_start = document.utf8_to_utf16(span.start())?.get();
            let requested = document.utf8_to_utf16(anchor.offset)?.get();
            Ok(VisualUtf16Offset::new(
                segment.visual_utf16.start().get() + requested - source_start,
            ))
        }
        VisualSegmentKind::AtomicSemantic => {
            Ok(match (anchor.offset == span.start(), anchor.bias) {
                (true, _) | (_, AnchorBias::Before) => segment.visual_utf16.start(),
                _ => segment.visual_utf16.end(),
            })
        }
        VisualSegmentKind::HiddenMarker => Ok(match anchor.bias {
            AnchorBias::Before => segment.visual_utf16.start(),
            AnchorBias::After => segment.visual_utf16.end(),
        }),
        VisualSegmentKind::BlockSeparator => Err(VisualMapError::InvalidSegmentSource),
    }
}

fn visual_in_segment_to_source_utf8(
    segment: &VisualSegment,
    offset: VisualUtf8Offset,
    bias: AnchorBias,
) -> Result<TextAnchor, VisualMapError> {
    match (segment.kind, segment.source) {
        (
            VisualSegmentKind::EditableIdentity | VisualSegmentKind::SyntheticReadOnly,
            VisualSource::Span(span),
        ) => {
            let local = offset.get() - segment.visual_utf8.start().get();
            Ok(TextAnchor::new(
                Utf8Offset::new(span.start().get() + local),
                bias,
            ))
        }
        (VisualSegmentKind::AtomicSemantic, VisualSource::Span(span)) => {
            atomic_endpoint_utf8(segment, span, offset, bias)
        }
        (VisualSegmentKind::BlockSeparator, VisualSource::Anchor(anchor)) => {
            Ok(TextAnchor::new(anchor.offset, bias))
        }
        (_, VisualSource::Anchor(anchor)) if segment.visual_utf8.is_empty() => {
            Ok(TextAnchor::new(anchor.offset, bias))
        }
        _ => Err(VisualMapError::InvalidSegmentSource),
    }
}

fn visual_in_segment_to_source_utf16(
    document: &DocumentBuffer,
    segment: &VisualSegment,
    offset: VisualUtf16Offset,
    bias: AnchorBias,
) -> Result<TextAnchor, VisualMapError> {
    match (segment.kind, segment.source) {
        (
            VisualSegmentKind::EditableIdentity | VisualSegmentKind::SyntheticReadOnly,
            VisualSource::Span(span),
        ) => {
            let source_start = document.utf8_to_utf16(span.start())?.get();
            let local = offset.get() - segment.visual_utf16.start().get();
            let source_utf16 =
                source_start
                    .checked_add(local)
                    .ok_or(VisualMapError::LengthOverflow {
                        coordinate: "UTF-16",
                    })?;
            let source = document.utf16_to_utf8(Utf16Offset::new(source_utf16))?;
            Ok(TextAnchor::new(source, bias))
        }
        (VisualSegmentKind::AtomicSemantic, VisualSource::Span(span)) => {
            atomic_endpoint_utf16(segment, span, offset, bias)
        }
        (VisualSegmentKind::BlockSeparator, VisualSource::Anchor(anchor)) => {
            Ok(TextAnchor::new(anchor.offset, bias))
        }
        (_, VisualSource::Anchor(anchor)) if segment.visual_utf16.is_empty() => {
            Ok(TextAnchor::new(anchor.offset, bias))
        }
        _ => Err(VisualMapError::InvalidSegmentSource),
    }
}

fn atomic_endpoint_utf8(
    segment: &VisualSegment,
    span: SourceSpan,
    offset: VisualUtf8Offset,
    bias: AnchorBias,
) -> Result<TextAnchor, VisualMapError> {
    if offset == segment.visual_utf8.start() {
        Ok(TextAnchor::new(span.start(), bias))
    } else if offset == segment.visual_utf8.end() {
        Ok(TextAnchor::new(span.end(), bias))
    } else {
        Err(VisualMapError::AtomicInterior {
            coordinate: "UTF-8",
            requested: offset.get(),
        })
    }
}

fn atomic_endpoint_utf16(
    segment: &VisualSegment,
    span: SourceSpan,
    offset: VisualUtf16Offset,
    bias: AnchorBias,
) -> Result<TextAnchor, VisualMapError> {
    if offset == segment.visual_utf16.start() {
        Ok(TextAnchor::new(span.start(), bias))
    } else if offset == segment.visual_utf16.end() {
        Ok(TextAnchor::new(span.end(), bias))
    } else {
        Err(VisualMapError::AtomicInterior {
            coordinate: "UTF-16",
            requested: offset.get(),
        })
    }
}

fn append_segment_utf16(
    output: &mut String,
    document: &DocumentBuffer,
    segment: &VisualSegment,
    local_start: usize,
    local_end: usize,
) -> Result<(), VisualMapError> {
    match (&segment.text, segment.source) {
        (SegmentText::SourceSlice, VisualSource::Span(span)) => {
            let base = document.utf8_to_utf16(span.start())?.get();
            let start = document.utf16_to_utf8(Utf16Offset::new(base + local_start))?;
            let end = document.utf16_to_utf8(Utf16Offset::new(base + local_end))?;
            output.push_str(&document.slice_to_string(SourceSpan::try_new(start, end)?)?);
            Ok(())
        }
        (SegmentText::Owned(text), _) => {
            let byte_start = utf16_boundary_to_utf8(text, local_start)?;
            let byte_end = utf16_boundary_to_utf8(text, local_end)?;
            let value =
                text.get(byte_start..byte_end)
                    .ok_or(VisualMapError::OwnedTextBoundary {
                        coordinate: "UTF-8",
                        requested: byte_start,
                    })?;
            output.push_str(value);
            Ok(())
        }
        (SegmentText::Empty, _) => Ok(()),
        _ => Err(VisualMapError::InvalidSegmentSource),
    }
}

fn append_segment_utf8(
    output: &mut String,
    document: &DocumentBuffer,
    segment: &VisualSegment,
    local_start: usize,
    local_end: usize,
) -> Result<(), VisualMapError> {
    match (&segment.text, segment.source) {
        (SegmentText::SourceSlice, VisualSource::Span(span)) => {
            let start = Utf8Offset::new(span.start().get() + local_start);
            let end = Utf8Offset::new(span.start().get() + local_end);
            output.push_str(&document.slice_to_string(SourceSpan::try_new(start, end)?)?);
            Ok(())
        }
        (SegmentText::Owned(text), _) => {
            let value =
                text.get(local_start..local_end)
                    .ok_or(VisualMapError::OwnedTextBoundary {
                        coordinate: "UTF-8",
                        requested: local_start,
                    })?;
            output.push_str(value);
            Ok(())
        }
        (SegmentText::Empty, _) => Ok(()),
        _ => Err(VisualMapError::InvalidSegmentSource),
    }
}

fn utf16_boundary_to_utf8(text: &str, requested: usize) -> Result<usize, VisualMapError> {
    if requested == 0 {
        return Ok(0);
    }
    let mut utf16 = 0usize;
    for (byte, character) in text.char_indices() {
        if utf16 == requested {
            return Ok(byte);
        }
        utf16 += character.len_utf16();
        if utf16 > requested {
            return Err(VisualMapError::OwnedTextBoundary {
                coordinate: "UTF-16",
                requested,
            });
        }
    }
    if utf16 == requested {
        Ok(text.len())
    } else {
        Err(VisualMapError::OwnedTextBoundary {
            coordinate: "UTF-16",
            requested,
        })
    }
}

fn hidden_anchor_at_utf8(
    segments: &[VisualSegment],
    offset: VisualUtf8Offset,
    bias: AnchorBias,
) -> Option<TextAnchor> {
    hidden_anchor(
        segments.iter().filter(|segment| {
            segment.kind == VisualSegmentKind::HiddenMarker && segment.visual_utf8.start() == offset
        }),
        bias,
    )
}

fn hidden_anchor_at_utf16(
    segments: &[VisualSegment],
    offset: VisualUtf16Offset,
    bias: AnchorBias,
) -> Option<TextAnchor> {
    hidden_anchor(
        segments.iter().filter(|segment| {
            segment.kind == VisualSegmentKind::HiddenMarker
                && segment.visual_utf16.start() == offset
        }),
        bias,
    )
}

fn hidden_anchor<'a>(
    segments: impl Iterator<Item = &'a VisualSegment>,
    bias: AnchorBias,
) -> Option<TextAnchor> {
    let mut boundary: Option<Utf8Offset> = None;
    for segment in segments {
        let candidate = match segment.source {
            VisualSource::Span(span) => match bias {
                AnchorBias::Before => span.start(),
                AnchorBias::After => span.end(),
            },
            VisualSource::Anchor(anchor) => anchor.offset,
        };
        boundary = Some(match (boundary, bias) {
            (Some(current), AnchorBias::Before) => current.min(candidate),
            (Some(current), AnchorBias::After) => current.max(candidate),
            (None, _) => candidate,
        });
    }
    boundary.map(|offset| TextAnchor::new(offset, bias))
}

fn segment_at_utf8(
    segments: &[VisualSegment],
    offset: VisualUtf8Offset,
    bias: AnchorBias,
) -> Option<&VisualSegment> {
    let contains = |segment: &&VisualSegment| {
        segment.kind != VisualSegmentKind::HiddenMarker
            && segment.visual_utf8.start() <= offset
            && offset <= segment.visual_utf8.end()
    };
    match bias {
        AnchorBias::Before => segments.iter().find(contains),
        AnchorBias::After => segments.iter().rev().find(contains),
    }
}

fn segment_at_utf16(
    segments: &[VisualSegment],
    offset: VisualUtf16Offset,
    bias: AnchorBias,
) -> Option<&VisualSegment> {
    let contains = |segment: &&VisualSegment| {
        segment.kind != VisualSegmentKind::HiddenMarker
            && segment.visual_utf16.start() <= offset
            && offset <= segment.visual_utf16.end()
    };
    match bias {
        AnchorBias::Before => segments.iter().find(contains),
        AnchorBias::After => segments.iter().rev().find(contains),
    }
}

fn validate_visual_utf8(
    length: VisualUtf8Offset,
    requested: VisualUtf8Offset,
) -> Result<(), VisualMapError> {
    if requested <= length {
        Ok(())
    } else {
        Err(VisualMapError::VisualOffsetOutOfBounds {
            coordinate: "UTF-8",
            requested: requested.get(),
            length: length.get(),
        })
    }
}

fn validate_visual_utf16(
    length: VisualUtf16Offset,
    requested: VisualUtf16Offset,
) -> Result<(), VisualMapError> {
    if requested <= length {
        Ok(())
    } else {
        Err(VisualMapError::VisualOffsetOutOfBounds {
            coordinate: "UTF-16",
            requested: requested.get(),
            length: length.get(),
        })
    }
}

pub(crate) fn transformed_source_span(
    transform: &AnchorTransform,
    span: SourceSpan,
) -> Result<SourceSpan, VisualMapError> {
    let start = transform
        .transform_anchor(TextAnchor::before(span.start()))?
        .offset;
    let end = transform
        .transform_anchor(TextAnchor::after(span.end()))?
        .offset;
    Ok(SourceSpan::try_new(start, end)?)
}

/// Failure while building or traversing exact Rich Editor source geometry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VisualMapError {
    /// The canonical document rejected a source boundary.
    Document(DocumentError),
    /// An anchor transform overflowed.
    AnchorTransform(AnchorTransformError),
    /// A visual prefix or range was invalid.
    VisualIndex(VisualIndexError),
    /// A source offset is outside every segment in this block.
    SourceOffsetNotMapped {
        /// Requested canonical source offset.
        requested: Utf8Offset,
    },
    /// A visual position lies in no segment.
    VisualOffsetNotMapped {
        /// Coordinate system used by the request.
        coordinate: &'static str,
        /// Requested code-unit offset.
        requested: usize,
    },
    /// A visual offset lies beyond the block end.
    VisualOffsetOutOfBounds {
        /// Coordinate system used by the request.
        coordinate: &'static str,
        /// Requested code-unit offset.
        requested: usize,
        /// Legal one-past-the-end offset.
        length: usize,
    },
    /// A caret attempted to enter an intentionally atomic semantic spelling.
    AtomicInterior {
        /// Coordinate system used by the request.
        coordinate: &'static str,
        /// Rejected visual offset.
        requested: usize,
    },
    /// A semantic owned string was queried at a non-boundary.
    OwnedTextBoundary {
        /// Coordinate system used by the request.
        coordinate: &'static str,
        /// Rejected code-unit offset.
        requested: usize,
    },
    /// Checked visual length arithmetic overflowed.
    LengthOverflow {
        /// Coordinate system that overflowed.
        coordinate: &'static str,
    },
    /// A builder method was paired with an incompatible segment kind.
    InvalidSegmentKind {
        /// Rejected kind.
        kind: VisualSegmentKind,
    },
    /// A segment's source geometry and storage mode disagree.
    InvalidSegmentSource,
    /// A map may contain at most one trailing block separator.
    DuplicateBlockSeparator,
}

impl From<DocumentError> for VisualMapError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<AnchorTransformError> for VisualMapError {
    fn from(error: AnchorTransformError) -> Self {
        Self::AnchorTransform(error)
    }
}

impl From<VisualIndexError> for VisualMapError {
    fn from(error: VisualIndexError) -> Self {
        Self::VisualIndex(error)
    }
}

impl fmt::Display for VisualMapError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document(error) => error.fmt(formatter),
            Self::AnchorTransform(error) => error.fmt(formatter),
            Self::VisualIndex(error) => error.fmt(formatter),
            Self::SourceOffsetNotMapped { requested } => {
                write!(
                    formatter,
                    "source offset {requested} is not mapped by this rich block"
                )
            }
            Self::VisualOffsetNotMapped {
                coordinate,
                requested,
            } => write!(
                formatter,
                "visual {coordinate} offset {requested} has no source mapping"
            ),
            Self::VisualOffsetOutOfBounds {
                coordinate,
                requested,
                length,
            } => write!(
                formatter,
                "visual {coordinate} offset {requested} is out of bounds for block length {length}"
            ),
            Self::AtomicInterior {
                coordinate,
                requested,
            } => write!(
                formatter,
                "visual {coordinate} offset {requested} lies inside an atomic semantic segment"
            ),
            Self::OwnedTextBoundary {
                coordinate,
                requested,
            } => write!(
                formatter,
                "visual {coordinate} offset {requested} is not a semantic text boundary"
            ),
            Self::LengthOverflow { coordinate } => {
                write!(formatter, "visual {coordinate} length overflowed")
            }
            Self::InvalidSegmentKind { kind } => {
                write!(
                    formatter,
                    "segment builder does not accept {kind:?} in this operation"
                )
            }
            Self::InvalidSegmentSource => {
                formatter.write_str("visual segment source geometry is inconsistent")
            }
            Self::DuplicateBlockSeparator => {
                formatter.write_str("visual source map already has a block separator")
            }
        }
    }
}

impl std::error::Error for VisualMapError {}
