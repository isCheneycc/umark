//! Shared shaped-block geometry for caret, selection, hit testing, and IME.

use gpui::{Bounds, Pixels, Point, point, px, size};

use crate::editor_state::{LaidOutRichBlock, LaidOutRichLine};
use crate::visual_text_index::{VisualRange, VisualUtf16Offset};

/// Horizontal inset for Rich Editor block text.
pub const TEXT_INSET_X: Pixels = px(20.0);
/// Trailing safe area for wrapped Rich Editor text.
///
/// The extra content inset keeps the final glyph column clear of the macOS
/// overlay scroller and the window edge without moving the established leading
/// reading edge.
pub const TEXT_TRAILING_INSET_X: Pixels = px(40.0);

/// Exact UTF-8/UTF-16 scalar-boundary index for one bounded visual block.
///
/// This stores only numeric geometry, never a second copy of source or visual
/// text. Surrogate interiors have no entry and therefore fail closed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TextBoundaryIndex {
    boundaries: Vec<(usize, usize)>,
    grapheme_utf8: Vec<usize>,
    len_utf8: usize,
    len_utf16: usize,
}

impl TextBoundaryIndex {
    /// Builds scalar-boundary pairs for one already bounded visual fragment.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let mut boundaries = Vec::with_capacity(text.chars().count().saturating_add(1));
        let mut utf16 = 0usize;
        for (utf8, character) in text.char_indices() {
            boundaries.push((utf8, utf16));
            utf16 += character.len_utf16();
        }
        boundaries.push((text.len(), utf16));
        let mut grapheme_utf8: Vec<_> =
            unicode_segmentation::UnicodeSegmentation::grapheme_indices(text, true)
                .map(|(offset, _)| offset)
                .collect();
        if grapheme_utf8.last().copied() != Some(text.len()) {
            grapheme_utf8.push(text.len());
        }
        Self {
            boundaries,
            grapheme_utf8,
            len_utf8: text.len(),
            len_utf16: utf16,
        }
    }

    /// Fragment UTF-8 length.
    #[must_use]
    pub const fn len_utf8(&self) -> usize {
        self.len_utf8
    }

    /// Fragment UTF-16 length.
    #[must_use]
    pub const fn len_utf16(&self) -> usize {
        self.len_utf16
    }

    /// Converts an exact UTF-8 scalar boundary to UTF-16.
    #[must_use]
    pub fn utf8_to_utf16(&self, requested: usize) -> Option<usize> {
        self.boundaries
            .binary_search_by_key(&requested, |(utf8, _)| *utf8)
            .ok()
            .map(|index| self.boundaries[index].1)
    }

    /// Converts an exact UTF-16 scalar boundary to UTF-8.
    #[must_use]
    pub fn utf16_to_utf8(&self, requested: usize) -> Option<usize> {
        self.boundaries
            .binary_search_by_key(&requested, |(_, utf16)| *utf16)
            .ok()
            .map(|index| self.boundaries[index].0)
    }

    /// Snaps a scalar hit-test result to the nearest extended-grapheme edge.
    #[must_use]
    pub fn nearest_grapheme_utf8(&self, requested: usize) -> Option<usize> {
        if requested > self.len_utf8 {
            return None;
        }
        match self.grapheme_utf8.binary_search(&requested) {
            Ok(index) => self.grapheme_utf8.get(index).copied(),
            Err(upper) => {
                let before = upper
                    .checked_sub(1)
                    .and_then(|index| self.grapheme_utf8.get(index).copied());
                let after = self.grapheme_utf8.get(upper).copied();
                match (before, after) {
                    (Some(before), Some(after)) => {
                        if requested - before <= after - requested {
                            Some(before)
                        } else {
                            Some(after)
                        }
                    }
                    (Some(before), None) => Some(before),
                    (None, Some(after)) => Some(after),
                    (None, None) => None,
                }
            }
        }
    }
}

/// Finds the exact mounted line containing a visual caret position.
///
/// At a line-start boundary the following line wins. Positions within a
/// CRLF/LF/CR delimiter use the preceding line's end geometry.
#[must_use]
pub fn line_for_visual_utf16(
    layouts: &[LaidOutRichBlock],
    offset: VisualUtf16Offset,
) -> Option<&LaidOutRichLine> {
    let block = layouts
        .iter()
        .find(|layout| layout.contains_visual_utf16(offset))?;
    for (index, line) in block.lines.iter().enumerate() {
        if offset == line.next_visual_utf16_start
            && block.lines.get(index.saturating_add(1)).is_some()
        {
            continue;
        }
        if line.contains_visual_utf16(offset)
            || (index.saturating_add(1) == block.lines.len()
                && offset == line.next_visual_utf16_start)
        {
            return Some(line);
        }
    }
    block.lines.last()
}

/// Computes a window-coordinate caret rectangle from mounted shaped geometry.
#[must_use]
pub fn caret_bounds(
    layouts: &[LaidOutRichBlock],
    offset: VisualUtf16Offset,
) -> Option<Bounds<Pixels>> {
    let line = line_for_visual_utf16(layouts, offset)?;
    let local_utf16 = offset.get().checked_sub(line.visual_utf16_start.get())?;
    let local_utf8 = if local_utf16 <= line.boundaries.len_utf16() {
        line.boundaries.utf16_to_utf8(local_utf16)?
    } else {
        // The caret is on a logical line delimiter. Delimiters paint no glyph,
        // so their legal geometry is the preceding shaped-line end.
        line.boundaries.len_utf8()
    };
    let mut x = line.origin.x + line.text_inset_x + line.shaped.x_for_index(local_utf8);
    if let Some(clip) = line.text_clip_bounds {
        x = x.clamp(clip.origin.x, clip.origin.x + clip.size.width);
    }
    Some(Bounds::new(
        point(x, line.origin.y),
        size(px(1.5), line.height),
    ))
}

/// Selection rectangle for a local UTF-16 range in one shaped block.
#[must_use]
pub fn selection_bounds(
    line: &LaidOutRichLine,
    local_start_utf16: usize,
    local_end_utf16: usize,
) -> Option<Bounds<Pixels>> {
    if local_end_utf16 <= local_start_utf16 {
        return None;
    }
    let start = line.boundaries.utf16_to_utf8(local_start_utf16)?;
    let end = line.boundaries.utf16_to_utf8(local_end_utf16)?;
    let mut left = line.origin.x + line.text_inset_x + line.shaped.x_for_index(start);
    let mut right = line.origin.x + line.text_inset_x + line.shaped.x_for_index(end);
    if let Some(clip) = line.text_clip_bounds {
        let clip_right = clip.origin.x + clip.size.width;
        left = left.clamp(clip.origin.x, clip_right);
        right = right.clamp(clip.origin.x, clip_right);
    }
    if right <= left {
        return None;
    }
    Some(Bounds::new(
        point(left, line.origin.y),
        size((right - left).max(px(1.0)), line.height),
    ))
}

/// Returns one window-coordinate bounding box for an exact non-empty visual
/// UTF-16 range using the same mounted line geometry as paint and hit testing.
///
/// Multi-line ranges are represented by the union of their per-line painted
/// rectangles. A range containing only a line delimiter uses the legal caret
/// rectangle at its start because the delimiter itself paints no glyph.
#[must_use]
pub fn visual_range_bounds(
    layouts: &[LaidOutRichBlock],
    range: VisualRange<VisualUtf16Offset>,
) -> Option<Bounds<Pixels>> {
    let mut aggregate: Option<Bounds<Pixels>> = None;
    for block in layouts {
        if range.end() < block.visual_utf16_start || range.start() > block.visual_utf16_end {
            continue;
        }
        for line in &block.lines {
            let line_start = line.visual_utf16_start.get();
            let line_end = line.content_visual_utf16_end().get();
            let start = range.start().get().max(line_start);
            let end = range.end().get().min(line_end);
            if end <= start {
                continue;
            }
            let rectangle = selection_bounds(line, start - line_start, end - line_start)?;
            aggregate = Some(match aggregate {
                Some(current) => union_bounds(current, rectangle),
                None => rectangle,
            });
        }
    }
    aggregate.or_else(|| caret_bounds(layouts, range.start()))
}

fn union_bounds(left: Bounds<Pixels>, right: Bounds<Pixels>) -> Bounds<Pixels> {
    let min_x = left.origin.x.min(right.origin.x);
    let min_y = left.origin.y.min(right.origin.y);
    let max_x = (left.origin.x + left.size.width).max(right.origin.x + right.size.width);
    let max_y = (left.origin.y + left.size.height).max(right.origin.y + right.size.height);
    Bounds::new(point(min_x, min_y), size(max_x - min_x, max_y - min_y))
}

/// Converts one window-space point through the same origin and shaped line
/// used for painting into a global visual UTF-16 position.
#[must_use]
pub fn visual_utf16_for_point(
    layouts: &[LaidOutRichBlock],
    point: Point<Pixels>,
) -> Option<VisualUtf16Offset> {
    let block = layouts
        .iter()
        .find(|layout| point.y >= layout.origin.y && point.y <= layout.origin.y + layout.height)?;
    let line = block
        .lines
        .iter()
        .find(|line| point.y >= line.origin.y && point.y <= line.origin.y + line.height)
        .or_else(|| {
            block
                .lines
                .iter()
                .filter(|line| {
                    line.interaction_bounds
                        .is_some_and(|bounds| bounds.contains(&point))
                })
                .min_by(|left, right| {
                    vertical_distance(point.y, left).total_cmp(&vertical_distance(point.y, right))
                })
        })?;
    if line
        .interaction_bounds
        .is_some_and(|bounds| !bounds.contains(&point))
    {
        return None;
    }
    let local_x = point.x - line.origin.x - line.text_inset_x;
    let scalar_utf8 = if local_x <= Pixels::ZERO {
        0
    } else if local_x >= line.shaped.width() {
        line.boundaries.len_utf8()
    } else {
        line.shaped
            .index_for_x(local_x)?
            .min(line.boundaries.len_utf8())
    };
    let local_utf8 = line.boundaries.nearest_grapheme_utf8(scalar_utf8)?;
    let local_utf16 = line.boundaries.utf8_to_utf16(local_utf8)?;
    Some(VisualUtf16Offset::new(
        line.visual_utf16_start.get().checked_add(local_utf16)?,
    ))
}

/// Resolves one preferred window-space X coordinate on an exact visual line.
///
/// Vertical keyboard navigation uses this without inventing a pointer Y. Code
/// clipping is honored, while the result remains clamped to an extended-
/// grapheme boundary in the shaped line.
#[must_use]
pub fn visual_utf16_for_line_x(
    line: &LaidOutRichLine,
    preferred_x: Pixels,
) -> Option<VisualUtf16Offset> {
    let hit_x = line.text_clip_bounds.map_or(preferred_x, |clip| {
        preferred_x.clamp(clip.origin.x, clip.origin.x + clip.size.width)
    });
    let local_x = hit_x - line.origin.x - line.text_inset_x;
    let scalar_utf8 = if local_x <= Pixels::ZERO {
        0
    } else if local_x >= line.shaped.width() {
        line.boundaries.len_utf8()
    } else {
        line.shaped
            .index_for_x(local_x)?
            .min(line.boundaries.len_utf8())
    };
    let local_utf8 = line.boundaries.nearest_grapheme_utf8(scalar_utf8)?;
    let local_utf16 = line.boundaries.utf8_to_utf16(local_utf8)?;
    Some(VisualUtf16Offset::new(
        line.visual_utf16_start.get().checked_add(local_utf16)?,
    ))
}

fn vertical_distance(point_y: Pixels, line: &LaidOutRichLine) -> f32 {
    if point_y < line.origin.y {
        f32::from(line.origin.y - point_y)
    } else if point_y > line.origin.y + line.height {
        f32::from(point_y - (line.origin.y + line.height))
    } else {
        0.0
    }
}

/// One logical-line slice within block-local visual text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogicalLineSlice {
    /// UTF-8 start of shaped content.
    pub content_start_utf8: usize,
    /// UTF-8 exclusive end of shaped content.
    pub content_end_utf8: usize,
    /// UTF-8 start of the following line after CRLF/LF/CR.
    pub next_start_utf8: usize,
    /// UTF-16 start of shaped content.
    pub content_start_utf16: usize,
    /// UTF-16 exclusive end of shaped content.
    pub content_end_utf16: usize,
    /// UTF-16 start of the following line after the delimiter.
    pub next_start_utf16: usize,
}

/// Splits one bounded visual block at CRLF, LF, and standalone CR without
/// dropping delimiter coordinate geometry.
#[must_use]
pub fn logical_line_slices(text: &str) -> Vec<LogicalLineSlice> {
    let mut lines = Vec::new();
    let bytes = text.as_bytes();
    let mut start_utf8 = 0usize;
    let mut start_utf16 = 0usize;
    let mut index = 0usize;
    let mut content_utf16 = 0usize;
    while index < bytes.len() {
        let rest = &text[index..];
        let Some(character) = rest.chars().next() else {
            break;
        };
        let char_len = character.len_utf8();
        let char_utf16 = character.len_utf16();
        if character == '\r' || character == '\n' {
            let content_end_utf8 = index;
            let content_end_utf16 = content_utf16;
            index += char_len;
            content_utf16 += char_utf16;
            if character == '\r' && bytes.get(index) == Some(&b'\n') {
                index += 1;
                content_utf16 += 1;
            }
            lines.push(LogicalLineSlice {
                content_start_utf8: start_utf8,
                content_end_utf8,
                next_start_utf8: index,
                content_start_utf16: start_utf16,
                content_end_utf16,
                next_start_utf16: content_utf16,
            });
            start_utf8 = index;
            start_utf16 = content_utf16;
        } else {
            index += char_len;
            content_utf16 += char_utf16;
        }
    }
    lines.push(LogicalLineSlice {
        content_start_utf8: start_utf8,
        content_end_utf8: text.len(),
        next_start_utf8: text.len(),
        content_start_utf16: start_utf16,
        content_end_utf16: content_utf16,
        next_start_utf16: content_utf16,
    });
    lines
}

#[cfg(test)]
mod tests {
    use super::{TextBoundaryIndex, logical_line_slices};

    #[test]
    fn surrogate_interior_has_no_boundary() {
        let index = TextBoundaryIndex::new("A😀中");
        assert_eq!(index.utf16_to_utf8(0), Some(0));
        assert_eq!(index.utf16_to_utf8(1), Some(1));
        assert_eq!(index.utf16_to_utf8(2), None);
        assert_eq!(index.utf16_to_utf8(3), Some(5));
        assert_eq!(index.utf8_to_utf16(2), None);
        assert_eq!(index.utf8_to_utf16(5), Some(3));
    }

    #[test]
    fn logical_lines_preserve_crlf_lf_and_cr_prefixes() {
        let text = "a\r\n中\nb\rc";
        let lines = logical_line_slices(text);
        assert_eq!(lines.len(), 4);
        assert_eq!(
            &text[lines[0].content_start_utf8..lines[0].content_end_utf8],
            "a"
        );
        assert_eq!(lines[0].next_start_utf8, 3);
        assert_eq!(
            &text[lines[1].content_start_utf8..lines[1].content_end_utf8],
            "中"
        );
        assert_eq!(lines[1].content_start_utf16, 3);
        assert_eq!(lines[1].next_start_utf16, 5);
        assert_eq!(
            &text[lines[3].content_start_utf8..lines[3].content_end_utf8],
            "c"
        );
    }
}
