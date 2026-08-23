//! Formal Umark application shell.
//!
//! The shell owns renderer state, one development document entity, responsive
//! chrome, renderer-side workspace sessions, and native action routing. Disk
//! work is always moved to a background executor; the shell persists only
//! path-based DTOs through the application boundary.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, ClickEvent, Context, DragMoveEvent, Entity, EventEmitter, ExternalPaths,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, PathPromptOptions,
    Render, ScrollHandle, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, UniformListScrollHandle, Window, WindowAppearance, deferred, div,
    px, uniform_list,
};
use gpui_component::{WindowExt as _, h_flex, tooltip::Tooltip, v_flex};
use umark_document::{DocumentBuffer, LoadedDocument, load_utf8_file_blocking};
use umark_workspace::{
    DocumentSessionId, ScanAcceptance, ScanOptions, ScanPreparation, TabModel, TabOpenStatus,
    TreeNodeId, WorkspaceEntryKind, WorkspaceRestoreStateV1, WorkspaceRoot,
    WorkspaceScanCoordinator,
};

use crate::{
    actions::{
        CloseCurrentTab, CloseOtherTabs, CloseSettings, CloseTabsToRight, CycleTheme, NextTab,
        OpenAbout, OpenFile, OpenFolder, OpenSelectedWorkspaceEntry, OpenSettings, PreviousTab,
        RefreshWorkspace, RevealInFinder, SHELL_KEY_CONTEXT, ShowSourceEditorDevelopment,
        ShowWelcome, ToggleFileSidebar, ToggleOutlineSidebar, WORKSPACE_TREE_KEY_CONTEXT,
    },
    application_state::{MAX_APPLICATION_RESTORE_TABS, PersistedApplicationStateV1},
    document_session::{
        DocumentLoadAcceptance, DocumentLoadCoordinator, DocumentLoadPreparation,
        DocumentLoadState, DocumentLoadTicket, DocumentOpenErrorKind, DocumentOpenErrorView,
        ReadyDocumentSession, SessionTransition, UiDocumentSession,
    },
    document_surface::{
        SOURCE_EDITOR_DEMO_TEXT, render_document_error_surface, render_document_loading_surface,
        render_workspace_empty_document_surface, render_workspace_welcome_surface,
    },
    file_sidebar::render_workspace_file_sidebar,
    outline_sidebar::render_workspace_outline_sidebar,
    read_only_document_surface::ReadOnlyDocumentSurface,
    settings::{ThemeSelectionHandler, render_settings_content},
    shell_layout::ShellLayout,
    shell_state::{AppShellState, ShellSurface, SystemAppearance, ThemePreference},
    source_editor_demo::SourceEditorDemo,
    tab_bar::{
        DocumentTabHandlers, DocumentTabVisualState, render_document_tab, render_document_tab_bar,
        render_surface_tab,
    },
    theme_adapter::{ShellPalette, ShellTypography, sync_component_theme},
    title_bar::render_workspace_title_bar,
    workspace_ui::WorkspaceUiModel,
};

#[cfg(debug_assertions)]
use crate::{
    actions::{ShowImeSpike, ShowLowLevelInputSpike},
    ime_spike_page::ImeSpikePage,
    spike_page::SpikePage,
};

pub use umark_source_editor::actions::{
    SourceEditorCopy as MenuCopy, SourceEditorCut as MenuCut, SourceEditorFindNext as MenuFindNext,
    SourceEditorFindOpen as MenuFind, SourceEditorFindPrevious as MenuFindPrevious,
    SourceEditorPaste as MenuPaste, SourceEditorRedo as MenuRedo,
    SourceEditorSelectAll as MenuSelectAll, SourceEditorUndo as MenuUndo,
};

/// Whether development-only shell actions are present in this build.
pub const DEVELOPER_ACTIONS_ENABLED: bool = cfg!(debug_assertions);

/// Structural shell change that should schedule a debounced application-state write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UmarkShellEvent {
    /// Theme, sidebar, workspace, expansion, tab order, or active tab changed.
    PersistenceChanged,
    /// The path-only saved state was synchronously merged with current user
    /// intent and is safe to use as an in-flight shutdown fallback.
    RestorePrepared,
    /// Startup restore reached a terminal state and can be snapshotted safely.
    RestoreFinished,
    /// Startup restore failed before a complete merged snapshot was available.
    RestoreFailed,
}

impl EventEmitter<UmarkShellEvent> for UmarkRoot {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SidebarSide {
    Left,
    Right,
}

#[derive(Clone)]
struct SidebarResizeDrag {
    side: SidebarSide,
}

impl Render for SidebarResizeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

#[cfg(debug_assertions)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DeveloperSurface {
    ImeSpike,
    LowLevelInputSpike,
}

/// Root view for the formal Umark window.
pub struct UmarkRoot {
    state: AppShellState,
    shell_focus: gpui::FocusHandle,
    tree_focus: gpui::FocusHandle,
    tree_scroll: UniformListScrollHandle,
    tab_scroll: ScrollHandle,
    demo_document: Entity<DocumentBuffer>,
    source_editor_demo: Entity<SourceEditorDemo>,
    workspace_ui: WorkspaceUiModel,
    tabs: TabModel,
    sessions: HashMap<DocumentSessionId, UiDocumentSession>,
    read_only_surfaces: HashMap<DocumentSessionId, Entity<ReadOnlyDocumentSurface>>,
    scan_coordinator: Option<WorkspaceScanCoordinator>,
    load_coordinator: Option<DocumentLoadCoordinator>,
    workspace_root_request_loading: bool,
    workspace_root_request_error: Option<String>,
    workspace_scan_loading: bool,
    workspace_scan_error: Option<String>,
    workspace_scan_diagnostic: Option<String>,
    last_shell_error: Option<String>,
    showing_welcome: bool,
    restore_interaction_generation: u64,
    shell_preferences_touched: bool,
    workspace_root_touched: bool,
    workspace_expansion_touched: bool,
    tab_state_touched: bool,
    tab_interaction_generation: u64,
    tab_restore_permanently_invalidated: bool,
    document_intent_generation: u64,
    document_close_intents: HashMap<PathBuf, u64>,
    pending_restore_state: Option<PersistedApplicationStateV1>,
    applying_restore: bool,
    preserve_transient_surface_during_restore: bool,
    workspace_root_request_generation: u64,
    external_drop_generation: u64,
    next_external_drop_to_accept: u64,
    external_drop_epoch: u64,
    external_drop_completions:
        std::collections::BTreeMap<u64, (u64, u64, DroppedPathClassification)>,
    #[cfg(debug_assertions)]
    developer_surface: Option<DeveloperSurface>,
    #[cfg(debug_assertions)]
    ime_spike: Option<Entity<ImeSpikePage>>,
    #[cfg(debug_assertions)]
    low_level_input_spike: Option<Entity<SpikePage>>,
    _subscriptions: Vec<Subscription>,
}

impl UmarkRoot {
    /// Creates an honest Welcome shell and exactly one demo document entity.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let system_appearance = map_window_appearance(window.appearance());
        let state = AppShellState::new(system_appearance);
        sync_component_theme(&state.resolved_theme, cx);

        let demo_document = cx.new(|_| DocumentBuffer::from_text(SOURCE_EDITOR_DEMO_TEXT));
        let source_editor_demo = cx.new(|cx| {
            SourceEditorDemo::new(
                demo_document.clone(),
                state.resolved_theme.clone(),
                window,
                cx,
            )
        });
        let shell_focus = cx.focus_handle();
        let tree_focus = cx.focus_handle().tab_stop(true);
        let tree_scroll = UniformListScrollHandle::new();
        let tab_scroll = ScrollHandle::new();
        shell_focus.focus(window, cx);
        let appearance_subscription =
            cx.observe_window_appearance(window, Self::window_appearance_changed);

        let (scan_coordinator, load_coordinator, last_shell_error) = match (
            WorkspaceScanCoordinator::new(),
            DocumentLoadCoordinator::new(),
        ) {
            (Ok(scan), Ok(load)) => (Some(scan), Some(load), None),
            (scan, load) => {
                let message = format!(
                    "Workspace coordinators unavailable: scan={}; load={}",
                    result_label(&scan),
                    result_label(&load)
                );
                eprintln!("Umark shell: {message}");
                (scan.ok(), load.ok(), Some(message))
            }
        };

        Self {
            state,
            shell_focus,
            tree_focus,
            tree_scroll,
            tab_scroll,
            demo_document,
            source_editor_demo,
            workspace_ui: WorkspaceUiModel::new(),
            tabs: TabModel::new(),
            sessions: HashMap::new(),
            read_only_surfaces: HashMap::new(),
            scan_coordinator,
            load_coordinator,
            workspace_root_request_loading: false,
            workspace_root_request_error: None,
            workspace_scan_loading: false,
            workspace_scan_error: None,
            workspace_scan_diagnostic: None,
            last_shell_error,
            showing_welcome: true,
            restore_interaction_generation: 0,
            shell_preferences_touched: false,
            workspace_root_touched: false,
            workspace_expansion_touched: false,
            tab_state_touched: false,
            tab_interaction_generation: 0,
            tab_restore_permanently_invalidated: false,
            document_intent_generation: 0,
            document_close_intents: HashMap::new(),
            pending_restore_state: None,
            applying_restore: false,
            preserve_transient_surface_during_restore: false,
            workspace_root_request_generation: 0,
            external_drop_generation: 0,
            next_external_drop_to_accept: 1,
            external_drop_epoch: 0,
            external_drop_completions: std::collections::BTreeMap::new(),
            #[cfg(debug_assertions)]
            developer_surface: None,
            #[cfg(debug_assertions)]
            ime_spike: None,
            #[cfg(debug_assertions)]
            low_level_input_spike: None,
            _subscriptions: vec![appearance_subscription],
        }
    }

    /// Returns the current renderer-neutral shell state.
    #[must_use]
    pub const fn state(&self) -> &AppShellState {
        &self.state
    }

    /// Returns the single shell-owned demo document.
    #[must_use]
    pub const fn demo_document(&self) -> &Entity<DocumentBuffer> {
        &self.demo_document
    }

    /// Captures the bounded path-only state owned by the current shell.
    #[must_use]
    pub fn persistence_snapshot(&self) -> PersistedApplicationStateV1 {
        let mut expanded_directories = self
            .workspace_ui
            .expanded_paths()
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        expanded_directories.sort();
        let open_tabs = self
            .tabs
            .tabs()
            .iter()
            .map(|tab| tab.path.clone())
            .collect::<Vec<_>>();
        let active_tab = self
            .tabs
            .active()
            .and_then(|id| self.tabs.descriptor(id))
            .map(|tab| tab.path.clone());

        PersistedApplicationStateV1 {
            shell: self.state.ui_preferences(),
            workspace: WorkspaceRestoreStateV1 {
                root: self
                    .workspace_ui
                    .root()
                    .map(|root| root.canonical_path().to_path_buf()),
                expanded_directories,
                open_tabs,
                active_tab,
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        }
    }

    /// Captures the safest path-only state available for durable storage.
    ///
    /// While startup path validation is still running, this preserves the
    /// saved workspace state while reapplying every user-owned scope that has
    /// changed since launch. It therefore remains a complete shutdown
    /// fallback without pretending that unvalidated paths are already open.
    #[must_use]
    pub fn persistence_snapshot_for_storage(&self) -> PersistedApplicationStateV1 {
        let current = self.persistence_snapshot();
        match &self.pending_restore_state {
            Some(pending) => {
                merge_restore_with_user_state(
                    pending.clone(),
                    current,
                    self.shell_preferences_touched,
                    self.workspace_root_touched,
                    self.workspace_expansion_touched,
                    self.tab_state_touched,
                )
                .0
            }
            None => current,
        }
    }

    /// Applies shell preferences immediately, then restores path state without
    /// blocking the first rendered window on filesystem probes.
    pub fn restore_application_state(
        &mut self,
        state: PersistedApplicationStateV1,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_state = self.persistence_snapshot();
        let (state, restore_tabs_truncated) = merge_restore_with_user_state(
            state,
            current_state,
            self.shell_preferences_touched,
            self.workspace_root_touched,
            self.workspace_expansion_touched,
            self.tab_state_touched,
        );
        self.pending_restore_state = Some(state.clone());
        cx.emit(UmarkShellEvent::RestorePrepared);
        if restore_tabs_truncated {
            self.record_shell_error(
                format!("Startup tab merge was limited to {MAX_APPLICATION_RESTORE_TABS} paths."),
                cx,
            );
        }
        if !self.shell_preferences_touched {
            self.state
                .apply_preferences(state.shell, map_window_appearance(window.appearance()));
            cx.set_window_appearance(match state.shell.theme_preference {
                ThemePreference::System => None,
                ThemePreference::Light => Some(WindowAppearance::Light),
                ThemePreference::CatppuccinMacchiato => Some(WindowAppearance::Dark),
            });
            self.apply_resolved_theme(window, cx);
        }

        let expected_restore_interaction_generation = self.restore_interaction_generation;
        let expected_tab_interaction_generation = self.tab_interaction_generation;
        let preserve_transient_surface = self.restore_interaction_generation != 0;
        let task = cx
            .background_executor()
            .spawn(async move { prepare_restore_state_blocking(state.workspace) });
        cx.spawn_in(window, async move |this, cx| {
            let prepared = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_prepared_restore(
                    prepared,
                    expected_restore_interaction_generation,
                    expected_tab_interaction_generation,
                    preserve_transient_surface,
                    window,
                    cx,
                );
            }) {
                eprintln!("Umark restore result could not reach its window: {error}");
            }
        })
        .detach();
    }

    /// Presents an application-boundary diagnostic without a debug dump.
    pub fn report_application_diagnostic(
        &mut self,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.record_shell_error(message.into(), cx);
    }

    fn emit_persistence_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(UmarkShellEvent::PersistenceChanged);
    }

    fn mark_shell_preferences_changed(&mut self, cx: &mut Context<Self>) {
        if !self.applying_restore {
            self.shell_preferences_touched = true;
        }
        self.emit_persistence_changed(cx);
    }

    fn mark_workspace_root_changed(&mut self, cx: &mut Context<Self>) {
        if !self.applying_restore {
            self.workspace_root_touched = true;
        }
        self.emit_persistence_changed(cx);
    }

    fn mark_workspace_expansion_changed(&mut self, cx: &mut Context<Self>) {
        if !self.applying_restore {
            self.workspace_expansion_touched = true;
        }
        self.emit_persistence_changed(cx);
    }

    fn mark_tab_state_changed(&mut self, cx: &mut Context<Self>) {
        if !self.applying_restore {
            self.tab_state_touched = true;
            let Some(next_generation) = self.tab_interaction_generation.checked_add(1) else {
                self.tab_restore_permanently_invalidated = true;
                self.record_shell_error(
                    String::from(
                        "Tab interaction generation is exhausted; pending restored tabs will no longer be applied.",
                    ),
                    cx,
                );
                self.emit_persistence_changed(cx);
                return;
            };
            self.tab_interaction_generation = next_generation;
        }
        self.emit_persistence_changed(cx);
    }

    fn note_workspace_intent(&mut self, cx: &mut Context<Self>) {
        self.invalidate_pending_restore(cx);
    }

    fn next_document_intent_generation(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        let Some(next_generation) = self.document_intent_generation.checked_add(1) else {
            self.record_shell_error(
                String::from(
                    "Document intent generation is exhausted; new asynchronous opens are disabled.",
                ),
                cx,
            );
            return None;
        };
        self.document_intent_generation = next_generation;
        Some(next_generation)
    }

    fn record_document_close_intents(
        &mut self,
        canonical_paths: impl IntoIterator<Item = PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let paths = canonical_paths.into_iter().collect::<Vec<_>>();
        if paths.is_empty() {
            return;
        }
        let generation = self.next_document_intent_generation(cx).unwrap_or(u64::MAX);
        for path in paths {
            self.document_close_intents.insert(path, generation);
        }
    }

    fn invalidate_pending_restore(&mut self, cx: &mut Context<Self>) {
        let Some(next_generation) = self.restore_interaction_generation.checked_add(1) else {
            self.record_shell_error(
                String::from(
                    "Restore interaction generation is exhausted; later restore results are permanently rejected.",
                ),
                cx,
            );
            return;
        };
        self.restore_interaction_generation = next_generation;
    }

    fn record_shell_error(&mut self, message: String, cx: &mut Context<Self>) {
        eprintln!("Umark shell: {message}");
        self.last_shell_error = Some(message);
        cx.notify();
    }

    fn report_workspace_status(message: &str, cx: &mut Context<Self>) {
        eprintln!("Umark workspace: {message}");
        cx.notify();
    }

    fn clear_shell_error(&mut self) {
        self.last_shell_error = None;
    }

    fn toggle_left_sidebar(&mut self, cx: &mut Context<Self>) {
        self.state.toggle_left_sidebar();
        self.mark_shell_preferences_changed(cx);
        cx.notify();
    }

    fn toggle_right_sidebar(&mut self, cx: &mut Context<Self>) {
        self.state.toggle_right_sidebar();
        self.mark_shell_preferences_changed(cx);
        cx.notify();
    }

    fn toggle_left_click(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_left_sidebar(cx);
    }

    fn toggle_right_click(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_right_sidebar(cx);
    }

    fn toggle_left_action(
        &mut self,
        _: &ToggleFileSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_left_sidebar(cx);
    }

    fn toggle_right_action(
        &mut self,
        _: &ToggleOutlineSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right_sidebar(cx);
    }

    fn show_welcome(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalidate_pending_restore(cx);
        #[cfg(debug_assertions)]
        {
            self.developer_surface = None;
        }
        self.state.show_surface(ShellSurface::Welcome);
        self.showing_welcome = true;
        self.shell_focus.focus(window, cx);
        cx.notify();
    }

    fn show_welcome_action(
        &mut self,
        _: &ShowWelcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_welcome(window, cx);
    }

    fn show_source_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalidate_pending_restore(cx);
        #[cfg(debug_assertions)]
        {
            self.developer_surface = None;
        }
        self.state
            .show_surface(ShellSurface::SourceEditorDevelopment);
        cx.defer_in(window, |this, window, cx| {
            this.source_editor_demo
                .update(cx, |demo, cx| demo.focus_editor(window, cx));
        });
        cx.notify();
    }

    fn show_source_editor_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_source_editor(window, cx);
    }

    fn show_source_editor_action(
        &mut self,
        _: &ShowSourceEditorDevelopment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_source_editor(window, cx);
    }

    fn open_settings_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
    }

    fn open_settings_action(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
    }

    fn open_about_action(&mut self, _: &OpenAbout, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(window, cx);
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.settings_open || window.has_active_dialog(cx) {
            return;
        }

        self.state.open_settings();
        self.invalidate_pending_restore(cx);
        let shell = cx.weak_entity();
        let close_shell = shell.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let content_shell = shell.clone();
            dialog
                .title("Settings")
                .width(px(500.0))
                .max_w(px(560.0))
                .overlay(true)
                .overlay_closable(true)
                .keyboard(true)
                .on_close({
                    let close_shell = close_shell.clone();
                    move |_, _, cx| {
                        if let Some(shell) = close_shell.upgrade() {
                            shell.update(cx, |this, cx| {
                                if this.state.settings_open {
                                    this.state.close_settings();
                                    this.invalidate_pending_restore(cx);
                                    cx.notify();
                                }
                            });
                        }
                    }
                })
                .content(move |content, _, cx| {
                    let settings = content_shell.read_with(cx, |this, _| {
                        (
                            this.state.theme_preference,
                            ShellPalette::from_theme(&this.state.resolved_theme),
                        )
                    });

                    match settings {
                        Ok((preference, palette)) => {
                            let theme_shell = content_shell.clone();
                            let on_select: ThemeSelectionHandler =
                                Rc::new(move |preference, window, cx| {
                                    if let Some(shell) = theme_shell.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.set_theme_preference(preference, window, cx);
                                        });
                                    }
                                });
                            content.child(render_settings_content(preference, &palette, on_select))
                        }
                        Err(error) => {
                            let message = format!("Settings state unavailable: {error}");
                            content.child(div().child(message))
                        }
                    }
                })
        });
        cx.notify();
    }

    fn close_settings_action(
        &mut self,
        _: &CloseSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.settings_open {
            return;
        }

        if window.has_active_dialog(cx) {
            window.close_dialog(cx);
        }
        if self.state.settings_open {
            self.state.close_settings();
            self.invalidate_pending_restore(cx);
        }
        cx.notify();
    }

    fn set_theme_preference(
        &mut self,
        preference: ThemePreference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.theme_preference == preference {
            return;
        }

        self.state.set_theme_preference(preference);
        cx.set_window_appearance(match preference {
            ThemePreference::System => None,
            ThemePreference::Light => Some(WindowAppearance::Light),
            ThemePreference::CatppuccinMacchiato => Some(WindowAppearance::Dark),
        });
        self.apply_resolved_theme(window, cx);
        self.mark_shell_preferences_changed(cx);
    }

    fn cycle_theme_action(&mut self, _: &CycleTheme, window: &mut Window, cx: &mut Context<Self>) {
        let next = match self.state.theme_preference {
            ThemePreference::System => ThemePreference::Light,
            ThemePreference::Light => ThemePreference::CatppuccinMacchiato,
            ThemePreference::CatppuccinMacchiato => ThemePreference::System,
        };
        self.set_theme_preference(next, window, cx);
    }

    fn window_appearance_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.state.resolved_theme.clone();
        self.state
            .set_system_appearance(map_window_appearance(window.appearance()));
        if before != self.state.resolved_theme {
            self.apply_resolved_theme(window, cx);
        }
    }

    fn apply_resolved_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.state.resolved_theme.clone();
        sync_component_theme(&theme, cx);
        self.source_editor_demo
            .update(cx, |demo, cx| demo.set_theme(theme.clone(), cx));
        for session in self.sessions.values() {
            if let DocumentLoadState::Ready { session, .. } = &session.load_state {
                session.source_editor().update(cx, |editor, cx| {
                    editor.set_theme(theme.clone(), cx);
                });
            }
        }
        window.refresh();
        cx.notify();
    }

    fn resize_sidebar_drag(
        &mut self,
        event: &DragMoveEvent<SidebarResizeDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let requested = match event.drag(cx).side {
            SidebarSide::Left => (event.event.position.x - event.bounds.left()).as_f32(),
            SidebarSide::Right => (event.bounds.right() - event.event.position.x).as_f32(),
        };
        let result = match event.drag(cx).side {
            SidebarSide::Left => self.state.left_sidebar.resize(requested),
            SidebarSide::Right => self.state.right_sidebar.resize(requested),
        };

        match result {
            Ok(_) => {
                self.clear_shell_error();
                self.mark_shell_preferences_changed(cx);
            }
            Err(error) => {
                let message = format!("Sidebar resize rejected: {error}");
                self.record_shell_error(message, cx);
            }
        }
        cx.notify();
    }

    fn open_file_action(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_markdown_files(window, cx);
    }

    fn open_file_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_markdown_files(window, cx);
    }

    fn prompt_for_markdown_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Open Markdown Files".into()),
        });
        cx.spawn_in(window, async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                if let Err(error) = this.update_in(cx, |this, window, cx| {
                    this.prepare_document_paths(paths, window, cx);
                }) {
                    eprintln!("Umark file-panel result could not reach its window: {error}");
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                if let Err(update_error) = this.update_in(cx, |this, _, cx| {
                    this.record_shell_error(format!("Open File panel failed: {error}"), cx);
                }) {
                    eprintln!("Umark file-panel failure could not reach its window: {update_error}");
                }
            }
            Err(error) => {
                if let Err(update_error) = this.update_in(cx, |this, _, cx| {
                    this.record_shell_error(format!("Open File panel was canceled internally: {error}"), cx);
                }) {
                    eprintln!("Umark file-panel channel failure could not reach its window: {update_error}");
                }
            }
        })
        .detach();
    }

    fn open_folder_action(&mut self, _: &OpenFolder, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_workspace_folder(window, cx);
    }

    fn open_folder_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_workspace_folder(window, cx);
    }

    fn prompt_for_workspace_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Workspace Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next()
                    && let Err(error) = this.update_in(cx, |this, window, cx| {
                        this.open_workspace_path(path, window, cx);
                    })
                {
                    eprintln!("Umark folder-panel result could not reach its window: {error}");
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                if let Err(update_error) = this.update_in(cx, |this, _, cx| {
                    this.record_shell_error(format!("Open Folder panel failed: {error}"), cx);
                }) {
                    eprintln!("Umark folder-panel failure could not reach its window: {update_error}");
                }
            }
            Err(error) => {
                if let Err(update_error) = this.update_in(cx, |this, _, cx| {
                    this.record_shell_error(format!("Open Folder panel was canceled internally: {error}"), cx);
                }) {
                    eprintln!("Umark folder-panel channel failure could not reach its window: {update_error}");
                }
            }
        })
        .detach();
    }

    fn open_workspace_path(
        &mut self,
        display_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(next_epoch) = self.external_drop_epoch.checked_add(1) else {
            self.record_shell_error(String::from("External drop epoch is exhausted."), cx);
            return;
        };
        self.external_drop_epoch = next_epoch;
        self.note_workspace_intent(cx);
        self.start_workspace_root_request(display_path, window, cx);
    }

    fn start_workspace_root_request(
        &mut self,
        display_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request_generation) = self.workspace_root_request_generation.checked_add(1) else {
            self.record_shell_error(
                String::from("Workspace root request generation is exhausted."),
                cx,
            );
            return;
        };
        self.workspace_root_request_generation = request_generation;
        self.workspace_root_request_loading = true;
        self.workspace_root_request_error = None;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { WorkspaceRoot::from_path_blocking(display_path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if this.workspace_root_request_generation != request_generation {
                    return;
                }
                match result {
                    Ok(root) => {
                        this.workspace_root_request_loading = false;
                        this.workspace_root_request_error = None;
                        this.install_workspace_root(root, false, window, cx);
                    }
                    Err(error) => {
                        this.workspace_root_request_loading = false;
                        this.workspace_root_request_error = Some(error.to_string());
                        Self::report_workspace_status(
                            &format!("Workspace root rejected: {error}"),
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark workspace-root result could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn install_workspace_root(
        &mut self,
        root: WorkspaceRoot,
        restoring: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_product_surface();
        self.workspace_ui.set_root(root.clone());
        self.workspace_scan_loading = true;
        self.workspace_scan_error = None;
        self.workspace_scan_diagnostic = None;
        self.clear_shell_error();
        if !restoring {
            self.mark_workspace_root_changed(cx);
        }
        self.start_workspace_scan(root, false, window, cx);
    }

    fn refresh_workspace_action(
        &mut self,
        _: &RefreshWorkspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_workspace(window, cx);
    }

    fn refresh_workspace_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.refresh_workspace(window, cx);
    }

    fn refresh_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.workspace_ui.root().cloned() else {
            self.record_shell_error(String::from("Refresh requires an open workspace."), cx);
            return;
        };
        self.start_workspace_scan(root, true, window, cx);
    }

    fn start_workspace_scan(
        &mut self,
        root: WorkspaceRoot,
        refresh: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(coordinator) = self.scan_coordinator.as_mut() else {
            self.workspace_scan_loading = false;
            self.workspace_scan_error =
                Some(String::from("Workspace scan coordinator is unavailable."));
            Self::report_workspace_status("Workspace scan coordinator is unavailable.", cx);
            return;
        };
        let preparation = if refresh {
            coordinator.prepare_refresh(root, ScanOptions::default())
        } else {
            coordinator.prepare(root, ScanOptions::default())
        };
        match preparation {
            Ok(ScanPreparation::Spawn(job)) => {
                self.workspace_scan_loading = true;
                self.workspace_scan_error = None;
                self.workspace_scan_diagnostic = None;
                let task = cx.background_executor().spawn(async move { job.run() });
                cx.spawn_in(window, async move |this, cx| {
                    let completion = task.await;
                    if let Err(error) = this.update_in(cx, |this, _, cx| {
                        this.accept_workspace_scan(completion, cx);
                    }) {
                        eprintln!("Umark workspace scan could not reach its window: {error}");
                    }
                })
                .detach();
            }
            Ok(ScanPreparation::Coalesced(_)) => {}
            Err(error) => {
                self.workspace_scan_loading = false;
                self.workspace_scan_error = Some(error.to_string());
                self.workspace_scan_diagnostic = None;
                Self::report_workspace_status(
                    &format!("Workspace scan could not start: {error}"),
                    cx,
                );
            }
        }
    }

    fn accept_workspace_scan(
        &mut self,
        completion: umark_workspace::WorkspaceScanCompletion,
        cx: &mut Context<Self>,
    ) {
        let Some(coordinator) = self.scan_coordinator.as_mut() else {
            self.record_shell_error(
                String::from("Workspace scan completion has no coordinator."),
                cx,
            );
            return;
        };
        match coordinator.accept(completion) {
            ScanAcceptance::Accepted(Ok(tree)) => {
                self.workspace_scan_loading = false;
                self.workspace_scan_error = None;
                let diagnostic_count = tree.diagnostics().len();
                let diagnostic_summary = tree.diagnostics().first().map(|diagnostic| {
                    format!(
                        "Workspace scan completed with {diagnostic_count} recoverable diagnostic(s). First: {}",
                        diagnostic.error()
                    )
                });
                match self.workspace_ui.apply_tree(tree) {
                    Ok(()) => {
                        self.reveal_active_document(cx);
                        if let Some(message) = diagnostic_summary {
                            self.workspace_scan_diagnostic = Some(message.clone());
                            Self::report_workspace_status(&message, cx);
                        } else {
                            self.workspace_scan_diagnostic = None;
                        }
                        cx.notify();
                    }
                    Err(error) => {
                        self.workspace_scan_error = Some(error.to_string());
                        self.workspace_scan_diagnostic = None;
                        Self::report_workspace_status(
                            &format!("Workspace tree was rejected by the UI model: {error}"),
                            cx,
                        );
                    }
                }
            }
            ScanAcceptance::Accepted(Err(error)) => {
                self.workspace_scan_loading = false;
                self.workspace_scan_error = Some(error.to_string());
                self.workspace_scan_diagnostic = None;
                Self::report_workspace_status(&format!("Workspace scan failed: {error}"), cx);
            }
            ScanAcceptance::StaleGeneration => {}
            ScanAcceptance::ForeignCoordinator => self.record_shell_error(
                String::from("A workspace scan result came from a foreign coordinator."),
                cx,
            ),
            ScanAcceptance::Duplicate => self.record_shell_error(
                String::from("A workspace scan result was delivered more than once."),
                cx,
            ),
        }
    }

    fn prepare_document_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let Some(intent_generation) = self.next_document_intent_generation(cx) else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .map(prepare_document_path_blocking)
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let prepared = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_prepared_documents(intent_generation, prepared, window, cx);
            }) {
                eprintln!("Umark document-path result could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn accept_prepared_documents(
        &mut self,
        intent_generation: u64,
        prepared: Vec<Result<PreparedDocumentPath, PreparedPathError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut failures = Vec::new();
        for result in prepared {
            match result {
                Ok(document) => self.open_prepared_document(
                    document,
                    DocumentOpenIntent::User(intent_generation),
                    window,
                    cx,
                ),
                Err(error) => failures.push(error.to_string()),
            }
        }
        if failures.is_empty() {
            self.clear_shell_error();
            cx.notify();
        } else {
            self.record_shell_error(failures.join(" "), cx);
        }
    }

    fn open_prepared_document(
        &mut self,
        document: PreparedDocumentPath,
        intent: DocumentOpenIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let DocumentOpenIntent::User(generation) = intent {
            let close_generation = self
                .document_close_intents
                .get(&document.canonical_path)
                .copied();
            if !document_open_intent_is_current(generation, close_generation) {
                eprintln!(
                    "Umark document open: rejected generation {generation} for {} after a newer close intent",
                    document.canonical_path.to_string_lossy()
                );
                return;
            }
        }
        self.show_product_surface();
        if let Some(existing) = self
            .tabs
            .descriptor_for_canonical_path(&document.canonical_path)
            .map(|tab| tab.id)
        {
            self.activate_tab(existing, window, cx);
            return;
        }
        if self.tabs.len() >= MAX_APPLICATION_RESTORE_TABS {
            self.record_shell_error(
                format!(
                    "Umark supports at most {MAX_APPLICATION_RESTORE_TABS} simultaneous document tabs."
                ),
                cx,
            );
            return;
        }

        let outcome = match self.tabs.open_or_focus(
            document.display_path.clone(),
            document.canonical_path.clone(),
        ) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.record_shell_error(format!("Document tab could not open: {error}"), cx);
                return;
            }
        };
        if outcome.status == TabOpenStatus::FocusedExisting {
            self.activate_tab(outcome.id, window, cx);
            return;
        }
        let Some(descriptor) = self.tabs.descriptor(outcome.id).cloned() else {
            self.record_shell_error(String::from("A newly opened tab had no descriptor."), cx);
            return;
        };
        let Some(coordinator) = self.load_coordinator.as_mut() else {
            self.remove_tab_after_failed_prepare(outcome.id, cx);
            self.record_shell_error(
                String::from("Document load coordinator is unavailable."),
                cx,
            );
            return;
        };
        let preparation = coordinator.prepare(outcome.id, document.canonical_path.clone());
        let ticket = match preparation {
            Ok(DocumentLoadPreparation::Spawn(ticket)) => ticket,
            Ok(DocumentLoadPreparation::Coalesced(ticket)) => {
                self.remove_tab_after_failed_prepare(outcome.id, cx);
                self.activate_tab(ticket.session_id(), window, cx);
                return;
            }
            Err(error) => {
                self.remove_tab_after_failed_prepare(outcome.id, cx);
                self.record_shell_error(format!("Document load could not start: {error}"), cx);
                return;
            }
        };
        let session = match UiDocumentSession::loading(descriptor, ticket.clone()) {
            Ok(session) => session,
            Err(error) => {
                if let Some(coordinator) = self.load_coordinator.as_mut() {
                    coordinator.close(outcome.id);
                }
                self.remove_tab_after_failed_prepare(outcome.id, cx);
                self.record_shell_error(format!("Document session was rejected: {error}"), cx);
                return;
            }
        };
        self.sessions.insert(outcome.id, session);
        self.mark_tab_state_changed(cx);
        self.reveal_active_document(cx);
        self.spawn_document_load(ticket, document.display_path, window, cx);
        cx.notify();
    }

    fn show_product_surface(&mut self) {
        if self.applying_restore && self.preserve_transient_surface_during_restore {
            return;
        }
        #[cfg(debug_assertions)]
        {
            self.developer_surface = None;
        }
        self.state.show_surface(ShellSurface::Welcome);
        self.showing_welcome = false;
    }

    fn remove_tab_after_failed_prepare(&mut self, id: DocumentSessionId, cx: &mut Context<Self>) {
        if let Err(error) = self.tabs.close(id) {
            self.record_shell_error(
                format!("Failed to roll back an unopened document tab: {error}"),
                cx,
            );
        }
    }

    fn spawn_document_load(
        &mut self,
        ticket: DocumentLoadTicket,
        display_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = cx
            .background_executor()
            .spawn(async move { load_utf8_file_blocking(&display_path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_document_load(ticket, result, window, cx);
            }) {
                eprintln!("Umark document load could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn accept_document_load(
        &mut self,
        ticket: DocumentLoadTicket,
        result: Result<LoadedDocument, umark_document::FileIoError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(coordinator) = self.load_coordinator.as_mut() else {
            self.record_shell_error(
                String::from("Document load completion has no coordinator."),
                cx,
            );
            return;
        };
        let session_id = match coordinator.accept(&ticket) {
            DocumentLoadAcceptance::Accepted(id) => id,
            DocumentLoadAcceptance::StaleGeneration | DocumentLoadAcceptance::Closed => return,
            DocumentLoadAcceptance::ForeignCoordinator => {
                self.record_shell_error(
                    String::from("A document load result came from a foreign coordinator."),
                    cx,
                );
                return;
            }
            DocumentLoadAcceptance::Duplicate => {
                self.record_shell_error(
                    String::from("A document load result was delivered more than once."),
                    cx,
                );
                return;
            }
        };
        let generation = ticket.generation();

        match result {
            Ok(loaded) => {
                let (buffer, file_revision) = loaded.into_parts();
                let document = cx.new(|_| buffer);
                let theme = self.state.resolved_theme.clone();
                let editor = cx.new(|cx| {
                    umark_source_editor::SourceEditor::new(document.clone(), theme, window, cx)
                });
                editor.update(cx, |editor, cx| {
                    editor.set_read_only(true, cx);
                });
                if !editor.read(cx).is_read_only() {
                    self.fail_accepted_document_load(
                        session_id,
                        generation,
                        String::from("A new real-file Source Editor did not enter read-only mode."),
                        cx,
                    );
                    return;
                }
                let ready = match ReadyDocumentSession::try_new(
                    document,
                    editor.clone(),
                    file_revision,
                    cx,
                ) {
                    Ok(ready) => ready,
                    Err(error) => {
                        self.fail_accepted_document_load(
                            session_id,
                            generation,
                            format!("Loaded document session invariant failed: {error}"),
                            cx,
                        );
                        return;
                    }
                };
                let transition = self
                    .sessions
                    .get_mut(&session_id)
                    .map(|session| session.apply_ready(generation, ready));
                match transition {
                    Some(SessionTransition::Applied) => {
                        let surface = cx.new(|cx| ReadOnlyDocumentSurface::new(editor, window, cx));
                        self.read_only_surfaces.insert(session_id, surface);
                        self.clear_shell_error();
                        if self.tabs.active() == Some(session_id) {
                            self.focus_active_document(window, cx);
                        }
                        cx.notify();
                    }
                    Some(SessionTransition::StaleGeneration) => self.record_shell_error(
                        String::from(
                            "An accepted document load no longer matched the visible session generation.",
                        ),
                        cx,
                    ),
                    None => self.record_shell_error(
                        String::from("An accepted document load had no visible session."),
                        cx,
                    ),
                }
            }
            Err(error) => {
                let view = DocumentOpenErrorView::from_file_io(&error);
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    match session.apply_failed(generation, view) {
                        SessionTransition::Applied => cx.notify(),
                        SessionTransition::StaleGeneration => self.record_shell_error(
                            String::from(
                                "An accepted document error did not match the visible load generation.",
                            ),
                            cx,
                        ),
                    }
                } else {
                    self.record_shell_error(
                        String::from("An accepted document error had no visible session."),
                        cx,
                    );
                }
            }
        }
    }

    fn fail_accepted_document_load(
        &mut self,
        session_id: DocumentSessionId,
        generation: crate::document_session::DocumentLoadGeneration,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let transition = self.sessions.get_mut(&session_id).map(|session| {
            session.apply_failed(
                generation,
                DocumentOpenErrorView::new(DocumentOpenErrorKind::Unexpected, None),
            )
        });
        match transition {
            Some(SessionTransition::Applied) => {
                self.read_only_surfaces.remove(&session_id);
                self.record_shell_error(message, cx);
            }
            Some(SessionTransition::StaleGeneration) => self.record_shell_error(
                format!("{message} The visible session had already changed generation."),
                cx,
            ),
            None => {
                self.record_shell_error(format!("{message} The visible session was missing."), cx)
            }
        }
    }

    fn activate_tab(&mut self, id: DocumentSessionId, window: &mut Window, cx: &mut Context<Self>) {
        match self.tabs.activate(id) {
            Ok(()) => {
                self.show_product_surface();
                self.reveal_active_document(cx);
                self.focus_active_document(window, cx);
                self.mark_tab_state_changed(cx);
                cx.notify();
            }
            Err(error) => self.record_shell_error(format!("Tab activation failed: {error}"), cx),
        }
    }

    fn focus_active_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.should_preserve_transient_focus(window) {
            return;
        }
        let Some(id) = self.tabs.active() else {
            return;
        };
        if !self.read_only_surfaces.contains_key(&id) {
            return;
        }
        cx.defer_in(window, move |this, window, cx| {
            if this.should_preserve_transient_focus(window) || this.tabs.active() != Some(id) {
                return;
            }
            if let Some(surface) = this.read_only_surfaces.get(&id).cloned() {
                surface.update(cx, |surface, cx| surface.focus_editor(window, cx));
            }
        });
    }

    fn should_preserve_transient_focus(&self, window: &Window) -> bool {
        #[cfg(debug_assertions)]
        let developer_surface_open = self.developer_surface.is_some();
        #[cfg(not(debug_assertions))]
        let developer_surface_open = false;

        preserve_transient_document_focus(
            self.showing_welcome,
            self.state.settings_open,
            self.state.active_surface == ShellSurface::SourceEditorDevelopment,
            self.applying_restore && self.preserve_transient_surface_during_restore,
            developer_surface_open,
            self.tree_focus.is_focused(window),
        )
    }

    fn reveal_active_document(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self
            .tabs
            .active()
            .and_then(|id| self.tabs.descriptor(id))
            .map(|tab| tab.canonical_path.clone())
        else {
            return;
        };
        if self.workspace_ui.tree().is_some() {
            match self.workspace_ui.reveal_path(&path) {
                Ok(Some(plan)) => {
                    if let Some(row) = plan.row {
                        self.tree_scroll.scroll_to_item(row, ScrollStrategy::Center);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.record_shell_error(format!("Tree reveal failed: {error}"), cx);
                }
            }
        }
    }

    fn close_current_tab_action(
        &mut self,
        _: &CloseCurrentTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tabs.active() {
            self.close_tab(id, window, cx);
        }
    }

    fn close_tab(&mut self, id: DocumentSessionId, window: &mut Window, cx: &mut Context<Self>) {
        match self.tabs.close(id) {
            Ok(closed) => {
                self.record_document_close_intents(std::iter::once(closed.canonical_path), cx);
                if let Some(coordinator) = self.load_coordinator.as_mut() {
                    coordinator.close(id);
                }
                self.sessions.remove(&id);
                self.read_only_surfaces.remove(&id);
                self.reveal_active_document(cx);
                self.focus_active_document(window, cx);
                self.mark_tab_state_changed(cx);
                cx.notify();
            }
            Err(error) => self.record_shell_error(format!("Tab close failed: {error}"), cx),
        }
    }

    fn close_other_tabs_action(
        &mut self,
        _: &CloseOtherTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tabs.active() {
            self.close_other_tabs(id, window, cx);
        }
    }

    fn close_other_tabs(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.tabs.close_others(id) {
            Ok(closed) => {
                self.record_document_close_intents(
                    closed.iter().map(|tab| tab.canonical_path.clone()),
                    cx,
                );
                self.drop_closed_sessions(closed.into_iter().map(|tab| tab.id));
                self.reveal_active_document(cx);
                self.focus_active_document(window, cx);
                self.mark_tab_state_changed(cx);
                cx.notify();
            }
            Err(error) => self.record_shell_error(format!("Close Others failed: {error}"), cx),
        }
    }

    fn close_tabs_to_right_action(
        &mut self,
        _: &CloseTabsToRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tabs.active() {
            self.close_tabs_to_right(id, window, cx);
        }
    }

    fn close_tabs_to_right(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.tabs.close_right(id) {
            Ok(closed) => {
                self.record_document_close_intents(
                    closed.iter().map(|tab| tab.canonical_path.clone()),
                    cx,
                );
                self.drop_closed_sessions(closed.into_iter().map(|tab| tab.id));
                self.reveal_active_document(cx);
                self.focus_active_document(window, cx);
                self.mark_tab_state_changed(cx);
                cx.notify();
            }
            Err(error) => self.record_shell_error(format!("Close Right failed: {error}"), cx),
        }
    }

    fn drop_closed_sessions(&mut self, ids: impl IntoIterator<Item = DocumentSessionId>) {
        for id in ids {
            if let Some(coordinator) = self.load_coordinator.as_mut() {
                coordinator.close(id);
            }
            self.sessions.remove(&id);
            self.read_only_surfaces.remove(&id);
        }
    }

    fn next_tab_action(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.activate_next().is_some() {
            self.show_product_surface();
            self.reveal_active_document(cx);
            self.focus_active_document(window, cx);
            self.mark_tab_state_changed(cx);
            cx.notify();
        }
    }

    fn previous_tab_action(
        &mut self,
        _: &PreviousTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.activate_previous().is_some() {
            self.show_product_surface();
            self.reveal_active_document(cx);
            self.focus_active_document(window, cx);
            self.mark_tab_state_changed(cx);
            cx.notify();
        }
    }

    fn reveal_in_finder_action(
        &mut self,
        _: &RevealInFinder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self
            .tabs
            .active()
            .and_then(|id| self.tabs.descriptor(id))
            .map(|tab| tab.path.clone())
        else {
            self.record_shell_error(String::from("No active document to reveal."), cx);
            return;
        };
        if path.to_str().is_none() {
            self.record_shell_error(
                String::from("Finder reveal is unavailable for this non-UTF-8 display path."),
                cx,
            );
            return;
        }
        cx.reveal_path(&path);
        self.clear_shell_error();
    }

    fn tree_row_clicked(
        &mut self,
        id: TreeNodeId,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tree_focus.focus(window, cx);
        let node = self
            .workspace_ui
            .node(id)
            .map(|node| (node.kind, node.path.clone()));
        let Some((kind, path)) = node else {
            self.record_shell_error(
                String::from("The selected tree row is no longer present."),
                cx,
            );
            return;
        };
        if let Err(error) = self.workspace_ui.select(id) {
            self.record_shell_error(format!("Tree selection failed: {error}"), cx);
            return;
        }
        if click_count >= 2 {
            match kind {
                WorkspaceEntryKind::Directory => {
                    if let Err(error) = self.workspace_ui.toggle_directory(id) {
                        self.record_shell_error(format!("Directory toggle failed: {error}"), cx);
                        return;
                    }
                    self.mark_workspace_expansion_changed(cx);
                }
                WorkspaceEntryKind::MarkdownFile => {
                    if let Some(intent_generation) = self.next_document_intent_generation(cx) {
                        self.open_prepared_document(
                            PreparedDocumentPath {
                                display_path: path.clone(),
                                canonical_path: path,
                            },
                            DocumentOpenIntent::User(intent_generation),
                            window,
                            cx,
                        );
                    }
                }
                WorkspaceEntryKind::ImageFile => self.record_shell_error(
                    String::from("Image attachment opening arrives in a later step."),
                    cx,
                ),
                WorkspaceEntryKind::SymlinkFile
                | WorkspaceEntryKind::SymlinkDirectory
                | WorkspaceEntryKind::UnsupportedFile => {}
            }
        }
        cx.notify();
    }

    fn tree_disclosure_clicked(
        &mut self,
        id: TreeNodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.tree_focus.focus(window, cx);
        if let Err(error) = self.workspace_ui.select(id) {
            self.record_shell_error(format!("Tree selection failed: {error}"), cx);
            return;
        }
        match self.workspace_ui.toggle_directory(id) {
            Ok(_) => {
                self.mark_workspace_expansion_changed(cx);
                cx.notify();
            }
            Err(error) => {
                self.record_shell_error(format!("Directory toggle failed: {error}"), cx);
            }
        }
    }

    fn open_selected_workspace_entry_action(
        &mut self,
        _: &OpenSelectedWorkspaceEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.workspace_ui.selected_id() {
            self.tree_row_clicked(id, 2, window, cx);
        }
    }

    fn external_paths_dropped(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drop_generation) = self.external_drop_generation.checked_add(1) else {
            self.record_shell_error(String::from("External drop generation is exhausted."), cx);
            return;
        };
        let Some(document_intent_generation) = self.next_document_intent_generation(cx) else {
            return;
        };
        self.external_drop_generation = drop_generation;
        self.invalidate_pending_restore(cx);
        let drop_epoch = self.external_drop_epoch;
        let dropped = paths.paths().to_vec();
        let task = cx
            .background_executor()
            .spawn(async move { classify_dropped_paths_blocking(dropped) });
        cx.spawn_in(window, async move |this, cx| {
            let classification = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_drop_classification(
                    drop_generation,
                    drop_epoch,
                    document_intent_generation,
                    classification,
                    window,
                    cx,
                );
            }) {
                eprintln!("Umark Finder drop could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn accept_drop_classification(
        &mut self,
        generation: u64,
        epoch: u64,
        document_intent_generation: u64,
        classification: DroppedPathClassification,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .external_drop_completions
            .insert(
                generation,
                (epoch, document_intent_generation, classification),
            )
            .is_some()
        {
            self.record_shell_error(
                format!("Finder drop generation {generation} completed more than once."),
                cx,
            );
            return;
        }

        let ready = match take_ready_drop_classifications(
            &mut self.next_external_drop_to_accept,
            &mut self.external_drop_completions,
        ) {
            Ok(ready) => ready,
            Err(DropSequenceError::GenerationExhausted) => {
                self.record_shell_error(
                    String::from("Finder drop acceptance generation is exhausted."),
                    cx,
                );
                return;
            }
        };
        for (epoch, document_intent_generation, classification) in ready {
            self.accept_dropped_paths(
                epoch,
                document_intent_generation,
                classification,
                window,
                cx,
            );
        }
    }

    fn accept_dropped_paths(
        &mut self,
        epoch: u64,
        document_intent_generation: u64,
        classification: DroppedPathClassification,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(folder) = classification.workspace_folder {
            if folder_drop_epoch_is_current(epoch, self.external_drop_epoch) {
                self.note_workspace_intent(cx);
                self.start_workspace_root_request(folder, window, cx);
            } else {
                eprintln!(
                    "Umark Finder drop: folder intent from epoch {epoch} was superseded by epoch {}",
                    self.external_drop_epoch
                );
            }
        }
        for document in classification.markdown_documents {
            self.open_prepared_document(
                document,
                DocumentOpenIntent::User(document_intent_generation),
                window,
                cx,
            );
        }
        if !classification.messages.is_empty() {
            self.record_shell_error(classification.messages.join(" "), cx);
        }
    }

    fn accept_prepared_restore(
        &mut self,
        prepared: Result<PreparedRestoreState, String>,
        expected_restore_interaction_generation: u64,
        expected_tab_interaction_generation: u64,
        preserve_transient_surface: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.pending_restore_state = None;
                self.record_shell_error(
                    format!("Application state could not be restored: {error}"),
                    cx,
                );
                cx.emit(UmarkShellEvent::RestoreFailed);
                return;
            }
        };
        let active_before_restore = self.tab_state_touched.then(|| self.tabs.active()).flatten();
        self.applying_restore = true;
        self.preserve_transient_surface_during_restore = preserve_transient_restore_surface(
            preserve_transient_surface || self.tab_state_touched,
            self.restore_interaction_generation,
            expected_restore_interaction_generation,
        );
        let restore_tabs_are_current = restore_tabs_are_current(
            self.tab_restore_permanently_invalidated,
            self.tab_interaction_generation,
            expected_tab_interaction_generation,
        );
        if let Some(root) = prepared.root.filter(|_| !self.workspace_root_touched) {
            self.show_product_surface();
            self.workspace_ui.set_root(root.clone());
            if let Err(error) = self
                .workspace_ui
                .restore_expanded_paths(prepared.expanded_directories)
            {
                self.record_shell_error(
                    format!("Restored workspace expansion was rejected: {error}"),
                    cx,
                );
            }
            self.start_workspace_scan(root, false, window, cx);
        }
        if restore_tabs_are_current {
            for document in prepared.documents {
                self.open_prepared_document(document, DocumentOpenIntent::Restore, window, cx);
            }
        }
        if let Some(id) = active_before_restore {
            if let Err(error) = self.tabs.activate(id) {
                self.record_shell_error(
                    format!("The active user tab could not be preserved during restore: {error}"),
                    cx,
                );
            } else {
                self.reveal_active_document(cx);
            }
        } else if restore_tabs_are_current
            && let Some(active_path) = prepared.active_canonical_path
            && let Some(id) = self
                .tabs
                .descriptor_for_canonical_path(&active_path)
                .map(|tab| tab.id)
        {
            self.activate_tab(id, window, cx);
        }
        if !prepared.diagnostics.is_empty() {
            self.record_shell_error(prepared.diagnostics.join(" "), cx);
        }
        self.applying_restore = false;
        self.preserve_transient_surface_during_restore = false;
        self.pending_restore_state = None;
        cx.emit(UmarkShellEvent::RestoreFinished);
        cx.notify();
    }

    fn retry_document(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(descriptor) = self.tabs.descriptor(id).cloned() else {
            self.record_shell_error(String::from("Retry target no longer exists."), cx);
            return;
        };
        let Some(coordinator) = self.load_coordinator.as_mut() else {
            self.record_shell_error(
                String::from("Document load coordinator is unavailable."),
                cx,
            );
            return;
        };
        let ticket = match coordinator.prepare_retry(id, descriptor.canonical_path.clone()) {
            Ok(DocumentLoadPreparation::Spawn(ticket)) => ticket,
            Ok(DocumentLoadPreparation::Coalesced(_)) => return,
            Err(error) => {
                self.record_shell_error(format!("Document retry could not start: {error}"), cx);
                return;
            }
        };
        let Some(session) = self.sessions.get_mut(&id) else {
            coordinator.close(id);
            self.record_shell_error(String::from("Retry session no longer exists."), cx);
            return;
        };
        if let Err(error) = session.begin_retry(ticket.clone()) {
            coordinator.close(id);
            self.record_shell_error(format!("Document retry was rejected: {error}"), cx);
            return;
        }
        self.read_only_surfaces.remove(&id);
        self.spawn_document_load(ticket, descriptor.path, window, cx);
        cx.notify();
    }

    #[cfg(debug_assertions)]
    fn show_ime_spike_action(
        &mut self,
        _: &ShowImeSpike,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_pending_restore(cx);
        if self.ime_spike.is_none() {
            self.ime_spike = Some(cx.new(|cx| ImeSpikePage::new(window, cx)));
        }
        self.developer_surface = Some(DeveloperSurface::ImeSpike);
        cx.defer_in(window, |this, window, cx| {
            if let Some(spike) = &this.ime_spike {
                spike.update(cx, |spike, cx| spike.focus_editor(window, cx));
            }
        });
        cx.notify();
    }

    #[cfg(debug_assertions)]
    fn show_low_level_input_spike_action(
        &mut self,
        _: &ShowLowLevelInputSpike,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_pending_restore(cx);
        if self.low_level_input_spike.is_none() {
            self.low_level_input_spike = Some(cx.new(|cx| SpikePage::new(window, cx)));
        }
        self.developer_surface = Some(DeveloperSurface::LowLevelInputSpike);
        cx.notify();
    }

    fn surface_label(&self) -> &'static str {
        #[cfg(debug_assertions)]
        if let Some(surface) = self.developer_surface {
            return match surface {
                DeveloperSurface::ImeSpike => "Dev: IME Spike",
                DeveloperSurface::LowLevelInputSpike => "Dev: Low-Level Input Spike",
            };
        }

        surface_label(self.state.active_surface)
    }

    fn render_surface(&self, palette: &ShellPalette, cx: &mut Context<Self>) -> gpui::AnyElement {
        #[cfg(debug_assertions)]
        if let Some(surface) = self.developer_surface {
            return match surface {
                DeveloperSurface::ImeSpike => self.ime_spike.clone().map_or_else(
                    || div().child("IME Spike unavailable").into_any_element(),
                    |page| page.into_any_element(),
                ),
                DeveloperSurface::LowLevelInputSpike => {
                    self.low_level_input_spike.clone().map_or_else(
                        || {
                            div()
                                .child("Low-Level Input Spike unavailable")
                                .into_any_element()
                        },
                        |page| page.into_any_element(),
                    )
                }
            };
        }

        if self.state.active_surface == ShellSurface::SourceEditorDevelopment {
            return self.source_editor_demo.clone().into_any_element();
        }

        if self.showing_welcome {
            return render_workspace_welcome_surface(
                palette,
                cx.listener(Self::open_folder_click),
                cx.listener(Self::open_file_click),
                cx.listener(Self::show_source_editor_click),
                cx.listener(Self::open_settings_click),
            );
        }

        let Some(active) = self.tabs.active() else {
            return if self.workspace_ui.root().is_some() {
                render_workspace_empty_document_surface(palette)
            } else {
                render_workspace_welcome_surface(
                    palette,
                    cx.listener(Self::open_folder_click),
                    cx.listener(Self::open_file_click),
                    cx.listener(Self::show_source_editor_click),
                    cx.listener(Self::open_settings_click),
                )
            };
        };
        let Some(session) = self.sessions.get(&active) else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.content_background)
                .text_color(palette.destructive)
                .child("Document session unavailable")
                .into_any_element();
        };
        let title: SharedString = session
            .descriptor
            .title
            .to_string_lossy()
            .into_owned()
            .into();
        match &session.load_state {
            DocumentLoadState::Loading(_) => render_document_loading_surface(title, palette),
            DocumentLoadState::Ready { .. } => self.read_only_surfaces.get(&active).map_or_else(
                || {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(palette.content_background)
                        .text_color(palette.destructive)
                        .child("Read-only editor surface unavailable")
                        .into_any_element()
                },
                |surface| surface.clone().into_any_element(),
            ),
            DocumentLoadState::Failed { error, .. } => {
                let retry_id = active;
                let close_id = active;
                render_document_error_surface(
                    title,
                    error.message().into(),
                    palette,
                    cx.listener(move |this, _, window, cx| {
                        this.retry_document(retry_id, window, cx);
                    }),
                    cx.listener(move |this, _, window, cx| {
                        this.close_tab(close_id, window, cx);
                    }),
                )
            }
        }
    }

    fn render_tab_bar(&self, palette: &ShellPalette, cx: &mut Context<Self>) -> gpui::AnyElement {
        #[cfg(debug_assertions)]
        if self.developer_surface.is_some() {
            return render_surface_tab(self.surface_label(), palette);
        }
        if self.state.active_surface == ShellSurface::SourceEditorDevelopment {
            return render_surface_tab(self.surface_label(), palette);
        }
        if self.showing_welcome {
            return render_surface_tab("Welcome", palette);
        }
        if self.tabs.is_empty() {
            return render_surface_tab(
                if self.workspace_ui.root().is_some() {
                    "Workspace"
                } else {
                    "Welcome"
                },
                palette,
            );
        }

        let weak = cx.weak_entity();
        let tabs = self
            .tabs
            .tabs()
            .iter()
            .map(|descriptor| {
                let id = descriptor.id;
                let title: SharedString = descriptor.title.to_string_lossy().into_owned().into();
                let full_path: SharedString = descriptor.path.to_string_lossy().into_owned().into();
                let visual_state = match self.sessions.get(&id).map(|session| &session.load_state) {
                    Some(DocumentLoadState::Loading(_)) | None => DocumentTabVisualState::Loading,
                    Some(DocumentLoadState::Ready { .. }) => DocumentTabVisualState::ReadOnly,
                    Some(DocumentLoadState::Failed { .. }) => DocumentTabVisualState::Failed,
                };
                let activate_weak = weak.clone();
                let close_weak = weak.clone();
                let menu_close_weak = weak.clone();
                let menu_others_weak = weak.clone();
                let menu_right_weak = weak.clone();
                render_document_tab(
                    format!("document-tab-{}", id.get()).into(),
                    title,
                    full_path,
                    self.tabs.active() == Some(id),
                    visual_state,
                    palette,
                    DocumentTabHandlers {
                        activate: Rc::new(move |_, window, cx| {
                            if let Some(shell) = activate_weak.upgrade() {
                                shell.update(cx, |this, cx| this.activate_tab(id, window, cx));
                            }
                        }),
                        close: Rc::new(move |_, window, cx| {
                            if let Some(shell) = close_weak.upgrade() {
                                shell.update(cx, |this, cx| this.close_tab(id, window, cx));
                            }
                        }),
                        close_from_menu: Rc::new(move |window, cx| {
                            if let Some(shell) = menu_close_weak.upgrade() {
                                shell.update(cx, |this, cx| this.close_tab(id, window, cx));
                            }
                        }),
                        close_others: Rc::new(move |window, cx| {
                            if let Some(shell) = menu_others_weak.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.close_other_tabs(id, window, cx);
                                });
                            }
                        }),
                        close_right: Rc::new(move |window, cx| {
                            if let Some(shell) = menu_right_weak.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.close_tabs_to_right(id, window, cx);
                                });
                            }
                        }),
                    },
                )
            })
            .collect();
        if let Some(active) = self.tabs.active()
            && let Some(index) = self.tabs.tabs().iter().position(|tab| tab.id == active)
        {
            self.tab_scroll.scroll_to_item(index);
        }
        render_document_tab_bar(tabs, palette, &self.tab_scroll)
    }

    fn render_workspace_tree(
        &mut self,
        palette: &ShellPalette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if self.workspace_ui.root().is_none() {
            if self.workspace_root_request_loading {
                return v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(palette.text_muted)
                    .child("Resolving workspace…")
                    .into_any_element();
            }
            if let Some(error) = &self.workspace_root_request_error {
                return v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .px_3()
                    .text_center()
                    .text_color(palette.destructive)
                    .child(div().text_sm().child("Workspace folder rejected"))
                    .child(div().text_xs().child(error.clone()))
                    .into_any_element();
            }
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_1()
                .px_3()
                .text_center()
                .child(div().text_sm().child("No folder opened"))
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("Use Open Folder to choose a real workspace"),
                )
                .into_any_element();
        }
        if self.workspace_scan_loading && self.workspace_ui.tree().is_none() {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(palette.text_muted)
                .child("Scanning workspace…")
                .into_any_element();
        }
        if let Some(error) = &self.workspace_scan_error
            && self.workspace_ui.tree().is_none()
        {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_1()
                .px_3()
                .text_center()
                .text_color(palette.destructive)
                .child(div().text_sm().child("Workspace scan failed"))
                .child(div().text_xs().child(error.clone()))
                .into_any_element();
        }
        let count = self.workspace_ui.visible_rows().len();
        if count == 0 {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_1()
                .px_3()
                .text_center()
                .child(div().text_sm().child("Workspace is empty"))
                .child(
                    div()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("No visible files were found"),
                )
                .into_any_element();
        }
        let row_palette = *palette;
        let list = uniform_list(
            "workspace-tree-virtual-list",
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|index| this.workspace_ui.visible_rows().get(index).copied())
                    .filter_map(|id| this.render_workspace_tree_row(id, &row_palette, cx))
                    .collect()
            }),
        )
        .h_full()
        .w_full()
        .track_scroll(&self.tree_scroll);
        div()
            .size_full()
            .key_context(WORKSPACE_TREE_KEY_CONTEXT)
            .track_focus(&self.tree_focus)
            .tab_stop(true)
            .child(list)
            .into_any_element()
    }

    fn render_workspace_tree_row(
        &self,
        id: TreeNodeId,
        palette: &ShellPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let node = self.workspace_ui.node(id)?;
        let kind = node.kind;
        let depth = node.depth;
        let label: SharedString = node.display_name.to_string_lossy().into_owned().into();
        let tooltip: SharedString = node.path.to_string_lossy().into_owned().into();
        let selected = self.workspace_ui.selected_id() == Some(id);
        let expanded = self.workspace_ui.expanded_ids().contains(&id);
        let marker = match kind {
            WorkspaceEntryKind::Directory if expanded => "▾",
            WorkspaceEntryKind::Directory => "▸",
            WorkspaceEntryKind::MarkdownFile => "MD",
            WorkspaceEntryKind::ImageFile => "IMG",
            WorkspaceEntryKind::SymlinkFile | WorkspaceEntryKind::SymlinkDirectory => "LINK",
            WorkspaceEntryKind::UnsupportedFile => "FILE",
        };
        let label_color = match kind {
            WorkspaceEntryKind::UnsupportedFile
            | WorkspaceEntryKind::SymlinkFile
            | WorkspaceEntryKind::SymlinkDirectory => palette.text_muted,
            _ => palette.text_primary,
        };

        Some(
            h_flex()
                .id(format!("workspace-tree-row-{}", id.get()))
                .h(px(28.0))
                .w_full()
                .items_center()
                .gap_2()
                .pr_2()
                .pl(px(8.0 + (depth as f32 * 14.0)))
                .bg(if selected {
                    palette.selection
                } else {
                    palette.sidebar_background
                })
                .hover(|style| style.bg(palette.hover))
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.tree_row_clicked(id, event.click_count(), window, cx);
                }))
                .child(
                    div()
                        .id(format!("workspace-tree-disclosure-{}", id.get()))
                        .w(px(28.0))
                        .flex_none()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .when(kind == WorkspaceEntryKind::Directory, |this| {
                            this.on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.tree_disclosure_clicked(id, window, cx);
                                },
                            ))
                        })
                        .child(marker),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_sm()
                        .text_color(label_color)
                        .child(label),
                )
                .into_any_element(),
        )
    }
}

impl Render for UmarkRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ShellPalette::from_theme(&self.state.resolved_theme);
        let typography = ShellTypography::from_theme(&self.state.resolved_theme);
        let layout = ShellLayout::resolve(
            window.viewport_size().width.as_f32(),
            &self.state.left_sidebar,
            &self.state.right_sidebar,
        );

        let workspace_title: SharedString = self
            .tabs
            .active()
            .and_then(|id| self.tabs.descriptor(id))
            .map(|tab| tab.title.to_string_lossy().into_owned())
            .or_else(|| {
                self.workspace_ui.root().map(|root| {
                    root.display_path()
                        .file_name()
                        .unwrap_or_else(|| root.display_path().as_os_str())
                        .to_string_lossy()
                        .into_owned()
                })
            })
            .unwrap_or_else(|| String::from("No workspace"))
            .into();
        let root_name = self.workspace_ui.root().map(|root| {
            root.display_path()
                .file_name()
                .unwrap_or_else(|| root.display_path().as_os_str())
                .to_string_lossy()
                .into_owned()
                .into()
        });
        let title_bar = render_workspace_title_bar(
            &palette,
            workspace_title,
            layout.left_visible,
            layout.right_visible,
            cx.listener(Self::toggle_left_click),
            cx.listener(Self::open_settings_click),
            cx.listener(Self::toggle_right_click),
        );
        let surface = self.render_surface(&palette, cx);
        let tab_bar = self.render_tab_bar(&palette, cx);
        let workspace_tree = self.render_workspace_tree(&palette, cx);
        let visible_diagnostic = self
            .workspace_root_request_error
            .as_ref()
            .map(|error| format!("Workspace root rejected: {error}"))
            .or_else(|| {
                self.workspace_scan_error
                    .as_ref()
                    .map(|error| format!("Workspace scan failed: {error}"))
            })
            .or_else(|| self.workspace_scan_diagnostic.clone())
            .or_else(|| self.last_shell_error.clone());

        let root = v_flex()
            .id("umark-formal-shell")
            .key_context(SHELL_KEY_CONTEXT)
            .track_focus(&self.shell_focus)
            .tab_stop(false)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(palette.window_background)
            .font_family(typography.control.font_family.clone())
            .text_size(typography.control.font_size)
            .font_weight(typography.control.font_weight)
            .line_height(typography.control.line_height)
            .text_color(palette.text_primary)
            .on_action(cx.listener(Self::toggle_left_action))
            .on_action(cx.listener(Self::toggle_right_action))
            .on_action(cx.listener(Self::open_settings_action))
            .on_action(cx.listener(Self::close_settings_action))
            .on_action(cx.listener(Self::open_about_action))
            .on_action(cx.listener(Self::show_welcome_action))
            .on_action(cx.listener(Self::show_source_editor_action))
            .on_action(cx.listener(Self::cycle_theme_action))
            .on_action(cx.listener(Self::open_file_action))
            .on_action(cx.listener(Self::open_folder_action))
            .on_action(cx.listener(Self::close_current_tab_action))
            .on_action(cx.listener(Self::close_other_tabs_action))
            .on_action(cx.listener(Self::close_tabs_to_right_action))
            .on_action(cx.listener(Self::next_tab_action))
            .on_action(cx.listener(Self::previous_tab_action))
            .on_action(cx.listener(Self::refresh_workspace_action))
            .on_action(cx.listener(Self::reveal_in_finder_action))
            .on_action(cx.listener(Self::open_selected_workspace_entry_action))
            .on_drag_move::<SidebarResizeDrag>(cx.listener(Self::resize_sidebar_drag))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.opacity(0.98))
            .on_drop(cx.listener(Self::external_paths_dropped))
            .child(title_bar)
            .child(
                h_flex()
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .children(layout.left_visible.then(|| {
                        let sidebar = render_workspace_file_sidebar(
                            &palette,
                            root_name,
                            workspace_tree,
                            cx.listener(Self::open_folder_click),
                            cx.listener(Self::refresh_workspace_click),
                            cx.listener(Self::toggle_left_click),
                        );
                        h_flex()
                            .h_full()
                            .w(px(layout.left_width))
                            .flex_none()
                            .child(sidebar)
                            .into_any_element()
                    }))
                    .children(
                        layout
                            .left_visible
                            .then(|| render_sidebar_divider(SidebarSide::Left, &palette)),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .min_h_0()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .bg(palette.content_background)
                            .child(tab_bar)
                            .child(div().min_h_0().flex_1().overflow_hidden().child(surface)),
                    )
                    .children(
                        layout
                            .right_visible
                            .then(|| render_sidebar_divider(SidebarSide::Right, &palette)),
                    )
                    .children(layout.right_visible.then(|| {
                        let sidebar = render_workspace_outline_sidebar(
                            &palette,
                            self.tabs.active().is_some(),
                            cx.listener(Self::toggle_right_click),
                        );
                        h_flex()
                            .h_full()
                            .w(px(layout.right_width))
                            .flex_none()
                            .child(sidebar)
                            .into_any_element()
                    })),
            )
            .children(visible_diagnostic.map(|message| {
                div()
                    .absolute()
                    .bottom_2()
                    .left_2()
                    .right_2()
                    .p_2()
                    .rounded_md()
                    .bg(palette.warning)
                    .text_color(palette.content_background)
                    .text_sm()
                    .child(message)
            }));

        #[cfg(debug_assertions)]
        let root = {
            root.on_action(cx.listener(Self::show_ime_spike_action))
                .on_action(cx.listener(Self::show_low_level_input_spike_action))
        };

        root
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PreparedDocumentPath {
    display_path: PathBuf,
    canonical_path: PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DocumentOpenIntent {
    User(u64),
    Restore,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PreparedPathError {
    NotMarkdown(PathBuf),
    NotRegularFile(PathBuf),
    SymbolicLink(PathBuf),
    Metadata {
        path: PathBuf,
        kind: std::io::ErrorKind,
    },
    Canonicalize {
        path: PathBuf,
        kind: std::io::ErrorKind,
    },
}

impl std::fmt::Display for PreparedPathError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotMarkdown(path) => write!(
                formatter,
                "{} is not a supported Markdown file.",
                path.to_string_lossy()
            ),
            Self::NotRegularFile(path) => write!(
                formatter,
                "{} is not a regular file.",
                path.to_string_lossy()
            ),
            Self::SymbolicLink(path) => write!(
                formatter,
                "{} is a symbolic link; open its real Markdown target instead.",
                path.to_string_lossy()
            ),
            Self::Metadata { path, kind } => write!(
                formatter,
                "Could not inspect {} ({kind:?}).",
                path.to_string_lossy()
            ),
            Self::Canonicalize { path, kind } => write!(
                formatter,
                "Could not resolve {} ({kind:?}).",
                path.to_string_lossy()
            ),
        }
    }
}

impl std::error::Error for PreparedPathError {}

fn prepare_document_path_blocking(
    display_path: PathBuf,
) -> Result<PreparedDocumentPath, PreparedPathError> {
    if !is_markdown_path(&display_path) {
        return Err(PreparedPathError::NotMarkdown(display_path));
    }
    let metadata =
        std::fs::symlink_metadata(&display_path).map_err(|error| PreparedPathError::Metadata {
            path: display_path.clone(),
            kind: error.kind(),
        })?;
    if metadata.file_type().is_symlink() {
        return Err(PreparedPathError::SymbolicLink(display_path));
    }
    if !metadata.is_file() {
        return Err(PreparedPathError::NotRegularFile(display_path));
    }
    let canonical_path =
        std::fs::canonicalize(&display_path).map_err(|error| PreparedPathError::Canonicalize {
            path: display_path.clone(),
            kind: error.kind(),
        })?;
    Ok(PreparedDocumentPath {
        display_path,
        canonical_path,
    })
}

fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["md", "markdown", "mdown", "mkd", "mkdn"]
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "heic"]
                .iter()
                .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

#[derive(Debug, Default)]
struct DroppedPathClassification {
    workspace_folder: Option<PathBuf>,
    markdown_documents: Vec<PreparedDocumentPath>,
    messages: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DropSequenceError {
    GenerationExhausted,
}

fn take_ready_drop_classifications(
    next_generation: &mut u64,
    completions: &mut std::collections::BTreeMap<u64, (u64, u64, DroppedPathClassification)>,
) -> Result<Vec<(u64, u64, DroppedPathClassification)>, DropSequenceError> {
    let mut ready = Vec::new();
    while let Some(completion) = completions.remove(next_generation) {
        *next_generation = next_generation
            .checked_add(1)
            .ok_or(DropSequenceError::GenerationExhausted)?;
        ready.push(completion);
    }
    Ok(ready)
}

const fn document_open_intent_is_current(
    open_generation: u64,
    latest_close_generation: Option<u64>,
) -> bool {
    match latest_close_generation {
        Some(close_generation) => open_generation > close_generation,
        None => true,
    }
}

fn classify_dropped_paths_blocking(paths: Vec<PathBuf>) -> DroppedPathClassification {
    let mut classification = DroppedPathClassification::default();
    for path in paths {
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                if classification.workspace_folder.is_none() {
                    classification.workspace_folder = Some(path);
                } else {
                    classification.messages.push(String::from(
                        "Only the first dropped folder became the workspace.",
                    ));
                }
            }
            Ok(metadata) if metadata.is_file() && is_markdown_path(&path) => {
                match prepare_document_path_blocking(path) {
                    Ok(document) => classification.markdown_documents.push(document),
                    Err(error) => classification.messages.push(error.to_string()),
                }
            }
            Ok(metadata) if metadata.is_file() && is_image_path(&path) => {
                classification.messages.push(format!(
                    "{} is an image; attachment opening arrives later.",
                    path.to_string_lossy()
                ));
            }
            Ok(_) => classification.messages.push(format!(
                "{} is not supported by this step.",
                path.to_string_lossy()
            )),
            Err(error) => classification.messages.push(format!(
                "Could not inspect {} ({:?}).",
                path.to_string_lossy(),
                error.kind()
            )),
        }
    }
    classification
}

fn merge_restore_with_user_state(
    mut saved: PersistedApplicationStateV1,
    current: PersistedApplicationStateV1,
    shell_preferences_touched: bool,
    workspace_root_touched: bool,
    workspace_expansion_touched: bool,
    tab_state_touched: bool,
) -> (PersistedApplicationStateV1, bool) {
    if shell_preferences_touched {
        saved.shell = current.shell;
    }
    if workspace_root_touched {
        saved.workspace.root = current.workspace.root;
        saved.workspace.expanded_directories = current.workspace.expanded_directories.clone();
    } else if workspace_expansion_touched {
        saved.workspace.expanded_directories = current.workspace.expanded_directories.clone();
    }

    let mut tabs_truncated = false;
    if tab_state_touched {
        let (open_tabs, active_tab, truncated) =
            bounded_user_tab_state(current.workspace.open_tabs, current.workspace.active_tab);
        saved.workspace.open_tabs = open_tabs;
        saved.workspace.active_tab = active_tab;
        tabs_truncated = truncated;
    }
    (saved, tabs_truncated)
}

fn bounded_user_tab_state(
    paths: Vec<PathBuf>,
    active: Option<PathBuf>,
) -> (Vec<PathBuf>, Option<PathBuf>, bool) {
    let mut seen = HashSet::with_capacity(paths.len().min(MAX_APPLICATION_RESTORE_TABS + 1));
    let mut unique = Vec::with_capacity(paths.len().min(MAX_APPLICATION_RESTORE_TABS + 1));
    for path in paths {
        if seen.insert(path.clone()) {
            unique.push(path);
        }
    }

    let truncated = unique.len() > MAX_APPLICATION_RESTORE_TABS;
    if truncated {
        let active_was_truncated = active
            .as_ref()
            .and_then(|active| unique.iter().position(|path| path == active))
            .is_some_and(|index| index >= MAX_APPLICATION_RESTORE_TABS);
        unique.truncate(MAX_APPLICATION_RESTORE_TABS);
        if active_was_truncated
            && let Some(active) = active.as_ref()
            && let Some(last) = unique.last_mut()
        {
            *last = active.clone();
        }
    }

    let active = active.filter(|active| unique.contains(active));
    (unique, active, truncated)
}

const fn preserve_transient_restore_surface(
    preserve_before_path_preparation: bool,
    current_interaction_generation: u64,
    expected_interaction_generation: u64,
) -> bool {
    preserve_before_path_preparation
        || current_interaction_generation != expected_interaction_generation
}

const fn restore_tabs_are_current(
    permanently_invalidated: bool,
    current_generation: u64,
    expected_generation: u64,
) -> bool {
    !permanently_invalidated && current_generation == expected_generation
}

const fn preserve_transient_document_focus(
    showing_welcome: bool,
    settings_open: bool,
    source_development_open: bool,
    restore_surface_preserved: bool,
    developer_surface_open: bool,
    workspace_tree_focused: bool,
) -> bool {
    showing_welcome
        || settings_open
        || source_development_open
        || restore_surface_preserved
        || developer_surface_open
        || workspace_tree_focused
}

const fn folder_drop_epoch_is_current(completion_epoch: u64, current_epoch: u64) -> bool {
    completion_epoch == current_epoch
}

#[derive(Debug)]
struct PreparedRestoreState {
    root: Option<WorkspaceRoot>,
    expanded_directories: Vec<PathBuf>,
    documents: Vec<PreparedDocumentPath>,
    active_canonical_path: Option<PathBuf>,
    diagnostics: Vec<String>,
}

fn prepare_restore_state_blocking(
    state: WorkspaceRestoreStateV1,
) -> Result<PreparedRestoreState, String> {
    let load = state
        .normalize()
        .map_err(|error| format!("restore state validation failed: {error}"))?;
    let mut diagnostics = load
        .diagnostics()
        .iter()
        .map(|diagnostic| {
            format!(
                "Restore skipped {:?} at {}.",
                diagnostic.kind(),
                diagnostic.path().to_string_lossy()
            )
        })
        .collect::<Vec<_>>();
    let normalized = load.into_state();
    let active_display_path = normalized.active_tab.clone();
    let root = match normalized.root {
        Some(path) => match WorkspaceRoot::from_path_blocking(path) {
            Ok(root) => Some(root),
            Err(error) => {
                diagnostics.push(format!("Workspace root was not restored: {error}"));
                None
            }
        },
        None => None,
    };
    let expanded_directories = if root.is_some() {
        normalized.expanded_directories
    } else {
        Vec::new()
    };
    let mut documents = Vec::with_capacity(normalized.open_tabs.len());
    let mut active_canonical_path = None;
    for path in normalized.open_tabs {
        match prepare_document_path_blocking(path.clone()) {
            Ok(document) => {
                if active_display_path.as_ref() == Some(&path) {
                    active_canonical_path = Some(document.canonical_path.clone());
                }
                documents.push(document);
            }
            Err(error) => diagnostics.push(error.to_string()),
        }
    }
    Ok(PreparedRestoreState {
        root,
        expanded_directories,
        documents,
        active_canonical_path,
        diagnostics,
    })
}

fn result_label<T, E: std::fmt::Display>(result: &Result<T, E>) -> String {
    match result {
        Ok(_) => String::from("ready"),
        Err(error) => error.to_string(),
    }
}

fn render_sidebar_divider(side: SidebarSide, palette: &ShellPalette) -> gpui::AnyElement {
    deferred(
        div()
            .relative()
            .h_full()
            .w(px(1.0))
            .flex_none()
            .bg(palette.border_subtle)
            .child(
                div()
                    .id(match side {
                        SidebarSide::Left => "left-sidebar-resize-handle",
                        SidebarSide::Right => "right-sidebar-resize-handle",
                    })
                    .absolute()
                    .left(px(-4.0))
                    .top_0()
                    .h_full()
                    .w(px(9.0))
                    .cursor_col_resize()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_drag(SidebarResizeDrag { side }, |dragged, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| dragged.clone())
                    }),
            ),
    )
    .into_any_element()
}

const fn map_window_appearance(appearance: WindowAppearance) -> SystemAppearance {
    match appearance {
        WindowAppearance::Light | WindowAppearance::VibrantLight => SystemAppearance::Light,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => SystemAppearance::Dark,
    }
}

const fn surface_label(surface: ShellSurface) -> &'static str {
    match surface {
        ShellSurface::Welcome => "Welcome",
        ShellSurface::SourceEditorDevelopment => "Source Editor",
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::shell_state::ShellUiPreferences;
    use umark_source_editor::actions::{
        SourceEditorCopy, SourceEditorCut, SourceEditorFindOpen, SourceEditorPaste,
        SourceEditorRedo, SourceEditorSelectAll, SourceEditorUndo,
    };

    #[test]
    fn labels_describe_real_shell_surfaces_only() {
        assert_eq!(surface_label(ShellSurface::Welcome), "Welcome");
        assert_eq!(
            surface_label(ShellSurface::SourceEditorDevelopment),
            "Source Editor"
        );
    }

    #[test]
    fn edit_menu_aliases_are_the_formal_source_editor_actions() {
        assert_eq!(TypeId::of::<MenuUndo>(), TypeId::of::<SourceEditorUndo>());
        assert_eq!(TypeId::of::<MenuRedo>(), TypeId::of::<SourceEditorRedo>());
        assert_eq!(TypeId::of::<MenuCut>(), TypeId::of::<SourceEditorCut>());
        assert_eq!(TypeId::of::<MenuCopy>(), TypeId::of::<SourceEditorCopy>());
        assert_eq!(TypeId::of::<MenuPaste>(), TypeId::of::<SourceEditorPaste>());
        assert_eq!(
            TypeId::of::<MenuSelectAll>(),
            TypeId::of::<SourceEditorSelectAll>()
        );
        assert_eq!(
            TypeId::of::<MenuFind>(),
            TypeId::of::<SourceEditorFindOpen>()
        );
    }

    #[test]
    fn developer_actions_follow_the_build_configuration() {
        assert_eq!(DEVELOPER_ACTIONS_ENABLED, cfg!(debug_assertions));
    }

    #[test]
    fn formal_shell_views_contain_no_product_color_literals() {
        let sources = [
            include_str!("shell.rs"),
            include_str!("document_surface.rs"),
            include_str!("empty_state.rs"),
            include_str!("file_sidebar.rs"),
            include_str!("mode_switcher.rs"),
            include_str!("outline_sidebar.rs"),
            include_str!("settings.rs"),
            include_str!("tab_bar.rs"),
            include_str!("title_bar.rs"),
        ];
        let forbidden = [
            concat!("hs", "la("),
            concat!("rg", "ba("),
            concat!("from_", "rgb_hex"),
        ];
        for source in sources {
            assert!(forbidden.iter().all(|pattern| !source.contains(pattern)));
        }
    }

    fn scratch_directory(label: &str) -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-step-8b-ui-{}-{label}-{timestamp}",
            std::process::id()
        ))
    }

    #[test]
    fn markdown_path_preparation_preserves_display_and_canonical_identity()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_directory("prepare");
        std::fs::create_dir_all(&root)?;
        let markdown = root.join("中文 notes 😀.MD");
        let symbolic_markdown = root.join("alias.md");
        let unsupported = root.join("notes.txt");
        std::fs::write(&markdown, b"# hello\n")?;
        std::os::unix::fs::symlink(&markdown, &symbolic_markdown)?;
        std::fs::write(&unsupported, b"plain")?;

        let prepared = prepare_document_path_blocking(markdown.clone())?;
        assert_eq!(prepared.display_path, markdown);
        assert!(prepared.canonical_path.is_absolute());
        assert!(matches!(
            prepare_document_path_blocking(unsupported),
            Err(PreparedPathError::NotMarkdown(_))
        ));
        assert!(matches!(
            prepare_document_path_blocking(symbolic_markdown),
            Err(PreparedPathError::SymbolicLink(_))
        ));

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn finder_drop_classification_keeps_markdown_order_and_reports_other_types()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_directory("drop");
        let folder = root.join("workspace");
        std::fs::create_dir_all(&folder)?;
        let first = root.join("01.md");
        let second = root.join("02.markdown");
        let image = root.join("cover.png");
        let unsupported = root.join("data.bin");
        for path in [&first, &second, &image, &unsupported] {
            std::fs::write(path, b"fixture")?;
        }

        let classified = classify_dropped_paths_blocking(vec![
            folder.clone(),
            first.clone(),
            image,
            second.clone(),
            unsupported,
        ]);
        assert_eq!(classified.workspace_folder, Some(folder));
        assert_eq!(
            classified
                .markdown_documents
                .iter()
                .map(|document| document.display_path.clone())
                .collect::<Vec<_>>(),
            vec![first, second]
        );
        assert_eq!(classified.messages.len(), 2);

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn out_of_order_drop_classifications_are_drained_in_event_order()
    -> Result<(), DropSequenceError> {
        let first = DroppedPathClassification {
            workspace_folder: Some(PathBuf::from("workspace")),
            markdown_documents: vec![PreparedDocumentPath {
                display_path: PathBuf::from("first.md"),
                canonical_path: PathBuf::from("/first.md"),
            }],
            ..DroppedPathClassification::default()
        };
        let second = DroppedPathClassification {
            markdown_documents: vec![PreparedDocumentPath {
                display_path: PathBuf::from("second.md"),
                canonical_path: PathBuf::from("/second.md"),
            }],
            ..DroppedPathClassification::default()
        };
        let mut completions = std::collections::BTreeMap::new();
        let mut next = 1;
        completions.insert(2, (7, 12, second));
        assert!(take_ready_drop_classifications(&mut next, &mut completions)?.is_empty());
        completions.insert(1, (7, 11, first));

        let ready = take_ready_drop_classifications(&mut next, &mut completions)?;

        assert_eq!(next, 3);
        assert_eq!(ready.len(), 2);
        assert_eq!(ready[0].1, 11);
        assert_eq!(ready[1].1, 12);
        assert_eq!(
            ready[0].2.workspace_folder,
            Some(PathBuf::from("workspace"))
        );
        assert_eq!(
            ready[0].2.markdown_documents[0].display_path,
            PathBuf::from("first.md")
        );
        assert_eq!(
            ready[1].2.markdown_documents[0].display_path,
            PathBuf::from("second.md")
        );
        Ok(())
    }

    #[test]
    fn newer_close_intent_rejects_only_older_opens_for_the_same_path() {
        assert!(document_open_intent_is_current(4, None));
        assert!(!document_open_intent_is_current(4, Some(5)));
        assert!(!document_open_intent_is_current(5, Some(5)));
        assert!(document_open_intent_is_current(6, Some(5)));
    }

    #[test]
    fn startup_restore_merges_user_touched_scopes_without_losing_saved_workspace() {
        let saved_root = PathBuf::from("/saved/workspace");
        let saved = PersistedApplicationStateV1 {
            shell: ShellUiPreferences {
                theme_preference: ThemePreference::Light,
                ..ShellUiPreferences::default()
            },
            workspace: WorkspaceRestoreStateV1 {
                root: Some(saved_root.clone()),
                open_tabs: vec![PathBuf::from("/saved/one.md")],
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        };
        let current = PersistedApplicationStateV1 {
            shell: ShellUiPreferences {
                theme_preference: ThemePreference::CatppuccinMacchiato,
                ..ShellUiPreferences::default()
            },
            workspace: WorkspaceRestoreStateV1 {
                root: Some(PathBuf::from("/new/workspace")),
                open_tabs: vec![PathBuf::from("/new/two.md")],
                active_tab: Some(PathBuf::from("/new/two.md")),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        };

        let (shell_merged, truncated) = merge_restore_with_user_state(
            saved.clone(),
            current.clone(),
            true,
            false,
            false,
            false,
        );
        assert!(!truncated);
        assert_eq!(
            shell_merged.shell.theme_preference,
            ThemePreference::CatppuccinMacchiato
        );
        assert_eq!(shell_merged.workspace.root, Some(saved_root));

        let (workspace_merged, truncated) =
            merge_restore_with_user_state(saved, current, false, true, false, true);
        assert!(!truncated);
        assert_eq!(
            workspace_merged.workspace.root,
            Some(PathBuf::from("/new/workspace"))
        );
        assert_eq!(
            workspace_merged.workspace.open_tabs,
            vec![PathBuf::from("/new/two.md")]
        );
        assert_eq!(
            workspace_merged.workspace.active_tab,
            Some(PathBuf::from("/new/two.md"))
        );
    }

    #[test]
    fn user_tab_state_is_authoritative_bounded_and_keeps_its_active_tab() {
        let saved = PersistedApplicationStateV1 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![PathBuf::from("/saved/closed.md")],
                active_tab: Some(PathBuf::from("/saved/closed.md")),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        };
        let active = PathBuf::from("/current/active.md");
        let mut current_tabs = (0..MAX_APPLICATION_RESTORE_TABS)
            .map(|index| PathBuf::from(format!("/current/{index}.md")))
            .collect::<Vec<_>>();
        current_tabs.push(active.clone());
        current_tabs.push(PathBuf::from("/current/0.md"));
        let current = PersistedApplicationStateV1 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: current_tabs,
                active_tab: Some(active.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        };

        let (merged, truncated) =
            merge_restore_with_user_state(saved, current, false, false, false, true);

        assert!(truncated);
        assert_eq!(
            merged.workspace.open_tabs.len(),
            MAX_APPLICATION_RESTORE_TABS
        );
        assert!(merged.workspace.open_tabs.contains(&active));
        assert_eq!(merged.workspace.active_tab, Some(active));
        assert!(
            !merged
                .workspace
                .open_tabs
                .contains(&PathBuf::from("/saved/closed.md"))
        );
    }

    #[test]
    fn tab_interaction_generation_rejects_stale_restored_tabs() {
        assert!(restore_tabs_are_current(false, 4, 4));
        assert!(!restore_tabs_are_current(false, 5, 4));
        assert!(!restore_tabs_are_current(true, u64::MAX, u64::MAX));
    }

    #[test]
    fn transient_surfaces_prevent_async_document_focus_steal() {
        assert!(!preserve_transient_document_focus(
            false, false, false, false, false, false
        ));
        assert!(preserve_transient_document_focus(
            true, false, false, false, false, false
        ));
        assert!(preserve_transient_document_focus(
            false, true, false, false, false, false
        ));
        assert!(preserve_transient_document_focus(
            false, false, true, false, false, false
        ));
        assert!(preserve_transient_document_focus(
            false, false, false, true, false, false
        ));
        assert!(preserve_transient_document_focus(
            false, false, false, false, true, false
        ));
        assert!(preserve_transient_document_focus(
            false, false, false, false, false, true
        ));
    }

    #[test]
    fn transient_interaction_preserves_surface_before_or_during_path_restore() {
        assert!(preserve_transient_restore_surface(true, 2, 2));
        assert!(preserve_transient_restore_surface(false, 3, 2));
        assert!(!preserve_transient_restore_surface(false, 2, 2));
    }

    #[test]
    fn explicit_folder_epoch_only_supersedes_older_folder_intents() {
        assert!(folder_drop_epoch_is_current(4, 4));
        assert!(!folder_drop_epoch_is_current(3, 4));
    }

    #[test]
    fn restore_preparation_keeps_tab_order_active_path_and_no_document_bytes()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_directory("restore");
        let expanded = root.join("notes");
        std::fs::create_dir_all(&expanded)?;
        let first = expanded.join("first.md");
        let second = expanded.join("second.md");
        std::fs::write(&first, b"secret first document text")?;
        std::fs::write(&second, b"secret second document text")?;
        let state = WorkspaceRestoreStateV1 {
            root: Some(root.clone()),
            expanded_directories: vec![expanded],
            open_tabs: vec![first.clone(), second.clone()],
            active_tab: Some(first.clone()),
            ..WorkspaceRestoreStateV1::default()
        };

        let prepared = prepare_restore_state_blocking(state).map_err(std::io::Error::other)?;
        assert!(prepared.root.is_some());
        assert_eq!(prepared.documents.len(), 2);
        assert_eq!(prepared.documents[0].display_path, first);
        assert_eq!(prepared.documents[1].display_path, second);
        assert_eq!(
            prepared.active_canonical_path,
            Some(prepared.documents[0].canonical_path.clone())
        );
        let debug = format!("{prepared:?}");
        assert!(!debug.contains("secret first document text"));
        assert!(!debug.contains("secret second document text"));

        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
