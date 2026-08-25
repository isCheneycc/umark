//! Development-only integration surface for the source-driven Rich Editor.
//!
//! The surface owns one persistent editor over one shell-owned document
//! entity. Markdown analysis always runs off the UI thread and only an
//! accepted, current `Arc<ParsedDocument>` may update the editor projection.

use std::time::Duration;

use gpui::{
    AppContext as _, ClickEvent, Context, Entity, ParentElement as _, Render, Styled as _,
    Subscription, Task, Window, div, prelude::*, px,
};
use gpui_component::{
    ActiveTheme as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Escape, Input, InputEvent, InputState},
    v_flex,
};
use umark_document::{DocumentBuffer, DocumentRevision, Selection};
use umark_rich_editor::{LinkEditDescriptor, RichEditor, RichEditorEvent};
use umark_theme::{ThemeId, UmarkTheme};
use umark_workspace::{
    AnalysisCompletionAcceptance, AnalysisDebounceOutcome, AnalysisRequestToken,
    DocumentAnalysisSession, DocumentAnalysisState,
};

use crate::{
    actions::{CancelRichLinkEdit, RICH_LINK_EDIT_KEY_CONTEXT},
    read_only_document_surface::render_input_menu_adapter,
};

const DEMO_PARSE_DEBOUNCE: Duration = Duration::from_millis(60);

/// Source fixture used only by the Debug Rich Editor surface.
pub const RICH_EDITOR_DEMO_TEXT: &str = r#"# Umark Rich Editor

Paragraph and heading editing share one source-backed document.

## 中文输入与 Emoji 😀

在这里测试原生中文输入、光标和选择。

Select text and use Cmd+B, Cmd+I, or Cmd+K. Edit [this link](https://example.com) without leaving source-backed Rich mode.

<umark-demo-raw>
Raw fallback remains honest source text.
</umark-demo-raw>
"#;

/// Debug-only Rich Editor surface with revision-aware background analysis.
pub struct RichEditorDemo {
    document: Entity<DocumentBuffer>,
    editor: Entity<RichEditor>,
    link_input: Entity<InputState>,
    pending_link_edit: Option<PendingLinkEdit>,
    link_error: Option<String>,
    analysis: DocumentAnalysisSession,
    projected_revision: Option<DocumentRevision>,
    debounce_task: Option<Task<()>>,
    status: String,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingLinkEdit {
    selection: Selection,
    existing: Option<LinkEditDescriptor>,
}

impl PendingLinkEdit {
    const fn title(&self) -> &'static str {
        if self.existing.is_some() {
            "Edit link destination"
        } else {
            "Create link"
        }
    }

    fn initial_destination(&self) -> &str {
        self.existing
            .as_ref()
            .map_or("", |descriptor| descriptor.destination.as_str())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum LinkDestinationSubmission {
    Cancel,
    Confirm(String),
}

fn classify_link_destination(raw_destination: &str) -> LinkDestinationSubmission {
    if raw_destination.is_empty() {
        LinkDestinationSubmission::Cancel
    } else {
        LinkDestinationSubmission::Confirm(raw_destination.to_owned())
    }
}

impl RichEditorDemo {
    /// Creates one persistent Rich Editor over the supplied document entity.
    ///
    /// The editor starts without a fabricated parse result. Initial parsing is
    /// deferred and performed through the background analysis coordinator.
    pub fn new(
        document: Entity<DocumentBuffer>,
        theme: UmarkTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor_document = document.clone();
        let editor = cx.new(|cx| RichEditor::new_pending(editor_document, theme, window, cx));
        let link_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com"));
        let subscriptions = vec![
            cx.observe(&document, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &editor,
                window,
                |this, _, event: &RichEditorEvent, inner_window, cx| {
                    this.handle_editor_event(event.clone(), inner_window, cx);
                },
            ),
            cx.subscribe_in(
                &link_input,
                window,
                |this, _, event: &InputEvent, inner_window, cx| match event {
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        this.confirm_link_edit(inner_window, cx);
                    }
                    InputEvent::Change => {
                        this.link_error = None;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => {}
                },
            ),
        ];

        let this = Self {
            document,
            editor,
            link_input,
            pending_link_edit: None,
            link_error: None,
            analysis: DocumentAnalysisSession::new_development_demo(),
            projected_revision: None,
            debounce_task: None,
            status: String::from("Preparing source-driven Rich Editor…"),
            _subscriptions: subscriptions,
        };
        cx.defer_in(window, |this, _, cx| {
            let revision = this.document.read(cx).revision();
            this.schedule_analysis(revision, cx);
        });
        this
    }

    /// Returns the sole source document used by this development surface.
    #[must_use]
    pub const fn document(&self) -> &Entity<DocumentBuffer> {
        &self.document
    }

    /// Returns the persistent Rich Editor entity.
    #[must_use]
    pub const fn editor(&self) -> &Entity<RichEditor> {
        &self.editor
    }

    /// Returns the most recently projected accepted revision.
    #[must_use]
    pub const fn projected_revision(&self) -> Option<DocumentRevision> {
        self.projected_revision
    }

    /// Returns whether the analysis coordinator has a last-good parse.
    #[must_use]
    pub fn has_accepted_analysis(&self) -> bool {
        self.analysis.current_revision().is_some()
    }

    /// Returns the editor's currently resolved semantic theme.
    #[must_use]
    pub fn resolved_theme_id(&self, cx: &gpui::App) -> ThemeId {
        self.editor.read(cx).resolved_theme_id().clone()
    }

    /// Updates the existing Rich Editor without replacing its entity.
    pub fn set_theme(&mut self, theme: UmarkTheme, cx: &mut Context<Self>) -> bool {
        let changed = self
            .editor
            .update(cx, |editor, cx| editor.set_theme(theme, cx));
        if changed {
            cx.notify();
        }
        changed
    }

    /// Moves keyboard focus into the persistent Rich Editor entity.
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.focus(window, cx));
    }

    fn handle_editor_event(
        &mut self,
        event: RichEditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RichEditorEvent::DocumentChanged { revision }
            | RichEditorEvent::RequestReparse { revision } => {
                self.schedule_analysis(revision, cx);
            }
            RichEditorEvent::CompositionChanged { revision, active } => {
                if active {
                    self.debounce_task.take();
                    self.analysis.invalidate_debounced_request();
                    if let Some(invalidation) = self.analysis.invalidate_pending_parse() {
                        eprintln!(
                            "Umark Rich demo parse invalidated: revision={} reason=composition-began classification={invalidation:?}",
                            revision.get()
                        );
                    }
                    self.status = String::from("Analysis waits for IME composition to finish");
                    cx.notify();
                } else {
                    self.schedule_analysis(revision, cx);
                }
            }
            RichEditorEvent::RequestEditInSplit { .. } => {
                self.status = String::from(
                    "Raw source navigation is available when formal Split mode is integrated",
                );
                cx.notify();
            }
            RichEditorEvent::RequestLinkEdit {
                selection,
                existing,
            } => {
                self.open_link_edit(selection, existing, window, cx);
            }
            RichEditorEvent::ImageResourceRequested { ticket } => {
                let result = self.editor.update(cx, |editor, cx| {
                    editor.accept_image_failed(
                        &ticket,
                        "Local images require a file-backed document session",
                        cx,
                    )
                });
                self.status = match result {
                    Ok(_) => String::from(
                        "Local image loading is unavailable in the in-memory development demo",
                    ),
                    Err(error) => format!("Rich image request failed closed: {error}"),
                };
                cx.notify();
            }
            RichEditorEvent::RequestRevealSelection => {
                let span = self.editor.read(cx).selection().ordered_span();
                self.editor
                    .update(cx, |editor, cx| editor.reveal_source_span(span, cx));
            }
            RichEditorEvent::SelectionChanged { .. }
            | RichEditorEvent::FocusChanged { .. }
            | RichEditorEvent::PendingInlineFormatChanged { .. }
            | RichEditorEvent::ProjectionChanged { .. }
            | RichEditorEvent::ScrollPositionChanged => {
                cx.notify();
            }
        }
    }

    fn open_link_edit(
        &mut self,
        selection: Selection,
        existing: Option<LinkEditDescriptor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = PendingLinkEdit {
            selection,
            existing,
        };
        let initial_destination = request.initial_destination().to_owned();
        self.pending_link_edit = Some(request);
        self.link_error = None;
        self.link_input.update(cx, |input, cx| {
            input.set_value(initial_destination, window, cx);
            input.focus(window, cx);
        });
        self.status = String::from(
            "Link destinations are stored as Markdown source and are never opened by this editor",
        );
        cx.notify();
    }

    fn confirm_link_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.pending_link_edit.clone() else {
            return;
        };
        let raw_destination = self.link_input.read(cx).value().to_string();
        let LinkDestinationSubmission::Confirm(destination) =
            classify_link_destination(&raw_destination)
        else {
            self.cancel_link_edit(window, cx);
            return;
        };

        let accepted = self.editor.update(cx, |editor, cx| {
            editor.confirm_link_edit(
                request.selection,
                request.existing.as_ref(),
                &destination,
                cx,
            )
        });
        self.finish_link_command(
            accepted,
            "Link source updated; refreshing Rich projection…",
            window,
            cx,
        );
    }

    fn remove_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.pending_link_edit.clone() else {
            return;
        };
        let Some(existing) = request.existing.as_ref() else {
            self.status = String::from("Link removal requires an exact existing link descriptor");
            self.link_error = Some(self.status.clone());
            eprintln!("Umark Rich demo: {}", self.status);
            cx.notify();
            return;
        };
        let accepted = self.editor.update(cx, |editor, cx| {
            editor.remove_link(request.selection, existing, cx)
        });
        self.finish_link_command(
            accepted,
            "Link markers removed; refreshing Rich projection…",
            window,
            cx,
        );
    }

    fn finish_link_command(
        &mut self,
        accepted: bool,
        success_status: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !accepted {
            let error = self
                .editor
                .read(cx)
                .last_error()
                .unwrap_or("link planner rejected the edit without a diagnostic");
            self.status = format!("Link edit was rejected: {error}");
            self.link_error = Some(self.status.clone());
            eprintln!("Umark Rich demo: {}", self.status);
            cx.notify();
            return;
        }
        self.pending_link_edit = None;
        self.link_error = None;
        self.status = String::from(success_status);
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn cancel_link_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_link_edit.take().is_none() {
            return;
        }
        self.link_error = None;
        self.status = String::from("Link edit cancelled without changing Markdown source");
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn confirm_link_edit_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_link_edit(window, cx);
    }

    fn cancel_link_edit_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_link_edit(window, cx);
    }

    fn remove_link_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.remove_link(window, cx);
    }

    fn cancel_link_edit_action(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_link_edit.is_some() {
            self.cancel_link_edit(window, cx);
        } else {
            cx.propagate();
        }
    }

    fn cancel_link_edit_shell_action(
        &mut self,
        _: &CancelRichLinkEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_link_edit(window, cx);
    }

    fn schedule_analysis(&mut self, revision: DocumentRevision, cx: &mut Context<Self>) {
        if self.document.read(cx).composition().is_some() {
            self.debounce_task.take();
            self.analysis.invalidate_debounced_request();
            return;
        }
        let token = match self.analysis.issue_request_token(revision) {
            Ok(token) => token,
            Err(error) => {
                self.status = format!("Rich analysis scheduling failed: {error}");
                cx.notify();
                return;
            }
        };
        self.debounce_task.take();
        self.status = if self.projected_revision.is_some() {
            String::from("Updating Rich projection…")
        } else {
            String::from("Preparing Rich projection…")
        };
        cx.notify();
        let timer = cx.background_executor().timer(DEMO_PARSE_DEBOUNCE);
        self.debounce_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            if let Err(error) = this.update(cx, move |this, cx| {
                this.fire_analysis_token(token, cx);
            }) {
                eprintln!("Umark Rich demo parse debounce lost its entity: {error}");
            }
        }));
    }

    fn fire_analysis_token(&mut self, token: AnalysisRequestToken, cx: &mut Context<Self>) {
        let snapshot = {
            let document = self.document.read(cx);
            if document.revision() != token.revision() || document.composition().is_some() {
                return;
            }
            match document.committed_snapshot() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    self.status = format!("Rich analysis snapshot unavailable: {error}");
                    cx.notify();
                    return;
                }
            }
        };
        let outcome = match self.analysis.prepare_debounced_default(token, snapshot) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.status = format!("Rich analysis preparation failed: {error}");
                cx.notify();
                return;
            }
        };
        match outcome {
            AnalysisDebounceOutcome::Prepared(preparation) => {
                let Some(job) = preparation.into_job() else {
                    return;
                };
                let task = cx.background_executor().spawn(async move { job.run() });
                cx.spawn(async move |this, cx| {
                    let completion = task.await;
                    if let Err(error) = this.update(cx, move |this, cx| {
                        let completion_revision = completion.revision();
                        let (composition_active, current_revision) = {
                            let document = this.document.read(cx);
                            (document.composition().is_some(), document.revision())
                        };
                        if composition_active {
                            if let Some(invalidation) = this.analysis.invalidate_pending_parse() {
                                eprintln!(
                                    "Umark Rich demo parse invalidated: revision={} reason=composition-active classification={invalidation:?}",
                                    completion_revision.get()
                                );
                            }
                            return;
                        }
                        if current_revision != completion_revision {
                            eprintln!(
                                "Umark Rich demo parse ignored: completion_revision={} current_revision={} reason=document-not-current",
                                completion_revision.get(),
                                current_revision.get()
                            );
                            return;
                        }
                        match this.analysis.accept_classified(completion) {
                            AnalysisCompletionAcceptance::Accepted => {
                                this.apply_accepted_analysis(cx);
                            }
                            AnalysisCompletionAcceptance::StaleRevision
                            | AnalysisCompletionAcceptance::StaleGeneration => eprintln!(
                                "Umark Rich demo parse ignored: revision={} reason=stale",
                                completion_revision.get()
                            ),
                            AnalysisCompletionAcceptance::ForeignCoordinator
                            | AnalysisCompletionAcceptance::Duplicate => {
                                record_invalid_completion(&mut this.status, completion_revision);
                                cx.notify();
                            }
                        }
                    }) {
                        eprintln!("Umark Rich demo parse completion lost its entity: {error}");
                    }
                })
                .detach();
            }
            AnalysisDebounceOutcome::Rejected(reason) => {
                self.status = format!("Rich analysis request rejected: {reason:?}");
                cx.notify();
            }
        }
    }

    fn apply_accepted_analysis(&mut self, cx: &mut Context<Self>) {
        let Some(parsed) = self.analysis.current_parsed() else {
            self.status = match self.analysis.state() {
                DocumentAnalysisState::Failed { .. } => {
                    String::from("Rich analysis failed before a usable projection was available")
                }
                _ => String::from("Accepted Rich analysis had no parsed document"),
            };
            cx.notify();
            return;
        };
        let revision = parsed.revision;
        if self.projected_revision == Some(revision) {
            if matches!(self.analysis.state(), DocumentAnalysisState::Failed { .. }) {
                self.status = String::from(
                    "Latest analysis failed; preserving the last-good Rich projection",
                );
                cx.notify();
            }
            return;
        }
        if self.document.read(cx).revision() != revision {
            eprintln!(
                "Umark Rich demo projection ignored: revision={} reason=document-not-current",
                revision.get()
            );
            return;
        }

        match self
            .editor
            .update(cx, |editor, cx| editor.set_parsed_document(parsed, cx))
        {
            Ok(_) => {
                self.projected_revision = Some(revision);
                self.status = format!("Rich projection ready for revision {}", revision.get());
            }
            Err(error) => {
                self.status = format!(
                    "Rich projection rejected revision {}: {error}",
                    revision.get()
                );
                eprintln!("Umark Rich demo: {}", self.status);
            }
        }
        cx.notify();
    }
}

fn record_invalid_completion(status: &mut String, revision: DocumentRevision) {
    *status = format!(
        "Rich analysis rejected an invalid parser completion for revision {}",
        revision.get()
    );
}

impl Render for RichEditorDemo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let link_overlay = self.pending_link_edit.as_ref().map(|request| {
            let can_remove = request.existing.is_some();
            div()
                .id("umark-rich-link-overlay")
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .left_0()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .key_context(RICH_LINK_EDIT_KEY_CONTEXT)
                .bg(cx.theme().overlay)
                .child(
                    v_flex()
                        .id("umark-rich-link-editor")
                        .w(px(420.0))
                        .max_w_full()
                        .gap_3()
                        .p_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .text_color(cx.theme().popover_foreground)
                        .child(div().text_sm().font_semibold().child(request.title()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    "The destination is preserved exactly as Markdown source. Umark does not open it from this dialog.",
                                ),
                        )
                        .children(self.link_error.as_ref().map(|error| {
                            div()
                                .text_xs()
                                .text_color(cx.theme().danger)
                                .child(error.clone())
                        }))
                        .child(
                            render_input_menu_adapter(
                                self.link_input.clone(),
                                div()
                                    .w_full()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(cx.theme().input)
                                    .px_2()
                                    .py_1()
                                    .child(Input::new(&self.link_input))
                                    .into_any_element(),
                                cx,
                            ),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .justify_end()
                                .gap_2()
                                .children(can_remove.then(|| {
                                    Button::new("rich-link-remove")
                                        .label("Remove Link")
                                        .on_click(cx.listener(Self::remove_link_click))
                                }))
                                .child(
                                    Button::new("rich-link-cancel")
                                        .label("Cancel")
                                        .on_click(cx.listener(Self::cancel_link_edit_click)),
                                )
                                .child(
                                    Button::new("rich-link-confirm")
                                        .primary()
                                        .label("Confirm")
                                        .on_click(cx.listener(Self::confirm_link_edit_click)),
                                ),
                        ),
                )
        });

        v_flex()
            .relative()
            .size_full()
            .min_h_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::cancel_link_edit_action))
            .on_action(cx.listener(Self::cancel_link_edit_shell_action))
            .child(
                h_flex()
                    .h(px(36.0))
                    .w_full()
                    .flex_none()
                    .px_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .text_sm()
                    .child("Rich Editor · Development Demo"),
            )
            .child(
                div()
                    .id("umark-rich-editor-development-surface")
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.editor.clone()),
            )
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(self.status.clone()),
            )
            .children(link_overlay)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use umark_document::{DocumentBuffer, Selection, TextAnchor, Utf8Offset};
    use umark_rich_editor::link::describe_link;
    use umark_theme::{catppuccin_macchiato, umark_light};

    use crate::theme_adapter::sync_component_theme;

    use super::{
        DEMO_PARSE_DEBOUNCE, LinkDestinationSubmission, RICH_EDITOR_DEMO_TEXT, RichEditorDemo,
        RichEditorEvent, classify_link_destination,
    };

    #[test]
    fn link_destination_submission_preserves_source_and_empty_cancels() {
        assert_eq!(
            classify_link_destination(""),
            LinkDestinationSubmission::Cancel
        );
        assert_eq!(
            classify_link_destination("javascript:alert(1)"),
            LinkDestinationSubmission::Confirm(String::from("javascript:alert(1)"))
        );
        assert_eq!(
            classify_link_destination("./文档/😀.md#标题"),
            LinkDestinationSubmission::Confirm(String::from("./文档/😀.md#标题"))
        );
        assert_eq!(
            classify_link_destination("  relative target  "),
            LinkDestinationSubmission::Confirm(String::from("  relative target  "))
        );
    }

    #[gpui::test]
    fn empty_link_confirmation_cancels_without_mutating_document(cx: &mut TestAppContext) {
        let (demo, cx) = cx.add_window_view(|window, cx| {
            sync_component_theme(&umark_light(), cx);
            let document = cx.new(|_| DocumentBuffer::from_text("selected text"));
            RichEditorDemo::new(document, umark_light(), window, cx)
        });
        let selection = Selection::new(
            TextAnchor::before(Utf8Offset::new(0)),
            TextAnchor::after(Utf8Offset::new("selected".len())),
        );
        let before_revision = demo.read_with(cx, |demo, cx| demo.document().read(cx).revision());

        demo.update_in(cx, |demo, window, cx| {
            demo.open_link_edit(selection, None, window, cx);
            assert!(demo.pending_link_edit.is_some());
            demo.confirm_link_edit(window, cx);
        });

        demo.read_with(cx, |demo, cx| {
            assert!(demo.pending_link_edit.is_none());
            let document = demo.document().read(cx);
            assert_eq!(document.revision(), before_revision);
            assert_eq!(document.materialize_text(), "selected text");
        });
    }

    #[gpui::test]
    fn dangerous_simple_scheme_is_stored_as_source_and_never_executed(cx: &mut TestAppContext) {
        const LABEL: &str = "selected text";
        const DESTINATION: &str = "javascript:alert";
        let (demo, cx) = cx.add_window_view(|window, cx| {
            sync_component_theme(&umark_light(), cx);
            let document = cx.new(|_| DocumentBuffer::from_text(LABEL));
            RichEditorDemo::new(document, umark_light(), window, cx)
        });
        cx.run_until_parked();
        cx.background_executor.advance_clock(DEMO_PARSE_DEBOUNCE);
        cx.run_until_parked();

        let selection = Selection::new(
            TextAnchor::before(Utf8Offset::new(0)),
            TextAnchor::after(Utf8Offset::new(LABEL.len())),
        );
        demo.update_in(cx, |demo, window, cx| {
            assert!(
                demo.editor
                    .update(cx, |editor, cx| editor.set_selection(selection, cx))
                    .is_ok()
            );
            demo.handle_editor_event(
                RichEditorEvent::RequestLinkEdit {
                    selection,
                    existing: None,
                },
                window,
                cx,
            );
            assert!(demo.pending_link_edit.is_some());
            demo.link_input.update(cx, |input, cx| {
                input.set_value(DESTINATION, window, cx);
            });
            demo.confirm_link_edit(window, cx);
        });

        demo.read_with(cx, |demo, cx| {
            assert!(demo.pending_link_edit.is_none());
            assert_eq!(
                demo.document().read(cx).materialize_text(),
                format!("[{LABEL}]({DESTINATION})")
            );
        });
    }

    #[gpui::test]
    fn existing_link_is_prefilled_and_removed_only_by_explicit_action(cx: &mut TestAppContext) {
        const SOURCE: &str = "[label](old)";
        let (demo, cx) = cx.add_window_view(|window, cx| {
            sync_component_theme(&umark_light(), cx);
            let document = cx.new(|_| DocumentBuffer::from_text(SOURCE));
            RichEditorDemo::new(document, umark_light(), window, cx)
        });
        cx.run_until_parked();
        cx.background_executor.advance_clock(DEMO_PARSE_DEBOUNCE);
        cx.run_until_parked();

        let selection = Selection::new(
            TextAnchor::before(Utf8Offset::new(1)),
            TextAnchor::after(Utf8Offset::new(6)),
        );
        let existing = demo.read_with(cx, |demo, cx| {
            let parsed = match demo.analysis.current_parsed() {
                Some(parsed) => parsed,
                None => panic!("background parse should provide the exact link descriptor"),
            };
            match describe_link(&demo.document().read(cx).snapshot(), &parsed, selection) {
                Ok(Some(existing)) => existing,
                Ok(None) => panic!("selection should be inside the existing link"),
                Err(error) => panic!("simple link geometry should be exact: {error:?}"),
            }
        });

        demo.update_in(cx, |demo, window, cx| {
            assert!(
                demo.editor
                    .update(cx, |editor, cx| editor.set_selection(selection, cx))
                    .is_ok()
            );
            demo.handle_editor_event(
                RichEditorEvent::RequestLinkEdit {
                    selection,
                    existing: Some(existing),
                },
                window,
                cx,
            );
            assert_eq!(demo.link_input.read(cx).value(), "old");
            demo.remove_link(window, cx);
        });

        demo.read_with(cx, |demo, cx| {
            assert!(demo.pending_link_edit.is_none());
            assert_eq!(demo.document().read(cx).materialize_text(), "label");
        });
    }

    #[gpui::test]
    fn background_parse_and_theme_change_preserve_demo_entities(cx: &mut TestAppContext) {
        let (demo, cx) = cx.add_window_view(|window, cx| {
            sync_component_theme(&umark_light(), cx);
            let document = cx.new(|_| DocumentBuffer::from_text(RICH_EDITOR_DEMO_TEXT));
            RichEditorDemo::new(document, umark_light(), window, cx)
        });
        let (document_id, editor_id) = demo.read_with(cx, |demo, _| {
            (demo.document().entity_id(), demo.editor().entity_id())
        });

        cx.run_until_parked();
        cx.background_executor.advance_clock(DEMO_PARSE_DEBOUNCE);
        cx.run_until_parked();

        demo.read_with(cx, |demo, cx| {
            assert!(demo.has_accepted_analysis());
            assert_eq!(
                demo.projected_revision(),
                Some(demo.document().read(cx).revision())
            );
            assert_eq!(demo.document().entity_id(), document_id);
            assert_eq!(demo.editor().entity_id(), editor_id);
        });

        let macchiato = catppuccin_macchiato();
        demo.update(cx, |demo, cx| {
            assert!(demo.set_theme(macchiato.clone(), cx));
        });
        demo.read_with(cx, |demo, cx| {
            assert_eq!(demo.document().entity_id(), document_id);
            assert_eq!(demo.editor().entity_id(), editor_id);
            assert_eq!(demo.resolved_theme_id(cx), macchiato.id);
        });
    }
}
