//! Rope-backed document storage and immutable snapshots.

use ropey::{Rope, RopeSlice};

use crate::encoding::DocumentMetadata;
use crate::line_ending::LineEnding;
use crate::offset::{
    CharOffset, DocumentError, LineIndex, OffsetEncoding, Utf8Offset, Utf16Offset,
};
use crate::span::SourceSpan;

/// A monotonically increasing version of a document's text.
///
/// Revision zero identifies newly constructed documents. A revision changes
/// exactly once for each successful primitive mutation and never wraps.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DocumentRevision(u64);

impl DocumentRevision {
    /// The revision assigned to a newly constructed document.
    pub const INITIAL: Self = Self(0);

    /// Returns the numeric revision value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    fn checked_next(self) -> Result<Self, DocumentError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or(DocumentError::RevisionExhausted { current: self.0 })
    }
}

/// The result of a crate-internal primitive text replacement.
///
/// Step 4C consumes this value while building the public transaction layer.
/// It intentionally remains crate-private so callers cannot bypass that
/// transaction layer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PrimitiveEditOutcome {
    changed: bool,
    before_revision: DocumentRevision,
    after_revision: DocumentRevision,
}

#[cfg_attr(
    not(test),
    allow(dead_code, reason = "Step 4C will consume the primitive edit result")
)]
impl PrimitiveEditOutcome {
    const fn unchanged(revision: DocumentRevision) -> Self {
        Self {
            changed: false,
            before_revision: revision,
            after_revision: revision,
        }
    }

    const fn changed(before_revision: DocumentRevision, after_revision: DocumentRevision) -> Self {
        Self {
            changed: true,
            before_revision,
            after_revision,
        }
    }

    /// Reports whether the replacement changed the document text.
    pub(crate) const fn is_changed(self) -> bool {
        self.changed
    }

    /// Returns the revision observed before the replacement.
    pub(crate) const fn before_revision(self) -> DocumentRevision {
        self.before_revision
    }

    /// Returns the revision after the replacement.
    pub(crate) const fn after_revision(self) -> DocumentRevision {
        self.after_revision
    }
}

/// Mutable UTF-8 document text backed by a private Ropey rope.
///
/// Ropey is an implementation detail: all positions crossing this API are
/// typed Umark offsets, and no Ropey type appears in a public signature.
pub struct DocumentBuffer {
    rope: Rope,
    revision: DocumentRevision,
    metadata: DocumentMetadata,
}

impl Default for DocumentBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl DocumentBuffer {
    /// Creates an empty UTF-8 document with default metadata.
    #[must_use]
    pub fn new() -> Self {
        Self::from_text("")
    }

    /// Creates a document containing `text` without normalization.
    ///
    /// CR, LF, CRLF, trailing line endings, and in-text U+FEFF characters are
    /// retained exactly as supplied.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        Self::from_text_with_metadata(text, DocumentMetadata::default())
    }

    /// Creates a document containing `text` and the supplied metadata.
    ///
    /// Metadata describes the source and future insertion preference; it does
    /// not transform the text. File BOM stripping belongs to Step 4D.
    #[must_use]
    pub fn from_text_with_metadata(text: &str, metadata: DocumentMetadata) -> Self {
        Self {
            rope: Rope::from_str(text),
            revision: DocumentRevision::INITIAL,
            metadata,
        }
    }

    /// Reports whether the document has no text bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// Returns the UTF-8 byte length.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Returns the Unicode scalar-value count used by Ropey's char indexing.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Returns the length in UTF-16 code units.
    #[must_use]
    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    /// Returns Ropey's real line count.
    ///
    /// Empty documents contain one empty line. A document ending in a line
    /// break contains a final empty line.
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Returns the current document revision.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    /// Returns the document metadata.
    #[must_use]
    pub const fn metadata(&self) -> DocumentMetadata {
        self.metadata
    }

    /// Returns the preferred line ending for future insertions.
    #[must_use]
    pub const fn preferred_line_ending(&self) -> LineEnding {
        self.metadata.preferred_line_ending()
    }

    /// Iterates over borrowed Ropey storage chunks without materializing the
    /// complete document.
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.rope.chunks()
    }

    /// Allocates and returns the complete document text.
    ///
    /// This is O(n), allocates a full `String`, and must not be used for each
    /// keystroke, layout, or render. It is intended for background parsing,
    /// debugging, tests, and explicit export boundaries.
    #[must_use]
    pub fn materialize_text(&self) -> String {
        materialize_rope(&self.rope)
    }

    /// Allocates the text in the half-open UTF-8 byte `span`.
    pub fn slice_to_string(&self, span: SourceSpan) -> Result<String, DocumentError> {
        slice_to_string(&self.rope, span)
    }

    /// Allocates one line, including its line ending when present.
    pub fn line_to_string(&self, line: LineIndex) -> Result<String, DocumentError> {
        let span = line_span(&self.rope, line)?;
        slice_to_string(&self.rope, span)
    }

    /// Creates a cheap immutable snapshot that initially shares Ropey storage.
    #[must_use]
    pub fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            rope: self.rope.clone(),
            revision: self.revision,
            metadata: self.metadata,
        }
    }

    /// Converts an exact UTF-8 byte boundary to a char offset.
    pub fn utf8_to_char(&self, offset: Utf8Offset) -> Result<CharOffset, DocumentError> {
        utf8_to_char(&self.rope, offset)
    }

    /// Converts a char offset to its UTF-8 byte boundary.
    pub fn char_to_utf8(&self, offset: CharOffset) -> Result<Utf8Offset, DocumentError> {
        char_to_utf8(&self.rope, offset)
    }

    /// Converts a char offset to its UTF-16 code-unit boundary.
    pub fn char_to_utf16(&self, offset: CharOffset) -> Result<Utf16Offset, DocumentError> {
        char_to_utf16(&self.rope, offset)
    }

    /// Converts an exact UTF-16 code-unit boundary to a char offset.
    pub fn utf16_to_char(&self, offset: Utf16Offset) -> Result<CharOffset, DocumentError> {
        utf16_to_char(&self.rope, offset)
    }

    /// Converts an exact UTF-8 byte boundary to a UTF-16 boundary.
    pub fn utf8_to_utf16(&self, offset: Utf8Offset) -> Result<Utf16Offset, DocumentError> {
        utf8_to_utf16(&self.rope, offset)
    }

    /// Converts an exact UTF-16 code-unit boundary to a UTF-8 boundary.
    pub fn utf16_to_utf8(&self, offset: Utf16Offset) -> Result<Utf8Offset, DocumentError> {
        utf16_to_utf8(&self.rope, offset)
    }

    /// Returns the real line containing an exact UTF-8 byte boundary.
    pub fn utf8_to_line(&self, offset: Utf8Offset) -> Result<LineIndex, DocumentError> {
        utf8_to_line(&self.rope, offset)
    }

    /// Returns the real line containing a char boundary.
    pub fn char_to_line(&self, offset: CharOffset) -> Result<LineIndex, DocumentError> {
        char_to_line(&self.rope, offset)
    }

    /// Returns the UTF-8 byte offset at the start of a real line.
    pub fn line_start_utf8(&self, line: LineIndex) -> Result<Utf8Offset, DocumentError> {
        line_start_utf8(&self.rope, line)
    }

    /// Returns the char offset at the start of a real line.
    pub fn line_start_char(&self, line: LineIndex) -> Result<CharOffset, DocumentError> {
        line_start_char(&self.rope, line)
    }

    /// Returns a line's half-open UTF-8 span, including its line ending.
    pub fn line_span(&self, line: LineIndex) -> Result<SourceSpan, DocumentError> {
        line_span(&self.rope, line)
    }

    /// Returns a line's half-open UTF-8 span without LF, CRLF, or CR.
    pub fn line_content_span(&self, line: LineIndex) -> Result<SourceSpan, DocumentError> {
        line_content_span(&self.rope, line)
    }

    /// Replaces a UTF-8 span as the raw mutation foundation for Step 4C.
    ///
    /// This method is deliberately crate-private. It validates the complete
    /// operation, detects no-ops, prepares the next revision, and mutates a
    /// cloned rope before committing either all state or none of it.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "Step 4C will be the public mutation entry point")
    )]
    pub(crate) fn replace_primitive(
        &mut self,
        span: SourceSpan,
        replacement: &str,
    ) -> Result<PrimitiveEditOutcome, DocumentError> {
        let (start_char, end_char) = validate_span(&self.rope, span)?;
        let current =
            self.rope
                .get_slice(start_char..end_char)
                .ok_or(DocumentError::BackendInvariant {
                    operation: "read validated replacement span",
                })?;

        if current == replacement {
            return Ok(PrimitiveEditOutcome::unchanged(self.revision));
        }

        let before_revision = self.revision;
        let after_revision = before_revision.checked_next()?;
        let mut next_rope = self.rope.clone();

        map_backend(
            next_rope.try_remove(start_char..end_char),
            "remove validated replacement span",
        )?;
        map_backend(
            next_rope.try_insert(start_char, replacement),
            "insert replacement text",
        )?;

        self.rope = next_rope;
        self.revision = after_revision;

        Ok(PrimitiveEditOutcome::changed(
            before_revision,
            after_revision,
        ))
    }
}

/// An immutable, cheaply cloned view of document text at a fixed revision.
///
/// Snapshot construction clones Ropey's shared tree rather than materializing
/// a `String`. Later buffer edits use copy-on-write and cannot change an
/// existing snapshot.
#[derive(Clone)]
pub struct DocumentSnapshot {
    rope: Rope,
    revision: DocumentRevision,
    metadata: DocumentMetadata,
}

impl DocumentSnapshot {
    /// Reports whether the snapshot has no text bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// Returns the UTF-8 byte length captured by this snapshot.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Returns the char length captured by this snapshot.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.rope.len_chars()
    }

    /// Returns the UTF-16 code-unit length captured by this snapshot.
    #[must_use]
    pub fn len_utf16(&self) -> usize {
        self.rope.len_utf16_cu()
    }

    /// Returns the Ropey line count captured by this snapshot.
    #[must_use]
    pub fn len_lines(&self) -> usize {
        self.rope.len_lines()
    }

    /// Returns the revision captured by this snapshot.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    /// Returns the metadata captured by this snapshot.
    #[must_use]
    pub const fn metadata(&self) -> DocumentMetadata {
        self.metadata
    }

    /// Returns the preferred line ending captured by this snapshot.
    #[must_use]
    pub const fn preferred_line_ending(&self) -> LineEnding {
        self.metadata.preferred_line_ending()
    }

    /// Iterates over borrowed Ropey storage chunks without materializing the
    /// complete snapshot.
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.rope.chunks()
    }

    /// Allocates and returns all snapshot text.
    ///
    /// This is an explicit O(n) allocation boundary and is not suitable for
    /// per-keystroke, layout, or render paths.
    #[must_use]
    pub fn materialize_text(&self) -> String {
        materialize_rope(&self.rope)
    }

    /// Allocates the snapshot text in a half-open UTF-8 byte span.
    pub fn slice_to_string(&self, span: SourceSpan) -> Result<String, DocumentError> {
        slice_to_string(&self.rope, span)
    }

    /// Allocates one snapshot line, including its line ending when present.
    pub fn line_to_string(&self, line: LineIndex) -> Result<String, DocumentError> {
        let span = line_span(&self.rope, line)?;
        slice_to_string(&self.rope, span)
    }

    /// Converts an exact UTF-8 byte boundary to a char offset.
    pub fn utf8_to_char(&self, offset: Utf8Offset) -> Result<CharOffset, DocumentError> {
        utf8_to_char(&self.rope, offset)
    }

    /// Converts a char offset to its UTF-8 byte boundary.
    pub fn char_to_utf8(&self, offset: CharOffset) -> Result<Utf8Offset, DocumentError> {
        char_to_utf8(&self.rope, offset)
    }

    /// Converts a char offset to its UTF-16 code-unit boundary.
    pub fn char_to_utf16(&self, offset: CharOffset) -> Result<Utf16Offset, DocumentError> {
        char_to_utf16(&self.rope, offset)
    }

    /// Converts an exact UTF-16 code-unit boundary to a char offset.
    pub fn utf16_to_char(&self, offset: Utf16Offset) -> Result<CharOffset, DocumentError> {
        utf16_to_char(&self.rope, offset)
    }

    /// Converts an exact UTF-8 byte boundary to a UTF-16 boundary.
    pub fn utf8_to_utf16(&self, offset: Utf8Offset) -> Result<Utf16Offset, DocumentError> {
        utf8_to_utf16(&self.rope, offset)
    }

    /// Converts an exact UTF-16 code-unit boundary to a UTF-8 boundary.
    pub fn utf16_to_utf8(&self, offset: Utf16Offset) -> Result<Utf8Offset, DocumentError> {
        utf16_to_utf8(&self.rope, offset)
    }

    /// Returns the real line containing an exact UTF-8 byte boundary.
    pub fn utf8_to_line(&self, offset: Utf8Offset) -> Result<LineIndex, DocumentError> {
        utf8_to_line(&self.rope, offset)
    }

    /// Returns the real line containing a char boundary.
    pub fn char_to_line(&self, offset: CharOffset) -> Result<LineIndex, DocumentError> {
        char_to_line(&self.rope, offset)
    }

    /// Returns the UTF-8 byte offset at the start of a real line.
    pub fn line_start_utf8(&self, line: LineIndex) -> Result<Utf8Offset, DocumentError> {
        line_start_utf8(&self.rope, line)
    }

    /// Returns the char offset at the start of a real line.
    pub fn line_start_char(&self, line: LineIndex) -> Result<CharOffset, DocumentError> {
        line_start_char(&self.rope, line)
    }

    /// Returns a line's half-open UTF-8 span, including its line ending.
    pub fn line_span(&self, line: LineIndex) -> Result<SourceSpan, DocumentError> {
        line_span(&self.rope, line)
    }

    /// Returns a line's half-open UTF-8 span without LF, CRLF, or CR.
    pub fn line_content_span(&self, line: LineIndex) -> Result<SourceSpan, DocumentError> {
        line_content_span(&self.rope, line)
    }
}

fn map_backend<T>(result: ropey::Result<T>, operation: &'static str) -> Result<T, DocumentError> {
    result.map_err(|_| DocumentError::BackendInvariant { operation })
}

fn materialize_rope(rope: &Rope) -> String {
    let mut text = String::with_capacity(rope.len_bytes());
    for chunk in rope.chunks() {
        text.push_str(chunk);
    }
    text
}

fn materialize_slice(slice: RopeSlice<'_>) -> String {
    let mut text = String::with_capacity(slice.len_bytes());
    for chunk in slice.chunks() {
        text.push_str(chunk);
    }
    text
}

fn validate_span(rope: &Rope, span: SourceSpan) -> Result<(usize, usize), DocumentError> {
    if span.start() > span.end() {
        return Err(DocumentError::ReversedRange {
            start: span.start(),
            end: span.end(),
        });
    }

    let start = utf8_to_char(rope, span.start())?.get();
    let end = utf8_to_char(rope, span.end())?.get();
    Ok((start, end))
}

fn slice_to_string(rope: &Rope, span: SourceSpan) -> Result<String, DocumentError> {
    let (start, end) = validate_span(rope, span)?;
    let slice = rope
        .get_slice(start..end)
        .ok_or(DocumentError::BackendInvariant {
            operation: "read validated UTF-8 span",
        })?;
    Ok(materialize_slice(slice))
}

fn utf8_to_char(rope: &Rope, offset: Utf8Offset) -> Result<CharOffset, DocumentError> {
    let requested = offset.get();
    let length = rope.len_bytes();
    if requested > length {
        return Err(DocumentError::OffsetOutOfBounds {
            encoding: OffsetEncoding::Utf8,
            requested,
            length,
        });
    }

    let char_offset = map_backend(rope.try_byte_to_char(requested), "convert UTF-8 to char")?;
    let roundtrip = map_backend(
        rope.try_char_to_byte(char_offset),
        "validate UTF-8 boundary",
    )?;
    if roundtrip != requested {
        return Err(DocumentError::InvalidUtf8Boundary {
            requested,
            valid_length: length,
        });
    }

    Ok(CharOffset::new(char_offset))
}

fn char_to_utf8(rope: &Rope, offset: CharOffset) -> Result<Utf8Offset, DocumentError> {
    let requested = offset.get();
    let char_len = rope.len_chars();
    if requested > char_len {
        return Err(DocumentError::InvalidCharOffset {
            requested,
            char_len,
        });
    }

    let byte_offset = map_backend(rope.try_char_to_byte(requested), "convert char to UTF-8")?;
    Ok(Utf8Offset::new(byte_offset))
}

fn char_to_utf16(rope: &Rope, offset: CharOffset) -> Result<Utf16Offset, DocumentError> {
    let requested = offset.get();
    let char_len = rope.len_chars();
    if requested > char_len {
        return Err(DocumentError::InvalidCharOffset {
            requested,
            char_len,
        });
    }

    let utf16_offset = map_backend(
        rope.try_char_to_utf16_cu(requested),
        "convert char to UTF-16",
    )?;
    Ok(Utf16Offset::new(utf16_offset))
}

fn utf16_to_char(rope: &Rope, offset: Utf16Offset) -> Result<CharOffset, DocumentError> {
    let requested = offset.get();
    let length = rope.len_utf16_cu();
    if requested > length {
        return Err(DocumentError::OffsetOutOfBounds {
            encoding: OffsetEncoding::Utf16,
            requested,
            length,
        });
    }

    let char_offset = map_backend(
        rope.try_utf16_cu_to_char(requested),
        "convert UTF-16 to char",
    )?;
    let roundtrip = map_backend(
        rope.try_char_to_utf16_cu(char_offset),
        "validate UTF-16 boundary",
    )?;
    if roundtrip != requested {
        return Err(DocumentError::InvalidUtf16Boundary {
            requested,
            valid_length: length,
        });
    }

    Ok(CharOffset::new(char_offset))
}

fn utf8_to_utf16(rope: &Rope, offset: Utf8Offset) -> Result<Utf16Offset, DocumentError> {
    let char_offset = utf8_to_char(rope, offset)?;
    char_to_utf16(rope, char_offset)
}

fn utf16_to_utf8(rope: &Rope, offset: Utf16Offset) -> Result<Utf8Offset, DocumentError> {
    let char_offset = utf16_to_char(rope, offset)?;
    char_to_utf8(rope, char_offset)
}

fn utf8_to_line(rope: &Rope, offset: Utf8Offset) -> Result<LineIndex, DocumentError> {
    let char_offset = utf8_to_char(rope, offset)?;
    char_to_line(rope, char_offset)
}

fn char_to_line(rope: &Rope, offset: CharOffset) -> Result<LineIndex, DocumentError> {
    let requested = offset.get();
    let char_len = rope.len_chars();
    if requested > char_len {
        return Err(DocumentError::InvalidCharOffset {
            requested,
            char_len,
        });
    }

    let line = map_backend(rope.try_char_to_line(requested), "convert char to line")?;
    if line >= rope.len_lines() {
        return Err(DocumentError::BackendInvariant {
            operation: "map document position to a real line",
        });
    }
    Ok(LineIndex::new(line))
}

fn validate_line(rope: &Rope, line: LineIndex) -> Result<usize, DocumentError> {
    let requested = line.get();
    let line_count = rope.len_lines();
    if requested >= line_count {
        Err(DocumentError::InvalidLineIndex {
            requested,
            line_count,
        })
    } else {
        Ok(requested)
    }
}

fn line_start_utf8(rope: &Rope, line: LineIndex) -> Result<Utf8Offset, DocumentError> {
    let requested = validate_line(rope, line)?;
    let byte = map_backend(rope.try_line_to_byte(requested), "convert line to UTF-8")?;
    Ok(Utf8Offset::new(byte))
}

fn line_start_char(rope: &Rope, line: LineIndex) -> Result<CharOffset, DocumentError> {
    let requested = validate_line(rope, line)?;
    let char_offset = map_backend(rope.try_line_to_char(requested), "convert line to char")?;
    Ok(CharOffset::new(char_offset))
}

fn line_span(rope: &Rope, line: LineIndex) -> Result<SourceSpan, DocumentError> {
    let requested = validate_line(rope, line)?;
    let start = line_start_utf8(rope, line)?;
    let next = requested
        .checked_add(1)
        .ok_or(DocumentError::BackendInvariant {
            operation: "advance validated line index",
        })?;
    let end = if next < rope.len_lines() {
        Utf8Offset::new(map_backend(
            rope.try_line_to_byte(next),
            "find next line start",
        )?)
    } else {
        Utf8Offset::new(rope.len_bytes())
    };

    SourceSpan::try_new(start, end)
}

fn line_content_span(rope: &Rope, line: LineIndex) -> Result<SourceSpan, DocumentError> {
    let complete = line_span(rope, line)?;
    let start = complete.start().get();
    let mut content_end = complete.end().get();

    if content_end > start {
        let last_index = content_end
            .checked_sub(1)
            .ok_or(DocumentError::BackendInvariant {
                operation: "inspect line ending",
            })?;
        let last = rope
            .get_byte(last_index)
            .ok_or(DocumentError::BackendInvariant {
                operation: "read final line-ending byte",
            })?;

        if last == b'\n' {
            content_end = last_index;
            if content_end > start {
                let previous_index =
                    content_end
                        .checked_sub(1)
                        .ok_or(DocumentError::BackendInvariant {
                            operation: "inspect CRLF line ending",
                        })?;
                let previous =
                    rope.get_byte(previous_index)
                        .ok_or(DocumentError::BackendInvariant {
                            operation: "read CRLF prefix byte",
                        })?;
                if previous == b'\r' {
                    content_end = previous_index;
                }
            }
        } else if last == b'\r' {
            content_end = last_index;
        }
    }

    SourceSpan::try_new(complete.start(), Utf8Offset::new(content_end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::{TextEncoding, Utf8Bom};

    fn must_ok<T, E: core::fmt::Debug>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("expected success, got {error:?}"),
        }
    }

    fn span(start: usize, end: usize) -> SourceSpan {
        must_ok(SourceSpan::try_new(
            Utf8Offset::new(start),
            Utf8Offset::new(end),
        ))
    }

    fn replace(
        buffer: &mut DocumentBuffer,
        start: usize,
        end: usize,
        replacement: &str,
    ) -> PrimitiveEditOutcome {
        must_ok(buffer.replace_primitive(span(start, end), replacement))
    }

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn construction_preserves_text_and_reports_lengths() {
        let samples = [
            "",
            "abc",
            "中文",
            "😀",
            "🇨🇳",
            "👨‍👩‍👧‍👦",
            "é",
            "e\u{301}",
            "中文 English 😀",
            "a\r\nb\n",
            "\u{feff}content",
        ];

        for text in samples {
            let buffer = DocumentBuffer::from_text(text);
            assert_eq!(buffer.is_empty(), text.is_empty());
            assert_eq!(buffer.len_bytes(), text.len());
            assert_eq!(buffer.len_chars(), text.chars().count());
            assert_eq!(buffer.len_utf16(), text.encode_utf16().count());
            assert_eq!(buffer.materialize_text(), text);
            assert_eq!(buffer.chunks().collect::<String>(), text);
            assert_eq!(buffer.revision(), DocumentRevision::INITIAL);
        }
    }

    #[test]
    fn metadata_is_descriptive_and_never_normalizes_text() {
        let metadata =
            DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Present, LineEnding::CrLf);
        let text = "\u{feff}a\r\nb\rc\n";
        let buffer = DocumentBuffer::from_text_with_metadata(text, metadata);

        assert_eq!(buffer.metadata(), metadata);
        assert_eq!(buffer.preferred_line_ending(), LineEnding::CrLf);
        assert_eq!(buffer.materialize_text(), text);
    }

    #[test]
    fn every_legal_offset_roundtrips_for_representative_text() {
        let samples = [
            "",
            "abc",
            "中文",
            "😀",
            "🇨🇳",
            "👨‍👩‍👧‍👦",
            "é",
            "e\u{301}",
            "中文 English 😀",
        ];

        for text in samples {
            let buffer = DocumentBuffer::from_text(text);
            let mut utf16 = 0;

            for (char_index, (byte_index, character)) in text.char_indices().enumerate() {
                let byte = Utf8Offset::new(byte_index);
                let char_offset = CharOffset::new(char_index);
                let utf16_offset = Utf16Offset::new(utf16);

                assert_eq!(must_ok(buffer.utf8_to_char(byte)), char_offset);
                assert_eq!(must_ok(buffer.char_to_utf8(char_offset)), byte);
                assert_eq!(must_ok(buffer.char_to_utf16(char_offset)), utf16_offset);
                assert_eq!(must_ok(buffer.utf16_to_char(utf16_offset)), char_offset);
                assert_eq!(must_ok(buffer.utf8_to_utf16(byte)), utf16_offset);
                assert_eq!(must_ok(buffer.utf16_to_utf8(utf16_offset)), byte);

                utf16 += character.len_utf16();
            }

            let end_char = CharOffset::new(text.chars().count());
            let end_utf8 = Utf8Offset::new(text.len());
            let end_utf16 = Utf16Offset::new(text.encode_utf16().count());
            assert_eq!(must_ok(buffer.utf8_to_char(end_utf8)), end_char);
            assert_eq!(must_ok(buffer.char_to_utf8(end_char)), end_utf8);
            assert_eq!(must_ok(buffer.char_to_utf16(end_char)), end_utf16);
            assert_eq!(must_ok(buffer.utf16_to_char(end_utf16)), end_char);
            assert_eq!(must_ok(buffer.utf8_to_utf16(end_utf8)), end_utf16);
            assert_eq!(must_ok(buffer.utf16_to_utf8(end_utf16)), end_utf8);
        }
    }

    #[test]
    fn invalid_utf8_utf16_char_and_line_offsets_are_rejected() {
        let buffer = DocumentBuffer::from_text("中😀");

        for invalid_byte in [1, 2, 4, 5, 6] {
            assert!(matches!(
                buffer.utf8_to_char(Utf8Offset::new(invalid_byte)),
                Err(DocumentError::InvalidUtf8Boundary {
                    requested,
                    valid_length: 7
                }) if requested == invalid_byte
            ));
        }

        assert!(matches!(
            buffer.utf16_to_char(Utf16Offset::new(2)),
            Err(DocumentError::InvalidUtf16Boundary {
                requested: 2,
                valid_length: 3
            })
        ));
        assert!(matches!(
            buffer.utf8_to_char(Utf8Offset::new(8)),
            Err(DocumentError::OffsetOutOfBounds {
                encoding: OffsetEncoding::Utf8,
                requested: 8,
                length: 7
            })
        ));
        assert!(matches!(
            buffer.utf16_to_char(Utf16Offset::new(4)),
            Err(DocumentError::OffsetOutOfBounds {
                encoding: OffsetEncoding::Utf16,
                requested: 4,
                length: 3
            })
        ));
        assert!(matches!(
            buffer.char_to_utf8(CharOffset::new(3)),
            Err(DocumentError::InvalidCharOffset {
                requested: 3,
                char_len: 2
            })
        ));
        assert!(matches!(
            buffer.line_start_utf8(LineIndex::new(buffer.len_lines())),
            Err(DocumentError::InvalidLineIndex {
                requested: 1,
                line_count: 1
            })
        ));
    }

    #[test]
    fn slicing_requires_ordered_exact_utf8_boundaries() {
        let buffer = DocumentBuffer::from_text("a中文😀z");

        assert_eq!(must_ok(buffer.slice_to_string(span(1, 7))), "中文");
        assert_eq!(must_ok(buffer.slice_to_string(span(7, 11))), "😀");
        assert!(matches!(
            buffer.slice_to_string(span(2, 7)),
            Err(DocumentError::InvalidUtf8Boundary { requested: 2, .. })
        ));
        assert!(matches!(
            buffer.slice_to_string(span(0, 13)),
            Err(DocumentError::OffsetOutOfBounds {
                encoding: OffsetEncoding::Utf8,
                requested: 13,
                length: 12
            })
        ));
        assert!(matches!(
            SourceSpan::try_new(Utf8Offset::new(2), Utf8Offset::new(1)),
            Err(DocumentError::ReversedRange { .. })
        ));
    }

    #[test]
    fn line_endings_and_last_empty_line_follow_markdown_policy() {
        let cases: [(&str, &[(&str, &str)]); 11] = [
            ("a\nb", &[("a\n", "a"), ("b", "b")]),
            ("a\r\nb", &[("a\r\n", "a"), ("b", "b")]),
            ("a\rb", &[("a\r", "a"), ("b", "b")]),
            ("a\n", &[("a\n", "a"), ("", "")]),
            ("a\r\n", &[("a\r\n", "a"), ("", "")]),
            ("a\r", &[("a\r", "a"), ("", "")]),
            ("", &[("", "")]),
            ("\n", &[("\n", ""), ("", "")]),
            ("\r\n", &[("\r\n", ""), ("", "")]),
            ("\r", &[("\r", ""), ("", "")]),
            (
                "mixed\r\nline\nend",
                &[("mixed\r\n", "mixed"), ("line\n", "line"), ("end", "end")],
            ),
        ];

        for (text, expected_lines) in cases {
            let buffer = DocumentBuffer::from_text(text);
            assert_eq!(buffer.len_lines(), expected_lines.len(), "text: {text:?}");

            for (index, (with_ending, content)) in expected_lines.iter().enumerate() {
                let line = LineIndex::new(index);
                assert_eq!(must_ok(buffer.line_to_string(line)), *with_ending);
                let content_span = must_ok(buffer.line_content_span(line));
                assert_eq!(must_ok(buffer.slice_to_string(content_span)), *content);
                assert_eq!(
                    must_ok(buffer.line_start_utf8(line)),
                    must_ok(buffer.char_to_utf8(must_ok(buffer.line_start_char(line))))
                );
            }

            assert!(matches!(
                buffer.line_span(LineIndex::new(expected_lines.len())),
                Err(DocumentError::InvalidLineIndex { .. })
            ));
        }
    }

    #[test]
    fn unicode_line_separator_is_not_a_markdown_line_ending() {
        let text = "a\u{2028}b\u{2029}c";
        let buffer = DocumentBuffer::from_text(text);

        assert_eq!(buffer.len_lines(), 1);
        assert_eq!(must_ok(buffer.line_to_string(LineIndex::new(0))), text);
        assert_eq!(
            must_ok(buffer.line_content_span(LineIndex::new(0))),
            span(0, text.len())
        );
    }

    #[test]
    fn document_positions_map_to_lines_without_fabricating_line_indices() {
        let buffer = DocumentBuffer::from_text("a\r\nb\n");
        let expectations = [(0, 0), (1, 0), (2, 0), (3, 1), (4, 1), (5, 2)];

        for (byte, expected_line) in expectations {
            assert_eq!(
                must_ok(buffer.utf8_to_line(Utf8Offset::new(byte))),
                LineIndex::new(expected_line)
            );
        }

        assert_eq!(buffer.len_lines(), 3);
        assert_eq!(must_ok(buffer.line_start_utf8(LineIndex::new(2))).get(), 5);
        assert_eq!(buffer.len_bytes(), 5);
        assert!(matches!(
            buffer.line_start_utf8(LineIndex::new(3)),
            Err(DocumentError::InvalidLineIndex { .. })
        ));
    }

    #[test]
    fn primitive_insert_delete_and_replace_are_precise() {
        let mut start = DocumentBuffer::from_text("bc");
        let first = replace(&mut start, 0, 0, "a");
        assert!(first.is_changed());
        assert_eq!(start.materialize_text(), "abc");

        let second = replace(&mut start, 1, 1, "中");
        assert_eq!(start.materialize_text(), "a中bc");
        assert_eq!(second.before_revision().get(), 1);
        assert_eq!(second.after_revision().get(), 2);

        let end = start.len_bytes();
        replace(&mut start, end, end, "😀");
        assert_eq!(start.materialize_text(), "a中bc😀");

        let mut delete = DocumentBuffer::from_text("a中文b");
        replace(&mut delete, 1, 7, "");
        assert_eq!(delete.materialize_text(), "ab");

        let mut replace_ascii = DocumentBuffer::from_text("hello world");
        replace(&mut replace_ascii, 6, 11, "Umark");
        assert_eq!(replace_ascii.materialize_text(), "hello Umark");

        let mut replace_unicode = DocumentBuffer::from_text("a中文😀z");
        replace(&mut replace_unicode, 1, 7, "汉字");
        assert_eq!(replace_unicode.materialize_text(), "a汉字😀z");
        replace(&mut replace_unicode, 7, 11, "🙂");
        assert_eq!(replace_unicode.materialize_text(), "a汉字🙂z");
    }

    #[test]
    fn primitive_edit_preserves_untouched_crlf_bytes() {
        let mut buffer = DocumentBuffer::from_text("first\r\nsecond\r\nthird");
        replace(&mut buffer, 7, 13, "middle");

        assert_eq!(buffer.materialize_text(), "first\r\nmiddle\r\nthird");
        assert_eq!(buffer.len_lines(), 3);
        assert_eq!(
            must_ok(buffer.line_to_string(LineIndex::new(0))),
            "first\r\n"
        );
        assert_eq!(
            must_ok(buffer.line_to_string(LineIndex::new(1))),
            "middle\r\n"
        );
    }

    #[test]
    fn primitive_no_ops_do_not_increment_revision() {
        let mut buffer = DocumentBuffer::from_text("中文😀");
        let document_end = buffer.len_bytes();
        let same = replace(&mut buffer, 0, document_end, "中文😀");
        assert!(!same.is_changed());
        assert_eq!(same.before_revision(), DocumentRevision::INITIAL);
        assert_eq!(same.after_revision(), DocumentRevision::INITIAL);

        let empty = replace(&mut buffer, 0, 0, "");
        assert!(!empty.is_changed());
        assert_eq!(buffer.revision(), DocumentRevision::INITIAL);
        assert_eq!(buffer.materialize_text(), "中文😀");
    }

    #[test]
    fn invalid_and_exhausted_primitive_edits_are_atomic() {
        let mut invalid = DocumentBuffer::from_text("中😀");
        let before = invalid.materialize_text();
        let before_revision = invalid.revision();
        let result = invalid.replace_primitive(span(1, 3), "x");

        assert!(matches!(
            result,
            Err(DocumentError::InvalidUtf8Boundary { requested: 1, .. })
        ));
        assert_eq!(invalid.materialize_text(), before);
        assert_eq!(invalid.revision(), before_revision);

        let mut exhausted = DocumentBuffer::from_text("abc");
        exhausted.revision = DocumentRevision(u64::MAX);
        let no_op = must_ok(exhausted.replace_primitive(span(0, 3), "abc"));
        assert!(!no_op.is_changed());
        assert_eq!(no_op.after_revision().get(), u64::MAX);

        let result = exhausted.replace_primitive(span(0, 1), "z");
        assert_eq!(
            result,
            Err(DocumentError::RevisionExhausted { current: u64::MAX })
        );
        assert_eq!(exhausted.materialize_text(), "abc");
        assert_eq!(exhausted.revision().get(), u64::MAX);
    }

    #[test]
    fn snapshot_shares_then_isolates_storage_and_revision() {
        assert_send_sync::<DocumentSnapshot>();

        let mut buffer = DocumentBuffer::from_text("before\r\n中文😀");
        let snapshot = buffer.snapshot();
        let snapshot_clone = snapshot.clone();
        assert!(buffer.rope.is_instance(&snapshot.rope));
        assert!(snapshot.rope.is_instance(&snapshot_clone.rope));
        assert_eq!(snapshot.revision(), DocumentRevision::INITIAL);

        replace(&mut buffer, 0, 6, "after");

        assert_eq!(buffer.materialize_text(), "after\r\n中文😀");
        assert_eq!(buffer.revision().get(), 1);
        assert_eq!(snapshot.materialize_text(), "before\r\n中文😀");
        assert_eq!(snapshot.revision(), DocumentRevision::INITIAL);
        assert!(!buffer.rope.is_instance(&snapshot.rope));
        assert_eq!(snapshot.len_bytes(), "before\r\n中文😀".len());
        assert_eq!(
            must_ok(snapshot.utf8_to_utf16(Utf8Offset::new(snapshot.len_bytes()))).get(),
            "before\r\n中文😀".encode_utf16().count()
        );
        assert_eq!(
            must_ok(snapshot.line_to_string(LineIndex::new(0))),
            "before\r\n"
        );
        assert_eq!(snapshot.chunks().collect::<String>(), "before\r\n中文😀");
    }

    #[test]
    fn constructs_and_queries_one_megabyte_document() {
        const ONE_MIB: usize = 1024 * 1024;
        let text = "a".repeat(ONE_MIB);
        let buffer = DocumentBuffer::from_text(&text);
        drop(text);

        assert_eq!(buffer.len_bytes(), ONE_MIB);
        assert_eq!(buffer.len_chars(), ONE_MIB);
        assert_eq!(buffer.len_utf16(), ONE_MIB);
        assert_eq!(buffer.len_lines(), 1);
        assert_eq!(
            must_ok(buffer.utf8_to_char(Utf8Offset::new(ONE_MIB))),
            CharOffset::new(ONE_MIB)
        );
    }

    #[test]
    fn ten_megabyte_document_supports_conversion_edit_snapshot_and_lines() {
        const TEN_MIB: usize = 10 * 1024 * 1024;
        const UNIT: &str = "0123456789abcdef😀\r\n";
        let repeat_count = (TEN_MIB / UNIT.len()) + 1;
        let text = UNIT.repeat(repeat_count);
        let expected_len = text.len();
        let chars_per_unit = UNIT.chars().count();
        let utf16_per_unit = UNIT.encode_utf16().count();
        let middle_unit = repeat_count / 2;
        let middle_byte = middle_unit * UNIT.len();
        let middle_char = middle_unit * chars_per_unit;
        let middle_utf16 = middle_unit * utf16_per_unit;
        let mut buffer = DocumentBuffer::from_text(&text);
        drop(text);

        assert!(buffer.len_bytes() >= TEN_MIB);
        assert_eq!(buffer.len_bytes(), expected_len);
        assert_eq!(
            must_ok(buffer.utf8_to_char(Utf8Offset::new(middle_byte))).get(),
            middle_char
        );
        assert_eq!(
            must_ok(buffer.utf8_to_utf16(Utf8Offset::new(middle_byte))).get(),
            middle_utf16
        );
        assert_eq!(
            must_ok(buffer.utf8_to_line(Utf8Offset::new(middle_byte))).get(),
            middle_unit
        );
        assert_eq!(
            must_ok(buffer.line_start_utf8(LineIndex::new(middle_unit))).get(),
            middle_byte
        );

        let snapshot = buffer.snapshot();
        assert!(buffer.rope.is_instance(&snapshot.rope));
        let outcome = replace(&mut buffer, middle_byte, middle_byte, "中");
        assert!(outcome.is_changed());
        assert_eq!(buffer.len_bytes(), expected_len + "中".len());
        assert_eq!(snapshot.len_bytes(), expected_len);
        assert_eq!(snapshot.revision(), DocumentRevision::INITIAL);
        assert_eq!(buffer.revision().get(), 1);
        assert!(!buffer.rope.is_instance(&snapshot.rope));
        assert_eq!(
            must_ok(buffer.slice_to_string(span(middle_byte, middle_byte + "中".len()))),
            "中"
        );
    }
}
