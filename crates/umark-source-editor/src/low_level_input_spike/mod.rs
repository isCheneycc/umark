//! Technical validation code for M0 Steps 3C-1 through 3C-2B.
//!
//! This is not the formal `DocumentBuffer` and not the formal Source Editor.

mod buffer;
mod composition;
mod element;
mod geometry;
mod input_handler;
mod offset;
mod selection;
mod trace;
mod transaction;
mod undo;

use std::{cell::RefCell, fmt};

use gpui::{
    App, Bounds, Context, FocusHandle, Focusable, KeyBinding, KeystrokeEvent, Pixels,
    ScrollWheelEvent, Subscription, Window, actions, px,
};

use self::{
    buffer::{SpikeBuffer, SpikeBufferError},
    element::visual_line_ranges,
    geometry::{clamp_scroll, maximum_scroll},
    offset::{Utf8Offset, Utf8Range},
    selection::SpikeSelection,
    trace::{ImeTrace, ImeTraceEventKind, ImeTracePayload, ImeTraceSnapshot},
    transaction::SpikeEditKind,
};

pub const KEY_CONTEXT: &str = "UmarkLowLevelInputSpike";
const EDITOR_VIEWPORT_HEIGHT: Pixels = px(220.);

actions!(
    umark_spike,
    [
        UmarkSpikeUndo,
        UmarkSpikeRedo,
        UmarkSpikeMoveLeft,
        UmarkSpikeMoveRight,
        UmarkSpikeMoveUp,
        UmarkSpikeMoveDown,
        UmarkSpikeBackspace,
        UmarkSpikeDeleteForward,
    ]
);

pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-z", UmarkSpikeUndo, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-z", UmarkSpikeRedo, Some(KEY_CONTEXT)),
        KeyBinding::new("left", UmarkSpikeMoveLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("right", UmarkSpikeMoveRight, Some(KEY_CONTEXT)),
        KeyBinding::new("up", UmarkSpikeMoveUp, Some(KEY_CONTEXT)),
        KeyBinding::new("down", UmarkSpikeMoveDown, Some(KEY_CONTEXT)),
        KeyBinding::new("backspace", UmarkSpikeBackspace, Some(KEY_CONTEXT)),
        KeyBinding::new("delete", UmarkSpikeDeleteForward, Some(KEY_CONTEXT)),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionSource {
    Keyboard,
    Button,
    Menu,
    Programmatic,
}

impl fmt::Display for ActionSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Keyboard => "keyboard",
            Self::Button => "button",
            Self::Menu => "menu",
            Self::Programmatic => "programmatic",
        };
        formatter.write_str(name)
    }
}

#[derive(Clone)]
pub struct LowLevelInputDiagnostics {
    pub focused: bool,
    pub text_utf8_bytes: usize,
    pub text_utf16_units: usize,
    pub revision: u64,
    pub selection_utf8: String,
    pub selection_utf16: String,
    pub marked_utf8: String,
    pub marked_utf16: String,
    pub composition_active: bool,
    pub composition_state: String,
    pub last_input_callback: String,
    pub last_replacement_range: String,
    pub last_replacement_length: usize,
    pub last_transaction_id: String,
    pub undo_stack: usize,
    pub redo_stack: usize,
    pub caret_bounds: String,
    pub scroll_offset: String,
    pub trace_event_count: usize,
    pub last_action_source: String,
    pub last_action: String,
    pub selection_before_action: String,
    pub selection_after_action: String,
    pub last_error: String,
    pub recent_events: Vec<String>,
}

#[derive(Clone)]
pub(super) struct StoredLineLayout {
    pub range: Utf8Range,
    pub line: gpui::ShapedLine,
    pub origin: gpui::Point<Pixels>,
    pub line_height: Pixels,
}

pub struct LowLevelInputSpike {
    pub(super) focus_handle: FocusHandle,
    pub(super) buffer: SpikeBuffer,
    pub(super) last_layout: Vec<StoredLineLayout>,
    pub(super) last_bounds: Option<gpui::Bounds<Pixels>>,
    pub(super) last_caret_bounds: Option<gpui::Bounds<Pixels>>,
    pub(super) last_ime_requested_range: Option<Utf8Range>,
    pub(super) scroll_offset: Pixels,
    pub(super) viewport_height: Pixels,
    pub(super) content_height: Pixels,
    trace: RefCell<ImeTrace>,
    last_action_source: Option<ActionSource>,
    last_action: Option<SpikeEditKind>,
    selection_before_action: Option<SpikeSelection>,
    selection_after_action: Option<SpikeSelection>,
    last_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl LowLevelInputSpike {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus_in(&focus_handle, window, |this, _, cx| {
                this.record_focus_event(ImeTraceEventKind::FocusGained);
                cx.notify();
            }),
            cx.on_focus_out(&focus_handle, window, |this, _, _, cx| {
                this.record_focus_event(ImeTraceEventKind::FocusLost);
                cx.notify();
            }),
        ];
        let initial_text = initial_text();
        Self {
            focus_handle,
            buffer: SpikeBuffer::new_at_start(&initial_text),
            last_layout: Vec::new(),
            last_bounds: None,
            last_caret_bounds: None,
            last_ime_requested_range: None,
            scroll_offset: px(0.),
            viewport_height: EDITOR_VIEWPORT_HEIGHT,
            content_height: px(0.),
            trace: RefCell::new(ImeTrace::default()),
            last_action_source: None,
            last_action: None,
            selection_before_action: None,
            selection_after_action: None,
            last_error: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn diagnostics(&self, window: &Window) -> LowLevelInputDiagnostics {
        let selection_utf8 = format_selection(self.buffer.selection());
        let selection_utf16 = self.buffer.selection_utf16().map_or_else(
            |error| format!("Error: {error}"),
            |(range, reversed)| {
                format!(
                    "{}..{}{}",
                    range.start.get(),
                    range.end.get(),
                    if reversed { " (reversed)" } else { "" }
                )
            },
        );
        let marked_utf8 = format_optional_range(self.buffer.marked_range());
        let marked_utf16 = self.buffer.marked_range_utf16().map_or_else(
            |error| format!("Error: {error}"),
            |range| {
                range.map_or_else(
                    || "None".to_string(),
                    |range| format!("{}..{}", range.start.get(), range.end.get()),
                )
            },
        );

        let trace = self.trace.borrow();
        let last_trace = trace.last();
        LowLevelInputDiagnostics {
            focused: self.focus_handle.is_focused(window),
            text_utf8_bytes: self.buffer.text().len(),
            text_utf16_units: self.buffer.utf16_units(),
            revision: self.buffer.revision(),
            selection_utf8,
            selection_utf16,
            marked_utf8,
            marked_utf16,
            composition_active: self.buffer.composition_active(),
            composition_state: self.buffer.composition_phase().label().to_string(),
            last_input_callback: last_trace.map_or_else(
                || "None".to_string(),
                |event| event.kind.label().to_string(),
            ),
            last_replacement_range: last_trace.map_or_else(
                || "None".to_string(),
                |event| {
                    self.range_label(
                        event.payload.requested_utf16_range.as_ref(),
                        event.payload.resolved_utf8_range,
                    )
                },
            ),
            last_replacement_length: last_trace
                .map_or(0, |event| event.payload.replacement_utf8_bytes),
            last_transaction_id: self
                .buffer
                .last_transaction_id()
                .map_or_else(|| "None".to_string(), |id| id.to_string()),
            undo_stack: self.buffer.undo_len(),
            redo_stack: self.buffer.redo_len(),
            caret_bounds: self.last_caret_bounds.map_or_else(
                || "Not laid out".to_string(),
                |bounds| {
                    format!(
                        "x={:.1}, y={:.1}, w={:.1}, h={:.1}",
                        f32::from(bounds.origin.x),
                        f32::from(bounds.origin.y),
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height)
                    )
                },
            ),
            scroll_offset: format!(
                "{:.1} / {:.1} px",
                f32::from(self.scroll_offset),
                f32::from(self.maximum_scroll())
            ),
            trace_event_count: trace.len(),
            last_action_source: self
                .last_action_source
                .map_or_else(|| "None".to_string(), |source| source.to_string()),
            last_action: self
                .last_action
                .map_or_else(|| "None".to_string(), |action| action.to_string()),
            selection_before_action: self
                .selection_before_action
                .map_or_else(|| "None".to_string(), format_selection),
            selection_after_action: self
                .selection_after_action
                .map_or_else(|| "None".to_string(), format_selection),
            last_error: self
                .last_error
                .clone()
                .unwrap_or_else(|| "None".to_string()),
            recent_events: trace.display_rows(),
        }
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub fn reset(&mut self, cx: &mut Context<Self>) -> bool {
        if self.buffer.composition_active()
            && let Err(error) = self.buffer.cancel_composition()
        {
            self.record_error("reset scenario composition restore", error);
            cx.notify();
            return false;
        }
        let initial_text = initial_text();
        self.buffer.reset_at_start(&initial_text);
        self.trace.borrow_mut().clear();
        self.scroll_offset = px(0.);
        self.last_ime_requested_range = None;
        self.last_action_source = None;
        self.last_action = None;
        self.selection_before_action = None;
        self.selection_after_action = None;
        self.last_error = None;
        cx.notify();
        true
    }

    pub fn clear_trace(&mut self, cx: &mut Context<Self>) {
        self.trace.borrow_mut().clear();
        cx.notify();
    }

    pub fn trace_json(&self) -> String {
        self.trace.borrow().as_json()
    }

    pub fn select_first_three_bytes(&mut self, cx: &mut Context<Self>) {
        self.apply_selection(SpikeSelection::new(
            Utf8Offset::new(0),
            Utf8Offset::new(3.min(self.buffer.text().len())),
        ));
        cx.notify();
    }

    pub fn select_first_english(&mut self, cx: &mut Context<Self>) {
        if let Some(start) = self.buffer.text().find("English") {
            self.apply_selection(SpikeSelection::new(
                Utf8Offset::new(start),
                Utf8Offset::new(start + "English".len()),
            ));
        }
        cx.notify();
    }

    pub fn move_caret_start(&mut self, cx: &mut Context<Self>) {
        self.apply_selection(SpikeSelection::collapsed(Utf8Offset::new(0)));
        cx.notify();
    }

    pub fn move_caret_middle(&mut self, cx: &mut Context<Self>) {
        let mut middle = self.buffer.text().len() / 2;
        while !self.buffer.text().is_char_boundary(middle) {
            middle = middle.saturating_sub(1);
        }
        self.apply_selection(SpikeSelection::collapsed(Utf8Offset::new(middle)));
        cx.notify();
    }

    pub fn move_caret_end(&mut self, cx: &mut Context<Self>) {
        self.apply_selection(SpikeSelection::collapsed(Utf8Offset::new(
            self.buffer.text().len(),
        )));
        cx.notify();
    }

    pub fn go_to_first_line(&mut self, cx: &mut Context<Self>) {
        self.go_to_line(0, ScrollTarget::Top, cx);
    }

    pub fn go_to_middle_line(&mut self, cx: &mut Context<Self>) {
        let line_count = visual_line_ranges(self.buffer.text()).len();
        self.go_to_line(line_count / 2, ScrollTarget::Middle, cx);
    }

    pub fn go_to_last_line(&mut self, cx: &mut Context<Self>) {
        let line_count = visual_line_ranges(self.buffer.text()).len();
        self.go_to_line(line_count.saturating_sub(1), ScrollTarget::Bottom, cx);
    }

    pub fn scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.set_scroll_offset(px(0.));
        cx.notify();
    }

    pub fn scroll_to_middle(&mut self, cx: &mut Context<Self>) {
        self.set_scroll_offset(self.maximum_scroll() / 2.);
        cx.notify();
    }

    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.set_scroll_offset(self.maximum_scroll());
        cx.notify();
    }

    pub fn on_scroll_wheel(
        &mut self,
        event: &ScrollWheelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta = event.delta.pixel_delta(window.line_height());
        let previous = self.scroll_offset;
        self.set_scroll_offset(previous - delta.y);
        if self.scroll_offset != previous {
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub fn perform_undo(&mut self, source: ActionSource, cx: &mut Context<Self>) {
        self.perform_history_action(source, SpikeEditKind::Undo);
        cx.notify();
    }

    pub fn perform_redo(&mut self, source: ActionSource, cx: &mut Context<Self>) {
        self.perform_history_action(source, SpikeEditKind::Redo);
        cx.notify();
    }

    pub fn perform_navigation(&mut self, action: SpikeNavigationAction, cx: &mut Context<Self>) {
        self.last_ime_requested_range = None;
        let result = match action {
            SpikeNavigationAction::Left => self.buffer.move_left(),
            SpikeNavigationAction::Right => self.buffer.move_right(),
            SpikeNavigationAction::Up => self.buffer.move_vertical(-1),
            SpikeNavigationAction::Down => self.buffer.move_vertical(1),
            SpikeNavigationAction::Backspace => self.buffer.backspace().map(|_| ()),
            SpikeNavigationAction::DeleteForward => self.buffer.delete_forward().map(|_| ()),
        };
        if let Err(error) = result {
            self.record_error(action.label(), error);
        } else {
            self.last_error = None;
        }
        cx.notify();
    }

    pub fn note_resolved_keystroke(&mut self, event: &KeystrokeEvent, cx: &mut Context<Self>) {
        let action = event.action.as_ref();
        if action.is_some_and(|action| action.as_any().is::<UmarkSpikeUndo>()) {
            self.last_action_source = Some(ActionSource::Keyboard);
            self.last_action = Some(SpikeEditKind::Undo);
            self.trace
                .borrow_mut()
                .resolve_latest_action_source(ImeTraceEventKind::Undo, "keyboard");
        } else if action.is_some_and(|action| action.as_any().is::<UmarkSpikeRedo>()) {
            self.last_action_source = Some(ActionSource::Keyboard);
            self.last_action = Some(SpikeEditKind::Redo);
            self.trace
                .borrow_mut()
                .resolve_latest_action_source(ImeTraceEventKind::Redo, "keyboard");
        }
        cx.notify();
    }

    pub(super) fn trace_snapshot(&self) -> ImeTraceSnapshot {
        let selection_utf16 = self.buffer.selection_utf16().map_or_else(
            |error| format!("Error: {error}"),
            |(range, reversed)| {
                format!(
                    "{}..{}{}",
                    range.start.get(),
                    range.end.get(),
                    if reversed { " (reversed)" } else { "" }
                )
            },
        );
        let marked_utf16 = self.buffer.marked_range_utf16().map_or_else(
            |error| format!("Error: {error}"),
            |range| {
                range.map_or_else(
                    || "None".to_string(),
                    |range| format!("{}..{}", range.start.get(), range.end.get()),
                )
            },
        );
        ImeTraceSnapshot {
            composition_state: self.buffer.composition_phase().label().to_string(),
            selection_utf8: format_selection(self.buffer.selection()),
            selection_utf16,
            marked_utf8: format_optional_range(self.buffer.marked_range()),
            marked_utf16,
            undo_stack: self.buffer.undo_len(),
            redo_stack: self.buffer.redo_len(),
        }
    }

    pub(super) fn record_trace(
        &self,
        kind: ImeTraceEventKind,
        before: ImeTraceSnapshot,
        mut payload: ImeTracePayload,
    ) {
        if payload.caret_bounds.is_none() {
            payload.caret_bounds = self.last_caret_bounds;
        }
        let after = self.trace_snapshot();
        self.trace.borrow_mut().push(kind, before, after, payload);
    }

    fn record_focus_event(&self, kind: ImeTraceEventKind) {
        let snapshot = self.trace_snapshot();
        self.trace.borrow_mut().push(
            kind,
            snapshot.clone(),
            snapshot,
            ImeTracePayload {
                caret_bounds: self.last_caret_bounds,
                ..ImeTracePayload::default()
            },
        );
    }

    pub(super) fn record_error(&mut self, context: &str, error: SpikeBufferError) {
        let message = format!("{context}: {error}");
        eprintln!("Umark low-level input Spike error: {message}");
        self.last_error = Some(message);
    }

    pub(super) fn caret_for_point(&self, point: gpui::Point<Pixels>) -> Option<Utf8Offset> {
        let layout = self.last_layout.iter().min_by_key(|layout| {
            let center = layout.origin.y + layout.line_height / 2.;
            ((f32::from(center) - f32::from(point.y)).abs() * 100.) as i64
        })?;
        let local = layout.line.closest_index_for_x(point.x - layout.origin.x);
        Some(Utf8Offset::new(layout.range.start.get() + local))
    }

    pub(super) fn update_layout_metrics(
        &mut self,
        bounds: Bounds<Pixels>,
        line_count: usize,
        line_height: Pixels,
    ) {
        self.last_bounds = Some(bounds);
        self.viewport_height = bounds.size.height;
        self.content_height = line_height * line_count as f32;
        self.set_scroll_offset(self.scroll_offset);
    }

    fn go_to_line(&mut self, line_index: usize, target: ScrollTarget, cx: &mut Context<Self>) {
        let ranges = visual_line_ranges(self.buffer.text());
        let Some(range) = ranges.get(line_index).copied() else {
            return;
        };
        self.apply_selection(SpikeSelection::collapsed(range.start));
        let line_height = self
            .last_layout
            .first()
            .map_or(px(20.), |layout| layout.line_height);
        let line_top = line_height * line_index as f32;
        let requested = match target {
            ScrollTarget::Top => line_top,
            ScrollTarget::Middle => line_top - self.viewport_height / 2. + line_height / 2.,
            ScrollTarget::Bottom => line_top - self.viewport_height + line_height,
        };
        self.set_scroll_offset(requested);
        cx.notify();
    }

    fn maximum_scroll(&self) -> Pixels {
        if self.content_height > px(0.) {
            return (self.content_height - self.viewport_height).max(px(0.));
        }
        let line_height = self
            .last_layout
            .first()
            .map_or(px(20.), |layout| layout.line_height);
        let line_count = visual_line_ranges(self.buffer.text()).len();
        maximum_scroll(line_count, line_height, self.viewport_height)
    }

    fn set_scroll_offset(&mut self, requested: Pixels) {
        if self.content_height > px(0.) {
            self.scroll_offset = requested.clamp(px(0.), self.maximum_scroll());
            return;
        }
        let line_height = self
            .last_layout
            .first()
            .map_or(px(20.), |layout| layout.line_height);
        let line_count = visual_line_ranges(self.buffer.text()).len();
        self.scroll_offset = clamp_scroll(requested, line_count, line_height, self.viewport_height);
    }

    fn perform_history_action(&mut self, source: ActionSource, action: SpikeEditKind) {
        self.last_ime_requested_range = None;
        let selection_before = self.buffer.selection();
        let trace_before = self.trace_snapshot();
        let result = match action {
            SpikeEditKind::Undo => self.buffer.undo(),
            SpikeEditKind::Redo => self.buffer.redo(),
            _ => return,
        };
        self.last_action_source = Some(source);
        self.last_action = Some(action);
        self.selection_before_action = Some(selection_before);
        self.selection_after_action = Some(self.buffer.selection());
        let note = match result {
            Ok(Some(transaction)) => {
                self.last_error = None;
                format!("source={source}; transaction_id={}", transaction.id)
            }
            Ok(None) => {
                self.last_error = None;
                format!("source={source}; no transaction available")
            }
            Err(error) => {
                let message = error.to_string();
                self.record_error(&action.to_string(), error);
                format!("source={source}; error={message}")
            }
        };
        let kind = match action {
            SpikeEditKind::Undo => ImeTraceEventKind::Undo,
            SpikeEditKind::Redo => ImeTraceEventKind::Redo,
            _ => return,
        };
        self.record_trace(
            kind,
            trace_before,
            ImeTracePayload {
                note: Some(note),
                ..ImeTracePayload::default()
            },
        );
    }

    fn apply_selection(&mut self, selection: SpikeSelection) {
        self.last_ime_requested_range = None;
        let before = self.trace_snapshot();
        let mut payload = ImeTracePayload {
            resolved_utf8_range: Some(selection.ordered_range()),
            note: Some("Umark test-control selection update".to_string()),
            ..ImeTracePayload::default()
        };
        if let Err(error) = self.buffer.set_selection(selection) {
            payload.note = Some(format!("Umark test-control selection rejected: {error}"));
            self.record_error("set selection", error);
        } else {
            self.last_error = None;
        }
        self.record_trace(ImeTraceEventKind::SelectionUpdated, before, payload);
    }

    pub(super) fn range_label(
        &self,
        requested: Option<&std::ops::Range<usize>>,
        resolved: Option<Utf8Range>,
    ) -> String {
        let requested = requested.map_or_else(
            || "implicit UTF-16".to_string(),
            |range| format!("{}..{} UTF-16", range.start, range.end),
        );
        resolved.map_or(requested.clone(), |range| {
            format!(
                "{requested} -> {}..{} UTF-8",
                range.start.get(),
                range.end.get()
            )
        })
    }
}

impl Focusable for LowLevelInputSpike {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[derive(Clone, Copy)]
pub enum SpikeNavigationAction {
    Left,
    Right,
    Up,
    Down,
    Backspace,
    DeleteForward,
}

impl SpikeNavigationAction {
    fn label(self) -> &'static str {
        match self {
            Self::Left => "move left",
            Self::Right => "move right",
            Self::Up => "move up",
            Self::Down => "move down",
            Self::Backspace => "backspace",
            Self::DeleteForward => "delete forward",
        }
    }
}

#[derive(Clone, Copy)]
enum ScrollTarget {
    Top,
    Middle,
    Bottom,
}

fn initial_text() -> String {
    let mut text = String::new();
    for line in 1..=30 {
        if line > 1 {
            text.push('\n');
        }
        text.push_str(&format!("Line {line:02} — English 中文 input test"));
    }
    text
}

fn format_selection(selection: SpikeSelection) -> String {
    format!(
        "{}..{}{}",
        selection.ordered_range().start.get(),
        selection.ordered_range().end.get(),
        if selection.is_reversed() {
            " (reversed)"
        } else {
            ""
        }
    )
}

fn format_optional_range(range: Option<Utf8Range>) -> String {
    range.map_or_else(
        || "None".to_string(),
        |range| format!("{}..{}", range.start.get(), range.end.get()),
    )
}
