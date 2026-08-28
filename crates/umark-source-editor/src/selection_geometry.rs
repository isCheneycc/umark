//! Selection and caret geometry derived from shaped lines.
//!
//! These helpers map typed document offsets onto painted line geometry. They
//! are the single geometry source for the caret, selection quads, marked-text
//! underlines, and the IME candidate-window rectangle, so all of them share
//! exactly the same origin math as the painted frame.

use gpui::{Bounds, Pixels, Size, point, px, size};

use crate::editor_state::LaidOutLine;

/// Horizontal inset between the element's left edge and the text.
pub const TEXT_INSET_X: Pixels = px(12.0);

/// Returns the local byte offset of `absolute_utf8` within the laid-out
/// line's content, or `None` when the offset belongs to another line.
#[must_use]
pub fn local_offset_in_line(line: &LaidOutLine, absolute_utf8: usize) -> Option<usize> {
    if absolute_utf8 < line.content_start_utf8 {
        return None;
    }
    let local = absolute_utf8.saturating_sub(line.content_start_utf8);
    let content_len = line.content_end_utf8 - line.content_start_utf8;
    Some(local.min(content_len))
}

/// Finds the laid-out line containing `absolute_utf8`.
///
/// Lines are checked in order; the first line whose content span reaches the
/// offset wins, and the last laid-out line is the fallback for offsets past
/// every visible line (e.g., the empty final line).
#[must_use]
pub fn find_layout_for_offset(
    layouts: &[LaidOutLine],
    absolute_utf8: usize,
) -> Option<&LaidOutLine> {
    if layouts.is_empty() {
        return None;
    }
    for line in layouts {
        if absolute_utf8 <= line.content_end_utf8 {
            return Some(line);
        }
    }
    layouts.last()
}

/// Computes the caret rectangle for one absolute offset from the painted
/// frame's shaped geometry.
///
/// The IME candidate window and the painted caret both consume this value, so
/// they can never disagree.
#[must_use]
pub fn caret_bounds(layouts: &[LaidOutLine], absolute_utf8: usize) -> Option<Bounds<Pixels>> {
    let line = find_layout_for_offset(layouts, absolute_utf8)?;
    let local = local_offset_in_line(line, absolute_utf8)?;
    let x = line.origin.x + TEXT_INSET_X + line.shaped.x_for_index(local);
    Some(Bounds::new(
        point(x, line.origin.y),
        size(px(1.5), line.line_height),
    ))
}

/// Builds one selection quad covering the local byte range of one shaped
/// line.
///
/// Returns `None` when the range is empty or reversed.
#[must_use]
pub fn selection_quad_from_shaped(
    line: &LaidOutLine,
    local_start: usize,
    local_end: usize,
) -> Option<Bounds<Pixels>> {
    if local_end <= local_start {
        return None;
    }
    let left = line.origin.x + TEXT_INSET_X + line.shaped.x_for_index(local_start);
    let right = line.origin.x + TEXT_INSET_X + line.shaped.x_for_index(local_end);
    Some(Bounds::new(
        point(left, line.origin.y),
        size(right - left, line.line_height),
    ))
}

/// Builds the composition underline quad for the local byte range.
#[must_use]
pub fn composition_underline_quad(
    line: &LaidOutLine,
    local_start: usize,
    local_end: usize,
) -> Option<Bounds<Pixels>> {
    selection_quad_from_shaped(line, local_start, local_end).map(|bounds| {
        Bounds::new(
            point(bounds.origin.x, line.origin.y + line.line_height - px(1.5)),
            size(bounds.size.width, px(1.5)),
        )
    })
}

/// Converts an x coordinate within the text area into a local byte offset of
/// the shaped line, clamped to the content length.
#[must_use]
pub fn index_for_x(shaped: &gpui::ShapedLine, x_within_text: Pixels, content_len: usize) -> usize {
    shaped
        .index_for_x(x_within_text)
        .unwrap_or(0)
        .min(content_len)
}

/// Full-width current-line highlight behind the caret.
#[must_use]
pub fn current_line_bounds(text_bounds: Bounds<Pixels>, line: &LaidOutLine) -> Bounds<Pixels> {
    Bounds::new(
        point(text_bounds.origin.x, line.origin.y),
        Size {
            width: text_bounds.size.width,
            height: line.line_height,
        },
    )
}

/// Pure mouse hit-test: converts a window-space click into an absolute
/// UTF-8 offset using the painted frame's shaped geometry.
///
/// The vertical position selects the physical line; the horizontal position
/// maps through that line's shaped `index_for_x` and clamps to its content
/// length, so a click past the end of a short line lands on the line end and
/// a click in blank space lands on the nearest visible line.
///
/// Returns `None` when no laid-out line covers the position yet.
#[must_use]
pub fn hit_test(
    layouts: &[LaidOutLine],
    viewport_origin: gpui::Point<Pixels>,
    scroll_offset: Pixels,
    line_height: Pixels,
    total_lines: usize,
    position: gpui::Point<Pixels>,
) -> Option<umark_document::Utf8Offset> {
    let local_y = position.y - viewport_origin.y;
    let line_index =
        crate::layout::line_index_for_y(local_y, scroll_offset, line_height, total_lines);
    let line = layouts
        .iter()
        .find(|laid| laid.line_index == line_index.get())?;
    let local_x = position.x - line.origin.x - TEXT_INSET_X;
    let content_len = line.content_end_utf8 - line.content_start_utf8;
    let local = index_for_x(&line.shaped, local_x, content_len);
    Some(umark_document::Utf8Offset::new(
        line.content_start_utf8 + local,
    ))
}

/// The y origin of one physical line inside the viewport, given scroll.
#[must_use]
pub fn line_origin_y(
    content_top: Pixels,
    line_height: Pixels,
    line_index: usize,
    scroll_offset: Pixels,
) -> Pixels {
    content_top + line_height * line_index as f32 - scroll_offset
}

#[cfg(test)]
mod tests {

    /// Unwraps an option, panicking with context.
    #[must_use]
    fn some<T>(option: Option<T>, context: &str) -> T {
        match option {
            Some(value) => value,
            None => panic!("{context}"),
        }
    }

    use super::{find_layout_for_offset, line_origin_y, local_offset_in_line};
    use crate::editor_state::LaidOutLine;
    use crate::layout::LayoutKey;
    use gpui::{point, px};
    use umark_document::DocumentRevision;

    fn laid_out(
        line_index: usize,
        content_start: usize,
        content_end: usize,
        origin_y: f32,
    ) -> LaidOutLine {
        LaidOutLine {
            key: LayoutKey::new(DocumentRevision::INITIAL, line_index, 13, 0),
            line_index,
            content_start_utf8: content_start,
            content_end_utf8: content_end,
            origin: point(px(0.), px(origin_y)),
            line_height: px(22.),
            // The default shaped line reports zero-width positions; these
            // helpers only consume the stored frame fields.
            shaped: gpui::ShapedLine::default(),
        }
    }

    #[test]
    fn local_offsets_clamp_into_the_line_content() {
        let line = laid_out(0, 10, 20, 0.0);
        assert_eq!(local_offset_in_line(&line, 10), Some(0));
        assert_eq!(local_offset_in_line(&line, 15), Some(5));
        assert_eq!(local_offset_in_line(&line, 20), Some(10));
        assert_eq!(local_offset_in_line(&line, 99), Some(10));
        assert_eq!(local_offset_in_line(&line, 5), None);
    }

    #[test]
    fn offsets_find_their_line_and_fall_back_to_the_last() {
        let lines = [laid_out(0, 0, 5, 0.0), laid_out(1, 6, 12, 20.0)];
        assert_eq!(
            some(find_layout_for_offset(&lines, 3), "line for 3").line_index,
            0
        );
        assert_eq!(
            some(find_layout_for_offset(&lines, 6), "line for 6").line_index,
            1
        );
        assert_eq!(
            some(find_layout_for_offset(&lines, 99), "fallback").line_index,
            1
        );
        assert!(find_layout_for_offset(&[], 0).is_none());
    }

    #[test]
    fn line_origins_follow_scroll() {
        let top = line_origin_y(px(8.), px(22.), 0, px(0.));
        let scrolled = line_origin_y(px(8.), px(22.), 14, px(100.));
        assert_eq!(top, px(8.));
        assert_eq!(scrolled, px(216.));
    }

    #[test]
    fn ime_candidate_caret_uses_the_v2a_source_line_height() {
        let line = laid_out(0, 0, 5, 12.0);
        let bounds = some(super::caret_bounds(&[line], 0), "candidate caret");
        assert_eq!(bounds.size.height, px(22.0));
    }
}
