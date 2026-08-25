//! Source Editor Core Demo: the formal product entry for Step 6B.
//!
//! Receives one shell-owned `Entity<DocumentBuffer>` and hands it to the
//! formal [`umark_source_editor::SourceEditor`]. The same entity could later
//! drive a Rich Editor;
//! the demo exists to exercise typing, IME, undo/redo, and viewport behavior
//! on real macOS input.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AppContext as _, ClickEvent, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Task, Window, div, prelude::*, px,
};
use gpui_component::{
    ActiveTheme as _, StyledExt as _, button::Button, button::ButtonVariants as _, h_flex, v_flex,
};

use gpui_component::input::{Input, InputState};
use umark_document::{AnchorBias, DocumentBuffer, DocumentRevision, Selection};
use umark_preview::{NativePreview, PreviewEvent, PreviewLinkKind};
use umark_theme::{ThemeId, UmarkTheme};
use umark_workspace::{
    AnalysisCompletionAcceptance, AnalysisDebounceOutcome, AnalysisRequestToken,
    DocumentAnalysisSession, DocumentAnalysisState, DocumentOutlineEntry, PreviewRevealRequest,
};

use crate::{
    document_session::PreviewDocumentGeneration,
    read_only_document_surface::{render_input_menu_adapter, render_source_editor_menu_adapter},
};

const DEMO_PARSE_DEBOUNCE: Duration = Duration::from_millis(60);

/// Presentation lanes retained only by the development Source Editor demo.
///
/// Product tabs use `Edit`, `Preview`, and `Split`; the raw Source-only lane
/// deliberately lives outside that product mode model.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SourceEditorDevelopmentViewMode {
    /// Raw Markdown Source Editor diagnostics.
    #[default]
    Source,
    /// Native Preview driven by the demo's accepted parse.
    Preview,
}

/// The formal Source Editor demo surface.
pub struct SourceEditorDemo {
    document: Entity<DocumentBuffer>,
    editor: Entity<umark_source_editor::SourceEditor>,
    find_input: Entity<InputState>,
    replace_input: Entity<InputState>,
    analysis: DocumentAnalysisSession,
    preview: Entity<NativePreview>,
    view_mode: SourceEditorDevelopmentViewMode,
    projected_revision: Option<DocumentRevision>,
    preview_generation: PreviewDocumentGeneration,
    outline_rows: Vec<DocumentOutlineEntry>,
    source_heading: Option<PreviewRevealRequest>,
    preview_heading: Option<PreviewRevealRequest>,
    debounce_task: Option<Task<()>>,
    preview_subscription: Option<Subscription>,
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
        let editor_theme = theme.clone();
        let editor_document = document.clone();
        let editor = cx.new(|cx| {
            umark_source_editor::SourceEditor::new(
                editor_document.clone(),
                editor_theme.clone(),
                window,
                cx,
            )
        });
        let preview = cx.new(move |cx| NativePreview::new(Arc::new(Default::default()), theme, cx));

        let find_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Find (Cmd+G next, Cmd+Shift+G previous)")
        });
        let replace_input = cx.new(|cx| InputState::new(window, cx).placeholder("Replace with"));
        let subscriptions = vec![
            cx.observe(&document, |_, _, cx| {
                cx.notify();
            }),
            cx.subscribe_in(
                &editor,
                window,
                |this, _, event: &umark_source_editor::SourceEditorEvent, _, cx| {
                    this.handle_source_event(*event, cx);
                },
            ),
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

        let this = Self {
            document,
            editor,
            find_input,
            replace_input,
            analysis: DocumentAnalysisSession::new_development_demo(),
            preview,
            view_mode: SourceEditorDevelopmentViewMode::Source,
            projected_revision: None,
            preview_generation: PreviewDocumentGeneration::INITIAL,
            outline_rows: Vec::new(),
            source_heading: None,
            preview_heading: None,
            debounce_task: None,
            preview_subscription: None,
            status: String::from("Development surface over one shell-owned DocumentBuffer"),
            _subscriptions: subscriptions,
        };
        cx.defer_in(window, |this, _, cx| {
            let revision = this.document.read(cx).revision();
            this.schedule_analysis(revision, cx);
        });
        this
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

    /// Returns the persistent native Preview entity.
    #[must_use]
    pub const fn preview(&self) -> &Entity<NativePreview> {
        &self.preview
    }

    /// Current Source/Preview choice for the development document.
    #[must_use]
    pub const fn view_mode(&self) -> SourceEditorDevelopmentViewMode {
        self.view_mode
    }

    /// Current projected Preview generation used to reject delayed UI events.
    #[must_use]
    pub const fn preview_generation(&self) -> PreviewDocumentGeneration {
        self.preview_generation
    }

    /// Switches the demo surface without recreating either entity.
    pub fn set_view_mode(
        &mut self,
        mode: SourceEditorDevelopmentViewMode,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.view_mode == mode {
            return false;
        }
        self.view_mode = mode;
        cx.notify();
        true
    }

    /// Accepted Outline rows used by the Shell's virtual sidebar.
    #[must_use]
    pub fn outline_rows(&self) -> &[DocumentOutlineEntry] {
        &self.outline_rows
    }

    /// Current heading for the currently visible demo surface.
    #[must_use]
    pub fn current_heading(&self) -> Option<PreviewRevealRequest> {
        match self.view_mode {
            SourceEditorDevelopmentViewMode::Source => self.source_heading,
            SourceEditorDevelopmentViewMode::Preview => self.preview_heading,
        }
    }

    /// Latest renderer-neutral analysis state.
    #[must_use]
    pub const fn analysis_state(&self) -> &DocumentAnalysisState {
        self.analysis.state()
    }

    /// Whether at least one successful parse is available for last-good UI.
    #[must_use]
    pub fn has_accepted_analysis(&self) -> bool {
        self.analysis.current_revision().is_some()
    }

    /// Reveals an accepted heading in the existing Source Editor.
    pub fn reveal_source_heading(
        &mut self,
        reveal: PreviewRevealRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.analysis.current_revision() != Some(self.document.read(cx).revision()) {
            return false;
        }
        let selection = Selection::collapsed_at(reveal.source_span.start(), AnchorBias::After);
        self.editor.update(cx, |editor, cx| {
            editor.set_selection(selection, cx);
            editor.reveal_offset(reveal.source_span.start().get(), cx);
            editor.focus(window, cx);
        });
        self.source_heading = Some(reveal);
        cx.notify();
        true
    }

    /// Reveals an accepted heading in the existing native Preview.
    pub fn reveal_preview_heading(
        &mut self,
        reveal: PreviewRevealRequest,
        cx: &mut Context<Self>,
    ) -> bool {
        self.preview
            .update(cx, |preview, cx| preview.reveal_node(reveal.heading_id, cx))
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
        let editor_changed = self
            .editor
            .update(cx, |editor, cx| editor.set_theme(theme.clone(), cx));
        let preview_changed = self
            .preview
            .update(cx, |preview, cx| preview.set_theme(theme, cx));
        let changed = editor_changed || preview_changed;
        if changed {
            cx.notify();
        }
        changed
    }

    fn handle_source_event(
        &mut self,
        event: umark_source_editor::SourceEditorEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            umark_source_editor::SourceEditorEvent::DocumentChanged { revision } => {
                self.schedule_analysis(revision, cx);
            }
            umark_source_editor::SourceEditorEvent::SelectionChanged { selection } => {
                self.source_heading = if self.analysis.current_revision()
                    == Some(self.document.read(cx).revision())
                {
                    self.analysis
                        .reveal_for_source_offset(selection.head.offset)
                } else {
                    None
                };
                cx.notify();
            }
            umark_source_editor::SourceEditorEvent::CompositionChanged => {
                let (composition_active, revision) = {
                    let document = self.document.read(cx);
                    (document.composition().is_some(), document.revision())
                };
                if composition_active {
                    self.debounce_task.take();
                    self.analysis.invalidate_debounced_request();
                    if let Some(invalidation) = self.analysis.invalidate_pending_parse() {
                        eprintln!(
                            "Umark demo preview parse invalidated: reason=composition-began classification={invalidation:?}"
                        );
                    }
                    self.status = String::from("Preview waits for IME composition to finish");
                    cx.notify();
                } else {
                    self.schedule_analysis(revision, cx);
                }
            }
            umark_source_editor::SourceEditorEvent::FocusChanged { .. } => {}
            umark_source_editor::SourceEditorEvent::ScrollPositionChanged => {}
            umark_source_editor::SourceEditorEvent::RequestRevealSelection => {
                self.editor
                    .update(cx, |editor, cx| editor.reveal_selection(cx));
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
                self.status = format!("Preview scheduling failed: {error}");
                cx.notify();
                return;
            }
        };
        self.debounce_task.take();
        let timer = cx.background_executor().timer(DEMO_PARSE_DEBOUNCE);
        self.debounce_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            if let Err(error) = this.update(cx, move |this, cx| {
                this.fire_analysis_token(token, cx);
            }) {
                eprintln!("Umark demo parse debounce lost its entity: {error}");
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
                    self.status = format!("Preview snapshot unavailable: {error}");
                    cx.notify();
                    return;
                }
            }
        };
        let outcome = match self.analysis.prepare_debounced_default(token, snapshot) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.status = format!("Preview preparation failed: {error}");
                cx.notify();
                return;
            }
        };
        match outcome {
            AnalysisDebounceOutcome::Prepared(preparation) => {
                if let Some(job) = preparation.into_job() {
                    let task = cx.background_executor().spawn(async move { job.run() });
                    cx.spawn(async move |this, cx| {
                        let completion = task.await;
                        if let Err(error) = this.update(cx, move |this, cx| {
                            let completion_revision = completion.revision();
                            let (composition_active, revision_is_current) = {
                                let current = this.document.read(cx);
                                (
                                    current.composition().is_some(),
                                    current.revision() == completion.revision(),
                                )
                            };
                            if composition_active {
                                if let Some(invalidation) =
                                    this.analysis.invalidate_pending_parse()
                                {
                                    eprintln!(
                                        "Umark demo preview parse invalidated: revision={} reason=composition-active classification={invalidation:?}",
                                        completion_revision.get()
                                    );
                                }
                                eprintln!(
                                    "Umark demo preview parse ignored: revision={} reason=composition-active",
                                    completion_revision.get()
                                );
                                return;
                            }
                            if !revision_is_current {
                                eprintln!(
                                    "Umark demo preview parse ignored: revision={} reason=document-not-current",
                                    completion_revision.get()
                                );
                                return;
                            }
                            match this.analysis.accept_classified(completion) {
                                AnalysisCompletionAcceptance::Accepted => {
                                    this.apply_accepted_analysis(cx);
                                }
                                AnalysisCompletionAcceptance::StaleRevision
                                | AnalysisCompletionAcceptance::StaleGeneration => eprintln!(
                                    "Umark demo preview parse ignored: revision={} reason=stale",
                                    completion_revision.get()
                                ),
                                AnalysisCompletionAcceptance::ForeignCoordinator
                                | AnalysisCompletionAcceptance::Duplicate => {
                                    this.status = format!(
                                        "Preview rejected an invalid parser completion for revision {}",
                                        completion_revision.get()
                                    );
                                    cx.notify();
                                }
                            }
                        }) {
                            eprintln!("Umark demo parse completion lost its entity: {error}");
                        }
                    })
                    .detach();
                }
            }
            AnalysisDebounceOutcome::Rejected(reason) => {
                self.status = format!("Preview request rejected: {reason:?}");
                cx.notify();
            }
        }
    }

    fn apply_accepted_analysis(&mut self, cx: &mut Context<Self>) {
        let Some(revision) = self.analysis.current_revision() else {
            self.status = String::from("Preview parse produced no accepted revision");
            cx.notify();
            return;
        };
        if self.projected_revision == Some(revision) {
            return;
        }
        let generation = match self.preview_generation.checked_next() {
            Ok(generation) => generation,
            Err(error) => {
                self.status = format!("Preview generation failed: {error}");
                cx.notify();
                return;
            }
        };
        let Some(document) = self.analysis.current_render_document() else {
            self.status = String::from("Accepted parse has no render document");
            cx.notify();
            return;
        };

        self.preview_generation = generation;
        self.projected_revision = Some(revision);
        self.outline_rows = self.analysis.flattened_outline();
        self.source_heading = self
            .analysis
            .reveal_for_source_offset(self.editor.read(cx).selection().head.offset);
        self.preview_heading = None;

        self.preview_subscription = Some(cx.subscribe(
            &self.preview,
            move |this, _, event: &PreviewEvent, cx| {
                this.handle_preview_event(generation, event.clone(), cx);
            },
        ));
        let projected = self
            .preview
            .update(cx, |preview, cx| preview.set_document(document, cx));
        if projected {
            self.status = format!("Native Preview ready for revision {}", revision.get());
        } else {
            self.status = format!(
                "Accepted Preview projection invariant failed: session={} generation={} revision={}",
                self.analysis.session_id().get(),
                generation.get(),
                revision.get()
            );
            eprintln!("Umark demo: {}", self.status);
        }
        cx.notify();
    }

    fn handle_preview_event(
        &mut self,
        generation: PreviewDocumentGeneration,
        event: PreviewEvent,
        cx: &mut Context<Self>,
    ) {
        if generation != self.preview_generation {
            eprintln!(
                "Umark demo preview event ignored: event-generation={} current-generation={} reason=stale-generation",
                generation.get(),
                self.preview_generation.get()
            );
            return;
        }
        match event {
            PreviewEvent::FocusChanged { .. } => {}
            PreviewEvent::VisibleHeadingChanged(heading) => {
                self.preview_heading =
                    heading.and_then(|id| self.analysis.preview_reveal_request(id));
            }
            PreviewEvent::LinkActivated(link) => match link.kind {
                PreviewLinkKind::InDocumentAnchor => {
                    let Some(anchor) = link.destination.strip_prefix('#') else {
                        self.status = String::from("Malformed in-document anchor rejected");
                        cx.notify();
                        return;
                    };
                    if let Some(reveal) = self.analysis.reveal_for_anchor(anchor) {
                        let revealed = self
                            .preview
                            .update(cx, |preview, cx| preview.reveal_node(reveal.heading_id, cx));
                        if !revealed {
                            self.status = format!(
                                "Preview anchor mapping is no longer current (generation {}, node {})",
                                generation.get(),
                                reveal.heading_id.get()
                            );
                        }
                    } else {
                        self.status = String::from("Preview anchor was not found");
                    }
                }
                PreviewLinkKind::ExternalHttp | PreviewLinkKind::ExternalMail => {
                    match umark_macos::external_url::CheckedExternalUrl::parse(&link.destination) {
                        Ok(url) => {
                            cx.open_url(url.as_str());
                            self.status = String::from("External link submitted to macOS");
                        }
                        Err(error) => {
                            self.status = format!("External link rejected: {error}");
                        }
                    }
                }
                PreviewLinkKind::RelativeDocument | PreviewLinkKind::RelativeResource => {
                    self.status = String::from(
                        "Relative links are unavailable in the development-only loose demo",
                    );
                }
                PreviewLinkKind::UnsupportedScheme => {
                    self.status = String::from("Unsafe or unsupported link scheme rejected");
                }
            },
            PreviewEvent::CopyCodeRequested(_) => {
                self.status = String::from("Code copied without changing the document");
            }
            PreviewEvent::ImageResourceRequested { node_id, .. } => {
                let recorded = self.preview.update(cx, |preview, cx| {
                    preview.set_image_failed(
                        node_id,
                        String::from("The development demo has no backing file directory"),
                        cx,
                    )
                });
                if !recorded {
                    self.status = format!(
                        "Preview image node is no longer current (generation {}, node {})",
                        generation.get(),
                        node_id.get()
                    );
                }
            }
            PreviewEvent::ImageRevealRequested { .. } => {
                self.status = String::from(
                    "The development-only Preview has no backing image path to reveal",
                );
            }
            PreviewEvent::ScrollPositionChanged => {}
        }
        cx.notify();
    }

    /// Moves keyboard focus into the formal Source Editor.
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.focus(window, cx));
    }

    /// Focuses the already-existing surface selected by the mode chrome.
    pub fn focus_active_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.view_mode {
            SourceEditorDevelopmentViewMode::Source => self.focus_editor(window, cx),
            SourceEditorDevelopmentViewMode::Preview => cx.focus_view(&self.preview, window),
        }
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

    fn retry_analysis(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let snapshot = {
            let document = self.document.read(cx);
            if document.composition().is_some() {
                self.status = String::from("Preview waits for IME composition to finish");
                cx.notify();
                return;
            }
            match document.committed_snapshot() {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    self.status = format!("Preview retry snapshot unavailable: {error}");
                    cx.notify();
                    return;
                }
            }
        };
        let preparation = match self.analysis.retry_default(snapshot) {
            Ok(preparation) => preparation,
            Err(error) => {
                self.status = format!("Preview retry failed to start: {error}");
                cx.notify();
                return;
            }
        };
        let Some(job) = preparation.into_job() else {
            self.status = String::from("Preview retry did not create new parser work");
            cx.notify();
            return;
        };
        let task = cx.background_executor().spawn(async move { job.run() });
        cx.spawn(async move |this, cx| {
            let completion = task.await;
            if let Err(error) = this.update(cx, move |this, cx| {
                let completion_revision = completion.revision();
                let (composition_active, revision_is_current) = {
                    let current = this.document.read(cx);
                    (
                        current.composition().is_some(),
                        current.revision() == completion_revision,
                    )
                };
                if composition_active {
                    if let Some(invalidation) = this.analysis.invalidate_pending_parse() {
                        eprintln!(
                            "Umark demo preview retry invalidated: revision={} reason=composition-active classification={invalidation:?}",
                            completion_revision.get()
                        );
                    }
                    eprintln!(
                        "Umark demo preview retry ignored: revision={} reason=composition-active",
                        completion_revision.get()
                    );
                    return;
                }
                if !revision_is_current {
                    eprintln!(
                        "Umark demo preview retry ignored: revision={} reason=document-not-current",
                        completion_revision.get()
                    );
                    return;
                }
                match this.analysis.accept_classified(completion) {
                    AnalysisCompletionAcceptance::Accepted => this.apply_accepted_analysis(cx),
                    AnalysisCompletionAcceptance::StaleRevision
                    | AnalysisCompletionAcceptance::StaleGeneration => eprintln!(
                        "Umark demo preview retry ignored: revision={} reason=stale",
                        completion_revision.get()
                    ),
                    AnalysisCompletionAcceptance::ForeignCoordinator
                    | AnalysisCompletionAcceptance::Duplicate => {
                        this.status = format!(
                            "Preview retry rejected an invalid parser completion for revision {}",
                            completion_revision.get()
                        );
                        cx.notify();
                    }
                }
            }) {
                eprintln!("Umark demo parse retry completion lost its entity: {error}");
            }
        })
        .detach();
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
        if self.view_mode == SourceEditorDevelopmentViewMode::Preview {
            let retry_available =
                matches!(self.analysis.state(), DocumentAnalysisState::Failed { .. });
            let state_label = match self.analysis.state() {
                DocumentAnalysisState::Unparsed => "Preparing preview…",
                DocumentAnalysisState::Pending { .. } if self.projected_revision.is_some() => {
                    "Updating preview…"
                }
                DocumentAnalysisState::Pending { .. } => "Preparing preview…",
                DocumentAnalysisState::Ready { .. } => "Native Preview · Development Demo",
                DocumentAnalysisState::Failed {
                    last_good: Some(_), ..
                } => "Latest parse failed · showing last good preview",
                DocumentAnalysisState::Failed {
                    last_good: None, ..
                } => "Preview unavailable",
            };
            let mut surface = v_flex()
                .size_full()
                .min_h_0()
                .bg(cx.theme().background)
                .text_color(cx.theme().foreground)
                .child(
                    h_flex()
                        .h(px(36.0))
                        .w_full()
                        .flex_none()
                        .items_center()
                        .px_3()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(state_label),
                        )
                        .when(retry_available, |bar| {
                            bar.child(
                                Button::new("retry-demo-preview-analysis")
                                    .label("Retry")
                                    .on_click(cx.listener(Self::retry_analysis)),
                            )
                        }),
                );
            if self.projected_revision.is_some() {
                surface = surface.child(
                    div()
                        .min_h_0()
                        .flex_1()
                        .overflow_hidden()
                        .child(self.preview.clone()),
                );
            } else {
                surface = surface.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(state_label),
                );
            }
            return surface.into_any_element();
        }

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
            .child(render_source_editor_menu_adapter(
                self.editor.clone(),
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
                    .child(self.editor.clone())
                    .into_any_element(),
                true,
                cx,
            ))
            .into_any_element()
    }
}

impl SourceEditorDemo {
    fn render_find_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let match_label = match self.editor.read(cx).search_result() {
            Some(result) if result.is_empty() => String::from("No matches"),
            Some(result) => format!("{} / {}", result.current_index() + 1, result.len()),
            None => String::from("Find"),
        };
        h_flex()
            .w_full()
            .gap_2()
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
                        .child(Input::new(&self.find_input.clone()))
                        .into_any_element(),
                    cx,
                )),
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
                div().w(px(160.)).child(render_input_menu_adapter(
                    self.replace_input.clone(),
                    div()
                        .w_full()
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .child(Input::new(&self.replace_input.clone()))
                        .into_any_element(),
                    cx,
                )),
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
