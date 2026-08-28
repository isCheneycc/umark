//! Stateful native GPUI preview entity.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, KeyDownEvent,
    ListAlignment, ListOffset, ListScrollEvent, ListSizingBehavior, ListState, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, list, prelude::*, px,
};
use umark_render_model::{
    RenderBlock, RenderBlockKind, RenderDocument, RenderInline, RenderInlineKind, RenderNodeId,
};
use umark_theme::{ThemeId, UmarkTheme};

use crate::block_renderer::{block_exceeds_budget, render_block};
use crate::heading_geometry::HeadingLayoutRegistry;
use crate::image_renderer::{
    MAX_CACHED_IMAGE_COUNT, MAX_CACHED_IMAGE_PIXELS, MAX_CONCURRENT_IMAGE_REQUESTS,
    PreviewImageLoadState, PreviewImageResourceUsage, bounded_failure_message,
};
use crate::inline_renderer::color_to_hsla;
use crate::link_handler::PreviewLink;
use crate::virtualization::PreviewViewport;

const CONTENT_MAX_WIDTH: f32 = 820.0;
const CONTENT_HORIZONTAL_PADDING: f32 = 48.0;
const LIST_OVERDRAW: f32 = 480.0;

/// Renderer-neutral preview position used for presentation persistence.
///
/// The index identifies the top-level render block at the viewport top. The
/// offset is measured downward from that block's start in logical pixels.
/// [`NativePreview::restore_scroll_position`] validates and clamps values at
/// the renderer boundary, so this type does not expose GPUI geometry.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreviewScrollPosition {
    /// Top-level block at the viewport top.
    pub top_level_index: usize,
    /// Non-negative logical-pixel offset into the top-level block.
    pub offset_within_block: f32,
}

impl PreviewScrollPosition {
    /// Creates a renderer-neutral preview position.
    ///
    /// Validation is intentionally performed when the position is restored,
    /// because public persistence DTOs may contain untrusted floating-point
    /// values.
    #[must_use]
    pub const fn new(top_level_index: usize, offset_within_block: f32) -> Self {
        Self {
            top_level_index,
            offset_within_block,
        }
    }
}

/// Events emitted by the native preview without performing external effects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreviewEvent {
    /// Keyboard focus entered or left the native preview.
    FocusChanged {
        /// Whether the preview currently owns keyboard focus.
        focused: bool,
    },
    /// The heading nearest the visible top changed.
    VisibleHeadingChanged(Option<RenderNodeId>),
    /// A classified link was activated; the application decides what to do.
    LinkActivated(PreviewLink),
    /// Code was copied through the native clipboard and is observable by the shell.
    CopyCodeRequested(String),
    /// An inert image placeholder asks the application to resolve bytes.
    ImageResourceRequested {
        /// Image inline identity.
        node_id: RenderNodeId,
        /// Unresolved destination from the render model.
        destination: String,
    },
    /// A secondary click asks the application to reveal a local image path.
    ImageRevealRequested {
        /// Image inline identity.
        node_id: RenderNodeId,
        /// Unresolved destination from the render model.
        destination: String,
    },
    /// The renderer-neutral preview scroll position changed.
    ///
    /// The event carries no geometry. Consumers can capture the current value
    /// through [`NativePreview::capture_scroll_position`].
    ScrollPositionChanged,
}

/// Indexed, renderer-owned metadata around an immutable render document.
#[derive(Clone, Debug)]
pub struct PreviewDocumentState {
    document: Arc<RenderDocument>,
    top_level_by_node: HashMap<RenderNodeId, usize>,
    headings: Vec<(usize, RenderNodeId)>,
    image_top_levels: HashMap<RenderNodeId, usize>,
}

impl PreviewDocumentState {
    /// Indexes block identities without copying semantic strings.
    #[must_use]
    pub fn new(document: Arc<RenderDocument>) -> Self {
        let mut top_level_by_node = HashMap::new();
        let mut headings = Vec::new();
        let mut image_top_levels = HashMap::new();
        for (top_level_index, block) in document.blocks.iter().enumerate() {
            index_block(
                block,
                top_level_index,
                &mut top_level_by_node,
                &mut headings,
                &mut image_top_levels,
            );
        }
        Self {
            document,
            top_level_by_node,
            headings,
            image_top_levels,
        }
    }

    /// Immutable shared render-document snapshot.
    #[must_use]
    pub fn document(&self) -> &Arc<RenderDocument> {
        &self.document
    }

    /// Top-level block containing a block or heading node.
    #[must_use]
    pub fn top_level_index_for_node(&self, node_id: RenderNodeId) -> Option<usize> {
        self.top_level_by_node.get(&node_id).copied()
    }

    /// Top-level identity containing a block or heading node.
    #[must_use]
    pub fn top_level_node_for_node(&self, node_id: RenderNodeId) -> Option<RenderNodeId> {
        let index = self.top_level_index_for_node(node_id)?;
        self.document.blocks.get(index).map(|block| block.id)
    }

    /// Heading at or immediately before a top-level visible position.
    #[must_use]
    pub fn visible_heading_at(&self, top_level_index: usize) -> Option<RenderNodeId> {
        self.headings
            .iter()
            .find(|(index, _)| *index == top_level_index)
            .or_else(|| {
                self.headings
                    .iter()
                    .rev()
                    .find(|(index, _)| *index < top_level_index)
            })
            .map(|(_, node_id)| *node_id)
    }

    fn visible_heading_before(&self, top_level_index: usize) -> Option<RenderNodeId> {
        self.headings
            .iter()
            .rev()
            .find(|(index, _)| *index < top_level_index)
            .map(|(_, node_id)| *node_id)
    }

    fn is_heading(&self, node_id: RenderNodeId) -> bool {
        self.headings
            .iter()
            .any(|(_, heading_id)| *heading_id == node_id)
    }

    /// Whether an image node and its destination exist in this snapshot.
    #[must_use]
    pub fn image_destination(&self, node_id: RenderNodeId) -> Option<&str> {
        let top_level_index = self.image_top_levels.get(&node_id)?;
        let block = self.document.blocks.get(*top_level_index)?;
        find_image_destination(block, node_id)
    }

    fn image_top_level_index(&self, node_id: RenderNodeId) -> Option<usize> {
        self.image_top_levels.get(&node_id).copied()
    }
}

/// Native, read-only GPUI Markdown preview.
///
/// The entity owns no Markdown source, parser AST, document buffer, workspace,
/// path, or file-system capability. Updating the shared render snapshot keeps
/// the entity, focus handle, and native variable-height list state alive.
pub struct NativePreview {
    document: Arc<RenderDocument>,
    document_state: PreviewDocumentState,
    theme: UmarkTheme,
    viewport: PreviewViewport,
    visible_heading: Option<RenderNodeId>,
    pending_scroll_restore: Option<PreviewScrollPosition>,
    last_reported_scroll_position: PreviewScrollPosition,
    pending_reveal: Option<RenderNodeId>,
    pending_reveal_frames: u8,
    heading_geometry_refresh_pending: bool,
    heading_geometry_refresh_frames: u8,
    image_states: HashMap<RenderNodeId, PreviewImageLoadState>,
    image_pixels: HashMap<RenderNodeId, u64>,
    cached_image_pixels: u64,
    last_image_resource_diagnostic: Option<String>,
    list_state: ListState,
    heading_layouts: HeadingLayoutRegistry,
    focus_handle: FocusHandle,
    focus_observed: bool,
}

impl EventEmitter<PreviewEvent> for NativePreview {}

impl Focusable for NativePreview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl NativePreview {
    /// Creates a persistent preview entity over one immutable shared document.
    #[must_use]
    pub fn new(document: Arc<RenderDocument>, theme: UmarkTheme, cx: &mut Context<Self>) -> Self {
        let viewport = PreviewViewport::default();
        let list_state =
            ListState::new(document.blocks.len(), ListAlignment::Top, px(LIST_OVERDRAW));
        list_state.set_scroll_handler(cx.listener(|preview, event, _, cx| {
            preview.handle_list_scroll(event, cx);
        }));
        Self {
            document: Arc::clone(&document),
            document_state: PreviewDocumentState::new(document),
            theme,
            viewport,
            visible_heading: None,
            pending_scroll_restore: None,
            last_reported_scroll_position: PreviewScrollPosition::default(),
            pending_reveal: None,
            pending_reveal_frames: 0,
            heading_geometry_refresh_pending: true,
            heading_geometry_refresh_frames: 0,
            image_states: HashMap::new(),
            image_pixels: HashMap::new(),
            cached_image_pixels: 0,
            last_image_resource_diagnostic: None,
            list_state,
            heading_layouts: HeadingLayoutRegistry::default(),
            focus_handle: cx.focus_handle().tab_stop(true),
            focus_observed: false,
        }
    }

    /// Current shared render document.
    #[must_use]
    pub fn document(&self) -> &Arc<RenderDocument> {
        &self.document
    }

    /// Current resolved theme identifier.
    #[must_use]
    pub fn resolved_theme_id(&self) -> &ThemeId {
        &self.theme.id
    }

    /// Current viewport geometry.
    #[must_use]
    pub const fn viewport(&self) -> PreviewViewport {
        self.viewport
    }

    /// Heading nearest the viewport top.
    #[must_use]
    pub const fn visible_heading(&self) -> Option<RenderNodeId> {
        self.visible_heading
    }

    /// Captures the current renderer-neutral preview position without
    /// materializing Markdown or exposing the GPUI list state.
    ///
    /// When a position was restored while the accepted document was empty,
    /// the pending value is returned until a non-empty document can apply it.
    #[must_use]
    pub fn capture_scroll_position(&self) -> PreviewScrollPosition {
        if let Some(pending) = self.pending_scroll_restore {
            return pending;
        }
        let logical = self.list_state.logical_scroll_top();
        self.normalize_scroll_position(PreviewScrollPosition::new(
            logical.item_ix,
            f32::from(logical.offset_in_item),
        ))
        .unwrap_or_default()
    }

    /// Restores a renderer-neutral preview position without moving focus.
    ///
    /// Non-finite offsets are rejected without mutation. Finite offsets are
    /// made non-negative and the block index is clamped to the accepted render
    /// document. If that document is empty, the normalized request remains
    /// pending and is applied to the next non-empty accepted document.
    ///
    /// Returns `true` only when the effective or pending position changed.
    pub fn restore_scroll_position(
        &mut self,
        position: PreviewScrollPosition,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(position) = self.normalize_scroll_position(position) else {
            return false;
        };
        if self.capture_scroll_position() == position {
            return false;
        }
        if self.document.blocks.is_empty() {
            self.pending_scroll_restore = Some(position);
            self.publish_scroll_position_if_changed(cx);
            cx.notify();
            return true;
        }

        self.pending_scroll_restore = Some(position);
        self.list_state.scroll_to(ListOffset {
            item_ix: position.top_level_index,
            offset_in_item: px(0.0),
        });
        self.try_apply_pending_scroll_restore();
        self.sync_viewport_from_list();
        self.mark_heading_geometry_dirty();
        self.publish_scroll_position_if_changed(cx);
        self.refresh_visible_heading_at(position.top_level_index, cx);
        cx.notify();
        true
    }

    /// Replaces the immutable render snapshot without reconstructing this entity.
    ///
    /// A matching semantic top-level anchor is retained when possible. A
    /// pending reveal that no longer exists is cleared safely.
    pub fn set_document(&mut self, document: Arc<RenderDocument>, cx: &mut Context<Self>) -> bool {
        if Arc::ptr_eq(&self.document, &document) {
            return false;
        }
        let previous_count = self.document.blocks.len();
        let previous_scroll = self.list_state.logical_scroll_top();
        let previous_fraction = if previous_count > 0 {
            previous_scroll.item_ix.min(previous_count) as f64 / previous_count as f64
        } else {
            0.0_f64
        };

        self.document = Arc::clone(&document);
        self.document_state = PreviewDocumentState::new(document);
        self.image_states.clear();
        self.image_pixels.clear();
        self.cached_image_pixels = 0;
        self.last_image_resource_diagnostic = None;
        self.pending_reveal = None;
        self.pending_reveal_frames = 0;
        self.heading_geometry_refresh_pending = true;
        self.heading_geometry_refresh_frames = 0;
        self.heading_layouts.clear();
        self.list_state.reset(self.document.blocks.len());
        let pending_restore = self
            .pending_scroll_restore
            .and_then(|position| self.normalize_scroll_position(position));
        self.pending_scroll_restore = pending_restore;
        let fallback_index = ((self.document.blocks.len() as f64 * previous_fraction).floor()
            as usize)
            .min(self.document.blocks.len().saturating_sub(1));
        let target =
            pending_restore.unwrap_or_else(|| PreviewScrollPosition::new(fallback_index, 0.0));
        self.list_state.scroll_to(ListOffset {
            item_ix: target.top_level_index,
            offset_in_item: px(0.0),
        });
        self.try_apply_pending_scroll_restore();
        let new_visible_heading = self
            .document_state
            .visible_heading_at(target.top_level_index);
        self.visible_heading = new_visible_heading;
        cx.emit(PreviewEvent::VisibleHeadingChanged(new_visible_heading));
        self.publish_scroll_position_if_changed(cx);
        cx.notify();
        true
    }

    /// Applies a semantic theme in place and invalidates theme-sensitive measurements.
    pub fn set_theme(&mut self, theme: UmarkTheme, cx: &mut Context<Self>) -> bool {
        if self.theme == theme {
            return false;
        }
        self.theme = theme;
        self.list_state.remeasure();
        self.heading_geometry_refresh_pending = true;
        self.heading_geometry_refresh_frames = 0;
        cx.notify();
        true
    }

    /// Reveals a block or nested heading without moving keyboard focus.
    pub fn reveal_node(&mut self, node_id: RenderNodeId, cx: &mut Context<Self>) -> bool {
        let Some(top_level_index) = self.document_state.top_level_index_for_node(node_id) else {
            return false;
        };
        self.pending_scroll_restore = None;
        if self.document_state.is_heading(node_id) {
            self.pending_reveal = Some(node_id);
            self.pending_reveal_frames = 0;
            if !self.finish_pending_reveal() {
                self.list_state.scroll_to_reveal_item(top_level_index);
            }
        } else {
            self.pending_reveal = None;
            self.list_state.scroll_to_reveal_item(top_level_index);
        }
        self.mark_heading_geometry_dirty();
        self.refresh_visible_heading_at(top_level_index, cx);
        self.publish_scroll_position_if_changed(cx);
        cx.notify();
        true
    }

    /// Scrolls to the document start without stealing focus.
    pub fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.pending_scroll_restore = None;
        self.list_state.scroll_to(ListOffset::default());
        self.viewport.scroll_y = 0.0;
        self.mark_heading_geometry_dirty();
        self.refresh_visible_heading_at(0, cx);
        self.publish_scroll_position_if_changed(cx);
        cx.notify();
    }

    /// Emits a classified link event; no browser or system API is invoked.
    pub fn activate_link(&mut self, link: PreviewLink, cx: &mut Context<Self>) {
        cx.emit(PreviewEvent::LinkActivated(link));
    }

    /// Emits the observable code-copy event after the GPUI clipboard write.
    pub fn copy_code_requested(&mut self, code: String, cx: &mut Context<Self>) {
        cx.emit(PreviewEvent::CopyCodeRequested(code));
    }

    /// Requests an image resource exactly once until its state is reset or failed.
    pub fn request_image_resource(
        &mut self,
        node_id: RenderNodeId,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(
            self.image_states.get(&node_id),
            Some(PreviewImageLoadState::Loading | PreviewImageLoadState::Loaded(_))
        ) {
            return false;
        }
        let Some(destination) = self.document_state.image_destination(node_id) else {
            return false;
        };
        if self.image_pixels.len() >= MAX_CACHED_IMAGE_COUNT {
            self.record_image_failure(
                node_id,
                format!(
                    "document image cache already contains the maximum of {MAX_CACHED_IMAGE_COUNT} images"
                ),
                cx,
            );
            return false;
        }
        if self.cached_image_pixels >= MAX_CACHED_IMAGE_PIXELS {
            self.record_image_failure(
                node_id,
                format!("document image cache reached its {MAX_CACHED_IMAGE_PIXELS}-pixel limit"),
                cx,
            );
            return false;
        }
        if self.loading_image_count() >= MAX_CONCURRENT_IMAGE_REQUESTS {
            self.last_image_resource_diagnostic = Some(format!(
                "local image request deferred because this document already has {MAX_CONCURRENT_IMAGE_REQUESTS} jobs in flight"
            ));
            cx.notify();
            return false;
        }
        let destination = destination.to_owned();
        self.image_states
            .insert(node_id, PreviewImageLoadState::Loading);
        if let Some(index) = self.document_state.image_top_level_index(node_id) {
            self.list_state
                .remeasure_items(index..index.saturating_add(1));
        }
        cx.emit(PreviewEvent::ImageResourceRequested {
            node_id,
            destination,
        });
        cx.notify();
        true
    }

    /// Emits a renderer-neutral request to reveal one image resource.
    ///
    /// Preview retains no filesystem capability. The application layer must
    /// resolve this destination against the current, generation-checked
    /// document path before invoking a platform integration.
    pub fn request_image_reveal(&mut self, node_id: RenderNodeId, cx: &mut Context<Self>) -> bool {
        let Some(destination) = self.document_state.image_destination(node_id) else {
            return false;
        };
        cx.emit(PreviewEvent::ImageRevealRequested {
            node_id,
            destination: destination.to_owned(),
        });
        true
    }

    /// Clears path-sensitive image requests and decoded resources in place.
    ///
    /// This preserves the Preview entity and scroll state while forcing
    /// visible images to be requested again after their source document moves.
    pub fn invalidate_image_resources(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = !self.image_states.is_empty()
            || !self.image_pixels.is_empty()
            || self.cached_image_pixels != 0
            || self.last_image_resource_diagnostic.is_some();
        self.image_states.clear();
        self.image_pixels.clear();
        self.cached_image_pixels = 0;
        self.last_image_resource_diagnostic = None;
        for top_level_index in self.document_state.image_top_levels.values().copied() {
            self.list_state
                .remeasure_items(top_level_index..top_level_index.saturating_add(1));
        }
        cx.notify();
        changed
    }

    /// Installs validated local image bytes supplied by the application layer.
    ///
    /// Preview never resolves a path or performs I/O. The existing image node
    /// must still belong to the current render snapshot; otherwise a stale
    /// resource completion is rejected.
    pub fn set_image_loaded(
        &mut self,
        node_id: RenderNodeId,
        image: Arc<gpui::RenderImage>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.document_state.image_destination(node_id).is_none() {
            return false;
        }
        if !matches!(
            self.image_states.get(&node_id),
            Some(PreviewImageLoadState::Loading)
        ) {
            self.last_image_resource_diagnostic = Some(format!(
                "image completion rejected because node {} was not loading",
                node_id.get()
            ));
            cx.notify();
            return false;
        }
        let image_pixels = match decoded_image_pixels(&image) {
            Ok(image_pixels) => image_pixels,
            Err(message) => {
                self.record_image_failure(node_id, message.to_owned(), cx);
                return true;
            }
        };
        let proposed_pixels = match validate_image_cache_reservation(
            self.image_pixels.len(),
            self.cached_image_pixels,
            image_pixels,
        ) {
            Ok(proposed_pixels) => proposed_pixels,
            Err(error) => {
                self.record_image_failure(node_id, error.message(), cx);
                return true;
            }
        };
        self.cached_image_pixels = proposed_pixels;
        self.image_pixels.insert(node_id, image_pixels);
        self.image_states
            .insert(node_id, PreviewImageLoadState::Loaded(image));
        if let Some(index) = self.document_state.image_top_level_index(node_id) {
            self.list_state
                .remeasure_items(index..index.saturating_add(1));
        }
        cx.notify();
        true
    }

    /// Marks an image placeholder as failed with a user-facing error.
    pub fn set_image_failed(
        &mut self,
        node_id: RenderNodeId,
        message: String,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.document_state.image_destination(node_id).is_none() {
            return false;
        }
        self.record_image_failure(node_id, message, cx);
        true
    }

    /// Current image placeholder state.
    #[must_use]
    pub fn image_state(&self, node_id: RenderNodeId) -> PreviewImageLoadState {
        self.image_states
            .get(&node_id)
            .cloned()
            .unwrap_or(PreviewImageLoadState::AwaitingRequest)
    }

    /// Current per-document image request and decoded-cache use.
    #[must_use]
    pub fn image_resource_usage(&self) -> PreviewImageResourceUsage {
        PreviewImageResourceUsage {
            loading_count: self.loading_image_count(),
            cached_count: self.image_pixels.len(),
            cached_pixels: self.cached_image_pixels,
        }
    }

    /// Latest bounded scheduling or cache diagnostic, without image contents.
    #[must_use]
    pub fn last_image_resource_diagnostic(&self) -> Option<&str> {
        self.last_image_resource_diagnostic.as_deref()
    }

    fn request_images_for_top_level(&mut self, top_level_index: usize, cx: &mut Context<Self>) {
        let mut pending = self
            .document_state
            .image_top_levels
            .iter()
            .filter_map(|(node_id, image_top_level)| {
                (*image_top_level == top_level_index && !self.image_states.contains_key(node_id))
                    .then_some(*node_id)
            })
            .collect::<Vec<_>>();
        pending.sort_unstable_by_key(|node_id| node_id.get());
        for node_id in pending {
            if !self.request_image_resource(node_id, cx) {
                break;
            }
        }
    }

    fn loading_image_count(&self) -> usize {
        self.image_states
            .values()
            .filter(|state| matches!(state, PreviewImageLoadState::Loading))
            .count()
    }

    fn record_image_failure(
        &mut self,
        node_id: RenderNodeId,
        mut message: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(previous_pixels) = self.image_pixels.remove(&node_id) {
            match self.cached_image_pixels.checked_sub(previous_pixels) {
                Some(remaining_pixels) => self.cached_image_pixels = remaining_pixels,
                None => {
                    self.cached_image_pixels = 0;
                    message.push_str("; decoded image cache accounting underflowed");
                }
            }
        }
        let message = bounded_failure_message(message);
        self.last_image_resource_diagnostic = Some(message.clone());
        self.image_states
            .insert(node_id, PreviewImageLoadState::Failed(message));
        if let Some(index) = self.document_state.image_top_level_index(node_id) {
            self.list_state
                .remeasure_items(index..index.saturating_add(1));
        }
        cx.notify();
    }

    fn scroll_by(&mut self, delta: f32, cx: &mut Context<Self>) {
        if !delta.is_finite() {
            return;
        }
        self.pending_scroll_restore = None;
        self.list_state.scroll_by(px(delta));
        self.sync_viewport_from_list();
        self.mark_heading_geometry_dirty();
        self.publish_scroll_position_if_changed(cx);
        cx.notify();
    }

    fn normalize_scroll_position(
        &self,
        position: PreviewScrollPosition,
    ) -> Option<PreviewScrollPosition> {
        if !position.offset_within_block.is_finite() {
            return None;
        }
        let top_level_index = if self.document.blocks.is_empty() {
            position.top_level_index
        } else {
            position
                .top_level_index
                .min(self.document.blocks.len().saturating_sub(1))
        };
        Some(PreviewScrollPosition::new(
            top_level_index,
            position.offset_within_block.max(0.0),
        ))
    }

    fn try_apply_pending_scroll_restore(&mut self) -> bool {
        let Some(position) = self.pending_scroll_restore else {
            return false;
        };
        if self.document.blocks.is_empty() {
            return false;
        }
        let Some(position) = self.normalize_scroll_position(position) else {
            self.pending_scroll_restore = None;
            return false;
        };
        if position.offset_within_block == 0.0 {
            self.list_state.scroll_to(ListOffset {
                item_ix: position.top_level_index,
                offset_in_item: px(0.0),
            });
            self.pending_scroll_restore = None;
            return true;
        }
        let Some(item_bounds) = self.list_state.bounds_for_item(position.top_level_index) else {
            return false;
        };
        let offset_within_block = position
            .offset_within_block
            .min(f32::from(item_bounds.size.height).max(0.0));
        self.list_state.scroll_to(ListOffset {
            item_ix: position.top_level_index,
            offset_in_item: px(offset_within_block),
        });
        self.pending_scroll_restore = None;
        true
    }

    fn publish_scroll_position_if_changed(&mut self, cx: &mut Context<Self>) -> bool {
        let position = self.capture_scroll_position();
        if position == self.last_reported_scroll_position {
            return false;
        }
        self.last_reported_scroll_position = position;
        cx.emit(PreviewEvent::ScrollPositionChanged);
        true
    }

    fn publish_focus_if_changed(&mut self, focused: bool, cx: &mut Context<Self>) {
        if focused == self.focus_observed {
            return;
        }
        self.focus_observed = focused;
        cx.emit(PreviewEvent::FocusChanged { focused });
    }

    fn mark_heading_geometry_dirty(&mut self) {
        self.heading_geometry_refresh_pending = true;
        self.heading_geometry_refresh_frames = 0;
    }

    fn finish_pending_reveal(&mut self) -> bool {
        let Some(node_id) = self.pending_reveal else {
            return false;
        };
        let Some(top_level_index) = self.document_state.top_level_index_for_node(node_id) else {
            self.pending_reveal = None;
            return false;
        };
        let Some(heading_bounds) = self.heading_layouts.bounds(node_id) else {
            return false;
        };
        let Some(item_bounds) = self.list_state.bounds_for_item(top_level_index) else {
            return false;
        };
        self.list_state.scroll_to(ListOffset {
            item_ix: top_level_index,
            offset_in_item: (heading_bounds.top() - item_bounds.top()).max(px(0.0)),
        });
        self.pending_reveal = None;
        self.pending_reveal_frames = 0;
        true
    }

    fn refresh_visible_heading_at(&mut self, top_level_index: usize, cx: &mut Context<Self>) {
        let visible = self.document_state.visible_heading_at(top_level_index);
        if self.visible_heading != visible {
            self.visible_heading = visible;
            cx.emit(PreviewEvent::VisibleHeadingChanged(visible));
        }
    }

    fn refresh_runtime_visible_heading(&mut self, cx: &mut Context<Self>) {
        let logical_top = self.list_state.logical_scroll_top().item_ix;
        let viewport_top = self.list_state.viewport_bounds().top();
        let heading_slop = px(24.0);
        let current = self.heading_layouts.current();
        let measured = current
            .iter()
            .filter(|(_, bounds)| bounds.top() <= viewport_top + heading_slop)
            .max_by(|(_, left), (_, right)| {
                f32::from(left.top()).total_cmp(&f32::from(right.top()))
            })
            .map(|(node_id, _)| *node_id);
        let future_in_top_item = current.iter().any(|(node_id, bounds)| {
            self.document_state.top_level_index_for_node(*node_id) == Some(logical_top)
                && bounds.top() > viewport_top + heading_slop
        });
        let visible = measured.or_else(|| {
            if future_in_top_item {
                self.document_state.visible_heading_before(logical_top)
            } else {
                self.document_state.visible_heading_at(logical_top)
            }
        });
        if self.visible_heading != visible {
            self.visible_heading = visible;
            cx.emit(PreviewEvent::VisibleHeadingChanged(visible));
        }
    }

    fn sync_viewport_from_list(&mut self) {
        let bounds = self.list_state.viewport_bounds();
        let list_width = f32::from(bounds.size.width);
        let content_width =
            (list_width.min(CONTENT_MAX_WIDTH) - CONTENT_HORIZONTAL_PADDING * 2.0).max(1.0);
        self.viewport = PreviewViewport::new(
            content_width,
            f32::from(bounds.size.height),
            -f32::from(self.list_state.scroll_px_offset_for_scrollbar().y),
        );
    }

    fn handle_list_scroll(&mut self, event: &ListScrollEvent, cx: &mut Context<Self>) {
        // GPUI invokes this handler while `ListState` still holds its internal
        // `RefCell` mutably. Reading any list geometry or scroll position here
        // would re-enter that borrow and abort the macOS event callback. The
        // list schedules a render after this handler returns; that render is
        // the safe synchronization boundary for `sync_viewport_from_list` and
        // `publish_scroll_position_if_changed`.
        self.refresh_visible_heading_at(event.visible_range.start, cx);
        if event.is_scrolled {
            self.mark_heading_geometry_dirty();
            cx.notify();
        }
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let page = (self.viewport.height - 48.0).max(40.0);
        let handled = match event.keystroke.key.as_str() {
            "pageup" => {
                self.scroll_by(-page, cx);
                true
            }
            "pagedown" => {
                self.scroll_by(page, cx);
                true
            }
            "up" => {
                self.scroll_by(-40.0, cx);
                true
            }
            "down" => {
                self.scroll_by(40.0, cx);
                true
            }
            "home" => {
                self.scroll_to_top(cx);
                true
            }
            "end" => {
                self.pending_scroll_restore = None;
                self.list_state.scroll_to_end();
                self.sync_viewport_from_list();
                self.mark_heading_geometry_dirty();
                self.publish_scroll_position_if_changed(cx);
                cx.notify();
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    fn render_list_item(
        &mut self,
        index: usize,
        layout_frame: u128,
        request_next_frame: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        self.request_images_for_top_level(index, cx);
        let Some(block) = self.document.blocks.get(index) else {
            return div().h(px(0.0)).into_any_element();
        };
        let content_padding = if matches!(block.kind, RenderBlockKind::CodeBlock(_)) {
            CONTENT_HORIZONTAL_PADDING
                - self
                    .theme
                    .typography
                    .markdown
                    .code_block_layout
                    .outer_margin_x
        } else {
            CONTENT_HORIZONTAL_PADDING
        };
        div()
            .w_full()
            .max_w(px(CONTENT_MAX_WIDTH))
            .mx_auto()
            .px(px(content_padding))
            .pb(px(top_level_spacing(block, &self.theme)))
            .text_color(color_to_hsla(self.theme.markdown.body_text))
            .text_size(px(self.theme.typography.markdown.paragraph.size_points))
            .line_height(px(self.theme.typography.markdown.paragraph.line_height))
            .child(render_block(
                block,
                &self.theme,
                &self.image_states,
                &self.heading_layouts,
                layout_frame,
                request_next_frame,
                cx,
            ))
            .into_any_element()
    }
}

impl Render for NativePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        self.publish_focus_if_changed(focused, cx);
        self.sync_viewport_from_list();
        if self.try_apply_pending_scroll_restore() {
            self.sync_viewport_from_list();
            self.mark_heading_geometry_dirty();
        }
        if self.pending_reveal.is_some() && !self.finish_pending_reveal() {
            self.pending_reveal_frames = self.pending_reveal_frames.saturating_add(1);
            if self.pending_reveal_frames > 2 {
                self.pending_reveal = None;
                self.pending_reveal_frames = 0;
            }
        }
        self.publish_scroll_position_if_changed(cx);
        if self.pending_scroll_restore.is_some() && !self.document.blocks.is_empty() {
            window.request_animation_frame();
        }
        if self.heading_geometry_refresh_pending {
            if self.heading_geometry_refresh_frames > 0 {
                self.refresh_runtime_visible_heading(cx);
                self.heading_geometry_refresh_pending = false;
                self.heading_geometry_refresh_frames = 0;
            } else {
                self.heading_geometry_refresh_frames = 1;
            }
        } else {
            self.refresh_runtime_visible_heading(cx);
        }
        let layout_frame = self.heading_layouts.begin_frame();
        let request_next_frame = self.pending_reveal.is_some()
            || self.pending_scroll_restore.is_some()
            || self.heading_geometry_refresh_pending;
        let content = list(
            self.list_state.clone(),
            cx.processor(move |preview, index, window, cx| {
                preview.render_list_item(index, layout_frame, request_next_frame, window, cx)
            }),
        )
        .with_sizing_behavior(ListSizingBehavior::Auto)
        .size_full();

        div()
            .id("umark-native-preview")
            .role(gpui::accesskit::Role::Document)
            .aria_label("Umark native Markdown preview")
            .track_focus(&self.focus_handle)
            .focusable()
            .tab_stop(true)
            .size_full()
            .bg(color_to_hsla(self.theme.chrome.content_background))
            .on_key_down(cx.listener(|preview, event, _, cx| {
                preview.handle_key_down(event, cx);
            }))
            .child(content)
    }
}

fn decoded_image_pixels(image: &gpui::RenderImage) -> Result<u64, &'static str> {
    if image.frame_count() != 1 {
        return Err("preview accepts exactly one decoded image frame");
    }
    let size = image.size(0);
    let width = u64::try_from(size.width.0)
        .map_err(|_| "decoded image width cannot be represented safely")?;
    let height = u64::try_from(size.height.0)
        .map_err(|_| "decoded image height cannot be represented safely")?;
    if width == 0 || height == 0 {
        return Err("decoded image dimensions must be nonzero");
    }
    width
        .checked_mul(height)
        .ok_or("decoded image pixel count overflowed")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ImageCacheReservationError {
    ImageCount,
    PixelOverflow,
    PixelBudget { proposed_pixels: u64 },
}

impl ImageCacheReservationError {
    fn message(self) -> String {
        match self {
            Self::ImageCount => format!(
                "document image cache already contains the maximum of {MAX_CACHED_IMAGE_COUNT} images"
            ),
            Self::PixelOverflow => String::from("document image cache pixel accounting overflowed"),
            Self::PixelBudget { proposed_pixels } => format!(
                "image would raise the document cache to {proposed_pixels} pixels, above its {MAX_CACHED_IMAGE_PIXELS}-pixel limit"
            ),
        }
    }
}

fn validate_image_cache_reservation(
    cached_count: usize,
    cached_pixels: u64,
    image_pixels: u64,
) -> Result<u64, ImageCacheReservationError> {
    if cached_count >= MAX_CACHED_IMAGE_COUNT {
        return Err(ImageCacheReservationError::ImageCount);
    }
    let proposed_pixels = cached_pixels
        .checked_add(image_pixels)
        .ok_or(ImageCacheReservationError::PixelOverflow)?;
    if proposed_pixels > MAX_CACHED_IMAGE_PIXELS {
        return Err(ImageCacheReservationError::PixelBudget { proposed_pixels });
    }
    Ok(proposed_pixels)
}

fn top_level_spacing(block: &RenderBlock, theme: &UmarkTheme) -> f32 {
    match &block.kind {
        RenderBlockKind::Raw(raw) => {
            if raw.display_hint == umark_render_model::RawDisplayHint::HiddenMetadata
                || raw.kind == umark_render_model::RawBlockKind::FrontMatter
            {
                0.0
            } else {
                theme.typography.markdown.paragraph_spacing
            }
        }
        _ => theme.typography.markdown.paragraph_spacing,
    }
}

fn index_block(
    block: &RenderBlock,
    top_level_index: usize,
    top_level_by_node: &mut HashMap<RenderNodeId, usize>,
    headings: &mut Vec<(usize, RenderNodeId)>,
    image_top_levels: &mut HashMap<RenderNodeId, usize>,
) {
    top_level_by_node.insert(block.id, top_level_index);
    if block_exceeds_budget(block) {
        if matches!(&block.kind, RenderBlockKind::Heading(_)) {
            headings.push((top_level_index, block.id));
        }
        return;
    }
    match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => {
            index_image_inlines(&paragraph.inlines, top_level_index, image_top_levels);
        }
        RenderBlockKind::Heading(heading) => {
            headings.push((top_level_index, block.id));
            index_image_inlines(&heading.inlines, top_level_index, image_top_levels);
        }
        RenderBlockKind::BlockQuote(quote) => {
            for nested in &quote.blocks {
                index_block(
                    nested,
                    top_level_index,
                    top_level_by_node,
                    headings,
                    image_top_levels,
                );
            }
        }
        RenderBlockKind::List(list) => {
            for item in &list.items {
                for nested in &item.blocks {
                    index_block(
                        nested,
                        top_level_index,
                        top_level_by_node,
                        headings,
                        image_top_levels,
                    );
                }
            }
        }
        RenderBlockKind::Table(table) => {
            for row in std::iter::once(&table.header).chain(table.body.iter()) {
                for cell in &row.cells {
                    index_image_inlines(&cell.inlines, top_level_index, image_top_levels);
                }
            }
        }
        _ => {}
    }
}

fn index_image_inlines(
    inlines: &[RenderInline],
    top_level_index: usize,
    image_top_levels: &mut HashMap<RenderNodeId, usize>,
) {
    for inline in inlines {
        match &inline.kind {
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => {
                index_image_inlines(children, top_level_index, image_top_levels);
            }
            RenderInlineKind::Link(link) => {
                index_image_inlines(&link.children, top_level_index, image_top_levels);
            }
            RenderInlineKind::Image(image) => {
                image_top_levels.insert(inline.id, top_level_index);
                index_image_inlines(&image.alt, top_level_index, image_top_levels);
            }
            _ => {}
        }
    }
}

fn find_image_destination(block: &RenderBlock, node_id: RenderNodeId) -> Option<&str> {
    match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => find_image_inlines(&paragraph.inlines, node_id),
        RenderBlockKind::Heading(heading) => find_image_inlines(&heading.inlines, node_id),
        RenderBlockKind::BlockQuote(quote) => quote
            .blocks
            .iter()
            .find_map(|nested| find_image_destination(nested, node_id)),
        RenderBlockKind::List(list) => list
            .items
            .iter()
            .flat_map(|item| item.blocks.iter())
            .find_map(|nested| find_image_destination(nested, node_id)),
        RenderBlockKind::Table(table) => std::iter::once(&table.header)
            .chain(table.body.iter())
            .flat_map(|row| row.cells.iter())
            .find_map(|cell| find_image_inlines(&cell.inlines, node_id)),
        RenderBlockKind::CodeBlock(_)
        | RenderBlockKind::ThematicBreak
        | RenderBlockKind::Raw(_) => None,
    }
}

fn find_image_inlines(inlines: &[RenderInline], node_id: RenderNodeId) -> Option<&str> {
    inlines.iter().find_map(|inline| {
        if inline.id == node_id
            && let RenderInlineKind::Image(image) = &inline.kind
        {
            return Some(image.destination.as_str());
        }
        match &inline.kind {
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => find_image_inlines(children, node_id),
            RenderInlineKind::Link(link) => find_image_inlines(&link.children, node_id),
            RenderInlineKind::Image(image) => find_image_inlines(&image.alt, node_id),
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use gpui::{ScrollDelta, ScrollWheelEvent, TestAppContext, point};
    use umark_render_model::{
        BlockQuoteBlock, HeadingBlock, HeadingLevel, ImageInline, ParagraphBlock,
        RenderDocumentMetadata,
    };
    use umark_theme::umark_light;

    fn id(value: u64) -> RenderNodeId {
        match RenderNodeId::try_new(value) {
            Ok(node_id) => node_id,
            Err(error) => panic!("valid test ID: {error}"),
        }
    }

    fn decoded_test_image() -> Arc<gpui::RenderImage> {
        let bytes = vec![
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x64, 0xf8, 0x0f, 0x00, 0x01, 0x05, 0x01, 0x01, 0x27, 0x18, 0xe3, 0x66,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        match gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes)
            .to_image_data(gpui::SvgRenderer::new(Arc::new(())))
        {
            Ok(image) => image,
            Err(error) => panic!("valid PNG fixture failed to decode: {error}"),
        }
    }

    fn text(value: u64, source: &str) -> RenderInline {
        RenderInline {
            id: id(value),
            kind: RenderInlineKind::Text(source.to_owned()),
        }
    }

    fn image_document(image_count: usize) -> Arc<RenderDocument> {
        let inlines = (0..image_count)
            .map(|index| RenderInline {
                id: id(100 + index as u64),
                kind: RenderInlineKind::Image(ImageInline {
                    destination: format!("image-{index}.png"),
                    title: String::new(),
                    alt: Vec::new(),
                }),
            })
            .collect();
        Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![RenderBlock {
                id: id(1),
                kind: RenderBlockKind::Paragraph(ParagraphBlock { inlines }),
            }],
        ))
    }

    fn paragraph_document(block_count: usize) -> Arc<RenderDocument> {
        let blocks = (0..block_count)
            .map(|index| RenderBlock {
                id: id(1 + index as u64 * 2),
                kind: RenderBlockKind::Paragraph(ParagraphBlock {
                    inlines: vec![text(2 + index as u64 * 2, "paragraph")],
                }),
            })
            .collect();
        Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            blocks,
        ))
    }

    #[gpui::test]
    fn scroll_position_restore_is_finite_clamped_pending_and_observable(cx: &mut TestAppContext) {
        let preview = cx.new(|cx| NativePreview::new(paragraph_document(0), umark_light(), cx));
        let scroll_events = Rc::new(RefCell::new(0_usize));
        preview.update(cx, {
            let scroll_events = Rc::clone(&scroll_events);
            |_, cx| {
                cx.subscribe(&cx.entity(), move |_, _, event: &PreviewEvent, _| {
                    if matches!(event, PreviewEvent::ScrollPositionChanged) {
                        *scroll_events.borrow_mut() += 1;
                    }
                })
                .detach();
            }
        });

        preview.update(cx, |preview, cx| {
            assert!(preview.restore_scroll_position(PreviewScrollPosition::new(99, -20.0), cx,));
            assert_eq!(
                preview.capture_scroll_position(),
                PreviewScrollPosition::new(99, 0.0)
            );
            assert!(!preview.restore_scroll_position(PreviewScrollPosition::new(1, f32::NAN), cx,));
            assert_eq!(
                preview.capture_scroll_position(),
                PreviewScrollPosition::new(99, 0.0)
            );
            assert!(preview.set_document(paragraph_document(3), cx));
            assert_eq!(
                preview.capture_scroll_position(),
                PreviewScrollPosition::new(2, 0.0)
            );
            assert!(preview.restore_scroll_position(PreviewScrollPosition::new(1, 12.5), cx,));
            assert_eq!(
                preview.capture_scroll_position(),
                PreviewScrollPosition::new(1, 12.5)
            );
            assert!(!preview.restore_scroll_position(PreviewScrollPosition::new(1, 12.5), cx,));
            preview.scroll_to_top(cx);
            assert_eq!(
                preview.capture_scroll_position(),
                PreviewScrollPosition::default()
            );
        });

        assert_eq!(*scroll_events.borrow(), 4);
    }

    #[gpui::test]
    fn scroll_restore_clamps_offset_after_the_target_block_is_measured(cx: &mut TestAppContext) {
        let (preview, cx) = cx.add_window_view(|_, cx| {
            let mut preview = NativePreview::new(paragraph_document(100), umark_light(), cx);
            assert!(
                preview.restore_scroll_position(PreviewScrollPosition::new(50, 1_000_000.0), cx,)
            );
            preview
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let position = preview.read_with(cx, |preview, _| preview.capture_scroll_position());
        assert_eq!(position.top_level_index, 50);
        assert!(position.offset_within_block.is_finite());
        assert!(position.offset_within_block >= 0.0);
        assert!(position.offset_within_block < 1_000_000.0);
    }

    #[gpui::test]
    fn preview_wheel_scroll_never_reenters_the_mutably_borrowed_list_state(
        cx: &mut TestAppContext,
    ) {
        let (preview, cx) = cx.add_window_view(|_, cx| {
            NativePreview::new(paragraph_document(200), umark_light(), cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));

        cx.simulate_event(ScrollWheelEvent {
            position: point(px(200.0), px(200.0)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(-120.0))),
            ..Default::default()
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let position = preview.read_with(cx, |preview, _| preview.capture_scroll_position());
        assert!(position.top_level_index > 0 || position.offset_within_block > 0.0);
        assert!(position.offset_within_block.is_finite());
    }

    #[test]
    fn document_state_indexes_headings_reveal_and_images_without_source_state() {
        let document = Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![
                RenderBlock {
                    id: id(1),
                    kind: RenderBlockKind::Paragraph(ParagraphBlock {
                        inlines: vec![text(2, "intro")],
                    }),
                },
                RenderBlock {
                    id: id(3),
                    kind: RenderBlockKind::Heading(HeadingBlock {
                        level: HeadingLevel::H2,
                        anchor: "heading".to_owned(),
                        inlines: vec![text(4, "Heading")],
                    }),
                },
                RenderBlock {
                    id: id(5),
                    kind: RenderBlockKind::Paragraph(ParagraphBlock {
                        inlines: vec![RenderInline {
                            id: id(6),
                            kind: RenderInlineKind::Image(ImageInline {
                                destination: "images/图.png".to_owned(),
                                title: String::new(),
                                alt: vec![text(7, "图")],
                            }),
                        }],
                    }),
                },
            ],
        ));
        let state = PreviewDocumentState::new(Arc::clone(&document));
        assert!(Arc::ptr_eq(state.document(), &document));
        assert_eq!(state.top_level_node_for_node(id(3)), Some(id(3)));
        assert_eq!(state.visible_heading_at(0), None);
        assert_eq!(state.visible_heading_at(2), Some(id(3)));
        assert_eq!(state.image_destination(id(6)), Some("images/图.png"));
        assert_eq!(state.image_top_level_index(id(6)), Some(2));
        assert_eq!(state.image_destination(id(99)), None);
    }

    #[test]
    fn oversized_compound_fallback_does_not_index_hidden_nested_nodes() {
        let document = Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![RenderBlock {
                id: id(1),
                kind: RenderBlockKind::BlockQuote(BlockQuoteBlock {
                    blocks: vec![RenderBlock {
                        id: id(2),
                        kind: RenderBlockKind::Heading(HeadingBlock {
                            level: HeadingLevel::H2,
                            anchor: "hidden".to_owned(),
                            inlines: vec![RenderInline {
                                id: id(3),
                                kind: RenderInlineKind::Text(
                                    "x".repeat(crate::block_renderer::LARGE_PARAGRAPH_BYTES + 1),
                                ),
                            }],
                        }),
                    }],
                }),
            }],
        ));
        let state = PreviewDocumentState::new(document);
        assert_eq!(state.top_level_index_for_node(id(1)), Some(0));
        assert_eq!(state.top_level_index_for_node(id(2)), None);
        assert_eq!(state.visible_heading_at(0), None);
    }

    #[gpui::test]
    fn native_entity_emits_every_event_family_and_coalesces_focus_state(cx: &mut TestAppContext) {
        let initial_document = Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![RenderBlock {
                id: id(1),
                kind: RenderBlockKind::Paragraph(ParagraphBlock {
                    inlines: vec![RenderInline {
                        id: id(2),
                        kind: RenderInlineKind::Image(ImageInline {
                            destination: "photo.png".to_owned(),
                            title: String::new(),
                            alt: vec![text(3, "Photo")],
                        }),
                    }],
                }),
            }],
        ));
        let preview = cx.new(|cx| NativePreview::new(initial_document, umark_light(), cx));
        let received = Rc::new(RefCell::new(Vec::new()));
        preview.update(cx, {
            let received = Rc::clone(&received);
            |_, cx| {
                cx.subscribe(&cx.entity(), move |_, _, event: &PreviewEvent, _| {
                    received.borrow_mut().push(event.clone());
                })
                .detach();
            }
        });

        let link = PreviewLink::classify("https://example.com", "Example");
        preview.update(cx, |preview, cx| {
            preview.publish_focus_if_changed(true, cx);
            preview.publish_focus_if_changed(true, cx);
            preview.activate_link(link.clone(), cx);
            preview.copy_code_requested("x\0😀".to_owned(), cx);
            assert!(preview.request_image_resource(id(2), cx));
            assert!(!preview.request_image_resource(id(2), cx));
            assert!(preview.request_image_reveal(id(2), cx));
        });

        let heading_document = Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![RenderBlock {
                id: id(10),
                kind: RenderBlockKind::Heading(HeadingBlock {
                    level: HeadingLevel::H1,
                    anchor: "heading".to_owned(),
                    inlines: vec![text(11, "Heading")],
                }),
            }],
        ));
        preview.update(cx, |preview, cx| {
            assert!(preview.set_document(heading_document, cx));
            assert!(preview.restore_scroll_position(PreviewScrollPosition::new(0, 8.0), cx));
            preview.publish_focus_if_changed(false, cx);
        });

        assert_eq!(
            received.borrow().as_slice(),
            [
                PreviewEvent::FocusChanged { focused: true },
                PreviewEvent::LinkActivated(link),
                PreviewEvent::CopyCodeRequested("x\0😀".to_owned()),
                PreviewEvent::ImageResourceRequested {
                    node_id: id(2),
                    destination: "photo.png".to_owned(),
                },
                PreviewEvent::ImageRevealRequested {
                    node_id: id(2),
                    destination: "photo.png".to_owned(),
                },
                PreviewEvent::VisibleHeadingChanged(Some(id(10))),
                PreviewEvent::ScrollPositionChanged,
                PreviewEvent::FocusChanged { focused: false },
            ]
        );
    }

    #[gpui::test]
    fn visible_block_image_request_is_automatic_and_coalesced(cx: &mut TestAppContext) {
        let document = Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![RenderBlock {
                id: id(1),
                kind: RenderBlockKind::Paragraph(ParagraphBlock {
                    inlines: vec![RenderInline {
                        id: id(2),
                        kind: RenderInlineKind::Image(ImageInline {
                            destination: "photo.png".to_owned(),
                            title: String::new(),
                            alt: vec![text(3, "Photo")],
                        }),
                    }],
                }),
            }],
        ));
        let preview = cx.new(|cx| NativePreview::new(document, umark_light(), cx));
        let received = Rc::new(RefCell::new(Vec::new()));
        preview.update(cx, {
            let received = Rc::clone(&received);
            |preview, cx| {
                cx.subscribe(&cx.entity(), move |_, _, event: &PreviewEvent, _| {
                    received.borrow_mut().push(event.clone());
                })
                .detach();
                preview.request_images_for_top_level(0, cx);
                preview.request_images_for_top_level(0, cx);
            }
        });
        assert_eq!(
            received.borrow().as_slice(),
            [PreviewEvent::ImageResourceRequested {
                node_id: id(2),
                destination: "photo.png".to_owned(),
            }]
        );
    }

    #[gpui::test]
    fn path_retarget_invalidation_preserves_entity_and_reissues_visible_images(
        cx: &mut TestAppContext,
    ) {
        let document = Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![RenderBlock {
                id: id(1),
                kind: RenderBlockKind::Paragraph(ParagraphBlock {
                    inlines: vec![RenderInline {
                        id: id(2),
                        kind: RenderInlineKind::Image(ImageInline {
                            destination: "photo.png".to_owned(),
                            title: String::new(),
                            alt: vec![text(3, "Photo")],
                        }),
                    }],
                }),
            }],
        ));
        let preview = cx.new(|cx| NativePreview::new(document, umark_light(), cx));
        let received = Rc::new(RefCell::new(Vec::new()));
        preview.update(cx, {
            let received = Rc::clone(&received);
            |preview, cx| {
                cx.subscribe(&cx.entity(), move |_, _, event: &PreviewEvent, _| {
                    if let PreviewEvent::ImageResourceRequested { node_id, .. } = event {
                        received.borrow_mut().push(*node_id);
                    }
                })
                .detach();
                preview.request_images_for_top_level(0, cx);
                assert!(preview.invalidate_image_resources(cx));
                preview.request_images_for_top_level(0, cx);
            }
        });
        assert_eq!(received.borrow().as_slice(), [id(2), id(2)]);
        assert_eq!(
            preview.read_with(cx, |preview, _| preview.image_resource_usage()),
            PreviewImageResourceUsage {
                loading_count: 1,
                cached_count: 0,
                cached_pixels: 0,
            }
        );
    }

    #[gpui::test]
    fn automatic_image_requests_are_concurrent_bounded_and_resume_after_completion(
        cx: &mut TestAppContext,
    ) {
        let preview = cx.new(|cx| NativePreview::new(image_document(4), umark_light(), cx));
        let received = Rc::new(RefCell::new(Vec::new()));
        preview.update(cx, {
            let received = Rc::clone(&received);
            |preview, cx| {
                cx.subscribe(&cx.entity(), move |_, _, event: &PreviewEvent, _| {
                    if let PreviewEvent::ImageResourceRequested { node_id, .. } = event {
                        received.borrow_mut().push(*node_id);
                    }
                })
                .detach();
                preview.request_images_for_top_level(0, cx);
                assert_eq!(
                    preview.image_resource_usage(),
                    PreviewImageResourceUsage {
                        loading_count: MAX_CONCURRENT_IMAGE_REQUESTS,
                        cached_count: 0,
                        cached_pixels: 0,
                    }
                );
                assert!(
                    preview
                        .last_image_resource_diagnostic()
                        .is_some_and(|message| message.contains("deferred"))
                );

                assert!(preview.set_image_failed(id(100), String::from("fixture failure"), cx));
                preview.request_images_for_top_level(0, cx);
                assert_eq!(preview.image_resource_usage().loading_count, 2);
            }
        });
        assert_eq!(received.borrow().as_slice(), [id(100), id(101), id(102)]);
    }

    #[gpui::test]
    fn decoded_image_cache_count_is_bounded_and_rejection_is_visible(cx: &mut TestAppContext) {
        let preview = cx.new(|cx| {
            NativePreview::new(
                image_document(MAX_CACHED_IMAGE_COUNT + 1),
                umark_light(),
                cx,
            )
        });
        let image = decoded_test_image();
        preview.update(cx, |preview, cx| {
            for index in 0..MAX_CACHED_IMAGE_COUNT {
                let node_id = id(100 + index as u64);
                assert!(preview.request_image_resource(node_id, cx));
                assert!(preview.set_image_loaded(node_id, Arc::clone(&image), cx));
            }
            assert_eq!(
                preview.image_resource_usage(),
                PreviewImageResourceUsage {
                    loading_count: 0,
                    cached_count: MAX_CACHED_IMAGE_COUNT,
                    cached_pixels: MAX_CACHED_IMAGE_COUNT as u64,
                }
            );

            let rejected = id(100 + MAX_CACHED_IMAGE_COUNT as u64);
            assert!(!preview.request_image_resource(rejected, cx));
            assert!(matches!(
                preview.image_state(rejected),
                PreviewImageLoadState::Failed(message) if message.contains("maximum")
            ));
            assert!(
                preview
                    .last_image_resource_diagnostic()
                    .is_some_and(|message| message.contains("maximum"))
            );
        });
    }

    #[test]
    fn decoded_image_cache_pixel_budget_rejects_overflow_and_excess() {
        assert_eq!(
            validate_image_cache_reservation(1, MAX_CACHED_IMAGE_PIXELS - 1, 1),
            Ok(MAX_CACHED_IMAGE_PIXELS)
        );
        assert_eq!(
            validate_image_cache_reservation(1, MAX_CACHED_IMAGE_PIXELS, 1),
            Err(ImageCacheReservationError::PixelBudget {
                proposed_pixels: MAX_CACHED_IMAGE_PIXELS + 1,
            })
        );
        assert_eq!(
            validate_image_cache_reservation(1, u64::MAX, 1),
            Err(ImageCacheReservationError::PixelOverflow)
        );
    }

    #[gpui::test]
    fn validated_image_is_installed_only_for_the_current_render_snapshot(cx: &mut TestAppContext) {
        let image_document = Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![RenderBlock {
                id: id(1),
                kind: RenderBlockKind::Paragraph(ParagraphBlock {
                    inlines: vec![RenderInline {
                        id: id(2),
                        kind: RenderInlineKind::Image(ImageInline {
                            destination: "photo.png".to_owned(),
                            title: String::new(),
                            alt: vec![text(3, "Photo")],
                        }),
                    }],
                }),
            }],
        ));
        let preview = cx.new(|cx| NativePreview::new(image_document, umark_light(), cx));
        let image = decoded_test_image();
        preview.update(cx, |preview, cx| {
            assert!(preview.request_image_resource(id(2), cx));
            assert!(preview.set_image_loaded(id(2), Arc::clone(&image), cx));
            match preview.image_state(id(2)) {
                PreviewImageLoadState::Loaded(installed) => {
                    assert!(Arc::ptr_eq(&installed, &image));
                }
                state => panic!("validated image was not installed: {state:?}"),
            }
            assert!(!preview.request_image_resource(id(2), cx));
        });

        let replacement = Arc::new(RenderDocument::new(
            RenderDocumentMetadata::default(),
            Vec::new(),
        ));
        preview.update(cx, |preview, cx| {
            assert!(preview.set_document(replacement, cx));
            assert_eq!(
                preview.image_resource_usage(),
                PreviewImageResourceUsage::default()
            );
            assert_eq!(preview.last_image_resource_diagnostic(), None);
            assert_eq!(
                preview.image_state(id(2)),
                PreviewImageLoadState::AwaitingRequest
            );
            assert!(!preview.set_image_loaded(id(2), image, cx));
        });
    }

    #[test]
    fn preview_sources_have_no_forbidden_architecture_dependencies() {
        let sources = [
            include_str!("lib.rs"),
            include_str!("preview.rs"),
            include_str!("block_renderer.rs"),
            include_str!("inline_renderer.rs"),
            include_str!("code_renderer.rs"),
            include_str!("heading_geometry.rs"),
            include_str!("table_renderer.rs"),
            include_str!("image_renderer.rs"),
            include_str!("link_handler.rs"),
            include_str!("virtualization.rs"),
        ]
        .join("\n");
        for forbidden in [
            concat!("umark_", "document"),
            concat!("umark_", "markdown"),
            concat!("umark_", "workspace"),
            concat!("std", "::fs"),
            concat!("Web", "View"),
            concat!("WKWeb", "View"),
            concat!("com", "rak::"),
            concat!("tree_", "sitter::"),
        ] {
            assert!(!sources.contains(forbidden), "forbidden token {forbidden}");
        }
    }

    #[test]
    fn document_state_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<PreviewDocumentState>();
    }
}
