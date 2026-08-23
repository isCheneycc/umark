//! Historical GPUI-component IME spike surface.
//!
//! This page is a development-only diagnostic entry. It deliberately wraps
//! the Step 3A [`ImeSpike`] and its `gpui-component` editor; the formal Umark
//! document path continues to use `umark-source-editor::SourceEditor`.

use gpui::{ClickEvent, Context, IntoElement, Render, Subscription, Window, div, prelude::*, px};
use gpui_component::{
    ActiveTheme as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Editor, Redo, Undo},
    scroll::ScrollableElement as _,
    v_flex,
};
use umark_source_editor::ime_spike::{ImeDiagnostics, ImeSpike};

/// Development-only host for the preserved gpui-component IME spike.
pub struct ImeSpikePage {
    spike: gpui::Entity<ImeSpike>,
    _subscriptions: Vec<Subscription>,
}

impl ImeSpikePage {
    /// Creates the historical spike and keeps its diagnostics observable.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spike = cx.new(|cx| ImeSpike::new(window, cx));
        let subscriptions = vec![cx.observe(&spike, |_, _, cx| cx.notify())];

        Self {
            spike,
            _subscriptions: subscriptions,
        }
    }

    /// Moves keyboard focus into the spike editor.
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.spike
            .update(cx, |spike, cx| spike.focus_editor(window, cx));
    }

    fn focus_editor_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }

    fn reset(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.spike
            .update(cx, |spike, cx| spike.reset_test(window, cx));
    }

    fn undo(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.spike
            .update(cx, |spike, cx| spike.button_undo(window, cx));
    }

    fn redo(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.spike
            .update(cx, |spike, cx| spike.button_redo(window, cx));
    }

    fn capture_undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        self.spike
            .update(cx, |spike, cx| spike.capture_undo_action(window, cx));
    }

    fn capture_redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        self.spike
            .update(cx, |spike, cx| spike.capture_redo_action(window, cx));
    }
}

impl Render for ImeSpikePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editor = self.spike.read(cx).editor();
        let diagnostics = self.spike.read(cx).diagnostics(window, cx);

        v_flex()
            .size_full()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::capture_undo))
            .on_action(cx.listener(Self::capture_redo))
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_semibold()
                            .child("Developer: GPUI-component IME Spike"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(
                                "Historical input-method diagnostics only — this is not the formal Umark editor.",
                            ),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("ime-spike-focus")
                            .primary()
                            .label("Focus Input")
                            .tooltip("Move keyboard focus to the historical IME editor")
                            .on_click(cx.listener(Self::focus_editor_click)),
                    )
                    .child(
                        Button::new("ime-spike-reset")
                            .label("Reset")
                            .tooltip("Restore the original multilingual test text")
                            .on_click(cx.listener(Self::reset)),
                    )
                    .child(
                        Button::new("ime-spike-undo")
                            .label("Undo")
                            .tooltip("Dispatch gpui-component input Undo")
                            .on_click(cx.listener(Self::undo)),
                    )
                    .child(
                        Button::new("ime-spike-redo")
                            .label("Redo")
                            .tooltip("Dispatch gpui-component input Redo")
                            .on_click(cx.listener(Self::redo)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_h(px(180.0))
                    .child(Editor::new(&editor).h(px(220.0)).aria_label("IME spike editor")),
            )
            .child(render_diagnostics(&diagnostics, cx))
    }
}

fn render_diagnostics(
    diagnostics: &ImeDiagnostics,
    cx: &Context<ImeSpikePage>,
) -> impl IntoElement {
    v_flex()
        .w_full()
        .gap_2()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .child(div().font_semibold().child("Compact diagnostics"))
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap_5()
                .child(
                    v_flex()
                        .flex_1()
                        .gap_1()
                        .child(row(
                            "Editor focused",
                            diagnostics.editor_focused.to_string(),
                        ))
                        .child(row("Window active", diagnostics.window_active.to_string()))
                        .child(row("Focus path", diagnostics.active_focus_path.clone()))
                        .child(row(
                            "Text",
                            format!(
                                "{} UTF-8 bytes / {} chars",
                                diagnostics.text_bytes, diagnostics.text_chars
                            ),
                        ))
                        .child(row(
                            "Selection",
                            format_range(&diagnostics.selection, "UTF-8"),
                        ))
                        .child(row(
                            "Cursor",
                            format!(
                                "{} UTF-8 / line {} character {}",
                                diagnostics.cursor,
                                diagnostics.cursor_line,
                                diagnostics.cursor_character
                            ),
                        )),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .gap_1()
                        .child(row(
                            "Composition",
                            format!(
                                "{} / {}",
                                diagnostics.composition_state,
                                format_optional_range(&diagnostics.marked_range, "UTF-16")
                            ),
                        ))
                        .child(row(
                            "Composition event",
                            diagnostics.last_composition_event.clone(),
                        ))
                        .child(row("Input event", diagnostics.last_input_event.clone()))
                        .child(row(
                            "Revision",
                            format!(
                                "{} / {} Change events",
                                diagnostics.text_revision, diagnostics.change_event_count
                            ),
                        ))
                        .child(row(
                            "Last action",
                            diagnostics.last_dispatched_action.clone(),
                        ))
                        .child(row("Action result", diagnostics.last_action_result.clone()))
                        .child(row("Caret bounds", diagnostics.caret_bounds.clone())),
                ),
        )
}

fn row(label: &'static str, value: String) -> impl IntoElement {
    h_flex()
        .items_start()
        .gap_2()
        .child(div().w(px(116.0)).text_sm().font_medium().child(label))
        .child(div().flex_1().text_sm().child(value))
}

fn format_range(range: &std::ops::Range<usize>, unit: &str) -> String {
    format!("{}..{} {unit}", range.start, range.end)
}

fn format_optional_range(range: &Option<std::ops::Range<usize>>, unit: &str) -> String {
    range
        .as_ref()
        .map_or_else(|| "None".to_string(), |range| format_range(range, unit))
}
