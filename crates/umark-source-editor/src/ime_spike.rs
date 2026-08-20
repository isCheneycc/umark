use std::ops::Range;

use gpui::{
    App, AppContext as _, Context, Entity, EntityInputHandler as _, Focusable as _, KeystrokeEvent,
    Subscription, Window,
};
use gpui_component::input::{EditorState, InputEvent, Redo, Undo};

pub const INITIAL_TEXT: &str = "English input test\n中文输入测试\nEmoji input test";

#[derive(Clone)]
pub struct ImeDiagnostics {
    pub editor_focused: bool,
    pub window_active: bool,
    pub active_focus_path: String,
    pub text_bytes: usize,
    pub text_chars: usize,
    pub selection: Range<usize>,
    pub cursor: usize,
    pub cursor_line: u32,
    pub cursor_character: u32,
    pub composition_state: &'static str,
    pub marked_range: Option<Range<usize>>,
    pub last_composition_event: String,
    pub last_input_event: String,
    pub last_edit: String,
    pub replacement_length: String,
    pub text_revision: u64,
    pub change_event_count: u64,
    pub input_rule_eligibility: &'static str,
    pub caret_bounds: String,
    pub last_dispatched_action: String,
    pub last_shortcut_context: String,
    pub undo_action_count: u64,
    pub redo_action_count: u64,
    pub action_change_events: String,
    pub text_before_action: String,
    pub text_after_action: String,
    pub selection_before_action: String,
    pub selection_after_action: String,
    pub marked_before_action: String,
    pub marked_after_action: String,
    pub last_action_result: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActionKind {
    Undo,
    Redo,
}

impl ActionKind {
    fn name(self) -> &'static str {
        match self {
            Self::Undo => "input::Undo",
            Self::Redo => "input::Redo",
        }
    }
}

#[derive(Clone)]
struct EditorSnapshot {
    text: String,
    compact_text: String,
    selection: Range<usize>,
    marked_range: Option<Range<usize>>,
    change_event_count: u64,
}

struct PendingAction {
    kind: ActionKind,
    origin: String,
    before: EditorSnapshot,
}

pub struct ImeSpike {
    editor: Entity<EditorState>,
    diagnostics: ImeDiagnostics,
    composition_active: bool,
    composition_start_change_count: u64,
    last_observed_value: String,
    requested_action_origin: Option<&'static str>,
    pending_action: Option<PendingAction>,
    _subscriptions: Vec<Subscription>,
}

impl ImeSpike {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .soft_wrap(true)
                .default_value(INITIAL_TEXT)
        });

        let subscriptions = vec![
            cx.observe_in(&editor, window, |this, editor, window, cx| {
                this.refresh_diagnostics(&editor, window, cx);
                cx.notify();
            }),
            cx.subscribe_in(&editor, window, |this, _, event: &InputEvent, _, cx| {
                match event {
                    InputEvent::Change => {
                        this.diagnostics.text_revision += 1;
                        this.diagnostics.change_event_count += 1;
                        this.diagnostics.last_input_event = "InputEvent::Change".to_string();
                        this.diagnostics.last_edit =
                            "Committed change; incremental range unavailable".to_string();
                        this.diagnostics.replacement_length =
                            "Unavailable through public API".to_string();
                        this.diagnostics.input_rule_eligibility = "Eligible after committed edit";
                    }
                    InputEvent::PressEnter { .. } => {
                        this.diagnostics.last_input_event = "InputEvent::PressEnter".to_string();
                    }
                    InputEvent::Focus => {
                        this.diagnostics.last_input_event = "InputEvent::Focus".to_string();
                    }
                    InputEvent::Blur => {
                        this.diagnostics.last_input_event = "InputEvent::Blur".to_string();
                    }
                }
                cx.notify();
            }),
            cx.observe_keystrokes(|this, event, _, cx| {
                this.record_keystroke(event);
                cx.notify();
            }),
        ];

        Self {
            editor,
            diagnostics: ImeDiagnostics {
                editor_focused: false,
                window_active: false,
                active_focus_path: "No focused leaf".to_string(),
                text_bytes: INITIAL_TEXT.len(),
                text_chars: INITIAL_TEXT.chars().count(),
                selection: 0..0,
                cursor: 0,
                cursor_line: 0,
                cursor_character: 0,
                composition_state: "Inactive",
                marked_range: None,
                last_composition_event: "Not observed".to_string(),
                last_input_event: "None".to_string(),
                last_edit: "None".to_string(),
                replacement_length: "Unavailable through public API".to_string(),
                text_revision: 0,
                change_event_count: 0,
                input_rule_eligibility: "Waiting for committed edit",
                caret_bounds: "Not laid out or not visible".to_string(),
                last_dispatched_action: "None".to_string(),
                last_shortcut_context: "None".to_string(),
                undo_action_count: 0,
                redo_action_count: 0,
                action_change_events: "None".to_string(),
                text_before_action: "None".to_string(),
                text_after_action: "None".to_string(),
                selection_before_action: "None".to_string(),
                selection_after_action: "None".to_string(),
                marked_before_action: "None".to_string(),
                marked_after_action: "None".to_string(),
                last_action_result: "None".to_string(),
            },
            composition_active: false,
            composition_start_change_count: 0,
            last_observed_value: INITIAL_TEXT.to_string(),
            requested_action_origin: None,
            pending_action: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn editor(&self) -> Entity<EditorState> {
        self.editor.clone()
    }

    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| state.focus(window, cx));
    }

    pub fn reset_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |state, cx| state.set_value(INITIAL_TEXT, window, cx));
        self.diagnostics.text_revision = 0;
        self.diagnostics.change_event_count = 0;
        self.diagnostics.last_input_event = "Programmatic set_value reset".to_string();
        self.diagnostics.last_edit = "Reset Test; component history cleared".to_string();
        self.diagnostics.last_dispatched_action = "None since reset".to_string();
        self.diagnostics.last_shortcut_context = "None since reset".to_string();
        self.diagnostics.undo_action_count = 0;
        self.diagnostics.redo_action_count = 0;
        self.diagnostics.action_change_events = "None since reset".to_string();
        self.diagnostics.text_before_action = "None since reset".to_string();
        self.diagnostics.text_after_action = "None since reset".to_string();
        self.diagnostics.selection_before_action = "None since reset".to_string();
        self.diagnostics.selection_after_action = "None since reset".to_string();
        self.diagnostics.marked_before_action = "None since reset".to_string();
        self.diagnostics.marked_after_action = "None since reset".to_string();
        self.diagnostics.last_action_result = "None since reset".to_string();
        self.composition_active = false;
        self.composition_start_change_count = 0;
        self.last_observed_value.clear();
        self.last_observed_value.push_str(INITIAL_TEXT);
        self.requested_action_origin = None;
        self.pending_action = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub fn button_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.requested_action_origin = Some("Button Undo (explicit Editor focus handle)");
        self.focus_editor(window, cx);
        window.dispatch_action(Box::new(Undo), cx);
    }

    pub fn button_redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.requested_action_origin = Some("Button Redo (explicit Editor focus handle)");
        self.focus_editor(window, cx);
        window.dispatch_action(Box::new(Redo), cx);
    }

    pub fn dispatch_undo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.requested_action_origin = Some("Dispatch Undo Action (current focus)");
        window.dispatch_action(Box::new(Undo), cx);
    }

    pub fn dispatch_redo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.requested_action_origin = Some("Dispatch Redo Action (current focus)");
        window.dispatch_action(Box::new(Redo), cx);
    }

    pub fn capture_undo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture_action(ActionKind::Undo, window, cx);
    }

    pub fn capture_redo_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.capture_action(ActionKind::Redo, window, cx);
    }

    fn capture_action(&mut self, kind: ActionKind, window: &mut Window, cx: &mut Context<Self>) {
        let origin = self.requested_action_origin.take().map_or_else(
            || "Edit menu or external Action dispatch".to_string(),
            ToOwned::to_owned,
        );
        let before = self.editor_snapshot(window, cx);

        match kind {
            ActionKind::Undo => self.diagnostics.undo_action_count += 1,
            ActionKind::Redo => self.diagnostics.redo_action_count += 1,
        }
        self.diagnostics.last_dispatched_action = format!("{origin} -> {} (captured)", kind.name());
        self.diagnostics.text_before_action = before.compact_text.clone();
        self.diagnostics.selection_before_action = format_utf8_range(&before.selection);
        self.diagnostics.marked_before_action = format_optional_utf16_range(&before.marked_range);
        self.pending_action = Some(PendingAction {
            kind,
            origin,
            before,
        });

        let entity = cx.entity();
        window.on_next_frame(move |window, cx| {
            entity.update(cx, |this, cx| this.finish_action(window, cx));
        });
    }

    fn finish_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_action.take() else {
            return;
        };
        let after = self.editor_snapshot(window, cx);
        let change_delta = after
            .change_event_count
            .saturating_sub(pending.before.change_event_count);
        let text_changed = pending.before.text != after.text;
        let selection_changed = pending.before.selection != after.selection;
        let marked_changed = pending.before.marked_range != after.marked_range;

        self.diagnostics.last_dispatched_action =
            format!("{} -> {}", pending.origin, pending.kind.name());
        self.diagnostics.action_change_events = format!("{change_delta} InputEvent::Change");
        self.diagnostics.text_after_action = after.compact_text;
        self.diagnostics.selection_after_action = format_utf8_range(&after.selection);
        self.diagnostics.marked_after_action = format_optional_utf16_range(&after.marked_range);
        self.diagnostics.last_action_result = if text_changed {
            "Action dispatched; text changed".to_string()
        } else if selection_changed || marked_changed {
            "Action dispatched; selection/composition changed".to_string()
        } else {
            "Action dispatched; no observable state change".to_string()
        };
        cx.notify();
    }

    fn record_keystroke(&mut self, event: &KeystrokeEvent) {
        let is_undo_redo_chord =
            event.keystroke.modifiers.platform && event.keystroke.key.eq_ignore_ascii_case("z");
        let action_kind = event.action.as_ref().and_then(|action| {
            if action.as_any().is::<Undo>() {
                Some(ActionKind::Undo)
            } else if action.as_any().is::<Redo>() {
                Some(ActionKind::Redo)
            } else {
                None
            }
        });
        let context = format_context_stack(event);
        let Some(kind) = action_kind else {
            if is_undo_redo_chord {
                self.diagnostics.last_dispatched_action = format!(
                    "Keyboard {} -> no Undo/Redo Action resolved",
                    event.keystroke
                );
                self.diagnostics.last_shortcut_context =
                    format!("{context}; keymap: no Undo/Redo Action resolved");
            }
            return;
        };

        let origin = format!("Keyboard {}", event.keystroke);
        if let Some(pending) = self.pending_action.as_mut()
            && pending.kind == kind
        {
            pending.origin.clone_from(&origin);
        }
        self.diagnostics.last_dispatched_action = format!("{origin} resolved to {}", kind.name());
        self.diagnostics.last_shortcut_context =
            format!("{context}; keymap: {} resolved", kind.name());
    }

    pub fn diagnostics(&self, window: &Window, cx: &App) -> ImeDiagnostics {
        let editor_focus = self.editor.read(cx).focus_handle(cx);
        let mut diagnostics = self.diagnostics.clone();
        diagnostics.editor_focused = editor_focus.is_focused(window);
        diagnostics.window_active = window.is_window_active();
        diagnostics.active_focus_path = describe_focus_path(&editor_focus, window, cx);
        diagnostics
    }

    fn editor_snapshot(&self, window: &mut Window, cx: &mut Context<Self>) -> EditorSnapshot {
        let change_event_count = self.diagnostics.change_event_count;
        self.editor.update(cx, |state, cx| {
            let text = state.value().to_string();
            EditorSnapshot {
                compact_text: compact_text_snapshot(&text),
                text,
                selection: state.selected_range(),
                marked_range: state.marked_text_range(window, cx),
                change_event_count,
            }
        })
    }

    fn refresh_diagnostics(
        &mut self,
        editor: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (
            value,
            selection,
            cursor,
            cursor_line,
            cursor_character,
            editor_focused,
            active_focus_path,
            marked_range,
            caret_bounds,
        ) = editor.update(cx, |state, cx| {
            let value = state.value().to_string();
            let selection = state.selected_range();
            let cursor = state.cursor();
            let cursor_position = state.cursor_position();
            let editor_focus = state.focus_handle(cx);
            let editor_focused = editor_focus.is_focused(window);
            let active_focus_path = describe_focus_path(&editor_focus, window, cx);
            let marked_range = state.marked_text_range(window, cx);
            let caret_bounds = state.range_to_bounds(&(cursor..cursor)).map_or_else(
                || "Not laid out or not visible".to_string(),
                |_| "Available for visible cursor".to_string(),
            );

            (
                value,
                selection,
                cursor,
                cursor_position.line,
                cursor_position.character,
                editor_focused,
                active_focus_path,
                marked_range,
                caret_bounds,
            )
        });

        self.update_composition_state(marked_range.as_ref(), &value);

        if marked_range.is_some() {
            self.diagnostics.input_rule_eligibility = "Blocked during composition";
        }
        self.diagnostics.editor_focused = editor_focused;
        self.diagnostics.window_active = window.is_window_active();
        self.diagnostics.active_focus_path = active_focus_path;
        self.diagnostics.text_bytes = value.len();
        self.diagnostics.text_chars = value.chars().count();
        self.diagnostics.selection = selection;
        self.diagnostics.cursor = cursor;
        self.diagnostics.cursor_line = cursor_line;
        self.diagnostics.cursor_character = cursor_character;
        self.diagnostics.composition_state = if marked_range.is_some() {
            "Active"
        } else {
            "Inactive"
        };
        self.diagnostics.marked_range = marked_range;
        self.diagnostics.caret_bounds = caret_bounds;
    }

    fn update_composition_state(&mut self, marked_range: Option<&Range<usize>>, value: &str) {
        let active = marked_range.is_some();
        let value_changed = self.last_observed_value != value;

        match (self.composition_active, active) {
            (false, true) => {
                self.composition_start_change_count = self.diagnostics.change_event_count;
                self.diagnostics.last_composition_event =
                    "Started (marked range available)".to_string();
            }
            (true, true) if value_changed => {
                self.diagnostics.last_composition_event =
                    "Updated (marked text active)".to_string();
            }
            (true, false)
                if self.diagnostics.change_event_count > self.composition_start_change_count =>
            {
                self.diagnostics.last_composition_event =
                    "Committed (mark cleared + Change)".to_string();
            }
            (true, false) => {
                self.diagnostics.last_composition_event =
                    "Ended; commit/cancel unavailable".to_string();
                self.diagnostics.input_rule_eligibility = "Unavailable through public API";
            }
            _ => {}
        }

        self.composition_active = active;
        self.last_observed_value.clear();
        self.last_observed_value.push_str(value);
    }
}

fn describe_focus_path(editor_focus: &gpui::FocusHandle, window: &Window, cx: &App) -> String {
    match window.focused(cx) {
        Some(focused) if focused == *editor_focus => {
            "UmarkRoot > Input context > gpui-component Editor (leaf)".to_string()
        }
        Some(focused) => {
            format!("Non-editor leaf {focused:?}; full path unavailable through public API")
        }
        None => "No focused leaf".to_string(),
    }
}

fn format_context_stack(event: &KeystrokeEvent) -> String {
    if event.context_stack.is_empty() {
        "Empty context stack".to_string()
    } else {
        event
            .context_stack
            .iter()
            .map(|context| format!("{context:?}"))
            .collect::<Vec<_>>()
            .join(" > ")
    }
}

fn compact_text_snapshot(text: &str) -> String {
    const MAX_SUMMARY_CHARS: usize = 24;
    let mut summary = text
        .chars()
        .take(MAX_SUMMARY_CHARS)
        .flat_map(char::escape_default)
        .collect::<String>();
    if text.chars().count() > MAX_SUMMARY_CHARS {
        summary.push('…');
    }

    let hash = text
        .as_bytes()
        .iter()
        .fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        });
    format!(
        "{} B / {} chars / fnv64={hash:016x} / \"{summary}\"",
        text.len(),
        text.chars().count()
    )
}

fn format_utf8_range(range: &Range<usize>) -> String {
    format!("{}..{} UTF-8", range.start, range.end)
}

fn format_optional_utf16_range(range: &Option<Range<usize>>) -> String {
    range.as_ref().map_or_else(
        || "None".to_string(),
        |range| format!("{}..{} UTF-16", range.start, range.end),
    )
}
