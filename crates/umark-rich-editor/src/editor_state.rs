//! Renderer state owned by one Rich Editor entity.
//!
//! This state contains no Markdown source, Rope, parsed tree, or Undo stack.
//! The shared document entity and immutable parse remain in [`crate::RichEditor`].

use gpui::{Bounds, FocusHandle, Pixels, Point};
use umark_document::{DocumentRevision, Selection, SourceSpan};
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
    /// Shaped logical line.
    pub shaped: gpui::ShapedLine,
    /// Allocated logical-line height.
    pub height: Pixels,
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
    /// Last viewport bounds in window coordinates.
    pub viewport_bounds: Option<Bounds<Pixels>>,
    /// Variable-height block position index.
    pub block_viewport: BlockViewportIndex,
    /// Mounted block geometry from the latest frame.
    pub layouts: Vec<LaidOutRichBlock>,
    /// Caret bounds from the latest frame, or an on-demand shaped active block.
    pub caret_bounds: Option<Bounds<Pixels>>,
    /// Revision represented by `layouts`.
    pub layout_revision: DocumentRevision,
    /// Requested source reveal retained until a matching projection/frame.
    pub reveal_span: Option<SourceSpan>,
    /// Most recent recoverable error with operation context.
    pub last_error: Option<String>,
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
            viewport_bounds: None,
            block_viewport: BlockViewportIndex::empty(),
            layouts: Vec::new(),
            caret_bounds: None,
            layout_revision: DocumentRevision::INITIAL,
            reveal_span: None,
            last_error: None,
        }
    }

    /// Resets variable block geometry for a new projection.
    pub fn reset_blocks(&mut self, block_count: usize) {
        match BlockViewportIndex::with_estimate(block_count, DEFAULT_BLOCK_HEIGHT) {
            Ok(index) => self.block_viewport = index,
            Err(error) => self.record_error("projection viewport", error),
        }
        self.layouts.clear();
        self.caret_bounds = None;
    }

    /// Replaces the complete theme and invalidates all shaped geometry.
    pub fn replace_theme(&mut self, theme: UmarkTheme) -> bool {
        if self.theme == theme {
            return false;
        }
        self.theme = theme;
        self.layouts.clear();
        self.caret_bounds = None;
        true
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
