//! Grapheme-boundary engine over committed document storage.
//!
//! Extended Grapheme Cluster boundaries are resolved with
//! `unicode_segmentation::GraphemeCursor` fed by the document's O(log N)
//! chunk API. The engine never materializes the document, never silently
//! clips an invalid offset, treats CRLF as one cluster (per UAX #29), and
//! works identically across chunk boundaries.

use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete, UnicodeSegmentation as _};

use umark_document::{DocumentError, DocumentSnapshot, SourceSpan, Utf8Offset};

/// A failure while resolving a boundary or word segment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BoundaryError {
    /// The document rejected an offset.
    Document(DocumentError),
    /// The cursor demanded context that storage could not provide.
    ///
    /// `GraphemeIncomplete` is not `Clone`, so the variant stores its
    /// formatted description; every incomplete state is a storage-contract
    /// bug and is reported, never silently retried forever.
    Incomplete(String),
}

impl std::fmt::Display for BoundaryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Document(error) => error.fmt(formatter),
            Self::Incomplete(error) => write!(formatter, "grapheme context unavailable: {error}"),
        }
    }
}

impl std::error::Error for BoundaryError {}

impl From<DocumentError> for BoundaryError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

impl From<GraphemeIncomplete> for BoundaryError {
    fn from(error: GraphemeIncomplete) -> Self {
        Self::Incomplete(format!("{error:?}"))
    }
}

/// Resolves grapheme and word boundaries against one snapshot.
pub struct GraphemeEngine<'a> {
    snapshot: &'a DocumentSnapshot,
}

impl<'a> GraphemeEngine<'a> {
    /// Binds the engine to one committed (or explicitly accepted) snapshot.
    #[must_use]
    pub fn new(snapshot: &'a DocumentSnapshot) -> Self {
        Self { snapshot }
    }

    fn len(&self) -> usize {
        self.snapshot.len_bytes()
    }

    /// Snaps forward to the next UTF-8 character (scalar) boundary at or
    /// after `offset`. Scalars never span storage chunks, so the scan is
    /// local to one chunk.
    fn snap_forward_to_scalar(&self, offset: Utf8Offset) -> Result<Utf8Offset, BoundaryError> {
        let mut probe = offset;
        loop {
            let (chunk, chunk_start) = self.snapshot.chunk_at_utf8(probe)?;
            let local_end = chunk.len();
            let mut local = probe.get().saturating_sub(chunk_start.get());
            while local < local_end && !chunk.is_char_boundary(local) {
                local += 1;
            }
            if local < local_end {
                return Ok(Utf8Offset::new(chunk_start.get() + local));
            }
            // The boundary may sit exactly at the next chunk start.
            probe = Utf8Offset::new(chunk_start.get() + local_end);
            if probe.get() >= self.len() {
                return Ok(Utf8Offset::new(self.len()));
            }
        }
    }

    /// Snaps backward to the previous UTF-8 character (scalar) boundary at
    /// or before `offset`.
    fn snap_backward_to_scalar(&self, offset: Utf8Offset) -> Result<Utf8Offset, BoundaryError> {
        let (chunk, chunk_start) = self.snapshot.chunk_at_utf8(offset)?;
        let mut local = offset.get().saturating_sub(chunk_start.get());
        while local > 0 && !chunk.is_char_boundary(local) {
            local -= 1;
        }
        Ok(Utf8Offset::new(chunk_start.get() + local))
    }

    /// Reports whether `offset` is a UTF-8 character (scalar) boundary.
    fn is_scalar_boundary(&self, offset: Utf8Offset) -> Result<bool, BoundaryError> {
        Ok(self.snap_forward_to_scalar(offset)?.get() == offset.get())
    }

    /// Returns the next grapheme boundary at or after `offset`, or `None` at
    /// the document end.
    pub fn next_boundary(&self, offset: Utf8Offset) -> Result<Option<Utf8Offset>, BoundaryError> {
        let offset = self.snap_forward_to_scalar(offset)?;
        let start = offset.get();
        let len = self.len();
        if start >= len {
            return Ok(None);
        }
        let mut cursor = GraphemeCursor::new(start, len, true);
        let (mut chunk, mut chunk_start) = self.snapshot.chunk_at_utf8(offset)?;
        loop {
            match cursor.next_boundary(chunk, chunk_start.get()) {
                Ok(Some(boundary)) => return Ok(Some(Utf8Offset::new(boundary))),
                Ok(None) => return Ok(None),
                Err(GraphemeIncomplete::PreContext(context_end)) => {
                    let (context, context_start) = self
                        .snapshot
                        .chunk_at_utf8(Utf8Offset::new(context_end.saturating_sub(1)))?;
                    cursor.provide_context(context, context_start.get());
                }
                Err(GraphemeIncomplete::NextChunk) => {
                    let next_start = Utf8Offset::new(chunk_start.get() + chunk.len());
                    match self.snapshot.chunk_beginning_at_utf8(next_start) {
                        Some((next, next_offset)) => {
                            chunk = next;
                            chunk_start = next_offset;
                        }
                        None => return Ok(Some(Utf8Offset::new(len))),
                    }
                }
                Err(incomplete) => return Err(BoundaryError::from(incomplete)),
            }
        }
    }

    /// Returns the previous grapheme boundary at or before `offset`, or
    /// `None` at the document start.
    pub fn prev_boundary(&self, offset: Utf8Offset) -> Result<Option<Utf8Offset>, BoundaryError> {
        let offset = self.snap_backward_to_scalar(offset)?;
        let start = offset.get();
        let len = self.len();
        if start == 0 {
            return Ok(None);
        }
        if start > len {
            return Err(DocumentError::OffsetOutOfBounds {
                encoding: umark_document::OffsetEncoding::Utf8,
                requested: start,
                length: len,
            }
            .into());
        }
        let mut cursor = GraphemeCursor::new(start, len, true);
        let (chunk, chunk_start) = self.snapshot.chunk_at_utf8(offset)?;
        loop {
            match cursor.prev_boundary(chunk, chunk_start.get()) {
                Ok(Some(boundary)) => return Ok(Some(Utf8Offset::new(boundary))),
                Ok(None) => return Ok(None),
                Err(GraphemeIncomplete::PreContext(context_end)) => {
                    if context_end == 0 {
                        return Ok(Some(Utf8Offset::new(0)));
                    }
                    let (context, context_start) = self
                        .snapshot
                        .chunk_at_utf8(Utf8Offset::new(context_end - 1))?;
                    cursor.provide_context(context, context_start.get());
                }
                Err(incomplete) => return Err(BoundaryError::from(incomplete)),
            }
        }
    }

    /// Reports whether `offset` is a valid grapheme boundary.
    pub fn is_boundary(&self, offset: Utf8Offset) -> Result<bool, BoundaryError> {
        let start = offset.get();
        let len = self.len();
        if start == 0 || start >= len {
            return Ok(true);
        }
        if !self.is_scalar_boundary(offset)? {
            return Ok(false);
        }
        let mut cursor = GraphemeCursor::new(start, len, true);
        let (chunk, chunk_start) = self.snapshot.chunk_at_utf8(offset)?;
        loop {
            match cursor.is_boundary(chunk, chunk_start.get()) {
                Ok(result) => return Ok(result),
                Err(GraphemeIncomplete::PreContext(context_end)) => {
                    let (context, context_start) = self
                        .snapshot
                        .chunk_at_utf8(Utf8Offset::new(context_end.saturating_sub(1)))?;
                    cursor.provide_context(context, context_start.get());
                }
                Err(incomplete) => return Err(BoundaryError::from(incomplete)),
            }
        }
    }

    /// Returns the largest grapheme boundary at or before `offset`.
    ///
    /// Offsets inside a multi-byte scalar resolve to that scalar's cluster
    /// edge, never into the middle of a cluster.
    pub fn boundary_at_or_before(&self, offset: Utf8Offset) -> Result<Utf8Offset, BoundaryError> {
        let snapped = self.snap_backward_to_scalar(offset)?;
        if snapped.get() == 0 || self.is_boundary(snapped)? {
            return Ok(snapped);
        }
        Ok(self.prev_boundary(snapped)?.unwrap_or(Utf8Offset::new(0)))
    }

    /// Returns the smallest grapheme boundary at or after `offset`.
    pub fn boundary_at_or_after(&self, offset: Utf8Offset) -> Result<Utf8Offset, BoundaryError> {
        let snapped = self.snap_forward_to_scalar(offset)?;
        let len = self.len();
        if snapped.get() >= len || self.is_boundary(snapped)? {
            return Ok(snapped);
        }
        Ok(self.next_boundary(snapped)?.unwrap_or(Utf8Offset::new(len)))
    }

    /// Expands `span` outward so both edges sit on grapheme boundaries.
    ///
    /// A collapsed span at a non-boundary expands to the cluster containing
    /// that byte. Invalid interior offsets fail instead of being clipped.
    pub fn expand_span_to_graphemes(&self, span: SourceSpan) -> Result<SourceSpan, BoundaryError> {
        let start = self.boundary_at_or_before(span.start())?;
        let mut end = self.boundary_at_or_after(span.end())?;
        if end.get() <= start.get() {
            // A collapsed span on a boundary expands to the cluster that
            // starts there.
            end = self
                .next_boundary(end)?
                .unwrap_or(Utf8Offset::new(self.len()));
        }
        Ok(SourceSpan::try_new(start, end)?)
    }

    /// Returns the grapheme cluster containing `offset`.
    pub fn cluster_at(&self, offset: Utf8Offset) -> Result<SourceSpan, BoundaryError> {
        self.expand_span_to_graphemes(SourceSpan::empty_at(offset))
    }

    /// Returns the previous word-movement boundary before `offset`.
    ///
    /// Policy: UAX #29 segments define words; consecutive whitespace forms
    /// one transparent segment that movement skips over; punctuation is its
    /// own stop; CJK ideographs segment per character (plain UAX #29). The
    /// scan window grows until a stop is provably found or the document
    /// starts.
    pub fn word_prev_boundary(&self, offset: Utf8Offset) -> Result<Utf8Offset, BoundaryError> {
        let start = offset.get();
        if start == 0 {
            return Ok(Utf8Offset::new(0));
        }
        let mut window_start = start.saturating_sub(INITIAL_WORD_WINDOW);
        loop {
            let span = SourceSpan::try_new(Utf8Offset::new(window_start), offset)?;
            let text = self.snapshot.slice_to_string(span)?;
            let mut candidate = None;
            for (index, segment) in text.split_word_bound_indices() {
                let segment_start = window_start + index;
                if segment_start >= start {
                    break;
                }
                if !segment.chars().all(char::is_whitespace) {
                    // A significant segment truncated by the window edge has
                    // no trustworthy start yet; widen and rescan.
                    if segment_start == window_start && window_start > 0 {
                        break;
                    }
                    candidate = Some(segment_start);
                }
            }
            match candidate {
                Some(boundary) => return Ok(Utf8Offset::new(boundary)),
                None if window_start == 0 => return Ok(Utf8Offset::new(0)),
                None => window_start = window_start.saturating_sub(INITIAL_WORD_WINDOW),
            }
            if candidate.is_none() && window_start > 0 {
                continue;
            }
        }
    }

    /// Returns the next word-movement boundary after `offset`.
    ///
    /// Mirrors [`Self::word_prev_boundary`]: whitespace runs are transparent,
    /// punctuation stops, and the scan window grows on demand.
    pub fn word_next_boundary(&self, offset: Utf8Offset) -> Result<Utf8Offset, BoundaryError> {
        let start = offset.get();
        let len = self.len();
        if start >= len {
            return Ok(Utf8Offset::new(len));
        }
        let mut window_end = len.min(start + INITIAL_WORD_WINDOW);
        loop {
            let span = SourceSpan::try_new(offset, Utf8Offset::new(window_end))?;
            let text = self.snapshot.slice_to_string(span)?;
            let mut candidate = None;
            for (index, segment) in text.split_word_bound_indices() {
                let boundary = start + index + segment.len();
                if boundary <= start {
                    continue;
                }
                if segment.chars().all(char::is_whitespace) {
                    continue;
                }
                if boundary == window_end && window_end < len {
                    // The segment may extend beyond the window; widen first.
                    candidate = None;
                    break;
                }
                candidate = Some(boundary);
                break;
            }
            match candidate {
                Some(boundary) => return Ok(Utf8Offset::new(boundary)),
                None if window_end == len => return Ok(Utf8Offset::new(len)),
                None => window_end = len.min(window_end + INITIAL_WORD_WINDOW),
            }
        }
    }

    /// Returns the raw UAX-#29 word segment containing `offset` — the
    /// double-click target, including whitespace and punctuation segments.
    pub fn word_span_at(&self, offset: Utf8Offset) -> Result<SourceSpan, BoundaryError> {
        let point = offset.get();
        let len = self.len();
        if point >= len {
            return Ok(SourceSpan::empty_at(Utf8Offset::new(len)));
        }
        let mut window_start = point.saturating_sub(INITIAL_WORD_WINDOW);
        let mut window_end = len.min(point + INITIAL_WORD_WINDOW);
        loop {
            let span =
                SourceSpan::try_new(Utf8Offset::new(window_start), Utf8Offset::new(window_end))?;
            let text = self.snapshot.slice_to_string(span)?;
            for (index, segment) in text.split_word_bound_indices() {
                let segment_start = window_start + index;
                let segment_end = segment_start + segment.len();
                if segment_start <= point && point < segment_end {
                    return SourceSpan::try_new(
                        Utf8Offset::new(segment_start),
                        Utf8Offset::new(segment_end),
                    )
                    .map_err(BoundaryError::from);
                }
            }
            let can_grow_left = window_start > 0;
            let can_grow_right = window_end < len;
            if !can_grow_left && !can_grow_right {
                return Ok(SourceSpan::empty_at(offset));
            }
            window_start = window_start.saturating_sub(INITIAL_WORD_WINDOW);
            window_end = len.min(window_end + INITIAL_WORD_WINDOW);
        }
    }
}

/// Initial bounded context window for word searches; grows on demand.
const INITIAL_WORD_WINDOW: usize = 2048;

#[cfg(test)]
mod tests {
    use umark_document::DocumentBuffer;

    use super::{GraphemeEngine, SourceSpan, Utf8Offset};

    fn must<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{context}: {error}"),
        }
    }

    // Bindings expand in the caller's scope so borrows outlive the engine.
    macro_rules! engine_for {
        ($engine:ident, $text:expr) => {
            let _buffer = DocumentBuffer::from_text($text);
            let _snapshot = _buffer.snapshot();
            let $engine = GraphemeEngine::new(&_snapshot);
        };
    }

    #[test]
    fn ascii_boundaries_are_per_scalar() {
        engine_for!(engine, "abc");
        assert_eq!(
            must(engine.next_boundary(Utf8Offset::new(0)), "next_boundary"),
            Some(Utf8Offset::new(1))
        );
        assert_eq!(
            must(engine.prev_boundary(Utf8Offset::new(2)), "prev_boundary"),
            Some(Utf8Offset::new(1))
        );
        assert!(must(engine.is_boundary(Utf8Offset::new(1)), "is_boundary"));
        assert_eq!(
            must(engine.next_boundary(Utf8Offset::new(3)), "next_boundary"),
            None,
            "document end has no next boundary"
        );
    }

    #[test]
    fn emoji_is_one_cluster_and_crlf_is_one_cluster() {
        engine_for!(engine, "a😀b\r\nc");
        // 😀 spans bytes 1..5.
        assert!(!must(engine.is_boundary(Utf8Offset::new(2)), "is_boundary"));
        assert_eq!(
            must(engine.cluster_at(Utf8Offset::new(2)), "cluster_at"),
            must(
                SourceSpan::try_new(Utf8Offset::new(1), Utf8Offset::new(5)),
                "span"
            )
        );
        // CRLF spans bytes 6..8 as a single cluster.
        assert_eq!(
            must(engine.cluster_at(Utf8Offset::new(7)), "cluster_at"),
            must(
                SourceSpan::try_new(Utf8Offset::new(6), Utf8Offset::new(8)),
                "span"
            )
        );
    }

    #[test]
    fn zwj_family_is_one_cluster() {
        engine_for!(engine, "x👨‍👩‍👧‍👦y");
        let family = must(engine.cluster_at(Utf8Offset::new(2)), "cluster_at");
        assert_eq!(family.start().get(), 1);
        assert_eq!(family.end().get(), 1 + 25, "ZWJ family is 25 UTF-8 bytes");
    }

    #[test]
    fn combining_and_flag_sequences_stay_whole() {
        engine_for!(engine, "é🇨🇳end");
        let acute = must(engine.cluster_at(Utf8Offset::new(1)), "cluster_at");
        assert_eq!(
            acute,
            must(
                SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(3)),
                "span"
            )
        );
        let flag = must(engine.cluster_at(Utf8Offset::new(4)), "cluster_at");
        assert_eq!(
            flag,
            must(
                SourceSpan::try_new(Utf8Offset::new(3), Utf8Offset::new(11)),
                "span"
            )
        );
    }

    #[test]
    fn expand_span_pulls_edges_onto_boundaries() {
        engine_for!(engine, "a😀b");
        let inner = must(
            SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(3)),
            "span",
        );
        let expanded = must(
            engine.expand_span_to_graphemes(inner),
            "expand_span_to_graphemes",
        );
        assert_eq!(expanded.start().get(), 0);
        assert_eq!(expanded.end().get(), 5);
    }

    #[test]
    fn word_movement_skips_whitespace_runs_and_stops_on_punctuation() {
        engine_for!(engine, "hello,   world");
        // Option+Left from the end lands at the start of "world".
        assert_eq!(
            must(engine.word_prev_boundary(Utf8Offset::new(14)), "p14").get(),
            9
        );
        // Option+Right from "hello" start stops at the comma (own stop).
        assert_eq!(
            must(engine.word_next_boundary(Utf8Offset::new(0)), "n0").get(),
            5
        );
        // The comma ends at 6; from there the whitespace run is transparent.
        assert_eq!(
            must(engine.word_next_boundary(Utf8Offset::new(5)), "n5").get(),
            6
        );
        assert_eq!(
            must(engine.word_next_boundary(Utf8Offset::new(6)), "n6").get(),
            14
        );
        // From inside the whitespace run, Option+Left jumps over the run.
        assert_eq!(
            must(engine.word_prev_boundary(Utf8Offset::new(7)), "p7").get(),
            5
        );
        assert_eq!(
            must(engine.word_prev_boundary(Utf8Offset::new(0)), "p0").get(),
            0
        );
        assert_eq!(
            must(engine.word_next_boundary(Utf8Offset::new(14)), "n14").get(),
            14
        );
    }

    #[test]
    fn word_span_selects_the_double_click_target() {
        engine_for!(engine, "\u{4e2d}\u{6587} and code");
        // Plain UAX #29 segments CJK ideographs per character; documented.
        let first_han = must(engine.word_span_at(Utf8Offset::new(0)), "han0");
        assert_eq!(first_han.start().get(), 0);
        assert_eq!(first_han.end().get(), 3);
        let second_han = must(engine.word_span_at(Utf8Offset::new(4)), "han1");
        assert_eq!(second_han.start().get(), 3);
        assert_eq!(second_han.end().get(), 6);
        let latin = must(engine.word_span_at(Utf8Offset::new(8)), "latin");
        assert_eq!(latin.start().get(), 7);
        assert_eq!(latin.end().get(), 10);
    }
}
