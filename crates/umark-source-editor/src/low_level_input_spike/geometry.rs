use gpui::{Bounds, Pixels, point, px, size};

use super::{
    StoredLineLayout,
    offset::{Utf8Offset, Utf8Range},
};

pub fn range_bounds(layouts: &[StoredLineLayout], range: Utf8Range) -> Option<Bounds<Pixels>> {
    let layout_index =
        line_and_local_offset(layouts.iter().map(|layout| layout.range), range.start)?.0;
    let layout = layouts.get(layout_index).or_else(|| layouts.last())?;
    let local_start = range.start.get().saturating_sub(layout.range.start.get());
    let local_end = if range.end <= layout.range.end {
        range.end.get().saturating_sub(layout.range.start.get())
    } else {
        local_start
    };
    let left = layout.origin.x + layout.line.x_for_index(local_start);
    let right = layout.origin.x + layout.line.x_for_index(local_end);
    let width = if right > left { right - left } else { px(1.) };
    Some(Bounds::new(
        point(left, layout.origin.y),
        size(width, layout.line_height),
    ))
}

pub fn line_and_local_offset(
    ranges: impl IntoIterator<Item = Utf8Range>,
    offset: Utf8Offset,
) -> Option<(usize, usize)> {
    let mut last = None;
    for (index, range) in ranges.into_iter().enumerate() {
        last = Some((index, range));
        if range.start <= offset && offset <= range.end {
            return Some((index, offset.get().saturating_sub(range.start.get())));
        }
    }
    last.map(|(index, range)| (index, offset.get().saturating_sub(range.start.get())))
}

pub fn line_origin_y(
    content_top: Pixels,
    line_height: Pixels,
    line_index: usize,
    scroll_offset: Pixels,
) -> Pixels {
    content_top + line_height * line_index as f32 - scroll_offset
}

pub fn maximum_scroll(line_count: usize, line_height: Pixels, viewport_height: Pixels) -> Pixels {
    (line_height * line_count as f32 - viewport_height).max(px(0.))
}

pub fn clamp_scroll(
    requested: Pixels,
    line_count: usize,
    line_height: Pixels,
    viewport_height: Pixels,
) -> Pixels {
    requested.clamp(
        px(0.),
        maximum_scroll(line_count, line_height, viewport_height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::low_level_input_spike::{
        element::visual_line_ranges,
        offset::{Utf16Offset, utf16_to_utf8},
    };

    #[test]
    fn first_middle_and_last_line_include_padding_and_scroll() {
        let top = px(12.);
        let line_height = px(20.);

        assert_eq!(line_origin_y(top, line_height, 0, px(0.)), px(12.));
        assert_eq!(line_origin_y(top, line_height, 14, px(100.)), px(192.));
        assert_eq!(line_origin_y(top, line_height, 29, px(420.)), px(172.));
    }

    #[test]
    fn scroll_range_reacts_to_viewport_resize() {
        let line_height = px(20.);

        assert_eq!(maximum_scroll(30, line_height, px(180.)), px(420.));
        assert_eq!(maximum_scroll(30, line_height, px(240.)), px(360.));
        assert_eq!(clamp_scroll(px(999.), 30, line_height, px(240.)), px(360.));
    }

    #[test]
    fn scroll_is_zero_when_content_fits() {
        assert_eq!(maximum_scroll(3, px(20.), px(100.)), px(0.));
        assert_eq!(clamp_scroll(px(30.), 3, px(20.), px(100.)), px(0.));
    }

    #[test]
    fn caret_offsets_before_chinese_and_emoji_map_to_the_shaped_line() {
        let text = "first\n中😀last";
        let ranges = visual_line_ranges(text);
        let chinese = Utf8Offset::new("first\n".len());
        let after_emoji = Utf8Offset::new("first\n中😀".len());

        assert_eq!(
            line_and_local_offset(ranges.iter().copied(), chinese),
            Some((1, 0))
        );
        assert_eq!(
            line_and_local_offset(ranges.iter().copied(), after_emoji),
            Some((1, "中😀".len()))
        );
    }

    #[test]
    fn utf16_caret_offsets_feed_the_same_utf8_geometry_path() {
        let text = "A中😀B";
        let ranges = visual_line_ranges(text);
        let before_emoji = utf16_to_utf8(text, Utf16Offset::new(2));
        let after_emoji = utf16_to_utf8(text, Utf16Offset::new(4));

        assert_eq!(
            before_emoji
                .ok()
                .and_then(|offset| line_and_local_offset(ranges.iter().copied(), offset)),
            Some((0, "A中".len()))
        );
        assert_eq!(
            after_emoji
                .ok()
                .and_then(|offset| line_and_local_offset(ranges.iter().copied(), offset)),
            Some((0, "A中😀".len()))
        );
    }
}
