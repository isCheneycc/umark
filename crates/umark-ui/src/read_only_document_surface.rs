//! Product Source surface for one loaded Markdown document.
//!
//! The surface owns no text. It renders the session's existing formal Source
//! Editor entity and a find control; the editor and the session therefore
//! continue to share the single `Entity<DocumentBuffer>` created after load.
//! Persistence remains owned by the document session and shell, not by this
//! renderer-only wrapper.

use gpui::{
    AppContext as _, ClickEvent, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use gpui_component::{
    ActiveTheme as _, StyledExt as _,
    button::Button,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};

const SOURCE_MODE_LABEL: &str = "SOURCE";
const SOURCE_MODE_TOOLTIP: &str =
    "Source mode. Editing availability follows the document safety state.";

/// Source-mode wrapper around a formal Source Editor.
pub struct DocumentSourceSurface {
    editor: Entity<umark_source_editor::SourceEditor>,
    find_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl DocumentSourceSurface {
    /// Binds a find UI to an already-created editor without creating text.
    pub fn new(
        editor: Entity<umark_source_editor::SourceEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let find_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Find in this Markdown file"));
        let subscriptions = vec![cx.subscribe_in(
            &find_input,
            window,
            |this, state, event: &InputEvent, inner_window, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = state.read(cx).value().to_string();
                    this.editor.update(cx, |editor, update_cx| {
                        editor.set_find_open(true, inner_window, update_cx);
                        editor.set_find_query(&query, update_cx);
                    });
                    cx.notify();
                }
            },
        )];

        Self {
            editor,
            find_input,
            _subscriptions: subscriptions,
        }
    }

    /// Returns the existing Source Editor entity used by the session.
    #[must_use]
    pub const fn editor(&self) -> &Entity<umark_source_editor::SourceEditor> {
        &self.editor
    }

    /// Moves keyboard focus into the document editor.
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.focus(window, cx));
    }

    fn focus_editor_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_editor(window, cx);
    }

    fn find_previous(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.find_previous(cx);
            editor.select_current_match(cx);
        });
    }

    fn find_next(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            editor.find_next(cx);
            editor.select_current_match(cx);
        });
    }
}

impl Render for DocumentSourceSurface {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let match_label = match self.editor.read(cx).search_result() {
            Some(result) if result.is_empty() => String::from("No matches"),
            Some(result) => format!("{} / {}", result.current_index() + 1, result.len()),
            None => String::from("Find"),
        };

        v_flex()
            .size_full()
            .min_h_0()
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .h(px(40.0))
                    .w_full()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .id("source-mode-label")
                            .text_xs()
                            .font_semibold()
                            .text_color(cx.theme().muted_foreground)
                            .tooltip(|window, cx| {
                                gpui_component::tooltip::Tooltip::new(SOURCE_MODE_TOOLTIP)
                                    .build(window, cx)
                            })
                            .child(SOURCE_MODE_LABEL),
                    )
                    .child(
                        div()
                            .flex_1()
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .child(Input::new(&self.find_input)),
                    )
                    .child(
                        div()
                            .min_w(px(64.0))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(match_label),
                    )
                    .child(
                        Button::new("source-find-previous")
                            .label("↑")
                            .tooltip("Previous Match")
                            .on_click(cx.listener(Self::find_previous)),
                    )
                    .child(
                        Button::new("source-find-next")
                            .label("↓")
                            .tooltip("Next Match")
                            .on_click(cx.listener(Self::find_next)),
                    )
                    .child(
                        Button::new("source-focus-editor")
                            .label("Focus")
                            .tooltip("Focus the Source Editor")
                            .on_click(cx.listener(Self::focus_editor_click)),
                    ),
            )
            .child(
                div()
                    .id("source-editor-container")
                    .key_context(umark_source_editor::KEY_CONTEXT)
                    .min_h_0()
                    .flex_1()
                    .overflow_hidden()
                    .track_focus(&self.editor.read(cx).focus_handle(cx))
                    .child(self.editor.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{SOURCE_MODE_LABEL, SOURCE_MODE_TOOLTIP};

    #[test]
    fn product_source_surface_label_is_honest_for_all_safety_modes() {
        assert_eq!(SOURCE_MODE_LABEL, "SOURCE");
        assert!(!SOURCE_MODE_LABEL.contains("EDITABLE"));
        assert!(SOURCE_MODE_TOOLTIP.contains("safety state"));
    }
}
