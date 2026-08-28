//! Product Source surface for one loaded Markdown document.
//!
//! The surface owns no text. It renders the session's existing formal Source
//! Editor entity and a find control; the editor and the session therefore
//! continue to share the single `Entity<DocumentBuffer>` created after load.
//! Persistence remains owned by the document session and shell, not by this
//! renderer-only wrapper.

use std::{cell::RefCell, rc::Rc};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, ClickEvent, Context, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use gpui_base::ElementExt as _;
use gpui_component::{
    ActiveTheme as _, StyledExt as _,
    button::Button,
    h_flex,
    input::{
        Copy as InputCopy, Cut as InputCut, Input, InputEvent, InputState, Paste as InputPaste,
        Redo as InputRedo, SelectAll as InputSelectAll, Undo as InputUndo,
    },
    v_flex,
};
use umark_source_editor::actions::{
    SourceEditorCopy, SourceEditorCut, SourceEditorFindNext, SourceEditorFindOpen,
    SourceEditorFindPrevious, SourceEditorPaste, SourceEditorRedo, SourceEditorSelectAll,
    SourceEditorUndo,
};

use crate::shell::{
    MenuCopy, MenuCut, MenuFind, MenuFindNext, MenuFindPrevious, MenuPaste, MenuRedo,
    MenuSelectAll, MenuUndo,
};

const SOURCE_MODE_LABEL: &str = "SOURCE";
const SOURCE_MODE_TOOLTIP: &str =
    "Source mode. Editing availability follows the document safety state.";

/// Last concrete GPUI geometry observed for the Source surface.
///
/// The diagnostic intentionally carries no document text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DocumentSourceSurfaceLayoutDiagnostics {
    /// Whole surface bounds.
    pub root: Option<Bounds<Pixels>>,
    /// Fixed find-toolbar bounds.
    pub toolbar: Option<Bounds<Pixels>>,
    /// Remaining-height editor lane bounds.
    pub editor_lane: Option<Bounds<Pixels>>,
    /// Explicit Source Editor container bounds.
    pub editor_container: Option<Bounds<Pixels>>,
}

/// Source-mode wrapper around a formal Source Editor.
pub struct DocumentSourceSurface {
    editor: Entity<umark_source_editor::SourceEditor>,
    find_input: Entity<InputState>,
    layout_diagnostics: Rc<RefCell<DocumentSourceSurfaceLayoutDiagnostics>>,
    _subscriptions: Vec<Subscription>,
}

/// Shell-facing requests that require application-level input policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentSourceSurfaceEvent {
    /// Menu Paste must inspect public GPUI image/file clipboard entries first.
    PasteRequested,
}

impl EventEmitter<DocumentSourceSurfaceEvent> for DocumentSourceSurface {}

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
            layout_diagnostics: Rc::new(RefCell::new(
                DocumentSourceSurfaceLayoutDiagnostics::default(),
            )),
            _subscriptions: subscriptions,
        }
    }

    /// Returns the existing Source Editor entity used by the session.
    #[must_use]
    pub const fn editor(&self) -> &Entity<umark_source_editor::SourceEditor> {
        &self.editor
    }

    /// Returns the last actual layout bounds without exposing document text.
    #[must_use]
    pub fn layout_diagnostics(&self) -> DocumentSourceSurfaceLayoutDiagnostics {
        *self.layout_diagnostics.borrow()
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
        let root_diagnostics = self.layout_diagnostics.clone();
        let toolbar_diagnostics = self.layout_diagnostics.clone();
        let lane_diagnostics = self.layout_diagnostics.clone();
        let container_diagnostics = self.layout_diagnostics.clone();

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().background)
            .on_prepaint(move |bounds, _, _| {
                root_diagnostics.borrow_mut().root = Some(bounds);
            })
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
                    .on_prepaint(move |bounds, _, _| {
                        toolbar_diagnostics.borrow_mut().toolbar = Some(bounds);
                    })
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
                        div().flex_1().min_w_0().child(render_input_menu_adapter(
                            self.find_input.clone(),
                            div()
                                .w_full()
                                .border_1()
                                .border_color(cx.theme().border)
                                .rounded_md()
                                .px_2()
                                .py_1()
                                .child(Input::new(&self.find_input))
                                .into_any_element(),
                            cx,
                        )),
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
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .on_prepaint(move |bounds, _, _| {
                        lane_diagnostics.borrow_mut().editor_lane = Some(bounds);
                    })
                    .on_action(cx.listener(|_, _: &MenuPaste, _, cx| {
                        cx.emit(DocumentSourceSurfaceEvent::PasteRequested);
                    }))
                    .child(render_source_editor_menu_adapter(
                        self.editor.clone(),
                        div()
                            .id("source-editor-container")
                            .key_context(umark_source_editor::KEY_CONTEXT)
                            .size_full()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .on_prepaint(move |bounds, _, _| {
                                container_diagnostics.borrow_mut().editor_container = Some(bounds);
                            })
                            .track_focus(&self.editor.read(cx).focus_handle(cx))
                            .child(self.editor.clone())
                            .into_any_element(),
                        false,
                        cx,
                    )),
            )
    }
}

/// Wraps only a Source Editor lane in application-menu action adapters.
///
/// Keeping this wrapper below the surface's find toolbar ensures that an
/// `InputState` focus path never reaches document mutation listeners.
pub(crate) fn render_source_editor_menu_adapter<T: 'static>(
    editor: Entity<umark_source_editor::SourceEditor>,
    child: AnyElement,
    handle_paste: bool,
    cx: &mut Context<T>,
) -> AnyElement {
    let (focus, read_only) = editor.read_with(cx, |editor, cx| {
        (editor.focus_handle(cx), editor.is_read_only())
    });
    let undo_focus = focus.clone();
    let redo_focus = focus.clone();
    let cut_focus = focus.clone();
    let copy_focus = focus.clone();
    let paste_focus = focus.clone();
    let select_all_focus = focus.clone();
    let find_focus = focus.clone();
    let find_next_focus = focus.clone();
    let find_previous_focus = focus;
    div()
        .size_full()
        .min_w_0()
        .min_h_0()
        .on_action(cx.listener(move |_, _: &MenuCopy, window, cx| {
            if copy_focus.is_focused(window) {
                copy_focus.dispatch_action(&SourceEditorCopy, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuSelectAll, window, cx| {
            if select_all_focus.is_focused(window) {
                select_all_focus.dispatch_action(&SourceEditorSelectAll, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuFind, window, cx| {
            if find_focus.is_focused(window) {
                find_focus.dispatch_action(&SourceEditorFindOpen, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuFindNext, window, cx| {
            if find_next_focus.is_focused(window) {
                find_next_focus.dispatch_action(&SourceEditorFindNext, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuFindPrevious, window, cx| {
            if find_previous_focus.is_focused(window) {
                find_previous_focus.dispatch_action(&SourceEditorFindPrevious, window, cx);
            }
        }))
        .when(!read_only, |adapter| {
            adapter
                .on_action(cx.listener(move |_, _: &MenuUndo, window, cx| {
                    if undo_focus.is_focused(window) {
                        undo_focus.dispatch_action(&SourceEditorUndo, window, cx);
                    }
                }))
                .on_action(cx.listener(move |_, _: &MenuRedo, window, cx| {
                    if redo_focus.is_focused(window) {
                        redo_focus.dispatch_action(&SourceEditorRedo, window, cx);
                    }
                }))
                .on_action(cx.listener(move |_, _: &MenuCut, window, cx| {
                    if cut_focus.is_focused(window) {
                        cut_focus.dispatch_action(&SourceEditorCut, window, cx);
                    }
                }))
        })
        .when(!read_only && handle_paste, |adapter| {
            adapter.on_action(cx.listener(move |_, _: &MenuPaste, window, cx| {
                if paste_focus.is_focused(window) {
                    paste_focus.dispatch_action(&SourceEditorPaste, window, cx);
                }
            }))
        })
        .child(child)
        .into_any_element()
}

/// Wraps one component input in menu adapters scoped to that input's focus.
///
/// Input editing remains available even when the backing document is
/// read-only; the wrapper cannot dispatch a Source or Rich mutation action.
pub(crate) fn render_input_menu_adapter<T: 'static>(
    input: Entity<InputState>,
    child: AnyElement,
    cx: &mut Context<T>,
) -> AnyElement {
    let focus = input.read(cx).focus_handle(cx);
    let undo_focus = focus.clone();
    let redo_focus = focus.clone();
    let cut_focus = focus.clone();
    let copy_focus = focus.clone();
    let paste_focus = focus.clone();
    let select_all_focus = focus;
    div()
        .size_full()
        .min_w_0()
        .on_action(cx.listener(move |_, _: &MenuUndo, window, cx| {
            if undo_focus.is_focused(window) {
                undo_focus.dispatch_action(&InputUndo, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuRedo, window, cx| {
            if redo_focus.is_focused(window) {
                redo_focus.dispatch_action(&InputRedo, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuCut, window, cx| {
            if cut_focus.is_focused(window) {
                cut_focus.dispatch_action(&InputCut, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuCopy, window, cx| {
            if copy_focus.is_focused(window) {
                copy_focus.dispatch_action(&InputCopy, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuPaste, window, cx| {
            if paste_focus.is_focused(window) {
                paste_focus.dispatch_action(&InputPaste, window, cx);
            }
        }))
        .on_action(cx.listener(move |_, _: &MenuSelectAll, window, cx| {
            if select_all_focus.is_focused(window) {
                select_all_focus.dispatch_action(&InputSelectAll, window, cx);
            }
        }))
        .child(child)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use umark_document::DocumentBuffer;

    use super::{DocumentSourceSurface, SOURCE_MODE_LABEL, SOURCE_MODE_TOOLTIP};

    #[test]
    fn product_source_surface_label_is_honest_for_all_safety_modes() {
        assert_eq!(SOURCE_MODE_LABEL, "SOURCE");
        assert!(!SOURCE_MODE_LABEL.contains("EDITABLE"));
        assert!(SOURCE_MODE_TOOLTIP.contains("safety state"));
    }

    #[gpui::test]
    fn source_surface_assigns_remaining_height_to_the_existing_editor(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::init(cx);
        });
        let (surface, cx) = cx.add_window_view(|window, cx| {
            let document = cx.new(|_| DocumentBuffer::from_text("# Visible source\n"));
            let editor = cx.new(|cx| {
                umark_source_editor::SourceEditor::new(
                    document,
                    umark_theme::umark_light(),
                    window,
                    cx,
                )
            });
            DocumentSourceSurface::new(editor, window, cx)
        });

        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));

        let (layout, editor_bounds) = surface.read_with(cx, |surface, cx| {
            (
                surface.layout_diagnostics(),
                surface.editor().read(cx).viewport_bounds(),
            )
        });
        eprintln!("source surface layout: {layout:?}; editor viewport: {editor_bounds:?}");

        let Some(root) = layout.root else {
            panic!("Source root must be laid out");
        };
        let Some(toolbar) = layout.toolbar else {
            panic!("Source toolbar must be laid out");
        };
        let Some(lane) = layout.editor_lane else {
            panic!("Source editor lane must be laid out");
        };
        let Some(container) = layout.editor_container else {
            panic!("Source editor container must be laid out");
        };
        let Some(viewport) = editor_bounds else {
            panic!("Source custom element must be laid out");
        };
        assert!((f32::from(toolbar.size.height) - 40.0).abs() <= 1.0);
        assert!((f32::from(root.size.height - lane.size.height) - 40.0).abs() <= 1.0);
        assert_eq!(container.size, lane.size);
        assert_eq!(viewport.size, lane.size);
        assert!(viewport.size.width > gpui::Pixels::ZERO);
        assert!(viewport.size.height > gpui::Pixels::ZERO);
    }
}
