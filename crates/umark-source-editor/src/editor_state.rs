//! Interactive Source Editor state.
//!
//! The state holds exactly what a view is allowed to own: the interactive
//! [`Selection`] (typed offsets from `umark-document`), focus, desired
//! visual x, viewport geometry, layout cache, and diagnostics. It never holds
//! document text: no `String`, no Rope, no second undo history.

use std::collections::HashMap;

use gpui::{Bounds, FocusHandle, Pixels, Point, px};

use umark_document::{DocumentRevision, Selection};
use umark_theme::UmarkTheme;

use crate::layout::{LayoutKey, VisibleLineRange};
use crate::viewport_geometry::SourceViewportGeometry;

/// Upper bound on cached shaped lines; Step 6D formalizes this into the
/// versioned `ViewportCache`.
const LAYOUT_CACHE_CAPACITY: usize = 256;

/// A shaped line retained for hit testing, IME bounds, and reuse.
#[derive(Clone)]
pub struct LaidOutLine {
    /// The layout key the line was shaped under.
    pub key: LayoutKey,
    /// Physical line index.
    pub line_index: usize,
    /// Absolute UTF-8 offset of the line's content start (after any previous
    /// line ending).
    pub content_start_utf8: usize,
    /// Absolute UTF-8 offset one past the line's content end.
    pub content_end_utf8: usize,
    /// Window-coordinate origin where the line was painted.
    pub origin: Point<Pixels>,
    /// Line height used for painting.
    pub line_height: Pixels,
    /// The platform-shaped line; the source of every x measurement.
    pub shaped: gpui::ShapedLine,
}

/// Bounded cache of shaped lines keyed by full layout identity.
#[derive(Default)]
pub struct LayoutCache {
    entries: HashMap<LayoutKey, gpui::ShapedLine>,
}

impl LayoutCache {
    /// Returns the cached shaped line for `key`, if present.
    pub fn get(&self, key: &LayoutKey) -> Option<gpui::ShapedLine> {
        self.entries.get(key).cloned()
    }

    /// Inserts a shaped line, evicting stale-revision entries once over
    /// capacity.
    pub fn insert(&mut self, key: LayoutKey, shaped: gpui::ShapedLine) {
        if self.entries.len() >= LAYOUT_CACHE_CAPACITY && !self.entries.contains_key(&key) {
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
        }
        self.entries.insert(key, shaped);
    }

    /// Drops every cached line (revision, theme, or font change).
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Everything the Source Editor view owns besides the shared
/// [`umark_document::DocumentBuffer`].
pub struct SourceEditorState {
    /// The interactive directional selection in document offsets.
    pub selection: Selection,
    /// Focus handle participating in GPUI focus routing.
    pub focus_handle: FocusHandle,
    /// Remembered visual x for vertical navigation; `None` until an explicit
    /// horizontal move happens. Vertical navigation itself arrives with
    /// Step 6C keyboard support.
    pub desired_visual_x: Option<Pixels>,
    /// Current vertical scroll offset.
    pub scroll_offset: Pixels,
    /// Current horizontal scroll offset (no-wrap source mode).
    pub horizontal_scroll: Pixels,
    /// Last known element bounds in window coordinates.
    pub viewport_bounds: Option<Bounds<Pixels>>,
    /// Shared gutter/text geometry from the latest frame.
    pub viewport_geometry: Option<SourceViewportGeometry>,
    /// Widest shaped visible line from the latest frame.
    pub widest_shaped_line_width: Pixels,
    /// The physical-line span planned by the last frame.
    pub visible_range: VisibleLineRange,
    /// Document revision whose lines are currently laid out.
    pub last_layout_revision: DocumentRevision,
    /// Lines painted by the last frame, for hit testing and IME bounds.
    pub last_layouts: Vec<LaidOutLine>,
    /// How many visible lines exceeded the shaping cap this frame.
    pub degraded_lines: usize,
    /// Bounded shaped-line cache.
    pub layout_cache: LayoutCache,
    /// Caret rectangle in window coordinates from the last paint.
    pub caret_bounds: Option<Bounds<Pixels>>,
    /// Whether editing is disabled.
    ///
    /// Only [`crate::SourceEditor`] may change this flag so every caller goes
    /// through the public mode API and its redraw notification.
    pub(crate) read_only: bool,
    /// The most recent recoverable error, for diagnostics display.
    pub last_error: Option<String>,
    /// Theme reference; adapters derive renderer colors from it.
    pub theme: UmarkTheme,
}

impl SourceEditorState {
    pub(crate) fn new(focus_handle: FocusHandle, theme: UmarkTheme, selection: Selection) -> Self {
        Self {
            selection,
            focus_handle,
            desired_visual_x: None,
            scroll_offset: Pixels::ZERO,
            horizontal_scroll: Pixels::ZERO,
            viewport_bounds: None,
            viewport_geometry: None,
            widest_shaped_line_width: Pixels::ZERO,
            visible_range: VisibleLineRange { first: 0, end: 0 },
            last_layout_revision: DocumentRevision::INITIAL,
            last_layouts: Vec::new(),
            degraded_lines: 0,
            layout_cache: LayoutCache::default(),
            caret_bounds: None,
            read_only: false,
            last_error: None,
            theme,
        }
    }

    /// Records an error message for diagnostics.
    pub(crate) fn record_error(&mut self, operation: &str, error: impl std::fmt::Display) {
        self.last_error = Some(format!("{operation}: {error}"));
    }

    /// Clears the remembered error after a successful operation.
    pub(crate) fn clear_error(&mut self) {
        self.last_error = None;
    }

    /// Replaces the resolved theme when any semantic token changed.
    ///
    /// Comparing the complete value is intentional: a future runtime theme
    /// may retain its identifier while changing colors or typography.
    pub(crate) fn replace_theme(&mut self, theme: UmarkTheme) -> bool {
        replace_theme_and_invalidate(
            &mut self.theme,
            &mut self.last_layouts,
            &mut self.layout_cache,
            &mut self.caret_bounds,
            theme,
        )
    }

    /// Clamps the interactive selection into the document when its length
    /// shrank underneath it (shared-entity edits, undo from another view).
    pub(crate) fn clamp_selection_to(&mut self, len_bytes: usize) -> bool {
        let limit = umark_document::Utf8Offset::new(len_bytes);
        let anchor = self.selection.anchor.offset.min(limit);
        let head = self.selection.head.offset.min(limit);
        if anchor == self.selection.anchor.offset && head == self.selection.head.offset {
            return false;
        }
        self.selection = Selection::new(
            umark_document::TextAnchor::new(anchor, self.selection.anchor.bias),
            umark_document::TextAnchor::new(head, self.selection.head.bias),
        );
        true
    }

    /// Returns the theme-derived editor line height in pixels (1 pt per px).
    #[must_use]
    pub fn editor_line_height(&self) -> Pixels {
        px(self.theme.typography.editor.text.line_height)
    }
}

/// Applies one semantic-theme transition to layout-bearing editor state.
///
/// Kept independent of the GPUI focus handle so the complete-value and cache
/// invalidation contract remains directly testable without GPUI's optional
/// test-support feature.
pub(crate) fn replace_theme_and_invalidate(
    current: &mut UmarkTheme,
    last_layouts: &mut Vec<LaidOutLine>,
    layout_cache: &mut LayoutCache,
    caret_bounds: &mut Option<Bounds<Pixels>>,
    replacement: UmarkTheme,
) -> bool {
    if *current == replacement {
        return false;
    }
    *current = replacement;
    last_layouts.clear();
    layout_cache.clear();
    *caret_bounds = None;
    true
}
