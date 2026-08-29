//! Renderer state owned by one Rich Editor entity.
//!
//! This state contains no Markdown source, Rope, parsed tree, or Undo stack.
//! The shared document entity and immutable parse remain in [`crate::RichEditor`].

use std::collections::BTreeMap;

use gpui::{Bounds, FocusHandle, Pixels, Point};
use umark_document::{DocumentRevision, Selection, SourceSpan};
use umark_render_model::RenderNodeId;
use umark_theme::UmarkTheme;

use crate::selection_geometry::TextBoundaryIndex;
use crate::virtualization::{BlockViewportIndex, DEFAULT_BLOCK_HEIGHT};
use crate::visual_text_index::{VisualUtf8Offset, VisualUtf16Offset};

/// One logical visual line within a mounted Rich block.
#[derive(Clone)]
pub struct LaidOutRichLine {
    /// Global visual UTF-8 start of line content.
    pub visual_utf8_start: VisualUtf8Offset,
    /// Global visual UTF-16 start of line content.
    pub visual_utf16_start: VisualUtf16Offset,
    /// Global visual UTF-16 start of the following logical line, including the
    /// current CRLF/LF/CR delimiter. Equal to content end for the last line.
    pub next_visual_utf16_start: VisualUtf16Offset,
    /// Boundary map for text passed to GPUI shaping (never contains CR/LF).
    pub boundaries: TextBoundaryIndex,
    /// Window-coordinate text origin.
    pub origin: Point<Pixels>,
    /// Horizontal text inset from `origin`, shared by paint and input geometry.
    pub text_inset_x: Pixels,
    /// Optional horizontal text clip for a fenced-code body.
    pub text_clip_bounds: Option<Bounds<Pixels>>,
    /// Optional complete fenced-code box accepted by pointer hit testing.
    pub interaction_bounds: Option<Bounds<Pixels>>,
    /// Semantic fenced-code owner for independent horizontal scrolling.
    pub horizontal_scroll_owner: Option<umark_render_model::RenderNodeId>,
    /// Shaped logical line.
    pub shaped: gpui::ShapedLine,
    /// Allocated logical-line height.
    pub height: Pixels,
    /// Line-local UTF-8 ranges of rendered inline-code content, painted as
    /// rounded background pills behind the shaped text.
    pub inline_code_ranges: Vec<core::ops::Range<usize>>,
}

impl LaidOutRichLine {
    /// Global visual UTF-16 end of shaped content before a line delimiter.
    #[must_use]
    pub fn content_visual_utf16_end(&self) -> VisualUtf16Offset {
        VisualUtf16Offset::new(
            self.visual_utf16_start
                .get()
                .saturating_add(self.boundaries.len_utf16()),
        )
    }

    /// Whether this line owns a visual position up to the next line start.
    #[must_use]
    pub fn contains_visual_utf16(&self, offset: VisualUtf16Offset) -> bool {
        self.visual_utf16_start.get() <= offset.get()
            && offset.get() < self.next_visual_utf16_start.get()
    }
}

/// One mounted, shaped Rich block used consistently by painting, hit testing,
/// selection, and IME candidate geometry.
#[derive(Clone)]
pub struct LaidOutRichBlock {
    /// Projected block index.
    pub block_index: usize,
    /// Exact source extent represented by the block.
    pub source_span: SourceSpan,
    /// Global visual UTF-8 start.
    pub visual_utf8_start: VisualUtf8Offset,
    /// Global visual UTF-16 start.
    pub visual_utf16_start: VisualUtf16Offset,
    /// Global visual UTF-16 exclusive end, including any block separator.
    pub visual_utf16_end: VisualUtf16Offset,
    /// Window-coordinate block origin.
    pub origin: Point<Pixels>,
    /// Total measured block height.
    pub height: Pixels,
    /// Logical lines in exact virtual-text order.
    pub lines: Vec<LaidOutRichLine>,
}

/// Interactive semantic surface painted independently of projected fallback
/// text. These bounds keep pointer behavior aligned with the exact structured
/// control visible in the current frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StructuredHitTargetKind {
    /// Atomic task checkbox.
    TaskCheckbox,
    /// Atomic image surface.
    Image,
    /// Native read-only table.
    Table,
}

/// One window-space structured-presentation hit target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StructuredHitTarget {
    /// Projected block that owns the semantic region.
    pub block_index: usize,
    /// Exact canonical source identity.
    pub source_span: SourceSpan,
    /// Interaction behavior for this target.
    pub kind: StructuredHitTargetKind,
    /// Window-space target bounds from the latest frame.
    pub bounds: Bounds<Pixels>,
}

impl LaidOutRichBlock {
    /// Whether a visual caret position belongs to this block.
    #[must_use]
    pub fn contains_visual_utf16(&self, offset: VisualUtf16Offset) -> bool {
        self.visual_utf16_start <= offset && offset <= self.visual_utf16_end
    }
}

/// Interactive and frame-local state for one Rich Editor view.
pub struct RichEditorState {
    /// Directional canonical source selection.
    pub selection: Selection,
    /// Focus route used by the native text system.
    pub focus_handle: FocusHandle,
    /// Resolved complete semantic theme.
    pub theme: UmarkTheme,
    /// Whether all mutation callbacks fail closed.
    pub read_only: bool,
    /// Collapsed-caret inline format waiting for or extending committed text.
    pub pending_inline_format: Option<crate::pending_format::PendingInlineFormat>,
    /// Projection cannot accept structure-sensitive edits until a matching
    /// committed parse arrives.
    pub pending_reparse: bool,
    /// Vertical scroll offset in logical pixels.
    pub scroll_y: Pixels,
    /// Per-semantic-block horizontal overflow offsets for code and tables.
    ///
    /// The map contains geometry only; it never owns source or rendered text.
    pub horizontal_scroll_x: BTreeMap<RenderNodeId, Pixels>,
    /// Intrinsic structured horizontal extent for mounted table blocks.
    ///
    /// Unlike shaped fallback text width, this is produced by the native table
    /// presentation plan and therefore remains authoritative while the table
    /// source spelling is suppressed.
    pub presentation_horizontal_extent: BTreeMap<RenderNodeId, Pixels>,
    /// Last viewport bounds in window coordinates.
    pub viewport_bounds: Option<Bounds<Pixels>>,
    /// Variable-height block position index.
    pub block_viewport: BlockViewportIndex,
    /// Mounted block geometry from the latest frame.
    pub layouts: Vec<LaidOutRichBlock>,
    /// Structured controls from the latest frame for exact pointer routing.
    pub structured_hit_targets: Vec<StructuredHitTarget>,
    /// Parser-proven editable rows from final mounted shape geometry.
    pub focused_syntax_hit_targets: Vec<crate::focused_syntax::FocusedSyntaxHitTarget>,
    /// Exact hovered native table, used for its bounded Split-mode hint.
    pub hovered_table: Option<SourceSpan>,
    /// Caret bounds from the latest frame, or an on-demand shaped active block.
    pub caret_bounds: Option<Bounds<Pixels>>,
    /// Revision represented by `layouts`.
    pub layout_revision: DocumentRevision,
    /// Requested source reveal retained until a matching projection/frame.
    pub reveal_span: Option<SourceSpan>,
    /// Most recent recoverable error with operation context.
    pub last_error: Option<String>,
    /// Most recent wheel/trackpad routing decision. Geometry only; no text.
    pub last_scroll_diagnostic: Option<crate::scrolling::RichScrollDiagnostic>,
    /// Most recent source-anchored viewport correction. Geometry only.
    pub last_viewport_reveal_diagnostic:
        Option<crate::viewport_reveal::RichViewportRevealDiagnostic>,
}

impl RichEditorState {
    /// Creates state for an editor that may not yet have its first parse.
    pub fn new(focus_handle: FocusHandle, theme: UmarkTheme, selection: Selection) -> Self {
        Self {
            selection,
            focus_handle,
            theme,
            read_only: false,
            pending_inline_format: None,
            pending_reparse: true,
            scroll_y: Pixels::ZERO,
            horizontal_scroll_x: BTreeMap::new(),
            presentation_horizontal_extent: BTreeMap::new(),
            viewport_bounds: None,
            block_viewport: BlockViewportIndex::empty(),
            layouts: Vec::new(),
            structured_hit_targets: Vec::new(),
            focused_syntax_hit_targets: Vec::new(),
            hovered_table: None,
            caret_bounds: None,
            layout_revision: DocumentRevision::INITIAL,
            reveal_span: None,
            last_error: None,
            last_scroll_diagnostic: None,
            last_viewport_reveal_diagnostic: None,
        }
    }

    /// Resets variable block geometry for a new projection.
    pub fn reset_blocks(&mut self, block_count: usize) {
        match BlockViewportIndex::with_estimate(block_count, DEFAULT_BLOCK_HEIGHT) {
            Ok(index) => self.block_viewport = index,
            Err(error) => self.record_error("projection viewport", error),
        }
        self.layouts.clear();
        self.presentation_horizontal_extent.clear();
        self.structured_hit_targets.clear();
        self.focused_syntax_hit_targets.clear();
        self.hovered_table = None;
        self.caret_bounds = None;
    }

    /// Invalidates one block's height without discarding measurements for
    /// unrelated blocks. The current scroll anchor is retained across the
    /// local prefix change.
    pub fn invalidate_block_measurement(&mut self, block_index: usize) -> bool {
        let scroll_y = f32::from(self.scroll_y);
        let scroll_anchor = self.block_viewport.block_at_y(scroll_y).and_then(|block| {
            self.block_viewport
                .block_top(block)
                .map(|top| (block, (scroll_y - top).max(0.0)))
        });
        let changed = match self
            .block_viewport
            .invalidate_measurement(block_index, DEFAULT_BLOCK_HEIGHT)
        {
            Ok(changed) => changed,
            Err(error) => {
                self.record_error("focused block measurement invalidation", error);
                false
            }
        };
        if changed
            && let Some((anchor_block, within)) = scroll_anchor
            && let (Some(top), Some(height)) = (
                self.block_viewport.block_top(anchor_block),
                self.block_viewport.block_height(anchor_block),
            )
        {
            self.scroll_y = gpui::px(top + within.min(height));
        }
        changed
    }

    /// Drops frame-local paint geometry only for one changed block.
    pub fn invalidate_block_layout(&mut self, block_index: usize) {
        self.layouts
            .retain(|layout| layout.block_index != block_index);
        self.structured_hit_targets
            .retain(|target| target.block_index != block_index);
        self.focused_syntax_hit_targets
            .retain(|target| target.owner_block_index != block_index);
        self.hovered_table = None;
        self.caret_bounds = None;
    }

    /// Drops frame-local geometry at and after a block whose visual length or
    /// measured height changed. Later blocks retain the same source identity,
    /// but their global visual prefixes and window-space origins are stale.
    pub fn invalidate_layouts_from(&mut self, block_index: usize) {
        self.layouts
            .retain(|layout| layout.block_index < block_index);
        self.structured_hit_targets
            .retain(|target| target.block_index < block_index);
        self.focused_syntax_hit_targets
            .retain(|target| target.owner_block_index < block_index);
        self.presentation_horizontal_extent.clear();
        self.hovered_table = None;
        self.caret_bounds = None;
    }

    /// Clears frame-local paint data while retaining the measured height
    /// index across a projection revision with unchanged block structure.
    pub fn invalidate_layouts_preserving_measurements(&mut self) {
        self.layouts.clear();
        self.presentation_horizontal_extent.clear();
        self.structured_hit_targets.clear();
        self.focused_syntax_hit_targets.clear();
        self.hovered_table = None;
        self.caret_bounds = None;
    }

    /// Replaces the complete theme and invalidates all shaped geometry.
    pub fn replace_theme(&mut self, theme: UmarkTheme) -> bool {
        if self.theme == theme {
            return false;
        }
        self.theme = theme;
        self.layouts.clear();
        self.structured_hit_targets.clear();
        self.focused_syntax_hit_targets.clear();
        self.caret_bounds = None;
        true
    }

    /// Returns the horizontal overflow offset for one semantic block.
    #[must_use]
    pub fn horizontal_scroll_for(&self, node_id: RenderNodeId) -> Pixels {
        self.horizontal_scroll_x
            .get(&node_id)
            .copied()
            .unwrap_or(Pixels::ZERO)
    }

    /// Updates one semantic block's non-negative horizontal offset.
    pub fn set_horizontal_scroll(&mut self, node_id: RenderNodeId, offset: Pixels) -> bool {
        let offset = if offset < Pixels::ZERO {
            Pixels::ZERO
        } else {
            offset
        };
        if self.horizontal_scroll_for(node_id) == offset {
            return false;
        }
        if offset == Pixels::ZERO {
            self.horizontal_scroll_x.remove(&node_id);
        } else {
            self.horizontal_scroll_x.insert(node_id, offset);
        }
        true
    }

    /// Returns the intrinsic native-presentation width for a mounted block.
    #[must_use]
    pub fn presentation_horizontal_extent_for(&self, node_id: RenderNodeId) -> Pixels {
        self.presentation_horizontal_extent
            .get(&node_id)
            .copied()
            .unwrap_or(Pixels::ZERO)
    }

    /// Records an observable recoverable error.
    pub fn record_error(&mut self, operation: &str, error: impl core::fmt::Display) {
        self.last_error = Some(format!("{operation}: {error}"));
    }

    /// Clears the last recoverable error after a successful path.
    pub fn clear_error(&mut self) {
        self.last_error = None;
    }
}
