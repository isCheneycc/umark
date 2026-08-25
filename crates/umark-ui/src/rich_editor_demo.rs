//! Development-only integration surface for the source-driven Rich Editor.
//!
//! The surface owns one persistent editor over one shell-owned document
//! entity. Markdown analysis always runs off the UI thread and only an
//! accepted, current `Arc<ParsedDocument>` may update the editor projection.

use std::time::Duration;

use gpui::{
    AppContext as _, Context, Entity, ParentElement as _, Render, Styled as _, Subscription, Task,
    Window, div, prelude::*, px,
};
use gpui_component::{ActiveTheme as _, h_flex, v_flex};
use umark_document::{DocumentBuffer, DocumentRevision};
use umark_rich_editor::{RichEditor, RichEditorEvent};
use umark_theme::{ThemeId, UmarkTheme};
use umark_workspace::{
    AnalysisCompletionAcceptance, AnalysisDebounceOutcome, AnalysisRequestToken,
    DocumentAnalysisSession, DocumentAnalysisState,
};

const DEMO_PARSE_DEBOUNCE: Duration = Duration::from_millis(60);

/// Source fixture used only by the Debug Rich Editor surface.
pub const RICH_EDITOR_DEMO_TEXT: &str = r#"# Umark Rich Editor

Paragraph and heading editing share one source-backed document.

## 中文输入与 Emoji 😀

在这里测试原生中文输入、光标和选择。

<umark-demo-raw>
Raw fallback remains honest source text.
</umark-demo-raw>
"#;

/// Debug-only Rich Editor surface with revision-aware background analysis.
pub struct RichEditorDemo {
    document: Entity<DocumentBuffer>,
    editor: Entity<RichEditor>,
    analysis: DocumentAnalysisSession,
    projected_revision: Option<DocumentRevision>,
    debounce_task: Option<Task<()>>,
    status: String,
    _subscriptions: Vec<Subscription>,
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
        let subscriptions = vec![
            cx.observe(&document, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &editor,
                window,
                |this, _, event: &RichEditorEvent, _, cx| {
                    this.handle_editor_event(*event, cx);
                },
            ),
        ];

        let this = Self {
            document,
            editor,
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

    fn handle_editor_event(&mut self, event: RichEditorEvent, cx: &mut Context<Self>) {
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
            RichEditorEvent::RequestRevealSelection => {
                let span = self.editor.read(cx).selection().ordered_span();
                self.editor
                    .update(cx, |editor, cx| editor.reveal_source_span(span, cx));
            }
            RichEditorEvent::SelectionChanged { .. }
            | RichEditorEvent::FocusChanged { .. }
            | RichEditorEvent::ProjectionChanged { .. } => {
                cx.notify();
            }
        }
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
        v_flex()
            .size_full()
            .min_h_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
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
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use umark_document::DocumentBuffer;
    use umark_theme::{catppuccin_macchiato, umark_light};

    use crate::theme_adapter::sync_component_theme;

    use super::{DEMO_PARSE_DEBOUNCE, RICH_EDITOR_DEMO_TEXT, RichEditorDemo};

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
