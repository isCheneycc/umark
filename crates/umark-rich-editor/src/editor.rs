//! Formal source-driven GPUI Rich Editor.
//!
//! The editor owns view state and immutable projection metadata only. Exactly
//! one caller-supplied [`gpui::Entity<umark_document::DocumentBuffer>`] is the
//! text and history authority.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, FocusHandle, Focusable, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, MouseButton, PaintQuad, Pixels, Render, RenderImage, ScrollWheelEvent,
    Style, Subscription, Task, TextAlign, TextRun, Window, div, fill, point, prelude::*, px,
    relative, size,
};
use umark_document::{
    AnchorBias, DocumentBuffer, DocumentRevision, DocumentSnapshot, EditKind, HistoryDirection,
    Selection, SourceSpan, TextAnchor, Utf8Offset,
};
use umark_markdown::ParsedDocument;
use umark_theme::{TextMetrics, ThemeId, UmarkTheme};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::events::RichEditorEvent;
use crate::input::{RichInputError, RichInputOutcome};
use crate::projection::{ProjectionError, RichBlockKind, RichProjection};
use crate::viewport_reveal::{
    DEFAULT_REVEAL_MARGIN, PendingViewportAnchor, RichRevealPolicy, RichViewportRevealDiagnostic,
};

/// Native-feeling insertion-caret cadence used by GPUI's public input
/// components and Zed's editor.
const CARET_BLINK_INTERVAL: Duration = Duration::from_millis(500);
/// Keep the caret continuously visible immediately after direct input.
const CARET_BLINK_PAUSE: Duration = Duration::from_millis(500);

/// Failure at the formal Rich Editor boundary.
#[derive(Debug)]
pub enum RichEditorError {
    /// No accepted projection is available yet.
    ProjectionPending,
    /// Projection creation or mapping failed.
    Projection(ProjectionError),
    /// Platform input or a transaction failed.
    Input(RichInputError),
    /// Grapheme navigation rejected stale or inexact source geometry.
    Cursor(crate::cursor::CursorError),
    /// Mounted visual geometry could not map a pointer-like navigation target.
    HitTest(crate::hit_test::HitTestError),
    /// Clipboard projection, staging, or platform writing failed.
    Clipboard(crate::clipboard::RichClipboardError),
    /// A requested selection edge was not an exact document boundary.
    Document(umark_document::DocumentError),
    /// Visual layout required for vertical navigation could not be resolved.
    NavigationGeometry(String),
    /// A mutation was attempted while this view is read-only.
    ReadOnly {
        /// Rejected operation.
        operation: &'static str,
    },
    /// A structure-sensitive command targeted an unsupported block.
    UnsupportedStructure {
        /// Rejected operation.
        operation: &'static str,
        /// Exact source target for Split-mode fallback.
        source_span: SourceSpan,
    },
    /// A background parse was presented while marked text was transient.
    CompositionActive,
    /// Pure lossless formatting planning rejected the current source context.
    FormattingRejected(crate::formatting::FormattingIssue),
    /// Pure block planning could not prove an exact source-preserving edit.
    BlockPlanRejected(crate::input_rules::BlockPlanIssue),
}

/// Renderer-neutral Rich Editor position used for persistence and mode changes.
///
/// The canonical source anchor, rather than a parser node or Rope position,
/// remains stable across accepted parse generations. The finite non-negative
/// logical-pixel offset retains the viewport's position within that source
/// block. Restoration validates both fields against the current document and
/// projection without materializing Markdown text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichScrollPosition {
    source_anchor: TextAnchor,
    offset_within_block: f32,
}

impl RichScrollPosition {
    /// Creates a source-anchored renderer-neutral scroll position.
    ///
    /// Validation is deferred to [`RichEditor::restore_scroll_position`]
    /// because persisted values are untrusted input.
    #[must_use]
    pub const fn new(source_anchor: TextAnchor, offset_within_block: f32) -> Self {
        Self {
            source_anchor,
            offset_within_block,
        }
    }

    /// Canonical source anchor at the top-visible Rich block.
    #[must_use]
    pub const fn source_anchor(self) -> TextAnchor {
        self.source_anchor
    }

    /// Logical-pixel offset below the anchored block's top.
    #[must_use]
    pub const fn offset_within_block(self) -> f32 {
        self.offset_within_block
    }
}

impl Default for RichScrollPosition {
    fn default() -> Self {
        Self::new(TextAnchor::after(Utf8Offset::new(0)), 0.0)
    }
}

fn clamp_anchor_to_snapshot(snapshot: &DocumentSnapshot, anchor: TextAnchor) -> TextAnchor {
    let mut value = anchor.offset.get().min(snapshot.len_bytes());
    while snapshot.utf8_to_char(Utf8Offset::new(value)).is_err() && value > 0 {
        value -= 1;
    }
    TextAnchor::new(Utf8Offset::new(value), anchor.bias)
}

impl core::fmt::Display for RichEditorError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ProjectionPending => formatter.write_str("rich projection is pending"),
            Self::Projection(error) => error.fmt(formatter),
            Self::Input(error) => error.fmt(formatter),
            Self::Cursor(error) => error.fmt(formatter),
            Self::HitTest(error) => error.fmt(formatter),
            Self::Clipboard(error) => error.fmt(formatter),
            Self::Document(error) => error.fmt(formatter),
            Self::NavigationGeometry(message) => {
                write!(formatter, "vertical navigation geometry failed: {message}")
            }
            Self::ReadOnly { operation } => {
                write!(formatter, "{operation} rejected: editor is read-only")
            }
            Self::UnsupportedStructure {
                operation,
                source_span,
            } => write!(
                formatter,
                "{operation} is unavailable for rich source span {source_span:?}"
            ),
            Self::CompositionActive => formatter.write_str(
                "cannot accept a committed rich projection during input-method composition",
            ),
            Self::FormattingRejected(issue) => write!(
                formatter,
                "{} rejected: {} ({:?})",
                issue.operation, issue.reason, issue.source_span
            ),
            Self::BlockPlanRejected(issue) => write!(
                formatter,
                "{} rejected: {} ({:?})",
                issue.operation, issue.reason, issue.source_span
            ),
        }
    }
}

impl std::error::Error for RichEditorError {}

impl From<ProjectionError> for RichEditorError {
    fn from(error: ProjectionError) -> Self {
        Self::Projection(error)
    }
}

impl From<RichInputError> for RichEditorError {
    fn from(error: RichInputError) -> Self {
        Self::Input(error)
    }
}

impl From<crate::cursor::CursorError> for RichEditorError {
    fn from(error: crate::cursor::CursorError) -> Self {
        Self::Cursor(error)
    }
}

impl From<crate::hit_test::HitTestError> for RichEditorError {
    fn from(error: crate::hit_test::HitTestError) -> Self {
        Self::HitTest(error)
    }
}

impl From<crate::clipboard::RichClipboardError> for RichEditorError {
    fn from(error: crate::clipboard::RichClipboardError) -> Self {
        Self::Clipboard(error)
    }
}

impl From<umark_document::DocumentError> for RichEditorError {
    fn from(error: umark_document::DocumentError) -> Self {
        Self::Document(error)
    }
}

/// Formal Rich Editor bound to one shared document entity.
pub struct RichEditor {
    document: Entity<DocumentBuffer>,
    parsed: Option<Arc<ParsedDocument>>,
    projection: Option<RichProjection>,
    focused_syntax_region: Option<crate::focused_syntax::FocusedSyntaxRegion>,
    pending_composition_template: Option<crate::formatting::PendingCompositionTemplate>,
    state: crate::editor_state::RichEditorState,
    drag_anchor: Option<TextAnchor>,
    block_input_origin: Option<BlockInputOrigin>,
    pending_block_input: Option<PendingBlockInput>,
    preferred_vertical_x: Option<Pixels>,
    image_resources: crate::image_resource::RichImageResourceStore,
    image_requests_deferred: bool,
    pending_scroll_restore: Option<RichScrollPosition>,
    pending_viewport_anchor: Option<PendingViewportAnchor>,
    caret_visible: bool,
    caret_blink_active: bool,
    caret_blink_epoch: u64,
    caret_blink_task: Task<()>,
    _subscriptions: [Subscription; 2],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct BlockInputOrigin {
    line_start: Utf8Offset,
    revision: DocumentRevision,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingBlockInput {
    line_start: Utf8Offset,
    revision: DocumentRevision,
    prefix_span: SourceSpan,
    prefix_source: String,
    event: crate::input_rules::BlockInputEvent,
    context: crate::input_rules::BlockInputContext,
    candidate: crate::input_rules::BlockInputRuleCandidate,
}

impl gpui::EventEmitter<RichEditorEvent> for RichEditor {}

impl Focusable for RichEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.state.focus_handle.clone()
    }
}

impl RichEditor {
    /// Creates one persistent editor before the first background parse arrives.
    ///
    /// The editor remains a fail-closed loading surface until
    /// [`Self::set_parsed_document`] accepts a parse for the current committed
    /// revision. This constructor never parses or materializes source text.
    pub fn new_pending(
        document: Entity<DocumentBuffer>,
        theme: UmarkTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let selection = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
        let focus_subscription = cx.on_focus_in(&focus_handle, window, |editor, _, cx| {
            editor.start_caret_blinking(cx);
            cx.emit(RichEditorEvent::FocusChanged { focused: true });
            cx.notify();
        });
        let blur_subscription = cx.on_focus_out(&focus_handle, window, |editor, _, _, cx| {
            editor.stop_caret_blinking(cx);
            cx.emit(RichEditorEvent::FocusChanged { focused: false });
            cx.notify();
        });
        Self {
            document,
            parsed: None,
            projection: None,
            focused_syntax_region: None,
            pending_composition_template: None,
            state: crate::editor_state::RichEditorState::new(focus_handle, theme, selection),
            drag_anchor: None,
            block_input_origin: None,
            pending_block_input: None,
            preferred_vertical_x: None,
            image_resources: crate::image_resource::RichImageResourceStore::default(),
            image_requests_deferred: false,
            pending_scroll_restore: None,
            pending_viewport_anchor: None,
            caret_visible: false,
            caret_blink_active: false,
            caret_blink_epoch: 0,
            caret_blink_task: Task::ready(()),
            _subscriptions: [focus_subscription, blur_subscription],
        }
    }

    fn start_caret_blinking(&mut self, cx: &mut Context<Self>) {
        self.caret_blink_active = true;
        self.restart_caret_blink_after(Duration::ZERO, cx);
    }

    fn stop_caret_blinking(&mut self, cx: &mut Context<Self>) {
        self.caret_blink_active = false;
        self.caret_visible = false;
        self.caret_blink_epoch = self.caret_blink_epoch.wrapping_add(1);
        self.caret_blink_task = Task::ready(());
        cx.notify();
    }

    fn reset_caret_blink(&mut self, cx: &mut Context<Self>) {
        if !self.caret_blink_active {
            return;
        }
        self.restart_caret_blink_after(CARET_BLINK_PAUSE, cx);
    }

    fn restart_caret_blink_after(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.caret_visible = true;
        self.caret_blink_epoch = self.caret_blink_epoch.wrapping_add(1);
        let epoch = self.caret_blink_epoch;
        let first_interval = if delay.is_zero() {
            CARET_BLINK_INTERVAL
        } else {
            delay
        };
        self.caret_blink_task = cx.spawn(async move |this, cx| {
            let mut interval = first_interval;
            loop {
                cx.background_executor().timer(interval).await;
                let result = this.update(cx, |editor, cx| {
                    if !editor.caret_blink_active || editor.caret_blink_epoch != epoch {
                        return false;
                    }
                    editor.caret_visible = !editor.caret_visible;
                    cx.notify();
                    true
                });
                if !matches!(result, Ok(true)) {
                    break;
                }
                interval = CARET_BLINK_INTERVAL;
            }
        });
        cx.notify();
    }

    /// Creates an editor with an already accepted immutable parse.
    ///
    /// # Errors
    ///
    /// Fails if the parse does not exactly describe the shared document's
    /// current revision or its parsed/render/source zipper is invalid.
    pub fn new(
        document: Entity<DocumentBuffer>,
        parsed: Arc<ParsedDocument>,
        theme: UmarkTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Self, RichEditorError> {
        let projection = RichProjection::build(document.read(cx), &parsed)?;
        let mut editor = Self::new_pending(document, theme, window, cx);
        editor.state.pending_reparse = false;
        editor.state.reset_blocks(projection.blocks().len());
        editor.state.layout_revision = projection.revision();
        editor.parsed = Some(parsed);
        editor.projection = Some(projection);
        editor.image_requests_deferred = true;
        Ok(editor)
    }

    /// Shared document entity; no other Rich Editor text storage exists.
    #[must_use]
    pub const fn document(&self) -> &Entity<DocumentBuffer> {
        &self.document
    }

    /// Accepted immutable parse, if the first parse has arrived.
    #[must_use]
    pub fn parsed_document(&self) -> Option<&Arc<ParsedDocument>> {
        self.parsed.as_ref()
    }

    /// Current source-aware visual projection.
    #[must_use]
    pub fn projection(&self) -> Option<&RichProjection> {
        self.projection.as_ref()
    }

    /// One source-anchored Rich unit currently exposing exact Markdown syntax.
    #[must_use]
    pub const fn focused_syntax_region(
        &self,
    ) -> Option<&crate::focused_syntax::FocusedSyntaxRegion> {
        self.focused_syntax_region.as_ref()
    }

    /// Most recent scroll-axis decision. Contains geometry only, never text.
    #[must_use]
    pub const fn last_scroll_diagnostic(&self) -> Option<crate::scrolling::RichScrollDiagnostic> {
        self.state.last_scroll_diagnostic
    }

    /// Most recent applied viewport-reveal decision.
    #[must_use]
    pub const fn last_viewport_reveal_diagnostic(&self) -> Option<RichViewportRevealDiagnostic> {
        self.state.last_viewport_reveal_diagnostic
    }

    /// Current presentation mode for one projection-local block index.
    #[must_use]
    pub fn block_display_mode(
        &self,
        block_index: usize,
    ) -> crate::focused_syntax::RichBlockDisplayMode {
        if self
            .focused_syntax_region
            .as_ref()
            .is_some_and(|focused| focused.owner_block_index == block_index)
        {
            crate::focused_syntax::RichBlockDisplayMode::FocusedSyntax
        } else {
            crate::focused_syntax::RichBlockDisplayMode::Rich
        }
    }

    /// Reveals exact Markdown syntax in the smallest safe Rich editing unit at
    /// a canonical source anchor. No document transaction is created.
    pub fn focus_syntax_at(
        &mut self,
        anchor: TextAnchor,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        if self.document.read(cx).composition().is_some() {
            return Err(RichEditorError::CompositionActive);
        }
        let viewport_anchor = self.preserved_viewport_anchor(anchor, None, cx);
        let (activation, changed) =
            self.activate_focused_syntax_region(anchor, None, viewport_anchor, cx)?;
        match activation {
            crate::focused_syntax::FocusedSyntaxActivation::Activate(_) => Ok(changed),
            crate::focused_syntax::FocusedSyntaxActivation::NoEditableUnit => Ok(changed),
            crate::focused_syntax::FocusedSyntaxActivation::RequiresSplit { source_span } => {
                Err(RichEditorError::UnsupportedStructure {
                    operation: "focused syntax reveal",
                    source_span,
                })
            }
        }
    }

    /// Returns the active source block to its parser-backed rich presentation.
    ///
    /// If a committed edit is still awaiting its accepted parse, restoration
    /// waits for that parse instead of displaying stale parser geometry.
    pub fn clear_focused_syntax(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        if self.document.read(cx).composition().is_some() {
            return Err(RichEditorError::CompositionActive);
        }
        let viewport_anchor = self.preserved_viewport_anchor(self.state.selection.head, None, cx);
        let Some(mut focused) = self.focused_syntax_region.take() else {
            return Ok(false);
        };
        let Some(restore) = focused.restore.take() else {
            self.focused_syntax_region = Some(focused);
            return Err(RichEditorError::ProjectionPending);
        };
        let Some(projection) = self.projection.as_mut() else {
            self.focused_syntax_region = Some(focused);
            return Err(RichEditorError::ProjectionPending);
        };
        if projection.revision() != focused.revision {
            self.focused_syntax_region = Some(focused);
            return Err(RichEditorError::ProjectionPending);
        }
        projection.restore_focused_syntax(focused.owner_block_index, restore)?;
        self.state
            .invalidate_block_measurement(focused.owner_block_index);
        self.state
            .invalidate_layouts_from(focused.owner_block_index);
        self.state.layout_revision = projection.revision();
        self.image_requests_deferred = true;
        if let Some(viewport_anchor) = viewport_anchor {
            self.pending_viewport_anchor = Some(viewport_anchor);
        }
        cx.notify();
        Ok(true)
    }

    fn activate_focused_syntax_region(
        &mut self,
        selection_anchor: TextAnchor,
        geometry_target: Option<crate::focused_syntax::FocusedSyntaxUnit>,
        viewport_anchor: Option<PendingViewportAnchor>,
        cx: &mut Context<Self>,
    ) -> Result<(crate::focused_syntax::FocusedSyntaxActivation, bool), RichEditorError> {
        let activation = if let Some(unit) = geometry_target {
            crate::focused_syntax::FocusedSyntaxActivation::Activate(unit)
        } else {
            crate::focused_syntax::focused_syntax_activation_at_head(
                self.require_projection()?,
                selection_anchor,
            )
        };
        let crate::focused_syntax::FocusedSyntaxActivation::Activate(unit) = activation else {
            let changed = if matches!(
                activation,
                crate::focused_syntax::FocusedSyntaxActivation::NoEditableUnit
            ) && self.focused_syntax_region.is_some()
            {
                let changed = self.clear_focused_syntax(cx)?;
                self.pending_viewport_anchor = viewport_anchor;
                changed
            } else {
                false
            };
            return Ok((activation, changed));
        };
        if self.focused_syntax_region.as_ref().is_some_and(|focused| {
            focused.owner_block_index == unit.owner_block_index
                && focused.source_span == unit.source_span
                && focused.unit_kind == unit.unit_kind
        }) {
            let selection = Selection::collapsed(selection_anchor);
            let _ = self.set_selection_without_reveal(selection, cx)?;
            self.pending_viewport_anchor = viewport_anchor;
            if viewport_anchor.is_some() {
                cx.notify();
            }
            return Ok((activation, false));
        }
        let revision = {
            let projection = self.require_projection()?;
            let block = projection
                .block(unit.owner_block_index)
                .ok_or(RichEditorError::ProjectionPending)?;
            if !Self::block_supports_focused_syntax(
                self.parsed.as_deref(),
                unit.owner_block_index,
                block,
            ) {
                return Ok((
                    crate::focused_syntax::FocusedSyntaxActivation::RequiresSplit {
                        source_span: block.source_span,
                    },
                    false,
                ));
            }
            projection.revision()
        };
        if self.focused_syntax_region.is_some() {
            let _ = self.clear_focused_syntax(cx)?;
        }
        let (restore, _patch) = self
            .projection
            .as_mut()
            .ok_or(RichEditorError::ProjectionPending)?
            .activate_focused_syntax(self.document.read(cx), unit)?;
        self.focused_syntax_region = Some(crate::focused_syntax::FocusedSyntaxRegion::new(
            unit,
            TextAnchor::before(unit.source_span.start()),
            revision,
            restore,
        ));
        self.block_input_origin = None;
        self.pending_block_input = None;
        self.set_pending_inline_format(None, cx);
        self.state
            .invalidate_block_measurement(unit.owner_block_index);
        self.state.invalidate_layouts_from(unit.owner_block_index);
        self.state.layout_revision = revision;
        self.state.selection = Selection::collapsed(selection_anchor);
        self.preferred_vertical_x = None;
        cx.emit(RichEditorEvent::SelectionChanged {
            selection: self.state.selection,
        });
        // `clear_focused_syntax` may have queued preservation for the former
        // unit. The caller's explicit policy, including `None`, is
        // authoritative for the new activation and must replace that request.
        self.pending_viewport_anchor = viewport_anchor;
        cx.notify();
        Ok((activation, true))
    }

    fn block_supports_focused_syntax(
        parsed: Option<&ParsedDocument>,
        block_index: usize,
        block: &crate::projection::RichBlockProjection,
    ) -> bool {
        let parsed_render_block = parsed.and_then(|parsed| {
            let parsed_block = parsed.block_tree.blocks.get(block_index)?;
            let render_block = parsed.render_document.blocks.get(block_index)?;
            (parsed_block.id == render_block.id).then_some((parsed_block, render_block))
        });
        let special_fence = parsed_render_block.is_some_and(|(_, render_block)| {
            matches!(
                &render_block.kind,
                umark_render_model::RenderBlockKind::CodeBlock(code)
                    if code.language.as_deref().is_some_and(|language| {
                        matches!(
                            language.to_ascii_lowercase().as_str(),
                            "mermaid" | "plantuml" | "puml"
                        )
                    })
            )
        });
        let parser_supported = parsed_render_block.is_some_and(|(parsed_block, render_block)| {
            let lossless =
                parsed_block.editability == umark_markdown::Editability::LosslessEditable;
            match render_block.kind {
                umark_render_model::RenderBlockKind::Paragraph(_) => {
                    lossless
                        && block.permits_identity_editing()
                        && matches!(
                            block.kind,
                            RichBlockKind::Paragraph | RichBlockKind::SyntheticEmpty
                        )
                }
                umark_render_model::RenderBlockKind::Heading(_) => {
                    lossless
                        && block.permits_identity_editing()
                        && matches!(block.kind, RichBlockKind::Heading(_))
                }
                umark_render_model::RenderBlockKind::List(_) => {
                    parsed_block.kind == umark_markdown::ParsedBlockKind::List
                }
                umark_render_model::RenderBlockKind::BlockQuote(_) => {
                    lossless
                        && block.permits_identity_editing()
                        && block.kind == RichBlockKind::BlockQuote
                }
                umark_render_model::RenderBlockKind::CodeBlock(_) => {
                    lossless
                        && block.permits_identity_editing()
                        && block.kind == RichBlockKind::FencedCode
                }
                umark_render_model::RenderBlockKind::ThematicBreak => {
                    block.kind == RichBlockKind::ThematicBreak
                }
                umark_render_model::RenderBlockKind::Table(_)
                | umark_render_model::RenderBlockKind::Raw(_) => false,
            }
        });
        parser_supported
            && !special_fence
            && crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
                .is_none()
    }

    fn focused_syntax_target(&self) -> Option<(usize, SourceSpan)> {
        let focused = self.focused_syntax_region.as_ref()?;
        let projection = self.projection.as_ref()?;
        (projection.revision() == focused.revision
            && projection
                .block(focused.owner_block_index)
                .is_some_and(|block| {
                    block.source_span.start() <= focused.source_span.start()
                        && focused.source_span.end() <= block.source_span.end()
                }))
        .then_some((focused.owner_block_index, focused.source_span))
    }

    /// Last real GPUI viewport bounds observed by the custom editor element.
    ///
    /// This exposes geometry only; it never materializes or logs document text.
    #[must_use]
    pub const fn viewport_bounds(&self) -> Option<Bounds<Pixels>> {
        self.state.viewport_bounds
    }

    /// Number of blocks mounted by the most recent viewport layout.
    #[must_use]
    pub fn mounted_block_count(&self) -> usize {
        self.state.layouts.len()
    }

    /// Installs a background parse only when it exactly matches the live
    /// committed revision. Stale results never overwrite a newer projection.
    pub fn set_parsed_document(
        &mut self,
        parsed: Arc<ParsedDocument>,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        if self.document.read(cx).composition().is_some() {
            return Err(RichEditorError::CompositionActive);
        }
        let document_revision = self.document.read(cx).revision();
        if parsed.revision != document_revision {
            return Err(ProjectionError::RevisionMismatch {
                document: document_revision,
                parsed: parsed.revision,
            }
            .into());
        }
        if self
            .parsed
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &parsed))
        {
            return Ok(false);
        }
        let scroll_before = self.capture_scroll_position();
        let scroll_anchor = self.projection.as_ref().and_then(|current| {
            let top_block = self
                .state
                .block_viewport
                .block_at_y(f32::from(self.state.scroll_y))?;
            let source_span = current.block(top_block)?.source_span;
            Some(crate::reconciliation::scroll_anchor_at(source_span))
        });
        let reconciliation = self
            .projection
            .as_ref()
            .map(|current| {
                crate::reconciliation::reconcile_projection(
                    current,
                    self.document.read(cx),
                    &parsed,
                    self.state.selection,
                    scroll_anchor,
                )
            })
            .transpose()?;
        let (mut projection, selection, reconciled_scroll) = match reconciliation {
            Some(reconciliation) => (
                reconciliation.projection,
                reconciliation.selection,
                reconciliation.scroll_anchor,
            ),
            None => (
                RichProjection::build(self.document.read(cx), &parsed)?,
                self.state.selection,
                None,
            ),
        };
        let focused_syntax_region = self.focused_syntax_region.as_ref().and_then(|previous| {
            let unit = crate::focused_syntax::focused_syntax_unit_at_source(
                &projection,
                previous.source_anchor.offset,
            )
            .ok()?;
            (unit.unit_kind == previous.unit_kind).then_some(unit)
        });
        let focused_syntax_region = focused_syntax_region
            .map(|unit| -> Result<_, RichEditorError> {
                let block = projection
                    .block(unit.owner_block_index)
                    .ok_or(RichEditorError::ProjectionPending)?;
                if !Self::block_supports_focused_syntax(
                    Some(&parsed),
                    unit.owner_block_index,
                    block,
                ) {
                    return Err(RichEditorError::UnsupportedStructure {
                        operation: "focused syntax reconciliation",
                        source_span: block.source_span,
                    });
                }
                let (restore, _patch) =
                    projection.activate_focused_syntax(self.document.read(cx), unit)?;
                Ok(crate::focused_syntax::FocusedSyntaxRegion::new(
                    unit,
                    TextAnchor::before(unit.source_span.start()),
                    projection.revision(),
                    restore,
                ))
            })
            .transpose()?;
        let block_count = projection.blocks().len();
        let structure_unchanged = self.projection.as_ref().is_some_and(|current| {
            current.blocks().len() == projection.blocks().len()
                && current
                    .blocks()
                    .iter()
                    .zip(projection.blocks())
                    .all(|(before, after)| before.kind == after.kind)
        });
        let measurement_target = focused_syntax_region.as_ref().map_or_else(
            || projection.block_for_source(selection.head.offset),
            |focused| Some(focused.owner_block_index),
        );
        let revision = projection.revision();
        self.parsed = Some(parsed);
        self.projection = Some(projection);
        self.focused_syntax_region = focused_syntax_region;
        let block_input_selection_still_valid = self.state.selection.is_collapsed()
            && selection.is_collapsed()
            && self.state.selection.head.offset == selection.head.offset
            && self.block_input_origin.is_some_and(|origin| {
                Self::block_input_origin_matches_selection(
                    self.document.read(cx),
                    origin.line_start,
                    origin.revision,
                    selection,
                )
            });
        if self.state.selection != selection && !block_input_selection_still_valid {
            self.block_input_origin = None;
            self.pending_block_input = None;
        }
        self.state.selection = selection;
        if let Some(pending) = self.state.pending_inline_format {
            self.set_pending_inline_format(pending.retained_for_selection(selection), cx);
        }
        self.state.pending_reparse = false;
        if structure_unchanged && self.state.block_viewport.len() == block_count {
            self.state.invalidate_layouts_preserving_measurements();
            if let Some(block_index) = measurement_target {
                self.state.invalidate_block_measurement(block_index);
            }
        } else {
            self.state.reset_blocks(block_count);
        }
        if let Some(scroll) = reconciled_scroll
            && let Some(top) = self.state.block_viewport.block_top(scroll.block_index)
        {
            self.state.scroll_y = gpui::px(top.max(0.0));
        }
        if let Some(pending) = self.pending_scroll_restore.take() {
            let _ = self.apply_validated_scroll_position(pending);
        }
        self.state.layout_revision = revision;
        self.state.clear_error();
        if let Some(projection) = self.projection.as_ref()
            && let Err(error) = self.image_resources.prune_for_projection(projection)
        {
            self.state.record_error("rich image resource prune", error);
        }
        self.image_requests_deferred = true;
        if self.capture_scroll_position() != scroll_before {
            cx.emit(RichEditorEvent::ScrollPositionChanged);
        }
        cx.emit(RichEditorEvent::ProjectionChanged { revision });
        cx.notify();
        Ok(true)
    }

    fn projected_local_image_requests(&self) -> Vec<crate::presentation::ImagePresentationRequest> {
        let Some(projection) = self.projection.as_ref() else {
            return Vec::new();
        };
        let mut prioritized_blocks = Vec::new();
        let mut seen = BTreeSet::new();
        for block_index in self.state.layouts.iter().map(|layout| layout.block_index) {
            if seen.insert(block_index) {
                prioritized_blocks.push(block_index);
            }
        }
        let viewport_height = self
            .state
            .viewport_bounds
            .map_or(0.0, |bounds| f32::from(bounds.size.height));
        for block_index in self
            .state
            .block_viewport
            .plan(f32::from(self.state.scroll_y), viewport_height, None)
            .indices()
        {
            if seen.insert(block_index) {
                prioritized_blocks.push(block_index);
            }
        }
        for block_index in 0..projection.blocks().len() {
            if seen.insert(block_index) {
                prioritized_blocks.push(block_index);
            }
        }
        prioritized_blocks
            .into_iter()
            .filter_map(|block_index| projection.semantic_regions(block_index))
            .flat_map(|regions| regions.iter())
            .filter_map(|region| {
                let crate::semantic_projection::RichSemanticRegionKind::Image(image) = &region.kind
                else {
                    return None;
                };
                if image.destination.is_truncated()
                    || !matches!(
                        image.resource,
                        crate::semantic_projection::ImageResourceKind::LocalRelative
                            | crate::semantic_projection::ImageResourceKind::LocalAbsolute
                            | crate::semantic_projection::ImageResourceKind::Temporary
                    )
                {
                    return None;
                }
                Some(crate::presentation::ImagePresentationRequest {
                    revision: projection.revision(),
                    node_id: region.node_id,
                    source_span: region.source_span,
                    descriptor: image.clone(),
                })
            })
            .take(crate::image_resource::MAX_TRACKED_IMAGE_REQUESTS)
            .collect()
    }

    fn emit_local_image_requests(&mut self, cx: &mut Context<Self>) {
        let requests = self.projected_local_image_requests();
        for request in requests {
            match self.image_resources.prepare(request) {
                Ok(crate::image_resource::ImageRequestPreparation::Dispatch(ticket)) => {
                    cx.emit(RichEditorEvent::ImageResourceRequested { ticket });
                }
                Ok(crate::image_resource::ImageRequestPreparation::Coalesced { .. }) => {}
                Err(crate::image_resource::ImageResourceError::ConcurrentRequestLimit {
                    ..
                }) => {
                    break;
                }
                Err(error) => {
                    self.state
                        .record_error("rich image resource request", error);
                    break;
                }
            }
        }
    }

    /// Accepts one validated decoded image from the application resource lane.
    ///
    /// The exact request generation must still be loading. This method never
    /// resolves a path or reads bytes itself.
    pub fn accept_image_loaded(
        &mut self,
        ticket: &crate::image_resource::ImageResourceTicket,
        image: Arc<gpui::RenderImage>,
        cx: &mut Context<Self>,
    ) -> Result<
        crate::image_resource::ImageCompletionDisposition,
        crate::image_resource::ImageResourceError,
    > {
        let result = self.image_resources.accept_loaded(ticket, image);
        self.image_requests_deferred = true;
        cx.notify();
        result
    }

    /// Accepts one bounded failure from the application image-resource lane.
    pub fn accept_image_failed(
        &mut self,
        ticket: &crate::image_resource::ImageResourceTicket,
        message: &str,
        cx: &mut Context<Self>,
    ) -> Result<
        crate::image_resource::ImageCompletionDisposition,
        crate::image_resource::ImageResourceError,
    > {
        let result = self.image_resources.accept_failed(ticket, message);
        self.image_requests_deferred = true;
        cx.notify();
        result
    }

    /// Clears path-sensitive image state without rebuilding this editor.
    pub fn invalidate_image_resources(
        &mut self,
        cx: &mut Context<Self>,
    ) -> crate::image_resource::ImagePruneReport {
        let report = self.image_resources.clear();
        self.image_requests_deferred = true;
        cx.notify();
        report
    }

    /// Returns bounded decoded-image resource usage for diagnostics.
    #[must_use]
    pub const fn image_resource_usage(&self) -> crate::image_resource::ImageResourceUsage {
        self.image_resources.usage()
    }

    /// Complete resolved theme identifier.
    #[must_use]
    pub fn resolved_theme_id(&self) -> &ThemeId {
        &self.state.theme.id
    }

    /// Applies a complete semantic theme without rebuilding document or parse.
    pub fn set_theme(&mut self, theme: UmarkTheme, cx: &mut Context<Self>) -> bool {
        if !self.state.replace_theme(theme) {
            return false;
        }
        cx.notify();
        true
    }

    /// Enables or disables every mutation path, including IME and clipboard.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) -> bool {
        if self.state.read_only == read_only {
            return false;
        }
        self.state.read_only = read_only;
        if read_only {
            self.drag_anchor = None;
            self.set_pending_inline_format(None, cx);
        }
        cx.notify();
        true
    }

    /// Whether mutations currently fail closed.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.state.read_only
    }

    /// Canonical source selection including direction and bias.
    #[must_use]
    pub const fn selection(&self) -> Selection {
        self.state.selection
    }

    /// Captures a source-anchored scroll position without materializing text.
    ///
    /// A restore queued before the first accepted parse is returned verbatim.
    /// Otherwise the variable-height viewport index supplies the top block and
    /// its within-block offset in logarithmic time.
    #[must_use]
    pub fn capture_scroll_position(&self) -> RichScrollPosition {
        if let Some(pending) = self.pending_scroll_restore {
            return pending;
        }
        let scroll_y = f32::from(self.state.scroll_y);
        let Some(projection) = self.projection.as_ref() else {
            return RichScrollPosition::new(self.state.selection.head, 0.0);
        };
        let Some(block_index) = self.state.block_viewport.block_at_y(scroll_y) else {
            return RichScrollPosition::new(self.state.selection.head, 0.0);
        };
        let Some(block) = projection.block(block_index) else {
            return RichScrollPosition::new(self.state.selection.head, 0.0);
        };
        let top = self
            .state
            .block_viewport
            .block_top(block_index)
            .unwrap_or(0.0);
        RichScrollPosition::new(block.source_anchor, (scroll_y - top).max(0.0))
    }

    /// Restores one persisted source-anchored position without moving focus.
    ///
    /// Non-finite offsets, out-of-bounds anchors, and non-UTF-8 boundaries are
    /// rejected without mutation. A valid request made before the matching
    /// projection arrives remains pending and is applied by
    /// [`Self::set_parsed_document`].
    pub fn restore_scroll_position(
        &mut self,
        position: RichScrollPosition,
        cx: &mut Context<Self>,
    ) -> bool {
        if !position.offset_within_block.is_finite()
            || position.offset_within_block.is_sign_negative()
            || self
                .document
                .read(cx)
                .utf8_to_char(position.source_anchor.offset)
                .is_err()
        {
            self.state.record_error(
                "scroll restore",
                "source anchor must be an exact document boundary and offset must be finite and non-negative",
            );
            cx.notify();
            return false;
        }
        if self.capture_scroll_position() == position {
            return false;
        }
        if self.projection.is_none() {
            self.pending_scroll_restore = Some(position);
        } else {
            let _ = self.apply_validated_scroll_position(position);
        }
        self.state.layouts.clear();
        self.state.caret_bounds = None;
        cx.emit(RichEditorEvent::ScrollPositionChanged);
        cx.notify();
        true
    }

    /// Invalidates parse-derived state after another view committed a revision.
    ///
    /// The editor and shared document entities remain unchanged. Selection and
    /// source-anchored scroll state are retained at exact UTF-8 boundaries,
    /// while stale projection geometry fails closed until the shell supplies a
    /// matching accepted parse.
    pub fn sync_with_external_revision(&mut self, cx: &mut Context<Self>) {
        let position = self.clamp_scroll_position_to_document(self.capture_scroll_position(), cx);
        let selection = self.clamp_selection_to_document(self.state.selection, cx);
        self.invalidate_projection_for_external_change(selection, position, cx);
    }

    /// Rebinds derived state after an external file reload on the same entity.
    ///
    /// The caller captures `scroll_before` before mutating the shared document.
    /// The document core supplies `selection`; both are clamped to exact UTF-8
    /// boundaries in the newly loaded content. No text or second buffer is
    /// copied by this operation.
    pub fn sync_after_document_reload(
        &mut self,
        selection: Selection,
        scroll_before: RichScrollPosition,
        cx: &mut Context<Self>,
    ) {
        let selection = self.clamp_selection_to_document(selection, cx);
        let position = self.clamp_scroll_position_to_document(scroll_before, cx);
        self.invalidate_projection_for_external_change(selection, position, cx);
        self.image_resources.clear();
        self.image_requests_deferred = true;
    }

    fn apply_validated_scroll_position(&mut self, position: RichScrollPosition) -> bool {
        let Some(projection) = self.projection.as_ref() else {
            self.pending_scroll_restore = Some(position);
            return false;
        };
        let Some(block_index) = projection.block_for_source(position.source_anchor.offset) else {
            self.pending_scroll_restore = Some(position);
            return false;
        };
        let Some(top) = self.state.block_viewport.block_top(block_index) else {
            self.pending_scroll_restore = Some(position);
            return false;
        };
        let target_is_mounted = self
            .state
            .layouts
            .iter()
            .any(|layout| layout.block_index == block_index);
        if !target_is_mounted {
            let next = top.max(0.0);
            let changed = next != f32::from(self.state.scroll_y);
            self.state.scroll_y = px(next);
            self.pending_scroll_restore = Some(position);
            return changed;
        }
        let within = self
            .state
            .block_viewport
            .block_height(block_index)
            .map_or(position.offset_within_block, |height| {
                position.offset_within_block.min(height.max(0.0))
            });
        let next = (top + within)
            .max(0.0)
            .min(self.state.block_viewport.total_height().max(0.0));
        let changed = next != f32::from(self.state.scroll_y);
        self.state.scroll_y = px(next);
        self.pending_scroll_restore = None;
        changed
    }

    fn clamp_selection_to_document(&self, selection: Selection, cx: &impl AppContext) -> Selection {
        let document = self
            .document
            .read_with(cx, |document, _| document.snapshot());
        Selection::new(
            clamp_anchor_to_snapshot(&document, selection.anchor),
            clamp_anchor_to_snapshot(&document, selection.head),
        )
    }

    fn clamp_scroll_position_to_document(
        &self,
        position: RichScrollPosition,
        cx: &impl AppContext,
    ) -> RichScrollPosition {
        let document = self
            .document
            .read_with(cx, |document, _| document.snapshot());
        RichScrollPosition::new(
            clamp_anchor_to_snapshot(&document, position.source_anchor),
            if position.offset_within_block.is_finite() {
                position.offset_within_block.max(0.0)
            } else {
                0.0
            },
        )
    }

    fn invalidate_projection_for_external_change(
        &mut self,
        selection: Selection,
        position: RichScrollPosition,
        cx: &mut Context<Self>,
    ) {
        let revision = self.document.read(cx).revision();
        let selection_changed = self.state.selection != selection;
        self.parsed = None;
        self.projection = None;
        self.focused_syntax_region = None;
        self.pending_composition_template = None;
        self.block_input_origin = None;
        self.pending_block_input = None;
        self.preferred_vertical_x = None;
        self.state.selection = selection;
        self.state.pending_reparse = true;
        let pending_inline_format_cleared = self.state.pending_inline_format.take().is_some();
        self.state.layout_revision = revision;
        self.state.reveal_span = None;
        self.state.reset_blocks(0);
        self.pending_scroll_restore = Some(position);
        self.image_requests_deferred = true;
        if selection_changed {
            cx.emit(RichEditorEvent::SelectionChanged { selection });
        }
        if pending_inline_format_cleared {
            cx.emit(RichEditorEvent::PendingInlineFormatChanged { state: None });
        }
        cx.emit(RichEditorEvent::ScrollPositionChanged);
        cx.notify();
    }

    /// Current collapsed-caret inline formatting state.
    #[must_use]
    pub const fn pending_inline_format(
        &self,
    ) -> Option<crate::pending_format::PendingInlineFormat> {
        self.state.pending_inline_format
    }

    fn set_pending_inline_format(
        &mut self,
        state: Option<crate::pending_format::PendingInlineFormat>,
        cx: &mut Context<Self>,
    ) -> bool {
        if state.is_none() {
            self.pending_composition_template = None;
        }
        if self.state.pending_inline_format == state {
            return false;
        }
        self.state.pending_inline_format = state;
        cx.emit(RichEditorEvent::PendingInlineFormatChanged { state });
        cx.notify();
        true
    }

    /// Toggles one inline format at a collapsed caret or delegates a selected
    /// range to the lossless formatting planner.
    pub fn toggle_inline_format(
        &mut self,
        kind: crate::pending_format::PendingInlineFormatKind,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.try_toggle_inline_format(kind, cx) {
            self.record_error("toggle inline format", error, cx);
        }
    }

    fn try_toggle_inline_format(
        &mut self,
        kind: crate::pending_format::PendingInlineFormatKind,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        self.require_mutable("toggle inline format")?;
        if self.document.read(cx).composition().is_some() {
            return Err(RichEditorError::CompositionActive);
        }
        let selection = self.state.selection;
        if !selection.is_collapsed() {
            let command = match kind {
                crate::pending_format::PendingInlineFormatKind::Bold => {
                    crate::formatting::FormattingCommand::ToggleBold
                }
                crate::pending_format::PendingInlineFormatKind::Italic => {
                    crate::formatting::FormattingCommand::ToggleItalic
                }
                crate::pending_format::PendingInlineFormatKind::Strikethrough => {
                    crate::formatting::FormattingCommand::ToggleStrikethrough
                }
                crate::pending_format::PendingInlineFormatKind::InlineCode => {
                    crate::formatting::FormattingCommand::ToggleInlineCode
                }
            };
            self.set_pending_inline_format(None, cx);
            let _ = self.apply_formatting_command(selection, command, cx)?;
            return Ok(());
        }
        let caret = selection.head.offset;
        let projection = self.require_projection()?;
        let block_index = projection
            .block_for_source(caret)
            .ok_or(RichEditorError::ProjectionPending)?;
        let block = projection
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
        let caret_span = SourceSpan::empty_at(caret);
        if !block.permits_identity_editing()
            || !block.visual_map.contains_editable_source_span(caret_span)
            || crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
                .is_some()
        {
            return Err(RichEditorError::UnsupportedStructure {
                operation: "pending inline formatting",
                source_span: block.source_span,
            });
        }
        let state =
            match self.state.pending_inline_format {
                Some(current) => current.toggled(kind, caret).map_err(|_| {
                    RichEditorError::UnsupportedStructure {
                        operation: "inline code cannot be combined with Markdown inline formatting",
                        source_span: caret_span,
                    }
                })?,
                None => Some(crate::pending_format::PendingInlineFormat::new(kind, caret)),
            };
        self.set_pending_inline_format(state, cx);
        self.state.clear_error();
        Ok(())
    }

    fn apply_formatting_command(
        &mut self,
        selection: Selection,
        command: crate::formatting::FormattingCommand,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        if self.document.read(cx).composition().is_some() {
            return Err(RichEditorError::CompositionActive);
        }
        let parsed = self
            .parsed
            .as_ref()
            .ok_or(RichEditorError::ProjectionPending)?
            .clone();
        let snapshot = self.document.read(cx).snapshot();
        let decision =
            crate::formatting::FormattingPlanner::plan(&snapshot, &parsed, selection, command);
        self.apply_formatting_decision(decision, cx)
    }

    fn apply_formatting_decision(
        &mut self,
        decision: crate::formatting::FormattingDecision,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        match decision {
            crate::formatting::FormattingDecision::Applicable(plan) => {
                let outcome = self.document.update(cx, |document, _| {
                    crate::input::apply_formatting_plan(document, plan)
                })?;
                self.finish_input(outcome, cx)?;
                Ok(true)
            }
            crate::formatting::FormattingDecision::NoOp => Ok(false),
            crate::formatting::FormattingDecision::RequiresSplit(issue)
            | crate::formatting::FormattingDecision::AmbiguousMarkers(issue) => {
                if let Some(source_span) = issue.source_span {
                    cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                }
                Err(RichEditorError::FormattingRejected(issue))
            }
            crate::formatting::FormattingDecision::InvalidSelection(issue) => {
                Err(RichEditorError::FormattingRejected(issue))
            }
        }
    }

    fn validate_formatting_decision(
        &mut self,
        decision: crate::formatting::FormattingDecision,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        match decision {
            crate::formatting::FormattingDecision::Applicable(_)
            | crate::formatting::FormattingDecision::NoOp => Ok(()),
            crate::formatting::FormattingDecision::RequiresSplit(issue)
            | crate::formatting::FormattingDecision::AmbiguousMarkers(issue) => {
                if let Some(source_span) = issue.source_span {
                    cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                }
                Err(RichEditorError::FormattingRejected(issue))
            }
            crate::formatting::FormattingDecision::InvalidSelection(issue) => {
                Err(RichEditorError::FormattingRejected(issue))
            }
        }
    }

    fn prepare_pending_composition(
        &mut self,
        selection: Selection,
        pending: crate::pending_format::PendingInlineFormat,
        cx: &mut Context<Self>,
    ) -> Result<crate::formatting::PendingCompositionTemplate, RichEditorError> {
        let parsed = self
            .parsed
            .as_ref()
            .ok_or(RichEditorError::ProjectionPending)?;
        let snapshot = self.document.read(cx).snapshot();
        match crate::formatting::FormattingPlanner::begin_pending_composition(
            &snapshot, parsed, selection, pending,
        ) {
            crate::formatting::PendingCompositionPreparation::Prepared(template) => Ok(template),
            crate::formatting::PendingCompositionPreparation::RequiresSplit(issue) => {
                if let Some(source_span) = issue.source_span {
                    cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                }
                Err(RichEditorError::FormattingRejected(issue))
            }
            crate::formatting::PendingCompositionPreparation::InvalidSelection(issue) => {
                Err(RichEditorError::FormattingRejected(issue))
            }
        }
    }

    fn verify_pending_composition_template(
        &self,
        template: crate::formatting::PendingCompositionTemplate,
        cx: &App,
    ) -> Result<(), RichEditorError> {
        let document = self.document.read(cx);
        let composition = document
            .composition()
            .ok_or(RichInputError::NoActiveComposition)?;
        if composition.original_range() != template.original_range()
            || composition.selection_before() != template.selection_before()
            || composition.revision_started() != template.revision_started()
            || composition.revision_current() != document.revision()
        {
            return Err(RichEditorError::FormattingRejected(
                crate::formatting::FormattingIssue {
                    operation: "pending composition format",
                    reason: "active composition no longer matches its bounded template",
                    source_span: Some(composition.current_range()),
                },
            ));
        }
        Ok(())
    }

    /// Cancels marked text and pending formatting without inserting markers.
    pub fn cancel_inline_input(&mut self, cx: &mut Context<Self>) {
        self.set_pending_inline_format(None, cx);
        if self.document.read(cx).composition().is_none() {
            match self.clear_focused_syntax(cx) {
                Ok(_) => self.state.clear_error(),
                Err(error) => self.record_error("clear focused syntax", error, cx),
            }
            return;
        }
        let result = (|| {
            self.require_mutable("cancel inline input")?;
            let projection = self.require_projection()?.clone();
            let selection = self.state.selection;
            let outcome = self.document.update(cx, |document, _| {
                crate::input::replace_marked(document, &projection, selection, None, "", None)
            })?;
            self.finish_input(outcome, cx)
        })();
        if let Err(error) = result {
            self.record_error("cancel inline input", error, cx);
        }
    }

    /// Requests the shell's link editor using only exact parsed marker data.
    pub fn request_link_edit(&mut self, cx: &mut Context<Self>) {
        let result = (|| {
            self.require_mutable("edit link")?;
            if self.document.read(cx).composition().is_some() {
                return Err(RichEditorError::CompositionActive);
            }
            let selection = self.state.selection;
            let parsed = self
                .parsed
                .as_ref()
                .ok_or(RichEditorError::ProjectionPending)?;
            let snapshot = self.document.read(cx).snapshot();
            let existing = match crate::link::describe_link(&snapshot, parsed, selection) {
                Ok(existing) => existing,
                Err(_) => {
                    let source_span = selection.ordered_span();
                    cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                    return Err(RichEditorError::UnsupportedStructure {
                        operation: "link marker geometry",
                        source_span,
                    });
                }
            };
            if selection.is_collapsed() && existing.is_none() {
                return Err(RichEditorError::UnsupportedStructure {
                    operation: "new link requires visible selected text",
                    source_span: selection.ordered_span(),
                });
            }
            cx.emit(RichEditorEvent::RequestLinkEdit {
                selection,
                existing,
            });
            Ok::<(), RichEditorError>(())
        })();
        match result {
            Ok(()) => self.state.clear_error(),
            Err(error) => self.record_error("edit link", error, cx),
        }
    }

    /// Confirms one link edit against the exact selection and descriptor that
    /// produced the shell request. Empty destinations are explicit cancel.
    pub fn confirm_link_edit(
        &mut self,
        selection: Selection,
        existing: Option<&crate::link::LinkEditDescriptor>,
        destination: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if destination.is_empty() {
            self.state.clear_error();
            return true;
        }
        let result = (|| {
            self.require_mutable("confirm link edit")?;
            if self.state.selection != selection {
                return Err(RichEditorError::FormattingRejected(
                    crate::formatting::FormattingIssue {
                        operation: "confirm link edit",
                        reason: "link selection changed while the editor was open",
                        source_span: Some(selection.ordered_span()),
                    },
                ));
            }
            if self.document.read(cx).composition().is_some() {
                return Err(RichEditorError::CompositionActive);
            }
            let parsed = self
                .parsed
                .as_ref()
                .ok_or(RichEditorError::ProjectionPending)?
                .clone();
            let snapshot = self.document.read(cx).snapshot();
            let current =
                crate::link::describe_link(&snapshot, &parsed, selection).map_err(|_| {
                    RichEditorError::UnsupportedStructure {
                        operation: "link changed or became ambiguous before confirmation",
                        source_span: selection.ordered_span(),
                    }
                })?;
            if current.as_ref() != existing {
                return Err(RichEditorError::FormattingRejected(
                    crate::formatting::FormattingIssue {
                        operation: "confirm link edit",
                        reason: "link descriptor is stale",
                        source_span: Some(selection.ordered_span()),
                    },
                ));
            }
            let command = match existing {
                Some(_) => crate::formatting::FormattingCommand::UpdateLinkDestination {
                    destination: destination.to_owned(),
                },
                None => crate::formatting::FormattingCommand::CreateLink {
                    destination: destination.to_owned(),
                },
            };
            self.set_pending_inline_format(None, cx);
            let _ = self.apply_formatting_command(selection, command, cx)?;
            Ok::<(), RichEditorError>(())
        })();
        match result {
            Ok(()) => {
                self.state.clear_error();
                true
            }
            Err(error) => {
                self.record_error("confirm link edit", error, cx);
                false
            }
        }
    }

    /// Removes one exact simple inline link while preserving its label bytes.
    /// Stale selection or marker geometry fails closed without mutation.
    pub fn remove_link(
        &mut self,
        selection: Selection,
        existing: &crate::link::LinkEditDescriptor,
        cx: &mut Context<Self>,
    ) -> bool {
        let result = (|| {
            self.require_mutable("remove link")?;
            if self.state.selection != selection {
                return Err(RichEditorError::FormattingRejected(
                    crate::formatting::FormattingIssue {
                        operation: "remove link",
                        reason: "link selection changed while the editor was open",
                        source_span: Some(selection.ordered_span()),
                    },
                ));
            }
            if self.document.read(cx).composition().is_some() {
                return Err(RichEditorError::CompositionActive);
            }
            let parsed = self
                .parsed
                .as_ref()
                .ok_or(RichEditorError::ProjectionPending)?
                .clone();
            let snapshot = self.document.read(cx).snapshot();
            let current =
                crate::link::describe_link(&snapshot, &parsed, selection).map_err(|_| {
                    RichEditorError::UnsupportedStructure {
                        operation: "link changed or became ambiguous before removal",
                        source_span: selection.ordered_span(),
                    }
                })?;
            if current.as_ref() != Some(existing) {
                return Err(RichEditorError::FormattingRejected(
                    crate::formatting::FormattingIssue {
                        operation: "remove link",
                        reason: "link descriptor is stale",
                        source_span: Some(selection.ordered_span()),
                    },
                ));
            }
            self.set_pending_inline_format(None, cx);
            let _ = self.apply_formatting_command(
                selection,
                crate::formatting::FormattingCommand::RemoveLink,
                cx,
            )?;
            Ok::<(), RichEditorError>(())
        })();
        match result {
            Ok(()) => {
                self.state.clear_error();
                true
            }
            Err(error) => {
                self.record_error("remove link", error, cx);
                false
            }
        }
    }

    /// Moves platform focus into the Rich Editor.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.focus_handle.focus(window, cx);
        cx.notify();
    }

    /// Returns a focus handle for custom-element input registration.
    pub(crate) fn input_focus_handle(&self) -> FocusHandle {
        self.state.focus_handle.clone()
    }

    /// Current renderer state for element/input adapters.
    pub(crate) const fn state_ref(&self) -> &crate::editor_state::RichEditorState {
        &self.state
    }

    /// Last observable recoverable error.
    #[must_use]
    pub fn last_error(&self) -> Option<&str> {
        self.state.last_error.as_deref()
    }

    fn source_anchor_window_y(&self, source_anchor: TextAnchor, cx: &App) -> Option<f32> {
        self.caret_bounds_for_anchor(&self.state.layouts, source_anchor, cx)
            .map(|bounds| f32::from(bounds.origin.y))
    }

    /// Caret rectangle for a source anchor, resolved against its owner block.
    ///
    /// A block-boundary visual offset is shared by the previous block's empty
    /// separator row and the next block's first line, so a purely visual
    /// lookup paints a caret that entered a block start (for example a
    /// revealed `---` marker) one row above the block. Ownership follows the
    /// source anchor: a caret inside the following block paints on that
    /// block's line, while a caret resting on the blank source gap keeps the
    /// separator row.
    pub(crate) fn caret_bounds_for_anchor(
        &self,
        layouts: &[crate::editor_state::LaidOutRichBlock],
        anchor: TextAnchor,
        cx: &App,
    ) -> Option<Bounds<Pixels>> {
        let projection = self.projection.as_ref()?;
        let visual = projection
            .source_anchor_to_visual_utf16(self.document.read(cx), anchor)
            .ok()?;
        let owner = projection
            .block_for_source(anchor.offset)
            .filter(|block_index| {
                projection.block(*block_index).is_some_and(|block| {
                    anchor.offset > block.source_span.start()
                        || (anchor.offset == block.source_span.start()
                            && anchor.bias == AnchorBias::After)
                })
            });
        if let Some(owner) = owner
            && let Some(layout) = layouts.iter().find(|layout| layout.block_index == owner)
            && let Some(bounds) =
                crate::selection_geometry::caret_bounds(core::slice::from_ref(layout), visual)
        {
            return Some(bounds);
        }
        crate::selection_geometry::caret_bounds(layouts, visual)
    }

    fn preserved_viewport_anchor(
        &self,
        source_anchor: TextAnchor,
        fallback_window_y: Option<f32>,
        cx: &App,
    ) -> Option<PendingViewportAnchor> {
        let viewport = self.state.viewport_bounds?;
        let window_y = self
            .source_anchor_window_y(source_anchor, cx)
            .or(fallback_window_y)?;
        let viewport_y = window_y - f32::from(viewport.origin.y);
        if !viewport_y.is_finite() {
            return None;
        }
        Some(PendingViewportAnchor::preserve(
            source_anchor,
            viewport_y.clamp(0.0, f32::from(viewport.size.height)),
        ))
    }

    /// Applies an explicit selection reveal policy without changing selection.
    pub fn request_selection_reveal(
        &mut self,
        policy: RichRevealPolicy,
        cx: &mut Context<Self>,
    ) -> bool {
        match policy {
            RichRevealPolicy::PreserveViewport => {
                let Some(pending) =
                    self.preserved_viewport_anchor(self.state.selection.head, None, cx)
                else {
                    return false;
                };
                self.pending_viewport_anchor = Some(pending);
                cx.notify();
                true
            }
            RichRevealPolicy::EnsureVisible { margin } => {
                if !margin.is_finite() || margin.is_sign_negative() {
                    self.state.record_error(
                        "selection reveal",
                        "ensure-visible margin must be finite and non-negative",
                    );
                    cx.notify();
                    return false;
                }
                self.pending_viewport_anchor = Some(PendingViewportAnchor::ensure_visible(
                    self.state.selection.head,
                    margin,
                ));
                cx.notify();
                true
            }
            RichRevealPolicy::AlignTop => {
                self.align_source_span_to_top(self.state.selection.ordered_span(), cx)
            }
        }
    }

    /// Intentionally aligns the block owning `source_span` to the viewport top.
    ///
    /// This API is reserved for explicit navigation such as Outline rows,
    /// relative-link fragments, and restored headings. It must not be used for
    /// ordinary pointer selection or focused-source activation.
    pub fn align_source_span_to_top(
        &mut self,
        source_span: SourceSpan,
        cx: &mut Context<Self>,
    ) -> bool {
        let valid = {
            let document = self.document.read(cx);
            document.utf8_to_char(source_span.start()).is_ok()
                && document.utf8_to_char(source_span.end()).is_ok()
        };
        if !valid || self.state.reveal_span == Some(source_span) {
            return false;
        }
        self.pending_viewport_anchor = None;
        self.state.reveal_span = Some(source_span);
        if let Some(projection) = &self.projection
            && let Some(block) = projection.block_for_source(source_span.start())
            && let Some(top) = self.state.block_viewport.block_top(block)
        {
            let viewport_height = self
                .state
                .viewport_bounds
                .map_or(0.0, |bounds| f32::from(bounds.size.height));
            let maximum = (self.state.block_viewport.total_height() - viewport_height).max(0.0);
            let requested = gpui::px(top.clamp(0.0, maximum));
            if self.state.scroll_y != requested {
                self.state.scroll_y = requested;
                cx.emit(RichEditorEvent::ScrollPositionChanged);
            }
        }
        cx.notify();
        true
    }

    /// Backward-compatible explicit reveal; intentionally aligns to the top.
    ///
    /// Ordinary pointer selection must use viewport preservation instead.
    pub fn reveal_source_span(&mut self, source_span: SourceSpan, cx: &mut Context<Self>) -> bool {
        self.align_source_span_to_top(source_span, cx)
    }

    /// Installs one exact canonical source selection.
    pub fn set_selection(
        &mut self,
        selection: Selection,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        self.set_selection_with_reveal(selection, Some(RichRevealPolicy::ensure_visible()), cx)
    }

    /// Installs a selection for explicit container navigation without queuing
    /// ordinary caret reveal. The caller must apply its navigation policy.
    pub fn set_selection_without_reveal(
        &mut self,
        selection: Selection,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        self.set_selection_with_reveal(selection, None, cx)
    }

    pub(crate) fn set_navigation_selection(
        &mut self,
        selection: Selection,
        owner_block_index: usize,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        if !selection.is_collapsed() {
            return self.set_selection(selection, cx);
        }
        let geometry_target = match crate::focused_syntax::focused_syntax_unit_in_block_at_head(
            self.require_projection()?,
            owner_block_index,
            selection.head,
        ) {
            Ok(unit) => Some(unit),
            Err(
                crate::focused_syntax::FocusedSyntaxError::MissingSemanticUnit { .. }
                | crate::focused_syntax::FocusedSyntaxError::UnsupportedStructure { .. },
            ) => None,
            Err(crate::focused_syntax::FocusedSyntaxError::MissingOwner { .. }) => {
                return Err(RichEditorError::ProjectionPending);
            }
        };
        let before = self.state.selection;
        let (activation, presentation_changed) = self.activate_focused_syntax_region(
            selection.head,
            geometry_target,
            Some(PendingViewportAnchor::ensure_visible(
                selection.head,
                DEFAULT_REVEAL_MARGIN,
            )),
            cx,
        )?;
        if matches!(
            activation,
            crate::focused_syntax::FocusedSyntaxActivation::Activate(_)
        ) {
            Ok(presentation_changed || before != self.state.selection)
        } else {
            self.set_selection(selection, cx)
        }
    }

    fn set_selection_with_reveal(
        &mut self,
        selection: Selection,
        reveal_policy: Option<RichRevealPolicy>,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        {
            let document = self.document.read(cx);
            document.utf8_to_char(selection.anchor.offset)?;
            document.utf8_to_char(selection.head.offset)?;
            if let Some(projection) = &self.projection {
                let _ = projection.source_selection_to_visual_utf16(document, selection)?;
                for edge in [selection.anchor.offset, selection.head.offset] {
                    let Some(block_index) = projection.block_for_source(edge) else {
                        continue;
                    };
                    let Some(block) = projection.block(block_index) else {
                        continue;
                    };
                    if !block.permits_identity_editing()
                        || crate::virtualization::fallback_for_source_len(
                            block.source_span.len_bytes(),
                        )
                        .is_some()
                    {
                        continue;
                    }
                    let fragment = document.slice_to_string(block.source_span)?;
                    let edge_span = SourceSpan::empty_at(edge);
                    if let Some(requested) = crate::selection::first_invalid_grapheme_edge(
                        &fragment,
                        block.source_span,
                        edge_span,
                    ) {
                        return Err(RichEditorError::Cursor(
                            crate::cursor::CursorError::InvalidGraphemeBoundary { requested },
                        ));
                    }
                }
            }
        }
        let focused_presentation_changed =
            if self.focused_syntax_region.as_ref().is_some_and(|focused| {
                !focused
                    .source_span
                    .contains_inclusive_end(selection.anchor.offset)
                    || !focused
                        .source_span
                        .contains_inclusive_end(selection.head.offset)
            }) {
                self.clear_focused_syntax(cx)?
            } else {
                false
            };
        if self.state.selection == selection {
            self.reset_caret_blink(cx);
            return Ok(focused_presentation_changed);
        }
        self.block_input_origin = None;
        self.pending_block_input = None;
        self.state.selection = selection;
        self.reset_caret_blink(cx);
        self.preferred_vertical_x = None;
        if let Some(pending) = self.state.pending_inline_format {
            self.set_pending_inline_format(pending.retained_for_selection(selection), cx);
        }
        cx.emit(RichEditorEvent::SelectionChanged { selection });
        if let Some(policy) = reveal_policy {
            cx.emit(RichEditorEvent::RequestRevealSelection { policy });
        }
        cx.notify();
        Ok(true)
    }

    fn require_mutable(&self, operation: &'static str) -> Result<(), RichEditorError> {
        if self.state.read_only {
            Err(RichEditorError::ReadOnly { operation })
        } else {
            Ok(())
        }
    }

    fn require_projection(&self) -> Result<&RichProjection, RichEditorError> {
        self.projection
            .as_ref()
            .ok_or(RichEditorError::ProjectionPending)
    }

    /// Applies a platform committed replacement in visual UTF-16 coordinates.
    pub fn replace_committed(
        &mut self,
        requested_visual_utf16: Option<Range<usize>>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        self.reset_caret_blink(cx);
        if let Err(error) = self.try_replace_committed(requested_visual_utf16, replacement, cx) {
            self.record_editor_error("committed input", error, cx);
        }
    }

    fn try_replace_committed(
        &mut self,
        requested_visual_utf16: Option<Range<usize>>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        self.require_mutable("committed input")?;
        let projection = self.require_projection()?.clone();
        let selection = self.state.selection;
        if let Some((block_index, focused_span)) = self.focused_syntax_target() {
            let outcome = self.document.update(cx, |document, _| {
                crate::input::replace_focused_syntax(
                    document,
                    &projection,
                    (block_index, focused_span),
                    selection,
                    requested_visual_utf16,
                    replacement,
                    EditKind::Rich,
                )
            })?;
            return self.finish_input(outcome, cx);
        }
        if let Some(pending) = self.state.pending_inline_format {
            if replacement.contains('\r') || replacement.contains('\n') {
                self.set_pending_inline_format(None, cx);
            } else if matches!(
                pending.phase(),
                crate::pending_format::PendingInlineFormatPhase::Armed { .. }
            ) {
                let planned_selection = crate::input::resolve_visual_selection(
                    self.document.read(cx),
                    &projection,
                    requested_visual_utf16,
                    selection,
                )?;
                let _ = self.apply_formatting_command(
                    planned_selection,
                    crate::formatting::FormattingCommand::ApplyPending {
                        pending,
                        replacement: replacement.to_owned(),
                        input_kind: crate::formatting::PendingFormatInputKind::Ordinary,
                    },
                    cx,
                )?;
                return Ok(());
            } else {
                let planned_selection = crate::input::resolve_visual_selection(
                    self.document.read(cx),
                    &projection,
                    requested_visual_utf16,
                    selection,
                )?;
                let range = planned_selection.ordered_span();
                let decision =
                    crate::formatting::FormattingPlanner::plan_active_pending_replacement(
                        pending,
                        range,
                        range,
                        planned_selection,
                        self.document.read(cx).revision(),
                        replacement,
                        crate::formatting::PendingFormatInputKind::Ordinary,
                    );
                let _ = self.apply_formatting_decision(decision, cx)?;
                return Ok(());
            }
        }
        let planned_selection = crate::input::resolve_visual_selection(
            self.document.read(cx),
            &projection,
            requested_visual_utf16.clone(),
            selection,
        )?;
        let block_input_origin =
            self.block_input_origin_for_edit(&projection, planned_selection, cx);
        if let Some((outcome, caret)) = self.try_commit_tracked_block_prefix(
            &projection,
            block_input_origin,
            planned_selection,
            replacement,
            cx,
        )? {
            if let Err(error) = self.finish_input(outcome, cx) {
                match error {
                    RichEditorError::Projection(error) => {
                        self.state
                            .record_error("tracked block prefix optimistic projection", error);
                    }
                    other => return Err(other),
                }
            }
            self.refresh_block_input_after_commit(
                block_input_origin,
                planned_selection,
                replacement,
                caret,
                cx,
            )?;
            return Ok(());
        }
        let outcome = self.document.update(cx, |document, _| {
            crate::input::replace_committed(
                document,
                &projection,
                selection,
                requested_visual_utf16,
                replacement,
                EditKind::Rich,
            )
        })?;
        let committed_caret = match &outcome {
            RichInputOutcome::Transaction { outcome, .. }
                if outcome.is_changed() && outcome.selection_after().is_collapsed() =>
            {
                Some(outcome.selection_after().head)
            }
            _ => None,
        };
        self.finish_input(outcome, cx)?;
        if let Some(caret) = committed_caret {
            self.refresh_block_input_after_commit(
                block_input_origin,
                planned_selection,
                replacement,
                caret,
                cx,
            )?;
            if replacement == " " {
                self.apply_heading_trigger_after_commit(caret, cx)?;
            }
        }
        Ok(())
    }

    fn try_commit_tracked_block_prefix(
        &mut self,
        projection: &RichProjection,
        origin: Option<BlockInputOrigin>,
        selection: Selection,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Result<Option<(RichInputOutcome, TextAnchor)>, RichEditorError> {
        let Some(origin) = origin else {
            return Ok(None);
        };
        if replacement.is_empty() || replacement.contains(['\r', '\n']) || !selection.is_collapsed()
        {
            return Ok(None);
        }
        let block_index = match projection.block_for_source(selection.head.offset) {
            Some(block_index) => block_index,
            None => return Ok(None),
        };
        let Some(block) = projection.block(block_index) else {
            return Ok(None);
        };
        if matches!(
            block.kind,
            RichBlockKind::Paragraph | RichBlockKind::SyntheticEmpty
        ) {
            return Ok(None);
        }
        let (prefix, context) = {
            let document = self.document.read(cx);
            if !Self::block_input_origin_matches_selection(
                document,
                origin.line_start,
                origin.revision,
                selection,
            ) {
                return Ok(None);
            }
            let line = document.utf8_to_line(selection.head.offset)?;
            let content = document.line_content_span(line)?;
            if content.start() != origin.line_start || content.end() != selection.head.offset {
                return Ok(None);
            }
            let proposed_len = content
                .len_bytes()
                .checked_add(replacement.len())
                .ok_or(ProjectionError::CoordinateOverflow)?;
            if proposed_len > crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES {
                return Ok(None);
            }
            let mut prefix = document.slice_to_string(content)?;
            prefix.push_str(replacement);
            let context = crate::input_rules::BlockInputContext {
                thematic_break_safe: thematic_break_context_is_safe(document, line, &prefix),
                ..crate::input_rules::BlockInputContext::paragraph()
            };
            (prefix, context)
        };
        let has_candidate = [
            crate::input_rules::BlockInputEvent::CommittedSpace,
            crate::input_rules::BlockInputEvent::Enter,
        ]
        .into_iter()
        .any(|event| {
            matches!(
                crate::input_rules::block_input_rule_candidate(&prefix, event, context),
                crate::input_rules::BlockInputRuleDecision::Candidate(_)
            )
        });
        if !has_candidate && !block_input_prefix_may_continue(&prefix) {
            return Ok(None);
        }
        let insertion = SourceSpan::empty_at(selection.head.offset);
        let outcome = self.document.update(cx, |document, _| {
            crate::input::replace_source_span(
                document,
                projection,
                block_index,
                selection,
                insertion,
                replacement,
                EditKind::Rich,
            )
        })?;
        let caret = match &outcome {
            RichInputOutcome::Transaction { outcome, .. }
                if outcome.is_changed() && outcome.selection_after().is_collapsed() =>
            {
                outcome.selection_after().head
            }
            _ => return Ok(None),
        };
        Ok(Some((outcome, caret)))
    }

    fn apply_heading_trigger_after_commit(
        &mut self,
        caret: TextAnchor,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        let Some(current) = self.projection.as_ref() else {
            return Ok(false);
        };
        let Some(triggered) =
            crate::reconciliation::apply_heading_trigger(current, self.document.read(cx), caret)?
        else {
            return Ok(false);
        };
        let revision = triggered.projection.revision();
        self.projection = Some(triggered.projection);
        self.state.layouts.clear();
        cx.emit(RichEditorEvent::ProjectionChanged { revision });
        cx.notify();
        Ok(true)
    }

    fn block_input_origin_for_edit(
        &self,
        projection: &RichProjection,
        selection: Selection,
        cx: &App,
    ) -> Option<BlockInputOrigin> {
        if let Some(origin) = self.block_input_origin {
            let document = self.document.read(cx);
            if Self::block_input_origin_matches_selection(
                document,
                origin.line_start,
                origin.revision,
                selection,
            ) {
                return Some(origin);
            }
        }
        if !selection.is_collapsed() {
            return None;
        }
        let block_index = projection.block_for_source(selection.head.offset)?;
        let block = projection.block(block_index)?;
        if !matches!(
            block.kind,
            RichBlockKind::Paragraph | RichBlockKind::SyntheticEmpty
        ) {
            return None;
        }
        let document = self.document.read(cx);
        let line = document.utf8_to_line(selection.head.offset).ok()?;
        let line_start = document.line_start_utf8(line).ok()?;
        (selection.head.offset == line_start).then_some(BlockInputOrigin {
            line_start,
            revision: document.revision(),
        })
    }

    pub(crate) fn block_input_origin_matches_selection(
        document: &DocumentBuffer,
        line_start: Utf8Offset,
        revision: DocumentRevision,
        selection: Selection,
    ) -> bool {
        selection.is_collapsed()
            && revision == document.revision()
            && document
                .utf8_to_line(selection.head.offset)
                .and_then(|line| document.line_start_utf8(line))
                .is_ok_and(|current_line_start| current_line_start == line_start)
    }

    #[cfg(test)]
    pub(crate) fn thematic_block_input_tracking_for_test(&self) -> (bool, bool) {
        (
            self.block_input_origin.is_some(),
            self.pending_block_input.as_ref().is_some_and(|pending| {
                matches!(
                    pending.candidate,
                    crate::input_rules::BlockInputRuleCandidate::ThematicBreak { .. }
                )
            }),
        )
    }

    #[cfg(test)]
    pub(crate) const fn caret_blink_state_for_test(&self) -> (bool, bool) {
        (self.caret_blink_active, self.caret_visible)
    }

    #[cfg(test)]
    pub(crate) fn start_caret_blinking_for_test(&mut self, cx: &mut Context<Self>) {
        self.start_caret_blinking(cx);
    }

    fn refresh_block_input_after_commit(
        &mut self,
        origin: Option<BlockInputOrigin>,
        selection_before: Selection,
        replacement: &str,
        caret: TextAnchor,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        let Some(origin) = origin else {
            self.block_input_origin = None;
            self.pending_block_input = None;
            return Ok(());
        };
        if replacement.contains('\r')
            || replacement.contains('\n')
            || caret.offset < origin.line_start
        {
            self.block_input_origin = None;
            self.pending_block_input = None;
            return Ok(());
        }
        let revision = self.document.read(cx).revision();
        self.block_input_origin = Some(BlockInputOrigin {
            line_start: origin.line_start,
            revision,
        });
        let (prefix_span, prefix, context, found, retained_existing) = {
            let document = self.document.read(cx);
            let line = document.utf8_to_line(caret.offset)?;
            let content_span = document.line_content_span(line)?;
            if content_span.start() != origin.line_start || content_span.end() != caret.offset {
                (
                    SourceSpan::empty_at(origin.line_start),
                    String::new(),
                    crate::input_rules::BlockInputContext::paragraph(),
                    None,
                    false,
                )
            } else {
                let prefix_span = SourceSpan::try_new(origin.line_start, caret.offset)?;
                if prefix_span.len_bytes() > crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES {
                    (
                        prefix_span,
                        String::new(),
                        crate::input_rules::BlockInputContext::paragraph(),
                        None,
                        false,
                    )
                } else {
                    let prefix = document.slice_to_string(prefix_span)?;
                    let context = crate::input_rules::BlockInputContext {
                        thematic_break_safe: thematic_break_context_is_safe(
                            document, line, &prefix,
                        ),
                        ..crate::input_rules::BlockInputContext::paragraph()
                    };
                    let found = [
                        crate::input_rules::BlockInputEvent::CommittedSpace,
                        crate::input_rules::BlockInputEvent::Enter,
                    ]
                    .into_iter()
                    .find_map(|event| {
                        match crate::input_rules::block_input_rule_candidate(
                            &prefix, event, context,
                        ) {
                            crate::input_rules::BlockInputRuleDecision::Candidate(candidate) => {
                                Some((event, candidate))
                            }
                            crate::input_rules::BlockInputRuleDecision::NoMatch
                            | crate::input_rules::BlockInputRuleDecision::RequiresSplit(_) => None,
                        }
                    });
                    let retained_existing =
                        self.pending_block_input.as_ref().is_some_and(|pending| {
                            pending.line_start == origin.line_start
                                && selection_before.ordered_span().start()
                                    >= pending.prefix_span.end()
                                && document
                                    .slice_to_string(pending.prefix_span)
                                    .is_ok_and(|source| source == pending.prefix_source)
                        });
                    (prefix_span, prefix, context, found, retained_existing)
                }
            }
        };
        if let Some((event, candidate)) = found {
            self.pending_block_input = Some(PendingBlockInput {
                line_start: origin.line_start,
                revision,
                prefix_span,
                prefix_source: prefix,
                event,
                context,
                candidate,
            });
        } else if retained_existing {
            if let Some(pending) = self.pending_block_input.as_mut() {
                pending.revision = revision;
            }
        } else if !block_input_prefix_may_continue(&prefix) {
            self.block_input_origin = None;
            self.pending_block_input = None;
        } else {
            self.pending_block_input = None;
        }
        Ok(())
    }

    fn try_pending_block_input_enter(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        let Some(pending) = self.pending_block_input.clone() else {
            return Ok(false);
        };
        // Enter consumes the candidate regardless of success. A rejected or
        // stale candidate must never survive to a later line/selection.
        self.block_input_origin = None;
        self.pending_block_input = None;
        let selection = self.state.selection;
        let revision = self.document.read(cx).revision();
        if pending.revision != revision
            || !selection.is_collapsed()
            || selection.head.offset < pending.prefix_span.end()
        {
            return Ok(false);
        }
        {
            let document = self.document.read(cx);
            let line = document.utf8_to_line(selection.head.offset)?;
            let line_start = document.line_start_utf8(line)?;
            let line_content = document.line_content_span(line)?;
            if line_start != pending.line_start
                || line_content.start() != pending.line_start
                || line_content.end() != selection.head.offset
            {
                return Err(RichEditorError::BlockPlanRejected(
                    crate::input_rules::BlockPlanIssue {
                        operation: "block input rule",
                        reason: "Enter requires the exact end of the candidate physical line",
                        source_span: Some(line_content),
                    },
                ));
            }
        }
        let operation_span = SourceSpan::try_new(pending.line_start, selection.head.offset)?;
        let content_span = SourceSpan::try_new(pending.prefix_span.end(), selection.head.offset)?;
        let content_source =
            if content_span.len_bytes() <= crate::list::MAX_LIST_ITEM_EVIDENCE_BYTES {
                self.document.read(cx).slice_to_string(content_span)?
            } else {
                return Err(RichEditorError::BlockPlanRejected(
                    crate::input_rules::BlockPlanIssue {
                        operation: "block input rule",
                        reason: "candidate content exceeds bounded block evidence",
                        source_span: Some(content_span),
                    },
                ));
            };
        let line_ending = self.document.read(cx).preferred_line_ending();
        let decision = match &pending.candidate {
            crate::input_rules::BlockInputRuleCandidate::CodeFence { .. } => {
                if !content_span.is_empty() {
                    crate::input_rules::BlockEditDecision::RequiresSplit(
                        crate::input_rules::BlockPlanIssue {
                            operation: "code fence input rule",
                            reason: "code-fence candidate acquired unexpected trailing content",
                            source_span: Some(operation_span),
                        },
                    )
                } else {
                    crate::input_rules::plan_code_fence_enter(
                        pending.prefix_span,
                        &pending.prefix_source,
                        line_ending,
                        pending.context,
                    )
                }
            }
            crate::input_rules::BlockInputRuleCandidate::ThematicBreak { .. } => {
                if !content_span.is_empty() {
                    crate::input_rules::BlockEditDecision::RequiresSplit(
                        crate::input_rules::BlockPlanIssue {
                            operation: "thematic break input rule",
                            reason: "thematic-break candidate acquired unexpected trailing content",
                            source_span: Some(operation_span),
                        },
                    )
                } else {
                    crate::input_rules::plan_thematic_break_enter(
                        pending.prefix_span,
                        &pending.prefix_source,
                        line_ending,
                        pending.context,
                    )
                }
            }
            crate::input_rules::BlockInputRuleCandidate::Bullet { marker } => {
                let marker_source = marker.to_string();
                crate::list::plan_list_enter(crate::list::ListEnterRequest {
                    prefix_span: pending.prefix_span,
                    prefix_source: &pending.prefix_source,
                    indent_source: "",
                    marker_source: &marker_source,
                    content_span,
                    content_source: &content_source,
                    caret: selection.head.offset,
                    line_ending,
                    task: false,
                    depth: 0,
                    outdent_span: None,
                    outdent_source: None,
                })
            }
            crate::input_rules::BlockInputRuleCandidate::Ordered { number, delimiter } => {
                let marker_source = format!("{number}{delimiter}");
                crate::list::plan_list_enter(crate::list::ListEnterRequest {
                    prefix_span: pending.prefix_span,
                    prefix_source: &pending.prefix_source,
                    indent_source: "",
                    marker_source: &marker_source,
                    content_span,
                    content_source: &content_source,
                    caret: selection.head.offset,
                    line_ending,
                    task: false,
                    depth: 0,
                    outdent_span: None,
                    outdent_source: None,
                })
            }
            crate::input_rules::BlockInputRuleCandidate::Task { .. } => {
                crate::list::plan_list_enter(crate::list::ListEnterRequest {
                    prefix_span: pending.prefix_span,
                    prefix_source: &pending.prefix_source,
                    indent_source: "",
                    marker_source: "-",
                    content_span,
                    content_source: &content_source,
                    caret: selection.head.offset,
                    line_ending,
                    task: true,
                    depth: 0,
                    outdent_span: None,
                    outdent_source: None,
                })
            }
            crate::input_rules::BlockInputRuleCandidate::BlockQuote => {
                crate::blockquote::plan_blockquote_enter(
                    crate::blockquote::BlockquoteEnterRequest {
                        prefix_span: pending.prefix_span,
                        prefix_source: &pending.prefix_source,
                        active_layer_span: pending.prefix_span,
                        active_layer_source: &pending.prefix_source,
                        content_span,
                        content_source: &content_source,
                        caret: selection.head.offset,
                        line_ending,
                    },
                )
            }
        };
        let plan = match decision {
            crate::input_rules::BlockEditDecision::Apply(plan) => plan,
            crate::input_rules::BlockEditDecision::NoOp => return Ok(true),
            crate::input_rules::BlockEditDecision::RequiresSplit(issue) => {
                if let Some(source_span) = issue.source_span {
                    cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                }
                return Err(RichEditorError::BlockPlanRejected(issue));
            }
        };
        let outcome = self.document.update(cx, |document, _| {
            crate::input::apply_block_input_plan(
                document,
                crate::input::BlockInputApplication {
                    selection_before: selection,
                    operation_span,
                    prefix_span: pending.prefix_span,
                    prefix_source: &pending.prefix_source,
                    event: pending.event,
                    context: pending.context,
                    expected_candidate: &pending.candidate,
                    plan: &plan,
                },
            )
        })?;
        self.finish_input(outcome, cx)?;
        Ok(true)
    }

    /// Applies one exact marked-text callback.
    pub fn replace_marked(
        &mut self,
        requested_visual_utf16: Option<Range<usize>>,
        replacement: &str,
        relative_selection_utf16: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.try_replace_marked(
            requested_visual_utf16,
            replacement,
            relative_selection_utf16,
            cx,
        ) {
            self.record_editor_error("marked input", error, cx);
        }
    }

    fn try_replace_marked(
        &mut self,
        requested_visual_utf16: Option<Range<usize>>,
        replacement: &str,
        relative_selection_utf16: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        self.require_mutable("marked input")?;
        let projection = self.require_projection()?.clone();
        let selection = self.state.selection;
        if let Some((block_index, focused_span)) = self.focused_syntax_target() {
            let outcome = self.document.update(cx, |document, _| {
                crate::input::replace_marked_focused_syntax(
                    document,
                    &projection,
                    (block_index, focused_span),
                    selection,
                    requested_visual_utf16,
                    replacement,
                    relative_selection_utf16,
                )
            })?;
            return self.finish_input(outcome, cx);
        }
        let action = crate::ime::classify_marked_text(
            self.document.read(cx).composition().is_some(),
            replacement.is_empty(),
        );
        if let Some(pending) = self.state.pending_inline_format.filter(|pending| {
            matches!(
                pending.phase(),
                crate::pending_format::PendingInlineFormatPhase::Active { .. }
            )
        }) {
            let decision = match action {
                crate::ime::MarkedTextAction::Begin => {
                    let planned_selection = crate::input::resolve_visual_selection(
                        self.document.read(cx),
                        &projection,
                        requested_visual_utf16.clone(),
                        selection,
                    )?;
                    let range = planned_selection.ordered_span();
                    Some(
                        crate::formatting::FormattingPlanner::plan_active_pending_replacement(
                            pending,
                            range,
                            range,
                            planned_selection,
                            self.document.read(cx).revision(),
                            replacement,
                            crate::formatting::PendingFormatInputKind::CompositionCommit,
                        ),
                    )
                }
                crate::ime::MarkedTextAction::Update => {
                    let document = self.document.read(cx);
                    let composition = document
                        .composition()
                        .ok_or(RichInputError::NoActiveComposition)?;
                    Some(
                        crate::formatting::FormattingPlanner::plan_active_pending_replacement(
                            pending,
                            composition.original_range(),
                            composition.current_range(),
                            composition.selection_current(),
                            composition.revision_current(),
                            replacement,
                            crate::formatting::PendingFormatInputKind::CompositionCommit,
                        ),
                    )
                }
                crate::ime::MarkedTextAction::Cancel | crate::ime::MarkedTextAction::Ignore => None,
            };
            if let Some(decision) = decision {
                self.validate_formatting_decision(decision, cx)?;
            }
        }
        let prepared_template = match action {
            crate::ime::MarkedTextAction::Begin => {
                self.pending_composition_template = None;
                match self.state.pending_inline_format {
                    Some(pending)
                        if matches!(
                            pending.phase(),
                            crate::pending_format::PendingInlineFormatPhase::Armed { .. }
                        ) =>
                    {
                        Some(self.prepare_pending_composition(selection, pending, cx)?)
                    }
                    _ => None,
                }
            }
            crate::ime::MarkedTextAction::Update => {
                if let Some(template) = self.pending_composition_template {
                    self.verify_pending_composition_template(template, cx)?;
                } else if self.state.pending_inline_format.is_some_and(|pending| {
                    matches!(
                        pending.phase(),
                        crate::pending_format::PendingInlineFormatPhase::Armed { .. }
                    )
                }) {
                    return Err(RichEditorError::FormattingRejected(
                        crate::formatting::FormattingIssue {
                            operation: "pending composition format",
                            reason: "active composition has no bounded formatting template",
                            source_span: Some(selection.ordered_span()),
                        },
                    ));
                }
                None
            }
            crate::ime::MarkedTextAction::Cancel | crate::ime::MarkedTextAction::Ignore => None,
        };
        let block_input_origin = match action {
            crate::ime::MarkedTextAction::Begin | crate::ime::MarkedTextAction::Update => {
                let planned_selection = crate::input::resolve_visual_selection(
                    self.document.read(cx),
                    &projection,
                    requested_visual_utf16.clone(),
                    selection,
                )?;
                self.block_input_origin_for_edit(&projection, planned_selection, cx)
            }
            crate::ime::MarkedTextAction::Cancel | crate::ime::MarkedTextAction::Ignore => None,
        };
        let outcome = self.document.update(cx, |document, _| {
            crate::input::replace_marked(
                document,
                &projection,
                selection,
                requested_visual_utf16,
                replacement,
                relative_selection_utf16,
            )
        })?;
        if let Some(template) = prepared_template {
            self.pending_composition_template = Some(template);
        }
        let changed_revision = match &outcome {
            RichInputOutcome::Transaction { outcome, .. } if outcome.is_changed() => {
                Some(outcome.revision_after())
            }
            _ => None,
        };
        self.finish_input(outcome, cx)?;
        if matches!(
            action,
            crate::ime::MarkedTextAction::Cancel | crate::ime::MarkedTextAction::Ignore
        ) {
            self.block_input_origin = None;
            self.pending_block_input = None;
            self.set_pending_inline_format(None, cx);
        } else if replacement.contains('\r') || replacement.contains('\n') {
            self.block_input_origin = None;
            self.pending_block_input = None;
        } else if let (Some(origin), Some(revision)) = (block_input_origin, changed_revision) {
            self.block_input_origin = Some(BlockInputOrigin {
                line_start: origin.line_start,
                revision,
            });
            self.pending_block_input = None;
        }
        Ok(())
    }

    /// Commits the active composition from `replace_text_in_range`.
    pub fn commit_composition(
        &mut self,
        requested_visual_utf16: Option<Range<usize>>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.try_commit_composition(requested_visual_utf16, replacement, cx) {
            self.record_editor_error("composition commit", error, cx);
        }
    }

    fn try_commit_composition(
        &mut self,
        requested_visual_utf16: Option<Range<usize>>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        self.require_mutable("composition commit")?;
        let projection = self.require_projection()?.clone();
        let selection = self.state.selection;
        if let Some((block_index, focused_span)) = self.focused_syntax_target() {
            let outcome = self.document.update(cx, |document, _| {
                crate::input::commit_marked_focused_syntax(
                    document,
                    &projection,
                    block_index,
                    focused_span,
                    selection,
                    requested_visual_utf16,
                    replacement,
                )
            })?;
            return self.finish_input(outcome, cx);
        }
        if let Some(template) = self.pending_composition_template {
            self.verify_pending_composition_template(template, cx)?;
            let decision = {
                let document = self.document.read(cx);
                let composition = document
                    .composition()
                    .ok_or(RichInputError::NoActiveComposition)?;
                template.finalize(
                    composition.current_range(),
                    composition.selection_current(),
                    composition.revision_current(),
                    replacement,
                )
            };
            let outcome = match decision {
                crate::formatting::FormattingDecision::Applicable(plan) => {
                    self.document.update(cx, |document, _| {
                        crate::input::commit_formatting_composition(document, plan)
                    })?
                }
                crate::formatting::FormattingDecision::NoOp => {
                    self.document.update(cx, |document, _| {
                        crate::input::replace_marked(
                            document,
                            &projection,
                            selection,
                            None,
                            "",
                            None,
                        )
                    })?
                }
                crate::formatting::FormattingDecision::RequiresSplit(issue)
                | crate::formatting::FormattingDecision::AmbiguousMarkers(issue) => {
                    if let Some(source_span) = issue.source_span {
                        cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                    }
                    return Err(RichEditorError::FormattingRejected(issue));
                }
                crate::formatting::FormattingDecision::InvalidSelection(issue) => {
                    return Err(RichEditorError::FormattingRejected(issue));
                }
            };
            self.pending_composition_template = None;
            self.finish_input(outcome, cx)?;
            if replacement.is_empty() {
                self.set_pending_inline_format(None, cx);
            }
            return Ok(());
        }

        if self.state.pending_inline_format.is_some_and(|pending| {
            matches!(
                pending.phase(),
                crate::pending_format::PendingInlineFormatPhase::Armed { .. }
            )
        }) {
            return Err(RichEditorError::FormattingRejected(
                crate::formatting::FormattingIssue {
                    operation: "pending composition format",
                    reason: "active composition has no bounded formatting template",
                    source_span: Some(selection.ordered_span()),
                },
            ));
        }
        let active_pending = self.state.pending_inline_format.filter(|pending| {
            matches!(
                pending.phase(),
                crate::pending_format::PendingInlineFormatPhase::Active { .. }
            )
        });
        if let Some(pending) = active_pending {
            let decision = {
                let document = self.document.read(cx);
                let composition = document
                    .composition()
                    .ok_or(RichInputError::NoActiveComposition)?;
                crate::formatting::FormattingPlanner::plan_active_pending_replacement(
                    pending,
                    composition.original_range(),
                    composition.current_range(),
                    composition.selection_current(),
                    composition.revision_current(),
                    replacement,
                    crate::formatting::PendingFormatInputKind::CompositionCommit,
                )
            };
            let outcome = match decision {
                crate::formatting::FormattingDecision::Applicable(plan) => {
                    self.document.update(cx, |document, _| {
                        crate::input::commit_formatting_composition(document, plan)
                    })?
                }
                crate::formatting::FormattingDecision::NoOp => {
                    self.document.update(cx, |document, _| {
                        crate::input::replace_marked(
                            document,
                            &projection,
                            selection,
                            None,
                            "",
                            None,
                        )
                    })?
                }
                crate::formatting::FormattingDecision::RequiresSplit(issue)
                | crate::formatting::FormattingDecision::AmbiguousMarkers(issue) => {
                    if let Some(source_span) = issue.source_span {
                        cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                    }
                    return Err(RichEditorError::FormattingRejected(issue));
                }
                crate::formatting::FormattingDecision::InvalidSelection(issue) => {
                    return Err(RichEditorError::FormattingRejected(issue));
                }
            };
            self.finish_input(outcome, cx)?;
            if replacement.is_empty() {
                self.set_pending_inline_format(None, cx);
            }
            return Ok(());
        }

        let block_input_origin = self
            .block_input_origin
            .filter(|origin| origin.revision == self.document.read(cx).revision());
        let outcome = self.document.update(cx, |document, _| {
            crate::input::commit_marked(
                document,
                &projection,
                selection,
                requested_visual_utf16,
                replacement,
            )
        })?;
        let committed_caret = match &outcome {
            RichInputOutcome::Transaction { outcome, .. }
                if outcome.is_changed() && outcome.selection_after().is_collapsed() =>
            {
                Some(outcome.selection_after().head)
            }
            _ => None,
        };
        self.finish_input(outcome, cx)?;
        if let Some(caret) = committed_caret {
            self.refresh_block_input_after_commit(
                block_input_origin,
                selection,
                replacement,
                caret,
                cx,
            )?;
            if replacement.ends_with(' ') {
                self.apply_heading_trigger_after_commit(caret, cx)?;
            }
        }
        Ok(())
    }

    /// Records `unmark_text` without guessing commit or cancel.
    pub fn unmark(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.require_mutable("composition unmark") {
            self.record_error("composition unmark", error, cx);
            return;
        }
        let result = crate::input::unmark(self.document.read(cx));
        match result {
            Ok(RichInputOutcome::UnmarkInactive) => self.state.clear_error(),
            Ok(RichInputOutcome::UnmarkAmbiguous) => self.state.record_error(
                "composition unmark",
                "ambiguous termination; awaiting explicit commit or cancel",
            ),
            Ok(_) => {}
            Err(error) => self.state.record_error("composition unmark", error),
        }
        let document = self.document.read(cx);
        cx.emit(RichEditorEvent::CompositionChanged {
            revision: document.revision(),
            active: document.composition().is_some(),
        });
        cx.notify();
    }

    /// Reverts one shared history unit.
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.perform_history(HistoryDirection::Undo, cx);
    }

    /// Reapplies one shared history unit.
    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.perform_history(HistoryDirection::Redo, cx);
    }

    fn perform_history(&mut self, direction: HistoryDirection, cx: &mut Context<Self>) {
        let operation = match direction {
            HistoryDirection::Undo => "undo",
            HistoryDirection::Redo => "redo",
        };
        if let Err(error) = self.require_mutable(operation) {
            self.record_error(operation, error, cx);
            return;
        }
        self.set_pending_inline_format(None, cx);
        let result = self
            .document
            .update(cx, |document, _| crate::input::history(document, direction));
        match result {
            Ok(outcome) => {
                if let Err(error) = self.finish_input(outcome, cx) {
                    self.record_error(operation, error, cx);
                }
            }
            Err(error) => self.record_error(operation, error, cx),
        }
    }

    fn finish_input(
        &mut self,
        outcome: RichInputOutcome,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        let mut deferred_projection_error = None;
        match outcome {
            RichInputOutcome::Transaction {
                edited_before: _,
                evidence,
                inline_patch,
                pending_after,
                outcome,
            } => {
                let selection = outcome.selection_after();
                let revision = outcome.revision_after();
                let should_parse = outcome.should_parse();
                if outcome.is_changed() {
                    self.migrate_focused_syntax_after_transaction(&outcome)?;
                    if let Some(block_index) = self
                        .focused_syntax_region
                        .as_ref()
                        .map(|focused| focused.owner_block_index)
                    {
                        self.state.invalidate_block_measurement(block_index);
                        self.state.invalidate_block_layout(block_index);
                    }
                }
                if outcome.is_changed()
                    && let Some(current) = self.projection.take()
                {
                    let optimistic = match inline_patch.as_ref() {
                        Some(patch) => crate::formatting::apply_inline_projection_patch(
                            &current,
                            self.document.read(cx),
                            patch,
                            &outcome,
                        ),
                        None => crate::reconciliation::apply_optimistic_edit_with_evidence(
                            &current,
                            self.document.read(cx),
                            evidence,
                            &outcome,
                        ),
                    };
                    match optimistic {
                        Ok(optimistic) => {
                            self.projection = Some(optimistic.into_projection());
                        }
                        Err(error) => {
                            self.projection = None;
                            deferred_projection_error = Some(error);
                        }
                    }
                }
                self.state.selection = selection;
                if inline_patch.as_ref().is_some_and(|patch| {
                    matches!(
                        patch.kind(),
                        crate::formatting::InlineProjectionPatchKind::ActivatePending(_)
                            | crate::formatting::InlineProjectionPatchKind::ExtendPending(_)
                    )
                }) {
                    self.set_pending_inline_format(pending_after, cx);
                }
                self.state.layout_revision = revision;
                self.state.layouts.clear();
                self.state.caret_bounds = None;
                self.state.pending_reparse |= should_parse;
                cx.emit(RichEditorEvent::SelectionChanged { selection });
                cx.emit(RichEditorEvent::RequestRevealSelection {
                    policy: RichRevealPolicy::ensure_visible(),
                });
                if should_parse {
                    cx.emit(RichEditorEvent::DocumentChanged { revision });
                    cx.emit(RichEditorEvent::RequestReparse { revision });
                }
                let document = self.document.read(cx);
                cx.emit(RichEditorEvent::CompositionChanged {
                    revision,
                    active: document.composition().is_some(),
                });
            }
            RichInputOutcome::History {
                revision,
                selection,
                anchor_transform,
            } => {
                if let Some(focused) = self.focused_syntax_region.as_mut() {
                    focused.source_anchor = anchor_transform
                        .transform_anchor(focused.source_anchor)
                        .map_err(crate::projection_map::VisualMapError::from)
                        .map_err(ProjectionError::from)?;
                    focused.source_span = crate::projection_map::transformed_source_span(
                        &anchor_transform,
                        focused.source_span,
                    )
                    .map_err(ProjectionError::from)?;
                    focused.revision = revision;
                    focused.restore = None;
                }
                self.block_input_origin = None;
                self.pending_block_input = None;
                self.preferred_vertical_x = None;
                self.state.selection = selection;
                self.state.pending_reparse = true;
                self.state.layout_revision = revision;
                self.state.layouts.clear();
                self.projection = None;
                cx.emit(RichEditorEvent::SelectionChanged { selection });
                cx.emit(RichEditorEvent::RequestRevealSelection {
                    policy: RichRevealPolicy::ensure_visible(),
                });
                cx.emit(RichEditorEvent::DocumentChanged { revision });
                cx.emit(RichEditorEvent::RequestReparse { revision });
            }
            RichInputOutcome::IgnoredNoActiveComposition
            | RichInputOutcome::UnmarkInactive
            | RichInputOutcome::NoHistory => {}
            RichInputOutcome::UnmarkAmbiguous => {
                self.state.record_error(
                    "composition unmark",
                    "ambiguous termination; awaiting explicit commit or cancel",
                );
                cx.notify();
                return Ok(());
            }
        }
        cx.notify();
        if let Some(error) = deferred_projection_error {
            Err(RichEditorError::Projection(error))
        } else {
            self.state.clear_error();
            Ok(())
        }
    }

    fn migrate_focused_syntax_after_transaction(
        &mut self,
        outcome: &umark_document::TransactionOutcome,
    ) -> Result<(), RichEditorError> {
        let Some(focused) = self.focused_syntax_region.as_mut() else {
            return Ok(());
        };
        focused.source_anchor = outcome
            .anchor_transform()
            .transform_anchor(focused.source_anchor)
            .map_err(crate::projection_map::VisualMapError::from)
            .map_err(ProjectionError::from)?;
        focused.source_span = crate::projection_map::transformed_source_span(
            outcome.anchor_transform(),
            focused.source_span,
        )
        .map_err(ProjectionError::from)?;
        focused.revision = outcome.revision_after();
        if outcome.should_parse() {
            focused.restore = None;
        }
        Ok(())
    }

    fn record_error(
        &mut self,
        operation: &'static str,
        error: impl core::fmt::Display,
        cx: &mut Context<Self>,
    ) {
        self.state.record_error(operation, error);
        cx.notify();
    }

    fn record_editor_error(
        &mut self,
        operation: &'static str,
        error: RichEditorError,
        cx: &mut Context<Self>,
    ) {
        if let RichEditorError::Input(RichInputError::BlockPlanRejected(issue)) = &error
            && let Some(source_span) = issue.source_span
        {
            cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
        }
        self.record_error(operation, error, cx);
    }

    /// Selects the complete canonical document.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let selection = self.focused_syntax_target().map_or_else(
            || crate::selection::select_all(self.document.read(cx).len_bytes()),
            |(_, span)| {
                crate::selection::from_ordered_span(
                    span,
                    false,
                    AnchorBias::Before,
                    AnchorBias::After,
                )
            },
        );
        if let Err(error) = self.set_selection(selection, cx) {
            self.record_error("select all", error, cx);
        }
    }

    /// Requests Split-mode editing for the block at the active source caret.
    pub fn request_edit_in_split(&mut self, cx: &mut Context<Self>) {
        let source_span = self
            .projection
            .as_ref()
            .and_then(|projection| projection.block_for_source(self.state.selection.head.offset))
            .and_then(|index| self.projection.as_ref()?.block(index))
            .map_or(self.state.selection.ordered_span(), |block| {
                block.source_span
            });
        cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
    }

    /// Indents one exact list item or inserts four spaces in fenced code.
    pub fn indent(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_indent(cx) {
            self.record_error("indent", error, cx);
        }
    }

    fn try_indent(&mut self, cx: &mut Context<Self>) -> Result<(), RichEditorError> {
        self.require_mutable("indent")?;
        if self.document.read(cx).composition().is_some() {
            return Err(RichEditorError::CompositionActive);
        }
        let selection = self.state.selection;
        if !selection.is_collapsed() {
            return Err(RichEditorError::UnsupportedStructure {
                operation: "indent selection",
                source_span: selection.ordered_span(),
            });
        }
        let projection = self.require_projection()?.clone();
        let block_index = projection
            .block_for_source(selection.head.offset)
            .ok_or(RichEditorError::ProjectionPending)?;
        let block = projection
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
        let parsed = self
            .parsed
            .as_ref()
            .ok_or(RichEditorError::ProjectionPending)?
            .clone();
        let (owner, decision) = if crate::input::source_is_in_fenced_code(
            &projection,
            selection.head.offset,
        ) {
            let context = crate::block_context::fenced_code_context(
                self.document.read(cx),
                &parsed,
                &projection,
                selection.head,
            )
            .map_err(RichEditorError::BlockPlanRejected)?;
            (
                context.block_index,
                context.edit_decision(crate::code_block::CodeBlockEdit::Tab {
                    caret: selection.head.offset,
                    spaces: 4,
                }),
            )
        } else {
            match block.kind {
                RichBlockKind::List { .. } => {
                    let context = crate::block_context::list_context(
                        self.document.read(cx),
                        &parsed,
                        &projection,
                        selection.head,
                    )
                    .map_err(RichEditorError::BlockPlanRejected)?;
                    (context.block_index, context.indent_decision())
                }
                RichBlockKind::FencedCode => {
                    return Err(RichEditorError::BlockPlanRejected(
                        crate::input_rules::BlockPlanIssue {
                            operation: "fenced code Tab",
                            reason: "accepted projection has no exact fenced-code semantic owner",
                            source_span: Some(block.source_span),
                        },
                    ));
                }
                RichBlockKind::ThematicBreak
                | RichBlockKind::Table
                | RichBlockKind::Raw(_)
                | RichBlockKind::ReadOnlyStructured
                | RichBlockKind::RawFallback => {
                    return Err(RichEditorError::BlockPlanRejected(
                        crate::input_rules::BlockPlanIssue {
                            operation: "indent",
                            reason: "block has no exact editable indentation evidence",
                            source_span: Some(block.source_span),
                        },
                    ));
                }
                _ => return Ok(()),
            }
        };
        let _ = self.apply_block_decision(&projection, owner, decision, cx)?;
        Ok(())
    }

    /// Removes one parser-proven list indentation layer.
    pub fn outdent(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_outdent(cx) {
            self.record_error("outdent", error, cx);
        }
    }

    fn try_outdent(&mut self, cx: &mut Context<Self>) -> Result<(), RichEditorError> {
        self.require_mutable("outdent")?;
        if self.document.read(cx).composition().is_some() {
            return Err(RichEditorError::CompositionActive);
        }
        let selection = self.state.selection;
        if !selection.is_collapsed() {
            return Err(RichEditorError::UnsupportedStructure {
                operation: "outdent selection",
                source_span: selection.ordered_span(),
            });
        }
        let projection = self.require_projection()?.clone();
        let parsed = self
            .parsed
            .as_ref()
            .ok_or(RichEditorError::ProjectionPending)?
            .clone();
        let context = crate::block_context::list_context(
            self.document.read(cx),
            &parsed,
            &projection,
            selection.head,
        )
        .map_err(RichEditorError::BlockPlanRejected)?;
        let _ = self.apply_block_decision(
            &projection,
            context.block_index,
            context.outdent_decision(),
            cx,
        )?;
        Ok(())
    }

    /// Toggles the exact task checkbox owned by the current list item.
    pub fn toggle_task(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_toggle_task(self.state.selection.head, cx) {
            self.record_error("toggle task", error, cx);
        }
    }

    fn try_toggle_task(
        &mut self,
        anchor: TextAnchor,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        self.require_mutable("toggle task")?;
        if self.document.read(cx).composition().is_some() {
            return Err(RichEditorError::CompositionActive);
        }
        let projection = self.require_projection()?.clone();
        let parsed = self
            .parsed
            .as_ref()
            .ok_or(RichEditorError::ProjectionPending)?
            .clone();
        let context = crate::block_context::list_context(
            self.document.read(cx),
            &parsed,
            &projection,
            anchor,
        )
        .map_err(RichEditorError::BlockPlanRejected)?;
        let _ = self.apply_block_decision(
            &projection,
            context.block_index,
            context.task_toggle_decision(false),
            cx,
        )?;
        Ok(())
    }

    /// Moves left/right by one extended grapheme within parser-proven content.
    pub fn move_horizontal(&mut self, forward: bool, extend: bool, cx: &mut Context<Self>) {
        if self.document.read(cx).composition().is_some() {
            return;
        }
        let current = self.state.selection;
        if !extend && !current.is_collapsed() {
            let edge = if forward {
                current.ordered_span().end()
            } else {
                current.ordered_span().start()
            };
            let owner_block_index = self
                .projection
                .as_ref()
                .and_then(|projection| projection.block_for_source(edge));
            let result = if let Some(owner_block_index) = owner_block_index {
                let head = self.projection.as_ref().map_or(
                    TextAnchor::new(edge, AnchorBias::After),
                    |projection| {
                        navigation_head_in_projection(projection, edge, forward, owner_block_index)
                    },
                );
                self.set_navigation_selection(Selection::collapsed(head), owner_block_index, cx)
            } else {
                self.set_selection(Selection::collapsed_at(edge, AnchorBias::After), cx)
            };
            if let Err(error) = result {
                self.record_error("cursor movement", error, cx);
            }
            return;
        }
        let result = self.horizontal_destination(current.head.offset, forward, cx);
        match result {
            Ok((destination, owner_block_index)) => {
                let head = self.projection.as_ref().map_or(
                    TextAnchor::new(
                        destination,
                        if forward {
                            AnchorBias::After
                        } else {
                            AnchorBias::Before
                        },
                    ),
                    |projection| {
                        navigation_head_in_projection(
                            projection,
                            destination,
                            forward,
                            owner_block_index,
                        )
                    },
                );
                let selection = if extend {
                    Selection::new(current.anchor, head)
                } else {
                    Selection::collapsed(head)
                };
                let result = if extend {
                    self.set_selection(selection, cx)
                } else {
                    self.set_navigation_selection(selection, owner_block_index, cx)
                };
                if let Err(error) = result {
                    self.record_error("cursor movement", error, cx);
                }
            }
            Err(error) => self.record_error("cursor movement", error, cx),
        }
    }

    /// Moves to the nearest grapheme on the previous or next visual line.
    ///
    /// Neighbor blocks are shaped on demand, so virtualized geometry, fenced-
    /// code chrome, hidden fence rows, and code padding cannot create a
    /// keyboard-navigation gap.
    pub fn move_vertical(
        &mut self,
        forward: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.read(cx).composition().is_some() {
            return;
        }
        let result: Result<Option<(TextAnchor, Pixels, usize)>, RichEditorError> = (|| {
            let projection = self.require_projection()?;
            let current = self.state.selection;
            let assigned_block = projection
                .block_for_source(current.head.offset)
                .ok_or(RichEditorError::ProjectionPending)?;
            let viewport = self
                .state
                .viewport_bounds
                .ok_or(RichEditorError::ProjectionPending)?;
            if let Some(marker) =
                crate::focused_syntax::thematic_break_marker_span(projection, assigned_block)
                && forward
                && current.head.offset < marker.start()
            {
                let preferred_x = self.preferred_vertical_x.unwrap_or(Pixels::ZERO);
                return Ok(Some((
                    TextAnchor::after(marker.start()),
                    preferred_x,
                    assigned_block,
                )));
            }
            let current_block = assigned_block;
            let visual =
                projection.source_anchor_to_visual_utf16(self.document.read(cx), current.head)?;
            let current_layout = self.navigation_layout(current_block, viewport, window, cx)?;
            let current_line = current_layout
                .lines
                .iter()
                .enumerate()
                .position(|line| {
                    let (index, line) = line;
                    if visual == line.next_visual_utf16_start
                        && current_layout.lines.get(index.saturating_add(1)).is_some()
                    {
                        return false;
                    }
                    line.contains_visual_utf16(visual)
                        || (index.saturating_add(1) == current_layout.lines.len()
                            && visual == line.next_visual_utf16_start)
                })
                .ok_or(RichEditorError::ProjectionPending)?;
            let current_navigation =
                self.navigation_line_indices(projection, current_block, &current_layout, cx)?;
            let target = current_navigation
                .iter()
                .position(|index| *index == current_line)
                .and_then(|position| {
                    if forward {
                        current_navigation.get(position.saturating_add(1)).copied()
                    } else {
                        position
                            .checked_sub(1)
                            .and_then(|previous| current_navigation.get(previous).copied())
                    }
                })
                .map(|line_index| (current_layout.clone(), line_index));
            let target = if let Some(target) = target {
                Some(target)
            } else if !forward && !current_navigation.contains(&current_line) {
                current_navigation
                    .last()
                    .copied()
                    .map(|line_index| (current_layout.clone(), line_index))
            } else {
                let adjacent = if forward {
                    current_block
                        .checked_add(1)
                        .filter(|index| *index < projection.blocks().len())
                } else {
                    current_block.checked_sub(1)
                };
                let Some(adjacent) = adjacent else {
                    return Ok(None);
                };
                if let Some(destination) =
                    thematic_break_navigation_destination(projection, adjacent)
                {
                    let preferred_x = self.preferred_vertical_x.or_else(|| {
                        crate::selection_geometry::caret_bounds(
                            core::slice::from_ref(&current_layout),
                            visual,
                        )
                        .map(|bounds| bounds.origin.x)
                    });
                    let preferred_x = preferred_x.ok_or(RichEditorError::ProjectionPending)?;
                    return Ok(Some((destination, preferred_x, adjacent)));
                }
                let layout = self.navigation_layout(adjacent, viewport, window, cx)?;
                let indices = self.navigation_line_indices(projection, adjacent, &layout, cx)?;
                let line_index = if forward {
                    indices.first().copied()
                } else {
                    indices.last().copied()
                };
                line_index.map(|line_index| (layout, line_index))
            };
            let Some((target_layout, target_index)) = target else {
                return Ok(None);
            };
            let preferred_x = self.preferred_vertical_x.or_else(|| {
                crate::selection_geometry::caret_bounds(
                    core::slice::from_ref(&current_layout),
                    visual,
                )
                .map(|bounds| bounds.origin.x)
            });
            let preferred_x = preferred_x.ok_or(RichEditorError::ProjectionPending)?;
            if let Some(destination) =
                thematic_break_navigation_destination(projection, target_layout.block_index)
            {
                return Ok(Some((destination, preferred_x, target_layout.block_index)));
            }
            let target = target_layout
                .lines
                .get(target_index)
                .ok_or(RichEditorError::ProjectionPending)?;
            let target_visual =
                crate::selection_geometry::visual_utf16_for_line_x(target, preferred_x)
                    .ok_or(RichEditorError::ProjectionPending)?;
            let target_visual = snap_vertical_target_off_atomics(
                projection,
                target_layout.block_index,
                target_visual,
            );
            let mut destination = projection.visual_utf16_to_source_anchor(
                self.document.read(cx),
                target_visual,
                AnchorBias::After,
            )?;
            if projection
                .block(target_layout.block_index)
                .is_some_and(|block| matches!(block.kind, RichBlockKind::FencedCode))
                && !self.fenced_code_syntax_is_visible(projection, target_layout.block_index)
                && let Some(content) = projection
                    .block(target_layout.block_index)
                    .and_then(|block| block.content_span)
            {
                destination.offset = Utf8Offset::new(
                    destination
                        .offset
                        .get()
                        .clamp(content.start().get(), content.end().get()),
                );
            }
            let destination = navigation_head_in_projection(
                projection,
                destination.offset,
                forward,
                target_layout.block_index,
            );
            Ok(Some((destination, preferred_x, target_layout.block_index)))
        })();
        match result {
            Ok(Some((destination, preferred_x, owner_block_index))) => {
                let current = self.state.selection;
                let selection = if extend {
                    Selection::new(current.anchor, destination)
                } else {
                    Selection::collapsed(destination)
                };
                let result = if extend {
                    self.set_selection(selection, cx)
                } else {
                    self.set_navigation_selection(selection, owner_block_index, cx)
                };
                match result {
                    Ok(_) => self.preferred_vertical_x = Some(preferred_x),
                    Err(error) => self.record_error("vertical cursor movement", error, cx),
                }
            }
            Ok(None) => {}
            Err(error) => self.record_error("vertical cursor movement", error, cx),
        }
    }

    fn navigation_layout(
        &self,
        block_index: usize,
        viewport: Bounds<Pixels>,
        window: &mut Window,
        cx: &App,
    ) -> Result<crate::editor_state::LaidOutRichBlock, RichEditorError> {
        if self
            .projection
            .as_ref()
            .is_some_and(|projection| projection.revision() == self.state.layout_revision)
            && let Some(layout) = self
                .state
                .layouts
                .iter()
                .find(|layout| layout.block_index == block_index)
        {
            return Ok(layout.clone());
        }
        let mut layout = shape_block(self, block_index, viewport, window, cx)?;
        if let Some(plan) = structured_presentation_plan(self, &layout, viewport, window)
            .map_err(RichEditorError::NavigationGeometry)?
        {
            crate::presentation_geometry::apply_structured_layout_insets(&plan, &mut layout)
                .map_err(|error| RichEditorError::NavigationGeometry(error.to_string()))?;
            let resolved = crate::presentation_geometry::resolve_structured_presentation(
                &plan,
                &layout,
                viewport,
                Pixels::ZERO,
            )
            .map_err(|error| RichEditorError::NavigationGeometry(error.to_string()))?;
            crate::presentation_geometry::apply_resolved_code_line_bounds(&resolved, &mut layout)
                .map_err(|error| RichEditorError::NavigationGeometry(error.to_string()))?;
        }
        Ok(layout)
    }

    fn navigation_line_indices(
        &self,
        projection: &RichProjection,
        block_index: usize,
        layout: &crate::editor_state::LaidOutRichBlock,
        cx: &App,
    ) -> Result<Vec<usize>, RichEditorError> {
        let block = projection
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
        let prefix = projection
            .visual_index()
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
        let block_start = prefix.utf16_start();
        let block_end = crate::visual_text_index::VisualUtf16Offset::new(
            prefix
                .utf16_end()
                .get()
                .saturating_sub(usize::from(block.visual_map.has_block_separator())),
        );
        let real_block_lines = if block_start == block_end {
            layout
                .lines
                .iter()
                .enumerate()
                .find(|(index, line)| {
                    line.contains_visual_utf16(block_start)
                        || (index.saturating_add(1) == layout.lines.len()
                            && line.next_visual_utf16_start == block_start)
                })
                .map(|(index, _)| vec![index])
                .ok_or(RichEditorError::ProjectionPending)?
        } else {
            layout
                .lines
                .iter()
                .enumerate()
                .filter_map(|(index, line)| {
                    (line.visual_utf16_start < block_end
                        && line.next_visual_utf16_start > block_start)
                        .then_some(index)
                })
                .collect::<Vec<_>>()
        };
        if matches!(block.kind, RichBlockKind::ThematicBreak) {
            if let Some(marker) =
                crate::focused_syntax::thematic_break_marker_span(projection, block_index)
            {
                let marker_visual = projection.source_anchor_to_visual_utf16(
                    self.document.read(cx),
                    TextAnchor::after(marker.start()),
                )?;
                if let Some(index) = layout.lines.iter().position(|line| {
                    line.contains_visual_utf16(marker_visual)
                        || line.next_visual_utf16_start == marker_visual
                }) {
                    return Ok(vec![index]);
                }
            }
            if !layout.lines.is_empty() {
                return Ok(vec![0]);
            }
            return Err(RichEditorError::ProjectionPending);
        }
        if real_block_lines.is_empty() {
            return Err(RichEditorError::ProjectionPending);
        }
        if !matches!(block.kind, RichBlockKind::FencedCode) {
            return Ok(real_block_lines);
        }
        let fences_visible = self.fenced_code_syntax_is_visible(projection, block_index);
        if fences_visible {
            return Ok(real_block_lines);
        }
        let content = block
            .content_span
            .ok_or(RichEditorError::ProjectionPending)?;
        let start = projection.source_anchor_to_visual_utf16(
            self.document.read(cx),
            TextAnchor::after(content.start()),
        )?;
        let end = projection.source_anchor_to_visual_utf16(
            self.document.read(cx),
            TextAnchor::before(content.end()),
        )?;
        if content.is_empty() {
            return real_block_lines
                .into_iter()
                .find(|index| {
                    let Some(line) = layout.lines.get(*index) else {
                        return false;
                    };
                    line.contains_visual_utf16(start)
                        || (index.saturating_add(1) == layout.lines.len()
                            && line.next_visual_utf16_start == start)
                })
                .map(|index| vec![index])
                .ok_or(RichEditorError::ProjectionPending);
        }
        let indices = real_block_lines
            .into_iter()
            .filter(|index| {
                layout.lines.get(*index).is_some_and(|line| {
                    line.visual_utf16_start < end && line.next_visual_utf16_start > start
                })
            })
            .collect::<Vec<_>>();
        if indices.is_empty() {
            Err(RichEditorError::ProjectionPending)
        } else {
            Ok(indices)
        }
    }

    fn fenced_code_syntax_is_visible(
        &self,
        projection: &RichProjection,
        block_index: usize,
    ) -> bool {
        projection
            .semantic_regions(block_index)
            .into_iter()
            .flatten()
            .find_map(|region| match &region.kind {
                crate::semantic_projection::RichSemanticRegionKind::FencedCode(code) => {
                    Some(code.syntax_fences_visible)
                }
                _ => None,
            })
            .unwrap_or(false)
    }

    fn horizontal_destination(
        &self,
        from: Utf8Offset,
        forward: bool,
        cx: &App,
    ) -> Result<(Utf8Offset, usize), RichEditorError> {
        let projection = self.require_projection()?;
        Self::horizontal_destination_with_owner_in_projection(
            self.document.read(cx),
            projection,
            from,
            forward,
        )
    }

    #[cfg(test)]
    pub(crate) fn horizontal_destination_in_projection(
        document: &DocumentBuffer,
        projection: &RichProjection,
        from: Utf8Offset,
        forward: bool,
    ) -> Result<Utf8Offset, RichEditorError> {
        Self::horizontal_destination_with_owner_in_projection(document, projection, from, forward)
            .map(|(destination, _)| destination)
    }

    fn horizontal_destination_with_owner_in_projection(
        document: &DocumentBuffer,
        projection: &RichProjection,
        from: Utf8Offset,
        forward: bool,
    ) -> Result<(Utf8Offset, usize), RichEditorError> {
        let current_block = projection
            .block_for_source(from)
            .ok_or(RichEditorError::ProjectionPending)?;
        let block_indices: Box<dyn Iterator<Item = usize>> = if forward {
            Box::new(current_block..projection.blocks().len())
        } else {
            Box::new((0..=current_block).rev())
        };
        for block_index in block_indices {
            let block = projection
                .block(block_index)
                .ok_or(RichEditorError::ProjectionPending)?;
            if matches!(block.kind, RichBlockKind::ThematicBreak) {
                if let Some(destination) =
                    thematic_break_horizontal_destination(document, block, from, forward)?
                {
                    return Ok((destination, block_index));
                }
                continue;
            }
            if !block.permits_identity_editing() {
                let edge = if forward {
                    block.source_span.end()
                } else {
                    block.source_span.start()
                };
                if (forward && edge > from) || (!forward && edge < from) {
                    return Ok((edge, block_index));
                }
                continue;
            }
            let segments: Box<dyn Iterator<Item = &crate::projection_map::VisualSegment>> =
                if forward {
                    Box::new(block.visual_map.segments().iter())
                } else {
                    Box::new(block.visual_map.segments().iter().rev())
                };
            for segment in segments {
                let crate::projection_map::VisualSource::Span(span) = segment.source() else {
                    continue;
                };
                if forward && span.end() <= from {
                    continue;
                }
                if !forward && span.start() >= from {
                    continue;
                }
                match segment.kind() {
                    crate::projection_map::VisualSegmentKind::EditableIdentity => {
                        if !span.contains_inclusive_end(from) {
                            return Ok((
                                if forward { span.start() } else { span.end() },
                                block_index,
                            ));
                        }
                        let fragment = document.slice_to_string(span)?;
                        let destination = if forward {
                            crate::cursor::next_grapheme(&fragment, span, from)?
                        } else {
                            crate::cursor::previous_grapheme(&fragment, span, from)?
                        };
                        if let Some(destination) = destination {
                            return Ok((destination, block_index));
                        }
                    }
                    crate::projection_map::VisualSegmentKind::AtomicSemantic => {
                        return Ok((if forward { span.end() } else { span.start() }, block_index));
                    }
                    crate::projection_map::VisualSegmentKind::HiddenMarker
                    | crate::projection_map::VisualSegmentKind::SyntheticReadOnly
                    | crate::projection_map::VisualSegmentKind::BlockSeparator => {}
                }
            }
        }
        Ok((from, current_block))
    }

    /// Deletes the previous grapheme or parser-proven heading prefix.
    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_delete(false, cx) {
            self.record_editor_error("backspace", error, cx);
        }
    }

    /// Deletes the next grapheme.
    pub fn delete_forward(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_delete(true, cx) {
            self.record_editor_error("delete forward", error, cx);
        }
    }

    fn try_delete(&mut self, forward: bool, cx: &mut Context<Self>) -> Result<(), RichEditorError> {
        self.require_mutable(if forward {
            "delete forward"
        } else {
            "backspace"
        })?;
        let projection = self.require_projection()?.clone();
        let selection = self.state.selection;
        if let Some((block_index, focused_span)) = self.focused_syntax_target() {
            let range = if selection.is_collapsed() {
                let fragment = self.document.read(cx).slice_to_string(focused_span)?;
                let caret = selection.head.offset;
                if forward {
                    crate::cursor::grapheme_after(&fragment, focused_span, caret)?
                } else {
                    crate::cursor::grapheme_before(&fragment, focused_span, caret)?
                }
                .unwrap_or_else(|| SourceSpan::empty_at(caret))
            } else {
                selection.ordered_span()
            };
            if range.is_empty() {
                return Ok(());
            }
            let requested = projection.source_selection_to_visual_utf16(
                self.document.read(cx),
                crate::selection::from_ordered_span(
                    range,
                    false,
                    AnchorBias::Before,
                    AnchorBias::After,
                ),
            )?;
            let outcome = self.document.update(cx, |document, _| {
                crate::input::replace_focused_syntax(
                    document,
                    &projection,
                    (block_index, focused_span),
                    selection,
                    Some(requested.start().get()..requested.end().get()),
                    "",
                    EditKind::Delete,
                )
            })?;
            return self.finish_input(outcome, cx);
        }
        let block_index = projection
            .block_for_source(selection.ordered_span().start())
            .ok_or(RichEditorError::ProjectionPending)?;
        let block = projection
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
        if matches!(
            block.kind,
            RichBlockKind::ThematicBreak
                | RichBlockKind::Table
                | RichBlockKind::Raw(_)
                | RichBlockKind::ReadOnlyStructured
                | RichBlockKind::RawFallback
        ) {
            cx.emit(RichEditorEvent::RequestEditInSplit {
                source_span: block.source_span,
            });
            return Err(RichEditorError::UnsupportedStructure {
                operation: if forward {
                    "delete read-only block"
                } else {
                    "backspace read-only block"
                },
                source_span: block.source_span,
            });
        }
        if !forward && selection.is_collapsed() && block.kind == RichBlockKind::BlockQuote {
            let parsed = self
                .parsed
                .as_ref()
                .ok_or(RichEditorError::ProjectionPending)?
                .clone();
            let context = crate::block_context::blockquote_context(
                self.document.read(cx),
                &parsed,
                &projection,
                selection.head,
            )
            .map_err(RichEditorError::BlockPlanRejected)?;
            let decision = context.backspace_decision();
            if !matches!(decision, crate::input_rules::BlockEditDecision::NoOp) {
                let _ =
                    self.apply_block_decision(&projection, context.block_index, decision, cx)?;
                return Ok(());
            }
        }
        let (range, parser_proven_structural) = if !selection.is_collapsed() {
            let range = selection.ordered_span();
            if !crate::clipboard::deletion_is_structure_safe(
                self.document.read(cx),
                &projection,
                range,
            ) {
                return Err(RichEditorError::UnsupportedStructure {
                    operation: "delete selection",
                    source_span: range,
                });
            }
            (range, false)
        } else {
            let content = effective_content_span(block);
            let caret = selection.head.offset;
            if !forward
                && matches!(block.kind, RichBlockKind::Heading(_))
                && caret == content.start()
            {
                (
                    block.heading_prefix_edit_span().ok_or(
                        RichEditorError::UnsupportedStructure {
                            operation: "heading backspace",
                            source_span: block.source_span,
                        },
                    )?,
                    true,
                )
            } else {
                let fragment = self.document.read(cx).slice_to_string(content)?;
                let grapheme = if forward {
                    crate::cursor::grapheme_after(&fragment, content, caret)
                } else {
                    crate::cursor::grapheme_before(&fragment, content, caret)
                };
                match grapheme {
                    Ok(Some(range)) => (range, false),
                    Ok(None) => return Ok(()),
                    Err(error) => return Err(RichEditorError::Cursor(error)),
                }
            }
        };
        if !parser_proven_structural
            && !crate::clipboard::deletion_is_structure_safe(
                self.document.read(cx),
                &projection,
                range,
            )
        {
            return Err(RichEditorError::UnsupportedStructure {
                operation: if selection.is_collapsed() {
                    "delete grapheme"
                } else {
                    "delete selection"
                },
                source_span: range,
            });
        }
        self.set_pending_inline_format(None, cx);
        if !parser_proven_structural && !selection.is_collapsed() {
            return self.apply_committed_selection_replacement(
                &projection,
                "",
                EditKind::Delete,
                cx,
            );
        }
        self.apply_parser_authorized_edit(&projection, block_index, range, "", EditKind::Rich, cx)
    }

    /// Inserts preferred line-ending bytes with ATX-heading rules.
    pub fn insert_newline(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_insert_newline(cx) {
            self.record_error("insert newline", error, cx);
        }
    }

    fn try_insert_newline(&mut self, cx: &mut Context<Self>) -> Result<(), RichEditorError> {
        self.require_mutable("insert newline")?;
        self.set_pending_inline_format(None, cx);
        if let Some((block_index, focused_span)) = self.focused_syntax_target() {
            let projection = self.require_projection()?.clone();
            let selection = self.state.selection;
            let line_ending = self.document.read(cx).preferred_line_ending().as_str();
            let outcome = self.document.update(cx, |document, _| {
                crate::input::replace_focused_syntax(
                    document,
                    &projection,
                    (block_index, focused_span),
                    selection,
                    None,
                    line_ending,
                    EditKind::Rich,
                )
            })?;
            return self.finish_input(outcome, cx);
        }
        if self.try_pending_block_input_enter(cx)? {
            return Ok(());
        }
        let projection = self.require_projection()?.clone();
        let selection = self.state.selection;
        let block_index = projection
            .block_for_source(selection.ordered_span().start())
            .ok_or(RichEditorError::ProjectionPending)?;
        let block = projection
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
        if !selection.is_collapsed() {
            let line_ending = self.document.read(cx).preferred_line_ending().as_str();
            let outcome = self.document.update(cx, |document, _| {
                crate::input::replace_committed(
                    document,
                    &projection,
                    selection,
                    None,
                    line_ending,
                    EditKind::Rich,
                )
            })?;
            return self.finish_input(outcome, cx);
        }
        let caret = selection.head.offset;
        let line_ending = self.document.read(cx).preferred_line_ending();
        let parsed = self.parsed.clone();
        let semantic_code = projection
            .semantic_regions(block_index)
            .is_some_and(|regions| {
                regions.iter().any(|region| {
                    matches!(
                        region.kind,
                        crate::semantic_projection::RichSemanticRegionKind::FencedCode(_)
                    ) && region.source_span.contains_inclusive_end(caret)
                })
            });
        if matches!(block.kind, RichBlockKind::FencedCode) || semantic_code {
            let parsed = parsed.ok_or(RichEditorError::ProjectionPending)?;
            let context = crate::block_context::fenced_code_context(
                self.document.read(cx),
                &parsed,
                &projection,
                selection.head,
            )
            .map_err(RichEditorError::BlockPlanRejected)?;
            let decision = context
                .edit_decision(crate::code_block::CodeBlockEdit::Enter { caret, line_ending });
            let _ = self.apply_block_decision(&projection, context.block_index, decision, cx)?;
            return Ok(());
        }
        if matches!(block.kind, RichBlockKind::List { .. }) {
            let parsed = parsed.ok_or(RichEditorError::ProjectionPending)?;
            let context = crate::block_context::list_context(
                self.document.read(cx),
                &parsed,
                &projection,
                selection.head,
            )
            .map_err(RichEditorError::BlockPlanRejected)?;
            let decision = context.enter_decision(line_ending);
            let _ = self.apply_block_decision(&projection, context.block_index, decision, cx)?;
            return Ok(());
        }
        if matches!(block.kind, RichBlockKind::BlockQuote) {
            let parsed = parsed.ok_or(RichEditorError::ProjectionPending)?;
            let context = crate::block_context::blockquote_context(
                self.document.read(cx),
                &parsed,
                &projection,
                selection.head,
            )
            .map_err(RichEditorError::BlockPlanRejected)?;
            let decision = context.enter_decision(line_ending);
            let _ = self.apply_block_decision(&projection, context.block_index, decision, cx)?;
            return Ok(());
        }
        let (range, insertion) = match block.kind {
            RichBlockKind::Heading(level) if block.permits_identity_editing() => {
                let content = effective_content_span(block);
                let prefix = block.heading_prefix_edit_span().ok_or(
                    RichEditorError::UnsupportedStructure {
                        operation: "heading enter",
                        source_span: block.source_span,
                    },
                )?;
                match crate::input_rules::plan_heading_enter(
                    block.source_span,
                    prefix,
                    content,
                    caret,
                    level,
                    line_ending,
                ) {
                    Some(crate::input_rules::HeadingEnterPlan::ExitEmpty { marker_span }) => {
                        (marker_span, "")
                    }
                    Some(crate::input_rules::HeadingEnterPlan::Split { caret, insertion })
                    | Some(crate::input_rules::HeadingEnterPlan::ParagraphAfter {
                        caret,
                        insertion,
                    }) => (caret, insertion),
                    None => {
                        return Err(RichEditorError::UnsupportedStructure {
                            operation: "heading enter",
                            source_span: block.source_span,
                        });
                    }
                }
            }
            RichBlockKind::Paragraph | RichBlockKind::SyntheticEmpty => {
                (selection.ordered_span(), line_ending.as_str())
            }
            _ => {
                return Err(RichEditorError::UnsupportedStructure {
                    operation: "insert newline",
                    source_span: block.source_span,
                });
            }
        };
        self.apply_parser_authorized_edit(
            &projection,
            block_index,
            range,
            insertion,
            EditKind::Rich,
            cx,
        )
    }

    fn apply_parser_authorized_edit(
        &mut self,
        projection: &RichProjection,
        block_index: usize,
        range: SourceSpan,
        replacement: &str,
        kind: EditKind,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        let selection = self.state.selection;
        let outcome = self.document.update(cx, |document, _| {
            crate::input::replace_source_span(
                document,
                projection,
                block_index,
                selection,
                range,
                replacement,
                kind,
            )
        })?;
        self.finish_input(outcome, cx)
    }

    fn apply_committed_selection_replacement(
        &mut self,
        projection: &RichProjection,
        replacement: &str,
        kind: EditKind,
        cx: &mut Context<Self>,
    ) -> Result<(), RichEditorError> {
        let selection = self.state.selection;
        let outcome = self.document.update(cx, |document, _| {
            crate::input::replace_committed(
                document,
                projection,
                selection,
                None,
                replacement,
                kind,
            )
        })?;
        self.finish_input(outcome, cx)
    }

    fn apply_block_decision(
        &mut self,
        projection: &RichProjection,
        block_index: usize,
        decision: crate::input_rules::BlockEditDecision,
        cx: &mut Context<Self>,
    ) -> Result<bool, RichEditorError> {
        match decision {
            crate::input_rules::BlockEditDecision::Apply(plan) => {
                self.set_pending_inline_format(None, cx);
                let selection = self.state.selection;
                let outcome = self.document.update(cx, |document, _| {
                    crate::input::apply_block_plan(
                        document,
                        projection,
                        block_index,
                        selection,
                        &plan,
                    )
                })?;
                self.finish_input(outcome, cx)?;
                Ok(true)
            }
            crate::input_rules::BlockEditDecision::NoOp => {
                self.state.clear_error();
                Ok(false)
            }
            crate::input_rules::BlockEditDecision::RequiresSplit(issue) => {
                if let Some(source_span) = issue.source_span {
                    cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                }
                Err(RichEditorError::BlockPlanRejected(issue))
            }
        }
    }

    /// Copies visible semantic text without Markdown markers.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let result = (|| {
            let projection = self.require_projection()?;
            let staged = crate::clipboard::stage_copy(
                self.document.read(cx),
                projection,
                self.state.selection,
            )?;
            if let Some(staged) = staged {
                let clipboard = crate::clipboard::GpuiClipboard::new(cx);
                crate::clipboard::write_staged(&clipboard, &staged)?;
            }
            Ok::<(), RichEditorError>(())
        })();
        match result {
            Ok(()) => self.state.clear_error(),
            Err(error) => self.record_error("copy", error, cx),
        }
    }

    /// Writes visible text once, then applies Cut as one transaction.
    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_cut(cx) {
            self.record_error("cut", error, cx);
        }
    }

    fn try_cut(&mut self, cx: &mut Context<Self>) -> Result<(), RichEditorError> {
        self.require_mutable("cut")?;
        let projection = self.require_projection()?.clone();
        let selection = self.state.selection;
        if let Some((block_index, focused_span)) = self.focused_syntax_target() {
            let staged =
                crate::clipboard::stage_copy(self.document.read(cx), &projection, selection)?;
            let Some(staged) = staged else {
                return Ok(());
            };
            let clipboard = crate::clipboard::GpuiClipboard::new(cx);
            crate::clipboard::write_staged(&clipboard, &staged)?;
            let outcome = self.document.update(cx, |document, _| {
                crate::input::replace_focused_syntax(
                    document,
                    &projection,
                    (block_index, focused_span),
                    selection,
                    None,
                    "",
                    EditKind::Delete,
                )
            })?;
            return self.finish_input(outcome, cx);
        }
        let staged =
            match crate::clipboard::stage_cut(self.document.read(cx), &projection, selection) {
                Ok(staged) => staged,
                Err(crate::clipboard::RichClipboardError::CutNotIdentityEditable {
                    span,
                    copy,
                }) => {
                    let clipboard = crate::clipboard::GpuiClipboard::new(cx);
                    crate::clipboard::write_staged(&clipboard, &copy)?;
                    return Err(
                        crate::clipboard::RichClipboardError::CutNotIdentityEditable { span, copy }
                            .into(),
                    );
                }
                Err(error) => return Err(error.into()),
            };
        let Some(staged) = staged else {
            return Ok(());
        };
        let clipboard = crate::clipboard::GpuiClipboard::new(cx);
        crate::clipboard::write_staged_cut(&clipboard, &staged)?;
        self.set_pending_inline_format(None, cx);
        self.apply_committed_selection_replacement(&projection, "", EditKind::Delete, cx)
    }

    /// Pastes platform plain text through one source transaction.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_paste(cx) {
            self.record_editor_error("paste", error, cx);
        }
    }

    fn try_paste(&mut self, cx: &mut Context<Self>) -> Result<(), RichEditorError> {
        use crate::clipboard::ClipboardRead as _;
        self.require_mutable("paste")?;
        let text = crate::clipboard::GpuiClipboard::new(cx).read_plain_text();
        let Some(text) = text else {
            return Ok(());
        };
        if let Some((block_index, focused_span)) = self.focused_syntax_target() {
            let projection = self.require_projection()?.clone();
            let selection = self.state.selection;
            let outcome = self.document.update(cx, |document, _| {
                crate::input::replace_focused_syntax(
                    document,
                    &projection,
                    (block_index, focused_span),
                    selection,
                    None,
                    &text,
                    EditKind::Paste,
                )
            })?;
            return self.finish_input(outcome, cx);
        }
        if let Some(pending) = self.state.pending_inline_format {
            if text.contains('\r') || text.contains('\n') {
                self.set_pending_inline_format(None, cx);
            } else if matches!(
                pending.phase(),
                crate::pending_format::PendingInlineFormatPhase::Armed { .. }
            ) {
                let selection = self.state.selection;
                let _ = self.apply_formatting_command(
                    selection,
                    crate::formatting::FormattingCommand::ApplyPending {
                        pending,
                        replacement: text,
                        input_kind: crate::formatting::PendingFormatInputKind::Paste,
                    },
                    cx,
                )?;
                return Ok(());
            } else {
                let selection = self.state.selection;
                let range = selection.ordered_span();
                let decision =
                    crate::formatting::FormattingPlanner::plan_active_pending_replacement(
                        pending,
                        range,
                        range,
                        selection,
                        self.document.read(cx).revision(),
                        &text,
                        crate::formatting::PendingFormatInputKind::Paste,
                    );
                let _ = self.apply_formatting_decision(decision, cx)?;
                return Ok(());
            }
        }
        let projection = self.require_projection()?.clone();
        let selection = self.state.selection;
        let outcome = self.document.update(cx, |document, _| {
            crate::input::replace_committed(
                document,
                &projection,
                selection,
                None,
                &text,
                EditKind::Paste,
            )
        })?;
        self.finish_input(outcome, cx)?;
        Ok(())
    }

    pub(crate) fn record_input_handler_error(
        &mut self,
        operation: &'static str,
        error: impl core::fmt::Display,
        cx: &mut Context<Self>,
    ) {
        self.record_error(operation, error, cx);
    }

    fn selection_for_click(
        &self,
        anchor: TextAnchor,
        click_count: usize,
        shift: bool,
        cx: &App,
    ) -> Result<Selection, RichEditorError> {
        if click_count < 2 {
            return crate::selection::pointer_click_selection(
                self.state.selection,
                anchor,
                click_count,
                shift,
                None,
                self.state.selection.ordered_span(),
            )
            .ok_or(RichEditorError::ProjectionPending);
        }
        let projection = self.require_projection()?;
        let block_index = projection
            .block_for_source(anchor.offset)
            .ok_or(RichEditorError::ProjectionPending)?;
        let block = projection
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
        let content = effective_content_span(block);
        let word = if click_count >= 3 {
            None
        } else {
            let text = self.document.read(cx).slice_to_string(content)?;
            Some(
                crate::selection::word_span_at(&text, content, anchor.offset).ok_or(
                    RichEditorError::UnsupportedStructure {
                        operation: "word selection",
                        source_span: content,
                    },
                )?,
            )
        };
        crate::selection::pointer_click_selection(
            self.state.selection,
            anchor,
            click_count,
            shift,
            word,
            content,
        )
        .ok_or(RichEditorError::UnsupportedStructure {
            operation: "pointer selection",
            source_span: content,
        })
    }

    fn atomic_semantic_region_for_point(
        &self,
        point: gpui::Point<Pixels>,
    ) -> Option<crate::semantic_projection::RichSemanticRegion> {
        let projection = self.projection.as_ref()?;
        if let Some(target) = self
            .state
            .structured_hit_targets
            .iter()
            .rev()
            .find(|target| {
                matches!(
                    target.kind,
                    crate::editor_state::StructuredHitTargetKind::TaskCheckbox
                        | crate::editor_state::StructuredHitTargetKind::Image
                ) && target.bounds.contains(&point)
            })
        {
            let block = projection.block(target.block_index)?;
            if !block.source_span.contains(target.source_span.start())
                || !block
                    .source_span
                    .contains_inclusive_end(target.source_span.end())
            {
                return None;
            }
            return projection
                .semantic_regions(target.block_index)?
                .iter()
                .find(|region| {
                    region.source_span == target.source_span
                        && matches!(
                            (&target.kind, &region.kind),
                            (
                                crate::editor_state::StructuredHitTargetKind::TaskCheckbox,
                                crate::semantic_projection::RichSemanticRegionKind::TaskCheckbox(_)
                            ) | (
                                crate::editor_state::StructuredHitTargetKind::Image,
                                crate::semantic_projection::RichSemanticRegionKind::Image(_)
                            )
                        )
                })
                .cloned();
        }
        let layout = self.state.layouts.iter().find(|layout| {
            point.y >= layout.origin.y && point.y <= layout.origin.y + layout.height
        })?;
        let visual = crate::selection_geometry::visual_utf16_for_point(&self.state.layouts, point)?;
        let prefix = projection.visual_index().block(layout.block_index)?;
        let local = crate::visual_text_index::VisualUtf16Offset::new(
            visual.get().checked_sub(prefix.utf16_start().get())?,
        );
        let block = projection.block(layout.block_index)?;
        projection
            .semantic_regions(layout.block_index)?
            .iter()
            .filter(|region| {
                matches!(
                    region.kind,
                    crate::semantic_projection::RichSemanticRegionKind::TaskCheckbox(_)
                        | crate::semantic_projection::RichSemanticRegionKind::Image(_)
                ) && block.visual_map.segments().iter().any(|segment| {
                    segment.source()
                        == crate::projection_map::VisualSource::Span(region.source_span)
                        && segment.visual_utf16_range().start() <= local
                        && local <= segment.visual_utf16_range().end()
                })
            })
            .max_by_key(|region| region.depth)
            .cloned()
    }

    fn on_mouse_down(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus(window, cx);
        if let Some(layout) = self.state.layouts.iter().find(|layout| {
            event.position.y >= layout.origin.y
                && event.position.y <= layout.origin.y + layout.height
        }) && crate::virtualization::fallback_for_source_len(layout.source_span.len_bytes())
            .is_some()
        {
            let source_span = layout.source_span;
            if event.click_count >= 2 {
                cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
            } else {
                let selection = crate::selection::from_ordered_span(
                    source_span,
                    false,
                    AnchorBias::Before,
                    AnchorBias::After,
                );
                if let Err(error) = self.set_selection(selection, cx) {
                    self.record_error("large block selection", error, cx);
                }
            }
            self.drag_anchor = None;
            cx.notify();
            return;
        }
        if let Some(target) = structured_hit_target_for_point(
            &self.state.structured_hit_targets,
            crate::editor_state::StructuredHitTargetKind::Table,
            event.position,
        )
        .copied()
        {
            self.drag_anchor = None;
            if event.click_count >= 2 {
                cx.emit(RichEditorEvent::RequestEditInSplit {
                    source_span: target.source_span,
                });
            } else {
                let selection = crate::selection::from_ordered_span(
                    target.source_span,
                    false,
                    AnchorBias::Before,
                    AnchorBias::After,
                );
                if let Err(error) = self.set_selection(selection, cx) {
                    self.record_error("table selection", error, cx);
                }
            }
            return;
        }
        if let Some(region) = self.atomic_semantic_region_for_point(event.position) {
            match region.kind {
                crate::semantic_projection::RichSemanticRegionKind::TaskCheckbox(_) => {
                    self.drag_anchor = None;
                    if self.state.read_only {
                        let selection = crate::selection::from_ordered_span(
                            region.source_span,
                            false,
                            AnchorBias::Before,
                            AnchorBias::After,
                        );
                        if let Err(error) = self.set_selection(selection, cx) {
                            self.record_error("task checkbox selection", error, cx);
                        }
                    } else if let Err(error) =
                        self.try_toggle_task(TextAnchor::after(region.source_span.start()), cx)
                    {
                        self.record_error("task checkbox click", error, cx);
                    }
                    return;
                }
                crate::semantic_projection::RichSemanticRegionKind::Image(_) => {
                    self.drag_anchor = None;
                    if event.click_count >= 2 {
                        cx.emit(RichEditorEvent::RequestEditInSplit {
                            source_span: region.source_span,
                        });
                    } else {
                        let selection = crate::selection::from_ordered_span(
                            region.source_span,
                            false,
                            AnchorBias::Before,
                            AnchorBias::After,
                        );
                        if let Err(error) = self.set_selection(selection, cx) {
                            self.record_error("image selection", error, cx);
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
        let Some(projection) = self.projection.as_ref() else {
            return;
        };
        let hit_layout = self
            .state
            .layouts
            .iter()
            .filter(|layout| {
                event.position.y >= layout.origin.y
                    && event.position.y <= layout.origin.y + layout.height
            })
            .find(|layout| {
                projection
                    .block(layout.block_index)
                    .is_some_and(|block| matches!(block.kind, RichBlockKind::ThematicBreak))
            })
            .or_else(|| {
                self.state.layouts.iter().find(|layout| {
                    event.position.y >= layout.origin.y
                        && event.position.y <= layout.origin.y + layout.height
                })
            });
        let hit_block_index = hit_layout.map(|layout| layout.block_index);
        let thematic_click = self
            .state
            .focused_syntax_hit_targets
            .iter()
            .rev()
            .find(|target| {
                target.unit_kind == crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak
                    && target.bounds.contains(&event.position)
            })
            .map(|target| target.owner_block_index)
            .or(hit_block_index.filter(|index| {
                projection
                    .block(*index)
                    .is_some_and(|block| matches!(block.kind, RichBlockKind::ThematicBreak))
            }));
        if let Some(block_index) = thematic_click {
            let supported = self
                .projection
                .as_ref()
                .and_then(|projection| projection.block(block_index))
                .is_some_and(|block| {
                    Self::block_supports_focused_syntax(self.parsed.as_deref(), block_index, block)
                });
            let source_span =
                crate::focused_syntax::thematic_break_marker_span(projection, block_index)
                    .or_else(|| projection.block(block_index).map(|block| block.source_span));
            if supported && let Some(source_span) = source_span {
                let anchor = TextAnchor::after(source_span.start());
                let unit = crate::focused_syntax::FocusedSyntaxUnit {
                    owner_block_index: block_index,
                    source_span,
                    unit_kind: crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak,
                };
                let viewport_anchor = Some(PendingViewportAnchor::ensure_visible(
                    anchor,
                    DEFAULT_REVEAL_MARGIN,
                ));
                match self.activate_focused_syntax_region(anchor, Some(unit), viewport_anchor, cx) {
                    Ok((crate::focused_syntax::FocusedSyntaxActivation::Activate(_), _)) => {
                        self.drag_anchor = (event.click_count == 1).then_some(anchor);
                        if let Err(error) =
                            self.set_selection_without_reveal(Selection::collapsed(anchor), cx)
                        {
                            self.record_error("thematic break selection", error, cx);
                        }
                    }
                    Ok((
                        crate::focused_syntax::FocusedSyntaxActivation::RequiresSplit {
                            source_span,
                        },
                        _,
                    )) => {
                        self.drag_anchor = None;
                        if event.click_count >= 2 {
                            cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                        } else if let Err(error) = self.set_selection(
                            crate::selection::from_ordered_span(
                                source_span,
                                false,
                                AnchorBias::Before,
                                AnchorBias::After,
                            ),
                            cx,
                        ) {
                            self.record_error("unsupported block selection", error, cx);
                        }
                    }
                    Ok(_) => {}
                    Err(error) => self.record_error("thematic break activation", error, cx),
                }
                return;
            }
        }
        if let Some(layout) = hit_layout
            && let Some(block) = projection.block(layout.block_index)
        {
            if matches!(block.kind, RichBlockKind::Table) {
                self.drag_anchor = None;
                return;
            }
            if !Self::block_supports_focused_syntax(
                self.parsed.as_deref(),
                layout.block_index,
                block,
            ) {
                let source_span = block.source_span;
                if event.click_count >= 2 {
                    cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                } else {
                    let selection = crate::selection::from_ordered_span(
                        source_span,
                        false,
                        AnchorBias::Before,
                        AnchorBias::After,
                    );
                    if let Err(error) = self.set_selection(selection, cx) {
                        self.record_error("read-only block selection", error, cx);
                    }
                }
                self.drag_anchor = None;
                cx.notify();
                return;
            }
        }
        let result = crate::hit_test::source_anchor_for_point(
            self.document.read(cx),
            projection,
            &self.state.layouts,
            event.position,
            AnchorBias::After,
        );
        match result {
            Ok(anchor) => {
                if hit_block_index.is_some() {
                    let geometry_target = focused_syntax_hit_target_for_point(
                        &self.state.focused_syntax_hit_targets,
                        event.position,
                    )
                    .copied()
                    .map(crate::focused_syntax::FocusedSyntaxHitTarget::unit);
                    if self.document.read(cx).composition().is_some() {
                        let requested = geometry_target.map_or_else(
                            || {
                                crate::focused_syntax::focused_syntax_activation_at_head(
                                    projection, anchor,
                                )
                            },
                            crate::focused_syntax::FocusedSyntaxActivation::Activate,
                        );
                        let same_unit = matches!(
                            requested,
                            crate::focused_syntax::FocusedSyntaxActivation::Activate(unit)
                                if self.focused_syntax_region.as_ref().is_some_and(|focused| {
                                    focused.owner_block_index == unit.owner_block_index
                                        && focused.source_span == unit.source_span
                                        && focused.unit_kind == unit.unit_kind
                                })
                        );
                        if !same_unit {
                            self.state.record_error(
                                "focused syntax switch",
                                "input-method composition must commit or cancel before switching syntax units",
                            );
                            cx.notify();
                            return;
                        }
                    }
                    // A visible pointer click must not pin the caret to an
                    // exact window Y while Focused Syntax reflows the block.
                    // It requests only the minimum correction needed if the
                    // final caret actually leaves the safe viewport.
                    let viewport_anchor = Some(PendingViewportAnchor::ensure_visible(
                        anchor,
                        DEFAULT_REVEAL_MARGIN,
                    ));
                    let activation = match self.activate_focused_syntax_region(
                        anchor,
                        geometry_target,
                        viewport_anchor,
                        cx,
                    ) {
                        Ok((activation, _)) => activation,
                        Err(error) => {
                            self.record_error("focused syntax activation", error, cx);
                            return;
                        }
                    };
                    match activation {
                        crate::focused_syntax::FocusedSyntaxActivation::Activate(_) => {}
                        crate::focused_syntax::FocusedSyntaxActivation::NoEditableUnit => {}
                        crate::focused_syntax::FocusedSyntaxActivation::RequiresSplit {
                            source_span,
                        } => {
                            self.drag_anchor = None;
                            if event.click_count >= 2 {
                                cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                            } else {
                                let selection = crate::selection::from_ordered_span(
                                    source_span,
                                    false,
                                    AnchorBias::Before,
                                    AnchorBias::After,
                                );
                                if let Err(error) = self.set_selection(selection, cx) {
                                    self.record_error("unsupported block selection", error, cx);
                                }
                            }
                            return;
                        }
                    }
                }
                match self.selection_for_click(anchor, event.click_count, event.modifiers.shift, cx)
                {
                    Ok(selection) => {
                        self.drag_anchor = (event.click_count == 1).then_some(selection.anchor);
                        if let Err(error) = self.set_selection_without_reveal(selection, cx) {
                            self.record_error("pointer selection", error, cx);
                        }
                    }
                    Err(error) => self.record_error("pointer selection", error, cx),
                }
            }
            Err(error) => self.record_error("pointer hit test", error, cx),
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.dragging() {
            let hovered_table = structured_hit_target_for_point(
                &self.state.structured_hit_targets,
                crate::editor_state::StructuredHitTargetKind::Table,
                event.position,
            )
            .map(|target| target.source_span);
            if self.state.hovered_table != hovered_table {
                self.state.hovered_table = hovered_table;
                cx.notify();
            }
            return;
        }
        let Some(anchor) = self.drag_anchor else {
            return;
        };
        let Some(projection) = self.projection.as_ref() else {
            return;
        };
        if let Some(layout) = self.state.layouts.iter().find(|layout| {
            event.position.y >= layout.origin.y
                && event.position.y <= layout.origin.y + layout.height
        }) && crate::virtualization::fallback_for_source_len(layout.source_span.len_bytes())
            .is_some()
        {
            self.state.record_error(
                "drag selection",
                "large block drag selection is unavailable; use an explicit Split command",
            );
            self.drag_anchor = None;
            cx.notify();
            return;
        }
        match crate::hit_test::source_anchor_for_point(
            self.document.read(cx),
            projection,
            &self.state.layouts,
            event.position,
            AnchorBias::After,
        ) {
            Ok(head) => {
                let selection = crate::selection::pointer_drag_selection(anchor, head);
                if let Err(error) = self.set_selection(selection, cx) {
                    self.record_error("drag selection", error, cx);
                }
            }
            Err(error) => self.record_error("drag hit test", error, cx),
        }
    }

    fn on_mouse_up(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag_anchor = None;
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(window.line_height());
        let hovered = self
            .state
            .layouts
            .iter()
            .find(|layout| {
                event.position.y >= layout.origin.y
                    && event.position.y <= layout.origin.y + layout.height
            })
            .and_then(|layout| {
                let block = self
                    .projection
                    .as_ref()
                    .and_then(|projection| projection.block(layout.block_index))?;
                let viewport_width = self
                    .state
                    .viewport_bounds
                    .map_or(Pixels::ZERO, |bounds| bounds.size.width.max(px(1.0)));
                let code_line = layout.lines.iter().find(|line| {
                    line.horizontal_scroll_owner.is_some()
                        && line
                            .interaction_bounds
                            .is_some_and(|bounds| bounds.contains(&event.position))
                });
                let (target_kind, node_id, widest, available, current) =
                    if let Some(code_line) = code_line {
                        let node_id = code_line.horizontal_scroll_owner?;
                        (
                            crate::scrolling::RichScrollTargetKind::FencedCode,
                            Some(node_id),
                            layout
                                .lines
                                .iter()
                                .filter(|line| line.horizontal_scroll_owner == Some(node_id))
                                .map(|line| line.shaped.width())
                                .fold(Pixels::ZERO, Pixels::max),
                            code_line
                                .text_clip_bounds
                                .map_or(px(1.0), |bounds| bounds.size.width.max(px(1.0))),
                            self.state.horizontal_scroll_for(node_id),
                        )
                    } else if matches!(block.kind, RichBlockKind::Table) {
                        let node_id = block.node_id?;
                        (
                            crate::scrolling::RichScrollTargetKind::Table,
                            Some(node_id),
                            self.state.presentation_horizontal_extent_for(node_id),
                            viewport_width,
                            self.state.horizontal_scroll_for(node_id),
                        )
                    } else {
                        (
                            crate::scrolling::RichScrollTargetKind::Other,
                            None,
                            Pixels::ZERO,
                            viewport_width,
                            Pixels::ZERO,
                        )
                    };
                Some((
                    target_kind,
                    node_id,
                    (widest - available).max(Pixels::ZERO),
                    current,
                ))
            });
        let viewport_height = self
            .state
            .viewport_bounds
            .map_or(0.0, |bounds| f32::from(bounds.size.height));
        let vertical_maximum =
            (self.state.block_viewport.total_height() - viewport_height).max(0.0);
        let vertical_before = f32::from(self.state.scroll_y);
        let (block_kind, node_id, horizontal_maximum, horizontal_current) = hovered.map_or(
            (
                crate::scrolling::RichScrollTargetKind::None,
                None,
                Pixels::ZERO,
                Pixels::ZERO,
            ),
            |(kind, node_id, maximum, current)| (kind, node_id, maximum, current),
        );
        let plan = match crate::scrolling::plan_scroll_event(crate::scrolling::RichScrollInput {
            delta_x: f32::from(delta.x),
            delta_y: f32::from(delta.y),
            shift: event.modifiers.shift,
            horizontal_current: f32::from(horizontal_current),
            horizontal_maximum: f32::from(horizontal_maximum),
            vertical_current: vertical_before,
            vertical_maximum,
        }) {
            Ok(plan) => plan,
            Err(error) => {
                self.state.record_error("rich editor scroll", error);
                cx.notify();
                return;
            }
        };
        self.state.last_scroll_diagnostic = Some(crate::scrolling::RichScrollDiagnostic {
            delta_x: f32::from(delta.x),
            delta_y: f32::from(delta.y),
            shift: event.modifiers.shift,
            block_kind,
            horizontal_maximum: f32::from(horizontal_maximum),
            horizontal_current: f32::from(horizontal_current),
            horizontal_requested: plan.horizontal_requested,
            chosen_axis: plan.chosen_axis,
            vertical_before,
            vertical_after: plan.vertical_requested,
        });
        if plan.chosen_axis == crate::scrolling::RichScrollAxis::Horizontal {
            let Some(node_id) = node_id else {
                self.state.record_error(
                    "rich editor scroll",
                    "horizontal plan has no Code/Table owner",
                );
                cx.notify();
                return;
            };
            if !self
                .state
                .set_horizontal_scroll(node_id, px(plan.horizontal_requested))
            {
                self.state.record_error(
                    "rich editor scroll",
                    "horizontal plan did not change the declared offset",
                );
                cx.notify();
                return;
            }
            self.state.layouts.clear();
            self.state.caret_bounds = None;
            cx.notify();
            return;
        }
        if plan.chosen_axis == crate::scrolling::RichScrollAxis::None {
            return;
        }
        if plan.vertical_requested != vertical_before {
            self.state.scroll_y = px(plan.vertical_requested);
            self.state.layouts.clear();
            self.state.caret_bounds = None;
            cx.emit(RichEditorEvent::ScrollPositionChanged);
            cx.notify();
        }
    }

    pub(crate) fn candidate_bounds(
        &mut self,
        visual: crate::visual_text_index::VisualUtf16Offset,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(bounds) = crate::selection_geometry::caret_bounds(&self.state.layouts, visual) {
            self.state.caret_bounds = Some(bounds);
            return Some(bounds);
        }
        let block_index = self.projection.as_ref()?.block_at_visual_utf16(visual)?;
        if let Some(block) = self.projection.as_ref()?.block(block_index)
            && crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
                .is_some()
        {
            self.state.record_error(
                "candidate geometry",
                "large block candidate geometry is unavailable; use an explicit Split command",
            );
            cx.notify();
            return None;
        }
        let mut layout = match shape_block(self, block_index, element_bounds, window, cx) {
            Ok(layout) => layout,
            Err(error) => {
                self.state.record_error("candidate geometry", error);
                cx.notify();
                return None;
            }
        };
        match structured_presentation_plan(self, &layout, element_bounds, window) {
            Ok(Some(plan)) => {
                if let Err(error) =
                    crate::presentation_geometry::apply_structured_layout_insets(&plan, &mut layout)
                {
                    self.state
                        .record_error("candidate presentation geometry", error);
                    cx.notify();
                    return None;
                }
            }
            Ok(None) => {}
            Err(error) => {
                self.state
                    .record_error("candidate structured presentation", error);
                cx.notify();
                return None;
            }
        }
        self.state
            .layouts
            .retain(|current| current.block_index != block_index);
        self.state.layouts.push(layout);
        self.state
            .layouts
            .sort_by_key(|current| current.block_index);
        let bounds = crate::selection_geometry::caret_bounds(&self.state.layouts, visual)?;
        self.state.caret_bounds = Some(bounds);
        Some(bounds)
    }
}

impl Render for RichEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.image_requests_deferred {
            self.image_requests_deferred = false;
            cx.defer_in(window, |editor, _, cx| {
                editor.emit_local_image_requests(cx);
            });
        }
        let focus_handle = self.state.focus_handle.clone();
        let read_only = self.state.read_only;
        div()
            .id("umark-rich-editor")
            .key_context(crate::actions::KEY_CONTEXT)
            .track_focus(&focus_handle)
            .role(gpui::accesskit::Role::TextInput)
            .aria_label("Umark rich Markdown editor")
            .cursor(CursorStyle::IBeam)
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .when(!read_only, |element| {
                element
                    .on_action(cx.listener(|editor, _: &crate::actions::RichUndo, _, cx| {
                        editor.undo(cx);
                    }))
                    .on_action(cx.listener(|editor, _: &crate::actions::RichRedo, _, cx| {
                        editor.redo(cx);
                    }))
                    .on_action(
                        cx.listener(|editor, _: &crate::actions::RichBackspace, _, cx| {
                            editor.backspace(cx);
                        }),
                    )
                    .on_action(cx.listener(
                        |editor, _: &crate::actions::RichDeleteForward, _, cx| {
                            editor.delete_forward(cx);
                        },
                    ))
                    .on_action(cx.listener(
                        |editor, _: &crate::actions::RichInsertNewline, _, cx| {
                            editor.insert_newline(cx);
                        },
                    ))
                    .on_action(
                        cx.listener(|editor, _: &crate::actions::RichIndent, _, cx| {
                            editor.indent(cx);
                        }),
                    )
                    .on_action(
                        cx.listener(|editor, _: &crate::actions::RichOutdent, _, cx| {
                            editor.outdent(cx);
                        }),
                    )
                    .on_action(
                        cx.listener(|editor, _: &crate::actions::RichToggleTask, _, cx| {
                            editor.toggle_task(cx);
                        }),
                    )
                    .on_action(cx.listener(|editor, _: &crate::actions::RichCut, _, cx| {
                        editor.cut(cx);
                    }))
                    .on_action(cx.listener(|editor, _: &crate::actions::RichPaste, _, cx| {
                        editor.paste(cx);
                    }))
                    .on_action(
                        cx.listener(|editor, _: &crate::actions::RichToggleBold, _, cx| {
                            editor.toggle_inline_format(
                                crate::pending_format::PendingInlineFormatKind::Bold,
                                cx,
                            );
                        }),
                    )
                    .on_action(cx.listener(
                        |editor, _: &crate::actions::RichToggleItalic, _, cx| {
                            editor.toggle_inline_format(
                                crate::pending_format::PendingInlineFormatKind::Italic,
                                cx,
                            );
                        },
                    ))
                    .on_action(cx.listener(
                        |editor, _: &crate::actions::RichToggleStrikethrough, _, cx| {
                            editor.toggle_inline_format(
                                crate::pending_format::PendingInlineFormatKind::Strikethrough,
                                cx,
                            );
                        },
                    ))
                    .on_action(cx.listener(
                        |editor, _: &crate::actions::RichToggleInlineCode, _, cx| {
                            editor.toggle_inline_format(
                                crate::pending_format::PendingInlineFormatKind::InlineCode,
                                cx,
                            );
                        },
                    ))
                    .on_action(
                        cx.listener(|editor, _: &crate::actions::RichEditLink, _, cx| {
                            editor.request_link_edit(cx);
                        }),
                    )
            })
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichCancel, _, cx| {
                    editor.cancel_inline_input(cx);
                }),
            )
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichMoveLeft, _, cx| {
                    editor.move_horizontal(false, false, cx);
                }),
            )
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichMoveLeftExtend, _, cx| {
                    editor.move_horizontal(false, true, cx);
                }),
            )
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichMoveRight, _, cx| {
                    editor.move_horizontal(true, false, cx);
                }),
            )
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichMoveRightExtend, _, cx| {
                    editor.move_horizontal(true, true, cx);
                }),
            )
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichMoveUp, window, cx| {
                    editor.move_vertical(false, false, window, cx);
                }),
            )
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichMoveUpExtend, window, cx| {
                    editor.move_vertical(false, true, window, cx);
                }),
            )
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichMoveDown, window, cx| {
                    editor.move_vertical(true, false, window, cx);
                }),
            )
            .on_action(cx.listener(
                |editor, _: &crate::actions::RichMoveDownExtend, window, cx| {
                    editor.move_vertical(true, true, window, cx);
                },
            ))
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichSelectAll, _, cx| {
                    editor.select_all(cx);
                }),
            )
            .on_action(cx.listener(|editor, _: &crate::actions::RichCopy, _, cx| {
                editor.copy(cx);
            }))
            .on_action(
                cx.listener(|editor, _: &crate::actions::RichEditInSplit, _, cx| {
                    editor.request_edit_in_split(cx);
                }),
            )
            .child(RichEditorElement {
                editor: cx.entity(),
            })
    }
}

struct RichEditorElement {
    editor: Entity<RichEditor>,
}

#[derive(Clone)]
struct RichStructuredTextPaint {
    shaped: gpui::ShapedLine,
    origin: gpui::Point<Pixels>,
    line_height: Pixels,
    align: TextAlign,
    align_width: Option<Pixels>,
    clip_bounds: Bounds<Pixels>,
}

#[derive(Clone)]
struct RichStructuredImagePaint {
    clip_bounds: Bounds<Pixels>,
    image_bounds: Bounds<Pixels>,
    image: Arc<RenderImage>,
    corner_radius: Pixels,
}

#[derive(Default)]
struct RichStructuredPaint {
    backgrounds: Vec<PaintQuad>,
    foregrounds: Vec<PaintQuad>,
    overlays: Vec<PaintQuad>,
    texts: Vec<RichStructuredTextPaint>,
    images: Vec<RichStructuredImagePaint>,
    structured_selection_overlays: Vec<PaintQuad>,
    top_overlays: Vec<PaintQuad>,
    top_texts: Vec<RichStructuredTextPaint>,
    suppressed_text_blocks: BTreeSet<usize>,
    hidden_visual_ranges: BTreeMap<usize, Vec<Range<usize>>>,
    hit_targets: Vec<crate::editor_state::StructuredHitTarget>,
    horizontal_extents: BTreeMap<umark_render_model::RenderNodeId, Pixels>,
    applied_horizontal_scroll: BTreeMap<umark_render_model::RenderNodeId, Pixels>,
}

struct RichPrepaintState {
    background: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    layouts: Vec<crate::editor_state::LaidOutRichBlock>,
    structured: RichStructuredPaint,
    content_mask: ContentMask<Pixels>,
}

struct RichLayoutPass {
    layouts: Vec<crate::editor_state::LaidOutRichBlock>,
    failure: Option<String>,
}

#[derive(Clone, Debug)]
struct RichMeasurementPass {
    changed: bool,
    failure: Option<String>,
}

fn shape_rich_layout_pass(
    editor: &Entity<RichEditor>,
    bounds: Bounds<Pixels>,
    active_block: Option<usize>,
    window: &mut Window,
    cx: &App,
) -> RichLayoutPass {
    let plan = {
        let editor = editor.read(cx);
        editor.state.block_viewport.plan(
            f32::from(editor.state.scroll_y),
            f32::from(bounds.size.height),
            active_block,
        )
    };
    let mut layouts = Vec::new();
    for block_index in plan.indices() {
        match shape_block(editor.read(cx), block_index, bounds, window, cx) {
            Ok(mut layout) => {
                match structured_presentation_plan(editor.read(cx), &layout, bounds, window) {
                    Ok(Some(structured)) => {
                        if let Err(error) =
                            crate::presentation_geometry::apply_structured_layout_insets(
                                &structured,
                                &mut layout,
                            )
                        {
                            return RichLayoutPass {
                                layouts,
                                failure: Some(error.to_string()),
                            };
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        return RichLayoutPass {
                            layouts,
                            failure: Some(error),
                        };
                    }
                }
                layouts.push(layout);
            }
            Err(error) => {
                return RichLayoutPass {
                    layouts,
                    failure: Some(error.to_string()),
                };
            }
        }
    }
    RichLayoutPass {
        layouts,
        failure: None,
    }
}

fn apply_rich_measurements(
    editor: &Entity<RichEditor>,
    layouts: &[crate::editor_state::LaidOutRichBlock],
    cx: &mut App,
) -> RichMeasurementPass {
    let measurements: Vec<_> = layouts
        .iter()
        .map(|layout| (layout.block_index, f32::from(layout.height)))
        .collect();
    editor.update(cx, |editor, _| {
        let scroll_y = f32::from(editor.state.scroll_y);
        let scroll_anchor = editor
            .state
            .block_viewport
            .block_at_y(scroll_y)
            .and_then(|block| {
                editor
                    .state
                    .block_viewport
                    .block_top(block)
                    .map(|top| (block, (scroll_y - top).max(0.0)))
            });
        let (changed, failure) = match editor
            .state
            .block_viewport
            .set_measured_heights(&measurements)
        {
            Ok(changed) => (changed, None),
            Err(error) => {
                editor.state.record_error("rich block measurement", error);
                (false, Some(error.to_string()))
            }
        };
        if changed
            && let Some((block, within)) = scroll_anchor
            && let (Some(top), Some(height)) = (
                editor.state.block_viewport.block_top(block),
                editor.state.block_viewport.block_height(block),
            )
        {
            editor.state.scroll_y = px(top + within.min(height));
        }
        RichMeasurementPass { changed, failure }
    })
}

pub(crate) fn align_layouts_to_measured_prefix(
    layouts: &mut [crate::editor_state::LaidOutRichBlock],
    viewport: &crate::virtualization::BlockViewportIndex,
    bounds: Bounds<Pixels>,
    scroll_y: Pixels,
) {
    for layout in layouts {
        let Some(top) = viewport.block_top(layout.block_index) else {
            continue;
        };
        let final_y = bounds.origin.y + px(top) - scroll_y;
        let delta = final_y - layout.origin.y;
        layout.origin.y = final_y;
        for line in &mut layout.lines {
            line.origin.y += delta;
        }
    }
}

fn apply_pending_viewport_anchor(
    editor: &Entity<RichEditor>,
    layouts: &mut [crate::editor_state::LaidOutRichBlock],
    bounds: Bounds<Pixels>,
    cx: &mut App,
) -> Result<(), String> {
    let Some(pending) = editor.update(cx, |editor, _| editor.pending_viewport_anchor.take()) else {
        return Ok(());
    };
    let (caret, current_scroll, maximum_scroll) = {
        let editor = editor.read(cx);
        let caret = editor
            .caret_bounds_for_anchor(layouts, pending.source_anchor, cx)
            .ok_or_else(|| String::from("viewport anchor is not mounted after bounded reflow"))?;
        let maximum =
            (editor.state.block_viewport.total_height() - f32::from(bounds.size.height)).max(0.0);
        (caret, f32::from(editor.state.scroll_y), maximum)
    };
    let delta = match pending.policy {
        RichRevealPolicy::PreserveViewport => {
            let viewport_y = pending.viewport_y.ok_or_else(|| {
                String::from("preserve-viewport policy requires a viewport-relative anchor")
            })?;
            f32::from(caret.origin.y) - (f32::from(bounds.origin.y) + viewport_y)
        }
        RichRevealPolicy::EnsureVisible { margin } => {
            let effective_margin = margin.min(f32::from(bounds.size.height) / 2.0);
            crate::viewport_reveal::minimal_scroll_delta(
                f32::from(caret.origin.y),
                f32::from(caret.origin.y + caret.size.height),
                f32::from(bounds.origin.y),
                f32::from(bounds.origin.y + bounds.size.height),
                effective_margin,
            )
            .map_err(str::to_owned)?
        }
        RichRevealPolicy::AlignTop => {
            return Err(String::from(
                "align-top policy must use the explicit source-span navigation path",
            ));
        }
    };
    if !delta.is_finite() {
        return Err(String::from(
            "viewport anchor correction produced a non-finite delta",
        ));
    }
    let requested = (current_scroll + delta).clamp(0.0, maximum_scroll);
    let changed = requested != current_scroll;
    editor.update(cx, |editor, _| {
        editor.state.last_viewport_reveal_diagnostic = Some(RichViewportRevealDiagnostic {
            policy: pending.policy,
            source_anchor: pending.source_anchor,
            current_scroll,
            delta,
            requested_scroll: requested,
            maximum_scroll,
            changed,
        });
        if changed {
            editor.state.scroll_y = px(requested);
        }
    });
    if changed {
        let editor = editor.read(cx);
        align_layouts_to_measured_prefix(
            layouts,
            &editor.state.block_viewport,
            bounds,
            editor.state.scroll_y,
        );
    }
    Ok(())
}

pub(crate) fn mounted_layouts_do_not_overlap(
    layouts: &[crate::editor_state::LaidOutRichBlock],
) -> bool {
    let mut ordered: Vec<_> = layouts.iter().collect();
    ordered.sort_by_key(|layout| layout.block_index);
    ordered
        .windows(2)
        .all(|pair| pair[0].origin.y + pair[0].height <= pair[1].origin.y)
}

impl IntoElement for RichEditorElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for RichEditorElement {
    type RequestLayoutState = ();
    type PrepaintState = RichPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let palette = crate::theme::RichPalette::new(&self.editor.read(cx).state.theme);
        let active_block = {
            let editor = self.editor.read(cx);
            let document = editor.document.read(cx);
            document
                .composition()
                .and_then(|composition| {
                    editor
                        .projection
                        .as_ref()?
                        .block_for_source(composition.current_range().start())
                })
                .or_else(|| {
                    let pending = editor.pending_viewport_anchor?;
                    editor
                        .projection
                        .as_ref()?
                        .block_for_source(pending.source_anchor.offset)
                })
        };
        let scroll_y_before = self.editor.read(cx).state.scroll_y;
        self.editor.update(cx, |editor, _| {
            if let Some(pending) = editor.pending_scroll_restore {
                let _ = editor.apply_validated_scroll_position(pending);
            }
        });
        let mut layout_pass =
            shape_rich_layout_pass(&self.editor, bounds, active_block, window, cx);
        let mut first_measurement = RichMeasurementPass {
            changed: false,
            failure: None,
        };
        let mut second_measurement = None;
        if layout_pass.failure.is_none() {
            first_measurement = apply_rich_measurements(&self.editor, &layout_pass.layouts, cx);
            if first_measurement.failure.is_none() && first_measurement.changed {
                layout_pass =
                    shape_rich_layout_pass(&self.editor, bounds, active_block, window, cx);
                if layout_pass.failure.is_none() {
                    second_measurement = Some(apply_rich_measurements(
                        &self.editor,
                        &layout_pass.layouts,
                        cx,
                    ));
                }
            }
        }
        let mut layouts = layout_pass.layouts;
        {
            let editor = self.editor.read(cx);
            align_layouts_to_measured_prefix(
                &mut layouts,
                &editor.state.block_viewport,
                bounds,
                editor.state.scroll_y,
            );
        }
        let mut failure = layout_pass
            .failure
            .or(first_measurement.failure.clone())
            .or_else(|| {
                second_measurement
                    .as_ref()
                    .and_then(|measurement| measurement.failure.clone())
            });
        if failure.is_none()
            && let Err(error) =
                apply_pending_viewport_anchor(&self.editor, &mut layouts, bounds, cx)
        {
            failure = Some(error);
        }
        if failure.is_none() && !mounted_layouts_do_not_overlap(&layouts) {
            failure = Some(String::from(
                "bounded reflow produced overlapping mounted block bounds",
            ));
            layouts.clear();
        }
        if failure.is_some() {
            layouts.clear();
        }

        let mut structured = RichStructuredPaint::default();
        if failure.is_none() {
            for layout in &mut layouts {
                if let Err(error) = append_structured_presentation(
                    self.editor.read(cx),
                    layout,
                    bounds,
                    window,
                    &mut structured,
                ) {
                    failure = Some(error);
                    break;
                }
            }
        }
        let focused_syntax_hit_targets = if failure.is_none() {
            match focused_syntax_hit_targets_for_layouts(self.editor.read(cx), &layouts, bounds) {
                Ok(targets) => targets,
                Err(error) => {
                    failure = Some(error);
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        self.editor.update(cx, |editor, editor_cx| {
            editor.state.viewport_bounds = Some(bounds);
            editor.state.layouts = layouts.clone();
            editor.state.structured_hit_targets = structured.hit_targets.clone();
            editor.state.focused_syntax_hit_targets = focused_syntax_hit_targets;
            editor.state.presentation_horizontal_extent = structured.horizontal_extents.clone();
            let mut structured_scroll_changed = false;
            for (node_id, offset) in &structured.applied_horizontal_scroll {
                structured_scroll_changed |= editor.state.set_horizontal_scroll(*node_id, *offset);
            }
            if editor.state.hovered_table.is_some_and(|hovered| {
                !editor.state.structured_hit_targets.iter().any(|target| {
                    target.kind == crate::editor_state::StructuredHitTargetKind::Table
                        && target.source_span == hovered
                })
            }) {
                editor.state.hovered_table = None;
            }
            editor.state.caret_bounds = None;
            let mut failure_changed = false;
            if let Some(error) = failure.as_deref() {
                let message = format!("rich layout: {error}");
                failure_changed = editor.state.last_error.as_deref() != Some(message.as_str());
                if failure_changed {
                    editor.state.record_error("rich layout", error);
                }
            }
            if failure_changed || structured_scroll_changed {
                editor_cx.notify();
            }
            if editor.state.scroll_y != scroll_y_before {
                editor_cx.emit(RichEditorEvent::ScrollPositionChanged);
            }
        });

        let mut selections = Vec::new();
        let selection = {
            let editor = self.editor.read(cx);
            match editor.projection.as_ref() {
                Some(projection) => projection
                    .source_selection_to_visual_utf16(
                        editor.document.read(cx),
                        editor.state.selection,
                    )
                    .ok(),
                None => None,
            }
        };
        if let Some(selection) = selection
            && !selection.is_empty()
        {
            for layout in &layouts {
                let block_start = layout.visual_utf16_start.get();
                let block_end = layout.visual_utf16_end.get();
                let start = selection.start().get().max(block_start);
                let end = selection.end().get().min(block_end);
                if end > start {
                    for line in &layout.lines {
                        let line_start = line.visual_utf16_start.get();
                        let line_end = line.content_visual_utf16_end().get();
                        let local_start = start.max(line_start);
                        let local_end = end.min(line_end);
                        if local_end <= local_start {
                            continue;
                        }
                        if let Some(rect) = crate::selection_geometry::selection_bounds(
                            line,
                            local_start - line_start,
                            local_end - line_start,
                        ) {
                            let focused =
                                self.editor.read(cx).state.focus_handle.is_focused(window);
                            selections.push(fill(
                                rect,
                                if focused {
                                    palette.selection_active
                                } else {
                                    palette.selection_inactive
                                },
                            ));
                        }
                    }
                }
            }
        }
        let caret = if self.editor.read(cx).state.selection.is_collapsed()
            && self.editor.read(cx).state.focus_handle.is_focused(window)
            && self.editor.read(cx).caret_visible
        {
            let editor = self.editor.read(cx);
            editor
                .caret_bounds_for_anchor(&layouts, editor.state.selection.head, cx)
                .map(|rect| fill(rect, palette.caret))
        } else {
            None
        };
        RichPrepaintState {
            background: Some(fill(bounds, palette.background)),
            selections,
            caret,
            layouts,
            structured,
            content_mask: ContentMask { bounds },
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).input_focus_handle();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        if let Some(background) = prepaint.background.take() {
            window.paint_quad(background);
        }
        let inline_code_pill =
            crate::theme::RichPalette::new(&self.editor.read(cx).state.theme).inline_code_background;
        window.with_content_mask(Some(prepaint.content_mask), |window| {
            for background in prepaint.structured.backgrounds.drain(..) {
                window.paint_quad(background);
            }
            for layout in &prepaint.layouts {
                if prepaint
                    .structured
                    .suppressed_text_blocks
                    .contains(&layout.block_index)
                {
                    continue;
                }
                let hidden = prepaint
                    .structured
                    .hidden_visual_ranges
                    .get(&layout.block_index)
                    .map_or(&[][..], Vec::as_slice);
                for line in &layout.lines {
                    paint_inline_code_pills(line, hidden, inline_code_pill, window);
                }
            }
            for selection in prepaint.selections.drain(..) {
                window.paint_quad(selection);
            }
            for layout in &prepaint.layouts {
                if prepaint
                    .structured
                    .suppressed_text_blocks
                    .contains(&layout.block_index)
                {
                    continue;
                }
                for line in &layout.lines {
                    let hidden = prepaint
                        .structured
                        .hidden_visual_ranges
                        .get(&layout.block_index)
                        .map_or(&[][..], Vec::as_slice);
                    if let Err(error) = paint_projected_line(line, hidden, window, cx) {
                        eprintln!(
                            "rich editor paint failed for block {}: {error}",
                            layout.block_index
                        );
                    }
                }
            }
            for foreground in prepaint.structured.foregrounds.drain(..) {
                window.paint_quad(foreground);
            }
            for image in prepaint.structured.images.drain(..) {
                if image.image.frame_count() == 0 {
                    eprintln!("rich editor image paint skipped an empty decoded image");
                    continue;
                }
                if let Err(error) = window.paint_image(
                    image.clip_bounds,
                    image.image_bounds,
                    image.corner_radius.into(),
                    image.image,
                    0,
                    false,
                ) {
                    eprintln!("rich editor image paint failed: {error:#}");
                }
            }
            for overlay in prepaint.structured.overlays.drain(..) {
                window.paint_quad(overlay);
            }
            for text in prepaint.structured.texts.drain(..) {
                let result = window.with_content_mask(
                    Some(ContentMask {
                        bounds: text.clip_bounds,
                    }),
                    |window| {
                        text.shaped.paint(
                            text.origin,
                            text.line_height,
                            text.align,
                            text.align_width,
                            window,
                            cx,
                        )
                    },
                );
                if let Err(error) = result {
                    eprintln!("rich structured text paint failed: {error:#}");
                }
            }
            for selection in prepaint.structured.structured_selection_overlays.drain(..) {
                window.paint_quad(selection);
            }
            for overlay in prepaint.structured.top_overlays.drain(..) {
                window.paint_quad(overlay);
            }
            for text in prepaint.structured.top_texts.drain(..) {
                let result = window.with_content_mask(
                    Some(ContentMask {
                        bounds: text.clip_bounds,
                    }),
                    |window| {
                        text.shaped.paint(
                            text.origin,
                            text.line_height,
                            text.align,
                            text.align_width,
                            window,
                            cx,
                        )
                    },
                );
                if let Err(error) = result {
                    eprintln!("rich structured overlay text paint failed: {error:#}");
                }
            }
            if let Some(caret) = prepaint.caret.take() {
                self.editor.update(cx, |editor, _| {
                    editor.state.caret_bounds = Some(caret.bounds);
                });
                window.paint_quad(caret);
            }
        });
    }
}

/// Line-local UTF-8 ranges that survive the hidden-range exclusions, in the
/// exact order the text fragments are painted.
fn visible_line_ranges(
    line: &crate::editor_state::LaidOutRichLine,
    hidden: &[Range<usize>],
) -> Result<Vec<Range<usize>>, String> {
    let line_start = line.visual_utf8_start.get();
    let line_end = line_start
        .checked_add(line.boundaries.len_utf8())
        .ok_or_else(|| String::from("projected line visual range overflow"))?;
    let mut exclusions = hidden
        .iter()
        .filter_map(|range| {
            let start = range.start.max(line_start);
            let end = range.end.min(line_end);
            (start < end).then(|| (start - line_start)..(end - line_start))
        })
        .collect::<Vec<_>>();
    exclusions.sort_by_key(|range| (range.start, range.end));
    let mut visible = Vec::with_capacity(exclusions.len().saturating_add(1));
    let mut cursor = 0usize;
    for exclusion in exclusions {
        let start = exclusion.start.max(cursor).min(line.boundaries.len_utf8());
        if cursor < start {
            visible.push(cursor..start);
        }
        cursor = cursor.max(exclusion.end.min(line.boundaries.len_utf8()));
    }
    if cursor < line.boundaries.len_utf8() {
        visible.push(cursor..line.boundaries.len_utf8());
    }
    Ok(visible)
}

fn paint_projected_line(
    line: &crate::editor_state::LaidOutRichLine,
    hidden: &[Range<usize>],
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    for range in visible_line_ranges(line, hidden)? {
        paint_shaped_fragment(line, range, window, cx)?;
    }
    Ok(())
}

/// Horizontal padding a pill extends past its code glyphs on each side.
const INLINE_CODE_PILL_OUTSET_X: f32 = 2.0;
/// Vertical inset from the logical line box on both the top and bottom edge.
const INLINE_CODE_PILL_INSET_Y: f32 = 2.0;
/// Pill corner radius, matching the QuickLook preview inline-code chip.
const INLINE_CODE_PILL_RADIUS: f32 = 4.0;

/// Paints one rounded background pill behind every visible inline-code range
/// of the line. Runs before selection quads so an active selection stays
/// readable on top of the pill.
fn paint_inline_code_pills(
    line: &crate::editor_state::LaidOutRichLine,
    hidden: &[Range<usize>],
    color: gpui::Hsla,
    window: &mut Window,
) {
    if line.inline_code_ranges.is_empty() {
        return;
    }
    let visible = match visible_line_ranges(line, hidden) {
        Ok(visible) => visible,
        Err(error) => {
            eprintln!("rich editor inline-code pill skipped: {error}");
            return;
        }
    };
    let paint = |window: &mut Window| {
        for code in &line.inline_code_ranges {
            for fragment in &visible {
                let start = code.start.max(fragment.start);
                let end = code.end.min(fragment.end);
                if start >= end {
                    continue;
                }
                let text_x = line.origin.x + line.text_inset_x;
                let x_start = text_x + line.shaped.x_for_index(start);
                let x_end = text_x + line.shaped.x_for_index(end);
                let bounds = Bounds {
                    origin: point(
                        x_start - px(INLINE_CODE_PILL_OUTSET_X),
                        line.origin.y + px(INLINE_CODE_PILL_INSET_Y),
                    ),
                    size: size(
                        x_end - x_start + px(INLINE_CODE_PILL_OUTSET_X * 2.0),
                        line.height - px(INLINE_CODE_PILL_INSET_Y * 2.0),
                    ),
                };
                window.paint_quad(fill(bounds, color).corner_radii(px(INLINE_CODE_PILL_RADIUS)));
            }
        }
    };
    match line.text_clip_bounds {
        Some(bounds) => {
            window.with_content_mask(Some(ContentMask { bounds }), |window| paint(window));
        }
        None => paint(window),
    }
}

fn paint_shaped_fragment(
    line: &crate::editor_state::LaidOutRichLine,
    range: Range<usize>,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    if range.is_empty() {
        return Ok(());
    }
    let (_, suffix) = line.shaped.split_at(range.start);
    let (fragment, _) = suffix.split_at(range.end - range.start);
    let origin = point(
        line.origin.x + line.text_inset_x + line.shaped.x_for_index(range.start),
        line.origin.y,
    );
    let paint = |window: &mut Window, cx: &mut App| {
        fragment.paint(origin, line.height, TextAlign::Left, None, window, cx)
    };
    match line.text_clip_bounds {
        Some(bounds) => {
            window.with_content_mask(Some(ContentMask { bounds }), |window| paint(window, cx))
        }
        None => paint(window, cx),
    }
    .map_err(|error| format!("{error:#}"))
}

fn append_structured_presentation(
    editor: &RichEditor,
    layout: &mut crate::editor_state::LaidOutRichBlock,
    viewport: Bounds<Pixels>,
    window: &Window,
    paint: &mut RichStructuredPaint,
) -> Result<(), String> {
    if crate::virtualization::fallback_for_source_len(layout.source_span.len_bytes()).is_some() {
        return Ok(());
    }
    let Some(plan) = structured_presentation_plan(editor, layout, viewport, window)? else {
        return Ok(());
    };
    let projection = editor
        .projection
        .as_ref()
        .ok_or_else(|| String::from("structured presentation requires an accepted projection"))?;
    let block = projection
        .block(layout.block_index)
        .ok_or_else(|| String::from("structured presentation block disappeared"))?;
    record_replaced_visual_ranges(&plan, block, layout, paint)?;
    let horizontal_scroll = if matches!(block.kind, RichBlockKind::Table) {
        let maximum = (px(plan.horizontal_extent) - viewport.size.width).max(Pixels::ZERO);
        let requested = block.node_id.map_or(Pixels::ZERO, |node_id| {
            editor.state.horizontal_scroll_for(node_id)
        });
        let applied = requested.min(maximum);
        if let Some(node_id) = block.node_id {
            paint
                .horizontal_extents
                .insert(node_id, px(plan.horizontal_extent));
            paint.applied_horizontal_scroll.insert(node_id, applied);
        }
        applied
    } else {
        Pixels::ZERO
    };
    let mut resolved = crate::presentation_geometry::resolve_structured_presentation(
        &plan,
        layout,
        viewport,
        horizontal_scroll,
    )
    .map_err(|error| error.to_string())?;
    if clamp_code_horizontal_scroll(editor, &resolved, layout, paint)? {
        resolved = crate::presentation_geometry::resolve_structured_presentation(
            &plan,
            layout,
            viewport,
            horizontal_scroll,
        )
        .map_err(|error| error.to_string())?;
    }
    crate::presentation_geometry::apply_resolved_code_line_bounds(&resolved, layout)
        .map_err(|error| error.to_string())?;

    let resolved_bottom = resolved
        .primitives
        .iter()
        .map(resolved_primitive_bottom)
        .fold(f32::from(layout.origin.y), f32::max);
    let presentation_height = plan
        .presentation_height
        .max((resolved_bottom - f32::from(layout.origin.y)).max(0.0));
    layout.height = layout.height.max(px(presentation_height));
    append_resolved_structured_paint(editor, &resolved, window, paint)
}

fn clamp_code_horizontal_scroll(
    editor: &RichEditor,
    resolved: &crate::presentation_geometry::ResolvedStructuredPresentation,
    layout: &mut crate::editor_state::LaidOutRichBlock,
    paint: &mut RichStructuredPaint,
) -> Result<bool, String> {
    let mut changed = false;
    for primitive in &resolved.primitives {
        let crate::presentation_geometry::ResolvedPresentationPrimitive::CodeBlock(code) =
            primitive
        else {
            continue;
        };
        let (first, last) =
            crate::presentation_geometry::touched_line_range(layout, code.visual_range)
                .map_err(|error| error.to_string())?;
        let owner = layout.lines[first..=last]
            .iter()
            .find_map(|line| line.horizontal_scroll_owner)
            .ok_or_else(|| String::from("fenced-code geometry has no semantic scroll owner"))?;
        let widest = layout.lines[first..=last]
            .iter()
            .filter(|line| line.horizontal_scroll_owner == Some(owner))
            .map(|line| line.shaped.width())
            .fold(Pixels::ZERO, Pixels::max);
        let available = px((code.paint.bounds.width - code.layout.padding_x * 2.0).max(1.0));
        let requested = editor.state.horizontal_scroll_for(owner);
        let applied = requested.min((widest - available).max(Pixels::ZERO));
        if applied != requested {
            let correction = requested - applied;
            for line in &mut layout.lines {
                if line.horizontal_scroll_owner == Some(owner) {
                    line.origin.x += correction;
                }
            }
            changed = true;
        }
        paint.horizontal_extents.insert(owner, widest);
        paint.applied_horizontal_scroll.insert(owner, applied);
    }
    Ok(changed)
}

fn structured_presentation_plan(
    editor: &RichEditor,
    layout: &crate::editor_state::LaidOutRichBlock,
    viewport: Bounds<Pixels>,
    window: &Window,
) -> Result<Option<crate::presentation::RichStructuredPresentationPlan>, String> {
    if crate::virtualization::fallback_for_source_len(layout.source_span.len_bytes()).is_some() {
        return Ok(None);
    }
    let projection = editor
        .projection
        .as_ref()
        .ok_or_else(|| String::from("structured presentation requires an accepted projection"))?;
    let metrics = crate::presentation::RichPresentationMetrics::try_new(
        f32::from(viewport.size.width).max(1.0),
        f32::from(layout.height),
        layout
            .lines
            .first()
            .map_or(1.0, |line| f32::from(line.height).max(1.0)),
        editor.state.theme.typography.markdown.code_block_layout,
        editor.state.theme.typography.markdown.list_indent,
    )
    .map_err(|error| error.to_string())?;
    let palette = crate::theme::RichPalette::new(&editor.state.theme);
    crate::presentation::plan_structured_presentation(
        projection,
        layout.block_index,
        metrics,
        |text, role| {
            f32::from(
                shape_structured_text(
                    text,
                    role,
                    palette.resolve(presentation_role_token(role)),
                    &editor.state.theme,
                    window,
                )
                .0
                .width(),
            )
        },
        |request| editor.image_resources.presentation_state(request),
    )
    .map_err(|error| error.to_string())
}

fn append_resolved_structured_paint(
    editor: &RichEditor,
    resolved: &crate::presentation_geometry::ResolvedStructuredPresentation,
    window: &Window,
    paint: &mut RichStructuredPaint,
) -> Result<(), String> {
    let palette = crate::theme::RichPalette::new(&editor.state.theme);
    for primitive in &resolved.primitives {
        match primitive {
            crate::presentation_geometry::ResolvedPresentationPrimitive::QuoteBar(bar) => {
                if let Some(container) = bar.container_paint
                    && container.visible_bounds.is_some()
                {
                    paint.backgrounds.push(
                        fill(
                            resolved_bounds(container.bounds),
                            palette.resolve(bar.container_background),
                        )
                        .corner_radii(px(bar.container_corner_radius)),
                    );
                }
                if bar.paint.visible_bounds.is_some() {
                    paint.foregrounds.push(
                        fill(
                            resolved_bounds(bar.paint.bounds),
                            palette.resolve(bar.color),
                        )
                        .corner_radii(px(bar.corner_radius)),
                    );
                }
            }
            crate::presentation_geometry::ResolvedPresentationPrimitive::CodeBlock(code) => {
                if code.paint.visible_bounds.is_none() {
                    continue;
                }
                paint.backgrounds.push(
                    fill(
                        resolved_bounds(code.paint.bounds),
                        palette.resolve(code.background),
                    )
                    .corner_radii(px(code.corner_radius))
                    .border_widths(px(code.border_width))
                    .border_color(palette.resolve(code.border)),
                );
                if let Some(badge) = &code.language_badge
                    && badge.paint.visible_bounds.is_some()
                {
                    let badge_bounds = resolved_bounds(badge.paint.bounds);
                    paint.foregrounds.push(
                        fill(badge_bounds, palette.resolve(badge.background)).corner_radii(px(4.0)),
                    );
                    let (shaped, _) = shape_structured_text(
                        badge.label.as_str(),
                        crate::presentation::PresentationTextRole::CodeLanguageBadge,
                        palette.resolve(badge.text),
                        &editor.state.theme,
                        window,
                    );
                    paint.texts.push(RichStructuredTextPaint {
                        shaped,
                        origin: badge_bounds.origin,
                        line_height: badge_bounds.size.height,
                        align: TextAlign::Center,
                        align_width: Some(badge_bounds.size.width),
                        clip_bounds: badge_bounds,
                    });
                }
            }
            crate::presentation_geometry::ResolvedPresentationPrimitive::ThematicBreak(divider) => {
                paint.suppressed_text_blocks.insert(resolved.block_index);
                if divider.paint.visible_bounds.is_some() {
                    paint.foregrounds.push(fill(
                        resolved_bounds(divider.paint.bounds),
                        palette.resolve(divider.color),
                    ));
                }
            }
            crate::presentation_geometry::ResolvedPresentationPrimitive::Table(table) => {
                paint.suppressed_text_blocks.insert(resolved.block_index);
                if let Some(visible) = table.paint.visible_bounds {
                    let visible_bounds = resolved_bounds(visible);
                    paint
                        .hit_targets
                        .push(crate::editor_state::StructuredHitTarget {
                            block_index: resolved.block_index,
                            source_span: table.source_span,
                            kind: crate::editor_state::StructuredHitTargetKind::Table,
                            bounds: visible_bounds,
                        });
                    append_structured_selection_overlay(
                        editor,
                        table.source_span,
                        visible_bounds,
                        window,
                        paint,
                    );
                }
                for cell in &table.cells {
                    if cell.paint.visible_bounds.is_none() {
                        continue;
                    }
                    if let Some(background) = cell.background {
                        paint.backgrounds.push(fill(
                            resolved_bounds(cell.paint.bounds),
                            palette.resolve(background),
                        ));
                    }
                    let role = crate::presentation::PresentationTextRole::TableCell {
                        header: cell.header,
                    };
                    let (shaped, _) = shape_structured_text(
                        cell.text.as_str(),
                        role,
                        palette.resolve(cell.text_color),
                        &editor.state.theme,
                        window,
                    );
                    paint.texts.push(RichStructuredTextPaint {
                        shaped,
                        origin: point(px(cell.text_origin_x), px(cell.text_origin_y)),
                        line_height: px(cell.paint.bounds.height),
                        align: table_text_align(cell.alignment),
                        align_width: Some(px(cell.text_align_width)),
                        clip_bounds: resolved_bounds(cell.paint.bounds),
                    });
                }
                for grid in &table.grid_lines {
                    if grid.paint.visible_bounds.is_some() {
                        paint.foregrounds.push(fill(
                            resolved_bounds(grid.paint.bounds),
                            palette.resolve(grid.color),
                        ));
                    }
                }
                if editor.state.hovered_table == Some(table.source_span) {
                    append_table_hover_hint(editor, table, window, paint);
                }
            }
            crate::presentation_geometry::ResolvedPresentationPrimitive::RawCard(card) => {
                paint.suppressed_text_blocks.insert(resolved.block_index);
                if card.paint.visible_bounds.is_some() {
                    let card_bounds = resolved_bounds(card.paint.bounds);
                    paint.backgrounds.push(
                        fill(card_bounds, palette.resolve(card.background))
                            .corner_radii(px(6.0))
                            .border_widths(px(1.0))
                            .border_color(palette.resolve(card.border)),
                    );
                    let role = crate::presentation::PresentationTextRole::RawBlock;
                    let (header, line_height) = shape_structured_text(
                        &raw_card_header(&card.descriptor),
                        role,
                        palette.resolve(card.text),
                        &editor.state.theme,
                        window,
                    );
                    paint.texts.push(RichStructuredTextPaint {
                        shaped: header,
                        origin: point(card_bounds.origin.x + px(8.0), card_bounds.origin.y),
                        line_height,
                        align: TextAlign::Left,
                        align_width: Some((card_bounds.size.width - px(16.0)).max(px(1.0))),
                        clip_bounds: card_bounds,
                    });
                    if let Some(excerpt) = raw_card_excerpt(&card.descriptor) {
                        let (excerpt, _) = shape_structured_text(
                            excerpt,
                            role,
                            palette.raw_text,
                            &editor.state.theme,
                            window,
                        );
                        paint.texts.push(RichStructuredTextPaint {
                            shaped: excerpt,
                            origin: point(
                                card_bounds.origin.x + px(8.0),
                                card_bounds.origin.y + line_height,
                            ),
                            line_height,
                            align: TextAlign::Left,
                            align_width: Some((card_bounds.size.width - px(16.0)).max(px(1.0))),
                            clip_bounds: card_bounds,
                        });
                    }
                }
            }
            crate::presentation_geometry::ResolvedPresentationPrimitive::Image(image) => {
                let Some(visible) = image.paint.visible_bounds else {
                    continue;
                };
                let image_bounds = resolved_bounds(image.paint.bounds);
                paint
                    .foregrounds
                    .push(fill(image_bounds, palette.resolve(image.color)).corner_radii(px(6.0)));
                paint
                    .hit_targets
                    .push(crate::editor_state::StructuredHitTarget {
                        block_index: resolved.block_index,
                        source_span: image.request.source_span,
                        kind: crate::editor_state::StructuredHitTargetKind::Image,
                        bounds: resolved_bounds(visible),
                    });
                match &image.state {
                    crate::presentation::ImagePresentationState::Loaded(metadata) => {
                        let handle = editor
                            .image_resources
                            .loaded_handle(&image.request, metadata.generation)
                            .map_err(|error| error.to_string())?;
                        paint.images.push(RichStructuredImagePaint {
                            clip_bounds: image_bounds,
                            image_bounds: fitted_image_bounds(
                                image_bounds,
                                metadata.pixel_width,
                                metadata.pixel_height,
                            ),
                            image: handle,
                            corner_radius: px(6.0),
                        });
                        append_image_alt_caption(editor, image, image_bounds, window, paint);
                    }
                    state => {
                        let label = image_state_label(&image.request, state);
                        let role = crate::presentation::PresentationTextRole::ImagePlaceholder;
                        let (shaped, _) = shape_structured_text(
                            &label,
                            role,
                            palette.muted,
                            &editor.state.theme,
                            window,
                        );
                        paint.texts.push(RichStructuredTextPaint {
                            shaped,
                            origin: image_bounds.origin,
                            line_height: image_bounds.size.height,
                            align: TextAlign::Center,
                            align_width: Some(image_bounds.size.width),
                            clip_bounds: image_bounds,
                        });
                    }
                }
                append_structured_selection_overlay(
                    editor,
                    image.request.source_span,
                    image_bounds,
                    window,
                    paint,
                );
            }
            crate::presentation_geometry::ResolvedPresentationPrimitive::TaskControl(control) => {
                let Some(visible) = control.paint.visible_bounds else {
                    continue;
                };
                let control_bounds = resolved_bounds(control.paint.bounds);
                let color = palette.resolve(control.color);
                let checked = matches!(control.state, umark_render_model::TaskState::Checked);
                paint.foregrounds.push(
                    fill(
                        control_bounds,
                        if checked { color } else { palette.background },
                    )
                    .corner_radii(px(3.0))
                    .border_widths(px(1.0))
                    .border_color(color),
                );
                if checked {
                    let role = crate::presentation::PresentationTextRole::ImagePlaceholder;
                    let (shaped, _) = shape_structured_text(
                        "✓",
                        role,
                        palette.background,
                        &editor.state.theme,
                        window,
                    );
                    paint.texts.push(RichStructuredTextPaint {
                        shaped,
                        origin: control_bounds.origin,
                        line_height: control_bounds.size.height,
                        align: TextAlign::Center,
                        align_width: Some(control_bounds.size.width),
                        clip_bounds: control_bounds,
                    });
                }
                paint
                    .hit_targets
                    .push(crate::editor_state::StructuredHitTarget {
                        block_index: resolved.block_index,
                        source_span: control.source_span,
                        kind: crate::editor_state::StructuredHitTargetKind::TaskCheckbox,
                        bounds: resolved_bounds(visible),
                    });
            }
            crate::presentation_geometry::ResolvedPresentationPrimitive::ListBullet(bullet) => {
                if bullet.paint.visible_bounds.is_some() {
                    let bounds = resolved_bounds(bullet.paint.bounds);
                    paint.foregrounds.push(
                        fill(bounds, palette.resolve(bullet.color))
                            .corner_radii(bounds.size.height / 2.0),
                    );
                }
            }
        }
    }
    Ok(())
}

fn append_table_hover_hint(
    editor: &RichEditor,
    table: &crate::presentation_geometry::ResolvedTable,
    window: &Window,
    paint: &mut RichStructuredPaint,
) {
    let Some(visible) = table.paint.visible_bounds else {
        return;
    };
    let visible = resolved_bounds(visible);
    let palette = crate::theme::RichPalette::new(&editor.state.theme);
    let role = crate::presentation::PresentationTextRole::TableCell { header: true };
    let (shaped, line_height) = shape_structured_text(
        "Edit table in Split",
        role,
        palette.accent,
        &editor.state.theme,
        window,
    );
    let width = (shaped.width() + px(16.0)).min((visible.size.width - px(8.0)).max(px(1.0)));
    let height = (line_height + px(4.0)).min(visible.size.height.max(px(1.0)));
    let bounds = Bounds::new(
        point(
            (visible.origin.x + visible.size.width - width - px(4.0)).max(visible.origin.x),
            visible.origin.y + px(4.0),
        ),
        size(width, height),
    );
    paint.top_overlays.push(
        fill(bounds, palette.table_header_background)
            .corner_radii(px(4.0))
            .border_widths(px(1.0))
            .border_color(palette.table_border),
    );
    paint.top_texts.push(RichStructuredTextPaint {
        shaped,
        origin: bounds.origin,
        line_height: bounds.size.height,
        align: TextAlign::Center,
        align_width: Some(bounds.size.width),
        clip_bounds: bounds,
    });
}

fn presentation_role_token(
    role: crate::presentation::PresentationTextRole,
) -> crate::presentation::RichPaletteToken {
    match role {
        crate::presentation::PresentationTextRole::CodeLanguageBadge => {
            crate::presentation::RichPaletteToken::CodeText
        }
        crate::presentation::PresentationTextRole::TableCell { .. } => {
            crate::presentation::RichPaletteToken::TableText
        }
        crate::presentation::PresentationTextRole::RawBlock => {
            crate::presentation::RichPaletteToken::Muted
        }
        crate::presentation::PresentationTextRole::ImagePlaceholder => {
            crate::presentation::RichPaletteToken::Muted
        }
    }
}

fn shape_structured_text(
    text: &str,
    role: crate::presentation::PresentationTextRole,
    color: gpui::Hsla,
    theme: &UmarkTheme,
    window: &Window,
) -> (gpui::ShapedLine, Pixels) {
    let single_line = text.replace(['\r', '\n'], " ");
    let metrics = match role {
        crate::presentation::PresentationTextRole::CodeLanguageBadge
        | crate::presentation::PresentationTextRole::RawBlock => {
            &theme.typography.markdown.code_block
        }
        crate::presentation::PresentationTextRole::TableCell { .. } => {
            &theme.typography.markdown.table
        }
        crate::presentation::PresentationTextRole::ImagePlaceholder => {
            &theme.typography.markdown.paragraph
        }
    };
    let mut font = window.text_style().font().clone();
    font.family = crate::theme::font_family(&metrics.font);
    font.weight = match role {
        crate::presentation::PresentationTextRole::TableCell { header: true } => {
            gpui::FontWeight::SEMIBOLD
        }
        _ => crate::theme::font_weight(metrics.weight),
    };
    let font_size = rich_font_size(metrics);
    let line_height = px(metrics.line_height.max(metrics.size_points));
    let runs = [TextRun {
        len: single_line.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    (
        window
            .text_system()
            .shape_line(single_line.into(), font_size, &runs, None),
        line_height,
    )
}

fn table_text_align(alignment: umark_render_model::TableAlignment) -> TextAlign {
    match alignment {
        umark_render_model::TableAlignment::None | umark_render_model::TableAlignment::Left => {
            TextAlign::Left
        }
        umark_render_model::TableAlignment::Center => TextAlign::Center,
        umark_render_model::TableAlignment::Right => TextAlign::Right,
    }
}

fn raw_card_header(descriptor: &crate::semantic_projection::RawSemanticDescriptor) -> String {
    format!("{} — Edit in Split", descriptor.label.as_str())
}

fn raw_card_excerpt(
    descriptor: &crate::semantic_projection::RawSemanticDescriptor,
) -> Option<&str> {
    if descriptor.kind == umark_render_model::RawBlockKind::FrontMatter
        || descriptor.display_hint == umark_render_model::RawDisplayHint::HiddenMetadata
        || descriptor.excerpt.as_str().is_empty()
    {
        None
    } else {
        Some(descriptor.excerpt.as_str())
    }
}

fn image_state_label(
    request: &crate::presentation::ImagePresentationRequest,
    state: &crate::presentation::ImagePresentationState,
) -> String {
    let alt = request.descriptor.alt.as_str();
    let raw = match state {
        crate::presentation::ImagePresentationState::NotRequested if alt.is_empty() => {
            String::from("Image unavailable")
        }
        crate::presentation::ImagePresentationState::NotRequested => {
            format!("Image unavailable — {alt}")
        }
        crate::presentation::ImagePresentationState::Loading { .. } if alt.is_empty() => {
            String::from("Loading image…")
        }
        crate::presentation::ImagePresentationState::Loading { .. } => {
            format!("Loading image… {alt}")
        }
        crate::presentation::ImagePresentationState::Loaded(_) => alt.to_owned(),
        crate::presentation::ImagePresentationState::Failed { message, .. } if alt.is_empty() => {
            format!("Image failed — {}", message.as_str())
        }
        crate::presentation::ImagePresentationState::Failed { message, .. } => {
            format!("Image failed — {alt}: {}", message.as_str())
        }
    };
    crate::semantic_projection::BoundedText::new(
        &raw,
        crate::semantic_projection::MAX_SEMANTIC_LABEL_BYTES,
    )
    .as_str()
    .to_owned()
}

fn append_image_alt_caption(
    editor: &RichEditor,
    image: &crate::presentation_geometry::ResolvedImage,
    bounds: Bounds<Pixels>,
    window: &Window,
    paint: &mut RichStructuredPaint,
) {
    let alt = image.request.descriptor.alt.as_str();
    if alt.is_empty() {
        return;
    }
    let palette = crate::theme::RichPalette::new(&editor.state.theme);
    let role = crate::presentation::PresentationTextRole::ImagePlaceholder;
    let bounded = crate::semantic_projection::BoundedText::new(
        alt,
        crate::semantic_projection::MAX_SEMANTIC_LABEL_BYTES,
    );
    let (shaped, line_height) = shape_structured_text(
        bounded.as_str(),
        role,
        palette.body,
        &editor.state.theme,
        window,
    );
    let caption_height = (line_height + px(4.0)).min(bounds.size.height);
    let caption_bounds = Bounds::new(
        point(
            bounds.origin.x,
            bounds.origin.y + bounds.size.height - caption_height,
        ),
        size(bounds.size.width, caption_height),
    );
    paint
        .overlays
        .push(fill(caption_bounds, palette.background));
    paint.texts.push(RichStructuredTextPaint {
        shaped,
        origin: caption_bounds.origin,
        line_height: caption_bounds.size.height,
        align: TextAlign::Center,
        align_width: Some(caption_bounds.size.width),
        clip_bounds: caption_bounds,
    });
}

pub(crate) fn structured_selection_bounds(
    selection: Selection,
    structured_span: SourceSpan,
    bounds: Bounds<Pixels>,
) -> Option<Bounds<Pixels>> {
    (!selection.is_collapsed() && selection.ordered_span() == structured_span).then_some(bounds)
}

pub(crate) fn structured_hit_target_for_point(
    targets: &[crate::editor_state::StructuredHitTarget],
    kind: crate::editor_state::StructuredHitTargetKind,
    point: gpui::Point<Pixels>,
) -> Option<&crate::editor_state::StructuredHitTarget> {
    targets
        .iter()
        .rev()
        .find(|target| target.kind == kind && target.bounds.contains(&point))
}

pub(crate) fn focused_syntax_hit_target_for_point(
    targets: &[crate::focused_syntax::FocusedSyntaxHitTarget],
    point: gpui::Point<Pixels>,
) -> Option<&crate::focused_syntax::FocusedSyntaxHitTarget> {
    targets
        .iter()
        .filter(|target| target.bounds.contains(&point))
        .max_by_key(|target| {
            (
                target.depth,
                core::cmp::Reverse(target.source_span.len_bytes()),
            )
        })
}

fn thematic_break_navigation_destination(
    projection: &RichProjection,
    block_index: usize,
) -> Option<TextAnchor> {
    crate::focused_syntax::thematic_break_marker_span(projection, block_index)
        .map(|span| TextAnchor::after(span.start()))
}

/// Snaps a vertical-navigation landing offset off an atomic segment interior.
///
/// The preferred-x landing position can fall strictly inside an atomic
/// semantic spelling (a rendered list marker, checkbox, or image). Those
/// interiors are intentionally unmapped, so without snapping the whole
/// vertical move fails and the caret refuses to leave its line. Pointer
/// hit-testing already resolves such positions to the nearer edge; keyboard
/// landings follow the same rule.
fn snap_vertical_target_off_atomics(
    projection: &RichProjection,
    block_index: usize,
    visual: crate::visual_text_index::VisualUtf16Offset,
) -> crate::visual_text_index::VisualUtf16Offset {
    let Some(block) = projection.block(block_index) else {
        return visual;
    };
    let Some(prefix) = projection.visual_index().block(block_index) else {
        return visual;
    };
    let base = prefix.utf16_start().get();
    let Some(local) = visual.get().checked_sub(base) else {
        return visual;
    };
    for segment in block.visual_map.segments() {
        if !matches!(
            segment.kind(),
            crate::projection_map::VisualSegmentKind::AtomicSemantic
        ) {
            continue;
        }
        let range = segment.visual_utf16_range();
        let (start, end) = (range.start().get(), range.end().get());
        if local > start && local < end {
            let snapped = if local - start <= end - local {
                start
            } else {
                end
            };
            return crate::visual_text_index::VisualUtf16Offset::new(base + snapped);
        }
    }
    visual
}

/// Chooses the anchor bias that keeps a navigation destination owned by the
/// block it visually landed in.
///
/// Direction-derived bias reads a caret on a block's exclusive end as
/// resting on the inter-block gap, so ownership-gated syntax units (list
/// items, quote paragraphs, thematic breaks) refused to reveal there even
/// though the pointer path activates the same position through geometry
/// hit-targets. The direction default stays authoritative unless only the
/// flipped bias makes the owner block accept the head, which keeps interior
/// motion, gap-resting carets, and unsupported structures unchanged.
fn navigation_head_in_projection(
    projection: &RichProjection,
    destination: Utf8Offset,
    forward: bool,
    owner_block_index: usize,
) -> TextAnchor {
    let default_bias = if forward {
        AnchorBias::After
    } else {
        AnchorBias::Before
    };
    let flipped_bias = if forward {
        AnchorBias::Before
    } else {
        AnchorBias::After
    };
    let owned = |bias: AnchorBias| {
        crate::focused_syntax::focused_syntax_unit_in_block_at_head(
            projection,
            owner_block_index,
            TextAnchor::new(destination, bias),
        )
        .is_ok()
    };
    if !owned(default_bias) && owned(flipped_bias) {
        TextAnchor::new(destination, flipped_bias)
    } else {
        TextAnchor::new(destination, default_bias)
    }
}

fn thematic_break_horizontal_destination(
    document: &DocumentBuffer,
    block: &crate::projection::RichBlockProjection,
    from: Utf8Offset,
    forward: bool,
) -> Result<Option<Utf8Offset>, RichEditorError> {
    let segments: Box<dyn Iterator<Item = &crate::projection_map::VisualSegment>> = if forward {
        Box::new(block.visual_map.segments().iter())
    } else {
        Box::new(block.visual_map.segments().iter().rev())
    };
    for segment in segments {
        let crate::projection_map::VisualSource::Span(span) = segment.source() else {
            continue;
        };
        if forward && span.end() <= from {
            continue;
        }
        if !forward && span.start() >= from {
            continue;
        }
        match segment.kind() {
            crate::projection_map::VisualSegmentKind::EditableIdentity => {
                if !span.contains_inclusive_end(from) {
                    return Ok(Some(if forward { span.start() } else { span.end() }));
                }
                let fragment = document.slice_to_string(span)?;
                let destination = if forward {
                    crate::cursor::next_grapheme(&fragment, span, from)?
                } else {
                    crate::cursor::previous_grapheme(&fragment, span, from)?
                };
                if let Some(destination) = destination {
                    return Ok(Some(destination));
                }
            }
            crate::projection_map::VisualSegmentKind::AtomicSemantic => {
                // Entering the unfocused marker lands on the near edge so the
                // reveal can bind the caret to the unit; leaving an interior
                // position still snaps to the far edge in one step.
                return Ok(Some(if forward {
                    if from < span.start() {
                        span.start()
                    } else {
                        span.end()
                    }
                } else if from > span.end() {
                    span.end()
                } else {
                    span.start()
                }));
            }
            crate::projection_map::VisualSegmentKind::HiddenMarker
            | crate::projection_map::VisualSegmentKind::SyntheticReadOnly
            | crate::projection_map::VisualSegmentKind::BlockSeparator => {}
        }
    }
    if (forward && block.source_span.end() > from) || (!forward && block.source_span.start() < from)
    {
        return Ok(Some(if forward {
            block.source_span.end()
        } else {
            block.source_span.start()
        }));
    }
    Ok(None)
}

fn focused_syntax_hit_targets_for_layouts(
    editor: &RichEditor,
    layouts: &[crate::editor_state::LaidOutRichBlock],
    viewport: Bounds<Pixels>,
) -> Result<Vec<crate::focused_syntax::FocusedSyntaxHitTarget>, String> {
    let projection = editor
        .projection
        .as_ref()
        .ok_or_else(|| String::from("focused hit targets require an accepted projection"))?;
    let viewport_right = viewport.origin.x + viewport.size.width;
    let mut targets = Vec::new();
    for layout in layouts {
        let block = projection
            .block(layout.block_index)
            .ok_or_else(|| String::from("focused hit target references a missing block"))?;
        let whole_block_kind = match block.kind {
            RichBlockKind::Paragraph | RichBlockKind::SyntheticEmpty => {
                Some(crate::focused_syntax::FocusedSyntaxUnitKind::Paragraph)
            }
            RichBlockKind::Heading(_) => {
                Some(crate::focused_syntax::FocusedSyntaxUnitKind::Heading)
            }
            RichBlockKind::ThematicBreak => {
                Some(crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak)
            }
            _ => None,
        };
        if let Some(unit_kind) = whole_block_kind {
            let range_start = layout.visual_utf8_start.get();
            let range_end = range_start
                .checked_add(
                    block
                        .visual_map
                        .len_utf8()
                        .get()
                        .saturating_sub(usize::from(block.visual_map.has_block_separator())),
                )
                .ok_or_else(|| String::from("focused block hit-target range overflow"))?;
            append_focused_syntax_hit_targets_for_range(
                &mut targets,
                layout,
                viewport,
                viewport_right,
                range_start,
                range_end,
                crate::focused_syntax::FocusedSyntaxUnit {
                    owner_block_index: layout.block_index,
                    source_span: block.source_span,
                    unit_kind,
                },
                0,
            )?;
        }
        let Some(regions) = projection.semantic_regions(layout.block_index) else {
            continue;
        };
        for region in regions {
            let unit_kind = match region.kind {
                crate::semantic_projection::RichSemanticRegionKind::ListItem { .. } => {
                    crate::focused_syntax::FocusedSyntaxUnitKind::ListItem
                }
                crate::semantic_projection::RichSemanticRegionKind::QuoteParagraph => {
                    crate::focused_syntax::FocusedSyntaxUnitKind::QuoteParagraph
                }
                crate::semantic_projection::RichSemanticRegionKind::FencedCode(_) => {
                    crate::focused_syntax::FocusedSyntaxUnitKind::FencedCode
                }
                _ => continue,
            };
            let range_start = layout
                .visual_utf8_start
                .get()
                .checked_add(region.visual_range.start().get())
                .ok_or_else(|| String::from("focused hit-target range start overflow"))?;
            let range_end = layout
                .visual_utf8_start
                .get()
                .checked_add(region.visual_range.end().get())
                .ok_or_else(|| String::from("focused hit-target range end overflow"))?;
            append_focused_syntax_hit_targets_for_range(
                &mut targets,
                layout,
                viewport,
                viewport_right,
                range_start,
                range_end,
                crate::focused_syntax::FocusedSyntaxUnit {
                    owner_block_index: layout.block_index,
                    source_span: region.source_span,
                    unit_kind,
                },
                region.depth,
            )?;
        }
    }
    Ok(targets)
}

#[allow(clippy::too_many_arguments)]
fn append_focused_syntax_hit_targets_for_range(
    targets: &mut Vec<crate::focused_syntax::FocusedSyntaxHitTarget>,
    layout: &crate::editor_state::LaidOutRichBlock,
    viewport: Bounds<Pixels>,
    viewport_right: Pixels,
    range_start: usize,
    range_end: usize,
    unit: crate::focused_syntax::FocusedSyntaxUnit,
    depth: u32,
) -> Result<(), String> {
    for line in &layout.lines {
        let line_start = line.visual_utf8_start.get();
        let line_end = line_start
            .checked_add(line.boundaries.len_utf8())
            .ok_or_else(|| String::from("focused hit-target line end overflow"))?;
        let touches = if range_start == range_end {
            line_start <= range_start && range_start <= line_end
        } else {
            range_start < line_end && range_end > line_start
        };
        if !touches {
            continue;
        }
        let left = line.interaction_bounds.map_or_else(
            || (line.origin.x + line.text_inset_x).max(viewport.origin.x),
            |bounds| bounds.origin.x.max(viewport.origin.x),
        );
        let right = if unit.unit_kind == crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak
        {
            viewport_right
        } else {
            line.interaction_bounds.map_or(viewport_right, |bounds| {
                (bounds.origin.x + bounds.size.width).min(viewport_right)
            })
        };
        if left >= right {
            continue;
        }
        targets.push(crate::focused_syntax::FocusedSyntaxHitTarget {
            owner_block_index: unit.owner_block_index,
            source_span: unit.source_span,
            unit_kind: unit.unit_kind,
            depth,
            bounds: Bounds::new(point(left, line.origin.y), size(right - left, line.height)),
        });
    }
    Ok(())
}

fn append_structured_selection_overlay(
    editor: &RichEditor,
    source_span: SourceSpan,
    bounds: Bounds<Pixels>,
    window: &Window,
    paint: &mut RichStructuredPaint,
) {
    let Some(bounds) = structured_selection_bounds(editor.state.selection, source_span, bounds)
    else {
        return;
    };
    let palette = crate::theme::RichPalette::new(&editor.state.theme);
    let selection_color = if editor.state.focus_handle.is_focused(window) {
        palette.selection_active
    } else {
        palette.selection_inactive
    };
    paint.structured_selection_overlays.push(
        fill(bounds, selection_color.opacity(0.22))
            .corner_radii(px(6.0))
            .border_widths(px(2.0))
            .border_color(selection_color),
    );
}

fn resolved_bounds(rect: crate::presentation_geometry::ResolvedPresentationRect) -> Bounds<Pixels> {
    Bounds::new(
        point(px(rect.x), px(rect.y)),
        size(px(rect.width), px(rect.height)),
    )
}

fn record_replaced_visual_ranges(
    plan: &crate::presentation::RichStructuredPresentationPlan,
    block: &crate::projection::RichBlockProjection,
    layout: &crate::editor_state::LaidOutRichBlock,
    paint: &mut RichStructuredPaint,
) -> Result<(), String> {
    let ranges = paint
        .hidden_visual_ranges
        .entry(layout.block_index)
        .or_default();
    for local in replaced_visual_ranges_for_plan(plan, block) {
        push_hidden_visual_range(ranges, layout.visual_utf8_start.get(), local)?;
    }
    ranges.sort_by_key(|range| (range.start, range.end));
    Ok(())
}

pub(crate) fn replaced_visual_ranges_for_plan(
    plan: &crate::presentation::RichStructuredPresentationPlan,
    block: &crate::projection::RichBlockProjection,
) -> Vec<crate::visual_text_index::VisualRange<crate::visual_text_index::VisualUtf8Offset>> {
    let mut ranges = Vec::new();
    for primitive in &plan.primitives {
        match primitive {
            crate::presentation::RichPresentationPrimitive::QuoteBar(value) => {
                ranges.extend(block.visual_map.segments().iter().filter_map(|segment| {
                    (segment.kind() == crate::projection_map::VisualSegmentKind::AtomicSemantic
                        && segment.visual_utf8_range().start() >= value.visual_range.start()
                        && segment.visual_utf8_range().end() <= value.visual_range.end()
                        && matches!(
                            segment.source(),
                            crate::projection_map::VisualSource::Span(span)
                                if value.source_span.contains(span.start())
                                    && value.source_span.contains_inclusive_end(span.end())
                        ))
                    .then_some(segment.visual_utf8_range())
                }));
            }
            crate::presentation::RichPresentationPrimitive::Image(value) => {
                ranges.push(value.visual_range);
            }
            crate::presentation::RichPresentationPrimitive::TaskControl(value) => {
                ranges.push(value.visual_range);
            }
            crate::presentation::RichPresentationPrimitive::ListBullet(value) => {
                ranges.push(value.visual_range);
            }
            crate::presentation::RichPresentationPrimitive::CodeBlock(_)
            | crate::presentation::RichPresentationPrimitive::ThematicBreak(_)
            | crate::presentation::RichPresentationPrimitive::Table(_)
            | crate::presentation::RichPresentationPrimitive::RawCard(_) => {}
        }
    }
    ranges.sort_by_key(|range| (range.start(), range.end()));
    ranges.dedup();
    ranges
}

fn push_hidden_visual_range(
    ranges: &mut Vec<Range<usize>>,
    block_start: usize,
    local: crate::visual_text_index::VisualRange<crate::visual_text_index::VisualUtf8Offset>,
) -> Result<(), String> {
    let start = block_start
        .checked_add(local.start().get())
        .ok_or_else(|| String::from("structured hidden-range start overflow"))?;
    let end = block_start
        .checked_add(local.end().get())
        .ok_or_else(|| String::from("structured hidden-range end overflow"))?;
    ranges.push(start..end);
    Ok(())
}

fn resolved_primitive_bottom(
    primitive: &crate::presentation_geometry::ResolvedPresentationPrimitive,
) -> f32 {
    let bounds = match primitive {
        crate::presentation_geometry::ResolvedPresentationPrimitive::QuoteBar(value) => value
            .container_paint
            .map_or(value.paint.bounds, |container| container.bounds),
        crate::presentation_geometry::ResolvedPresentationPrimitive::CodeBlock(value) => {
            let chrome_bottom = value.paint.bounds.y + value.paint.bounds.height;
            return value
                .language_badge
                .as_ref()
                .map_or(chrome_bottom, |badge| {
                    chrome_bottom.max(badge.paint.bounds.y + badge.paint.bounds.height)
                });
        }
        crate::presentation_geometry::ResolvedPresentationPrimitive::ThematicBreak(value) => {
            value.paint.bounds
        }
        crate::presentation_geometry::ResolvedPresentationPrimitive::Table(value) => {
            value.paint.bounds
        }
        crate::presentation_geometry::ResolvedPresentationPrimitive::RawCard(value) => {
            value.paint.bounds
        }
        crate::presentation_geometry::ResolvedPresentationPrimitive::Image(value) => {
            value.paint.bounds
        }
        crate::presentation_geometry::ResolvedPresentationPrimitive::TaskControl(value) => {
            value.paint.bounds
        }
        crate::presentation_geometry::ResolvedPresentationPrimitive::ListBullet(value) => {
            value.paint.bounds
        }
    };
    bounds.y + bounds.height
}

fn fitted_image_bounds(
    bounds: Bounds<Pixels>,
    pixel_width: u32,
    pixel_height: u32,
) -> Bounds<Pixels> {
    let intrinsic_width = pixel_width as f32;
    let intrinsic_height = pixel_height as f32;
    let scale = (f32::from(bounds.size.width) / intrinsic_width)
        .min(f32::from(bounds.size.height) / intrinsic_height);
    let fitted_width = px(intrinsic_width * scale);
    let fitted_height = px(intrinsic_height * scale);
    Bounds::new(
        point(
            bounds.origin.x + (bounds.size.width - fitted_width) / 2.0,
            bounds.origin.y + (bounds.size.height - fitted_height) / 2.0,
        ),
        size(fitted_width, fitted_height),
    )
}

fn shape_block(
    editor: &RichEditor,
    block_index: usize,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) -> Result<crate::editor_state::LaidOutRichBlock, RichEditorError> {
    let projection = editor.require_projection()?;
    let block = projection
        .block(block_index)
        .ok_or(RichEditorError::ProjectionPending)?;
    let prefix = projection
        .visual_index()
        .block(block_index)
        .ok_or(ProjectionError::MissingBlockPrefix { block: block_index })?;
    let map = &block.visual_map;
    let semantic_regions = projection.semantic_regions(block_index).unwrap_or(&[]);
    let text = if crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
        .is_some()
    {
        String::from("Large Markdown block — Edit in Split")
    } else {
        let range = crate::visual_text_index::VisualRange::try_new(
            crate::visual_text_index::VisualUtf8Offset::new(0),
            map.len_utf8(),
        )
        .map_err(ProjectionError::from)?;
        map.text_for_utf8_range(editor.document.read(cx), range)
            .map_err(ProjectionError::from)?
    };
    let metrics = metrics_for_block(&editor.state.theme, block.kind);
    let mut font = window.text_style().font().clone();
    font.family = crate::theme::font_family(&metrics.font);
    font.weight = crate::theme::font_weight(metrics.weight);
    let palette = crate::theme::RichPalette::new(&editor.state.theme);
    let color = match block.kind {
        RichBlockKind::Heading(_) => palette.heading,
        RichBlockKind::BlockQuote => palette.quote_text,
        RichBlockKind::FencedCode => palette.code_block_text,
        RichBlockKind::Table => palette.table_text,
        RichBlockKind::Raw(_) => palette.raw_text,
        RichBlockKind::Paragraph | RichBlockKind::List { .. } | RichBlockKind::SyntheticEmpty
            if block.permits_identity_editing() =>
        {
            palette.body
        }
        RichBlockKind::Paragraph
        | RichBlockKind::List { .. }
        | RichBlockKind::ThematicBreak
        | RichBlockKind::ReadOnlyStructured
        | RichBlockKind::RawFallback
        | RichBlockKind::SyntheticEmpty
        | RichBlockKind::PendingReparse => palette.muted,
    };
    let font_size = rich_font_size(metrics);
    let line_height = px(metrics.line_height.max(metrics.size_points));
    let top = editor
        .state
        .block_viewport
        .block_top(block_index)
        .map_or(0.0, core::convert::identity);
    let block_origin = point(
        bounds.origin.x,
        bounds.origin.y + px(top) - editor.state.scroll_y,
    );
    let quote_wrap_inset = if matches!(block.kind, RichBlockKind::BlockQuote) {
        px(crate::presentation::QUOTE_CONTENT_INSET_X
            + crate::presentation::QUOTE_CONTENT_TRAILING_INSET_X)
    } else {
        Pixels::ZERO
    };
    let wrap_width = (bounds.size.width
        - crate::selection_geometry::TEXT_INSET_X
        - crate::selection_geometry::TEXT_TRAILING_INSET_X
        - quote_wrap_inset)
        .max(px(1.0));
    let slices = crate::selection_geometry::logical_line_slices(&text);
    let mut lines = Vec::with_capacity(slices.len());
    for slice in slices {
        let line_text = &text[slice.content_start_utf8..slice.content_end_utf8];
        let code_owner = semantic_regions
            .iter()
            .filter(|region| {
                matches!(
                    region.kind,
                    crate::semantic_projection::RichSemanticRegionKind::FencedCode(_)
                ) && if slice.content_start_utf8 == slice.content_end_utf8 {
                    region.visual_range.start().get() <= slice.content_start_utf8
                        && slice.content_start_utf8 <= region.visual_range.end().get()
                } else {
                    region.visual_range.start().get() < slice.content_end_utf8
                        && region.visual_range.end().get() > slice.content_start_utf8
                }
            })
            .max_by_key(|region| region.depth)
            .map(|region| region.node_id);
        let soft_slices = if code_owner.is_some() || matches!(block.kind, RichBlockKind::Table) {
            vec![SoftWrappedSlice {
                start_utf8: 0,
                end_utf8: line_text.len(),
                next_indent: 0,
            }]
        } else {
            let fragments = [gpui::LineFragment::text(line_text)];
            let mut wrapper = window.text_system().line_wrapper(font.clone(), font_size);
            let wrap_boundaries = wrapper
                .wrap_line(&fragments, wrap_width)
                .map(|boundary| (boundary.ix, boundary.next_indent))
                .collect::<Vec<_>>();
            soft_wrap_slices_from_boundaries(line_text, &wrap_boundaries)
        };
        let soft_slice_count = soft_slices.len();
        for (soft_index, soft) in soft_slices.into_iter().enumerate() {
            let local_start = slice
                .content_start_utf8
                .checked_add(soft.start_utf8)
                .ok_or(ProjectionError::CoordinateOverflow)?;
            let local_end = slice
                .content_start_utf8
                .checked_add(soft.end_utf8)
                .ok_or(ProjectionError::CoordinateOverflow)?;
            let soft_text = &line_text[soft.start_utf8..soft.end_utf8];
            let runs = text_runs_for_line(
                &editor.state.theme,
                block,
                local_start,
                local_end,
                font.clone(),
                color,
            );
            let shaped = window.text_system().shape_line(
                soft_text.to_owned().into(),
                font_size,
                &runs,
                None,
            );
            let utf16_before = line_text[..soft.start_utf8].encode_utf16().count();
            let utf16_content = soft_text.encode_utf16().count();
            let visual_utf8_start = prefix
                .utf8_start()
                .get()
                .checked_add(local_start)
                .ok_or(ProjectionError::CoordinateOverflow)?;
            let local_utf16_start = slice
                .content_start_utf16
                .checked_add(utf16_before)
                .ok_or(ProjectionError::CoordinateOverflow)?;
            let visual_utf16_start = prefix
                .utf16_start()
                .get()
                .checked_add(local_utf16_start)
                .ok_or(ProjectionError::CoordinateOverflow)?;
            let local_next_utf16 = if soft_index.saturating_add(1) == soft_slice_count {
                slice.next_start_utf16
            } else {
                local_utf16_start
                    .checked_add(utf16_content)
                    .ok_or(ProjectionError::CoordinateOverflow)?
            };
            let next_visual_utf16_start = prefix
                .utf16_start()
                .get()
                .checked_add(local_next_utf16)
                .ok_or(ProjectionError::CoordinateOverflow)?;
            let indent = if soft.next_indent == 0 {
                Pixels::ZERO
            } else {
                let indent_text = " ".repeat(soft.next_indent as usize);
                let indent_runs = text_runs_for_line(
                    &editor.state.theme,
                    block,
                    local_start,
                    local_start,
                    font.clone(),
                    color,
                );
                let mut indent_runs = indent_runs;
                if let Some(run) = indent_runs.first_mut() {
                    run.len = indent_text.len();
                }
                let indent_shape = window.text_system().shape_line(
                    indent_text.clone().into(),
                    font_size,
                    &indent_runs,
                    None,
                );
                indent_shape.x_for_index(indent_text.len())
            };
            lines.push(crate::editor_state::LaidOutRichLine {
                visual_utf8_start: crate::visual_text_index::VisualUtf8Offset::new(
                    visual_utf8_start,
                ),
                visual_utf16_start: crate::visual_text_index::VisualUtf16Offset::new(
                    visual_utf16_start,
                ),
                next_visual_utf16_start: crate::visual_text_index::VisualUtf16Offset::new(
                    next_visual_utf16_start,
                ),
                boundaries: crate::selection_geometry::TextBoundaryIndex::new(soft_text),
                origin: point(
                    block_origin.x + indent
                        - code_owner.map_or(Pixels::ZERO, |node_id| {
                            editor.state.horizontal_scroll_for(node_id)
                        }),
                    block_origin.y + line_height * lines.len() as f32,
                ),
                text_inset_x: crate::selection_geometry::TEXT_INSET_X,
                text_clip_bounds: None,
                interaction_bounds: None,
                horizontal_scroll_owner: code_owner,
                shaped,
                height: line_height,
                inline_code_ranges: inline_code_ranges_for_line(block, local_start, local_end),
            });
        }
    }
    let height = line_height * lines.len().max(1) as f32;
    Ok(crate::editor_state::LaidOutRichBlock {
        block_index,
        source_span: block.source_span,
        visual_utf8_start: prefix.utf8_start(),
        visual_utf16_start: prefix.utf16_start(),
        visual_utf16_end: prefix.utf16_end(),
        origin: block_origin,
        height,
        lines,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SoftWrappedSlice {
    pub(crate) start_utf8: usize,
    pub(crate) end_utf8: usize,
    pub(crate) next_indent: u32,
}

/// Converts GPUI's scalar wrap candidates into exact extended-grapheme slices.
/// A combining mark or ZWJ sequence is therefore never split across mounted
/// soft lines even when the platform wrapper reports an interior candidate.
pub(crate) fn soft_wrap_slices_from_boundaries(
    text: &str,
    requested: &[(usize, u32)],
) -> Vec<SoftWrappedSlice> {
    if text.is_empty() {
        return vec![SoftWrappedSlice {
            start_utf8: 0,
            end_utf8: 0,
            next_indent: 0,
        }];
    }
    let mut grapheme_boundaries: Vec<_> = text
        .grapheme_indices(true)
        .map(|(offset, _)| offset)
        .collect();
    if grapheme_boundaries.last().copied() != Some(text.len()) {
        grapheme_boundaries.push(text.len());
    }
    let mut slices = Vec::with_capacity(requested.len().saturating_add(1));
    let mut start = 0usize;
    let mut indent = 0u32;
    for (candidate, next_indent) in requested {
        let bounded = (*candidate).min(text.len());
        let mut end = grapheme_boundaries
            .partition_point(|boundary| *boundary <= bounded)
            .checked_sub(1)
            .and_then(|index| grapheme_boundaries.get(index).copied())
            .map_or(start, core::convert::identity);
        if end <= start {
            end = grapheme_boundaries
                .iter()
                .copied()
                .find(|boundary| *boundary > start)
                .map_or(text.len(), core::convert::identity);
        }
        if end >= text.len() {
            break;
        }
        slices.push(SoftWrappedSlice {
            start_utf8: start,
            end_utf8: end,
            next_indent: indent,
        });
        start = end;
        indent = *next_indent;
    }
    slices.push(SoftWrappedSlice {
        start_utf8: start,
        end_utf8: text.len(),
        next_indent: indent,
    });
    slices
}

pub(crate) fn metrics_for_block(
    theme: &UmarkTheme,
    kind: RichBlockKind,
) -> &umark_theme::TextMetrics {
    let markdown = &theme.typography.markdown;
    match kind {
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H1) => &markdown.heading_1,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H2) => &markdown.heading_2,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H3) => &markdown.heading_3,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H4) => &markdown.heading_4,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H5) => &markdown.heading_5,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H6) => &markdown.heading_6,
        RichBlockKind::FencedCode => &markdown.code_block,
        RichBlockKind::Table => &markdown.table,
        RichBlockKind::BlockQuote => &markdown.quote,
        _ => &markdown.paragraph,
    }
}

/// Resolves renderer-neutral Markdown points directly to macOS logical pixels.
///
/// Rich typography is a fixed product scale. It must not inherit an unrelated
/// root `rem` value from window chrome, because doing so would silently turn a
/// configured 16 px paragraph into a different painted size.
pub(crate) fn rich_font_size(metrics: &TextMetrics) -> Pixels {
    px(metrics.size_points)
}

fn thematic_break_context_is_safe(
    document: &DocumentBuffer,
    line: umark_document::LineIndex,
    prefix: &str,
) -> bool {
    let Some(previous) = line.get().checked_sub(1) else {
        return prefix != "---";
    };
    document
        .line_content_span(umark_document::LineIndex::new(previous))
        .is_ok_and(SourceSpan::is_empty)
}

fn block_input_prefix_may_continue(prefix: &str) -> bool {
    if prefix.is_empty()
        || matches!(
            prefix,
            "-" | "*"
                | "+"
                | ">"
                | "_"
                | "- ["
                | "- [ "
                | "- [ ]"
                | "- [x"
                | "- [x]"
                | "- [X"
                | "- [X]"
                | "`"
                | "``"
                | "--"
                | "**"
                | "__"
        )
    {
        return true;
    }
    if let Some(info) = prefix.strip_prefix("```") {
        return info.len() <= crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES
            && !info
                .bytes()
                .any(|byte| matches!(byte, b'`' | b'\r' | b'\n'));
    }
    let ordered = prefix
        .strip_suffix('.')
        .or_else(|| prefix.strip_suffix(')'))
        .unwrap_or(prefix);
    !ordered.is_empty() && ordered.len() <= 9 && ordered.bytes().all(|byte| byte.is_ascii_digit())
}

fn effective_content_span(block: &crate::projection::RichBlockProjection) -> SourceSpan {
    if matches!(block.kind, RichBlockKind::Heading(_))
        && block.permits_identity_editing()
        && block.content_span.is_none()
    {
        SourceSpan::empty_at(block.source_span.end())
    } else {
        block
            .content_span
            .map_or(block.source_span, core::convert::identity)
    }
}

/// Line-local UTF-8 ranges of inline-code style runs intersecting the
/// block-local slice `line_start..line_end`. The paint phase draws one
/// rounded background pill behind each returned range.
pub(crate) fn inline_code_ranges_for_line(
    block: &crate::projection::RichBlockProjection,
    line_start: usize,
    line_end: usize,
) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for style in &block.style_runs {
        if style.kind != crate::projection::RichStyleKind::InlineCode {
            continue;
        }
        let start = style.range.start().get().max(line_start);
        let end = style.range.end().get().min(line_end);
        if start < end {
            ranges.push((start - line_start)..(end - line_start));
        }
    }
    ranges.sort_by_key(|range| (range.start, range.end));
    ranges
}

pub(crate) fn text_runs_for_line(
    theme: &UmarkTheme,
    block: &crate::projection::RichBlockProjection,
    line_start: usize,
    line_end: usize,
    base_font: gpui::Font,
    base_color: gpui::Hsla,
) -> Vec<TextRun> {
    if line_start == line_end {
        return vec![TextRun {
            len: 0,
            font: base_font,
            color: base_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
    }
    let mut boundaries = vec![line_start, line_end];
    for style in &block.style_runs {
        let start = style.range.start().get().max(line_start);
        let end = style.range.end().get().min(line_end);
        if start < end {
            boundaries.push(start);
            boundaries.push(end);
        }
    }
    boundaries.sort_unstable();
    boundaries.dedup();
    let palette = crate::theme::RichPalette::new(theme);
    boundaries
        .windows(2)
        .filter_map(|window| {
            let start = window[0];
            let end = window[1];
            (start < end).then(|| {
                let mut font = base_font.clone();
                let mut color = base_color;
                let mut strikethrough = None;
                for style in &block.style_runs {
                    if style.range.start().get() > start || style.range.end().get() < end {
                        continue;
                    }
                    match style.kind {
                        crate::projection::RichStyleKind::Paragraph
                        | crate::projection::RichStyleKind::Heading(_) => {}
                        crate::projection::RichStyleKind::Emphasis => {
                            font.style = gpui::FontStyle::Italic;
                        }
                        crate::projection::RichStyleKind::Strong => {
                            font.weight = gpui::FontWeight::BOLD;
                        }
                        crate::projection::RichStyleKind::Strikethrough => {
                            strikethrough = Some(gpui::StrikethroughStyle {
                                thickness: px(1.0),
                                color: None,
                            });
                        }
                        crate::projection::RichStyleKind::InlineCode => {
                            let metrics = &theme.typography.markdown.inline_code;
                            font.family = crate::theme::font_family(&metrics.font);
                            font.weight = crate::theme::font_weight(metrics.weight);
                            color = palette.inline_code_text;
                            // The background pill is painted separately with
                            // rounded corners; a flat TextRun background would
                            // cover those corners with a square quad.
                        }
                        crate::projection::RichStyleKind::Link => color = palette.link,
                        crate::projection::RichStyleKind::Raw => color = palette.raw_text,
                        crate::projection::RichStyleKind::SyntaxMarker => {
                            color = palette.syntax_marker;
                        }
                        crate::projection::RichStyleKind::ListMarker => {
                            color = palette.muted;
                        }
                        crate::projection::RichStyleKind::TaskCheckbox => {
                            color = palette.accent;
                        }
                        crate::projection::RichStyleKind::BlockQuote => {
                            color = palette.quote_text;
                        }
                        crate::projection::RichStyleKind::CodeBlock => {
                            let metrics = &theme.typography.markdown.code_block;
                            font.family = crate::theme::font_family(&metrics.font);
                            font.weight = crate::theme::font_weight(metrics.weight);
                            color = palette.code_block_text;
                        }
                        crate::projection::RichStyleKind::Table => {
                            color = palette.table_text;
                        }
                        crate::projection::RichStyleKind::RawBlock => {
                            color = palette.raw_text;
                        }
                        crate::projection::RichStyleKind::Image => {
                            color = palette.accent;
                        }
                        crate::projection::RichStyleKind::ThematicBreak => {
                            color = palette.muted;
                        }
                    }
                }
                TextRun {
                    len: end - start,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough,
                }
            })
        })
        .collect()
}
