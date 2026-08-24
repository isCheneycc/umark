//! Visible-line planning and viewport geometry.
//!
//! The Source Editor only lays out the physical lines that are (or may soon
//! be) visible. This module owns that arithmetic as pure functions so it can
//! be tested without a GPUI surface, and defines the [`LayoutKey`] that later
//! steps extend for cache invalidation.

use gpui::Pixels;

use umark_document::{DocumentRevision, LineIndex};

/// How many lines beyond each edge of the viewport are laid out ahead of
/// time to keep scrolling smooth.
pub const OVERSCAN_LINES: usize = 6;

/// Identifies one physical line inside one document state for layout.
///
/// The key deliberately includes every input that can change a line's shaped
/// result: document revision, line index, and the font size used for shaping.
/// Theme identity participates through the theme id string; Step 6D widens
/// this into the formal `ViewportCache`.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct LayoutKey {
    /// Document revision the line was read from.
    pub revision: DocumentRevision,
    /// Zero-based physical line index.
    pub line_index: usize,
    /// Font size in whole points used for shaping.
    pub font_size_points: u16,
    /// Stable theme identity participating in invalidation.
    pub theme_id_hash: u64,
}

impl LayoutKey {
    /// Creates a layout key.
    #[must_use]
    pub const fn new(
        revision: DocumentRevision,
        line_index: usize,
        font_size_points: u16,
        theme_id_hash: u64,
    ) -> Self {
        Self {
            revision,
            line_index,
            font_size_points,
            theme_id_hash,
        }
    }
}

/// The inclusive physical-line span a frame must lay out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VisibleLineRange {
    /// First physical line index to lay out.
    pub first: usize,
    /// One past the last physical line index to lay out.
    pub end: usize,
}

impl VisibleLineRange {
    /// Returns whether the range contains no lines.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.first >= self.end
    }

    /// Returns the number of lines in the range.
    #[must_use]
    pub fn len(self) -> usize {
        self.end.saturating_sub(self.first)
    }

    /// Iterates the contained line indices.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.first..self.end
    }
}

/// Computes the visible-plus-overscan physical line range.
///
/// `total_lines` is the document's real line count; an empty document still
/// has exactly one line. The result is always clipped to
/// `0..total_lines`, so no invisible line is ever requested.
#[must_use]
pub fn plan_visible_lines(
    scroll_offset: Pixels,
    viewport_height: Pixels,
    line_height: Pixels,
    total_lines: usize,
) -> VisibleLineRange {
    if total_lines == 0 || line_height <= Pixels::ZERO || viewport_height <= Pixels::ZERO {
        return VisibleLineRange { first: 0, end: 0 };
    }

    let scroll_px = f32::from(scroll_offset).max(0.0);
    let line_height_px = f32::from(line_height);

    let first_visible = (scroll_px / line_height_px).floor() as usize;
    let visible_count = ((f32::from(viewport_height)) / line_height_px).ceil() as usize;

    let first = first_visible.saturating_sub(OVERSCAN_LINES);
    let end = (first_visible + visible_count + OVERSCAN_LINES).min(total_lines);
    VisibleLineRange {
        first,
        end: end.max(first),
    }
}

/// Maximum vertical scroll offset given content and viewport heights.
#[must_use]
pub fn maximum_scroll(total_lines: usize, line_height: Pixels, viewport_height: Pixels) -> Pixels {
    let content_height = line_height * total_lines as f32;
    (content_height - viewport_height).max(Pixels::ZERO)
}

/// Clamps a requested vertical scroll offset into the legal range.
#[must_use]
pub fn clamp_scroll(
    requested: Pixels,
    total_lines: usize,
    line_height: Pixels,
    viewport_height: Pixels,
) -> Pixels {
    requested.clamp(
        Pixels::ZERO,
        maximum_scroll(total_lines, line_height, viewport_height),
    )
}

/// Returns the clamped vertical offset that makes a logical line visible.
///
/// This uses document line identity rather than the currently shaped viewport,
/// so navigation to a distant Outline heading works before that line has a
/// layout entry. A later layout pass may refine glyph geometry without being
/// responsible for the primary jump.
#[must_use]
pub fn reveal_line_scroll(
    current: Pixels,
    line_index: usize,
    total_lines: usize,
    line_height: Pixels,
    viewport_height: Pixels,
) -> Pixels {
    let line_top = line_height * line_index as f32;
    let line_bottom = line_top + line_height;
    let current_bottom = current + viewport_height;
    let requested = if line_top < current {
        line_top
    } else if line_bottom > current_bottom {
        line_bottom - viewport_height
    } else {
        current
    };
    clamp_scroll(requested, total_lines, line_height, viewport_height)
}

/// Converts a y coordinate inside the viewport into a physical line index,
/// clamped to the document.
#[must_use]
pub fn line_index_for_y(
    y: Pixels,
    scroll_offset: Pixels,
    line_height: Pixels,
    total_lines: usize,
) -> LineIndex {
    if line_height <= Pixels::ZERO {
        return LineIndex::new(0);
    }
    let content_y = f32::from(y) + f32::from(scroll_offset);
    let index = (content_y / f32::from(line_height)).floor().max(0.0) as usize;
    LineIndex::new(index.min(total_lines.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    /// Unwraps a result, panicking with context (test-only helper; workspace
    /// lints deny `expect`/`unwrap` everywhere).
    fn must<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{context}: {error}"),
        }
    }

    use super::{
        LayoutKey, OVERSCAN_LINES, clamp_scroll, line_index_for_y, maximum_scroll,
        plan_visible_lines, reveal_line_scroll,
    };
    use gpui::px;
    use umark_document::{AnchorBias, DocumentRevision, Utf8Offset};

    const LINE_HEIGHT: gpui::Pixels = px(20.0);

    #[test]
    fn first_middle_and_last_windows_cover_the_viewport_with_overscan() {
        let total = 200;

        let top = plan_visible_lines(px(0.), px(200.), LINE_HEIGHT, total);
        assert_eq!(top.first, 0);
        assert_eq!(top.end, 10 + OVERSCAN_LINES);

        let middle = plan_visible_lines(px(1000.), px(200.), LINE_HEIGHT, total);
        assert_eq!(middle.first, 50 - OVERSCAN_LINES);
        assert!(middle.first <= 50 && 50 < middle.end);

        let bottom_scroll = px((total * 20 - 200) as f32);
        let bottom = plan_visible_lines(bottom_scroll, px(200.), LINE_HEIGHT, total);
        assert_eq!(bottom.end, total);
        assert!(bottom.first + bottom.len() <= total);
    }

    #[test]
    fn overscan_never_requests_beyond_the_document() {
        let planned = plan_visible_lines(px(0.), px(400.), LINE_HEIGHT, 8);
        assert_eq!(planned.first, 0);
        assert_eq!(planned.end, 8);
    }

    #[test]
    fn empty_documents_request_nothing() {
        let planned = plan_visible_lines(px(0.), px(200.), LINE_HEIGHT, 0);
        assert!(planned.is_empty());
    }

    #[test]
    fn ten_mib_document_plans_a_bounded_window() {
        // A 10 MiB single-character-per-line document has ~10 MiB lines; the
        // plan must stay bounded by viewport + overscan regardless.
        let total = 10 * 1024 * 1024;
        let planned = plan_visible_lines(px(5_000_000.), px(600.), LINE_HEIGHT, total);
        // 30 visible lines plus OVERSCAN_LINES on each edge, never more.
        assert_eq!(planned.len(), 30 + 2 * OVERSCAN_LINES);
        assert_eq!(planned.first, 249_994);
        assert_eq!(planned.end, 250_036);
    }

    #[test]
    fn scroll_clamps_to_content_and_zero() {
        let max = maximum_scroll(100, LINE_HEIGHT, px(200.));
        assert_eq!(max, px(1800.));
        assert_eq!(clamp_scroll(px(-50.), 100, LINE_HEIGHT, px(200.)), px(0.));
        assert_eq!(clamp_scroll(px(99_999.), 100, LINE_HEIGHT, px(200.)), max);
        assert_eq!(clamp_scroll(px(50.), 3, LINE_HEIGHT, px(200.)), px(0.));
    }

    #[test]
    fn distant_outline_reveal_uses_logical_lines_not_shaped_cache() {
        let total = 10 * 1024 * 1024;
        let target = total / 2;
        let revealed = reveal_line_scroll(px(0.), target, total, LINE_HEIGHT, px(600.));
        assert_eq!(revealed, px((target as f32 + 1.0) * 20.0 - 600.0));

        let already_visible = reveal_line_scroll(revealed, target, total, LINE_HEIGHT, px(600.0));
        assert_eq!(already_visible, revealed);
        assert_eq!(
            reveal_line_scroll(px(500.0), 0, total, LINE_HEIGHT, px(600.0)),
            px(0.0)
        );
    }

    #[test]
    fn hit_test_y_maps_to_clamped_line_index() {
        assert_eq!(line_index_for_y(px(45.), px(0.), LINE_HEIGHT, 100).get(), 2);
        assert_eq!(
            line_index_for_y(px(-30.), px(40.), LINE_HEIGHT, 100).get(),
            0
        );
        assert_eq!(
            line_index_for_y(px(9_999.), px(0.), LINE_HEIGHT, 12).get(),
            11
        );
    }

    #[test]
    fn layout_keys_distinguish_revision_line_and_font() {
        let mut edited = umark_document::DocumentBuffer::from_text("");
        let transaction = must(
            umark_document::EditTransaction::try_new(
                [umark_document::TextEdit::new(
                    umark_document::SourceSpan::empty_at(Utf8Offset::new(0)),
                    "x",
                )],
                umark_document::Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After),
                umark_document::Selection::collapsed_at(Utf8Offset::new(1), AnchorBias::After),
                umark_document::EditKind::Insert,
                edited.revision(),
            ),
            "transaction builds",
        );
        must(edited.apply_transaction(transaction), "apply edit");
        let later_revision = edited.revision();
        assert_ne!(later_revision, DocumentRevision::INITIAL);
        let base = LayoutKey::new(DocumentRevision::INITIAL, 1, 13, 7);
        let same = LayoutKey::new(DocumentRevision::INITIAL, 1, 13, 7);
        assert_eq!(base, same);
        assert_ne!(base, LayoutKey::new(later_revision, 1, 13, 7));
        assert_ne!(base, LayoutKey::new(DocumentRevision::INITIAL, 2, 13, 7));
        assert_ne!(base, LayoutKey::new(DocumentRevision::INITIAL, 1, 14, 7));
        assert_ne!(base, LayoutKey::new(DocumentRevision::INITIAL, 1, 13, 9));
    }
}
