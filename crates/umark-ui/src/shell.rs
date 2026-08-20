use gpui::{
    ClickEvent, ClipboardItem, Context, FocusHandle, IntoElement, Render, Subscription, Window,
    div, prelude::*, px,
};
use gpui_component::{
    ActiveTheme as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex,
};
use umark_source_editor::low_level_input_spike::{
    ActionSource, LowLevelInputDiagnostics, LowLevelInputSpike, SpikeNavigationAction,
    UmarkSpikeBackspace, UmarkSpikeDeleteForward, UmarkSpikeMoveDown, UmarkSpikeMoveLeft,
    UmarkSpikeMoveRight, UmarkSpikeMoveUp, UmarkSpikeRedo, UmarkSpikeUndo,
};

pub use umark_source_editor::low_level_input_spike::{
    UmarkSpikeRedo as MenuRedo, UmarkSpikeUndo as MenuUndo,
};

pub struct UmarkRoot {
    input_spike: gpui::Entity<LowLevelInputSpike>,
    control_focus: FocusHandle,
    next_action_source: Option<ActionSource>,
    scenario_index: usize,
    scenario_undo_baseline: usize,
    trace_copy_status: String,
    _subscriptions: Vec<Subscription>,
}

impl UmarkRoot {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input_spike = cx.new(|cx| LowLevelInputSpike::new(window, cx));
        let subscriptions = vec![
            cx.observe(&input_spike, |_, _, cx| cx.notify()),
            cx.observe_keystrokes(|this, event, _, cx| {
                this.input_spike
                    .update(cx, |spike, cx| spike.note_resolved_keystroke(event, cx));
            }),
        ];

        Self {
            input_spike,
            control_focus: cx.focus_handle(),
            next_action_source: None,
            scenario_index: 0,
            scenario_undo_baseline: 0,
            trace_copy_status: "Not copied".to_string(),
            _subscriptions: subscriptions,
        }
    }

    fn focus_spike(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, |spike, cx| spike.focus(window, cx));
    }

    fn reset(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.input_spike.update(cx, LowLevelInputSpike::reset) {
            self.scenario_undo_baseline = 0;
            self.trace_copy_status = "Trace reset with scenario".to_string();
        } else {
            self.trace_copy_status = "Scenario reset failed; see diagnostics".to_string();
        }
    }

    fn clear_trace(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike.update(cx, LowLevelInputSpike::clear_trace);
        self.trace_copy_status = "Trace cleared".to_string();
        cx.notify();
    }

    fn copy_trace(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let json = self.input_spike.read(cx).trace_json();
        cx.write_to_clipboard(ClipboardItem::new_string(json));
        self.trace_copy_status = "Copied trace JSON to clipboard".to_string();
        cx.notify();
    }

    fn focus_other_control(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.control_focus.focus(window, cx);
        cx.notify();
    }

    fn button_undo(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike.update(cx, |spike, cx| {
            spike.perform_undo(ActionSource::Button, cx);
        });
    }

    fn button_redo(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike.update(cx, |spike, cx| {
            spike.perform_redo(ActionSource::Button, cx);
        });
    }

    fn dispatch_undo(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.next_action_source = Some(ActionSource::Programmatic);
        window.dispatch_action(Box::new(UmarkSpikeUndo), cx);
    }

    fn dispatch_redo(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.next_action_source = Some(ActionSource::Programmatic);
        window.dispatch_action(Box::new(UmarkSpikeRedo), cx);
    }

    fn on_undo_action(&mut self, _: &UmarkSpikeUndo, _: &mut Window, cx: &mut Context<Self>) {
        let source = self.next_action_source.take().unwrap_or(ActionSource::Menu);
        self.input_spike
            .update(cx, |spike, cx| spike.perform_undo(source, cx));
    }

    fn on_redo_action(&mut self, _: &UmarkSpikeRedo, _: &mut Window, cx: &mut Context<Self>) {
        let source = self.next_action_source.take().unwrap_or(ActionSource::Menu);
        self.input_spike
            .update(cx, |spike, cx| spike.perform_redo(source, cx));
    }

    fn on_move_left(&mut self, _: &UmarkSpikeMoveLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(SpikeNavigationAction::Left, cx);
    }

    fn on_move_right(&mut self, _: &UmarkSpikeMoveRight, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(SpikeNavigationAction::Right, cx);
    }

    fn on_move_up(&mut self, _: &UmarkSpikeMoveUp, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(SpikeNavigationAction::Up, cx);
    }

    fn on_move_down(&mut self, _: &UmarkSpikeMoveDown, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(SpikeNavigationAction::Down, cx);
    }

    fn on_backspace(&mut self, _: &UmarkSpikeBackspace, _: &mut Window, cx: &mut Context<Self>) {
        self.navigate(SpikeNavigationAction::Backspace, cx);
    }

    fn on_delete_forward(
        &mut self,
        _: &UmarkSpikeDeleteForward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(SpikeNavigationAction::DeleteForward, cx);
    }

    fn navigate(&mut self, action: SpikeNavigationAction, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, |spike, cx| spike.perform_navigation(action, cx));
    }

    fn select_first_three(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::select_first_three_bytes);
    }

    fn select_first_english(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::select_first_english);
    }

    fn caret_start(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::move_caret_start);
    }

    fn caret_middle(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::move_caret_middle);
    }

    fn caret_end(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::move_caret_end);
    }

    fn go_first_line(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::go_to_first_line);
    }

    fn go_middle_line(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::go_to_middle_line);
    }

    fn go_last_line(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::go_to_last_line);
    }

    fn scroll_top(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::scroll_to_top);
    }

    fn scroll_middle(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::scroll_to_middle);
    }

    fn scroll_bottom(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.input_spike
            .update(cx, LowLevelInputSpike::scroll_to_bottom);
    }

    fn previous_scenario(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.scenario_index = self
            .scenario_index
            .checked_sub(1)
            .unwrap_or(IME_SCENARIOS.len() - 1);
        self.begin_scenario(window, cx);
    }

    fn next_scenario(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.scenario_index = (self.scenario_index + 1) % IME_SCENARIOS.len();
        self.begin_scenario(window, cx);
    }

    fn begin_scenario(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_spike.update(cx, LowLevelInputSpike::reset) {
            self.scenario_undo_baseline = self.input_spike.read(cx).diagnostics(window).undo_stack;
            self.trace_copy_status = "Scenario reset; trace is empty".to_string();
        } else {
            self.trace_copy_status = "Scenario reset failed; see diagnostics".to_string();
        }
        cx.notify();
    }
}

impl Render for UmarkRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let diagnostics = self.input_spike.read(cx).diagnostics(window);

        v_flex()
            .size_full()
            .overflow_y_scrollbar()
            .p_5()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::on_undo_action))
            .on_action(cx.listener(Self::on_redo_action))
            .on_action(cx.listener(Self::on_move_left))
            .on_action(cx.listener(Self::on_move_right))
            .on_action(cx.listener(Self::on_move_up))
            .on_action(cx.listener(Self::on_move_down))
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete_forward))
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_semibold()
                            .child("Umark macOS IME Callback & Caret Bounds Spike"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Step 3C-2A technical validation only — String-backed, not DocumentBuffer or a product Source Editor"),
                    ),
            )
            .child(render_scenario(self, &diagnostics, cx))
            .child(self.input_spike.clone())
            .child(render_controls(self, cx))
            .child(render_diagnostics(&diagnostics, cx))
            .child(render_events(self, &diagnostics, cx))
            .child(render_manual_tests(cx))
    }
}

fn render_controls(root: &UmarkRoot, cx: &mut Context<UmarkRoot>) -> impl IntoElement {
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("focus-spike")
                        .primary()
                        .label("Focus Input")
                        .on_click(cx.listener(UmarkRoot::focus_spike)),
                )
                .child(
                    Button::new("button-undo")
                        .label("Button Undo")
                        .on_click(cx.listener(UmarkRoot::button_undo)),
                )
                .child(
                    Button::new("button-redo")
                        .label("Button Redo")
                        .on_click(cx.listener(UmarkRoot::button_redo)),
                )
                .child(
                    Button::new("dispatch-undo")
                        .label("Dispatch Undo Action")
                        .on_click(cx.listener(UmarkRoot::dispatch_undo)),
                )
                .child(
                    Button::new("dispatch-redo")
                        .label("Dispatch Redo Action")
                        .on_click(cx.listener(UmarkRoot::dispatch_redo)),
                )
                .child(
                    Button::new("reset")
                        .label("Reset Scenario")
                        .on_click(cx.listener(UmarkRoot::reset)),
                )
                .child(
                    Button::new("clear-trace")
                        .label("Clear Trace")
                        .on_click(cx.listener(UmarkRoot::clear_trace)),
                )
                .child(
                    Button::new("copy-trace")
                        .label("Copy Trace as JSON")
                        .on_click(cx.listener(UmarkRoot::copy_trace)),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("select-first-three")
                        .label("Select First 3 Bytes")
                        .on_click(cx.listener(UmarkRoot::select_first_three)),
                )
                .child(
                    Button::new("select-first-english")
                        .label("Select First English")
                        .on_click(cx.listener(UmarkRoot::select_first_english)),
                )
                .child(
                    Button::new("caret-start")
                        .label("Move Caret Start")
                        .on_click(cx.listener(UmarkRoot::caret_start)),
                )
                .child(
                    Button::new("caret-middle")
                        .label("Move Caret Middle")
                        .on_click(cx.listener(UmarkRoot::caret_middle)),
                )
                .child(
                    Button::new("caret-end")
                        .label("Move Caret End")
                        .on_click(cx.listener(UmarkRoot::caret_end)),
                ),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("go-first-line")
                        .label("Go to First Line")
                        .on_click(cx.listener(UmarkRoot::go_first_line)),
                )
                .child(
                    Button::new("go-middle-line")
                        .label("Go to Middle Line")
                        .on_click(cx.listener(UmarkRoot::go_middle_line)),
                )
                .child(
                    Button::new("go-last-line")
                        .label("Go to Last Line")
                        .on_click(cx.listener(UmarkRoot::go_last_line)),
                )
                .child(
                    Button::new("scroll-top")
                        .label("Scroll to Top")
                        .on_click(cx.listener(UmarkRoot::scroll_top)),
                )
                .child(
                    Button::new("scroll-middle")
                        .label("Scroll to Middle")
                        .on_click(cx.listener(UmarkRoot::scroll_middle)),
                )
                .child(
                    Button::new("scroll-bottom")
                        .label("Scroll to Bottom")
                        .on_click(cx.listener(UmarkRoot::scroll_bottom)),
                ),
        )
        .child(
            div().track_focus(&root.control_focus).child(
                Button::new("focus-other-control")
                    .label("Focus Other Control")
                    .on_click(cx.listener(UmarkRoot::focus_other_control)),
            ),
        )
}

fn render_diagnostics(
    diagnostics: &LowLevelInputDiagnostics,
    cx: &Context<UmarkRoot>,
) -> impl IntoElement {
    v_flex()
        .w_full()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(div().font_semibold().child("Diagnostics"))
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap_5()
                .child(
                    v_flex()
                        .flex_1()
                        .gap_1()
                        .child(row("Focused", diagnostics.focused.to_string()))
                        .child(row(
                            "Text",
                            format!(
                                "{} UTF-8 B / {} UTF-16 units",
                                diagnostics.text_utf8_bytes, diagnostics.text_utf16_units
                            ),
                        ))
                        .child(row("Revision", diagnostics.revision.to_string()))
                        .child(row("Selection UTF-8", diagnostics.selection_utf8.clone()))
                        .child(row("Selection UTF-16", diagnostics.selection_utf16.clone()))
                        .child(row("Marked UTF-8", diagnostics.marked_utf8.clone()))
                        .child(row("Marked UTF-16", diagnostics.marked_utf16.clone()))
                        .child(row(
                            "Composition",
                            format!(
                                "active={} / {}",
                                diagnostics.composition_active, diagnostics.composition_state
                            ),
                        ))
                        .child(row(
                            "Caret bounds (window)",
                            diagnostics.caret_bounds.clone(),
                        ))
                        .child(row("Vertical scroll", diagnostics.scroll_offset.clone())),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .gap_1()
                        .child(row(
                            "Last callback",
                            diagnostics.last_input_callback.clone(),
                        ))
                        .child(row(
                            "Replacement range",
                            diagnostics.last_replacement_range.clone(),
                        ))
                        .child(row(
                            "Replacement length",
                            format!("{} UTF-8 bytes", diagnostics.last_replacement_length),
                        ))
                        .child(row("Transaction", diagnostics.last_transaction_id.clone()))
                        .child(row(
                            "History",
                            format!(
                                "undo={} / redo={}",
                                diagnostics.undo_stack, diagnostics.redo_stack
                            ),
                        ))
                        .child(row(
                            "Last action",
                            format!(
                                "{} from {}",
                                diagnostics.last_action, diagnostics.last_action_source
                            ),
                        ))
                        .child(row(
                            "Selection before",
                            diagnostics.selection_before_action.clone(),
                        ))
                        .child(row(
                            "Selection after",
                            diagnostics.selection_after_action.clone(),
                        ))
                        .child(row("Last error", diagnostics.last_error.clone())),
                ),
        )
}

fn render_events(
    root: &UmarkRoot,
    diagnostics: &LowLevelInputDiagnostics,
    cx: &Context<UmarkRoot>,
) -> impl IntoElement {
    let events = diagnostics
        .recent_events
        .iter()
        .rev()
        .take(100)
        .fold(v_flex().gap_1(), |events, event| {
            events.child(div().text_xs().child(event.clone()))
        });
    v_flex()
        .w_full()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .child(div().font_semibold().child(format!(
            "Structured IME trace ({} / 100) — {}",
            diagnostics.trace_event_count, root.trace_copy_status
        )))
        .child(events)
}

fn render_scenario(
    root: &UmarkRoot,
    diagnostics: &LowLevelInputDiagnostics,
    cx: &mut Context<UmarkRoot>,
) -> impl IntoElement {
    let scenario = &IME_SCENARIOS[root.scenario_index];
    let undo_delta = diagnostics.undo_stack as isize - root.scenario_undo_baseline as isize;
    v_flex()
        .w_full()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .child(
            h_flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("previous-scenario")
                        .label("Previous Scenario")
                        .on_click(cx.listener(UmarkRoot::previous_scenario)),
                )
                .child(div().font_semibold().child(format!(
                    "{}. {}",
                    root.scenario_index + 1,
                    scenario.name
                )))
                .child(
                    Button::new("next-scenario")
                        .label("Next Scenario")
                        .on_click(cx.listener(UmarkRoot::next_scenario)),
                ),
        )
        .child(row("Instructions", scenario.instructions.to_string()))
        .child(row(
            "Expected user action",
            scenario.expected_action.to_string(),
        ))
        .child(row(
            "Current composition state",
            diagnostics.composition_state.clone(),
        ))
        .child(row("Current marked range", diagnostics.marked_utf8.clone()))
        .child(row("Undo delta", undo_delta.to_string()))
        .child(row(
            "Final classification",
            match diagnostics.composition_state.as_str() {
                "Committed" => "Committed callback observed".to_string(),
                "Cancelled" => "Cancelled callback sequence observed".to_string(),
                "AmbiguousTermination" => {
                    "Ambiguous composition termination — copy trace JSON".to_string()
                }
                _ => "Pending real user action".to_string(),
            },
        ))
}

fn render_manual_tests(cx: &Context<UmarkRoot>) -> impl IntoElement {
    v_flex()
        .w_full()
        .gap_1()
        .pb_3()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(div().font_semibold().child("Real macOS Simplified Pinyin verification"))
        .child(div().child("1. Choose each scenario, press Reset Scenario, perform only the stated real input action, then Copy Trace as JSON."))
        .child(div().child("2. Compare Space, Enter, candidate-number, Escape, editor click, other-control focus, window focus loss, and input-method switching without inferring from physical keys."))
        .child(div().child("3. Confirm marked updates do not grow Undo; a proven commit adds one transaction; ambiguous unmark adds none."))
        .child(div().child("4. Compare the red dashed caret-bounds marker with the macOS candidate window after moving and resizing the window."))
        .child(div().child("5. Go to lines 25–30 or Scroll to Bottom, place the caret near the visible bottom, and repeat Chinese input."))
        .child(div().child("6. Send the copied JSON trace and your visual result; application launch alone is not an IME pass."))
}

struct ImeScenario {
    name: &'static str,
    instructions: &'static str,
    expected_action: &'static str,
}

const IME_SCENARIOS: [ImeScenario; 12] = [
    ImeScenario {
        name: "Commit with Space",
        instructions: "Use Simplified Pinyin, compose 中文输入测试, then commit with Space.",
        expected_action: "Observe marked updates, final callback sequence, one Undo delta, and candidate position.",
    },
    ImeScenario {
        name: "Commit with Enter",
        instructions: "Compose the same text and commit with Enter.",
        expected_action: "Copy the complete callback trace and compare it with Space commit.",
    },
    ImeScenario {
        name: "Commit with Candidate Number",
        instructions: "Compose Pinyin and choose a candidate with a number key.",
        expected_action: "Copy the trace; do not classify it from the key itself.",
    },
    ImeScenario {
        name: "Cancel with Escape",
        instructions: "Start marked Pinyin input, then press Escape before committing.",
        expected_action: "Check text/Selection restoration, marked clearing, and zero Undo delta.",
    },
    ImeScenario {
        name: "End by Clicking Editor",
        instructions: "Start composition, then click another visible location in the text area.",
        expected_action: "Record whether public callbacks classify commit, cancel, or ambiguity.",
    },
    ImeScenario {
        name: "End by Clicking Control",
        instructions: "Start composition, then click Focus Other Control.",
        expected_action: "Observe focus_lost plus the platform composition callbacks in order.",
    },
    ImeScenario {
        name: "End by Window Focus Loss",
        instructions: "Start composition, switch to another macOS application, then return.",
        expected_action: "Observe focus_lost/focus_gained and any commit, cancel, or unmark sequence.",
    },
    ImeScenario {
        name: "End by Switching Input Method",
        instructions: "Start Simplified Pinyin composition, switch to another macOS input method, then return.",
        expected_action: "Record the public termination sequence without classifying it from the input-source switch itself.",
    },
    ImeScenario {
        name: "Replace Existing Selection",
        instructions: "Select existing English text, compose 现在, and commit.",
        expected_action: "Undo must restore original text and Selection; Redo must restore the commit Selection.",
    },
    ImeScenario {
        name: "Move Window",
        instructions: "Move the window, focus the input, then start Chinese composition.",
        expected_action: "Candidate window should stay aligned with the red caret-bounds marker.",
    },
    ImeScenario {
        name: "Resize Window",
        instructions: "Resize the window, focus the input, then start Chinese composition.",
        expected_action: "Candidate position and returned window-coordinate bounds must update.",
    },
    ImeScenario {
        name: "Scrolled Caret at Bottom",
        instructions: "Go to Last Line or Scroll to Bottom, place the caret near the viewport bottom, then compose Chinese.",
        expected_action: "Candidate must follow the visible caret, not the document or window origin.",
    },
];

fn row(label: &'static str, value: String) -> impl IntoElement {
    h_flex()
        .w_full()
        .items_start()
        .gap_2()
        .text_xs()
        .child(div().w(px(132.)).font_semibold().child(format!("{label}:")))
        .child(div().flex_1().child(value))
}
