//! Canonical source-selection helpers for the Rich Editor.

use umark_document::{AnchorBias, Selection, SourceSpan, TextAnchor, Utf8Offset};
use unicode_segmentation::UnicodeSegmentation as _;

/// Creates a collapsed canonical source selection.
#[must_use]
pub const fn collapsed(offset: Utf8Offset, bias: AnchorBias) -> Selection {
    Selection::collapsed_at(offset, bias)
}

/// Creates a directional selection from an ordered span while preserving the
/// requested direction and explicit edge biases.
#[must_use]
pub const fn from_ordered_span(
    span: SourceSpan,
    reversed: bool,
    start_bias: AnchorBias,
    end_bias: AnchorBias,
) -> Selection {
    if reversed {
        Selection::new(
            TextAnchor::new(span.end(), end_bias),
            TextAnchor::new(span.start(), start_bias),
        )
    } else {
        Selection::new(
            TextAnchor::new(span.start(), start_bias),
            TextAnchor::new(span.end(), end_bias),
        )
    }
}

/// Clamps a selection only to a known document end while retaining direction
/// and both biases.
///
/// Callers must subsequently validate scalar boundaries with the document;
/// this helper intentionally performs no hidden snapping.
#[must_use]
pub fn clamp_to_len(selection: Selection, len: usize) -> Selection {
    let limit = Utf8Offset::new(len);
    Selection::new(
        TextAnchor::new(selection.anchor.offset.min(limit), selection.anchor.bias),
        TextAnchor::new(selection.head.offset.min(limit), selection.head.bias),
    )
}

/// Selects the complete document without discarding edge affinity.
#[must_use]
pub const fn select_all(len: usize) -> Selection {
    Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(len)),
    )
}

/// Resolves single-, double-, and triple-click selection semantics after the
/// caller has bounded word and paragraph spans to one parser-proven block.
#[must_use]
pub(crate) fn pointer_click_selection(
    current: Selection,
    clicked: TextAnchor,
    click_count: usize,
    shift: bool,
    word_span: Option<SourceSpan>,
    paragraph_span: SourceSpan,
) -> Option<Selection> {
    if click_count < 2 {
        return Some(if shift {
            Selection::new(current.anchor, clicked)
        } else {
            Selection::collapsed(clicked)
        });
    }
    let selected = if click_count >= 3 {
        paragraph_span
    } else {
        word_span?
    };
    Some(from_ordered_span(
        selected,
        false,
        AnchorBias::Before,
        AnchorBias::After,
    ))
}

/// Preserves the mouse-down anchor while a drag updates only the head.
#[must_use]
pub(crate) const fn pointer_drag_selection(anchor: TextAnchor, head: TextAnchor) -> Selection {
    Selection::new(anchor, head)
}

/// Returns the Unicode word segment containing an exact source position in a
/// bounded projected fragment.
///
/// Whitespace and punctuation are selectable segments as reported by UAX #29;
/// no scan crosses the supplied parser-proven block extent.
#[must_use]
pub fn word_span_at(
    fragment: &str,
    source_span: SourceSpan,
    offset: Utf8Offset,
) -> Option<SourceSpan> {
    if fragment.len() != source_span.len_bytes() || !source_span.contains_inclusive_end(offset) {
        return None;
    }
    let local = offset.get().checked_sub(source_span.start().get())?;
    if !fragment.is_char_boundary(local) {
        return None;
    }
    for (start, segment) in fragment.split_word_bound_indices() {
        let end = start.checked_add(segment.len())?;
        if start <= local && local < end {
            return SourceSpan::try_new(
                Utf8Offset::new(source_span.start().get().checked_add(start)?),
                Utf8Offset::new(source_span.start().get().checked_add(end)?),
            )
            .ok();
        }
    }
    (local == fragment.len()).then_some(SourceSpan::empty_at(source_span.end()))
}

/// Returns the first selection edge that falls inside an extended grapheme.
///
/// The fragment must be the exact bounded source extent supplied by the
/// parser. No edge is silently snapped because platform selection and IME
/// replacement must preserve one canonical source position.
#[must_use]
pub(crate) fn first_invalid_grapheme_edge(
    fragment: &str,
    source_span: SourceSpan,
    requested: SourceSpan,
) -> Option<Utf8Offset> {
    if fragment.len() != source_span.len_bytes()
        || !source_span.contains_inclusive_end(requested.start())
        || !source_span.contains_inclusive_end(requested.end())
    {
        return Some(requested.start());
    }
    for offset in [requested.start(), requested.end()] {
        let local = offset.get().checked_sub(source_span.start().get())?;
        if !fragment.is_char_boundary(local)
            || !fragment
                .grapheme_indices(true)
                .map(|(index, _)| index)
                .chain(core::iter::once(fragment.len()))
                .any(|index| index == local)
        {
            return Some(offset);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: usize, end: usize) -> SourceSpan {
        match SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
            Ok(span) => span,
            Err(error) => panic!("test span: {error}"),
        }
    }

    #[test]
    fn single_and_shift_click_preserve_expected_anchor() {
        let current = Selection::collapsed(TextAnchor::after(Utf8Offset::new(2)));
        let clicked = TextAnchor::after(Utf8Offset::new(8));
        let paragraph = span(0, 12);
        assert_eq!(
            pointer_click_selection(current, clicked, 1, false, None, paragraph),
            Some(Selection::collapsed(clicked))
        );
        assert_eq!(
            pointer_click_selection(current, clicked, 1, true, None, paragraph),
            Some(Selection::new(current.anchor, clicked))
        );
    }

    #[test]
    fn double_click_selects_word_and_triple_click_selects_paragraph() {
        let current = Selection::collapsed(TextAnchor::after(Utf8Offset::new(0)));
        let clicked = TextAnchor::after(Utf8Offset::new(5));
        let word = span(3, 8);
        let paragraph = span(0, 12);
        let double = pointer_click_selection(current, clicked, 2, false, Some(word), paragraph);
        let triple = pointer_click_selection(current, clicked, 3, false, Some(word), paragraph);
        assert_eq!(double.map(|selection| selection.ordered_span()), Some(word));
        assert_eq!(
            triple.map(|selection| selection.ordered_span()),
            Some(paragraph)
        );
    }

    #[test]
    fn drag_keeps_direction_and_mouse_down_anchor() {
        let anchor = TextAnchor::after(Utf8Offset::new(9));
        let head = TextAnchor::before(Utf8Offset::new(2));
        let selection = pointer_drag_selection(anchor, head);
        assert_eq!(selection.anchor, anchor);
        assert_eq!(selection.head, head);
        assert!(selection.is_reversed());
    }

    #[test]
    fn combining_and_zwj_interiors_are_not_selection_edges() {
        let combining = "e\u{301}";
        assert_eq!(
            first_invalid_grapheme_edge(combining, span(0, combining.len()), span(1, 1)),
            Some(Utf8Offset::new(1))
        );
        let family = "👨‍👩‍👧‍👦";
        let interior = "👨".len();
        assert_eq!(
            first_invalid_grapheme_edge(family, span(0, family.len()), span(interior, interior)),
            Some(Utf8Offset::new(interior))
        );
        assert_eq!(
            first_invalid_grapheme_edge(family, span(0, family.len()), span(0, family.len())),
            None
        );
    }
}
