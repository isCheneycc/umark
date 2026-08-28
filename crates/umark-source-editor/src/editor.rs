//! The formal document-backed Source Editor view.
//!
//! Data flow is fixed:
//!
//! ```text
//! GPUI EntityInputHandler -> SourceEditor -> Entity<DocumentBuffer>
//!   -> EditTransaction / Composition API -> unified undo/redo
//!   -> shaped visible lines
//! ```

use std::ops::Range;

use gpui::{
    App, Bounds, Context, CursorStyle, Entity, FocusHandle, Focusable, MouseButton, Pixels, Render,
    ScrollWheelEvent, Styled as _, Subscription, Window, div, prelude::*,
};

use umark_document::{
    AnchorBias, DocumentBuffer, DocumentRevision, HistoryDirection, Selection, Utf8Offset,
};
use umark_theme::{ThemeId, UmarkTheme};

use crate::buffer_bridge::{self, BridgeError, BridgeOutcome};
use crate::clipboard::{ClipboardRead, ClipboardWrite};
use crate::editing;
use crate::editor_state::SourceEditorState;
use crate::events::SourceEditorEvent;
use crate::grapheme::GraphemeEngine;
use crate::highlighting::{
    SyntaxAcceptance, SyntaxCoordinator, SyntaxDisposition, SyntaxPreparation,
};
use crate::navigation::{self, MoveDirection, VisualXProvider};
use crate::search::{SearchCoordinator, SearchOptions, SearchPreparation, SearchQuery};

pub(crate) fn normalize_restored_vertical_scroll_offset(requested: f32) -> Option<gpui::Pixels> {
    requested.is_finite().then(|| gpui::px(requested.max(0.0)))
}

pub(crate) fn normalize_restored_horizontal_scroll_offset(requested: f32) -> Option<gpui::Pixels> {
    requested.is_finite().then(|| gpui::px(requested.max(0.0)))
}

/// What an applied operation wants recorded after the buffer update closes.
enum AppliedEffect {
    Committed(BridgeOutcome),
    MarkedResolved(BridgeOutcome),
    IgnoredNoActiveComposition,
    Failed(String),
    NothingChanged,
}

/// A formal Source Editor bound to one shared `Entity<DocumentBuffer>`.
///
/// The editor never constructs its own buffer and never copies the document:
/// it holds the injected entity plus interactive state only. Two editors
/// receiving the same entity observe the same revision and share one history.
pub struct SourceEditor {
    document: Entity<DocumentBuffer>,
    state: SourceEditorState,
    /// Byte offset where the active mouse drag started; `None` when not
    /// dragging.
    drag_anchor: Option<usize>,
    /// Tree-sitter highlight coordinator (source coloring only).
    syntax: SyntaxCoordinator,
    /// Current-document search coordinator.
    search: SearchCoordinator,
    /// Whether the Find bar is open.
    find_open: bool,
    /// The active search needle.
    find_query: SearchQuery,
    _subscriptions: [Subscription; 2],
}

impl gpui::EventEmitter<SourceEditorEvent> for SourceEditor {}

impl Focusable for SourceEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.state.focus_handle.clone()
    }
}

impl SourceEditor {
    /// Creates a formal editor over a caller-owned document.
    ///
    /// The caller creates the `Entity<DocumentBuffer>`; this constructor only
    /// binds it. The initial selection collapses to the document start.
    pub fn new(
        document: Entity<DocumentBuffer>,
        theme: UmarkTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let selection = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
        let mut state = SourceEditorState::new(focus_handle.clone(), theme, selection);

        let initial_len = document.read(cx).len_bytes();
        state.clamp_selection_to(initial_len);

        let focus_subscription = cx.on_focus_in(&focus_handle, window, |_: &mut Self, _, cx| {
            cx.emit(SourceEditorEvent::FocusChanged { focused: true });
            cx.notify();
        });
        let blur_subscription = cx.on_focus_out(&focus_handle, window, |_: &mut Self, _, _, cx| {
            cx.emit(SourceEditorEvent::FocusChanged { focused: false });
            cx.notify();
        });

        let mut this = Self {
            document,
            state,
            drag_anchor: None,
            syntax: SyntaxCoordinator::new(),
            search: SearchCoordinator::new(),
            find_open: false,
            find_query: SearchQuery::new(String::new()),
            _subscriptions: [focus_subscription, blur_subscription],
        };
        // Initial highlight for the injected document.
        this.schedule_highlight(cx);
        this
    }

    /// Schedules one background tree-sitter job for the current revision.
    fn schedule_highlight(&mut self, cx: &mut Context<Self>) {
        if self.document.read(cx).composition().is_some() {
            return;
        }
        let snapshot = self.document.read(cx).snapshot();
        match self.syntax.prepare(&snapshot) {
            Ok(SyntaxPreparation::Job(job)) => {
                let task = cx.background_executor().spawn(async move { job.run() });
                cx.spawn(async move |this, cx| {
                    let completion = task.await;
                    let _ = this.update(cx, |editor, cx| {
                        let disposition = completion.disposition().clone();
                        let acceptance = editor.syntax.accept(&completion);
                        if acceptance == SyntaxAcceptance::Accepted
                            && let SyntaxDisposition::Failed(error) = disposition
                        {
                            editor.state.record_error("highlight execution", error);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Ok(SyntaxPreparation::Coalesced(_)) => {}
            Err(error) => self.state.record_error("highlight scheduling", error),
        }
    }

    /// Returns the shared document entity.
    #[must_use]
    pub fn document(&self) -> &Entity<DocumentBuffer> {
        &self.document
    }

    /// Last real GPUI viewport bounds observed by the custom editor element.
    ///
    /// This exposes geometry only; it never materializes or logs document text.
    #[must_use]
    pub const fn viewport_bounds(&self) -> Option<Bounds<Pixels>> {
        self.state.viewport_bounds
    }

    /// Returns the identifier of the resolved semantic theme.
    ///
    /// The theme remains owned by the editor; callers receive no mutable
    /// access to renderer state.
    #[must_use]
    pub fn resolved_theme_id(&self) -> &ThemeId {
        &self.state.theme.id
    }

    /// Applies a resolved semantic theme in place.
    ///
    /// Equal complete theme values are a no-op. A changed value invalidates
    /// all shaped-line geometry before notifying GPUI, while preserving the
    /// injected document entity, selection, search state, and history.
    /// Returns whether the theme changed.
    pub fn set_theme(&mut self, theme: UmarkTheme, cx: &mut Context<Self>) -> bool {
        if !self.state.replace_theme(theme) {
            return false;
        }
        cx.notify();
        true
    }

    /// Enables or disables every document mutation entry point.
    ///
    /// Read-only editors keep selection, copy, find, and scrolling available,
    /// but reject typing, IME composition callbacks, history, deletion,
    /// cut/paste, and search replacement before the shared document entity is
    /// updated. The render path also omits mutating action handlers so native
    /// menus report those commands as unavailable.
    ///
    /// Returns whether the mode changed.
    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) -> bool {
        if self.state.read_only == read_only {
            return false;
        }
        self.state.read_only = read_only;
        if read_only {
            self.drag_anchor = None;
        }
        cx.notify();
        true
    }

    /// Returns whether document mutation is disabled.
    #[must_use]
    pub const fn is_read_only(&self) -> bool {
        self.state.read_only
    }

    /// Read access to interactive state for the element and input handler.
    pub(crate) fn state_ref(&self) -> &SourceEditorState {
        &self.state
    }

    /// Accepted highlight spans for the current revision.
    pub(crate) fn highlight_spans(&self) -> Option<&[crate::highlighting::HighlightSpan]> {
        let spans = self.syntax.current()?;
        (self.syntax.current_revision()? == self.state.last_layout_revision).then_some(spans)
    }

    /// Write access to interactive state for the element.
    pub(crate) fn state_mut(&mut self) -> &mut SourceEditorState {
        &mut self.state
    }

    /// Returns the focus handle for the element's `handle_input` call.
    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.state.focus_handle.clone()
    }

    /// Returns the interactive selection.
    #[must_use]
    pub const fn selection(&self) -> Selection {
        self.state.selection
    }

    /// Returns whether the editor currently holds focus.
    #[must_use]
    pub fn is_focused(&self, window: &Window) -> bool {
        self.state.focus_handle.is_focused(window)
    }

    /// Returns the last recorded recoverable error, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<&str> {
        self.state.last_error.as_deref()
    }

    /// Returns the current scroll offset.
    #[must_use]
    pub const fn scroll_offset(&self) -> gpui::Pixels {
        self.state.scroll_offset
    }

    /// Returns the renderer-neutral vertical scroll offset in logical pixels.
    ///
    /// The returned value is always finite and non-negative. Presentation
    /// state should persist this value instead of the GPUI `Pixels` wrapper.
    #[must_use]
    pub fn vertical_scroll_offset(&self) -> f32 {
        f32::from(self.state.scroll_offset)
    }

    /// Returns the renderer-neutral horizontal scroll offset in logical pixels.
    #[must_use]
    pub fn horizontal_scroll_offset(&self) -> f32 {
        f32::from(self.state.horizontal_scroll)
    }

    /// Returns the last shared gutter/text viewport geometry.
    #[must_use]
    pub const fn viewport_geometry(
        &self,
    ) -> Option<crate::viewport_geometry::SourceViewportGeometry> {
        self.state.viewport_geometry
    }

    /// Restores a renderer-neutral vertical scroll offset.
    ///
    /// Non-finite input is rejected without changing the viewport. Finite
    /// input is clamped to the current document extent. This method is safe
    /// before the first layout: it uses a zero-height provisional viewport,
    /// and prepaint clamps the retained position again once the real viewport
    /// height is known.
    ///
    /// Returns `true` only when the effective position changed.
    pub fn restore_vertical_scroll_offset(
        &mut self,
        requested: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(requested) = normalize_restored_vertical_scroll_offset(requested) else {
            self.state
                .record_error("scroll restore", "vertical scroll offset must be finite");
            cx.notify();
            return false;
        };
        let total_lines = self.document.read(cx).len_lines();
        let viewport_height = self
            .state
            .viewport_bounds
            .map_or(gpui::Pixels::ZERO, |bounds| bounds.size.height);
        let clamped = crate::layout::clamp_scroll(
            requested,
            total_lines,
            self.state.editor_line_height(),
            viewport_height,
        );
        self.set_vertical_scroll_offset(clamped, cx)
    }

    /// Restores a renderer-neutral horizontal no-wrap scroll offset.
    ///
    /// Non-finite input is rejected without mutation. A finite non-negative
    /// request is retained provisionally; prepaint clamps it against content
    /// measured for the restored vertical viewport before painting. This
    /// ordering prevents an old frame's short visible lines from collapsing a
    /// valid saved horizontal position.
    pub fn restore_horizontal_scroll_offset(
        &mut self,
        requested: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(requested) = normalize_restored_horizontal_scroll_offset(requested) else {
            self.state.record_error(
                "horizontal scroll restore",
                "horizontal scroll offset must be finite",
            );
            cx.notify();
            return false;
        };
        self.set_horizontal_scroll_offset(requested, cx)
    }

    /// Moves focus into the editor.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.focus_handle.focus(window, cx);
        cx.notify();
    }

    /// Rejects a document mutation before it can borrow the shared buffer.
    ///
    /// Keeping this guard at the editor boundary makes platform input,
    /// programmatic calls, and actions fail closed even if a caller bypasses
    /// the rendered action availability.
    fn reject_mutation_if_read_only(
        &mut self,
        operation: &'static str,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.state.read_only {
            return false;
        }
        self.state.record_error(operation, "editor is read-only");
        cx.notify();
        true
    }

    /// Applies one committed replacement at the platform-requested range.
    ///
    /// This is the single entry point shared by typing, paste-style
    /// replacements, and programmatic edits; it always goes through
    /// [`umark_document::EditTransaction`] and the unified history.
    pub fn replace_committed(
        &mut self,
        requested_range_utf16: Option<Range<usize>>,
        replacement: &str,
        cx: &mut Context<Self>,
    ) {
        if self.reject_mutation_if_read_only("edit rejected", cx) {
            return;
        }
        let current_selection = self.state.selection;
        let effect = self.document.update(cx, |buffer, _| {
            buffer_bridge::apply_committed_replacement(
                buffer,
                current_selection,
                requested_range_utf16.as_ref(),
                replacement,
            )
            .map_or_else(
                |error| AppliedEffect::Failed(error.to_string()),
                |outcome| {
                    if outcome.changed {
                        AppliedEffect::Committed(outcome)
                    } else {
                        AppliedEffect::NothingChanged
                    }
                },
            )
        });
        self.finish_effect(effect, cx);
        cx.notify();
    }

    /// Applies one marked-text callback through the composition rules.
    pub fn replace_marked(
        &mut self,
        requested_range_utf16: Option<Range<usize>>,
        new_text: &str,
        relative_selection_utf16: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        if self.reject_mutation_if_read_only("marked update rejected", cx) {
            return;
        }
        let current_selection = self.state.selection;
        let effect = self.document.update(cx, |buffer, _| {
            buffer_bridge::apply_marked_update(
                buffer,
                current_selection,
                requested_range_utf16.as_ref(),
                new_text,
                relative_selection_utf16.as_ref(),
            )
            .map_or_else(
                |error| AppliedEffect::Failed(error.to_string()),
                |flow| match flow {
                    buffer_bridge::MarkedFlow::Updated(outcome) => {
                        AppliedEffect::MarkedResolved(outcome)
                    }
                    buffer_bridge::MarkedFlow::Cancelled(outcome) => {
                        AppliedEffect::MarkedResolved(outcome)
                    }
                    buffer_bridge::MarkedFlow::IgnoredNoActiveComposition => {
                        AppliedEffect::IgnoredNoActiveComposition
                    }
                },
            )
        });
        self.finish_effect(effect, cx);
        cx.notify();
    }

    /// Commits the active composition with final text (`replace_text_in_range`
    /// while marked text exists).
    pub fn commit_composition(
        &mut self,
        requested_range_utf16: Option<Range<usize>>,
        new_text: &str,
        cx: &mut Context<Self>,
    ) {
        if self.reject_mutation_if_read_only("composition commit rejected", cx) {
            return;
        }
        let effect = self.document.update(cx, |buffer, _| {
            buffer_bridge::commit_active_composition(
                buffer,
                requested_range_utf16.as_ref(),
                new_text,
            )
            .map_or_else(
                |error| AppliedEffect::Failed(error.to_string()),
                AppliedEffect::Committed,
            )
        });
        self.finish_effect(effect, cx);
        cx.notify();
    }

    /// Records an `unmark_text` signal without guessing its intent.
    pub fn unmark(&mut self, cx: &mut Context<Self>) {
        if self.reject_mutation_if_read_only("composition unmark rejected", cx) {
            return;
        }
        let effect = self
            .document
            .update(cx, |buffer, _| match buffer_bridge::unmark(buffer) {
                Ok(umark_document::CompositionUnmarkOutcome::Inactive) => {
                    AppliedEffect::NothingChanged
                }
                Ok(umark_document::CompositionUnmarkOutcome::Ambiguous) => {
                    AppliedEffect::Failed(String::from(
                        "ambiguous composition termination; awaiting explicit commit or cancel",
                    ))
                }
                Err(error) => AppliedEffect::Failed(error.to_string()),
            });
        let _ = effect;
        cx.emit(SourceEditorEvent::CompositionChanged);
        cx.notify();
    }

    /// Reverts one unified-history unit; keyboard, button, and menu callers
    /// share this exact method.
    ///
    /// The restored selection comes from [`umark_document::HistoryOutcome`];
    /// the current caret is deliberately ignored.
    pub fn perform_undo(&mut self, cx: &mut Context<Self>) {
        self.perform_history(HistoryDirection::Undo, cx);
    }

    /// Reapplies one reverted stack unit.
    pub fn perform_redo(&mut self, cx: &mut Context<Self>) {
        self.perform_history(HistoryDirection::Redo, cx);
    }

    fn perform_history(&mut self, direction: HistoryDirection, cx: &mut Context<Self>) {
        let operation = match direction {
            HistoryDirection::Undo => "undo rejected",
            HistoryDirection::Redo => "redo rejected",
        };
        if self.reject_mutation_if_read_only(operation, cx) {
            return;
        }
        let effect = self.document.update(cx, |buffer, _| {
            let result = match direction {
                HistoryDirection::Undo => buffer_bridge::undo(buffer),
                HistoryDirection::Redo => buffer_bridge::redo(buffer),
            };
            match result {
                Ok(Some(outcome)) => AppliedEffect::Committed(outcome),
                Ok(None) => AppliedEffect::NothingChanged,
                Err(error) => AppliedEffect::Failed(error.to_string()),
            }
        });
        self.finish_effect(effect, cx);
        cx.notify();
    }

    /// Applies one keyboard movement.
    pub fn move_caret(&mut self, direction: MoveDirection, extend: bool, cx: &mut Context<Self>) {
        if self.document.read(cx).composition().is_some() {
            return;
        }
        let snapshot = self.document.read(cx).snapshot();
        let provider = EditorVisualXProvider {
            layouts: self.state.last_layouts.clone(),
        };
        let outcome = match navigation::apply_movement(
            &snapshot,
            self.state.selection,
            direction,
            extend,
            self.state.desired_visual_x,
            &provider,
        ) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.state.record_error("movement", error);
                cx.notify();
                return;
            }
        };
        self.state.desired_visual_x = outcome.desired_x;
        self.set_selection(outcome.selection, cx);
    }

    /// Selects the entire document.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        let end = Utf8Offset::new(self.document.read(cx).len_bytes());
        let selection = Selection::new(
            umark_document::TextAnchor::before(Utf8Offset::new(0)),
            umark_document::TextAnchor::after(end),
        );
        self.set_selection(selection, cx);
    }

    /// Deletes one grapheme (or the selection) before the caret.
    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        self.apply_delete(editing::delete_backwards, cx);
    }

    /// Deletes one grapheme (or the selection) after the caret.
    pub fn delete_forward(&mut self, cx: &mut Context<Self>) {
        self.apply_delete(editing::delete_forwards, cx);
    }

    fn apply_delete(
        &mut self,
        delete: impl Fn(
            &mut DocumentBuffer,
            Selection,
        ) -> Result<BridgeOutcome, crate::buffer_bridge::BridgeError>,
        cx: &mut Context<Self>,
    ) {
        if self.reject_mutation_if_read_only("delete rejected", cx) {
            return;
        }
        let selection = self.state.selection;
        let effect = self.document.update(cx, |buffer, _| {
            delete(buffer, selection).map_or_else(
                |error| AppliedEffect::Failed(error.to_string()),
                |outcome| {
                    if outcome.changed {
                        AppliedEffect::Committed(outcome)
                    } else {
                        AppliedEffect::NothingChanged
                    }
                },
            )
        });
        self.finish_effect(effect, cx);
        cx.notify();
    }

    /// Copies the selection as plain text.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let selection = self.state.selection;
        let result = {
            let clipboard = crate::clipboard::GpuiClipboard::new(cx);
            let document = self.document.read(cx);
            crate::clipboard::copy_selection(&clipboard, document, selection)
        };
        match result {
            Ok(_) => self.state.clear_error(),
            Err(error) => self.state.record_error("copy failed", error),
        }
        cx.notify();
    }

    /// Copies then deletes the selection; a failed write never deletes.
    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if self.reject_mutation_if_read_only("cut rejected", cx) {
            return;
        }
        let selection = self.state.selection;
        // Phase 1 (immutable): verify eligibility and stage the copy text.
        let staged = {
            let clipboard = crate::clipboard::GpuiClipboard::new(cx);
            let document = self.document.read(cx);
            crate::clipboard::stage_cut(&clipboard, document, selection)
        };
        // Phase 2: the write must succeed before any deletion.
        let effect = match staged {
            Ok(None) => AppliedEffect::NothingChanged,
            Ok(Some((text, span))) => {
                let write = crate::clipboard::GpuiClipboard::new(cx)
                    .write_plain_text(text)
                    .map_err(BridgeError::from);
                match write {
                    Ok(()) => self.document.update(cx, |buffer, _| {
                        crate::clipboard::delete_staged_span(buffer, selection, span).map_or_else(
                            |error| AppliedEffect::Failed(error.to_string()),
                            AppliedEffect::Committed,
                        )
                    }),
                    Err(error) => AppliedEffect::Failed(error.to_string()),
                }
            }
            Err(error) => AppliedEffect::Failed(error.to_string()),
        };
        self.finish_effect(effect, cx);
        cx.notify();
    }

    /// Replaces the selection with clipboard plain text.
    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if self.reject_mutation_if_read_only("paste rejected", cx) {
            return;
        }
        let selection = self.state.selection;
        // Phase 1 (immutable): read the platform clipboard.
        let text = {
            let clipboard = crate::clipboard::GpuiClipboard::new(cx);
            clipboard.read_plain_text()
        };
        // Phase 2: apply through one transaction.
        let effect = self.document.update(cx, |buffer, _| {
            crate::clipboard::paste_text(buffer, selection, text).map_or_else(
                |error| AppliedEffect::Failed(error.to_string()),
                |outcome| match outcome {
                    Some(committed) => AppliedEffect::Committed(committed),
                    None => AppliedEffect::NothingChanged,
                },
            )
        });
        self.finish_effect(effect, cx);
        cx.notify();
    }

    // -- Step 6D: find / search -------------------------------------------

    /// Opens or closes the Find bar. Closing clears results and restores
    /// editor focus.
    pub fn set_find_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = open;
        if open {
            self.focus(window, cx);
        } else {
            self.search.clear();
            self.focus(window, cx);
        }
        cx.notify();
    }

    /// Reports whether the Find bar is open.
    #[must_use]
    pub const fn is_find_open(&self) -> bool {
        self.find_open
    }

    /// Updates the search needle and re-queries the committed snapshot.
    pub fn set_find_query(&mut self, needle: &str, cx: &mut Context<Self>) {
        self.find_query = SearchQuery::new(needle.to_string());
        if self.document.read(cx).composition().is_some() {
            return;
        }
        let snapshot = self.document.read(cx).snapshot();
        match self
            .search
            .prepare(&snapshot, &self.find_query, &SearchOptions::default())
        {
            Ok(SearchPreparation::Job(job)) => {
                let task = cx.background_executor().spawn(async move { job.run() });
                cx.spawn(async move |this, cx| {
                    let completion = task.await;
                    let _ = this.update(cx, |editor, cx| {
                        editor.search.accept(&completion);
                        cx.notify();
                    });
                })
                .detach();
            }
            Ok(SearchPreparation::Coalesced(_)) => {}
            Err(error) => self.state.record_error("search scheduling", error),
        }
        cx.notify();
    }

    /// The live search result set.
    #[must_use]
    pub fn search_result(&self) -> Option<&crate::search::SearchResultSet> {
        self.search.result()
    }

    /// Moves to the next match (wraps) and reveals it.
    pub fn find_next(&mut self, cx: &mut Context<Self>) {
        let Some(match_) = self.search.result_mut().and_then(|result| result.advance()) else {
            return;
        };
        self.reveal_offset(match_.start().get(), cx);
        cx.notify();
    }

    /// Moves to the previous match (wraps) and reveals it.
    pub fn find_previous(&mut self, cx: &mut Context<Self>) {
        let Some(match_) = self.search.result_mut().and_then(|result| result.retreat()) else {
            return;
        };
        self.reveal_offset(match_.start().get(), cx);
        cx.notify();
    }

    /// Selects the current match.
    pub fn select_current_match(&mut self, cx: &mut Context<Self>) {
        let Some(match_) = self.search.result().and_then(|result| result.current()) else {
            return;
        };
        let selection = Selection::new(
            umark_document::TextAnchor::before(match_.start()),
            umark_document::TextAnchor::after(match_.end()),
        );
        self.set_selection(selection, cx);
        self.reveal_offset(match_.start().get(), cx);
    }

    /// Replaces the current match through one transaction, then re-queries.
    pub fn replace_current_match(&mut self, replacement: &str, cx: &mut Context<Self>) {
        if self.reject_mutation_if_read_only("replace rejected", cx) {
            return;
        }
        let Some(match_) = self.search.result().and_then(|result| result.current()) else {
            return;
        };
        let selection = self.state.selection;
        let effect = self.document.update(cx, |buffer, _| {
            crate::search::replace_current(buffer, selection, match_.span(), replacement)
                .map_or_else(
                    |error| AppliedEffect::Failed(error.to_string()),
                    AppliedEffect::Committed,
                )
        });
        self.finish_effect(effect, cx);
        let needle = self.find_query.as_str().to_string();
        self.set_find_query(&needle, cx);
    }

    /// Scrolls the given UTF-8 byte offset into view.
    ///
    /// The primary jump is derived from the document's logical line index, so
    /// an Outline target does not need to exist in the bounded shaped-line
    /// cache. Invalid or non-boundary offsets are rejected and recorded.
    pub fn reveal_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        let (line_index, total_lines) = {
            let document = self.document.read(cx);
            match document.utf8_to_line(Utf8Offset::new(offset)) {
                Ok(line) => (line.get(), document.len_lines()),
                Err(error) => {
                    self.state.record_error("reveal offset", error);
                    cx.notify();
                    return;
                }
            }
        };
        let Some(bounds) = self.state.viewport_bounds else {
            return;
        };
        let scroll_offset = crate::layout::reveal_line_scroll(
            self.state.scroll_offset,
            line_index,
            total_lines,
            self.state.editor_line_height(),
            bounds.size.height,
        );
        self.set_vertical_scroll_offset(scroll_offset, cx);
    }

    /// Scrolls by whole pages; positive is down.
    pub fn page_scroll(&mut self, pages: f32, cx: &mut Context<Self>) {
        let total_lines = self.document.read(cx).len_lines();
        if let Some(bounds) = self.state.viewport_bounds {
            let content_width = self
                .state
                .last_layouts
                .iter()
                .map(|laid| laid.shaped.width())
                .fold(gpui::px(0.), |a: gpui::Pixels, b: gpui::Pixels| a.max(b));
            let mut viewport = crate::viewport::SourceEditorViewport::new(
                bounds.size.height,
                bounds.size.width,
                self.state.editor_line_height(),
            );
            viewport.vertical.offset = self.state.scroll_offset;
            viewport.scroll_pages(pages, total_lines, content_width);
            self.set_vertical_scroll_offset(viewport.vertical.offset, cx);
        }
        cx.notify();
    }

    /// Sets the interactive selection directly (mouse, keyboard, platform).
    pub fn set_selection(&mut self, selection: Selection, cx: &mut Context<Self>) {
        self.state.selection = selection;
        self.state.desired_visual_x = None;
        cx.emit(SourceEditorEvent::SelectionChanged { selection });
        cx.emit(SourceEditorEvent::RequestRevealSelection);
        cx.notify();
    }

    /// Adjusts the vertical scroll offset, clamped to the content.
    pub fn scroll_by(&mut self, delta: gpui::Pixels, total_lines: usize, cx: &mut Context<Self>) {
        let viewport_height = self
            .state
            .viewport_bounds
            .map_or(gpui::px(0.), |bounds| bounds.size.height);
        let scroll_offset = crate::layout::clamp_scroll(
            self.state.scroll_offset - delta,
            total_lines,
            self.state.editor_line_height(),
            viewport_height,
        );
        self.set_vertical_scroll_offset(scroll_offset, cx);
    }

    /// Re-clamps a provisional restore against the viewport used for this
    /// frame. The element invokes this before planning visible lines so a
    /// persisted bottom position cannot leave blank space after resize.
    pub(crate) fn reclamp_vertical_scroll_to_viewport(
        &mut self,
        total_lines: usize,
        viewport_height: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> bool {
        let clamped = crate::layout::clamp_scroll(
            self.state.scroll_offset,
            total_lines,
            self.state.editor_line_height(),
            viewport_height,
        );
        self.set_vertical_scroll_offset(clamped, cx)
    }

    fn set_vertical_scroll_offset(
        &mut self,
        scroll_offset: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = f32::from(scroll_offset);
        if !value.is_finite() {
            self.state.record_error(
                "vertical scrolling",
                "computed scroll offset was not finite",
            );
            cx.notify();
            return false;
        }
        let scroll_offset = gpui::px(value.max(0.0));
        if self.state.scroll_offset == scroll_offset {
            return false;
        }
        self.state.scroll_offset = scroll_offset;
        cx.emit(SourceEditorEvent::ScrollPositionChanged);
        cx.notify();
        true
    }

    fn horizontal_content_width(&self) -> gpui::Pixels {
        self.state.widest_shaped_line_width
    }

    fn set_horizontal_scroll_offset(
        &mut self,
        scroll_offset: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = f32::from(scroll_offset);
        if !value.is_finite() {
            self.state.record_error(
                "horizontal scrolling",
                "computed horizontal scroll offset was not finite",
            );
            cx.notify();
            return false;
        }
        let scroll_offset = gpui::px(value.max(0.0));
        if self.state.horizontal_scroll == scroll_offset {
            return false;
        }
        self.state.horizontal_scroll = scroll_offset;
        cx.emit(SourceEditorEvent::ScrollPositionChanged);
        cx.notify();
        true
    }

    pub(crate) fn reclamp_horizontal_scroll(
        &mut self,
        content_width: gpui::Pixels,
        viewport_width: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> bool {
        let clamped = crate::viewport::clamp_horizontal(
            self.state.horizontal_scroll,
            content_width,
            viewport_width,
        );
        self.set_horizontal_scroll_offset(clamped, cx)
    }

    /// Scrolls the selection into the visible viewport.
    pub fn reveal_selection(&mut self, cx: &mut Context<Self>) {
        let head = self.state.selection.head.offset.get();
        self.reveal_offset(head, cx);
    }

    /// Synchronizes interactive state after an external change to the shared
    /// document (another editor, undo from a menu, file load).
    pub fn sync_with_external_revision(&mut self, cx: &mut Context<Self>) {
        let (len_bytes, revision) = {
            let document = self.document.read(cx);
            (document.len_bytes(), document.revision())
        };
        let clamped = self.state.clamp_selection_to(len_bytes);
        self.invalidate_layout();
        self.state.last_layout_revision = revision;
        if clamped {
            cx.emit(SourceEditorEvent::SelectionChanged {
                selection: self.state.selection,
            });
        }
        cx.notify();
    }

    /// Rebinds editor-derived state after the shared document was reloaded.
    ///
    /// An external reload deliberately gives the `DocumentBuffer` a new
    /// document identity while retaining this editor entity. Syntax and search
    /// coordinators are identity-bound, so they must be recreated before new
    /// snapshots are scheduled. The caller supplies the document core's
    /// directional, UTF-8-boundary-safe selection suggestion.
    pub fn sync_after_document_reload(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let revision = self.document.read(cx).revision();
        self.state.selection = selection;
        self.state.desired_visual_x = None;
        self.drag_anchor = None;
        self.syntax = SyntaxCoordinator::new();
        self.search = SearchCoordinator::new();
        self.invalidate_layout();
        self.state.last_layout_revision = revision;
        self.state.clear_error();
        cx.emit(SourceEditorEvent::SelectionChanged { selection });
        cx.emit(SourceEditorEvent::RequestRevealSelection);
        self.schedule_highlight(cx);
        if self.find_open && !self.find_query.is_empty() {
            let needle = self.find_query.as_str().to_string();
            self.set_find_query(&needle, cx);
        }
        cx.notify();
    }

    /// Drops laid-out lines so the next frame replans against the current
    /// revision. Cached shaped lines are keyed by revision and evicted
    /// lazily; an explicit clear keeps memory bounded across large jumps.
    pub(crate) fn invalidate_layout(&mut self) {
        self.state.last_layouts.clear();
        self.state.layout_cache.clear();
        self.state.caret_bounds = None;
    }

    fn finish_effect(&mut self, effect: AppliedEffect, cx: &mut Context<Self>) {
        match effect {
            AppliedEffect::Committed(outcome) => {
                self.state.selection = outcome.selection_after;
                self.state.clear_error();
                self.invalidate_layout();
                self.state.last_layout_revision = outcome.revision_after;
                cx.emit(SourceEditorEvent::DocumentChanged {
                    revision: outcome.revision_after,
                });
                cx.emit(SourceEditorEvent::SelectionChanged {
                    selection: self.state.selection,
                });
                cx.emit(SourceEditorEvent::RequestRevealSelection);
                self.schedule_highlight(cx);
            }
            AppliedEffect::MarkedResolved(outcome) => {
                self.state.selection = outcome.selection_after;
                self.state.clear_error();
                self.invalidate_layout();
                self.state.last_layout_revision = outcome.revision_after;
                cx.emit(SourceEditorEvent::CompositionChanged);
            }
            AppliedEffect::IgnoredNoActiveComposition | AppliedEffect::NothingChanged => {
                self.state.clear_error();
                cx.emit(SourceEditorEvent::CompositionChanged);
            }
            AppliedEffect::Failed(message) => {
                self.state.last_error = Some(message);
            }
        }
    }

    /// Returns the document revision currently observed.
    #[must_use]
    pub fn observed_revision(&self, cx: &App) -> DocumentRevision {
        self.document.read(cx).revision()
    }

    fn on_mouse_down(
        &mut self,
        event: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus(window, cx);
        // During an active composition the platform drives the callback
        // order; moving the caret here would guess at commit semantics.
        if self.document.read(cx).composition().is_some() {
            return;
        }
        let Some(offset) = crate::element::clicked_offset(self, event.position) else {
            return;
        };
        let modifiers = event.modifiers;
        match event.click_count {
            2 => {
                self.select_word_at(offset, cx);
            }
            3 => {
                self.select_line_at(offset, cx);
            }
            _ if modifiers.shift => {
                let selection = Selection::new(self.state.selection.anchor, {
                    umark_document::TextAnchor::after(offset)
                });
                self.set_selection(selection, cx);
            }
            _ => {
                self.drag_anchor = Some(offset.get());
                let selection = Selection::collapsed_at(offset, AnchorBias::After);
                self.set_selection(selection, cx);
            }
        }
    }

    fn on_mouse_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(anchor) = self.drag_anchor else {
            return;
        };
        if !event
            .pressed_button
            .is_some_and(|button| button == MouseButton::Left)
        {
            return;
        }
        let Some(offset) = crate::element::clicked_offset(self, event.position) else {
            return;
        };
        let selection = Selection::new(
            umark_document::TextAnchor::before(Utf8Offset::new(anchor)),
            umark_document::TextAnchor::after(offset),
        );
        self.state.selection = selection;
        self.autoscroll_toward(event.position, cx);
        cx.emit(SourceEditorEvent::SelectionChanged {
            selection: self.state.selection,
        });
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &gpui::MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag_anchor = None;
    }

    fn autoscroll_toward(&mut self, position: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(bounds) = self.state.viewport_bounds else {
            return;
        };
        let total_lines = self.document.read(cx).len_lines();
        let local_y = position.y - bounds.origin.y;
        let edge = self.state.editor_line_height();
        if local_y < gpui::Pixels::ZERO {
            self.scroll_by(edge, total_lines, cx);
        } else if local_y > bounds.size.height {
            self.scroll_by(-edge, total_lines, cx);
        }
    }

    fn select_word_at(&mut self, offset: Utf8Offset, cx: &mut Context<Self>) {
        let snapshot = self.document.read(cx).snapshot();
        let engine = GraphemeEngine::new(&snapshot);
        match engine.word_span_at(offset) {
            Ok(span) => {
                let selection = Selection::new(
                    umark_document::TextAnchor::before(span.start()),
                    umark_document::TextAnchor::after(span.end()),
                );
                self.set_selection(selection, cx);
            }
            Err(error) => {
                self.state.record_error("word selection", error);
                cx.notify();
            }
        }
    }

    fn select_line_at(&mut self, offset: Utf8Offset, cx: &mut Context<Self>) {
        let snapshot = self.document.read(cx).snapshot();
        match snapshot
            .utf8_to_line(offset)
            .and_then(|line| snapshot.line_content_span(line).map(|span| (line, span)))
        {
            Ok((_, span)) => {
                let selection = Selection::new(
                    umark_document::TextAnchor::before(span.start()),
                    umark_document::TextAnchor::after(span.end()),
                );
                self.set_selection(selection, cx);
            }
            Err(error) => {
                self.state.record_error("line selection", error);
                cx.notify();
            }
        }
    }

    fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let total_lines = self.document.read(cx).len_lines();
        let delta = event.delta.pixel_delta(window.line_height());
        if delta.x != gpui::Pixels::ZERO {
            self.scroll_horizontally_by(delta.x, cx);
        }
        self.scroll_by(delta.y, total_lines, cx);
    }

    fn scroll_horizontally_by(&mut self, delta: gpui::Pixels, cx: &mut Context<Self>) {
        let Some(geometry) = self.state.viewport_geometry else {
            return;
        };
        let clamped = crate::viewport::clamp_horizontal(
            self.state.horizontal_scroll - delta,
            self.horizontal_content_width(),
            geometry.available_text_width(),
        );
        self.set_horizontal_scroll_offset(clamped, cx);
    }

    pub(crate) fn on_undo_action(
        &mut self,
        _: &crate::actions::SourceEditorUndo,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.perform_undo(cx);
    }

    pub(crate) fn on_redo_action(
        &mut self,
        _: &crate::actions::SourceEditorRedo,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.perform_redo(cx);
    }

    pub(crate) fn on_movement_action<A: 'static + std::fmt::Debug>(
        &mut self,
        _: &A,
        direction: MoveDirection,
        extend: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_caret(direction, extend, cx);
    }

    pub(crate) fn on_select_all_action(
        &mut self,
        _: &crate::actions::SourceEditorSelectAll,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_all(cx);
    }

    pub(crate) fn on_backspace_action(
        &mut self,
        _: &crate::actions::SourceEditorBackspace,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.backspace(cx);
    }

    pub(crate) fn on_delete_forward_action(
        &mut self,
        _: &crate::actions::SourceEditorDeleteForward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.delete_forward(cx);
    }

    pub(crate) fn on_copy_action(
        &mut self,
        _: &crate::actions::SourceEditorCopy,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy(cx);
    }

    pub(crate) fn on_cut_action(
        &mut self,
        _: &crate::actions::SourceEditorCut,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cut(cx);
    }

    pub(crate) fn on_paste_action(
        &mut self,
        _: &crate::actions::SourceEditorPaste,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste(cx);
    }
}

/// Measures visual x from the painted frame's laid-out lines.
struct EditorVisualXProvider {
    layouts: Vec<crate::editor_state::LaidOutLine>,
}

impl VisualXProvider for EditorVisualXProvider {
    fn x_for_offset(
        &self,
        line: umark_document::LineIndex,
        offset: Utf8Offset,
    ) -> Option<gpui::Pixels> {
        let laid = self
            .layouts
            .iter()
            .find(|laid| laid.line_index == line.get())?;
        let local = offset.get().saturating_sub(laid.content_start_utf8);
        let content_len = laid.content_end_utf8 - laid.content_start_utf8;
        Some(
            crate::selection_geometry::TEXT_INSET_X
                + laid.shaped.x_for_index(local.min(content_len)),
        )
    }

    fn offset_for_x(&self, line: umark_document::LineIndex, x: gpui::Pixels) -> Option<Utf8Offset> {
        let laid = self
            .layouts
            .iter()
            .find(|laid| laid.line_index == line.get())?;
        let content_len = laid.content_end_utf8 - laid.content_start_utf8;
        let local = crate::selection_geometry::index_for_x(
            &laid.shaped,
            x - crate::selection_geometry::TEXT_INSET_X,
            content_len,
        );
        Some(Utf8Offset::new(laid.content_start_utf8 + local))
    }
}

impl Render for SourceEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus_handle = self.state.focus_handle.clone();
        let read_only = self.state.read_only;
        div()
            .id("umark-source-editor")
            .key_context(crate::actions::KEY_CONTEXT)
            .track_focus(&focus_handle)
            .role(gpui::accesskit::Role::TextInput)
            .aria_label("Umark source editor")
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            // Omitting these listeners (instead of installing no-op handlers)
            // makes native menu validation report mutation commands disabled.
            .when(!read_only, |this| {
                this.on_action(cx.listener(Self::on_undo_action))
                    .on_action(cx.listener(Self::on_redo_action))
                    .on_action(cx.listener(Self::on_backspace_action))
                    .on_action(cx.listener(Self::on_delete_forward_action))
                    .on_action(cx.listener(Self::on_cut_action))
                    .on_action(cx.listener(Self::on_paste_action))
            })
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorMoveLeft, w, cx| {
                    this.on_movement_action(&(), MoveDirection::Left, false, w, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveLeftExtend, w, cx| {
                    this.on_movement_action(&(), MoveDirection::Left, true, w, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorMoveRight, w, cx| {
                    this.on_movement_action(&(), MoveDirection::Right, false, w, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveRightExtend, w, cx| {
                    this.on_movement_action(&(), MoveDirection::Right, true, w, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorMoveUp, w, cx| {
                    this.on_movement_action(&(), MoveDirection::Up, false, w, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveUpExtend, w, cx| {
                    this.on_movement_action(&(), MoveDirection::Up, true, w, cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorMoveDown, w, cx| {
                    this.on_movement_action(&(), MoveDirection::Down, false, w, cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveDownExtend, w, cx| {
                    this.on_movement_action(&(), MoveDirection::Down, true, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveToLineStart, w, cx| {
                    this.on_movement_action(&(), MoveDirection::LineStart, false, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveToLineStartExtend, w, cx| {
                    this.on_movement_action(&(), MoveDirection::LineStart, true, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveToLineEnd, w, cx| {
                    this.on_movement_action(&(), MoveDirection::LineEnd, false, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveToLineEndExtend, w, cx| {
                    this.on_movement_action(&(), MoveDirection::LineEnd, true, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveToDocumentStart, w, cx| {
                    this.on_movement_action(&(), MoveDirection::DocumentStart, false, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveToDocumentEnd, w, cx| {
                    this.on_movement_action(&(), MoveDirection::DocumentEnd, false, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveWordLeft, w, cx| {
                    this.on_movement_action(&(), MoveDirection::WordLeft, false, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveWordLeftExtend, w, cx| {
                    this.on_movement_action(&(), MoveDirection::WordLeft, true, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveWordRight, w, cx| {
                    this.on_movement_action(&(), MoveDirection::WordRight, false, w, cx);
                },
            ))
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorMoveWordRightExtend, w, cx| {
                    this.on_movement_action(&(), MoveDirection::WordRight, true, w, cx);
                },
            ))
            .on_action(cx.listener(Self::on_select_all_action))
            .on_action(cx.listener(Self::on_copy_action))
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorFindOpen, w, cx| {
                    this.set_find_open(true, w, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorFindClose, w, cx| {
                    this.set_find_open(false, w, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorFindNext, _, cx| {
                    this.find_next(cx);
                    this.select_current_match(cx);
                }),
            )
            .on_action(cx.listener(
                |this, _: &crate::actions::SourceEditorFindPrevious, _, cx| {
                    this.find_previous(cx);
                    this.select_current_match(cx);
                },
            ))
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorPageDown, _, cx| {
                    this.page_scroll(1.0, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::SourceEditorPageUp, _, cx| {
                    this.page_scroll(-1.0, cx);
                }),
            )
            .size_full()
            .child(crate::element::SourceEditorElement::new(cx.entity()))
    }
}
