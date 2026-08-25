//! Grapheme-safe cursor helpers bounded to one projected editable block.

use umark_document::{SourceSpan, Utf8Offset};
use unicode_segmentation::UnicodeSegmentation as _;

/// Failure while resolving a cursor boundary against a projected fragment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CursorError {
    /// Fragment bytes do not exactly correspond to the supplied source span.
    FragmentLengthMismatch {
        /// UTF-8 bytes in the fragment.
        fragment_len: usize,
        /// UTF-8 bytes in the source span.
        span_len: usize,
    },
    /// Requested source offset is outside the fragment.
    OutsideFragment {
        /// Requested source position.
        requested: Utf8Offset,
        /// Exact fragment source span.
        span: SourceSpan,
    },
    /// Requested position lies inside a UTF-8 scalar or grapheme.
    InvalidGraphemeBoundary {
        /// Requested source position.
        requested: Utf8Offset,
    },
}

impl core::fmt::Display for CursorError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::FragmentLengthMismatch {
                fragment_len,
                span_len,
            } => write!(
                formatter,
                "projected fragment length {fragment_len} does not match source span length {span_len}"
            ),
            Self::OutsideFragment { requested, span } => {
                write!(
                    formatter,
                    "source offset {requested} outside projected span {span:?}"
                )
            }
            Self::InvalidGraphemeBoundary { requested } => {
                write!(
                    formatter,
                    "source offset {requested} is not a grapheme boundary"
                )
            }
        }
    }
}

impl std::error::Error for CursorError {}

fn checked_local(
    fragment: &str,
    span: SourceSpan,
    offset: Utf8Offset,
) -> Result<usize, CursorError> {
    if fragment.len() != span.len_bytes() {
        return Err(CursorError::FragmentLengthMismatch {
            fragment_len: fragment.len(),
            span_len: span.len_bytes(),
        });
    }
    if !span.contains_inclusive_end(offset) {
        return Err(CursorError::OutsideFragment {
            requested: offset,
            span,
        });
    }
    let local = offset.get() - span.start().get();
    if !fragment.is_char_boundary(local)
        || !fragment
            .grapheme_indices(true)
            .map(|(index, _)| index)
            .chain(core::iter::once(fragment.len()))
            .any(|index| index == local)
    {
        return Err(CursorError::InvalidGraphemeBoundary { requested: offset });
    }
    Ok(local)
}

/// Previous extended-grapheme boundary within an exact editable fragment.
///
/// `None` at the fragment start lets the caller cross through a projection
/// separator using the projection map instead of scanning document text.
pub fn previous_grapheme(
    fragment: &str,
    source_span: SourceSpan,
    from: Utf8Offset,
) -> Result<Option<Utf8Offset>, CursorError> {
    let local = checked_local(fragment, source_span, from)?;
    let previous = fragment
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .take_while(|index| *index < local)
        .last();
    Ok(previous.map(|index| Utf8Offset::new(source_span.start().get() + index)))
}

/// Next extended-grapheme boundary within an exact editable fragment.
///
/// `None` at the fragment end lets the caller cross blocks through the typed
/// visual index.
pub fn next_grapheme(
    fragment: &str,
    source_span: SourceSpan,
    from: Utf8Offset,
) -> Result<Option<Utf8Offset>, CursorError> {
    let local = checked_local(fragment, source_span, from)?;
    if local == fragment.len() {
        return Ok(None);
    }
    let mut boundaries = fragment
        .grapheme_indices(true)
        .map(|(index, grapheme)| index + grapheme.len());
    Ok(boundaries
        .find(|index| *index > local)
        .map(|index| Utf8Offset::new(source_span.start().get() + index)))
}

/// Source span of the grapheme immediately before `from`.
pub fn grapheme_before(
    fragment: &str,
    source_span: SourceSpan,
    from: Utf8Offset,
) -> Result<Option<SourceSpan>, CursorError> {
    let Some(start) = previous_grapheme(fragment, source_span, from)? else {
        return Ok(None);
    };
    Ok(SourceSpan::try_new(start, from).ok())
}

/// Source span of the grapheme immediately after `from`.
pub fn grapheme_after(
    fragment: &str,
    source_span: SourceSpan,
    from: Utf8Offset,
) -> Result<Option<SourceSpan>, CursorError> {
    let Some(end) = next_grapheme(fragment, source_span, from)? else {
        return Ok(None);
    };
    Ok(SourceSpan::try_new(from, end).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(end: usize) -> SourceSpan {
        match SourceSpan::try_new(Utf8Offset::new(10), Utf8Offset::new(10 + end)) {
            Ok(value) => value,
            Err(error) => panic!("test span: {error}"),
        }
    }

    #[test]
    fn moves_over_emoji_and_combining_clusters() {
        let text = "a👨‍👩‍👧‍👦e\u{301}";
        let source = span(text.len());
        let after_a = Utf8Offset::new(11);
        let emoji_end = Utf8Offset::new(11 + "👨‍👩‍👧‍👦".len());
        assert_eq!(next_grapheme(text, source, after_a), Ok(Some(emoji_end)));
        assert_eq!(
            previous_grapheme(text, source, emoji_end),
            Ok(Some(after_a))
        );
        assert_eq!(
            next_grapheme(text, source, emoji_end),
            Ok(Some(source.end()))
        );
    }

    #[test]
    fn regional_indicator_flag_is_one_grapheme() {
        let text = "x🇨🇳y";
        let source = span(text.len());
        let flag_start = Utf8Offset::new(11);
        let flag_end = Utf8Offset::new(11 + "🇨🇳".len());
        assert_eq!(next_grapheme(text, source, flag_start), Ok(Some(flag_end)));
        assert_eq!(
            previous_grapheme(text, source, flag_end),
            Ok(Some(flag_start))
        );
    }

    #[test]
    fn interior_scalar_is_rejected() {
        let text = "😀";
        assert!(matches!(
            next_grapheme(text, span(text.len()), Utf8Offset::new(11)),
            Err(CursorError::InvalidGraphemeBoundary { .. })
        ));
    }
}
