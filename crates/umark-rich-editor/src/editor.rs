//! Formal source-driven GPUI Rich Editor.
//!
//! The editor owns view state and immutable projection metadata only. Exactly
//! one caller-supplied [`gpui::Entity<umark_document::DocumentBuffer>`] is the
//! text and history authority.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    FocusHandle, Focusable, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    MouseButton, PaintQuad, Pixels, Render, ScrollWheelEvent, Style, Subscription, TextRun, Window,
    div, fill, point, prelude::*, px, relative,
};
use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, HistoryDirection, Selection, SourceSpan, TextAnchor,
    Utf8Offset,
};
use umark_markdown::ParsedDocument;
use umark_theme::{ThemeId, UmarkTheme};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::events::RichEditorEvent;
use crate::input::{RichInputError, RichInputOutcome};
use crate::projection::{ProjectionError, RichBlockKind, RichProjection};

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
    /// Clipboard projection, staging, or platform writing failed.
    Clipboard(crate::clipboard::RichClipboardError),
    /// A requested selection edge was not an exact document boundary.
    Document(umark_document::DocumentError),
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
}

impl core::fmt::Display for RichEditorError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ProjectionPending => formatter.write_str("rich projection is pending"),
            Self::Projection(error) => error.fmt(formatter),
            Self::Input(error) => error.fmt(formatter),
            Self::Cursor(error) => error.fmt(formatter),
            Self::Clipboard(error) => error.fmt(formatter),
            Self::Document(error) => error.fmt(formatter),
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
    pending_composition_template: Option<crate::formatting::PendingCompositionTemplate>,
    state: crate::editor_state::RichEditorState,
    drag_anchor: Option<TextAnchor>,
    _subscriptions: [Subscription; 2],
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
        let focus_subscription = cx.on_focus_in(&focus_handle, window, |_, _, cx| {
            cx.emit(RichEditorEvent::FocusChanged { focused: true });
            cx.notify();
        });
        let blur_subscription = cx.on_focus_out(&focus_handle, window, |_, _, _, cx| {
            cx.emit(RichEditorEvent::FocusChanged { focused: false });
            cx.notify();
        });
        Self {
            document,
            parsed: None,
            projection: None,
            pending_composition_template: None,
            state: crate::editor_state::RichEditorState::new(focus_handle, theme, selection),
            drag_anchor: None,
            _subscriptions: [focus_subscription, blur_subscription],
        }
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
        if self
            .parsed
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &parsed))
        {
            return Ok(false);
        }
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
        let (projection, selection, reconciled_scroll) = match reconciliation {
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
        let block_count = projection.blocks().len();
        let revision = projection.revision();
        self.parsed = Some(parsed);
        self.projection = Some(projection);
        self.state.selection = selection;
        if let Some(pending) = self.state.pending_inline_format {
            self.set_pending_inline_format(pending.retained_for_selection(selection), cx);
        }
        self.state.pending_reparse = false;
        self.state.reset_blocks(block_count);
        if let Some(scroll) = reconciled_scroll
            && let Some(top) = self.state.block_viewport.block_top(scroll.block_index)
        {
            self.state.scroll_y = gpui::px(top.max(0.0));
        }
        self.state.layout_revision = revision;
        self.state.clear_error();
        cx.emit(RichEditorEvent::ProjectionChanged { revision });
        cx.notify();
        Ok(true)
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
            self.state.clear_error();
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

    /// Requests reveal of an exact source span without changing selection.
    pub fn reveal_source_span(&mut self, source_span: SourceSpan, cx: &mut Context<Self>) -> bool {
        let valid = {
            let document = self.document.read(cx);
            document.utf8_to_char(source_span.start()).is_ok()
                && document.utf8_to_char(source_span.end()).is_ok()
        };
        if !valid || self.state.reveal_span == Some(source_span) {
            return false;
        }
        self.state.reveal_span = Some(source_span);
        if let Some(projection) = &self.projection
            && let Some(block) = projection.block_for_source(source_span.start())
            && let Some(top) = self.state.block_viewport.block_top(block)
        {
            self.state.scroll_y = gpui::px(top.max(0.0));
        }
        cx.notify();
        true
    }

    /// Installs one exact canonical source selection.
    pub fn set_selection(
        &mut self,
        selection: Selection,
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
        if self.state.selection == selection {
            return Ok(false);
        }
        self.state.selection = selection;
        if let Some(pending) = self.state.pending_inline_format {
            self.set_pending_inline_format(pending.retained_for_selection(selection), cx);
        }
        cx.emit(RichEditorEvent::SelectionChanged { selection });
        cx.emit(RichEditorEvent::RequestRevealSelection);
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
        if let Err(error) = self.try_replace_committed(requested_visual_utf16, replacement, cx) {
            self.record_error("committed input", error, cx);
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
        let caret_after_space = match &outcome {
            RichInputOutcome::Transaction { outcome, .. }
                if replacement == " " && outcome.selection_after().is_collapsed() =>
            {
                Some(outcome.selection_after().head)
            }
            _ => None,
        };
        self.finish_input(outcome, cx)?;
        if let Some(caret) = caret_after_space {
            self.apply_heading_trigger_after_commit(caret, cx)?;
        }
        Ok(())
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
            self.record_error("marked input", error, cx);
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
        self.finish_input(outcome, cx)?;
        if matches!(
            action,
            crate::ime::MarkedTextAction::Cancel | crate::ime::MarkedTextAction::Ignore
        ) {
            self.set_pending_inline_format(None, cx);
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
            self.record_error("composition commit", error, cx);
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

        let outcome = self.document.update(cx, |document, _| {
            crate::input::commit_marked(
                document,
                &projection,
                selection,
                requested_visual_utf16,
                replacement,
            )
        })?;
        let caret_after_space = match &outcome {
            RichInputOutcome::Transaction { outcome, .. }
                if replacement.ends_with(' ') && outcome.selection_after().is_collapsed() =>
            {
                Some(outcome.selection_after().head)
            }
            _ => None,
        };
        self.finish_input(outcome, cx)?;
        if let Some(caret) = caret_after_space {
            self.apply_heading_trigger_after_commit(caret, cx)?;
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
            } => {
                self.state.selection = selection;
                self.state.pending_reparse = true;
                self.state.layout_revision = revision;
                self.state.layouts.clear();
                self.projection = None;
                cx.emit(RichEditorEvent::SelectionChanged { selection });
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

    fn record_error(
        &mut self,
        operation: &'static str,
        error: impl core::fmt::Display,
        cx: &mut Context<Self>,
    ) {
        self.state.record_error(operation, error);
        cx.notify();
    }

    /// Selects the complete canonical document.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let selection = crate::selection::select_all(self.document.read(cx).len_bytes());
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
            let selection = Selection::collapsed_at(edge, AnchorBias::After);
            if let Err(error) = self.set_selection(selection, cx) {
                self.record_error("cursor movement", error, cx);
            }
            return;
        }
        let result = self.horizontal_destination(current.head.offset, forward, cx);
        match result {
            Ok(destination) => {
                let head = TextAnchor::new(
                    destination,
                    if forward {
                        AnchorBias::After
                    } else {
                        AnchorBias::Before
                    },
                );
                let selection = if extend {
                    Selection::new(current.anchor, head)
                } else {
                    Selection::collapsed(head)
                };
                if let Err(error) = self.set_selection(selection, cx) {
                    self.record_error("cursor movement", error, cx);
                }
            }
            Err(error) => self.record_error("cursor movement", error, cx),
        }
    }

    fn horizontal_destination(
        &self,
        from: Utf8Offset,
        forward: bool,
        cx: &App,
    ) -> Result<Utf8Offset, RichEditorError> {
        let projection = self.require_projection()?;
        let block_index = projection
            .block_for_source(from)
            .ok_or(RichEditorError::ProjectionPending)?;
        let block = projection
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
        let span = effective_content_span(block);
        let fragment = self.document.read(cx).slice_to_string(span)?;
        let within = if forward {
            crate::cursor::next_grapheme(&fragment, span, from)
        } else {
            crate::cursor::previous_grapheme(&fragment, span, from)
        };
        match within {
            Ok(Some(destination)) => Ok(destination),
            Ok(None) if forward => Ok(projection
                .block(block_index.saturating_add(1))
                .and_then(|next| next.content_span)
                .map_or(span.end(), |next| next.start())),
            Ok(None) => Ok(block_index
                .checked_sub(1)
                .and_then(|previous| projection.block(previous))
                .and_then(|previous| previous.content_span)
                .map_or(span.start(), |previous| previous.end())),
            Err(error) => Err(RichEditorError::Cursor(error)),
        }
    }

    /// Deletes the previous grapheme or parser-proven heading prefix.
    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_delete(false, cx) {
            self.record_error("backspace", error, cx);
        }
    }

    /// Deletes the next grapheme.
    pub fn delete_forward(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_delete(true, cx) {
            self.record_error("delete forward", error, cx);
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
        let block_index = projection
            .block_for_source(selection.ordered_span().start())
            .ok_or(RichEditorError::ProjectionPending)?;
        let block = projection
            .block(block_index)
            .ok_or(RichEditorError::ProjectionPending)?;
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
        let block_index = projection
            .block_for_source(staged.source_span().start())
            .ok_or(RichEditorError::ProjectionPending)?;
        self.set_pending_inline_format(None, cx);
        self.apply_parser_authorized_edit(
            &projection,
            block_index,
            staged.source_span(),
            "",
            EditKind::Rich,
            cx,
        )
    }

    /// Pastes platform plain text through one source transaction.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_paste(cx) {
            self.record_error("paste", error, cx);
        }
    }

    fn try_paste(&mut self, cx: &mut Context<Self>) -> Result<(), RichEditorError> {
        use crate::clipboard::ClipboardRead as _;
        self.require_mutable("paste")?;
        let text = crate::clipboard::GpuiClipboard::new(cx).read_plain_text();
        let Some(text) = text else {
            return Ok(());
        };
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

    fn on_mouse_down(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus(window, cx);
        let Some(projection) = self.projection.as_ref() else {
            return;
        };
        let hit_layout = self.state.layouts.iter().find(|layout| {
            event.position.y >= layout.origin.y
                && event.position.y <= layout.origin.y + layout.height
        });
        if let Some(layout) = hit_layout {
            if crate::virtualization::fallback_for_source_len(layout.source_span.len_bytes())
                .is_some()
            {
                let source_span = layout.source_span;
                self.state.record_error(
                    "pointer selection",
                    "large block requires bounded Split-mode source editing",
                );
                cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
                cx.notify();
                return;
            }
            if let Some(block) = projection.block(layout.block_index)
                && !block.permits_identity_editing()
            {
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
                match self.selection_for_click(anchor, event.click_count, event.modifiers.shift, cx)
                {
                    Ok(selection) => {
                        self.drag_anchor = (event.click_count == 1).then_some(selection.anchor);
                        if let Err(error) = self.set_selection(selection, cx) {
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
            let source_span = layout.source_span;
            self.state.record_error(
                "drag selection",
                "large block requires bounded Split-mode source editing",
            );
            cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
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
        let viewport_height = self
            .state
            .viewport_bounds
            .map_or(0.0, |bounds| f32::from(bounds.size.height));
        let maximum = (self.state.block_viewport.total_height() - viewport_height).max(0.0);
        let requested = f32::from(self.state.scroll_y) - f32::from(delta.y);
        if !requested.is_finite() {
            self.state
                .record_error("rich editor scroll", "non-finite scroll delta");
            cx.notify();
            return;
        }
        let clamped = requested.clamp(0.0, maximum);
        if clamped != f32::from(self.state.scroll_y) {
            self.state.scroll_y = px(clamped);
            self.state.layouts.clear();
            self.state.caret_bounds = None;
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
            let source_span = block.source_span;
            self.state.record_error(
                "candidate geometry",
                "large block requires bounded Split-mode source editing",
            );
            cx.emit(RichEditorEvent::RequestEditInSplit { source_span });
            cx.notify();
            return None;
        }
        let layout = match shape_block(self, block_index, element_bounds, window, cx) {
            Ok(layout) => layout,
            Err(error) => {
                self.state.record_error("candidate geometry", error);
                cx.notify();
                return None;
            }
        };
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus_handle = self.state.focus_handle.clone();
        let read_only = self.state.read_only;
        div()
            .id("umark-rich-editor")
            .key_context(crate::actions::KEY_CONTEXT)
            .track_focus(&focus_handle)
            .role(gpui::accesskit::Role::TextInput)
            .aria_label("Umark rich Markdown editor")
            .cursor(CursorStyle::IBeam)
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

struct RichPrepaintState {
    background: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    layouts: Vec<crate::editor_state::LaidOutRichBlock>,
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
            document.composition().and_then(|composition| {
                editor
                    .projection
                    .as_ref()?
                    .block_for_source(composition.current_range().start())
            })
        };
        let plan = {
            let editor = self.editor.read(cx);
            editor.state.block_viewport.plan(
                f32::from(editor.state.scroll_y),
                f32::from(bounds.size.height),
                active_block,
            )
        };
        let mut layouts = Vec::new();
        let mut failure = None;
        for block_index in plan.indices() {
            match shape_block(self.editor.read(cx), block_index, bounds, window, cx) {
                Ok(layout) => layouts.push(layout),
                Err(error) => {
                    failure = Some(error.to_string());
                    break;
                }
            }
        }
        self.editor.update(cx, |editor, editor_cx| {
            let previous_width = editor
                .state
                .viewport_bounds
                .map(|viewport| viewport.size.width);
            let width_changed = previous_width.is_some_and(|width| width != bounds.size.width);
            let scroll_y = f32::from(editor.state.scroll_y);
            let scroll_anchor =
                editor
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
            if width_changed {
                let block_count = editor
                    .projection
                    .as_ref()
                    .map_or(0, |projection| projection.blocks().len());
                editor.state.reset_blocks(block_count);
            }
            editor.state.viewport_bounds = Some(bounds);
            editor.state.layouts = layouts.clone();
            editor.state.caret_bounds = None;
            let measurements: Vec<_> = layouts
                .iter()
                .map(|layout| (layout.block_index, f32::from(layout.height)))
                .collect();
            let measurement_changed = match editor
                .state
                .block_viewport
                .set_measured_heights(&measurements)
            {
                Ok(changed) => changed,
                Err(error) => {
                    editor.state.record_error("rich block measurement", error);
                    true
                }
            };
            if measurement_changed
                && let Some((block, within)) = scroll_anchor
                && let (Some(top), Some(height)) = (
                    editor.state.block_viewport.block_top(block),
                    editor.state.block_viewport.block_height(block),
                )
            {
                editor.state.scroll_y = px(top + within.min(height));
            }
            let mut failure_changed = false;
            if let Some(error) = failure {
                let message = format!("rich layout: {error}");
                failure_changed = editor.state.last_error.as_deref() != Some(message.as_str());
                if failure_changed {
                    editor.state.record_error("rich layout", error);
                }
            }
            if width_changed || measurement_changed || failure_changed {
                editor_cx.notify();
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
        {
            let visual = {
                let editor = self.editor.read(cx);
                editor.projection.as_ref().and_then(|projection| {
                    projection
                        .source_anchor_to_visual_utf16(
                            editor.document.read(cx),
                            editor.state.selection.head,
                        )
                        .ok()
                })
            };
            visual
                .and_then(|visual| crate::selection_geometry::caret_bounds(&layouts, visual))
                .map(|rect| fill(rect, palette.caret))
        } else {
            None
        };
        RichPrepaintState {
            background: Some(fill(bounds, palette.background)),
            selections,
            caret,
            layouts,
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
        for selection in prepaint.selections.drain(..) {
            window.paint_quad(selection);
        }
        for layout in &prepaint.layouts {
            for line in &layout.lines {
                if let Err(error) = line.shaped.paint(
                    point(
                        line.origin.x + crate::selection_geometry::TEXT_INSET_X,
                        line.origin.y,
                    ),
                    line.height,
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                ) {
                    eprintln!(
                        "rich editor paint failed for block {}: {error:#}",
                        layout.block_index
                    );
                }
            }
        }
        if let Some(caret) = prepaint.caret.take() {
            self.editor.update(cx, |editor, _| {
                editor.state.caret_bounds = Some(caret.bounds);
            });
            window.paint_quad(caret);
        }
    }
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
    let color = if matches!(block.kind, RichBlockKind::Heading(_)) {
        palette.heading
    } else if block.permits_identity_editing() {
        palette.body
    } else {
        palette.muted
    };
    let font_size = window.rem_size() * (metrics.size_points / 16.0);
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
    let wrap_width =
        (bounds.size.width - crate::selection_geometry::TEXT_INSET_X * 2.0).max(px(1.0));
    let slices = crate::selection_geometry::logical_line_slices(&text);
    let mut lines = Vec::with_capacity(slices.len());
    for slice in slices {
        let line_text = &text[slice.content_start_utf8..slice.content_end_utf8];
        let wrap_boundaries = {
            let fragments = [gpui::LineFragment::text(line_text)];
            let mut wrapper = window.text_system().line_wrapper(font.clone(), font_size);
            wrapper
                .wrap_line(&fragments, wrap_width)
                .map(|boundary| (boundary.ix, boundary.next_indent))
                .collect::<Vec<_>>()
        };
        let soft_slices = soft_wrap_slices_from_boundaries(line_text, &wrap_boundaries);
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
                    block_origin.x + indent,
                    block_origin.y + line_height * lines.len() as f32,
                ),
                shaped,
                height: line_height,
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

fn metrics_for_block(theme: &UmarkTheme, kind: RichBlockKind) -> &umark_theme::TextMetrics {
    let markdown = &theme.typography.markdown;
    match kind {
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H1) => &markdown.heading_1,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H2) => &markdown.heading_2,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H3) => &markdown.heading_3,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H4) => &markdown.heading_4,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H5) => &markdown.heading_5,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H6) => &markdown.heading_6,
        _ => &markdown.paragraph,
    }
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
                let mut background_color = None;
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
                            background_color = Some(palette.inline_code_background);
                        }
                        crate::projection::RichStyleKind::Link => color = palette.link,
                        crate::projection::RichStyleKind::Raw => color = palette.raw_text,
                    }
                }
                TextRun {
                    len: end - start,
                    font,
                    color,
                    background_color,
                    underline: None,
                    strikethrough,
                }
            })
        })
        .collect()
}
