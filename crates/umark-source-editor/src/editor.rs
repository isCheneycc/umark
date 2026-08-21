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
    App, Context, CursorStyle, Entity, FocusHandle, Focusable, MouseButton, Render,
    ScrollWheelEvent, Styled as _, Subscription, Window, div, prelude::*,
};

use umark_document::{
    AnchorBias, DocumentBuffer, DocumentRevision, HistoryDirection, Selection, Utf8Offset,
};
use umark_theme::UmarkTheme;

use crate::buffer_bridge::{self, BridgeOutcome};
use crate::editor_state::SourceEditorState;
use crate::events::SourceEditorEvent;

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
        let focus_handle = cx.focus_handle();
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

        Self {
            document,
            state,
            _subscriptions: [focus_subscription, blur_subscription],
        }
    }

    /// Returns the shared document entity.
    #[must_use]
    pub fn document(&self) -> &Entity<DocumentBuffer> {
        &self.document
    }

    /// Read access to interactive state for the element and input handler.
    pub(crate) fn state_ref(&self) -> &SourceEditorState {
        &self.state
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

    /// Moves focus into the editor.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.focus_handle.focus(window, cx);
        cx.notify();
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
        if self.state.read_only {
            self.state
                .record_error("edit rejected", "editor is read-only");
            cx.notify();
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
        if self.state.read_only && !new_text.is_empty() {
            self.state
                .record_error("marked update rejected", "editor is read-only");
            cx.notify();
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
        self.state.scroll_offset = crate::layout::clamp_scroll(
            self.state.scroll_offset - delta,
            total_lines,
            self.state.editor_line_height(),
            viewport_height,
        );
        cx.notify();
    }

    /// Scrolls the selection into the visible viewport.
    pub fn reveal_selection(&mut self, cx: &mut Context<Self>) {
        let Some(bounds) = self.state.viewport_bounds else {
            return;
        };
        let head = self.state.selection.head.offset.get();
        let layouts = &self.state.last_layouts;
        let Some(line) = crate::selection_geometry::find_layout_for_offset(layouts, head) else {
            return;
        };
        let viewport_height = bounds.size.height;
        let line_top = line.origin.y - bounds.origin.y;
        let line_bottom = line_top + line.line_height;
        if line_top < gpui::Pixels::ZERO {
            self.state.scroll_offset -= line_top;
        } else if line_bottom > viewport_height {
            self.state.scroll_offset += line_bottom - viewport_height;
        }
        cx.notify();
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
        if let Some(offset) = crate::element::clicked_offset(self, event.position) {
            let selection = Selection::collapsed_at(offset, AnchorBias::After);
            self.set_selection(selection, cx);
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
        self.scroll_by(delta.y, total_lines, cx);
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
}

impl Render for SourceEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus_handle = self.state.focus_handle.clone();
        div()
            .id("umark-source-editor")
            .key_context(crate::actions::KEY_CONTEXT)
            .track_focus(&focus_handle)
            .role(gpui::accesskit::Role::TextInput)
            .aria_label("Umark source editor")
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .on_action(cx.listener(Self::on_undo_action))
            .on_action(cx.listener(Self::on_redo_action))
            .size_full()
            .child(crate::element::SourceEditorElement::new(cx.entity()))
    }
}
