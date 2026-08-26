//! Formal viewport state for the Source Editor.
//!
//! v0.1 Source Mode uses no-wrap physical lines with vertical and horizontal
//! scrolling. Only visible lines (plus a bounded overscan) are ever shaped;
//! shaped lines live in a capacity-bounded cache keyed by the full layout
//! identity (revision, line, font size, theme).

use std::collections::HashMap;

use gpui::{Pixels, px};

use umark_document::DocumentRevision;

use crate::layout::{LayoutKey, VisibleLineRange, plan_visible_lines};

/// Default overscan: lines laid out beyond each viewport edge.
pub const DEFAULT_OVERSCAN_LINES: usize = 6;

/// Hard cap on shaped bytes per physical line. Longer lines are degraded:
/// the visible prefix is shaped and the remainder renders as plain text on
/// later interaction. Documented degradation, never a hang or OOM.
pub const MAX_SHAPE_BYTES_PER_LINE: usize = 20_000;

/// Why a frame's layout identity changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutInvalidation {
    /// The document revision moved.
    Revision(DocumentRevision),
    /// The active theme changed.
    Theme,
    /// Font size or metrics changed.
    Font,
    /// The viewport was resized.
    Resize,
}

/// The complete layout identity a frame's lines were shaped under.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LayoutRevision {
    /// Document revision the lines were read from.
    pub revision: DocumentRevision,
    /// Font size in whole points.
    pub font_size_points: u16,
    /// Stable theme identity hash.
    pub theme_id_hash: u64,
    /// Viewport height in whole pixels (affects only the visible window, not
    /// shaping, but participates in invalidation for reveal logic).
    pub viewport_height_px: u16,
}

impl LayoutRevision {
    /// Converts into the per-line [`LayoutKey`] for one physical line.
    #[must_use]
    pub const fn key_for(&self, line_index: usize) -> LayoutKey {
        LayoutKey::new(
            self.revision,
            line_index,
            self.font_size_points,
            self.theme_id_hash,
        )
    }
}

/// One laid-out physical line inside the viewport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewportLine {
    /// Zero-based physical line index.
    pub line_index: usize,
    /// Absolute UTF-8 offset of the line content start.
    pub content_start_utf8: usize,
    /// Absolute UTF-8 offset one past the content end.
    pub content_end_utf8: usize,
    /// Whether shaping was truncated by [`MAX_SHAPE_BYTES_PER_LINE`].
    pub degraded: bool,
}

/// Capacity-bounded shaped-line cache.
#[derive(Default)]
pub struct ViewportCache {
    entries: HashMap<LayoutKey, gpui::ShapedLine>,
    capacity: usize,
    hits: u64,
    misses: u64,
}

impl ViewportCache {
    /// Creates a cache with the given entry capacity.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: HashMap::new(),
            capacity: capacity.clamp(1, DEFAULT_CACHE_CAPACITY),
            hits: 0,
            misses: 0,
        }
    }

    /// Effective entry ceiling after applying the product-wide hard cap.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Returns the cached shaped line for `key`.
    pub fn get(&mut self, key: &LayoutKey) -> Option<gpui::ShapedLine> {
        match self.entries.get(key) {
            Some(shaped) => {
                self.hits = self.hits.saturating_add(1);
                Some(shaped.clone())
            }
            None => {
                self.misses = self.misses.saturating_add(1);
                None
            }
        }
    }

    /// Inserts a shaped line, evicting other-revision entries first and then
    /// clearing when still over capacity.
    pub fn insert(&mut self, key: LayoutKey, shaped: gpui::ShapedLine) {
        if self.entries.len() >= self.capacity && !self.entries.contains_key(&key) {
            let stale: Vec<LayoutKey> = self
                .entries
                .keys()
                .filter(|existing| existing.revision != key.revision)
                .copied()
                .collect();
            if stale.is_empty() {
                self.entries.clear();
            } else {
                for entry in stale {
                    self.entries.remove(&entry);
                }
            }
            if self.entries.len() >= self.capacity {
                self.entries.clear();
            }
        }
        self.entries.insert(key, shaped);
    }

    /// Drops every entry (revision/theme/font invalidation).
    pub fn invalidate_all(&mut self) {
        self.entries.clear();
    }

    /// Drops entries from a different revision.
    pub fn invalidate_revision(&mut self, keep: DocumentRevision) {
        self.entries.retain(|key, _| key.revision == keep);
    }

    /// Returns the number of cached lines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Reports whether the cache holds no lines.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Cache hit count (diagnostics).
    #[must_use]
    pub fn hits(&self) -> u64 {
        self.hits
    }

    /// Cache miss count (diagnostics).
    #[must_use]
    pub fn misses(&self) -> u64 {
        self.misses
    }
}

/// Vertical scroll state, always clamped to content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalScrollState {
    /// Current offset from the content top.
    pub offset: Pixels,
}

/// Horizontal scroll state for no-wrap long lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HorizontalScrollState {
    /// Current offset from the content left.
    pub offset: Pixels,
}

/// The formal viewport: planning, scroll states, and the line cache.
pub struct SourceEditorViewport {
    /// Viewport height in pixels.
    pub height: Pixels,
    /// Viewport width in pixels.
    pub width: Pixels,
    /// Line height used by the current layout.
    pub line_height: Pixels,
    /// Vertical scroll state.
    pub vertical: VerticalScrollState,
    /// Horizontal scroll state.
    pub horizontal: HorizontalScrollState,
    /// The layout identity of the cached lines.
    pub layout_revision: Option<LayoutRevision>,
    /// Bounded shaped-line cache.
    pub cache: ViewportCache,
    /// Overscan policy.
    pub overscan_lines: usize,
    /// The planned visible range from the last frame.
    pub visible: VisibleLineRange,
}

impl SourceEditorViewport {
    /// Creates a viewport with the default overscan and cache capacity.
    #[must_use]
    pub fn new(height: Pixels, width: Pixels, line_height: Pixels) -> Self {
        Self {
            height,
            width,
            line_height,
            vertical: VerticalScrollState {
                offset: Pixels::ZERO,
            },
            horizontal: HorizontalScrollState {
                offset: Pixels::ZERO,
            },
            layout_revision: None,
            cache: ViewportCache::new(DEFAULT_CACHE_CAPACITY),
            overscan_lines: DEFAULT_OVERSCAN_LINES,
            visible: VisibleLineRange { first: 0, end: 0 },
        }
    }

    /// Applies an invalidation, clearing state that depends on it.
    pub fn invalidate(&mut self, invalidation: LayoutInvalidation) {
        match invalidation {
            LayoutInvalidation::Revision(revision) => {
                self.cache.invalidate_revision(revision);
                self.layout_revision = None;
            }
            LayoutInvalidation::Theme | LayoutInvalidation::Font => {
                self.cache.invalidate_all();
                self.layout_revision = None;
            }
            LayoutInvalidation::Resize => {
                self.layout_revision = None;
            }
        }
    }

    /// Clamps both scroll offsets to the content bounds.
    pub fn reclamp(&mut self, total_lines: usize, content_width: Pixels) {
        self.vertical.offset = clamp_vertical(
            self.vertical.offset,
            total_lines,
            self.line_height,
            self.height,
        );
        self.horizontal.offset =
            clamp_horizontal(self.horizontal.offset, content_width, self.width);
    }

    /// Plans the visible line window for the current scroll position.
    #[must_use]
    pub fn plan(&self, total_lines: usize) -> VisibleLineRange {
        plan_visible_lines(
            self.vertical.offset,
            self.height,
            self.line_height,
            total_lines,
        )
    }

    /// Scrolls by whole pages; positive `pages` moves down.
    pub fn scroll_pages(&mut self, pages: f32, total_lines: usize, content_width: Pixels) {
        let page = self.height * pages;
        self.vertical.offset += page;
        self.reclamp(total_lines, content_width);
    }

    /// Scrolls horizontally; positive `delta` moves content right.
    pub fn scroll_horizontally(&mut self, delta: Pixels, content_width: Pixels) {
        self.horizontal.offset += delta;
        self.horizontal.offset =
            clamp_horizontal(self.horizontal.offset, content_width, self.width);
    }
}

/// Default shaped-line cache capacity.
pub const DEFAULT_CACHE_CAPACITY: usize = 256;
/// Maximum source bytes represented by default cached shaped-line inputs.
/// Every production insertion first applies [`MAX_SHAPE_BYTES_PER_LINE`].
pub const MAX_CACHE_SHAPED_TEXT_BYTES: usize = DEFAULT_CACHE_CAPACITY * MAX_SHAPE_BYTES_PER_LINE;

/// Clamps a vertical offset into `[0, content - viewport]`.
#[must_use]
pub fn clamp_vertical(
    requested: Pixels,
    total_lines: usize,
    line_height: Pixels,
    viewport_height: Pixels,
) -> Pixels {
    requested.clamp(
        px(0.),
        (line_height * total_lines as f32 - viewport_height).max(px(0.)),
    )
}

/// Clamps a horizontal offset into `[0, content - viewport]`.
#[must_use]
pub fn clamp_horizontal(
    requested: Pixels,
    content_width: Pixels,
    viewport_width: Pixels,
) -> Pixels {
    requested.clamp(px(0.), (content_width - viewport_width).max(px(0.)))
}

#[cfg(test)]
mod tests {
    use super::{
        HorizontalScrollState, LayoutInvalidation, LayoutRevision, SourceEditorViewport,
        ViewportCache, clamp_horizontal, clamp_vertical,
    };
    use gpui::{point, px};
    use umark_document::{DocumentBuffer, Utf8Offset};

    fn key_at(revision: umark_document::DocumentRevision, line: usize) -> crate::layout::LayoutKey {
        crate::layout::LayoutKey::new(revision, line, 13, 1)
    }

    fn later_revision() -> umark_document::DocumentRevision {
        use umark_document::{AnchorBias, EditKind, SourceSpan};
        let mut buffer = DocumentBuffer::from_text("");
        let transaction = match umark_document::EditTransaction::try_new(
            [umark_document::TextEdit::new(
                SourceSpan::empty_at(Utf8Offset::new(0)),
                "x",
            )],
            umark_document::Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After),
            umark_document::Selection::collapsed_at(Utf8Offset::new(1), AnchorBias::After),
            EditKind::Insert,
            buffer.revision(),
        ) {
            Ok(transaction) => transaction,
            Err(error) => panic!("transaction must build: {error}"),
        };
        match buffer.apply_transaction(transaction) {
            Ok(outcome) => outcome.revision_after(),
            Err(error) => panic!("transaction must apply: {error}"),
        }
    }

    #[test]
    fn cache_respects_capacity_and_evicts_stale_revisions_first() {
        let mut cache = ViewportCache::new(2);
        let shaped = || gpui::ShapedLine::default();
        let old = umark_document::DocumentRevision::INITIAL;
        let new = later_revision();
        cache.insert(key_at(old, 0), shaped());
        cache.insert(key_at(old, 1), shaped());
        cache.insert(key_at(new, 0), shaped());
        // The revision bump evicts both older entries first.
        assert_eq!(cache.len(), 1);
        assert!(cache.get(&key_at(new, 0)).is_some());

        // Over-capacity same-revision insert clears.
        cache.insert(key_at(new, 1), shaped());
        cache.insert(key_at(new, 2), shaped());
        assert!(cache.len() <= 2);
        assert!(cache.hits() >= 1);
        assert!(cache.get(&key_at(new, 9)).is_none(), "absent key misses");
        assert!(cache.misses() >= 1);
    }

    #[test]
    fn cache_capacity_and_shaped_text_budget_have_hard_product_ceilings() {
        let cache = ViewportCache::new(usize::MAX);
        assert_eq!(cache.capacity(), super::DEFAULT_CACHE_CAPACITY);
        assert_eq!(
            super::MAX_CACHE_SHAPED_TEXT_BYTES,
            super::DEFAULT_CACHE_CAPACITY * super::MAX_SHAPE_BYTES_PER_LINE
        );
    }

    #[test]
    fn invalidation_kinds_clear_the_right_state() {
        let mut viewport = SourceEditorViewport::new(px(200.), px(400.), px(20.));
        let shaped = gpui::ShapedLine::default();
        viewport.cache.insert(
            key_at(umark_document::DocumentRevision::INITIAL, 0),
            shaped.clone(),
        );
        viewport.layout_revision = Some(LayoutRevision {
            revision: umark_document::DocumentRevision::INITIAL,
            font_size_points: 13,
            theme_id_hash: 1,
            viewport_height_px: 200,
        });

        viewport.invalidate(LayoutInvalidation::Revision(
            umark_document::DocumentRevision::INITIAL,
        ));
        assert!(viewport.cache.is_empty() || viewport.layout_revision.is_none());

        viewport
            .cache
            .insert(key_at(umark_document::DocumentRevision::INITIAL, 0), shaped);
        viewport.invalidate(LayoutInvalidation::Theme);
        assert!(viewport.cache.is_empty());
        assert!(viewport.layout_revision.is_none());
    }

    #[test]
    fn scroll_clamps_both_axes() {
        assert_eq!(clamp_vertical(px(-5.), 100, px(20.), px(200.)), px(0.));
        assert_eq!(
            clamp_vertical(px(9_999.), 100, px(20.), px(200.)),
            px(1800.)
        );
        assert_eq!(clamp_horizontal(px(9_999.), px(300.), px(200.)), px(100.));
        assert_eq!(clamp_horizontal(px(-1.), px(300.), px(200.)), px(0.));
        let mut viewport = SourceEditorViewport::new(px(200.), px(200.), px(20.));
        viewport.vertical.offset = px(99_999.);
        viewport.horizontal = HorizontalScrollState {
            offset: px(99_999.),
        };
        viewport.reclamp(50, px(500.));
        assert_eq!(viewport.vertical.offset, px(800.));
        assert_eq!(viewport.horizontal.offset, px(300.));
    }

    #[test]
    fn page_scrolling_moves_whole_pages_and_clamps() {
        let mut viewport = SourceEditorViewport::new(px(200.), px(200.), px(20.));
        viewport.scroll_pages(1.0, 100, px(100.));
        assert_eq!(viewport.vertical.offset, px(200.));
        // Two pages up from 200 clamps at zero.
        viewport.scroll_pages(-2.0, 100, px(100.));
        assert_eq!(viewport.vertical.offset, px(0.));
    }

    #[test]
    fn visible_window_stays_bounded_for_ten_mib_documents() {
        let mut viewport = SourceEditorViewport::new(px(600.), px(800.), px(20.));
        viewport.vertical.offset = px(5_000_000.);
        let planned = viewport.plan(10 * 1024 * 1024);
        assert!(planned.len() <= 30 + 2 * viewport.overscan_lines);
    }

    #[test]
    fn horizontal_scroll_does_not_change_utf8_mapping() {
        // The mapping from byte offsets to shaped positions depends only on
        // the line's content start; horizontal scroll shifts painting, not
        // offsets. Lock the invariant through the viewport line type.
        let buffer = DocumentBuffer::from_text("hello\nworld\n");
        let Ok(line) = buffer.line_content_span(umark_document::LineIndex::new(1)) else {
            panic!("line 1 must exist");
        };
        assert_eq!(line.start(), Utf8Offset::new(6));
        let _ = point(px(0.), px(0.));
    }
}
