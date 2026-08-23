//! Source Editor Core Demo: the formal product entry for Step 6B.
//!
//! Receives one shell-owned `Entity<DocumentBuffer>` and hands it to the
//! formal [`umark_source_editor::SourceEditor`]. The same entity could later
//! drive a Rich Editor;
//! the demo exists to exercise typing, IME, undo/redo, and viewport behavior
//! on real macOS input.

use gpui::{
    AppContext as _, ClickEvent, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Window, div, prelude::*, px,
};
use gpui_component::{
    ActiveTheme as _, StyledExt as _, button::Button, button::ButtonVariants as _, h_flex, v_flex,
};

use gpui_component::input::{Input, InputState};
use umark_document::DocumentBuffer;
use umark_theme::{ThemeId, UmarkTheme};

/// The formal Source Editor demo surface.
pub struct SourceEditorDemo {
    document: Entity<DocumentBuffer>,
    editor: Entity<umark_source_editor::SourceEditor>,
    find_input: Entity<InputState>,
    replace_input: Entity<InputState>,
    status: String,
    _subscriptions: Vec<Subscription>,
}

impl SourceEditorDemo {
    /// Creates the demo over a shell-owned document and resolved theme.
    ///
    /// The demo never creates a second buffer, and subsequent theme changes
    /// update the existing editor entity in place.
    pub fn new(
        document: Entity<DocumentBuffer>,
        theme: UmarkTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx
            .new(|cx| umark_source_editor::SourceEditor::new(document.clone(), theme, window, cx));

        let find_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Find (Cmd+G next, Cmd+Shift+G previous)")
        });
        let replace_input = cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"));
        let subscriptions = vec![
            cx.observe(&document, |_, _, cx| {
                cx.notify();
            }),
            cx.subscribe_in(
                &find_input,
                window,
                |this, state, event: &gpui_component::input::InputEvent, inner_window, cx| {
                    if matches!(event, gpui_component::input::InputEvent::Change) {
                        let text = state.read(cx).value().to_string();
                        this.editor.update(cx, |editor, update_cx| {
                            editor.set_find_open(true, inner_window, update_cx);
                            editor.set_find_query(&text, update_cx);
                        });
                    }
                },
            ),
        ];

        Self {
            document,
            editor,
            find_input,
            replace_input,
            status: String::from("Development surface over one shell-owned DocumentBuffer"),
            _subscriptions: subscriptions,
        }
    }

    /// Returns the shell-owned document entity without exposing its storage.
    #[must_use]
    pub const fn document(&self) -> &Entity<DocumentBuffer> {
        &self.document
    }

    /// Returns the formal editor entity for action routing by the shell.
    #[must_use]
    pub const fn editor(&self) -> &Entity<umark_source_editor::SourceEditor> {
        &self.editor
    }

    /// Returns the editor's currently resolved theme identifier.
    #[must_use]
    pub fn resolved_theme_id(&self, cx: &gpui::App) -> ThemeId {
        self.editor.read(cx).resolved_theme_id().clone()
    }

    /// Applies a resolved theme to the existing Source Editor in place.
    ///
    /// Returns whether any semantic theme value changed.
    pub fn set_theme(&mut self, theme: UmarkTheme, cx: &mut Context<Self>) -> bool {
        let changed = self
            .editor
            .update(cx, |editor, cx| editor.set_theme(theme, cx));
        if changed {
            cx.notify();
        }
        changed
    }

    /// Moves keyboard focus into the formal Source Editor.
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.focus(window, cx));
    }

    fn on_focus_editor_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_editor(window, cx);
    }

    fn button_undo(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.perform_undo(cx));
    }

    fn button_redo(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.perform_redo(cx));
    }

    fn reveal_selection(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.reveal_selection(cx));
    }

    fn find_next(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.find_next(cx);
            editor.select_current_match(cx);
        });
    }

    fn find_previous(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.find_previous(cx);
            editor.select_current_match(cx);
        });
    }

    fn replace_current(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let replacement = self.replace_input.read(cx).value().to_string();
        self.editor.update(cx, |editor, cx| {
            editor.replace_current_match(&replacement, cx);
        });
    }

    fn close_find(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.set_find_open(false, window, cx));
    }
}

struct DemoDiagnostics {
    revision: u64,
    bytes: usize,
    lines: usize,
    selection_utf8: String,
    selection_utf16: String,
    composition_active: bool,
    composition_text: String,
    can_undo: bool,
    can_redo: bool,
    focused: bool,
    last_error: String,
}

impl Render for SourceEditorDemo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let document = self.document.read(cx);
        let revision = document.revision();
        let selection = self.editor.read(cx).selection();
        let ordered = selection.ordered_span();
        let selection_utf16 = match document.utf8_to_utf16(ordered.start()) {
            Ok(start) => document
                .utf8_to_utf16(ordered.end())
                .map(|end| start.get()..end.get()),
            Err(error) => Err(error),
        };
        let composition = document.composition();
        let diagnostics = DemoDiagnostics {
            revision: revision.get(),
            bytes: document.len_bytes(),
            lines: document.len_lines(),
            selection_utf8: format!("{}..{}", ordered.start().get(), ordered.end().get()),
            selection_utf16: match selection_utf16 {
                Ok(range) => format!("{}..{}", range.start, range.end),
                Err(_) => String::from("invalid"),
            },
            composition_active: composition.is_some(),
            composition_text: composition
                .map(|c| c.current_text().to_string())
                .unwrap_or_default(),
            can_undo: document.can_undo(),
            can_redo: document.can_redo(),
            focused: self.editor.read(cx).is_focused(window),
            last_error: self
                .editor
                .read(cx)
                .last_error()
                .unwrap_or("None")
                .to_string(),
        };

        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_semibold()
                            .child("Source Editor Core Demo"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(self.status.clone()),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("focus-editor")
                            .primary()
                            .label("Focus Editor")
                            .on_click(cx.listener(Self::on_focus_editor_click)),
                    )
                    .child(
                        Button::new("demo-undo")
                            .label("Undo")
                            .on_click(cx.listener(Self::button_undo)),
                    )
                    .child(
                        Button::new("demo-redo")
                            .label("Redo")
                            .on_click(cx.listener(Self::button_redo)),
                    )
                    .child(
                        Button::new("demo-reveal")
                            .label("Reveal Selection")
                            .on_click(cx.listener(Self::reveal_selection)),
                    ),
            )
            .child(render_diagnostics(&diagnostics, cx))
            .child(self.render_find_bar(cx))
            // The editor fills the remaining vertical space.
            .child(
                div()
                    .id("editor-container")
                    .key_context(umark_source_editor::KEY_CONTEXT)
                    .flex_1()
                    .min_h(px(320.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .overflow_hidden()
                    .track_focus(&self.editor.read(cx).focus_handle(cx))
                    .child(self.editor.clone()),
            )
    }
}

impl SourceEditorDemo {
    fn render_find_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let match_label = match self.editor.read(cx).search_result() {
            Some(result) if result.is_empty() => String::from("No matches"),
            Some(result) => format!("{} / {}", result.current_index() + 1, result.len()),
            None => String::from("Find"),
        };
        h_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .child(Input::new(&self.find_input.clone())),
            )
            .child(
                div()
                    .min_w(px(72.))
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(match_label),
            )
            .child(
                Button::new("find-prev")
                    .label("<")
                    .on_click(cx.listener(Self::find_previous)),
            )
            .child(
                Button::new("find-next")
                    .label(">")
                    .on_click(cx.listener(Self::find_next)),
            )
            .child(
                div()
                    .w(px(160.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .child(Input::new(&self.replace_input.clone())),
            )
            .child(
                Button::new("replace-current")
                    .label("Replace")
                    .on_click(cx.listener(Self::replace_current)),
            )
            .child(
                Button::new("close-find")
                    .label("Close")
                    .on_click(cx.listener(Self::close_find)),
            )
    }
}

impl std::fmt::Debug for DemoDiagnostics {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DemoDiagnostics")
            .field("revision", &self.revision)
            .finish()
    }
}

fn render_diagnostics(
    diagnostics: &DemoDiagnostics,
    cx: &Context<SourceEditorDemo>,
) -> impl IntoElement {
    let rows: Vec<(String, String)> = vec![
        ("Revision".into(), diagnostics.revision.to_string()),
        (
            "Bytes / Lines".into(),
            format!("{} / {}", diagnostics.bytes, diagnostics.lines),
        ),
        ("Selection UTF-8".into(), diagnostics.selection_utf8.clone()),
        (
            "Selection UTF-16".into(),
            diagnostics.selection_utf16.clone(),
        ),
        (
            "Composition".into(),
            if diagnostics.composition_active {
                format!("Active: {:?}", diagnostics.composition_text)
            } else {
                "Inactive".into()
            },
        ),
        (
            "History undo/redo".into(),
            format!("{} / {}", diagnostics.can_undo, diagnostics.can_redo),
        ),
        ("Focused".into(), diagnostics.focused.to_string()),
        ("Last error".into(), diagnostics.last_error.clone()),
    ];

    h_flex()
        .w_full()
        .gap_6()
        .flex_wrap()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .children(rows.into_iter().map(|(label, value)| {
            v_flex()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .child(div().text_sm().font_medium().child(value))
        }))
}
