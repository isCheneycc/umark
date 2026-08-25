//! Formal Umark application shell.
//!
//! The shell owns renderer state, one development document entity, responsive
//! chrome, renderer-side workspace sessions, and native action routing. Disk
//! work is always moved to a background executor; the shell persists only
//! content-free DTOs through the application boundary.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, ClickEvent, Context, DefiniteLength, DragMoveEvent, Entity, EventEmitter,
    ExternalPaths, Focusable as _, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, PathPromptOptions, PromptLevel, Render, ScrollHandle, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    UniformListScrollHandle, Window, WindowAppearance, deferred, div, px, uniform_list,
};
use gpui_component::{
    StyledExt as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{
        Copy as InputCopy, Cut as InputCut, Escape as InputEscape, Input, InputEvent, InputState,
        Paste as InputPaste, Redo as InputRedo, SelectAll as InputSelectAll, Undo as InputUndo,
    },
    menu::{ContextMenuExt as _, PopupMenuItem},
    tooltip::Tooltip,
    v_flex,
};
use umark_assets::{AttachmentImportRequest, AttachmentPolicy};
use umark_document::{
    AnchorBias, DocumentBuffer, DocumentIdentity, DocumentRevision, FileIoError, FileRevision,
    LoadedDocument, RecoveryId, SavePrecondition, Selection, TextAnchor, Utf8Offset,
    load_utf8_file_blocking, read_file_revision_blocking,
};
use umark_preview::{
    NativePreview, PreviewEvent, PreviewLink, PreviewLinkKind, PreviewScrollPosition,
};
use umark_rich_editor::actions::{RichCopy, RichCut, RichPaste, RichRedo, RichSelectAll, RichUndo};
use umark_rich_editor::{LinkEditDescriptor, RichEditor, RichEditorEvent, RichScrollPosition};
use umark_source_editor::actions::SourceEditorPaste;
use umark_workspace::{
    AnalysisCompletionAcceptance, AutosaveAcceptance, AutosavePreferences, AutosaveTrigger,
    ConfirmedFileWatchState, DocumentAnalysisState, DocumentOutlineEntry,
    DocumentPersistenceSession, DocumentPersistenceState, DocumentSaveError, DocumentSessionId,
    ExternalFileProbe, ExternalFileState, FileWatchActivation, FileWatchConfiguration,
    FileWatchCoordinator, FileWatchService, FileWatchServiceStatus, FileWatchStopHandle,
    FileWatchTarget, NormalizedFileEvent, NormalizedFileEventKind, PendingSaveDiscard,
    PreviewRevealRequest, RelativeMarkdownLink, ResolvedRelativeMarkdownLink, SaveAcceptance,
    SaveCompletion, SaveJob, SavePreparation, ScanAcceptance, ScanOptions, ScanPreparation,
    SelfSaveRegistry, TabModel, TabOpenStatus, TreeNodeId, WorkspaceDirectoryAuthorization,
    WorkspaceDirectoryPreflightJob, WorkspaceEntryKind, WorkspaceFileOperationCommitState,
    WorkspaceFileOperationJob, WorkspaceFileOperationKind, WorkspaceFileOperationOutcome,
    WorkspaceRestoreStateV1, WorkspaceRoot, WorkspaceScanCoordinator, WorkspaceSourceAuthorization,
    WorkspaceSourcePreflightJob, probe_external_file_blocking,
};

use crate::{
    actions::{
        CloseCurrentTab, CloseOtherTabs, CloseSettings, CloseTabsToRight, CycleTheme,
        MoveActiveDocumentToTrash, MoveWorkspaceEntry, MoveWorkspaceEntryToTrash, NewDocument,
        NewWorkspaceFolder, NewWorkspaceMarkdownFile, NextTab, OpenAbout, OpenFile, OpenFolder,
        OpenSelectedWorkspaceEntry, OpenSettings, PreviousTab, QuitUmark, RefreshWorkspace,
        RenameWorkspaceEntry, RevealInFinder, RevealWorkspaceEntryInFinder, SHELL_KEY_CONTEXT,
        SaveDocument, SaveDocumentAs, ShowSourceEditorDevelopment, ShowWelcome, ToggleFileSidebar,
        ToggleOutlineSidebar, WORKSPACE_TREE_KEY_CONTEXT,
    },
    application_state::{
        MAX_APPLICATION_RESTORE_TABS, MAX_PERSISTED_DOCUMENT_VIEWS, PersistedAnchorBias,
        PersistedApplicationStateV4, PersistedDocumentViewIdentity, PersistedDocumentViewMode,
        PersistedDocumentViewState, PersistedPreviewScrollPosition, PersistedRichScrollAnchor,
        PersistedSourceScrollPosition, PersistedSplitFocus, PersistedSplitRatio,
        PersistedTextAnchor, PersistedTextSelection,
    },
    autosave_recovery::{DurabilityRuntime, RecoveryCandidate, RecoveryStatus},
    document_session::{
        DocumentLoadAcceptance, DocumentLoadCoordinator, DocumentLoadPreparation,
        DocumentLoadState, DocumentLoadTicket, DocumentOpenErrorKind, DocumentOpenErrorView,
        DocumentViewMode, PreviewDocumentGeneration, ReadyDocumentSession, ReadyFileBinding,
        ReadyUntitledBinding, RealFileEditingMode, SessionTransition, UiDocumentSession,
    },
    document_surface::{
        SOURCE_EDITOR_DEMO_TEXT, render_document_error_surface, render_document_loading_surface,
        render_workspace_empty_document_surface, render_workspace_welcome_surface,
    },
    file_sidebar::{WorkspaceSidebarHandlers, render_workspace_file_sidebar},
    image_import::{
        ImageImportAcceptance, ImageImportBatchJob, ImageImportBatchResult, ImageImportCoordinator,
        ImageImportObservedState, ImageImportOrigin, ImageImportTicket, ImageInsertionLane,
        attachment_requests_from_clipboard, clipboard_contains_images, image_import_transaction,
        is_image_path as is_attachment_image_path,
    },
    mode_switcher::{ModeSwitcherHandlers, ModeSwitcherState},
    outline_sidebar::{OutlineSidebarStatus, render_outline_row, render_workspace_outline_sidebar},
    preview_integration::{
        LocalImageLoadAcceptance, LocalImageLoadCoordinator, LocalImageLoadPreparation,
        load_local_image_blocking, resolve_local_image_path_blocking,
    },
    read_only_document_surface::{DocumentSourceSurface, DocumentSourceSurfaceEvent},
    settings::{AutosaveSelectionHandler, ThemeSelectionHandler, render_settings_content},
    shell_layout::ShellLayout,
    shell_state::{AppShellState, ShellSurface, SystemAppearance, ThemePreference},
    source_editor_demo::{SourceEditorDemo, SourceEditorDevelopmentViewMode},
    split_layout::{
        EffectiveDocumentLayout, MIN_SPLIT_PANE_WIDTH, SPLIT_DIVIDER_WIDTH, resolve_document_layout,
    },
    tab_bar::{
        DocumentTabHandlers, DocumentTabState, DocumentTabVisualState, render_document_tab,
        render_document_tab_bar, render_surface_tab,
    },
    theme_adapter::{ShellPalette, ShellTypography, sync_component_theme},
    title_bar::{TitleBarHandlers, render_workspace_title_bar},
    workspace_ui::WorkspaceUiModel,
};

pub use crate::autosave_recovery::{
    NativeTerminationRecoveryIntent, NativeTerminationRecoveryOutcome, RecoveryRuntimeError,
    TerminationRecoveryError,
};

#[cfg(debug_assertions)]
use crate::{
    actions::{
        RequestNativeTermination, ShowImeSpike, ShowLowLevelInputSpike, ShowRichEditorDevelopment,
    },
    ime_spike_page::ImeSpikePage,
    rich_editor_demo::{RICH_EDITOR_DEMO_TEXT, RichEditorDemo},
    spike_page::SpikePage,
};

gpui::actions!(
    umark_application_menu,
    [
        /// Undo in the focused product editor.
        MenuUndo,
        /// Redo in the focused product editor.
        MenuRedo,
        /// Cut through the focused editable surface.
        MenuCut,
        /// Copy through the focused document surface.
        MenuCopy,
        /// Paste through the focused editable surface.
        MenuPaste,
        /// Select all through the focused document surface.
        MenuSelectAll,
        /// Open Find in the source-capable document lane.
        MenuFind,
        /// Move to the next source match.
        MenuFindNext,
        /// Move to the previous source match.
        MenuFindPrevious,
    ]
);

/// Whether development-only shell actions are present in this build.
pub const DEVELOPER_ACTIONS_ENABLED: bool = cfg!(debug_assertions);

const FILE_WATCH_POLL_INTERVAL: Duration = Duration::from_millis(50);
const FILE_WATCH_RETRY_INTERVAL: Duration = Duration::from_secs(1);

/// Exact diagnostic shown when the native cancellable-termination safety gate
/// prevents real-file mutation.
pub const SAFE_TERMINATION_UNAVAILABLE_DIAGNOSTIC: &str =
    "Editing is disabled because macOS safe-termination handling is unavailable.";

/// Application-supplied availability of safe native termination handling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SafeTerminationAvailability {
    /// The native bridge and its application handler are both installed.
    Available,
    /// One or both prerequisites are absent; real-file editing must fail closed.
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SafeTerminationGateState {
    StartupPending,
    RecoveryValidationPending,
    RecoveryValidationFailed,
    Enabled,
    PermanentlyFailed,
}

impl SafeTerminationGateState {
    const fn availability(self) -> SafeTerminationAvailability {
        match self {
            Self::Enabled => SafeTerminationAvailability::Available,
            Self::StartupPending
            | Self::RecoveryValidationPending
            | Self::RecoveryValidationFailed
            | Self::PermanentlyFailed => SafeTerminationAvailability::Unavailable,
        }
    }
}

impl SafeTerminationAvailability {
    const fn normal_editing_mode(self) -> RealFileEditingMode {
        match self {
            Self::Available => RealFileEditingMode::Editable,
            Self::Unavailable => RealFileEditingMode::ReadOnlySafeTerminationUnavailable,
        }
    }
}

/// Authoritative persistence state exposed to the application termination
/// coordinator for one Ready real-file session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminationDocumentState {
    /// The shared [`DocumentBuffer`] reports no edits after its save point.
    Clean,
    /// The shared [`DocumentBuffer`] authoritatively reports unsaved edits.
    Dirty,
    /// A save job is currently in flight.
    Saving,
    /// The most recent save failed before committing bytes.
    SaveFailed,
    /// The disk revision no longer matches the session precondition.
    Conflict,
    /// Bytes were renamed into place, but directory durability is uncertain.
    DurabilityUncertain,
}

/// Backing kind visible to application-level termination planning.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminationDocumentBacking {
    /// A real file whose path save may be requested.
    File {
        /// Current canonical target.
        path: PathBuf,
    },
    /// A pathless document that must rely on durable Recovery until Save As.
    Untitled,
}

/// Bounded renderer-neutral identity and state for one termination decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminationDocumentSummary {
    /// Process-local document session identity.
    pub id: DocumentSessionId,
    /// Lossy display title only; path identity remains lossless.
    pub title: String,
    /// Whether Save All should use a file save or Recovery durability.
    pub backing: TerminationDocumentBacking,
    /// Authoritative state classified from the document and save coordinator.
    pub state: TerminationDocumentState,
}

/// Stable tab-order snapshot used by the application termination coordinator.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminationSnapshot {
    /// Ready real-file sessions in current tab order. Loading/failed tabs have
    /// no mutable in-memory document and therefore do not participate.
    pub documents: Vec<TerminationDocumentSummary>,
    /// Loading sessions validated against the tab model but omitted from
    /// `documents` because no mutable document entity exists yet.
    pub loading_session_count: usize,
    /// Failed sessions validated against the tab model but omitted from
    /// `documents` because loading never produced a mutable document entity.
    pub failed_session_count: usize,
    /// Whether a tab-close, conflict, or Save As interaction is active locally.
    pub local_close_interaction_active: bool,
}

/// Typed failure from fail-closed application termination orchestration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminationControlError {
    /// A renderer-neutral tab had no matching UI session.
    MissingSession { session_id: DocumentSessionId },
    /// A UI session had no matching renderer-neutral tab descriptor.
    OrphanSession {
        /// Process-local identity stored as the session-map key.
        session_id: DocumentSessionId,
        /// Honest load-state classification for diagnostics.
        load_state: TerminationSessionLoadState,
    },
    /// A Ready UI session did not match the tab/persistence identities.
    InvalidReadySession {
        session_id: DocumentSessionId,
        detail: &'static str,
    },
    /// A real-file document contains transient IME marked text that has not
    /// been explicitly committed or cancelled by the platform input method.
    CompositionInProgress { session_id: DocumentSessionId },
    /// The requested session is not a Ready real-file document.
    SessionNotReady { session_id: DocumentSessionId },
    /// The save coordinator rejected or could not start a termination save.
    SaveDidNotStart { session_id: DocumentSessionId },
    /// Native Save All attempted a file save for a pathless document.
    SaveAsRequired { session_id: DocumentSessionId },
    /// No deferred conflict exists for this session.
    NoDeferredConflict { session_id: DocumentSessionId },
    /// A deferred conflict no longer belongs to any tab descriptor.
    DeferredConflictWithoutTab { session_id: DocumentSessionId },
    /// Safe editing was already enabled for this shell.
    SafeTerminationAlreadyAvailable,
    /// A permanent bridge/coordinator failure closed the gate for this shell.
    SafeTerminationPermanentlyUnavailable,
    /// The native termination review must finish before editing can be enabled.
    NativeTerminationReviewActive,
    /// Crash Recovery storage was not configured, so editing remains closed.
    RecoveryRuntimeUnavailable,
    /// Background Recovery storage validation has not completed yet.
    RecoveryValidationPending,
    /// Native termination authority was used outside an active review.
    NativeTerminationReviewNotActive,
}

/// Load-state classification used by fail-closed termination diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminationSessionLoadState {
    /// The selected file has not finished loading.
    Loading,
    /// The real document entity and persistence session exist.
    Ready,
    /// The selected file failed to load and has no mutable document entity.
    Failed,
}

impl std::fmt::Display for TerminationControlError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingSession { session_id } => {
                write!(
                    formatter,
                    "tab {} has no UI document session",
                    session_id.get()
                )
            }
            Self::OrphanSession {
                session_id,
                load_state,
            } => write!(
                formatter,
                "UI document session {} ({load_state:?}) has no tab descriptor",
                session_id.get()
            ),
            Self::InvalidReadySession { session_id, detail } => write!(
                formatter,
                "ready document session {} failed termination invariant: {detail}",
                session_id.get()
            ),
            Self::CompositionInProgress { session_id } => write!(
                formatter,
                "document session {} has active input-method composition; finish or cancel marked text before quitting",
                session_id.get()
            ),
            Self::SessionNotReady { session_id } => {
                write!(
                    formatter,
                    "document session {} is not ready",
                    session_id.get()
                )
            }
            Self::SaveDidNotStart { session_id } => write!(
                formatter,
                "termination save did not start for session {}",
                session_id.get()
            ),
            Self::SaveAsRequired { session_id } => write!(
                formatter,
                "document session {} is Untitled and requires Save As; native termination must use Recovery",
                session_id.get()
            ),
            Self::NoDeferredConflict { session_id } => write!(
                formatter,
                "document session {} has no deferred conflict",
                session_id.get()
            ),
            Self::DeferredConflictWithoutTab { session_id } => write!(
                formatter,
                "deferred conflict session {} has no tab descriptor",
                session_id.get()
            ),
            Self::SafeTerminationAlreadyAvailable => {
                formatter.write_str("safe-termination editing is already enabled")
            }
            Self::SafeTerminationPermanentlyUnavailable => formatter.write_str(
                "safe-termination editing was permanently disabled for this shell instance",
            ),
            Self::NativeTerminationReviewActive => formatter.write_str(
                "safe-termination editing cannot be enabled during native termination review",
            ),
            Self::RecoveryRuntimeUnavailable => {
                formatter.write_str("safe editing requires configured crash Recovery storage")
            }
            Self::RecoveryValidationPending => formatter.write_str(
                "safe editing is waiting for background crash Recovery storage validation",
            ),
            Self::NativeTerminationReviewNotActive => formatter
                .write_str("native termination authority requires an active termination review"),
        }
    }
}

impl std::error::Error for TerminationControlError {}

/// Structural shell change that should schedule a debounced application-state write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UmarkShellEvent {
    /// Theme, sidebar, workspace, expansion, tab order, or active tab changed.
    PersistenceChanged,
    /// One real document's authoritative dirty/save lifecycle changed.
    DocumentPersistenceChanged {
        /// Process-local document session whose state should be re-read.
        session_id: DocumentSessionId,
    },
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OutlineOwner {
    Development(PreviewDocumentGeneration),
    Document {
        session_id: DocumentSessionId,
        generation: PreviewDocumentGeneration,
    },
}

#[derive(Clone)]
struct SidebarResizeDrag {
    side: SidebarSide,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SplitResizeDrag {
    session_id: DocumentSessionId,
}

struct DocumentSessionSubscriptions {
    _source: Subscription,
    _source_surface: Subscription,
    _rich: Subscription,
    preview: Option<Subscription>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingRichLinkEdit {
    session_id: DocumentSessionId,
    load_generation: u64,
    rich_editor_id: gpui::EntityId,
    document_revision: DocumentRevision,
    selection: Selection,
    existing: Option<LinkEditDescriptor>,
}

impl PendingRichLinkEdit {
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SaveAsConflictQueuePolicy {
    Independent,
    AdvanceAfterPanel,
    CloseGuard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SaveAsInteractionPhase {
    Panel,
    InspectingTarget,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SaveAsInteractionTicket {
    session_id: DocumentSessionId,
    generation: u64,
    conflict_queue_policy: SaveAsConflictQueuePolicy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SaveAsInteraction {
    ticket: SaveAsInteractionTicket,
    phase: SaveAsInteractionPhase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DocumentSaveOrigin {
    User,
    Autosave,
    CloseGuard,
    SaveAsInteraction(SaveAsInteractionTicket),
    NativeTerminationCoordinator,
}

impl DocumentSaveOrigin {
    const fn is_native_termination_coordinator(self) -> bool {
        matches!(self, Self::NativeTerminationCoordinator)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AutosaveDisposition {
    StartSave,
    RearmAfterActiveSave,
    Pause,
}

const fn autosave_disposition(
    file_backed: bool,
    dirty: bool,
    composition_active: bool,
    persistence_state: &DocumentPersistenceState,
    native_termination_review_active: bool,
) -> AutosaveDisposition {
    if !file_backed || !dirty || composition_active || native_termination_review_active {
        return AutosaveDisposition::Pause;
    }
    match persistence_state {
        DocumentPersistenceState::Clean | DocumentPersistenceState::Dirty => {
            AutosaveDisposition::StartSave
        }
        DocumentPersistenceState::Saving { .. } => AutosaveDisposition::RearmAfterActiveSave,
        DocumentPersistenceState::SaveFailed { .. }
        | DocumentPersistenceState::Conflict { .. }
        | DocumentPersistenceState::DurabilityUncertain { .. }
        | DocumentPersistenceState::Closed => AutosaveDisposition::Pause,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PersistenceReschedule {
    autosave: bool,
    recovery: bool,
}

const fn persistence_reschedule_after_completion(
    succeeded: bool,
    has_follow_up: bool,
    dirty: bool,
    composition_active: bool,
) -> PersistenceReschedule {
    let terminal_dirty = !has_follow_up && dirty && !composition_active;
    PersistenceReschedule {
        autosave: terminal_dirty && succeeded,
        recovery: terminal_dirty,
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConflictQueueContinuation {
    Immediate,
    AfterSaveAsPanel,
}

#[cfg(test)]
fn conflict_queue_continuation<E>(answer: &Result<usize, E>) -> ConflictQueueContinuation {
    if matches!(answer, Ok(2)) {
        ConflictQueueContinuation::AfterSaveAsPanel
    } else {
        ConflictQueueContinuation::Immediate
    }
}

impl Render for SidebarResizeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

impl Render for SplitResizeDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

#[cfg(debug_assertions)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DeveloperSurface {
    ImeSpike,
    LowLevelInputSpike,
    RichEditor,
}

#[derive(Debug)]
struct PendingCloseBatch {
    sessions: VecDeque<DocumentSessionId>,
}

fn save_failure_blocks_pending_close(
    waiting: Option<DocumentSessionId>,
    next: Option<DocumentSessionId>,
    failed: DocumentSessionId,
) -> bool {
    waiting == Some(failed) || next == Some(failed)
}

#[derive(Clone, Debug)]
struct PreparedSaveAsTarget {
    display_path: PathBuf,
    canonical_path: PathBuf,
    precondition: SavePrecondition,
}

#[derive(Debug, Default)]
struct SaveTargetRegistry {
    staged_by_session: HashMap<DocumentSessionId, PreparedSaveAsTarget>,
    reserved_by_path: HashMap<PathBuf, DocumentSessionId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FileOperationRetarget {
    session_id: DocumentSessionId,
    old_canonical_path: PathBuf,
    new_path: PathBuf,
    new_canonical_path: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct WorkspaceTreeContextIdentity {
    root: WorkspaceRoot,
    path: PathBuf,
    kind: WorkspaceEntryKind,
}

#[derive(Clone, Debug)]
struct TrashPreflightPlan {
    operation_path: PathBuf,
    affected_identity: PathBuf,
    trashes_workspace_root: bool,
    affected: Vec<DocumentSessionId>,
    workspace_root: Option<WorkspaceRoot>,
    workspace_identity_path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
struct PreparedTrashRequest {
    plan: TrashPreflightPlan,
    expected_identity: umark_macos::FileSystemItemIdentity,
}

#[derive(Debug)]
enum TrashOperationFailure {
    WorkspaceBeforeMutation(umark_workspace::WorkspaceFileOperationError),
    WorkspaceAfterNative(umark_workspace::WorkspaceFileOperationError),
    NativeSafe(umark_macos::FinderIntegrationError),
    IdentityUncertain(umark_macos::FinderIntegrationError),
}

fn workspace_identity_for_native_trash(
    identity: umark_workspace::WorkspacePathIdentity,
) -> umark_macos::FileSystemItemIdentity {
    let kind = match identity.kind() {
        umark_workspace::WorkspacePathKind::RegularFile => {
            umark_macos::FileSystemItemKind::RegularFile
        }
        umark_workspace::WorkspacePathKind::Directory => umark_macos::FileSystemItemKind::Directory,
        umark_workspace::WorkspacePathKind::SymbolicLink => {
            umark_macos::FileSystemItemKind::SymbolicLink
        }
        umark_workspace::WorkspacePathKind::Other => umark_macos::FileSystemItemKind::Other,
    };
    umark_macos::FileSystemItemIdentity::new(identity.device(), identity.inode(), kind)
}

fn run_guarded_trash_operation(
    request: &PreparedTrashRequest,
) -> Result<(PathBuf, umark_macos::TrashItemOutcome), TrashOperationFailure> {
    if let Some(root) = request.plan.workspace_root.as_ref() {
        umark_workspace::verify_workspace_root_identity(root)
            .map_err(TrashOperationFailure::WorkspaceBeforeMutation)?;
    }

    let outcome = match umark_macos::move_item_to_trash_if_identity(
        &request.plan.operation_path,
        request.expected_identity,
    ) {
        Ok(outcome) => outcome,
        Err(error) => {
            let uncertain = native_trash_identity_is_uncertain(&error);
            if let Some(root) = request.plan.workspace_root.as_ref()
                && let Err(root_error) = umark_workspace::verify_workspace_root_identity(root)
            {
                return Err(if native_trash_failure_may_have_started(&error) {
                    TrashOperationFailure::WorkspaceAfterNative(root_error)
                } else {
                    TrashOperationFailure::WorkspaceBeforeMutation(root_error)
                });
            }
            return Err(if uncertain {
                TrashOperationFailure::IdentityUncertain(error)
            } else {
                TrashOperationFailure::NativeSafe(error)
            });
        }
    };

    let intentionally_removed_real_root = request.plan.trashes_workspace_root
        && request.expected_identity.kind() == umark_macos::FileSystemItemKind::Directory;
    if !intentionally_removed_real_root && let Some(root) = request.plan.workspace_root.as_ref() {
        umark_workspace::verify_workspace_root_identity(root)
            .map_err(TrashOperationFailure::WorkspaceAfterNative)?;
    }
    Ok((request.plan.operation_path.clone(), outcome))
}

fn native_trash_identity_is_uncertain(error: &umark_macos::FinderIntegrationError) -> bool {
    matches!(
        error,
        umark_macos::FinderIntegrationError::TrashIdentityMismatch {
            stage: umark_macos::TrashIdentityStage::FailurePreservation
                | umark_macos::TrashIdentityStage::AfterNativeCommit,
            ..
        } | umark_macos::FinderIntegrationError::TrashFailedAndSourceMissing { .. }
            | umark_macos::FinderIntegrationError::TrashPreservationCheckFailed { .. }
    )
}

fn native_trash_failure_may_have_started(error: &umark_macos::FinderIntegrationError) -> bool {
    matches!(
        error,
        umark_macos::FinderIntegrationError::TrashIdentityMismatch {
            stage: umark_macos::TrashIdentityStage::FailurePreservation
                | umark_macos::TrashIdentityStage::AfterNativeCommit,
            ..
        } | umark_macos::FinderIntegrationError::TrashFailed { .. }
            | umark_macos::FinderIntegrationError::TrashFailedAndSourceMissing { .. }
            | umark_macos::FinderIntegrationError::TrashPreservationCheckFailed { .. }
    )
}

fn workspace_trash_guard(
    root: Option<&WorkspaceRoot>,
    operation_path: &Path,
    affected_identity: &Path,
) -> (Option<WorkspaceRoot>, Option<PathBuf>) {
    let workspace_root = root.cloned().filter(|root| {
        affected_identity == root.canonical_path()
            || root.contains(affected_identity)
            || operation_path == root.display_path()
            || operation_path.starts_with(root.display_path())
            || operation_path == root.canonical_path()
            || operation_path.starts_with(root.canonical_path())
    });
    let workspace_identity_path = workspace_root.as_ref().and_then(|root| {
        if operation_path == root.display_path() && root.display_path() != root.canonical_path() {
            // The selected Workspace display path differs from the canonical
            // root because its final component or an ancestor is an alias.
            // Passing the canonical root selects the WorkspaceRoot branch of
            // the core preflight: it verifies both the stable canonical-root
            // token and the no-follow identity captured for that display
            // path. The native Trash source remains `operation_path`, so a
            // selected final symlink is moved without touching its target.
            Some(root.canonical_path().to_path_buf())
        } else if operation_path == root.canonical_path() || root.contains(operation_path) {
            // Prefer the exact lexical entry being moved. `affected_identity`
            // may be the canonical target of a leaf symlink and is used only
            // for affected-session membership/reconciliation.
            Some(operation_path.to_path_buf())
        } else if let Ok(relative) = operation_path.strip_prefix(root.display_path()) {
            (!relative.as_os_str().is_empty()).then(|| root.canonical_path().join(relative))
        } else if affected_identity == root.canonical_path() || root.contains(affected_identity) {
            // A loose display alias points into the Workspace. Native
            // no-follow identity binds that outside alias, while the root token
            // still prevents reconciliation against a replaced Workspace.
            None
        } else {
            // The display path is an alias within the Workspace but its
            // canonical target is outside. Native no-follow identity binds the
            // leaf while the Workspace token still guards root replacement.
            None
        }
    });
    (workspace_root, workspace_identity_path)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PendingRelativeLinkNavigation {
    source_session_id: DocumentSessionId,
    source_preview_generation: PreviewDocumentGeneration,
    source_canonical_path: PathBuf,
    destination: String,
}

/// Opaque, blocking shutdown work detached from the renderer and application
/// crate dependency graph.
///
/// Normal application termination moves this job to a background executor
/// after final state persistence. Dropping the shell remains a leak-prevention
/// fallback, but the normal path never joins the native watcher on GPUI's main
/// thread.
pub struct FileWatchShutdownJob {
    stops: Vec<FileWatchStopHandle>,
}

impl FileWatchShutdownJob {
    /// Joins every active or already-retiring native owner thread.
    ///
    /// # Errors
    ///
    /// Returns a non-content diagnostic if native shutdown fails.
    pub fn run(self) -> Result<(), String> {
        let mut failures = Vec::new();
        for stop in self.stops {
            if let Err(error) = stop.join() {
                failures.push(format!("native watcher stop/join failed: {error}"));
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("; "))
        }
    }
}

#[derive(Clone, Debug)]
struct FileWatchProbeIntent {
    watch_generation: u64,
    path: PathBuf,
    expected_revision: FileRevision,
}

#[derive(Debug)]
struct FileWatchProbeLane {
    active_request: u64,
    pending_latest: Option<FileWatchProbeIntent>,
}

#[derive(Debug)]
struct FileWatchProbeCompletion {
    session_id: DocumentSessionId,
    request_generation: u64,
    intent: FileWatchProbeIntent,
    probe: ExternalFileProbe,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FileWatchTargetPlanDecision {
    Satisfied,
    AwaitSubmitted,
    SubmitDesired,
}

fn file_watch_target_plan_decision(
    active: &[FileWatchTarget],
    submitted: Option<&FileWatchConfiguration>,
    desired: &[FileWatchTarget],
) -> FileWatchTargetPlanDecision {
    if submitted.is_some() {
        FileWatchTargetPlanDecision::AwaitSubmitted
    } else if active == desired {
        FileWatchTargetPlanDecision::Satisfied
    } else {
        FileWatchTargetPlanDecision::SubmitDesired
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DiskReloadOrigin {
    AutomaticCleanChange,
    ExplicitConflictChoice,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DiskReloadRequest {
    generation: u64,
    origin: DiskReloadOrigin,
    ready_generation: u64,
    canonical_path: PathBuf,
    document_identity: DocumentIdentity,
    document_revision: DocumentRevision,
    expected_file_revision: FileRevision,
    expected_external_state: ExternalFileState,
}

#[derive(Clone, Copy)]
struct DiskReloadObservedState<'a> {
    ready_generation: u64,
    tab_canonical_path: Option<&'a Path>,
    persistence_target: Option<&'a Path>,
    document_identity: &'a DocumentIdentity,
    document_revision: DocumentRevision,
    file_revision: Option<FileRevision>,
    external_state: ExternalFileState,
    composition_active: bool,
    saving: bool,
    dirty: bool,
    loaded_revision: FileRevision,
}

fn disk_reload_request_is_current(
    request: &DiskReloadRequest,
    observed: &DiskReloadObservedState<'_>,
) -> bool {
    let loaded_matches_evidence = matches!(
        request.expected_external_state,
        ExternalFileState::ChangedOnDisk { revision }
            if observed.loaded_revision == revision
    );
    let automatic_policy_still_holds =
        request.origin != DiskReloadOrigin::AutomaticCleanChange || !observed.dirty;
    loaded_matches_evidence
        && observed.ready_generation == request.ready_generation
        && observed.tab_canonical_path == Some(request.canonical_path.as_path())
        && observed.persistence_target == Some(request.canonical_path.as_path())
        && observed.document_identity == &request.document_identity
        && observed.document_revision == request.document_revision
        && observed.file_revision == Some(request.expected_file_revision)
        && observed.external_state == request.expected_external_state
        && !observed.composition_active
        && !observed.saving
        && automatic_policy_still_holds
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ExternalConflictPromptEvidence {
    ready_generation: u64,
    canonical_path: PathBuf,
    document_identity: DocumentIdentity,
    document_revision: DocumentRevision,
    file_revision: Option<FileRevision>,
    external_state: ExternalFileState,
    dirty: bool,
    composition_active: bool,
    saving: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExternalConflictPromptDisposition {
    ApplyChoice,
    ReconcileExactState,
}

fn external_conflict_prompt_disposition(
    expected: &ExternalConflictPromptEvidence,
    current: Option<&ExternalConflictPromptEvidence>,
    deferred_reconciliation: bool,
) -> ExternalConflictPromptDisposition {
    if !deferred_reconciliation && current == Some(expected) {
        ExternalConflictPromptDisposition::ApplyChoice
    } else {
        ExternalConflictPromptDisposition::ReconcileExactState
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DocumentChangeReconciliation {
    None,
    Defer,
    Probe,
}

fn document_change_reconciliation(
    dirty: bool,
    external_state: ExternalFileState,
    interaction_active: bool,
) -> DocumentChangeReconciliation {
    if dirty || external_state == ExternalFileState::InSync {
        DocumentChangeReconciliation::None
    } else if interaction_active {
        DocumentChangeReconciliation::Defer
    } else {
        DocumentChangeReconciliation::Probe
    }
}

impl SaveTargetRegistry {
    fn is_empty(&self) -> bool {
        self.staged_by_session.is_empty() && self.reserved_by_path.is_empty()
    }

    fn owner(&self, canonical_path: &Path) -> Option<DocumentSessionId> {
        self.reserved_by_path.get(canonical_path).copied()
    }

    fn reserve(
        &mut self,
        session_id: DocumentSessionId,
        target: PreparedSaveAsTarget,
    ) -> Result<(), DocumentSessionId> {
        if let Some(existing) = self.owner(&target.canonical_path)
            && existing != session_id
        {
            return Err(existing);
        }
        self.reserved_by_path
            .insert(target.canonical_path.clone(), session_id);
        self.staged_by_session.insert(session_id, target);
        Ok(())
    }

    fn staged(&self, session_id: DocumentSessionId) -> Option<PreparedSaveAsTarget> {
        self.staged_by_session.get(&session_id).cloned()
    }

    fn release(&mut self, session_id: DocumentSessionId) {
        let Some(staged) = self.staged_by_session.remove(&session_id) else {
            return;
        };
        if self.owner(&staged.canonical_path) == Some(session_id) {
            self.reserved_by_path.remove(&staged.canonical_path);
        }
    }
}

/// Root view for the formal Umark window.
pub struct UmarkRoot {
    state: AppShellState,
    autosave_preferences: AutosavePreferences,
    durability: DurabilityRuntime,
    autosave_tasks: HashMap<DocumentSessionId, Task<()>>,
    recovery_debounce_tasks: HashMap<DocumentSessionId, Task<()>>,
    closing_recovery_sessions: HashSet<DocumentSessionId>,
    recovery_candidates: VecDeque<RecoveryCandidate>,
    recovery_prompt_active: bool,
    recovery_prompt_retry_generation: u64,
    recovery_prompt_retry_scheduled: bool,
    next_recovery_identity: u64,
    shell_focus: gpui::FocusHandle,
    tree_focus: gpui::FocusHandle,
    tree_scroll: UniformListScrollHandle,
    outline_scroll: UniformListScrollHandle,
    tab_scroll: ScrollHandle,
    demo_document: Entity<DocumentBuffer>,
    source_editor_demo: Entity<SourceEditorDemo>,
    #[cfg(debug_assertions)]
    rich_editor_demo: Entity<RichEditorDemo>,
    workspace_ui: WorkspaceUiModel,
    tabs: TabModel,
    sessions: HashMap<DocumentSessionId, UiDocumentSession>,
    source_surfaces: HashMap<DocumentSessionId, Entity<DocumentSourceSurface>>,
    session_subscriptions: HashMap<DocumentSessionId, DocumentSessionSubscriptions>,
    scan_coordinator: Option<WorkspaceScanCoordinator>,
    load_coordinator: Option<DocumentLoadCoordinator>,
    image_load_coordinator: Option<LocalImageLoadCoordinator>,
    image_import_coordinator: Option<ImageImportCoordinator>,
    attachment_policy: AttachmentPolicy,
    image_import_naming_generation: u64,
    image_import_progress: HashMap<DocumentSessionId, (u64, usize)>,
    file_watch_service: Option<FileWatchService>,
    file_watch_coordinator: Option<FileWatchCoordinator>,
    file_watch_submitted_configuration: Option<FileWatchConfiguration>,
    file_watch_desired_targets: Vec<FileWatchTarget>,
    file_watch_active_targets: Vec<FileWatchTarget>,
    file_watch_retry_at: Option<Instant>,
    file_watch_failure: Option<String>,
    file_watch_fail_closed_sessions: HashSet<DocumentSessionId>,
    persistence_identity_fail_closed_sessions: HashSet<DocumentSessionId>,
    file_watch_polling: bool,
    file_watch_restart_generation: u64,
    file_watch_restart_scheduled: bool,
    file_watch_retirements: Vec<FileWatchStopHandle>,
    file_watch_retirement_polling: bool,
    file_watch_shutdown_committed: bool,
    file_watch_probe_generation: u64,
    file_watch_probes: HashMap<DocumentSessionId, FileWatchProbeLane>,
    file_watch_deferred_sessions: HashSet<DocumentSessionId>,
    self_save_registry: SelfSaveRegistry,
    workspace_root_request_loading: bool,
    workspace_root_request_error: Option<String>,
    workspace_scan_loading: bool,
    workspace_scan_error: Option<String>,
    workspace_scan_diagnostic: Option<String>,
    last_shell_error: Option<String>,
    last_shell_notice: Option<String>,
    showing_welcome: bool,
    restore_interaction_generation: u64,
    shell_preferences_touched: bool,
    autosave_preferences_touched: bool,
    workspace_root_touched: bool,
    workspace_expansion_touched: bool,
    tab_state_touched: bool,
    document_view_state_touched: HashSet<PersistedDocumentViewIdentity>,
    tab_interaction_generation: u64,
    tab_restore_permanently_invalidated: bool,
    document_intent_generation: u64,
    document_close_intents: HashMap<PathBuf, u64>,
    pending_restore_state: Option<PersistedApplicationStateV4>,
    pending_document_view_restores: HashMap<DocumentSessionId, PersistedDocumentViewState>,
    pending_recovery_document_view_restores: HashMap<RecoveryId, PersistedDocumentViewState>,
    pending_outline_heading_restores: HashMap<DocumentSessionId, Utf8Offset>,
    rich_link_input: Entity<InputState>,
    pending_rich_link_edit: Option<PendingRichLinkEdit>,
    rich_link_error: Option<String>,
    pending_relative_link_anchors: HashMap<DocumentSessionId, String>,
    pending_relative_link_navigation: VecDeque<PendingRelativeLinkNavigation>,
    applying_restore: bool,
    preserve_transient_surface_during_restore: bool,
    workspace_root_request_generation: u64,
    external_drop_generation: u64,
    next_external_drop_to_accept: u64,
    external_drop_epoch: u64,
    external_drop_completions:
        std::collections::BTreeMap<u64, (u64, u64, DroppedPathClassification)>,
    pending_close_batch: Option<PendingCloseBatch>,
    close_prompt_active: bool,
    close_save_waiting: Option<DocumentSessionId>,
    conflict_prompt_sessions: HashSet<DocumentSessionId>,
    save_targets: SaveTargetRegistry,
    save_as_interaction_generation: u64,
    save_as_interaction: Option<SaveAsInteraction>,
    safe_termination_gate_state: SafeTerminationGateState,
    native_termination_review_active: bool,
    deferred_conflict_sessions: HashSet<DocumentSessionId>,
    conflict_reload_generation: u64,
    conflict_reload_requests: HashMap<DocumentSessionId, DiskReloadRequest>,
    file_operation_generation: u64,
    file_operation_active: bool,
    file_operation_sessions: HashSet<DocumentSessionId>,
    #[cfg(debug_assertions)]
    developer_surface: Option<DeveloperSurface>,
    #[cfg(debug_assertions)]
    ime_spike: Option<Entity<ImeSpikePage>>,
    #[cfg(debug_assertions)]
    low_level_input_spike: Option<Entity<SpikePage>>,
    _subscriptions: Vec<Subscription>,
}

impl UmarkRoot {
    /// Creates an honest Welcome shell and one document per development demo.
    ///
    /// Construction deliberately fails closed. The application must first
    /// attach its application-level coordinator and only then call
    /// [`Self::enable_safe_termination_editing`]. This ordering prevents a
    /// real-file editor from becoming mutable during partially initialized
    /// startup.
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
        let rich_link_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com"));
        #[cfg(debug_assertions)]
        let rich_demo_document = cx.new(|_| DocumentBuffer::from_text(RICH_EDITOR_DEMO_TEXT));
        #[cfg(debug_assertions)]
        let rich_editor_demo = cx.new(|cx| {
            RichEditorDemo::new(rich_demo_document, state.resolved_theme.clone(), window, cx)
        });
        let shell_focus = cx.focus_handle();
        let tree_focus = cx.focus_handle().tab_stop(true);
        let tree_scroll = UniformListScrollHandle::new();
        let outline_scroll = UniformListScrollHandle::new();
        let tab_scroll = ScrollHandle::new();
        shell_focus.focus(window, cx);
        let appearance_subscription =
            cx.observe_window_appearance(window, Self::window_appearance_changed);
        let activation_subscription =
            cx.observe_window_activation(window, Self::window_activation_changed);
        let rich_link_subscription = cx.subscribe_in(
            &rich_link_input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => this.confirm_rich_link_edit(window, cx),
                InputEvent::Change => {
                    this.rich_link_error = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } | InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let (scan_coordinator, load_coordinator, image_load_coordinator, last_shell_error) = match (
            WorkspaceScanCoordinator::new(),
            DocumentLoadCoordinator::new(),
            LocalImageLoadCoordinator::new(),
        ) {
            (Ok(scan), Ok(load), Ok(image)) => (Some(scan), Some(load), Some(image), None),
            (scan, load, image) => {
                let message = format!(
                    "Workspace coordinators unavailable: scan={}; load={}; image={}",
                    result_label(&scan),
                    result_label(&load),
                    result_label(&image)
                );
                eprintln!("Umark shell: {message}");
                (scan.ok(), load.ok(), image.ok(), Some(message))
            }
        };

        Self {
            state,
            autosave_preferences: AutosavePreferences::default(),
            durability: DurabilityRuntime::default(),
            autosave_tasks: HashMap::new(),
            recovery_debounce_tasks: HashMap::new(),
            closing_recovery_sessions: HashSet::new(),
            recovery_candidates: VecDeque::new(),
            recovery_prompt_active: false,
            recovery_prompt_retry_generation: 0,
            recovery_prompt_retry_scheduled: false,
            next_recovery_identity: 0,
            shell_focus,
            tree_focus,
            tree_scroll,
            outline_scroll,
            tab_scroll,
            demo_document,
            source_editor_demo,
            #[cfg(debug_assertions)]
            rich_editor_demo,
            workspace_ui: WorkspaceUiModel::new(),
            tabs: TabModel::new(),
            sessions: HashMap::new(),
            source_surfaces: HashMap::new(),
            session_subscriptions: HashMap::new(),
            scan_coordinator,
            load_coordinator,
            image_load_coordinator,
            image_import_coordinator: match ImageImportCoordinator::new() {
                Ok(coordinator) => Some(coordinator),
                Err(error) => {
                    eprintln!("Umark shell: image import coordinator unavailable: {error:?}");
                    None
                }
            },
            attachment_policy: AttachmentPolicy::default(),
            image_import_naming_generation: 0,
            image_import_progress: HashMap::new(),
            file_watch_service: None,
            file_watch_coordinator: None,
            file_watch_submitted_configuration: None,
            file_watch_desired_targets: Vec::new(),
            file_watch_active_targets: Vec::new(),
            file_watch_retry_at: None,
            file_watch_failure: None,
            file_watch_fail_closed_sessions: HashSet::new(),
            persistence_identity_fail_closed_sessions: HashSet::new(),
            file_watch_polling: false,
            file_watch_restart_generation: 0,
            file_watch_restart_scheduled: false,
            file_watch_retirements: Vec::new(),
            file_watch_retirement_polling: false,
            file_watch_shutdown_committed: false,
            file_watch_probe_generation: 0,
            file_watch_probes: HashMap::new(),
            file_watch_deferred_sessions: HashSet::new(),
            self_save_registry: SelfSaveRegistry::default(),
            workspace_root_request_loading: false,
            workspace_root_request_error: None,
            workspace_scan_loading: false,
            workspace_scan_error: None,
            workspace_scan_diagnostic: None,
            last_shell_error: last_shell_error
                .or_else(|| Some(String::from(SAFE_TERMINATION_UNAVAILABLE_DIAGNOSTIC))),
            last_shell_notice: None,
            showing_welcome: true,
            restore_interaction_generation: 0,
            shell_preferences_touched: false,
            autosave_preferences_touched: false,
            workspace_root_touched: false,
            workspace_expansion_touched: false,
            tab_state_touched: false,
            document_view_state_touched: HashSet::new(),
            tab_interaction_generation: 0,
            tab_restore_permanently_invalidated: false,
            document_intent_generation: 0,
            document_close_intents: HashMap::new(),
            pending_restore_state: None,
            pending_document_view_restores: HashMap::new(),
            pending_recovery_document_view_restores: HashMap::new(),
            pending_outline_heading_restores: HashMap::new(),
            rich_link_input,
            pending_rich_link_edit: None,
            rich_link_error: None,
            pending_relative_link_anchors: HashMap::new(),
            pending_relative_link_navigation: VecDeque::new(),
            applying_restore: false,
            preserve_transient_surface_during_restore: false,
            workspace_root_request_generation: 0,
            external_drop_generation: 0,
            next_external_drop_to_accept: 1,
            external_drop_epoch: 0,
            external_drop_completions: std::collections::BTreeMap::new(),
            pending_close_batch: None,
            close_prompt_active: false,
            close_save_waiting: None,
            conflict_prompt_sessions: HashSet::new(),
            save_targets: SaveTargetRegistry::default(),
            save_as_interaction_generation: 0,
            save_as_interaction: None,
            safe_termination_gate_state: SafeTerminationGateState::StartupPending,
            native_termination_review_active: false,
            deferred_conflict_sessions: HashSet::new(),
            conflict_reload_generation: 0,
            conflict_reload_requests: HashMap::new(),
            file_operation_generation: 0,
            file_operation_active: false,
            file_operation_sessions: HashSet::new(),
            #[cfg(debug_assertions)]
            developer_surface: None,
            #[cfg(debug_assertions)]
            ime_spike: None,
            #[cfg(debug_assertions)]
            low_level_input_spike: None,
            _subscriptions: vec![
                appearance_subscription,
                activation_subscription,
                rich_link_subscription,
            ],
        }
    }

    /// Returns the current renderer-neutral shell state.
    #[must_use]
    pub const fn state(&self) -> &AppShellState {
        &self.state
    }

    /// Returns the shell-owned Source Editor demo document.
    #[must_use]
    pub const fn demo_document(&self) -> &Entity<DocumentBuffer> {
        &self.demo_document
    }

    /// Detaches native file watching for the normal application-termination
    /// path without blocking the GPUI main thread.
    ///
    /// A cancelled termination must not call this method. Once taken, this
    /// shell permanently rejects runtime recreation, rejects all old
    /// generations, and no longer polls native events. The returned barrier
    /// includes both the active service and every earlier retirement whose
    /// native owner thread has not finished yet.
    #[must_use]
    pub fn take_file_watch_shutdown_job(&mut self) -> Option<FileWatchShutdownJob> {
        self.file_watch_shutdown_committed = true;
        self.file_watch_polling = false;
        self.file_watch_retirement_polling = false;
        self.file_watch_restart_scheduled = false;
        if let Some(mut coordinator) = self.file_watch_coordinator.take() {
            coordinator.close();
        }
        self.file_watch_submitted_configuration = None;
        self.file_watch_desired_targets.clear();
        self.file_watch_active_targets.clear();
        self.file_watch_retry_at = None;
        self.file_watch_failure = None;
        self.file_watch_probes.clear();
        self.file_watch_deferred_sessions.clear();
        let mut stops = std::mem::take(&mut self.file_watch_retirements);
        if let Some(service) = self.file_watch_service.take() {
            stops.push(service.begin_stop());
        }
        if stops.is_empty() {
            None
        } else {
            Some(FileWatchShutdownJob { stops })
        }
    }

    /// Configures the immutable Recovery directory without performing I/O.
    ///
    /// The application calls this immediately after window creation so an
    /// early native Quit can still protect committed edits. Supplying the same
    /// directory again is idempotent; changing it is rejected.
    pub fn configure_recovery_directory(
        &mut self,
        directory: PathBuf,
        cx: &mut Context<Self>,
    ) -> Result<(), RecoveryRuntimeError> {
        if !directory.is_absolute() {
            let error = RecoveryRuntimeError::Coordination(String::from(
                "Recovery directory must be an absolute path",
            ));
            self.record_shell_error(error.to_string(), cx);
            return Err(error);
        }
        match self.durability.configure(directory) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.record_shell_error(error.to_string(), cx);
                Err(error)
            }
        }
    }

    /// Starts the idempotent background launch scan after startup restore.
    pub fn start_recovery_scan(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), RecoveryRuntimeError> {
        let Some((generation, job)) = self.durability.start_scan()? else {
            return Ok(());
        };
        let task = cx.background_executor().spawn(async move {
            job.run().map(|completion| {
                let (documents, diagnostics) = completion.into_parts();
                let candidates = documents
                    .into_iter()
                    .map(RecoveryCandidate::inspect_source_blocking)
                    .collect();
                (candidates, diagnostics)
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_recovery_scan(generation, result, window, cx);
            }) {
                eprintln!("Umark Recovery scan could not reach its window: {error}");
            }
        })
        .detach();
        Ok(())
    }

    fn accept_recovery_scan(
        &mut self,
        generation: u64,
        result: Result<
            (
                Vec<RecoveryCandidate>,
                Vec<umark_workspace::RecoveryScanDiagnostic>,
            ),
            umark_document::RecoveryError,
        >,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.durability.scan_is_current(generation) {
            eprintln!("Umark Recovery scan ignored stale generation {generation}");
            return;
        }
        let completion = match result {
            Ok(completion) => completion,
            Err(error) => {
                if !self.durability.accept_scan_failure(generation) {
                    eprintln!(
                        "Umark Recovery scan failure ignored stale generation {generation}: {error}"
                    );
                    return;
                }
                self.fail_recovery_validation(
                    format!(
                        "Recovery storage validation failed; real-file editing remains disabled and scan may be retried: {error}"
                    ),
                    cx,
                );
                return;
            }
        };
        if !self.durability.accept_scan_success(generation) {
            eprintln!("Umark Recovery scan success ignored stale generation {generation}");
            return;
        }
        self.finish_recovery_validation(cx);
        let (candidates, diagnostics) = completion;
        let scanned_recovery_ids = observed_recovery_ids(
            candidates.iter().map(RecoveryCandidate::id),
            diagnostics.iter().map(|diagnostic| diagnostic.id()),
        );
        let missing_presentation_ids = self
            .pending_recovery_document_view_restores
            .keys()
            .copied()
            .filter(|recovery_id| !scanned_recovery_ids.contains(recovery_id))
            .collect::<Vec<_>>();
        for recovery_id in &missing_presentation_ids {
            self.pending_recovery_document_view_restores
                .remove(recovery_id);
            self.document_view_state_touched
                .insert(PersistedDocumentViewIdentity::recovery(*recovery_id));
        }
        if !missing_presentation_ids.is_empty() {
            eprintln!(
                "Umark Recovery: removed {} presentation record(s) with no durable Recovery candidate",
                missing_presentation_ids.len()
            );
            self.emit_persistence_changed(cx);
        }
        for diagnostic in &diagnostics {
            eprintln!(
                "Umark Recovery scan diagnostic: id={:?} error={}",
                diagnostic.id(),
                diagnostic.error()
            );
        }
        if !diagnostics.is_empty() {
            self.record_shell_notice(
                format!(
                    "Recovery found {} invalid item(s); valid documents remain available.",
                    diagnostics.len()
                ),
                cx,
            );
        }
        self.recovery_candidates.extend(candidates);
        self.present_next_recovery_candidate(window, cx);
    }

    fn finish_recovery_validation(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.safe_termination_gate_state,
            SafeTerminationGateState::RecoveryValidationPending
                | SafeTerminationGateState::RecoveryValidationFailed
        ) {
            return;
        }
        self.safe_termination_gate_state = SafeTerminationGateState::Enabled;
        self.restore_compound_editing_modes(cx);
        if self.last_shell_error.as_deref() == Some(SAFE_TERMINATION_UNAVAILABLE_DIAGNOSTIC) {
            self.last_shell_error = None;
        }
        eprintln!("Umark Recovery: storage validation passed; real-file editing gate opened");
        cx.notify();
    }

    fn fail_recovery_validation(&mut self, message: String, cx: &mut Context<Self>) {
        if !matches!(
            self.safe_termination_gate_state,
            SafeTerminationGateState::PermanentlyFailed
        ) {
            self.safe_termination_gate_state = SafeTerminationGateState::RecoveryValidationFailed;
        }
        if !self.native_termination_review_active {
            for session in self.sessions.values_mut() {
                if let DocumentLoadState::Ready { session, .. } = &mut session.load_state {
                    session.set_editing_mode(
                        RealFileEditingMode::ReadOnlySafeTerminationUnavailable,
                        cx,
                    );
                }
            }
        }
        self.record_shell_error(message, cx);
    }

    fn present_next_recovery_candidate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recovery_prompt_active {
            return;
        }
        if self.recovery_candidates.is_empty() {
            self.recovery_prompt_retry_scheduled = false;
            return;
        }
        let dialog_active = window.has_active_dialog(cx);
        self.present_next_recovery_candidate_with_dialog_state(dialog_active, window, cx);
    }

    fn present_next_recovery_candidate_with_dialog_state(
        &mut self,
        dialog_active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.recovery_prompt_active {
            return;
        }
        if self.recovery_candidates.is_empty() {
            self.recovery_prompt_retry_scheduled = false;
            return;
        }
        if dialog_active {
            self.defer_recovery_prompt(window, cx);
            return;
        }
        self.recovery_prompt_retry_scheduled = false;
        let Some(candidate) = self.recovery_candidates.front() else {
            return;
        };
        let title = candidate.document.source_path().map_or_else(
            || String::from("Untitled recovery"),
            |path| {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            },
        );
        let source = candidate.document.source_path().map_or_else(
            || String::from("No source path"),
            |path| path.to_string_lossy().into_owned(),
        );
        let detail = format_recovery_prompt_detail(
            &source,
            candidate.source_status.label(),
            candidate.document.captured_revision().get(),
            candidate.document.id(),
            candidate.record_revision().file_revision(),
            candidate.document.len_bytes(),
        );
        self.recovery_prompt_active = true;
        let prompt = window.prompt(
            PromptLevel::Warning,
            &format!("Recover {title}?"),
            Some(&detail),
            &["Restore", "Discard", "Later"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.recovery_prompt_active = false;
                match answer {
                    Ok(0) => {
                        if let Some(candidate) = this.recovery_candidates.pop_front() {
                            this.restore_recovery_candidate(candidate, window, cx);
                        }
                        this.present_next_recovery_candidate(window, cx);
                    }
                    Ok(1) => {
                        if let Some(candidate) = this.recovery_candidates.pop_front() {
                            this.discard_recovery_candidate(candidate, window, cx);
                        }
                    }
                    Ok(2) => {
                        this.defer_current_recovery_candidate(cx);
                        this.present_next_recovery_candidate(window, cx);
                    }
                    Ok(other) => this.record_shell_error(
                        format!("Recovery prompt returned unexpected choice {other}."),
                        cx,
                    ),
                    Err(error) => this
                        .record_shell_error(format!("Recovery prompt failed closed: {error}"), cx),
                }
            }) {
                eprintln!("Umark Recovery prompt could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn defer_current_recovery_candidate(&mut self, cx: &mut Context<Self>) {
        if self.recovery_candidates.pop_front().is_some() {
            self.record_shell_notice(
                String::from("Recovery was deferred until the next launch; no record was removed."),
                cx,
            );
        } else {
            self.record_shell_error(
                String::from(
                    "Recovery defer choice had no matching candidate; the store was not changed.",
                ),
                cx,
            );
        }
    }

    fn defer_recovery_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.recovery_prompt_retry_scheduled {
            return;
        }
        let Some(generation) = self.recovery_prompt_retry_generation.checked_add(1) else {
            self.record_shell_error(
                String::from(
                    "Recovery prompt retry generation is exhausted; pending Recovery remains on disk.",
                ),
                cx,
            );
            return;
        };
        self.recovery_prompt_retry_generation = generation;
        self.recovery_prompt_retry_scheduled = true;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if this.recovery_prompt_retry_generation != generation {
                    return;
                }
                this.recovery_prompt_retry_scheduled = false;
                this.present_next_recovery_candidate(window, cx);
            }) {
                eprintln!(
                    "Umark Recovery prompt retry could not reach its window for generation {generation}: {error}"
                );
            }
        })
        .detach();
    }

    fn discard_recovery_candidate(
        &mut self,
        candidate: RecoveryCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let job = match self.durability.prepare_candidate_discard(&candidate) {
            Ok(job) => job,
            Err(error) => {
                self.record_shell_error(format!("Recovery discard could not start: {error}"), cx);
                self.recovery_candidates.push_front(candidate);
                return;
            }
        };
        let reload = match self.durability.prepare_candidate_reload(&candidate) {
            Ok(job) => job,
            Err(error) => {
                self.record_shell_error(format!("Recovery reload could not start: {error}"), cx);
                self.recovery_candidates.push_front(candidate);
                return;
            }
        };
        let task = cx.background_executor().spawn(async move {
            let result = job.run();
            let refreshed = if matches!(
                result,
                Ok(umark_document::RecoveryRemovalOutcome::Missing)
                    | Ok(umark_document::RecoveryRemovalOutcome::Removed)
            ) {
                None
            } else {
                Some(reload.run())
            };
            (candidate, result, refreshed)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (candidate, result, refreshed) = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(umark_document::RecoveryRemovalOutcome::Missing)
                    | Ok(umark_document::RecoveryRemovalOutcome::Removed) => {
                        let identity = PersistedDocumentViewIdentity::recovery(candidate.id());
                        this.pending_recovery_document_view_restores
                            .remove(&candidate.id());
                        this.document_view_state_touched.insert(identity);
                        this.emit_persistence_changed(cx);
                        this.record_shell_notice(String::from("Recovery record discarded."), cx);
                    }
                    Ok(umark_document::RecoveryRemovalOutcome::Superseded { .. }) => {
                        this.record_shell_error(
                            String::from(
                                "Recovery changed while it was being discarded; the newer record was kept.",
                            ),
                            cx,
                        );
                        this.requeue_recovery_candidate(candidate, refreshed, cx);
                    }
                    Err(error) => {
                        this.record_shell_error(
                            format!("Recovery record could not be discarded: {error}"),
                            cx,
                        );
                        this.requeue_recovery_candidate(candidate, refreshed, cx);
                    }
                }
                this.present_next_recovery_candidate(window, cx);
            }) {
                eprintln!("Umark Recovery discard could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn requeue_recovery_candidate(
        &mut self,
        original: RecoveryCandidate,
        refreshed: Option<Result<RecoveryCandidate, umark_document::RecoveryError>>,
        cx: &mut Context<Self>,
    ) {
        match refreshed {
            Some(Ok(candidate)) => self.recovery_candidates.push_back(candidate),
            Some(Err(error)) => {
                self.record_shell_error(
                    format!(
                        "Recovery record remained actionable, but its latest bytes could not be reloaded: {error}"
                    ),
                    cx,
                );
                self.recovery_candidates.push_back(original);
            }
            None => self.recovery_candidates.push_back(original),
        }
    }

    fn restore_recovery_candidate(
        &mut self,
        candidate: RecoveryCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reload = match self.durability.prepare_candidate_reload(&candidate) {
            Ok(job) => job,
            Err(error) => {
                self.record_shell_error(format!("Recovery restore could not start: {error}"), cx);
                self.recovery_candidates.push_front(candidate);
                return;
            }
        };
        let task = cx.background_executor().spawn(async move { reload.run() });
        cx.spawn_in(window, async move |this, cx| {
            let refreshed = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                match refreshed {
                    Ok(refreshed) => {
                        if !this.install_recovery_candidate(refreshed, window, cx) {
                            this.recovery_candidates.push_back(candidate);
                        }
                    }
                    Err(error) => {
                        this.record_shell_error(
                            format!("Recovery could not be revalidated before restore: {error}"),
                            cx,
                        );
                        this.recovery_candidates.push_back(candidate);
                    }
                }
                this.present_next_recovery_candidate(window, cx);
            }) {
                eprintln!("Umark Recovery restore could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn install_recovery_candidate(
        &mut self,
        candidate: RecoveryCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let recovery_id = candidate.id();
        let record_revision = candidate.record_revision();
        let source_path = candidate.document.source_path().map(Path::to_path_buf);
        let source_revision = candidate.document.source_revision();
        let source = source_path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let document = candidate.document.into_document();
        let restored = match (source_path, source_revision) {
            (Some(path), Some(revision)) if path.is_absolute() => {
                if self.tabs.descriptor_for_canonical_path(&path).is_some() {
                    self.record_shell_notice(
                        String::from(
                            "The Recovery source is already open; restored bytes are isolated in an Untitled tab to preserve both buffers.",
                        ),
                        cx,
                    );
                    self.install_pathless_document(
                        recovery_id,
                        document,
                        Some(record_revision),
                        window,
                        cx,
                    )
                } else {
                    self.install_recovered_file_document(
                        path,
                        revision,
                        recovery_id,
                        record_revision,
                        document,
                        window,
                        cx,
                    )
                }
            }
            _ => self.install_pathless_document(
                recovery_id,
                document,
                Some(record_revision),
                window,
                cx,
            ),
        };
        if restored.is_some() {
            self.record_shell_notice(
                source.map_or_else(
                    || String::from("Recovered unsaved text into an Untitled tab."),
                    |path| {
                        format!(
                            "Recovered unsaved text from {path}; the source file was not overwritten."
                        )
                    },
                ),
                cx,
            );
        }
        restored.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    fn install_recovered_file_document(
        &mut self,
        path: PathBuf,
        source_revision: umark_document::FileRevision,
        recovery_id: RecoveryId,
        record_revision: umark_document::RecoveryRevision,
        buffer: DocumentBuffer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DocumentSessionId> {
        if self.tabs.len() >= MAX_APPLICATION_RESTORE_TABS {
            self.record_shell_error(
                format!(
                    "Umark supports at most {MAX_APPLICATION_RESTORE_TABS} simultaneous document tabs."
                ),
                cx,
            );
            return None;
        }
        let outcome = match self.tabs.open_or_focus(path.clone(), path.clone()) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.record_shell_error(format!("Recovered file tab could not open: {error}"), cx);
                return None;
            }
        };
        if outcome.status == TabOpenStatus::FocusedExisting {
            self.record_shell_error(
                String::from(
                    "Recovered bytes were not applied because the same source file is already open.",
                ),
                cx,
            );
            return None;
        }
        let Some(descriptor) = self.tabs.descriptor(outcome.id).cloned() else {
            self.record_shell_error(String::from("Recovered file descriptor is missing."), cx);
            return None;
        };
        if let Err(error) =
            self.durability
                .register_session(outcome.id, recovery_id, self.autosave_preferences)
        {
            let _ = self.tabs.close(outcome.id);
            self.record_shell_error(
                format!("Recovered file durability coordination failed: {error}"),
                cx,
            );
            return None;
        }
        self.durability
            .seed_recovered_session(outcome.id, record_revision);

        let document = cx.new(|_| buffer);
        let theme = self.state.resolved_theme.clone();
        let editor_document = document.clone();
        let editor_theme = theme.clone();
        let rich_document = document.clone();
        let rich_theme = theme.clone();
        let editing_mode = if self.native_termination_review_active {
            RealFileEditingMode::SuspendedForTerminationReview
        } else {
            self.normal_editing_mode_for_path(Some(&path))
        };
        let editor = cx.new(|cx| {
            let mut editor =
                umark_source_editor::SourceEditor::new(editor_document, editor_theme, window, cx);
            editor.set_read_only(editing_mode.is_read_only(), cx);
            editor
        });
        let rich_editor = cx.new(|cx| {
            let mut editor = RichEditor::new_pending(rich_document, rich_theme, window, cx);
            editor.set_read_only(editing_mode.is_read_only(), cx);
            editor
        });
        let preview = cx.new(move |cx| NativePreview::new(Arc::new(Default::default()), theme, cx));
        let persistence =
            match DocumentPersistenceSession::for_loaded_file(outcome.id, path, source_revision) {
                Ok(persistence) => persistence,
                Err(error) => {
                    self.durability.close_session(outcome.id);
                    let _ = self.tabs.close(outcome.id);
                    self.record_shell_error(
                        format!("Recovered file persistence failed: {error}"),
                        cx,
                    );
                    return None;
                }
            };
        let ready = match ReadyDocumentSession::try_new_with_editing_mode(
            &descriptor,
            document,
            editor.clone(),
            rich_editor,
            preview,
            ReadyFileBinding::new(persistence, recovery_id, editing_mode),
            cx,
        ) {
            Ok(ready) => ready,
            Err(error) => {
                self.durability.close_session(outcome.id);
                let _ = self.tabs.close(outcome.id);
                self.record_shell_error(
                    format!("Recovered file entity invariant failed: {error}"),
                    cx,
                );
                return None;
            }
        };
        let session = match UiDocumentSession::ready_recovered_file(descriptor, ready) {
            Ok(session) => session,
            Err(error) => {
                self.durability.close_session(outcome.id);
                let _ = self.tabs.close(outcome.id);
                self.record_shell_error(format!("Recovered file session failed: {error}"), cx);
                return None;
            }
        };
        self.install_ready_session_entities(outcome.id, session, editor, window, cx);
        Some(outcome.id)
    }

    fn install_pathless_document(
        &mut self,
        recovery_id: RecoveryId,
        buffer: DocumentBuffer,
        record_revision: Option<umark_document::RecoveryRevision>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DocumentSessionId> {
        if self.tabs.len() >= MAX_APPLICATION_RESTORE_TABS {
            self.record_shell_error(
                format!(
                    "Umark supports at most {MAX_APPLICATION_RESTORE_TABS} simultaneous document tabs."
                ),
                cx,
            );
            return None;
        }
        let outcome = match self.tabs.open_untitled(recovery_id) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.record_shell_error(format!("Untitled tab could not open: {error}"), cx);
                return None;
            }
        };
        if outcome.status == TabOpenStatus::FocusedExisting {
            self.activate_tab(outcome.id, window, cx);
            return Some(outcome.id);
        }
        let Some(descriptor) = self.tabs.descriptor(outcome.id).cloned() else {
            self.record_shell_error(String::from("Untitled tab descriptor is missing."), cx);
            return None;
        };
        if let Err(error) =
            self.durability
                .register_session(outcome.id, recovery_id, self.autosave_preferences)
        {
            let _ = self.tabs.close(outcome.id);
            self.record_shell_error(
                format!("Untitled durability coordination could not start: {error}"),
                cx,
            );
            return None;
        }
        if let Some(revision) = record_revision {
            self.durability.seed_recovered_session(outcome.id, revision);
        }

        let document = cx.new(|_| buffer);
        let theme = self.state.resolved_theme.clone();
        let editor_theme = theme.clone();
        let editor_document = document.clone();
        let rich_theme = theme.clone();
        let rich_document = document.clone();
        let editing_mode = if self.native_termination_review_active {
            RealFileEditingMode::SuspendedForTerminationReview
        } else {
            self.safe_termination_availability().normal_editing_mode()
        };
        let editor = cx.new(|cx| {
            let mut editor =
                umark_source_editor::SourceEditor::new(editor_document, editor_theme, window, cx);
            editor.set_read_only(editing_mode.is_read_only(), cx);
            editor
        });
        let rich_editor = cx.new(|cx| {
            let mut editor = RichEditor::new_pending(rich_document, rich_theme, window, cx);
            editor.set_read_only(editing_mode.is_read_only(), cx);
            editor
        });
        let preview = cx.new(move |cx| NativePreview::new(Arc::new(Default::default()), theme, cx));
        let persistence = match DocumentPersistenceSession::for_untitled(outcome.id) {
            Ok(persistence) => persistence,
            Err(error) => {
                self.durability.close_session(outcome.id);
                let _ = self.tabs.close(outcome.id);
                self.record_shell_error(
                    format!("Untitled persistence could not start: {error}"),
                    cx,
                );
                return None;
            }
        };
        let ready = match ReadyDocumentSession::try_new_untitled(
            &descriptor,
            document,
            editor.clone(),
            rich_editor,
            preview,
            ReadyUntitledBinding::new(persistence, editing_mode),
            cx,
        ) {
            Ok(ready) => ready,
            Err(error) => {
                self.durability.close_session(outcome.id);
                let _ = self.tabs.close(outcome.id);
                self.record_shell_error(format!("Untitled entity invariant failed: {error}"), cx);
                return None;
            }
        };
        let session = match UiDocumentSession::ready_untitled(descriptor, ready) {
            Ok(session) => session,
            Err(error) => {
                self.durability.close_session(outcome.id);
                let _ = self.tabs.close(outcome.id);
                self.record_shell_error(format!("Untitled session failed: {error}"), cx);
                return None;
            }
        };
        self.install_ready_session_entities(outcome.id, session, editor, window, cx);
        Some(outcome.id)
    }

    fn install_ready_session_entities(
        &mut self,
        session_id: DocumentSessionId,
        session: UiDocumentSession,
        editor: Entity<umark_source_editor::SourceEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (recovery_id, rich_editor) = match &session.load_state {
            DocumentLoadState::Ready { session, .. } => (
                Some(session.recovery_id()),
                Some(session.rich_editor().clone()),
            ),
            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => (None, None),
        };
        self.sessions.insert(session_id, session);
        if let Some(restored) = recovery_id.and_then(|recovery_id| {
            self.pending_recovery_document_view_restores
                .remove(&recovery_id)
        }) {
            self.pending_document_view_restores
                .insert(session_id, restored);
            self.apply_pending_document_view_restore(session_id, cx);
        }
        self.reconfigure_file_watching(window, cx);
        self.schedule_current_file_watch_probe(session_id, window, cx);
        let editor_for_subscription = editor.clone();
        let surface = cx.new(|cx| DocumentSourceSurface::new(editor, window, cx));
        self.source_surfaces.insert(session_id, surface.clone());
        let source_subscription = cx.subscribe_in(
            &editor_for_subscription,
            window,
            move |this, _, event: &umark_source_editor::SourceEditorEvent, window, cx| {
                this.handle_document_source_event(session_id, *event, window, cx);
            },
        );
        let source_surface_subscription = cx.subscribe_in(
            &surface,
            window,
            move |this, _, event: &DocumentSourceSurfaceEvent, window, cx| match event {
                DocumentSourceSurfaceEvent::PasteRequested => {
                    this.paste_images_or_dispatch_source(session_id, window, cx);
                }
            },
        );
        let Some(rich_editor) = rich_editor else {
            self.record_shell_error(
                String::from("Ready session lost its Rich Editor entity."),
                cx,
            );
            return;
        };
        let rich_subscription = cx.subscribe_in(
            &rich_editor,
            window,
            move |this, _, event: &RichEditorEvent, window, cx| {
                this.handle_document_rich_event(session_id, event.clone(), window, cx);
            },
        );
        self.session_subscriptions.insert(
            session_id,
            DocumentSessionSubscriptions {
                _source: source_subscription,
                _source_surface: source_surface_subscription,
                _rich: rich_subscription,
                preview: None,
            },
        );
        self.show_product_surface();
        self.schedule_initial_document_analysis(session_id, cx);
        self.mark_tab_state_changed(cx);
        Self::emit_document_persistence_changed(session_id, cx);
        self.focus_active_document(window, cx);
        self.synchronize_window_document_state(window, cx);
        cx.notify();
    }

    /// Returns the application-verified native termination safety gate.
    #[must_use]
    pub const fn safe_termination_availability(&self) -> SafeTerminationAvailability {
        self.safe_termination_gate_state.availability()
    }

    /// Requests real-file editing after the application coordinator is attached.
    ///
    /// This is the sole upgrade operation for the fail-closed gate. When the
    /// background Recovery storage probe already passed, it changes every
    /// Ready Source Editor to editable mode immediately. Otherwise it records
    /// the verified native-termination request while keeping all sessions
    /// read-only; accepting the Recovery scan opens the gate. The caller must
    /// invoke it only after both the native bridge and application-level
    /// termination coordinator have been installed successfully.
    ///
    /// # Errors
    ///
    /// Returns a typed error if the gate is already enabled, was permanently
    /// disabled, or a native termination review is active. No error path
    /// partially changes editors.
    pub fn enable_safe_termination_editing(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), TerminationControlError> {
        if self.native_termination_review_active {
            return Err(TerminationControlError::NativeTerminationReviewActive);
        }
        if !self.durability.is_configured() {
            return Err(TerminationControlError::RecoveryRuntimeUnavailable);
        }
        match self.safe_termination_gate_state {
            SafeTerminationGateState::StartupPending => {
                if !self.durability.is_validated() {
                    self.safe_termination_gate_state =
                        SafeTerminationGateState::RecoveryValidationPending;
                    eprintln!(
                        "Umark Recovery: safe editing requested; waiting for background storage validation"
                    );
                    cx.notify();
                    return Ok(());
                }
            }
            SafeTerminationGateState::RecoveryValidationPending => {
                return Err(TerminationControlError::RecoveryValidationPending);
            }
            SafeTerminationGateState::RecoveryValidationFailed => {
                return Err(TerminationControlError::RecoveryRuntimeUnavailable);
            }
            SafeTerminationGateState::Enabled => {
                return Err(TerminationControlError::SafeTerminationAlreadyAvailable);
            }
            SafeTerminationGateState::PermanentlyFailed => {
                return Err(TerminationControlError::SafeTerminationPermanentlyUnavailable);
            }
        }

        self.safe_termination_gate_state = SafeTerminationGateState::Enabled;
        self.restore_compound_editing_modes(cx);
        if self.last_shell_error.as_deref() == Some(SAFE_TERMINATION_UNAVAILABLE_DIAGNOSTIC) {
            self.last_shell_error = None;
        }
        cx.notify();
        Ok(())
    }

    /// Captures all Ready real-file sessions in stable tab order.
    ///
    /// Dirty state is always read from the shared [`DocumentBuffer`]. Loading
    /// and failed tabs carry no mutable in-memory document and are intentionally
    /// omitted. Any Ready identity mismatch fails closed instead of silently
    /// skipping a potentially dirty document.
    pub fn termination_snapshot<C: gpui::AppContext>(
        &self,
        cx: &C,
    ) -> Result<TerminationSnapshot, TerminationControlError> {
        let mut documents = Vec::new();
        let mut tab_session_ids = HashSet::with_capacity(self.tabs.len());
        let mut loading_session_count = 0;
        let mut failed_session_count = 0;
        for descriptor in self.tabs.tabs() {
            tab_session_ids.insert(descriptor.id);
            let session = self.sessions.get(&descriptor.id).ok_or(
                TerminationControlError::MissingSession {
                    session_id: descriptor.id,
                },
            )?;
            if session.descriptor.id != descriptor.id {
                return Err(TerminationControlError::InvalidReadySession {
                    session_id: descriptor.id,
                    detail: "tab and UI session identities differ",
                });
            }
            if session.descriptor.location != descriptor.location {
                return Err(TerminationControlError::InvalidReadySession {
                    session_id: descriptor.id,
                    detail: "tab and UI session backing identities differ",
                });
            }
            let session = match &session.load_state {
                DocumentLoadState::Ready { session, .. } => session,
                DocumentLoadState::Loading(_) => {
                    loading_session_count += 1;
                    continue;
                }
                DocumentLoadState::Failed { .. } => {
                    failed_session_count += 1;
                    continue;
                }
            };
            if session.persistence().session_id() != descriptor.id {
                return Err(TerminationControlError::InvalidReadySession {
                    session_id: descriptor.id,
                    detail: "persistence belongs to another session",
                });
            }
            match (session.persistence().target(), descriptor.canonical_path()) {
                (Some(target), Some(canonical_path)) if target == canonical_path => {}
                (None, None) if descriptor.is_untitled() => {}
                _ => {
                    return Err(TerminationControlError::InvalidReadySession {
                        session_id: descriptor.id,
                        detail: "persistence target differs from tab backing",
                    });
                }
            }
            let (editor_document_id, editor_read_only) =
                session.source_editor().read_with(cx, |editor, _| {
                    (editor.document().entity_id(), editor.is_read_only())
                });
            if editor_document_id != session.document().entity_id() {
                return Err(TerminationControlError::InvalidReadySession {
                    session_id: descriptor.id,
                    detail: "Source Editor references another DocumentBuffer",
                });
            }
            if editor_read_only != session.editing_mode().is_read_only() {
                return Err(TerminationControlError::InvalidReadySession {
                    session_id: descriptor.id,
                    detail: "Source Editor read-only state differs from its editing mode",
                });
            }
            let (rich_document_id, rich_read_only) =
                session.rich_editor().read_with(cx, |editor, _| {
                    (editor.document().entity_id(), editor.is_read_only())
                });
            if rich_document_id != session.document().entity_id() {
                return Err(TerminationControlError::InvalidReadySession {
                    session_id: descriptor.id,
                    detail: "Rich Editor references another DocumentBuffer",
                });
            }
            if rich_read_only != session.editing_mode().is_read_only() {
                return Err(TerminationControlError::InvalidReadySession {
                    session_id: descriptor.id,
                    detail: "Rich Editor read-only state differs from its editing mode",
                });
            }
            let (authoritative_dirty, composition_active) =
                session.document().read_with(cx, |document, _| {
                    (document.is_dirty(), document.composition().is_some())
                });
            if composition_active {
                return Err(TerminationControlError::CompositionInProgress {
                    session_id: descriptor.id,
                });
            }
            let state = match session.persistence().state() {
                DocumentPersistenceState::Saving { .. } => TerminationDocumentState::Saving,
                DocumentPersistenceState::SaveFailed { .. } => TerminationDocumentState::SaveFailed,
                DocumentPersistenceState::Conflict { .. } => TerminationDocumentState::Conflict,
                DocumentPersistenceState::DurabilityUncertain { .. } => {
                    TerminationDocumentState::DurabilityUncertain
                }
                DocumentPersistenceState::Clean | DocumentPersistenceState::Dirty => {
                    if authoritative_dirty {
                        TerminationDocumentState::Dirty
                    } else {
                        TerminationDocumentState::Clean
                    }
                }
                DocumentPersistenceState::Closed => {
                    return Err(TerminationControlError::InvalidReadySession {
                        session_id: descriptor.id,
                        detail: "visible Ready session has closed persistence",
                    });
                }
            };
            documents.push(TerminationDocumentSummary {
                id: descriptor.id,
                title: descriptor.title.to_string_lossy().into_owned(),
                backing: descriptor.canonical_path().map_or(
                    TerminationDocumentBacking::Untitled,
                    |path| TerminationDocumentBacking::File {
                        path: path.to_path_buf(),
                    },
                ),
                state,
            });
        }
        if let Some((session_id, session)) = self
            .sessions
            .iter()
            .find(|(session_id, _)| !tab_session_ids.contains(session_id))
        {
            let load_state = match &session.load_state {
                DocumentLoadState::Loading(_) => TerminationSessionLoadState::Loading,
                DocumentLoadState::Ready { .. } => TerminationSessionLoadState::Ready,
                DocumentLoadState::Failed { .. } => TerminationSessionLoadState::Failed,
            };
            return Err(TerminationControlError::OrphanSession {
                session_id: *session_id,
                load_state,
            });
        }
        Ok(TerminationSnapshot {
            documents,
            loading_session_count,
            failed_session_count,
            local_close_interaction_active: self.pending_close_batch.is_some()
                || self.close_prompt_active
                || self.close_save_waiting.is_some()
                || !self.conflict_prompt_sessions.is_empty()
                || self.save_as_interaction.is_some()
                || self.file_operation_active,
        })
    }

    /// Freezes every Ready real-file editor before native termination review.
    ///
    /// The returned snapshot is captured before mutation so an invariant error
    /// cannot leave only part of the session set frozen.
    pub fn begin_native_termination_review(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<TerminationSnapshot, TerminationControlError> {
        let snapshot = self.termination_snapshot(cx)?;
        self.native_termination_review_active = true;
        // Native review takes exclusive ownership of persistence. Dropping
        // the ordinary debounce tasks cancels delayed callbacks before an
        // explicit Save All or Don't Save establishes its final decision.
        // Recovery callbacks also check the gate because one may already be
        // queued on the foreground executor when review begins.
        self.autosave_tasks.clear();
        self.recovery_debounce_tasks.clear();
        for session in self.sessions.values_mut() {
            if let DocumentLoadState::Ready { session, .. } = &mut session.load_state {
                session.set_editing_mode(RealFileEditingMode::SuspendedForTerminationReview, cx);
            }
        }
        cx.notify();
        Ok(snapshot)
    }

    /// Prepares and waits for aggregate Recovery durability during native quit.
    ///
    /// The returned task is internally bounded to ten seconds. It owns
    /// generation checks and never exposes document or Recovery-store objects
    /// to the application coordinator.
    pub fn prepare_recovery_for_native_termination(
        &mut self,
        intent: NativeTerminationRecoveryIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<
        Task<Result<NativeTerminationRecoveryOutcome, TerminationRecoveryError>>,
        TerminationRecoveryError,
    > {
        if !self.native_termination_review_active {
            return Err(TerminationRecoveryError::NativeReviewNotActive);
        }
        if !self.durability.is_configured() {
            if self.safe_termination_availability() != SafeTerminationAvailability::Unavailable {
                return Err(TerminationRecoveryError::RuntimeNotConfigured);
            }
            let safe_ready_count = self
                .sessions
                .values()
                .filter(|ui_session| {
                    matches!(ui_session.load_state, DocumentLoadState::Ready { .. })
                })
                .try_fold(0usize, |count, ui_session| {
                    let DocumentLoadState::Ready { session, .. } = &ui_session.load_state else {
                        return Ok(count);
                    };
                    if ui_session.descriptor.is_untitled()
                        || session.is_dirty(cx)
                        || session.editing_mode()
                            != RealFileEditingMode::SuspendedForTerminationReview
                        || !session.source_editor().read(cx).is_read_only()
                        || self.durability.has_session(ui_session.descriptor.id)
                    {
                        return Err(TerminationRecoveryError::RuntimeNotConfigured);
                    }
                    Ok(count + 1)
                })?;
            if !self.closing_recovery_sessions.is_empty() {
                return Err(TerminationRecoveryError::RuntimeNotConfigured);
            }
            return Ok(Task::ready(Ok(NativeTerminationRecoveryOutcome {
                intent,
                processed: safe_ready_count,
                retained: 0,
            })));
        }
        let generation = self.durability.next_termination_generation()?;
        let mut targets = Vec::new();
        let ready_ids = self
            .tabs
            .tabs()
            .iter()
            .filter_map(|descriptor| {
                matches!(
                    self.sessions
                        .get(&descriptor.id)
                        .map(|session| &session.load_state),
                    Some(DocumentLoadState::Ready { .. })
                )
                .then_some(descriptor.id)
            })
            .collect::<Vec<_>>();

        for session_id in ready_ids {
            match intent {
                NativeTerminationRecoveryIntent::EnsureDurable => {
                    let (document, source_path, source_revision, dirty) = self
                        .sessions
                        .get(&session_id)
                        .and_then(|session| match &session.load_state {
                            DocumentLoadState::Ready { session, .. } => Some((
                                session.document().clone(),
                                session.persistence().target().map(Path::to_path_buf),
                                session.persistence().file_revision(),
                                session.is_dirty(cx),
                            )),
                            _ => None,
                        })
                        .ok_or_else(|| TerminationRecoveryError::SnapshotFailed {
                            session_id,
                            message: String::from("Ready session disappeared"),
                        })?;
                    let (preparation, expected_revision) = if dirty {
                        let snapshot =
                            document.read(cx).committed_snapshot().map_err(
                                |error| match error {
                                    umark_document::TransactionError::CompositionInProgress {
                                        ..
                                    } => TerminationRecoveryError::CompositionInProgress {
                                        session_id,
                                    },
                                    other => TerminationRecoveryError::SnapshotFailed {
                                        session_id,
                                        message: other.to_string(),
                                    },
                                },
                            )?;
                        let revision = snapshot.revision();
                        let preparation = self
                            .durability
                            .prepare_recovery_write(
                                session_id,
                                snapshot,
                                source_path,
                                source_revision,
                            )
                            .map_err(|error| TerminationRecoveryError::SnapshotFailed {
                                session_id,
                                message: error.to_string(),
                            })?;
                        (preparation, Some(revision))
                    } else {
                        let preparation = self
                            .durability
                            .prepare_recovery_cleanup(session_id)
                            .map_err(|error| TerminationRecoveryError::SnapshotFailed {
                                session_id,
                                message: error.to_string(),
                            })?;
                        (preparation, None)
                    };
                    if let Some(job) = preparation.into_job() {
                        self.spawn_recovery_job(job, window, cx);
                    }
                    targets.push((session_id, expected_revision));
                }
                NativeTerminationRecoveryIntent::Discard => {
                    let preparation = self
                        .durability
                        .prepare_recovery_cleanup(session_id)
                        .map_err(|error| TerminationRecoveryError::SnapshotFailed {
                            session_id,
                            message: error.to_string(),
                        })?;
                    if let Some(job) = preparation.into_job() {
                        self.spawn_recovery_job(job, window, cx);
                    }
                    targets.push((session_id, None));
                }
            }
        }

        // A tab can disappear from the renderer while its revision-guarded
        // Recovery cleanup is still serialized behind an older write. Native
        // termination must wait for those detached lanes too; otherwise a
        // just-closed document could reappear on the next launch.
        let closing_ids = self
            .closing_recovery_sessions
            .iter()
            .copied()
            .collect::<Vec<_>>();
        for session_id in closing_ids {
            let preparation = self
                .durability
                .prepare_recovery_cleanup(session_id)
                .map_err(|error| TerminationRecoveryError::SnapshotFailed {
                    session_id,
                    message: error.to_string(),
                })?;
            if let Some(job) = preparation.into_job() {
                self.spawn_recovery_job(job, window, cx);
            }
            targets.push((session_id, None));
        }

        if targets.is_empty() {
            return Ok(Task::ready(Ok(NativeTerminationRecoveryOutcome {
                intent,
                processed: 0,
                retained: 0,
            })));
        }
        let processed = targets.len();
        Ok(cx.spawn_in(window, async move |this, cx| {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let poll = this
                    .update_in(cx, |this, _, _| {
                        this.poll_native_termination_recovery(generation, intent, &targets)
                    })
                    .map_err(|_| TerminationRecoveryError::ShellUnavailable)?;
                match poll {
                    Ok(Some(retained)) => {
                        return Ok(NativeTerminationRecoveryOutcome {
                            intent,
                            processed,
                            retained,
                        });
                    }
                    Ok(None) => {}
                    Err(error) => return Err(error),
                }
                if Instant::now() >= deadline {
                    return Err(TerminationRecoveryError::TimedOut);
                }
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
        }))
    }

    fn poll_native_termination_recovery(
        &self,
        generation: u64,
        intent: NativeTerminationRecoveryIntent,
        targets: &[(DocumentSessionId, Option<umark_document::DocumentRevision>)],
    ) -> Result<Option<usize>, TerminationRecoveryError> {
        if !self
            .durability
            .termination_generation_is_current(generation)
        {
            return Err(TerminationRecoveryError::StaleGeneration);
        }
        let mut retained = 0;
        for (session_id, expected) in targets {
            match self
                .durability
                .recovery_status(*session_id, *expected, intent)
            {
                RecoveryStatus::Pending => return Ok(None),
                RecoveryStatus::Complete {
                    retained: session_retained,
                } => retained += usize::from(session_retained),
                RecoveryStatus::Failed(message) => {
                    return Err(TerminationRecoveryError::WorkerFailed { message });
                }
            }
        }
        if intent == NativeTerminationRecoveryIntent::Discard && retained != 0 {
            return Err(TerminationRecoveryError::WorkerFailed {
                message: String::from(
                    "one or more newer Recovery records were retained during explicit discard",
                ),
            });
        }
        Ok(Some(retained))
    }

    /// Invalidates unstarted writes for native Don't Save.
    ///
    /// The complete tab/session bijection is validated before any coordinator
    /// changes. Already-running atomic saves remain active and must still reach
    /// normal completion; only immutable candidates that have not started are
    /// removed, preventing their later promotion after the user's explicit
    /// discard choice. A Save As panel or target-inspection interaction is also
    /// invalidated so its delayed completion cannot start a post-choice write,
    /// even if termination is subsequently cancelled because final state flush
    /// fails. Reservations owned by an already-running Save As intentionally
    /// remain attached to that active save lifecycle.
    ///
    /// Returns the number of pending candidates discarded. Each discarded
    /// candidate emits a document-persistence event for application-level
    /// traceability.
    ///
    /// # Errors
    ///
    /// Fails closed without discarding anything outside an active native
    /// review, when the tab/session model is not a bijection, or when a Ready
    /// identity invariant is invalid.
    pub fn prepare_native_termination_dont_save(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<usize, TerminationControlError> {
        if !self.native_termination_review_active {
            return Err(TerminationControlError::NativeTerminationReviewNotActive);
        }
        let snapshot = self.termination_snapshot(cx)?;
        if let Some(interaction) = self.save_as_interaction {
            self.finish_save_as_interaction(interaction.ticket);
            self.requeue_conflict_save_as(interaction.ticket);
            eprintln!(
                "Umark termination: invalidated Save As interaction generation {} before Don't Save",
                interaction.ticket.generation
            );
        }
        let session_ids = snapshot
            .documents
            .iter()
            .map(|document| document.id)
            .collect::<Vec<_>>();
        let discarded = self.discard_pending_termination_saves(&session_ids, cx)?;
        cx.notify();
        Ok(discarded)
    }

    fn discard_pending_termination_saves(
        &mut self,
        session_ids: &[DocumentSessionId],
        cx: &mut Context<Self>,
    ) -> Result<usize, TerminationControlError> {
        let mut discarded_sessions = Vec::new();
        for session_id in session_ids {
            let Some(DocumentLoadState::Ready { session, .. }) = self
                .sessions
                .get_mut(session_id)
                .map(|session| &mut session.load_state)
            else {
                return Err(TerminationControlError::SessionNotReady {
                    session_id: *session_id,
                });
            };
            if let PendingSaveDiscard::Discarded { ticket } =
                session.persistence_mut().discard_pending_latest()
            {
                eprintln!(
                    "Umark termination: discarded unstarted save generation {} for session {}",
                    ticket.generation().get(),
                    session_id.get()
                );
                discarded_sessions.push(*session_id);
            }
        }
        for session_id in &discarded_sessions {
            Self::emit_document_persistence_changed(*session_id, cx);
        }
        Ok(discarded_sessions.len())
    }

    /// Cancels native termination review and restores the gate-defined mode.
    pub fn cancel_native_termination_review(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.native_termination_review_active = false;
        self.restore_compound_editing_modes(cx);
        let dirty_sessions = self
            .sessions
            .iter()
            .filter_map(|(session_id, ui_session)| match &ui_session.load_state {
                DocumentLoadState::Ready { session, .. }
                    if session.is_dirty(cx)
                        && session.document().read(cx).composition().is_none() =>
                {
                    Some((*session_id, !session.persistence().is_untitled()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        for (session_id, file_backed) in dirty_sessions {
            if file_backed
                && !self.file_watch_fail_closed_sessions.contains(&session_id)
                && !self
                    .persistence_identity_fail_closed_sessions
                    .contains(&session_id)
            {
                self.schedule_debounced_autosave(session_id, window, cx);
            }
            self.schedule_debounced_recovery(session_id, window, cx);
        }
        self.finish_terminal_closing_recovery_sessions(cx);
        cx.notify();
    }

    /// Permanently closes the real-file editing gate for this shell instance.
    ///
    /// The application calls this when native bridge installation appeared to
    /// succeed but its application-level coordinator could not be attached.
    /// This is intentionally a one-way downgrade: only constructing a new
    /// shell with independently verified bridge evidence may enable editing.
    pub fn disable_safe_termination_editing(&mut self, diagnostic: String, cx: &mut Context<Self>) {
        self.safe_termination_gate_state = SafeTerminationGateState::PermanentlyFailed;
        if !self.native_termination_review_active {
            for session in self.sessions.values_mut() {
                if let DocumentLoadState::Ready { session, .. } = &mut session.load_state {
                    session.set_editing_mode(
                        RealFileEditingMode::ReadOnlySafeTerminationUnavailable,
                        cx,
                    );
                }
            }
        }
        self.record_shell_error(diagnostic, cx);
    }

    /// Starts or queues an exact save candidate for native termination review.
    ///
    /// # Errors
    ///
    /// Fails closed outside an active native review, if the session is not
    /// Ready, or if its save cannot be prepared.
    pub fn start_native_termination_save(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), TerminationControlError> {
        if !self.native_termination_review_active {
            return Err(TerminationControlError::NativeTerminationReviewNotActive);
        }
        if !self
            .sessions
            .get(&session_id)
            .is_some_and(|session| matches!(session.load_state, DocumentLoadState::Ready { .. }))
        {
            return Err(TerminationControlError::SessionNotReady { session_id });
        }
        if self.sessions.get(&session_id).is_some_and(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. } if session.persistence().is_untitled()
            )
        }) {
            return Err(TerminationControlError::SaveAsRequired { session_id });
        }
        if self.start_document_save(
            session_id,
            None,
            DocumentSaveOrigin::NativeTerminationCoordinator,
            window,
            cx,
        ) {
            Ok(())
        } else {
            Err(TerminationControlError::SaveDidNotStart { session_id })
        }
    }

    /// Presents a conflict deferred until AppKit has cancelled termination.
    ///
    /// # Errors
    ///
    /// Returns a typed error if this session has neither a deferred nor current
    /// conflict, preventing an unrelated prompt from being fabricated.
    pub fn present_deferred_conflict(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), TerminationControlError> {
        let currently_conflicted = self.sessions.get(&session_id).is_some_and(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if matches!(session.persistence().state(), DocumentPersistenceState::Conflict { .. })
            )
        });
        if !self.deferred_conflict_sessions.remove(&session_id) && !currently_conflicted {
            return Err(TerminationControlError::NoDeferredConflict { session_id });
        }
        self.show_save_conflict_prompt(session_id, window, cx);
        Ok(())
    }

    /// Presents at most one deferred conflict in stable tab order.
    ///
    /// This entry point is intended for the application coordinator after it
    /// has successfully replied `false` to AppKit and cancelled the native
    /// review. An already visible conflict dialog leaves the complete deferred
    /// queue untouched, preventing overlap. Remaining conflicts stay queued
    /// for a subsequent call rather than being lost in `HashSet` iteration
    /// order.
    ///
    /// # Errors
    ///
    /// Fails closed while native review is active, when the tab/session model
    /// is invalid, or when a queued conflict no longer belongs to any tab.
    pub fn present_next_deferred_conflict(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<DocumentSessionId>, TerminationControlError> {
        if self.native_termination_review_active {
            return Err(TerminationControlError::NativeTerminationReviewActive);
        }
        self.termination_snapshot(cx)?;
        if self.file_operation_active
            || !self.conflict_prompt_sessions.is_empty()
            || self.save_as_panel_active()
        {
            return Ok(None);
        }
        let next = self.next_deferred_conflict_in_tab_order();
        let Some(session_id) = next else {
            if let Some(session_id) = self.deferred_conflict_sessions.iter().next().copied() {
                return Err(TerminationControlError::DeferredConflictWithoutTab { session_id });
            }
            return Ok(None);
        };
        self.deferred_conflict_sessions.remove(&session_id);
        self.show_save_conflict_prompt(session_id, window, cx);
        Ok(Some(session_id))
    }

    fn next_deferred_conflict_in_tab_order(&self) -> Option<DocumentSessionId> {
        self.tabs
            .tabs()
            .iter()
            .map(|descriptor| descriptor.id)
            .find(|session_id| self.deferred_conflict_sessions.contains(session_id))
    }

    fn advance_deferred_conflict_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.present_next_deferred_conflict(window, cx) {
            Ok(Some(session_id)) => eprintln!(
                "Umark conflict: presented deferred session {} in tab order",
                session_id.get()
            ),
            Ok(None) => {}
            Err(error) => self.record_shell_error(
                format!("Deferred conflict queue could not advance: {error}"),
                cx,
            ),
        }
    }

    /// Captures the bounded, content-free state owned by the current shell.
    #[must_use]
    pub fn persistence_snapshot(&self, cx: &App) -> PersistedApplicationStateV4 {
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
            .filter_map(|tab| tab.path().map(Path::to_path_buf))
            .collect::<Vec<_>>();
        let active_tab = self
            .tabs
            .active()
            .and_then(|id| self.tabs.descriptor(id))
            .and_then(|tab| tab.path().map(Path::to_path_buf));
        let live_document_views = self
            .tabs
            .tabs()
            .iter()
            .filter_map(|tab| self.persisted_document_view_state(tab.id, cx))
            .collect::<Vec<_>>();
        let pending_recovery_views = self
            .pending_recovery_document_view_restores
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let (document_views, omitted_document_views) = bounded_document_view_snapshot(
            pending_recovery_views,
            live_document_views,
            MAX_PERSISTED_DOCUMENT_VIEWS,
        );
        if omitted_document_views != 0 {
            eprintln!(
                "Umark state snapshot omitted {omitted_document_views} presentation record(s) because the {MAX_PERSISTED_DOCUMENT_VIEWS}-record bound was reached"
            );
        }

        PersistedApplicationStateV4 {
            shell: self.state.ui_preferences(),
            autosave: self.autosave_preferences,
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
            document_views,
            ..PersistedApplicationStateV4::default()
        }
    }

    fn persisted_document_view_state(
        &self,
        session_id: DocumentSessionId,
        cx: &App,
    ) -> Option<PersistedDocumentViewState> {
        if let Some(pending) = self.pending_document_view_restores.get(&session_id) {
            return Some(pending.clone());
        }
        let session = self.sessions.get(&session_id)?;
        let ready = match &session.load_state {
            DocumentLoadState::Ready { session, .. } => session,
            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => return None,
        };
        let identity = session
            .descriptor
            .path()
            .map(|path| PersistedDocumentViewIdentity::file(path.to_path_buf()))
            .unwrap_or_else(|| PersistedDocumentViewIdentity::recovery(ready.recovery_id()));
        let editor = ready.source_editor().read(cx);
        let source_selection = editor.selection();
        let rich = ready.rich_editor().read(cx);
        let rich_selection = rich.selection();
        let rich_scroll = rich.capture_scroll_position();
        let split_ratio = match PersistedSplitRatio::try_new(session.split_ratio().get()) {
            Ok(ratio) => ratio,
            Err(error) => {
                eprintln!(
                    "Umark state snapshot omitted session {} because its split ratio violated the runtime invariant: {error}",
                    session_id.get()
                );
                return None;
            }
        };
        let source_scroll = match PersistedSourceScrollPosition::try_new(
            editor.horizontal_scroll_offset(),
            editor.vertical_scroll_offset(),
        ) {
            Ok(position) => position,
            Err(error) => {
                eprintln!(
                    "Umark state snapshot omitted session {} because its Source scroll position was invalid: {error}",
                    session_id.get()
                );
                return None;
            }
        };
        let preview_position = ready.preview().read(cx).capture_scroll_position();
        let preview_item_index = match u64::try_from(preview_position.top_level_index) {
            Ok(index) => index,
            Err(error) => {
                eprintln!(
                    "Umark state snapshot omitted session {} because its Preview item index could not be represented: {error}",
                    session_id.get()
                );
                return None;
            }
        };
        let preview_scroll = match PersistedPreviewScrollPosition::try_new(
            preview_item_index,
            preview_position.offset_within_block,
        ) {
            Ok(position) => position,
            Err(error) => {
                eprintln!(
                    "Umark state snapshot omitted session {} because its Preview scroll position was invalid: {error}",
                    session_id.get()
                );
                return None;
            }
        };
        let source_selection = persisted_selection(source_selection, session_id)?;
        let rich_selection = persisted_selection(rich_selection, session_id)?;
        let rich_scroll_anchor = PersistedRichScrollAnchor::try_new(
            persisted_text_anchor(rich_scroll.source_anchor(), session_id)?,
            rich_scroll.offset_within_block(),
        )
        .map_err(|error| {
            eprintln!(
                "Umark state snapshot omitted session {} because its Rich scroll position was invalid: {error}",
                session_id.get()
            );
            error
        })
        .ok()?;
        let outline_heading_utf8_offset = self
            .pending_outline_heading_restores
            .get(&session_id)
            .and_then(|offset| persisted_utf8_offset(offset.get(), session_id))
            .or_else(|| {
                session.current_heading().and_then(|heading| {
                    persisted_utf8_offset(heading.source_span.start().get(), session_id)
                })
            });

        Some(PersistedDocumentViewState {
            identity,
            mode: persisted_document_view_mode(session.view_mode()),
            split_focus: persisted_split_focus(session.source_focused()),
            split_ratio,
            source_scroll,
            preview_scroll,
            source_selection,
            rich_selection,
            rich_scroll_anchor: Some(rich_scroll_anchor),
            outline_heading_utf8_offset,
        })
    }

    /// Captures the safest content-free state available for durable storage.
    ///
    /// While startup path validation is still running, this preserves the
    /// saved workspace state while reapplying every user-owned scope that has
    /// changed since launch. It therefore remains a complete shutdown
    /// fallback without pretending that unvalidated paths are already open.
    #[must_use]
    pub fn persistence_snapshot_for_storage(&self, cx: &App) -> PersistedApplicationStateV4 {
        let current = self.persistence_snapshot(cx);
        match &self.pending_restore_state {
            Some(pending) => {
                merge_restore_with_user_state(
                    pending.clone(),
                    current,
                    RestoreUserTouches {
                        shell_preferences: self.shell_preferences_touched,
                        autosave_preferences: self.autosave_preferences_touched,
                        workspace_root: self.workspace_root_touched,
                        workspace_expansion: self.workspace_expansion_touched,
                        tabs: self.tab_state_touched,
                        document_views: &self.document_view_state_touched,
                    },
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
        state: PersistedApplicationStateV4,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current_state = self.persistence_snapshot(cx);
        let (state, restore_tabs_truncated) = merge_restore_with_user_state(
            state,
            current_state,
            RestoreUserTouches {
                shell_preferences: self.shell_preferences_touched,
                autosave_preferences: self.autosave_preferences_touched,
                workspace_root: self.workspace_root_touched,
                workspace_expansion: self.workspace_expansion_touched,
                tabs: self.tab_state_touched,
                document_views: &self.document_view_state_touched,
            },
        );
        self.pending_recovery_document_view_restores.clear();
        let mut invalid_recovery_identity = None;
        for view in &state.document_views {
            match view.identity.parsed_recovery_id() {
                Ok(Some(recovery_id)) => {
                    self.pending_recovery_document_view_restores
                        .insert(recovery_id, view.clone());
                }
                Ok(None) => {}
                Err(error) => invalid_recovery_identity = Some(error.to_string()),
            }
        }
        self.pending_restore_state = Some(state.clone());
        cx.emit(UmarkShellEvent::RestorePrepared);
        if restore_tabs_truncated {
            self.record_shell_error(
                format!("Startup tab merge was limited to {MAX_APPLICATION_RESTORE_TABS} paths."),
                cx,
            );
        }
        if let Some(error) = invalid_recovery_identity {
            self.record_shell_error(
                format!("A saved document presentation identity was rejected: {error}"),
                cx,
            );
        }
        if !self.autosave_preferences_touched {
            match self.apply_autosave_preferences(state.autosave, window, cx) {
                Ok(()) => {}
                Err(error) => {
                    if let Some(pending) = self.pending_restore_state.as_mut() {
                        pending.autosave = self.autosave_preferences;
                    }
                    self.record_shell_error(
                        format!(
                            "Restored autosave preferences could not reach every open document session: {error}"
                        ),
                        cx,
                    );
                }
            }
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
            .spawn(async move { prepare_restore_state_blocking(state) });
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

    fn mark_autosave_preferences_changed(&mut self, cx: &mut Context<Self>) {
        if !self.applying_restore {
            self.autosave_preferences_touched = true;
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

    fn mark_document_view_state_changed(
        &mut self,
        session_id: DocumentSessionId,
        cx: &mut Context<Self>,
    ) {
        if !self.applying_restore {
            self.pending_outline_heading_restores.remove(&session_id);
            if let Some(identity) = self.document_view_identity(session_id) {
                self.document_view_state_touched.insert(identity);
            }
        }
        self.emit_persistence_changed(cx);
    }

    fn document_view_identity(
        &self,
        session_id: DocumentSessionId,
    ) -> Option<PersistedDocumentViewIdentity> {
        let session = self.sessions.get(&session_id)?;
        if let Some(path) = session.descriptor.path() {
            return Some(PersistedDocumentViewIdentity::file(path.to_path_buf()));
        }
        match &session.load_state {
            DocumentLoadState::Ready { session, .. } => Some(
                PersistedDocumentViewIdentity::recovery(session.recovery_id()),
            ),
            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
        }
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
        self.last_shell_notice = None;
        self.last_shell_error = Some(message);
        cx.notify();
    }

    fn record_shell_notice(&mut self, message: String, cx: &mut Context<Self>) {
        eprintln!("Umark shell notice: {message}");
        self.last_shell_notice = Some(message);
        cx.notify();
    }

    fn emit_document_persistence_changed(session_id: DocumentSessionId, cx: &mut Context<Self>) {
        cx.emit(UmarkShellEvent::DocumentPersistenceChanged { session_id });
    }

    fn session_is_dirty(&self, id: DocumentSessionId, cx: &Context<Self>) -> bool {
        self.sessions.get(&id).is_some_and(|session| {
            if let DocumentLoadState::Ready { session, .. } = &session.load_state {
                session.document().read(cx).is_dirty()
            } else {
                false
            }
        })
    }

    fn synchronize_window_document_state(&self, window: &mut Window, cx: &Context<Self>) {
        let active = self.tabs.active();
        let edited = active.is_some_and(|id| self.session_is_dirty(id, cx));
        window.set_window_edited(edited);
        let title = active
            .and_then(|id| self.tabs.descriptor(id))
            .map(|descriptor| format!("{} — Umark", descriptor.title.to_string_lossy()))
            .unwrap_or_else(|| String::from("Umark"));
        window.set_window_title(&title);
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
                .update(cx, |demo, cx| demo.focus_active_surface(window, cx));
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

    fn new_document_action(
        &mut self,
        _: &NewDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.safe_termination_availability() != SafeTerminationAvailability::Available
            || !self.durability.is_configured()
        {
            self.record_shell_error(
                String::from(
                    "New documents require active safe termination and crash Recovery storage.",
                ),
                cx,
            );
            return;
        }
        let recovery_id = match self.allocate_session_recovery_id() {
            Ok(id) => id,
            Err(message) => {
                self.record_shell_error(message, cx);
                return;
            }
        };
        let _ =
            self.install_pathless_document(recovery_id, DocumentBuffer::new(), None, window, cx);
    }

    fn allocate_session_recovery_id(&mut self) -> Result<RecoveryId, String> {
        let next = self
            .next_recovery_identity
            .checked_add(1)
            .ok_or_else(|| String::from("UI Recovery identity generation is exhausted."))?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| format!("System clock cannot allocate an Untitled identity: {error}"))?
            .as_nanos();
        self.next_recovery_identity = next;
        let key = format!("umark-ui-session-v1:{}:{nanos}:{next}", std::process::id());
        Ok(RecoveryId::from_stable_key(key.as_bytes()))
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
                            this.autosave_preferences,
                            ShellPalette::from_theme(&this.state.resolved_theme),
                        )
                    });

                    match settings {
                        Ok((preference, autosave, palette)) => {
                            let theme_shell = content_shell.clone();
                            let on_select: ThemeSelectionHandler =
                                Rc::new(move |preference, window, cx| {
                                    if let Some(shell) = theme_shell.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.set_theme_preference(preference, window, cx);
                                        });
                                    }
                                });
                            let autosave_shell = content_shell.clone();
                            let on_autosave_select: AutosaveSelectionHandler =
                                Rc::new(move |enabled, window, cx| {
                                    if let Some(shell) = autosave_shell.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.set_autosave_enabled(enabled, window, cx);
                                        });
                                    }
                                });
                            content.child(render_settings_content(
                                preference,
                                autosave,
                                &palette,
                                on_select,
                                on_autosave_select,
                            ))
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
        if self.pending_rich_link_edit.is_some() {
            self.cancel_rich_link_edit(window, cx);
            return;
        }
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

    fn set_autosave_enabled(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.autosave_preferences.enabled == enabled {
            return;
        }
        let preferences =
            match AutosavePreferences::try_new(enabled, self.autosave_preferences.delay_ms) {
                Ok(preferences) => preferences,
                Err(error) => {
                    self.record_shell_error(
                        format!("Autosave preferences could not be applied: {error}"),
                        cx,
                    );
                    return;
                }
            };
        if let Err(error) = self.apply_autosave_preferences(preferences, window, cx) {
            self.record_shell_error(
                format!("Autosave session preferences could not be updated: {error}"),
                cx,
            );
            return;
        }
        self.mark_autosave_preferences_changed(cx);
        cx.notify();
    }

    fn apply_autosave_preferences(
        &mut self,
        preferences: AutosavePreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.durability.update_autosave_preferences(preferences)?;
        self.autosave_tasks.clear();
        self.autosave_preferences = preferences;
        if !preferences.enabled || self.native_termination_review_active {
            return Ok(());
        }
        let dirty_file_sessions = self
            .sessions
            .iter()
            .filter_map(|(session_id, ui_session)| match &ui_session.load_state {
                DocumentLoadState::Ready { session, .. }
                    if !session.persistence().is_untitled()
                        && session.is_dirty(cx)
                        && session.document().read(cx).composition().is_none() =>
                {
                    Some(*session_id)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        for session_id in dirty_file_sessions {
            self.schedule_debounced_autosave(session_id, window, cx);
        }
        Ok(())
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

    fn window_activation_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() || self.native_termination_review_active {
            return;
        }
        if let Some(session_id) = self.tabs.active() {
            self.schedule_immediate_autosave(session_id, AutosaveTrigger::WindowBlur, window, cx);
            self.recovery_debounce_tasks.remove(&session_id);
            self.prepare_current_recovery_write(session_id, window, cx);
        }
    }

    fn apply_resolved_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let theme = self.state.resolved_theme.clone();
        sync_component_theme(&theme, cx);
        self.source_editor_demo
            .update(cx, |demo, cx| demo.set_theme(theme.clone(), cx));
        #[cfg(debug_assertions)]
        self.rich_editor_demo
            .update(cx, |demo, cx| demo.set_theme(theme.clone(), cx));
        for session in self.sessions.values_mut() {
            if let DocumentLoadState::Ready { session, .. } = &mut session.load_state {
                session.set_theme(theme.clone(), cx);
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

    fn resize_split_drag(
        &mut self,
        event: &DragMoveEvent<SplitResizeDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session_id = event.drag(cx).session_id;
        if self.tabs.active() != Some(session_id) {
            return;
        }
        let width = event.bounds.size.width.as_f32();
        if !width.is_finite() || width <= SPLIT_DIVIDER_WIDTH {
            return;
        }
        let requested = (event.event.position.x - event.bounds.left()).as_f32() / width.max(1.0);
        let changed = self
            .sessions
            .get_mut(&session_id)
            .filter(|session| session.view_mode() == DocumentViewMode::Split)
            .is_some_and(|session| session.set_split_ratio(requested));
        if changed {
            self.mark_document_view_state_changed(session_id, cx);
            cx.notify();
        }
    }

    fn open_file_action(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_markdown_files(window, cx);
    }

    fn open_file_click(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_for_markdown_files(window, cx);
    }

    fn prompt_for_markdown_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_operation_active {
            self.record_shell_notice(
                String::from("Wait for the active Workspace file operation before opening files."),
                cx,
            );
            return;
        }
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
        if self.file_operation_active {
            self.record_shell_notice(
                String::from(
                    "Wait for the active Workspace file operation before changing Workspace root.",
                ),
                cx,
            );
            return;
        }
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
        if self.file_operation_active {
            self.record_shell_notice(
                String::from(
                    "Workspace root change was blocked during a Workspace file operation.",
                ),
                cx,
            );
            return;
        }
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
        if self.file_operation_active {
            self.record_shell_notice(
                String::from(
                    "Workspace root change was blocked during a Workspace file operation.",
                ),
                cx,
            );
            return;
        }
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
                if this.file_operation_active {
                    this.workspace_root_request_loading = false;
                    this.record_shell_notice(
                        String::from(
                            "A completed Workspace root request was rejected because a file operation is active.",
                        ),
                        cx,
                    );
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
        self.reconfigure_file_watching(window, cx);
        self.start_workspace_scan(root, false, window, cx);
    }

    fn reconfigure_file_watching(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_watch_shutdown_committed {
            eprintln!("Umark file-watch ignored reconfiguration after terminal shutdown handoff");
            return;
        }
        let excluded_sessions = self
            .sessions
            .iter()
            .filter_map(|(id, session)| match &session.load_state {
                DocumentLoadState::Ready { session, .. }
                    if self.file_watch_fail_closed_sessions.contains(id)
                        || self.persistence_identity_fail_closed_sessions.contains(id)
                        || matches!(
                            session.persistence().external_file_state(),
                            ExternalFileState::DeletedOnDisk | ExternalFileState::Inaccessible
                        ) =>
                {
                    Some(*id)
                }
                DocumentLoadState::Loading(_)
                | DocumentLoadState::Failed { .. }
                | DocumentLoadState::Ready { .. } => None,
            })
            .collect::<HashSet<_>>();
        let targets =
            collect_file_watch_targets(self.workspace_ui.root(), &self.tabs, &excluded_sessions);
        self.file_watch_desired_targets = targets;
        if self.file_watch_desired_targets.is_empty() && self.file_watch_service.is_none() {
            return;
        }
        // A newly opened or retargeted file is not editable until the native
        // service has confirmed a configuration which covers that exact path.
        self.refresh_file_watch_editing_gate(cx);
        if let Err(message) = self.ensure_file_watch_runtime(window, cx) {
            self.handle_file_watch_configuration_failure(message, cx);
            self.schedule_file_watch_runtime_retry(window, cx);
            return;
        }
        match file_watch_target_plan_decision(
            &self.file_watch_active_targets,
            self.file_watch_submitted_configuration.as_ref(),
            &self.file_watch_desired_targets,
        ) {
            FileWatchTargetPlanDecision::Satisfied => {
                self.file_watch_retry_at = None;
                self.file_watch_failure = None;
                self.refresh_file_watch_editing_gate(cx);
            }
            FileWatchTargetPlanDecision::AwaitSubmitted => {}
            FileWatchTargetPlanDecision::SubmitDesired => {
                self.submit_desired_file_watch_configuration(cx);
            }
        }
    }

    fn submit_desired_file_watch_configuration(&mut self, cx: &mut Context<Self>) {
        if self.file_watch_shutdown_committed {
            eprintln!("Umark file-watch ignored target submission after terminal shutdown handoff");
            return;
        }
        if file_watch_target_plan_decision(
            &self.file_watch_active_targets,
            self.file_watch_submitted_configuration.as_ref(),
            &self.file_watch_desired_targets,
        ) != FileWatchTargetPlanDecision::SubmitDesired
        {
            return;
        }
        let configuration =
            match self.file_watch_coordinator.as_mut().map(|coordinator| {
                coordinator.prepare_targets(self.file_watch_desired_targets.clone())
            }) {
                Some(Ok(configuration)) => configuration,
                Some(Err(error)) => {
                    self.handle_file_watch_configuration_failure(
                        format!("File watching could not prepare its target set: {error}"),
                        cx,
                    );
                    return;
                }
                None => {
                    self.handle_file_watch_configuration_failure(
                        String::from("File watching has no generation coordinator."),
                        cx,
                    );
                    return;
                }
            };
        let submit = self
            .file_watch_service
            .as_ref()
            .map(|service| service.submit_configuration(configuration.clone()));
        match submit {
            Some(Ok(())) => {
                self.file_watch_submitted_configuration = Some(configuration);
                self.file_watch_retry_at = None;
            }
            Some(Err(error)) => self.handle_file_watch_configuration_failure(
                format!("File watching could not queue native targets: {error}"),
                cx,
            ),
            None => self.handle_file_watch_configuration_failure(
                String::from("File watching stopped before target configuration."),
                cx,
            ),
        }
    }

    fn handle_file_watch_configuration_failure(&mut self, message: String, cx: &mut Context<Self>) {
        self.file_watch_failure = Some(message.clone());
        self.file_watch_retry_at = Some(Instant::now() + FILE_WATCH_RETRY_INTERVAL);
        self.fail_close_unwatched_sessions(message.clone(), cx);
        self.record_shell_error(
            format!(
                "{message} Editing is disabled for files outside the last verified watcher configuration; retry is scheduled."
            ),
            cx,
        );
    }

    fn ensure_file_watch_runtime(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.file_watch_shutdown_committed {
            return Err(String::from(
                "Native file watching cannot restart after terminal shutdown handoff.",
            ));
        }
        if !self.file_watch_retirements.is_empty() {
            return Err(String::from(
                "Native file watching cannot restart until the previous service reports stop/join completion.",
            ));
        }
        if self.file_watch_service.is_some() && self.file_watch_coordinator.is_some() {
            return Ok(());
        }
        let coordinator = FileWatchCoordinator::new()
            .map_err(|error| format!("File watching coordinator could not start: {error}"))?;
        let service = FileWatchService::start()
            .map_err(|error| format!("Native file watching could not start: {error}"))?;
        self.file_watch_coordinator = Some(coordinator);
        self.file_watch_service = Some(service);
        self.file_watch_restart_scheduled = false;
        self.start_file_watch_poll_loop(window, cx);
        Ok(())
    }

    fn schedule_file_watch_runtime_retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_watch_shutdown_committed
            || self.file_watch_restart_scheduled
            || self.file_watch_desired_targets.is_empty()
        {
            return;
        }
        let Some(generation) = self.file_watch_restart_generation.checked_add(1) else {
            self.record_shell_error(
                String::from(
                    "File-watch restart generation is exhausted; real files remain read-only.",
                ),
                cx,
            );
            return;
        };
        self.file_watch_restart_generation = generation;
        self.file_watch_restart_scheduled = true;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(FILE_WATCH_RETRY_INTERVAL)
                .await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if this.file_watch_restart_generation != generation {
                    return;
                }
                this.file_watch_restart_scheduled = false;
                if !this.file_watch_shutdown_committed
                    && !this.file_watch_desired_targets.is_empty()
                    && this.file_watch_service.is_none()
                    && this.file_watch_retirements.is_empty()
                {
                    this.reconfigure_file_watching(window, cx);
                }
            }) {
                eprintln!("Umark file-watch restart could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn retire_failed_file_watch_runtime(
        &mut self,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_watch_shutdown_committed {
            eprintln!(
                "Umark file-watch ignored runtime retirement after terminal shutdown handoff"
            );
            return;
        }
        self.file_watch_polling = false;
        self.file_watch_submitted_configuration = None;
        self.file_watch_active_targets.clear();
        self.file_watch_retry_at = None;
        if let Some(mut coordinator) = self.file_watch_coordinator.take() {
            coordinator.close();
        }
        self.handle_file_watch_configuration_failure(message, cx);
        let Some(service) = self.file_watch_service.take() else {
            self.schedule_file_watch_runtime_retry(window, cx);
            return;
        };
        // `begin_stop` only sends the native shutdown command. The renderer
        // retains the unique join handle, making every retirement observable
        // and transferable into the application termination barrier.
        self.file_watch_retirements.push(service.begin_stop());
        self.start_file_watch_retirement_poll_loop(window, cx);
    }

    fn start_file_watch_retirement_poll_loop(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_watch_shutdown_committed
            || self.file_watch_retirement_polling
            || self.file_watch_retirements.is_empty()
        {
            return;
        }
        self.file_watch_retirement_polling = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(FILE_WATCH_POLL_INTERVAL)
                    .await;
                let keep_polling = match this.update_in(cx, |this, window, cx| {
                    if this.file_watch_shutdown_committed {
                        this.file_watch_retirement_polling = false;
                        return false;
                    }
                    this.poll_file_watch_retirements(window, cx)
                }) {
                    Ok(keep_polling) => keep_polling,
                    Err(error) => {
                        eprintln!(
                            "Umark file-watch retirement poll could not reach its window: {error}"
                        );
                        false
                    }
                };
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_file_watch_retirements(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut index = 0;
        while index < self.file_watch_retirements.len() {
            if !self.file_watch_retirements[index].is_finished() {
                index += 1;
                continue;
            }
            let completion = self.file_watch_retirements.swap_remove(index).join();
            match completion {
                Ok(()) => {
                    eprintln!("Umark retired native file watcher completed stop/join");
                }
                Err(error) => {
                    self.record_shell_error(
                        format!(
                            "Native file-watcher retirement failed: {error} Real files remain read-only until a verified watcher can restart."
                        ),
                        cx,
                    );
                }
            }
        }
        if self.file_watch_retirements.is_empty() {
            self.file_watch_retirement_polling = false;
            self.schedule_file_watch_runtime_retry(window, cx);
            false
        } else {
            true
        }
    }

    fn start_file_watch_poll_loop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_watch_shutdown_committed || self.file_watch_polling {
            return;
        }
        self.file_watch_polling = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(FILE_WATCH_POLL_INTERVAL)
                    .await;
                let keep_polling = match this.update_in(cx, |this, window, cx| {
                    if this.file_watch_shutdown_committed
                        || !this.file_watch_polling
                        || this.file_watch_service.is_none()
                    {
                        this.file_watch_polling = false;
                        return false;
                    }
                    this.poll_file_watch(window, cx);
                    this.file_watch_polling && this.file_watch_service.is_some()
                }) {
                    Ok(keep_polling) => keep_polling,
                    Err(error) => {
                        eprintln!("Umark file-watch poll could not reach its window: {error}");
                        false
                    }
                };
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_file_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (statuses, events) = match self.file_watch_service.as_ref() {
            Some(service) => {
                let statuses = service.poll_statuses();
                // Statuses are deliberately observed before callback events:
                // native registration can enqueue a callback immediately
                // before reporting the installed generation.
                let events = service.poll_events();
                (statuses, events)
            }
            None => return,
        };
        match statuses {
            Ok(statuses) => {
                for status in statuses {
                    self.accept_file_watch_status(status, window, cx);
                }
            }
            Err(error) => {
                self.retire_failed_file_watch_runtime(
                    format!("File-watch status polling failed: {error}"),
                    window,
                    cx,
                );
                return;
            }
        }
        let events = match events {
            Ok(events) => events,
            Err(error) => {
                self.retire_failed_file_watch_runtime(
                    format!("File-watch event polling failed: {error}"),
                    window,
                    cx,
                );
                return;
            }
        };
        let now = Instant::now();
        if let Some(coordinator) = self.file_watch_coordinator.as_mut() {
            for event in events {
                let acceptance = coordinator.accept(event, now);
                if matches!(
                    acceptance,
                    umark_workspace::FileWatchAcceptance::ForeignCoordinator
                        | umark_workspace::FileWatchAcceptance::Closed
                ) {
                    eprintln!("Umark file-watch rejected callback: {acceptance:?}");
                }
            }
        }
        let ready = self
            .file_watch_coordinator
            .as_mut()
            .map_or_else(Vec::new, |coordinator| coordinator.drain_ready(now));
        for event in ready {
            self.handle_normalized_file_event(event, window, cx);
        }
        if self
            .file_watch_retry_at
            .is_some_and(|retry_at| retry_at <= now)
        {
            self.file_watch_retry_at = None;
            self.submit_desired_file_watch_configuration(cx);
        }
    }

    fn accept_file_watch_status(
        &mut self,
        status: FileWatchServiceStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match status {
            FileWatchServiceStatus::Reconfigured { token } => {
                let Some(configuration) = self.file_watch_submitted_configuration.take() else {
                    eprintln!("Umark file-watch ignored an unknown/stale configuration status");
                    return;
                };
                if configuration.token() != token {
                    self.file_watch_submitted_configuration = Some(configuration);
                    eprintln!("Umark file-watch ignored a status for a non-active submission");
                    return;
                }
                let activation = self
                    .file_watch_coordinator
                    .as_mut()
                    .map_or(FileWatchActivation::Closed, |coordinator| {
                        coordinator.activate_configuration(&configuration)
                    });
                match activation {
                    FileWatchActivation::Activated => {
                        self.file_watch_active_targets = configuration.targets().to_vec();
                        self.file_watch_retry_at = None;
                        self.file_watch_failure = None;
                        self.refresh_file_watch_editing_gate(cx);
                        self.resume_autosave_after_file_watch_activation(window, cx);
                        let generation = configuration.generation().get();
                        for session_id in ready_file_session_ids(&self.sessions) {
                            if self
                                .persistence_identity_fail_closed_sessions
                                .contains(&session_id)
                            {
                                self.file_watch_deferred_sessions.remove(&session_id);
                                self.file_watch_probes.remove(&session_id);
                                continue;
                            }
                            self.file_watch_deferred_sessions.remove(&session_id);
                            self.schedule_file_watch_probe(session_id, generation, window, cx);
                        }
                        self.submit_desired_file_watch_configuration(cx);
                    }
                    FileWatchActivation::StaleConfiguration
                    | FileWatchActivation::ForeignCoordinator
                    | FileWatchActivation::Closed => self.retire_failed_file_watch_runtime(
                        format!("File-watch configuration activation failed: {activation:?}"),
                        window,
                        cx,
                    ),
                }
            }
            FileWatchServiceStatus::ReconfigurationFailed { token, message } => {
                let matches_submission = self
                    .file_watch_submitted_configuration
                    .as_ref()
                    .is_some_and(|configuration| configuration.token() == token);
                if !matches_submission {
                    eprintln!("Umark file-watch ignored a stale reconfiguration failure");
                    return;
                }
                self.file_watch_submitted_configuration = None;
                self.handle_file_watch_configuration_failure(
                    format!("Native file-watch reconfiguration failed: {message}"),
                    cx,
                );
            }
        }
    }

    fn fail_close_unwatched_sessions(&mut self, message: String, cx: &mut Context<Self>) {
        let uncovered = self
            .sessions
            .iter()
            .filter_map(|(session_id, ui_session)| match &ui_session.load_state {
                DocumentLoadState::Ready { session, .. } => {
                    let path = session.persistence().target()?;
                    (!file_watch_targets_cover_path(&self.file_watch_active_targets, path))
                        .then_some(*session_id)
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            })
            .collect::<Vec<_>>();
        for session_id in uncovered {
            self.file_watch_fail_closed_sessions.insert(session_id);
            self.autosave_tasks.remove(&session_id);
            if !self.native_termination_review_active
                && let Some(DocumentLoadState::Ready { session, .. }) = self
                    .sessions
                    .get_mut(&session_id)
                    .map(|session| &mut session.load_state)
            {
                session.set_editing_mode(RealFileEditingMode::ReadOnlyFileWatchingUnavailable, cx);
            }
            eprintln!(
                "Umark file-watch fail-closed session {}: {message}",
                session_id.get()
            );
        }
    }

    fn refresh_file_watch_editing_gate(&mut self, cx: &mut Context<Self>) {
        let session_ids = self
            .sessions
            .iter()
            .filter_map(|(session_id, ui_session)| match &ui_session.load_state {
                DocumentLoadState::Ready { session, .. }
                    if session.persistence().target().is_some() =>
                {
                    Some(*session_id)
                }
                DocumentLoadState::Ready { .. }
                | DocumentLoadState::Loading(_)
                | DocumentLoadState::Failed { .. } => None,
            })
            .collect::<Vec<_>>();
        for session_id in session_ids {
            if self
                .persistence_identity_fail_closed_sessions
                .contains(&session_id)
            {
                self.file_watch_fail_closed_sessions.insert(session_id);
                self.autosave_tasks.remove(&session_id);
                continue;
            }
            let covered = self.sessions.get(&session_id).is_some_and(|ui_session| {
                matches!(
                    &ui_session.load_state,
                    DocumentLoadState::Ready { session, .. }
                        if session.persistence().target().is_some_and(|path| {
                            file_watch_targets_cover_path(&self.file_watch_active_targets, path)
                        })
                )
            });
            if covered {
                self.file_watch_fail_closed_sessions.remove(&session_id);
            } else {
                self.file_watch_fail_closed_sessions.insert(session_id);
                self.autosave_tasks.remove(&session_id);
            }
        }
        self.restore_compound_editing_modes(cx);
    }

    fn normal_editing_mode_for_session(
        &self,
        session_id: DocumentSessionId,
    ) -> RealFileEditingMode {
        let target_is_uncovered = self.sessions.get(&session_id).is_some_and(|ui_session| {
            matches!(
                &ui_session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if session.persistence().target().is_some_and(|path| {
                        !file_watch_targets_cover_path(&self.file_watch_active_targets, path)
                    })
            )
        });
        if self.file_watch_fail_closed_sessions.contains(&session_id)
            || self
                .persistence_identity_fail_closed_sessions
                .contains(&session_id)
            || target_is_uncovered
        {
            RealFileEditingMode::ReadOnlyFileWatchingUnavailable
        } else {
            self.safe_termination_availability().normal_editing_mode()
        }
    }

    fn normal_editing_mode_for_path(&self, path: Option<&Path>) -> RealFileEditingMode {
        if path.is_some_and(|path| {
            !file_watch_targets_cover_path(&self.file_watch_active_targets, path)
        }) {
            RealFileEditingMode::ReadOnlyFileWatchingUnavailable
        } else {
            self.safe_termination_availability().normal_editing_mode()
        }
    }

    fn restore_compound_editing_modes(&mut self, cx: &mut Context<Self>) {
        if self.native_termination_review_active {
            return;
        }
        let session_ids = self.sessions.keys().copied().collect::<Vec<_>>();
        for session_id in session_ids {
            let mode = self.normal_editing_mode_for_session(session_id);
            if let Some(DocumentLoadState::Ready { session, .. }) = self
                .sessions
                .get_mut(&session_id)
                .map(|session| &mut session.load_state)
            {
                session.set_editing_mode(mode, cx);
            }
        }
    }

    fn resume_autosave_after_file_watch_activation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.native_termination_review_active {
            return;
        }
        let session_ids = self
            .sessions
            .iter()
            .filter_map(|(session_id, ui_session)| match &ui_session.load_state {
                DocumentLoadState::Ready { session, .. }
                    if session.persistence().target().is_some()
                        && session.persistence().external_file_state()
                            == ExternalFileState::InSync
                        && session.is_dirty(cx)
                        && session.document().read(cx).composition().is_none()
                        && !self.file_watch_fail_closed_sessions.contains(session_id)
                        && !self
                            .persistence_identity_fail_closed_sessions
                            .contains(session_id) =>
                {
                    Some(*session_id)
                }
                DocumentLoadState::Ready { .. }
                | DocumentLoadState::Loading(_)
                | DocumentLoadState::Failed { .. } => None,
            })
            .collect::<Vec<_>>();
        for session_id in session_ids {
            self.schedule_debounced_autosave(session_id, window, cx);
        }
    }

    fn handle_normalized_file_event(
        &mut self,
        event: NormalizedFileEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let generation = event.generation().get();
        if let NormalizedFileEventKind::BackendError { message } = event.kind() {
            self.file_watch_active_targets.clear();
            self.handle_file_watch_configuration_failure(
                format!("Native file-watch backend error: {message}"),
                cx,
            );
        }
        let paths = normalized_file_event_paths(&event);
        if normalized_event_requires_tree_refresh(&event)
            && event_affects_workspace_root(&event, self.workspace_ui.root())
            && self.workspace_ui.root().is_some()
        {
            self.refresh_workspace(window, cx);
        }

        let session_ids = if matches!(
            event.kind(),
            NormalizedFileEventKind::RescanRequired | NormalizedFileEventKind::BackendError { .. }
        ) {
            ready_file_session_ids(&self.sessions)
        } else {
            self.tabs
                .tabs()
                .iter()
                .filter(|descriptor| {
                    descriptor
                        .canonical_path()
                        .is_some_and(|path| paths.contains(&path))
                })
                .map(|descriptor| descriptor.id)
                .collect()
        };
        for session_id in session_ids {
            self.schedule_file_watch_probe(session_id, generation, window, cx);
        }
    }

    fn schedule_file_watch_probe(
        &mut self,
        session_id: DocumentSessionId,
        watch_generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .persistence_identity_fail_closed_sessions
            .contains(&session_id)
        {
            self.file_watch_probes.remove(&session_id);
            self.file_watch_deferred_sessions.remove(&session_id);
            return;
        }
        let Some((path, expected_revision)) =
            self.sessions
                .get(&session_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        session.persistence().target()?.to_path_buf(),
                        session.persistence().file_revision()?,
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
        else {
            return;
        };
        let intent = FileWatchProbeIntent {
            watch_generation,
            path,
            expected_revision,
        };
        if let Some(lane) = self.file_watch_probes.get_mut(&session_id) {
            lane.pending_latest = Some(intent);
            return;
        }
        self.spawn_file_watch_probe(session_id, intent, window, cx);
    }

    fn spawn_file_watch_probe(
        &mut self,
        session_id: DocumentSessionId,
        intent: FileWatchProbeIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request_generation) = self.file_watch_probe_generation.checked_add(1) else {
            self.record_shell_error(
                String::from("File-watch probe generation is exhausted."),
                cx,
            );
            return;
        };
        self.file_watch_probe_generation = request_generation;
        self.file_watch_probes.insert(
            session_id,
            FileWatchProbeLane {
                active_request: request_generation,
                pending_latest: None,
            },
        );
        let background_intent = intent.clone();
        let task = cx.background_executor().spawn(async move {
            let probe = probe_external_file_blocking(
                &background_intent.path,
                background_intent.expected_revision,
            );
            FileWatchProbeCompletion {
                session_id,
                request_generation,
                intent: background_intent,
                probe,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let completion = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_file_watch_probe(completion, window, cx);
            }) {
                eprintln!("Umark file-watch probe could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn accept_file_watch_probe(
        &mut self,
        completion: FileWatchProbeCompletion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(lane) = self.file_watch_probes.remove(&completion.session_id) else {
            eprintln!(
                "Umark file-watch rejected closed/stale probe: session={} request={}",
                completion.session_id.get(),
                completion.request_generation
            );
            return;
        };
        if lane.active_request != completion.request_generation {
            eprintln!(
                "Umark file-watch rejected superseded probe: session={} request={}",
                completion.session_id.get(),
                completion.request_generation
            );
            if let Some(pending) = lane.pending_latest {
                self.spawn_file_watch_probe(completion.session_id, pending, window, cx);
            }
            return;
        }
        if self
            .persistence_identity_fail_closed_sessions
            .contains(&completion.session_id)
        {
            eprintln!(
                "Umark file-watch rejected probe for identity-fail-closed session {}",
                completion.session_id.get()
            );
            return;
        }

        let current_generation = self
            .file_watch_coordinator
            .as_ref()
            .map_or(0, FileWatchCoordinator::generation);
        let current_identity = self
            .sessions
            .get(&completion.session_id)
            .and_then(|session| match &session.load_state {
                DocumentLoadState::Ready { session, .. } => Some((
                    session.persistence().target()?.to_path_buf(),
                    session.persistence().file_revision()?,
                )),
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            });
        let identity_is_current = current_generation == completion.intent.watch_generation
            && current_identity.as_ref()
                == Some(&(
                    completion.intent.path.clone(),
                    completion.intent.expected_revision,
                ));

        if identity_is_current {
            let classification = self.self_save_registry.classify_probe(
                &completion.intent.path,
                &completion.probe,
                Instant::now(),
            );
            match classification {
                Ok(confirmed) => self.apply_confirmed_file_watch_state(
                    completion.session_id,
                    completion.intent.expected_revision,
                    confirmed,
                    completion.probe.diagnostic(),
                    window,
                    cx,
                ),
                Err(error) => self.record_shell_error(
                    format!("File-watch self-save classification failed: {error}"),
                    cx,
                ),
            }
        } else {
            eprintln!(
                "Umark file-watch rejected stale probe identity: session={} request={} watch_generation={} current_generation={current_generation}",
                completion.session_id.get(),
                completion.request_generation,
                completion.intent.watch_generation
            );
        }

        let refreshed_identity = (!identity_is_current
            && current_generation == completion.intent.watch_generation)
            .then(|| {
                current_identity.map(|(path, expected_revision)| FileWatchProbeIntent {
                    watch_generation: current_generation,
                    path,
                    expected_revision,
                })
            })
            .flatten();
        if let Some(pending) = lane.pending_latest.or(refreshed_identity) {
            self.spawn_file_watch_probe(completion.session_id, pending, window, cx);
        }
    }

    fn apply_confirmed_file_watch_state(
        &mut self,
        session_id: DocumentSessionId,
        expected_revision: FileRevision,
        confirmed: ConfirmedFileWatchState,
        diagnostic: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .persistence_identity_fail_closed_sessions
            .contains(&session_id)
        {
            self.file_watch_probes.remove(&session_id);
            self.file_watch_deferred_sessions.remove(&session_id);
            eprintln!(
                "Umark file-watch refused to acknowledge identity-fail-closed session {}",
                session_id.get()
            );
            return;
        }
        if self.file_operation_sessions.contains(&session_id) {
            self.file_watch_deferred_sessions.insert(session_id);
            eprintln!(
                "Umark file-watch deferred disk state during workspace file operation: session={}",
                session_id.get()
            );
            return;
        }
        match confirmed {
            ConfirmedFileWatchState::InSync | ConfirmedFileWatchState::SelfSave { .. } => {
                let acknowledgement = self.sessions.get_mut(&session_id).and_then(|session| {
                    match &mut session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(
                            session
                                .persistence_mut()
                                .acknowledge_external_in_sync(expected_revision),
                        ),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    }
                });
                if let Some(Err(error)) = acknowledgement
                    && !matches!(error, DocumentSaveError::ExternalStateWhileSaving { .. })
                {
                    self.record_shell_error(
                        format!("Exact in-sync watcher acknowledgement failed: {error}"),
                        cx,
                    );
                }
            }
            ConfirmedFileWatchState::External(state) => {
                self.apply_external_file_state(session_id, state, diagnostic, window, cx);
            }
        }
        Self::emit_document_persistence_changed(session_id, cx);
        cx.notify();
    }

    fn apply_external_file_state(
        &mut self,
        session_id: DocumentSessionId,
        state: ExternalFileState,
        diagnostic: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((dirty, composition_active, saving)) = self
            .sessions
            .get_mut(&session_id)
            .and_then(|session| match &mut session.load_state {
                DocumentLoadState::Ready { session, .. } => {
                    let dirty = session.synchronize_document_dirty(cx);
                    let composition_active = session.document().read(cx).composition().is_some();
                    let saving = matches!(
                        session.persistence().state(),
                        DocumentPersistenceState::Saving { .. }
                    ) || session.persistence().has_pending_latest();
                    Some((dirty, composition_active, saving))
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            })
        else {
            return;
        };

        if saving {
            self.file_watch_deferred_sessions.insert(session_id);
            eprintln!(
                "Umark file-watch deferred disk state during save: session={} state={state:?}",
                session_id.get()
            );
            return;
        }
        let mark_result = self
            .sessions
            .get_mut(&session_id)
            .and_then(|session| match &mut session.load_state {
                DocumentLoadState::Ready { session, .. } => {
                    Some(session.persistence_mut().mark_external_state(state))
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            });
        if let Some(Err(error)) = mark_result {
            if matches!(error, DocumentSaveError::ExternalStateWhileSaving { .. }) {
                self.file_watch_deferred_sessions.insert(session_id);
            } else {
                self.record_shell_error(
                    format!("External file state could not be recorded: {error}"),
                    cx,
                );
            }
            return;
        }

        // External uncertainty always pauses file autosave. Recovery remains
        // registered and dirty Recovery writes are intentionally retained.
        self.autosave_tasks.remove(&session_id);
        if composition_active {
            self.file_watch_deferred_sessions.insert(session_id);
            self.record_shell_notice(
                String::from(
                    "The file changed on disk. Reconciliation waits for the active input-method composition to finish.",
                ),
                cx,
            );
            return;
        }

        match state {
            ExternalFileState::ChangedOnDisk { .. } if !dirty => {
                self.reload_document_from_disk(
                    session_id,
                    DiskReloadOrigin::AutomaticCleanChange,
                    window,
                    cx,
                );
            }
            ExternalFileState::ChangedOnDisk { .. }
            | ExternalFileState::DeletedOnDisk
            | ExternalFileState::Inaccessible => {
                if let Some(message) = diagnostic {
                    eprintln!(
                        "Umark file-watch diagnostic for session {}: {message}",
                        session_id.get()
                    );
                }
                if self.native_termination_review_active {
                    self.deferred_conflict_sessions.insert(session_id);
                } else {
                    self.show_save_conflict_prompt(session_id, window, cx);
                }
            }
            ExternalFileState::InSync => {}
        }
    }

    fn resume_deferred_file_watch_session(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.file_watch_deferred_sessions.remove(&session_id) {
            return;
        }
        self.schedule_current_file_watch_probe(session_id, window, cx);
    }

    fn schedule_current_file_watch_probe(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self
            .persistence_identity_fail_closed_sessions
            .contains(&session_id)
        {
            self.file_watch_probes.remove(&session_id);
            self.file_watch_deferred_sessions.remove(&session_id);
            return false;
        }
        let path = self
            .sessions
            .get(&session_id)
            .and_then(|session| match &session.load_state {
                DocumentLoadState::Ready { session, .. } => {
                    session.persistence().target().map(Path::to_path_buf)
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            });
        let Some(path) = path else {
            return false;
        };
        let generation = self
            .file_watch_coordinator
            .as_ref()
            .map_or(0, FileWatchCoordinator::generation);
        if generation == 0 || !file_watch_targets_cover_path(&self.file_watch_active_targets, &path)
        {
            self.file_watch_deferred_sessions.insert(session_id);
            return false;
        }
        self.file_watch_deferred_sessions.remove(&session_id);
        self.schedule_file_watch_probe(session_id, generation, window, cx);
        true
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
        if self.file_operation_active {
            self.record_shell_notice(
                String::from(
                    "Wait for the active Workspace file operation before opening another document.",
                ),
                cx,
            );
            return;
        }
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
        if let Some(reserved_by) = self.save_targets.owner(&document.canonical_path) {
            self.record_shell_notice(
                format!(
                    "That path is currently reserved by a Save As operation in document session {}.",
                    reserved_by.get()
                ),
                cx,
            );
            self.activate_tab(reserved_by, window, cx);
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
        self.reconfigure_file_watching(window, cx);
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
                let Some(descriptor) = self
                    .sessions
                    .get(&session_id)
                    .map(|session| session.descriptor.clone())
                else {
                    self.fail_accepted_document_load(
                        session_id,
                        generation,
                        String::from("A loaded document had no tab descriptor."),
                        cx,
                    );
                    return;
                };
                let Some(canonical_path) = descriptor.canonical_path().map(Path::to_path_buf)
                else {
                    self.fail_accepted_document_load(
                        session_id,
                        generation,
                        String::from("A file load completed for an Untitled tab."),
                        cx,
                    );
                    return;
                };
                let document = cx.new(|_| buffer);
                let theme = self.state.resolved_theme.clone();
                let editor_theme = theme.clone();
                let editor_document = document.clone();
                let rich_theme = theme.clone();
                let rich_document = document.clone();
                let editing_mode = if self.native_termination_review_active {
                    RealFileEditingMode::SuspendedForTerminationReview
                } else {
                    self.normal_editing_mode_for_path(Some(&canonical_path))
                };
                let editor = cx.new(|cx| {
                    let mut editor = umark_source_editor::SourceEditor::new(
                        editor_document.clone(),
                        editor_theme.clone(),
                        window,
                        cx,
                    );
                    editor.set_read_only(editing_mode.is_read_only(), cx);
                    editor
                });
                let rich_editor = cx.new(|cx| {
                    let mut editor = RichEditor::new_pending(rich_document, rich_theme, window, cx);
                    editor.set_read_only(editing_mode.is_read_only(), cx);
                    editor
                });
                let preview =
                    cx.new(move |cx| NativePreview::new(Arc::new(Default::default()), theme, cx));
                let recovery_id = match self.allocate_session_recovery_id() {
                    Ok(recovery_id) => recovery_id,
                    Err(error) => {
                        self.fail_accepted_document_load(
                            session_id,
                            generation,
                            format!("Recovery identity could not be allocated: {error}"),
                            cx,
                        );
                        return;
                    }
                };
                if self.durability.is_configured()
                    && let Err(error) = self.durability.register_session(
                        session_id,
                        recovery_id,
                        self.autosave_preferences,
                    )
                {
                    self.fail_accepted_document_load(
                        session_id,
                        generation,
                        format!("Document durability coordination failed: {error}"),
                        cx,
                    );
                    return;
                }
                let persistence = match DocumentPersistenceSession::for_loaded_file(
                    session_id,
                    canonical_path,
                    file_revision,
                ) {
                    Ok(persistence) => persistence,
                    Err(error) => {
                        self.durability.close_session(session_id);
                        self.fail_accepted_document_load(
                            session_id,
                            generation,
                            format!("Document persistence initialization failed: {error}"),
                            cx,
                        );
                        return;
                    }
                };
                let ready = match ReadyDocumentSession::try_new_with_editing_mode(
                    &descriptor,
                    document,
                    editor.clone(),
                    rich_editor.clone(),
                    preview,
                    ReadyFileBinding::new(persistence, recovery_id, editing_mode),
                    cx,
                ) {
                    Ok(ready) => ready,
                    Err(error) => {
                        self.durability.close_session(session_id);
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
                        self.apply_pending_document_view_restore(session_id, cx);
                        self.refresh_file_watch_editing_gate(cx);
                        let editor_for_subscription = editor.clone();
                        let surface = cx.new(|cx| DocumentSourceSurface::new(editor, window, cx));
                        self.source_surfaces.insert(session_id, surface.clone());
                        let source_subscription = cx.subscribe_in(
                            &editor_for_subscription,
                            window,
                            move |this, _, event: &umark_source_editor::SourceEditorEvent, window, cx| {
                                this.handle_document_source_event(session_id, *event, window, cx);
                            },
                        );
                        let source_surface_subscription = cx.subscribe_in(
                            &surface,
                            window,
                            move |this, _, event: &DocumentSourceSurfaceEvent, window, cx| match event {
                                DocumentSourceSurfaceEvent::PasteRequested => {
                                    this.paste_images_or_dispatch_source(session_id, window, cx);
                                }
                            },
                        );
                        let rich_subscription = cx.subscribe_in(
                            &rich_editor,
                            window,
                            move |this, _, event: &RichEditorEvent, window, cx| {
                                this.handle_document_rich_event(
                                    session_id,
                                    event.clone(),
                                    window,
                                    cx,
                                );
                            },
                        );
                        self.session_subscriptions.insert(
                            session_id,
                            DocumentSessionSubscriptions {
                                _source: source_subscription,
                                _source_surface: source_surface_subscription,
                                _rich: rich_subscription,
                                preview: None,
                            },
                        );
                        self.schedule_initial_document_analysis(session_id, cx);
                        self.schedule_current_file_watch_probe(session_id, window, cx);
                        Self::emit_document_persistence_changed(session_id, cx);
                        if self.tabs.active() == Some(session_id) {
                            self.focus_active_document(window, cx);
                        }
                        self.synchronize_window_document_state(window, cx);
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
                        SessionTransition::Applied => {
                            self.pending_relative_link_anchors.remove(&session_id);
                            cx.notify();
                        }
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

    fn apply_pending_document_view_restore(
        &mut self,
        session_id: DocumentSessionId,
        cx: &mut Context<Self>,
    ) {
        let Some(restored) = self.pending_document_view_restores.remove(&session_id) else {
            return;
        };
        let Some(session) = self.sessions.get_mut(&session_id) else {
            eprintln!(
                "Umark document view restore discarded: session={} reason=session-missing",
                session_id.get()
            );
            return;
        };
        let (document, editor, rich, preview) = match &session.load_state {
            DocumentLoadState::Ready { session, .. } => (
                session.document().clone(),
                session.source_editor().clone(),
                session.rich_editor().clone(),
                session.preview().clone(),
            ),
            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                eprintln!(
                    "Umark document view restore discarded: session={} reason=document-not-ready",
                    session_id.get()
                );
                return;
            }
        };
        let presentation = document.read_with(cx, |document, _| {
            restored_document_presentation(document, &restored, session_id)
        });
        session.set_view_mode(presentation.mode);
        session.set_split_ratio(presentation.split_ratio);
        session.set_source_focused(presentation.source_focused);
        editor.update(cx, |editor, cx| {
            editor.set_selection(presentation.source_selection, cx);
            editor.restore_horizontal_scroll_offset(presentation.source_scroll_x, cx);
            editor.restore_vertical_scroll_offset(presentation.source_scroll_y, cx);
        });
        rich.update(cx, |editor, cx| {
            if let Err(error) = editor.set_selection(presentation.rich_selection, cx) {
                eprintln!(
                    "Umark Rich selection restore failed closed for session {}: {error}",
                    session_id.get()
                );
            }
            editor.restore_scroll_position(presentation.rich_scroll, cx);
        });
        preview.update(cx, |preview, cx| {
            preview.restore_scroll_position(presentation.preview_scroll, cx);
        });
        if let Some(offset) = presentation.outline_heading {
            self.pending_outline_heading_restores
                .insert(session_id, offset);
        }
        eprintln!(
            "Umark document view restore applied: session={} mode={:?} split_ratio={:.3}",
            session_id.get(),
            presentation.mode,
            presentation.split_ratio
        );
    }

    fn reload_conflicted_document(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_document_from_disk(
            session_id,
            DiskReloadOrigin::ExplicitConflictChoice,
            window,
            cx,
        );
    }

    fn reload_document_from_disk(
        &mut self,
        session_id: DocumentSessionId,
        origin: DiskReloadOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.conflict_reload_requests.contains_key(&session_id) {
            self.file_watch_deferred_sessions.insert(session_id);
            if origin == DiskReloadOrigin::ExplicitConflictChoice {
                self.record_shell_notice(String::from("A disk reload is already in progress."), cx);
            }
            return;
        }
        let Some((
            ready_generation,
            path,
            document_identity,
            document_revision,
            expected_file_revision,
            expected_external_state,
            dirty,
            composition_active,
            saving,
        )) = self
            .sessions
            .get(&session_id)
            .and_then(|session| match &session.load_state {
                DocumentLoadState::Ready {
                    generation,
                    session,
                } => {
                    let snapshot = session.document().read(cx).snapshot();
                    Some((
                        generation.get(),
                        session.persistence().target()?.to_path_buf(),
                        snapshot.document_identity().clone(),
                        snapshot.revision(),
                        session.persistence().file_revision()?,
                        session.persistence().external_file_state(),
                        session.is_dirty(cx),
                        session.document().read(cx).composition().is_some(),
                        matches!(
                            session.persistence().state(),
                            DocumentPersistenceState::Saving { .. }
                        ) || session.persistence().has_pending_latest(),
                    ))
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            })
        else {
            self.record_shell_error(
                String::from("Reload target session is no longer Ready."),
                cx,
            );
            return;
        };
        if composition_active || saving {
            self.file_watch_deferred_sessions.insert(session_id);
            self.record_shell_notice(
                String::from(
                    "Disk reload is deferred until input-method composition and active saving finish.",
                ),
                cx,
            );
            return;
        }
        if origin == DiskReloadOrigin::AutomaticCleanChange && dirty {
            self.show_save_conflict_prompt(session_id, window, cx);
            return;
        }
        let Some(generation) = self.conflict_reload_generation.checked_add(1) else {
            self.record_shell_error(String::from("Conflict reload generation is exhausted."), cx);
            return;
        };
        self.conflict_reload_generation = generation;
        self.conflict_reload_requests.insert(
            session_id,
            DiskReloadRequest {
                generation,
                origin,
                ready_generation,
                canonical_path: path.clone(),
                document_identity,
                document_revision,
                expected_file_revision,
                expected_external_state,
            },
        );
        let task = cx
            .background_executor()
            .spawn(async move { load_utf8_file_blocking(&path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_conflict_reload(session_id, generation, result, window, cx);
            }) {
                eprintln!("Umark conflict reload could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn accept_conflict_reload(
        &mut self,
        session_id: DocumentSessionId,
        generation: u64,
        result: Result<LoadedDocument, FileIoError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = self.conflict_reload_requests.get(&session_id).cloned();
        if request.as_ref().map(|request| request.generation) != Some(generation) {
            eprintln!(
                "Umark conflict reload rejected stale completion: session={} generation={generation}",
                session_id.get()
            );
            return;
        }
        self.conflict_reload_requests.remove(&session_id);
        let loaded = match result {
            Ok(loaded) => loaded,
            Err(error) => {
                self.record_shell_error(
                    format!(
                        "Reload failed; local unsaved text remains intact and the disk file was not changed: {error}"
                    ),
                    cx,
                );
                if !self.schedule_current_file_watch_probe(session_id, window, cx)
                    && request.as_ref().is_some_and(|request| {
                        request.origin == DiskReloadOrigin::ExplicitConflictChoice
                    })
                {
                    self.show_save_conflict_prompt(session_id, window, cx);
                }
                return;
            }
        };
        let loaded_revision = loaded.file_revision();
        let request_is_current = request.as_ref().is_some_and(|request| {
            self.sessions
                .get(&session_id)
                .is_some_and(|session| match &session.load_state {
                    DocumentLoadState::Ready {
                        generation,
                        session,
                    } => {
                        let snapshot = session.document().read(cx).snapshot();
                        disk_reload_request_is_current(
                            request,
                            &DiskReloadObservedState {
                                ready_generation: generation.get(),
                                tab_canonical_path: self
                                    .tabs
                                    .descriptor(session_id)
                                    .and_then(|descriptor| descriptor.canonical_path()),
                                persistence_target: session.persistence().target(),
                                document_identity: snapshot.document_identity(),
                                document_revision: snapshot.revision(),
                                file_revision: session.persistence().file_revision(),
                                external_state: session.persistence().external_file_state(),
                                composition_active: session
                                    .document()
                                    .read(cx)
                                    .composition()
                                    .is_some(),
                                saving: matches!(
                                    session.persistence().state(),
                                    DocumentPersistenceState::Saving { .. }
                                ) || session.persistence().has_pending_latest(),
                                dirty: session.is_dirty(cx),
                                loaded_revision,
                            },
                        )
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => false,
                })
        });
        if !request_is_current {
            self.record_shell_notice(
                String::from(
                    "Disk reload was rejected because the document, path, composition, save state, or conflict evidence changed while loading. No local bytes were discarded.",
                ),
                cx,
            );
            if !self.schedule_current_file_watch_probe(session_id, window, cx)
                && request.as_ref().is_some_and(|request| {
                    request.origin == DiskReloadOrigin::ExplicitConflictChoice
                })
            {
                self.show_save_conflict_prompt(session_id, window, cx);
            }
            return;
        }
        let replacement = self
            .sessions
            .get_mut(&session_id)
            .and_then(|session| match &mut session.load_state {
                DocumentLoadState::Ready { session: ready, .. } => {
                    Some(ready.reload_in_place(loaded, cx))
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            });
        match replacement {
            Some(Ok(_)) => {}
            Some(Err(error)) => {
                self.record_shell_error(
                    format!("Reloaded bytes were rejected; local text remains intact: {error}"),
                    cx,
                );
                self.file_watch_deferred_sessions.remove(&session_id);
                self.schedule_current_file_watch_probe(session_id, window, cx);
                return;
            }
            None => {
                self.record_shell_error(
                    String::from("Reloaded document session is no longer ready."),
                    cx,
                );
                self.file_watch_deferred_sessions.remove(&session_id);
                self.schedule_current_file_watch_probe(session_id, window, cx);
                return;
            }
        }
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.reset_analysis_after_in_place_reload();
        }
        // Reload is an explicit decision to discard the prior in-memory
        // candidate. Cancel ordinary timers first, then exact-clean the old
        // Recovery record. Otherwise a delayed callback could resurrect the
        // discarded bytes after the clean replacement is live.
        self.autosave_tasks.remove(&session_id);
        self.recovery_debounce_tasks.remove(&session_id);
        self.schedule_recovery_cleanup_current(session_id, window, cx);
        self.schedule_initial_document_analysis(session_id, cx);
        Self::emit_document_persistence_changed(session_id, cx);
        if self.tabs.active() == Some(session_id) {
            self.focus_active_document(window, cx);
        }
        self.synchronize_window_document_state(window, cx);
        let notice = match request.map(|request| request.origin) {
            Some(DiskReloadOrigin::AutomaticCleanChange) => {
                "Reloaded an externally changed clean file without replacing its document entity."
            }
            Some(DiskReloadOrigin::ExplicitConflictChoice) | None => {
                "Reloaded the current disk file after explicit confirmation."
            }
        };
        self.record_shell_notice(String::from(notice), cx);
        self.resume_deferred_file_watch_session(session_id, window, cx);
        cx.notify();
    }

    #[cfg(test)]
    fn build_ready_document_session(
        &self,
        session_id: DocumentSessionId,
        loaded: LoadedDocument,
        recovery_id: RecoveryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<
        (
            ReadyDocumentSession,
            Entity<umark_source_editor::SourceEditor>,
        ),
        String,
    > {
        let descriptor = self
            .sessions
            .get(&session_id)
            .map(|session| session.descriptor.clone())
            .ok_or_else(|| String::from("Loaded document has no tab descriptor."))?;
        let (buffer, file_revision) = loaded.into_parts();
        let document = cx.new(|_| buffer);
        let theme = self.state.resolved_theme.clone();
        let editor_theme = theme.clone();
        let editor_document = document.clone();
        let rich_theme = theme.clone();
        let rich_document = document.clone();
        let editing_mode = if self.native_termination_review_active {
            RealFileEditingMode::SuspendedForTerminationReview
        } else {
            self.safe_termination_availability().normal_editing_mode()
        };
        let editor = cx.new(|cx| {
            let mut editor = umark_source_editor::SourceEditor::new(
                editor_document.clone(),
                editor_theme,
                window,
                cx,
            );
            editor.set_read_only(editing_mode.is_read_only(), cx);
            editor
        });
        let rich_editor = cx.new(|cx| {
            let mut editor = RichEditor::new_pending(rich_document, rich_theme, window, cx);
            editor.set_read_only(editing_mode.is_read_only(), cx);
            editor
        });
        let preview = cx.new(move |cx| NativePreview::new(Arc::new(Default::default()), theme, cx));
        let canonical_path = descriptor
            .canonical_path()
            .map(Path::to_path_buf)
            .ok_or_else(|| String::from("A disk reload cannot target an Untitled tab."))?;
        let persistence =
            DocumentPersistenceSession::for_loaded_file(session_id, canonical_path, file_revision)
                .map_err(|error| format!("Document persistence initialization failed: {error}"))?;
        let ready = ReadyDocumentSession::try_new_with_editing_mode(
            &descriptor,
            document,
            editor.clone(),
            rich_editor,
            preview,
            ReadyFileBinding::new(persistence, recovery_id, editing_mode),
            cx,
        )
        .map_err(|error| format!("Loaded document session invariant failed: {error}"))?;
        Ok((ready, editor))
    }

    fn schedule_initial_document_analysis(
        &mut self,
        session_id: DocumentSessionId,
        cx: &mut Context<Self>,
    ) {
        self.schedule_document_analysis(session_id, false, cx);
    }

    fn schedule_document_analysis(
        &mut self,
        session_id: DocumentSessionId,
        force_retry: bool,
        cx: &mut Context<Self>,
    ) {
        let document =
            match self
                .sessions
                .get(&session_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    _ => None,
                }) {
                Some(document) => document,
                None => {
                    self.record_shell_error(
                        String::from("Preview analysis requires a Ready document session."),
                        cx,
                    );
                    return;
                }
            };
        if document.read(cx).composition().is_some() {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.analysis_mut().invalidate_debounced_request();
                let _ = session.analysis_mut().invalidate_pending_parse();
            }
            return;
        }
        let snapshot = match document.read(cx).committed_snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.record_shell_error(format!("Preview snapshot unavailable: {error}"), cx);
                return;
            }
        };
        let preparation = match self.sessions.get_mut(&session_id).map(|session| {
            if force_retry {
                session.analysis_mut().retry_default(snapshot)
            } else {
                session.analysis_mut().prepare_default(snapshot)
            }
        }) {
            Some(Ok(preparation)) => preparation,
            Some(Err(error)) => {
                self.record_shell_error(format!("Preview analysis could not start: {error}"), cx);
                return;
            }
            None => return,
        };
        let Some(job) = preparation.into_job() else {
            return;
        };
        let task = cx.background_executor().spawn(async move { job.run() });
        cx.spawn(async move |this, cx| {
            let completion = task.await;
            if let Err(error) = this.update(cx, move |this, cx| {
                let completion_revision = completion.revision();
                let document_is_current = matches!(
                    this.sessions
                        .get(&session_id)
                        .and_then(|session| match &session.load_state {
                            DocumentLoadState::Ready { session, .. } => {
                                let document = session.document().read(cx);
                                Some(
                                    document.composition().is_none()
                                        && document.revision() == completion.revision(),
                                )
                            }
                            _ => None,
                        }),
                    Some(true)
                );
                if !document_is_current {
                    eprintln!(
                        "Umark preview parse ignored: session={} revision={} reason=document-not-current",
                        session_id.get(),
                        completion_revision.get()
                    );
                    return;
                }
                let acceptance = this
                    .sessions
                    .get_mut(&session_id)
                    .map(|session| session.analysis_mut().accept_classified(completion));
                match acceptance {
                    Some(AnalysisCompletionAcceptance::Accepted) => {
                        this.project_accepted_document_analysis(session_id, cx);
                    }
                    Some(
                        AnalysisCompletionAcceptance::StaleRevision
                        | AnalysisCompletionAcceptance::StaleGeneration,
                    ) => eprintln!(
                        "Umark preview parse ignored: session={} revision={} reason={acceptance:?}",
                        session_id.get(),
                        completion_revision.get()
                    ),
                    Some(
                        AnalysisCompletionAcceptance::ForeignCoordinator
                        | AnalysisCompletionAcceptance::Duplicate,
                    ) => this.record_shell_error(
                        format!(
                            "Preview analysis rejected an invalid completion: session={} revision={} classification={acceptance:?}",
                            session_id.get(),
                            completion_revision.get()
                        ),
                        cx,
                    ),
                    None => eprintln!(
                        "Umark preview parse ignored: session={} revision={} reason=session-closed",
                        session_id.get(),
                        completion_revision.get()
                    ),
                }
            }) {
                eprintln!("Umark document parse completion lost its shell: {error}");
            }
        })
        .detach();
        cx.notify();
    }

    fn project_accepted_document_analysis(
        &mut self,
        session_id: DocumentSessionId,
        cx: &mut Context<Self>,
    ) {
        let restored_outline_heading = self
            .pending_outline_heading_restores
            .get(&session_id)
            .copied();
        if !self.session_subscriptions.contains_key(&session_id) {
            self.record_shell_error(
                String::from("Preview event subscription lost its document session."),
                cx,
            );
            return;
        }
        let prepared = {
            let Some(session) = self.sessions.get(&session_id) else {
                return;
            };
            let plan = match session.prepare_analysis_projection() {
                Ok(Some(plan)) => plan,
                Ok(None) => {
                    cx.notify();
                    return;
                }
                Err(error) => {
                    return self.record_shell_error(
                        format!("Preview projection generation failed: {error}"),
                        cx,
                    );
                }
            };
            let generation = plan.generation();
            let document_revision = plan.revision();
            let Some(parsed) = session.analysis().current_parsed() else {
                return self.record_shell_error(
                    String::from("Accepted analysis had no shared ParsedDocument."),
                    cx,
                );
            };
            let render_document = Arc::clone(&parsed.render_document);
            let (rich, preview, observed_revision, source_selection, rich_selection) =
                match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => (
                        session.rich_editor().clone(),
                        session.preview().clone(),
                        session.document().read(cx).revision(),
                        session.source_editor().read(cx).selection(),
                        session.rich_editor().read(cx).selection(),
                    ),
                    _ => return,
                };
            if observed_revision != document_revision {
                return self.record_shell_error(
                    format!(
                        "Accepted projection revision changed before fanout: session={} accepted={} observed={}",
                        session_id.get(),
                        document_revision.get(),
                        observed_revision.get()
                    ),
                    cx,
                );
            }
            if Arc::ptr_eq(preview.read(cx).document(), &render_document) {
                return self.record_shell_error(
                    format!(
                        "Accepted Preview projection unexpectedly reused its current render document: session={} generation={} revision={}",
                        session_id.get(),
                        generation.get(),
                        document_revision.get()
                    ),
                    cx,
                );
            }
            let restored_preview_heading = restored_outline_heading
                .map(|offset| session.analysis().reveal_for_source_offset(offset));
            (
                plan,
                parsed,
                render_document,
                rich,
                preview,
                source_selection,
                rich_selection,
                restored_preview_heading,
            )
        };

        let (
            plan,
            parsed,
            render_document,
            rich,
            preview,
            source_selection,
            rich_selection,
            restored_preview_heading,
        ) = prepared;
        let generation = plan.generation();
        let document_revision = plan.revision();
        let rich_projected = rich.update(cx, |editor, cx| editor.set_parsed_document(parsed, cx));
        match rich_projected {
            Ok(true) => {}
            Ok(false) => {
                self.record_shell_error(
                    format!(
                        "Accepted Rich projection unexpectedly reused its current parse: session={} generation={} revision={}",
                        session_id.get(),
                        generation.get(),
                        document_revision.get()
                    ),
                    cx,
                );
                return;
            }
            Err(error) => {
                self.record_shell_error(
                    format!(
                        "Accepted Rich projection failed: session={} generation={} revision={} error={error}",
                        session_id.get(),
                        generation.get(),
                        document_revision.get()
                    ),
                    cx,
                );
                return;
            }
        }
        let subscription = cx.subscribe(&preview, move |this, _, event: &PreviewEvent, cx| {
            this.handle_document_preview_event(session_id, generation, event.clone(), cx);
        });
        let Some(subscriptions) = self.session_subscriptions.get_mut(&session_id) else {
            self.record_shell_error(
                String::from(
                    "Preview subscription slot changed during same-turn projection fanout.",
                ),
                cx,
            );
            return;
        };
        subscriptions.preview = Some(subscription);
        let restored_heading_applied = self.sessions.get_mut(&session_id).is_some_and(|session| {
            session.commit_analysis_projection(plan);
            session.update_source_heading(document_revision, source_selection.head.offset);
            session.update_rich_heading(document_revision, rich_selection.head.offset);
            restored_preview_heading
                .is_none_or(|heading| session.update_preview_heading(generation, heading))
        });
        if !restored_heading_applied {
            self.record_shell_error(
                format!(
                    "Accepted analysis fanout lost its validated session or restored heading: session={} generation={} revision={}",
                    session_id.get(),
                    generation.get(),
                    document_revision.get()
                ),
                cx,
            );
            return;
        }
        if restored_outline_heading.is_some() {
            self.pending_outline_heading_restores.remove(&session_id);
        }
        let projected = preview.update(cx, |preview, cx| preview.set_document(render_document, cx));
        if let Some(message) =
            preview_projection_invariant_error(session_id, generation, document_revision, projected)
        {
            self.record_shell_error(message, cx);
        }
        self.reveal_pending_relative_link_anchor(session_id, cx);
        cx.notify();
    }

    fn handle_document_source_event(
        &mut self,
        session_id: DocumentSessionId,
        event: umark_source_editor::SourceEditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            umark_source_editor::SourceEditorEvent::DocumentChanged { .. } => {
                self.handle_committed_document_change(
                    session_id,
                    DocumentEditOrigin::Source,
                    window,
                    cx,
                );
            }
            umark_source_editor::SourceEditorEvent::SelectionChanged { selection } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    let revision = match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            Some(session.document().read(cx).revision())
                        }
                        _ => None,
                    };
                    if let Some(revision) = revision {
                        session.update_source_heading(revision, selection.head.offset);
                    }
                }
                self.mark_document_view_state_changed(session_id, cx);
                cx.notify();
            }
            umark_source_editor::SourceEditorEvent::ScrollPositionChanged => {
                self.mark_document_view_state_changed(session_id, cx);
            }
            umark_source_editor::SourceEditorEvent::RequestRevealSelection => {
                if let Some(editor) =
                    self.sessions
                        .get(&session_id)
                        .and_then(|session| match &session.load_state {
                            DocumentLoadState::Ready { session, .. } => {
                                Some(session.source_editor().clone())
                            }
                            _ => None,
                        })
                {
                    editor.update(cx, |editor, cx| editor.reveal_selection(cx));
                }
            }
            umark_source_editor::SourceEditorEvent::CompositionChanged => {
                self.handle_document_composition_change(session_id, window, cx);
            }
            umark_source_editor::SourceEditorEvent::FocusChanged { focused } => {
                let changed = self.sessions.get_mut(&session_id).is_some_and(|session| {
                    let next = source_focused_after_event(
                        session.source_focused(),
                        DocumentPane::Source,
                        focused,
                    );
                    session.set_source_focused(next)
                });
                if changed {
                    self.mark_document_view_state_changed(session_id, cx);
                    cx.notify();
                }
            }
        }
    }

    fn handle_document_rich_event(
        &mut self,
        session_id: DocumentSessionId,
        event: RichEditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RichEditorEvent::DocumentChanged { .. } => self.handle_committed_document_change(
                session_id,
                DocumentEditOrigin::Rich,
                window,
                cx,
            ),
            RichEditorEvent::SelectionChanged { selection } => {
                if let Some(session) = self.sessions.get_mut(&session_id) {
                    let revision = match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            Some(session.document().read(cx).revision())
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    };
                    if let Some(revision) = revision {
                        session.update_rich_heading(revision, selection.head.offset);
                    }
                }
                self.mark_document_view_state_changed(session_id, cx);
                cx.notify();
            }
            RichEditorEvent::FocusChanged { .. }
            | RichEditorEvent::PendingInlineFormatChanged { .. } => {}
            RichEditorEvent::CompositionChanged { .. } => {
                self.handle_document_composition_change(session_id, window, cx);
            }
            RichEditorEvent::ProjectionChanged { revision } => {
                let selection =
                    self.sessions
                        .get(&session_id)
                        .and_then(|session| match &session.load_state {
                            DocumentLoadState::Ready { session, .. } => {
                                Some(session.rich_editor().read(cx).selection())
                            }
                            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                                None
                            }
                        });
                if let Some(selection) = selection
                    && let Some(session) = self.sessions.get_mut(&session_id)
                {
                    session.update_rich_heading(revision, selection.head.offset);
                }
                cx.notify();
            }
            RichEditorEvent::RequestReparse { .. } => {
                self.schedule_initial_document_analysis(session_id, cx);
            }
            RichEditorEvent::RequestEditInSplit { source_span } => {
                self.reveal_rich_fallback_in_split(session_id, source_span, window, cx);
            }
            RichEditorEvent::RequestLinkEdit {
                selection,
                existing,
            } => {
                self.open_rich_link_edit(session_id, selection, existing, window, cx);
            }
            RichEditorEvent::ImageResourceRequested { ticket } => {
                self.load_rich_image_resource(session_id, ticket, cx);
            }
            RichEditorEvent::RequestRevealSelection => {
                let editor =
                    self.sessions
                        .get(&session_id)
                        .and_then(|session| match &session.load_state {
                            DocumentLoadState::Ready { session, .. } => {
                                Some(session.rich_editor().clone())
                            }
                            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                                None
                            }
                        });
                if let Some(editor) = editor {
                    editor.update(cx, |editor, cx| {
                        editor.reveal_source_span(editor.selection().ordered_span(), cx);
                    });
                }
            }
            RichEditorEvent::ScrollPositionChanged => {
                self.mark_document_view_state_changed(session_id, cx);
            }
        }
    }

    fn reveal_rich_fallback_in_split(
        &mut self,
        session_id: DocumentSessionId,
        source_span: umark_document::SourceSpan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entities = self.sessions.get_mut(&session_id).and_then(|session| {
            if !matches!(session.load_state, DocumentLoadState::Ready { .. }) {
                return None;
            }
            let preview_reveal = session
                .analysis()
                .reveal_for_source_offset(source_span.start());
            session.set_view_mode(DocumentViewMode::Split);
            session.set_source_focused(true);
            match &session.load_state {
                DocumentLoadState::Ready { session, .. } => Some((
                    session.source_editor().clone(),
                    session.preview().clone(),
                    preview_reveal,
                )),
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            }
        });
        let Some((source_editor, preview, preview_reveal)) = entities else {
            return;
        };
        if let Some(reveal) = preview_reveal {
            let revealed =
                preview.update(cx, |preview, cx| preview.reveal_node(reveal.heading_id, cx));
            if !revealed {
                eprintln!(
                    "Umark Rich Split fallback could not reveal accepted Preview node: session={} node={}",
                    session_id.get(),
                    reveal.heading_id.get()
                );
            }
        }
        let selection = Selection::collapsed_at(source_span.start(), AnchorBias::After);
        source_editor.update(cx, |editor, cx| {
            editor.set_selection(selection, cx);
            editor.reveal_offset(source_span.start().get(), cx);
            editor.focus(window, cx);
        });
        self.mark_document_view_state_changed(session_id, cx);
        cx.notify();
    }

    fn load_rich_image_resource(
        &mut self,
        session_id: DocumentSessionId,
        ticket: umark_rich_editor::ImageResourceTicket,
        cx: &mut Context<Self>,
    ) {
        let Some((document_path, rich_editor)) =
            self.sessions.get(&session_id).and_then(|session| {
                let document_path = session.descriptor.canonical_path()?.to_path_buf();
                match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some((document_path, session.rich_editor().clone()))
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                }
            })
        else {
            let rich_editor =
                self.sessions
                    .get(&session_id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            Some(session.rich_editor().clone())
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    });
            if let Some(rich_editor) = rich_editor {
                let _ = rich_editor.update(cx, |editor, cx| {
                    editor.accept_image_failed(
                        &ticket,
                        "Relative images require a file-backed document directory.",
                        cx,
                    )
                });
            }
            return;
        };
        let destination = ticket.request().descriptor.destination.as_str().to_owned();
        let task = cx
            .background_executor()
            .spawn(async move { load_local_image_blocking(&document_path, &destination) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update(cx, move |this, cx| {
                let editor_is_current = this.sessions.get(&session_id).is_some_and(|session| {
                    matches!(
                        &session.load_state,
                        DocumentLoadState::Ready { session, .. }
                            if session.rich_editor().entity_id() == rich_editor.entity_id()
                    )
                });
                if !editor_is_current {
                    return;
                }
                let disposition = rich_editor.update(cx, |editor, cx| match result {
                    Ok(image) => editor.accept_image_loaded(&ticket, image.image(), cx),
                    Err(error) => editor.accept_image_failed(&ticket, &error.to_string(), cx),
                });
                if let Err(error) = disposition {
                    this.record_shell_error(
                        format!("Rich image completion violated its resource invariant: {error}"),
                        cx,
                    );
                }
            }) {
                eprintln!("Umark Rich image completion lost its shell: {error}");
            }
        })
        .detach();
    }

    fn open_rich_link_edit(
        &mut self,
        session_id: DocumentSessionId,
        selection: Selection,
        existing: Option<LinkEditDescriptor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_rich_link_edit.is_some() {
            self.record_shell_notice(
                String::from("Finish or cancel the current link edit before opening another."),
                cx,
            );
            return;
        }
        let owner = (self.tabs.active() == Some(session_id))
            .then(|| self.sessions.get(&session_id))
            .flatten()
            .filter(|session| session.view_mode() == DocumentViewMode::Edit)
            .and_then(|session| match &session.load_state {
                DocumentLoadState::Ready {
                    generation,
                    session,
                } if !session.editing_mode().is_read_only()
                    && session.document().read(cx).composition().is_none()
                    && session.rich_editor().read(cx).selection() == selection =>
                {
                    Some((
                        generation.get(),
                        session.rich_editor().entity_id(),
                        session.document().read(cx).revision(),
                    ))
                }
                DocumentLoadState::Ready { .. }
                | DocumentLoadState::Loading(_)
                | DocumentLoadState::Failed { .. } => None,
            });
        let Some((load_generation, rich_editor_id, document_revision)) = owner else {
            self.record_shell_error(
                String::from("A stale Rich link-edit request was rejected without changing text."),
                cx,
            );
            return;
        };
        let request = PendingRichLinkEdit {
            session_id,
            load_generation,
            rich_editor_id,
            document_revision,
            selection,
            existing,
        };
        let initial_destination = request.initial_destination().to_owned();
        self.pending_rich_link_edit = Some(request);
        self.rich_link_error = None;
        self.rich_link_input.update(cx, |input, cx| {
            input.set_value(initial_destination, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn current_rich_link_editor(
        &self,
        request: &PendingRichLinkEdit,
        cx: &App,
    ) -> Result<Entity<RichEditor>, &'static str> {
        if self.tabs.active() != Some(request.session_id) {
            return Err("The link edit no longer belongs to the active document.");
        }
        let Some(ui_session) = self.sessions.get(&request.session_id) else {
            return Err("The document closed before this link edit could be applied.");
        };
        if ui_session.view_mode() != DocumentViewMode::Edit {
            return Err("Return to Edit mode before applying this link change.");
        }
        let DocumentLoadState::Ready {
            generation,
            session,
        } = &ui_session.load_state
        else {
            return Err("The document is no longer ready for link editing.");
        };
        if generation.get() != request.load_generation
            || session.rich_editor().entity_id() != request.rich_editor_id
        {
            return Err("The Rich Editor owner changed while the link dialog was open.");
        }
        if session.editing_mode().is_read_only() {
            return Err("This document became read-only while the link dialog was open.");
        }
        let document = session.document().read(cx);
        if document.revision() != request.document_revision {
            return Err("The document changed while the link dialog was open.");
        }
        if document.composition().is_some() {
            return Err("Finish text composition before applying this link change.");
        }
        if session.rich_editor().read(cx).selection() != request.selection {
            return Err("The Rich Editor selection changed while the link dialog was open.");
        }
        Ok(session.rich_editor().clone())
    }

    fn confirm_rich_link_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.pending_rich_link_edit.clone() else {
            return;
        };
        let destination = self.rich_link_input.read(cx).value().to_string();
        if destination.is_empty() {
            self.cancel_rich_link_edit(window, cx);
            return;
        }
        let editor = match self.current_rich_link_editor(&request, cx) {
            Ok(editor) => editor,
            Err(message) => {
                self.rich_link_error = Some(String::from(message));
                cx.notify();
                return;
            }
        };
        let accepted = editor.update(cx, |editor, cx| {
            editor.confirm_link_edit(
                request.selection,
                request.existing.as_ref(),
                &destination,
                cx,
            )
        });
        self.finish_rich_link_edit(request.session_id, editor, accepted, window, cx);
    }

    fn remove_rich_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.pending_rich_link_edit.clone() else {
            return;
        };
        let Some(existing) = request.existing.as_ref() else {
            self.rich_link_error = Some(String::from(
                "Only an exact existing inline link can be removed here.",
            ));
            cx.notify();
            return;
        };
        let editor = match self.current_rich_link_editor(&request, cx) {
            Ok(editor) => editor,
            Err(message) => {
                self.rich_link_error = Some(String::from(message));
                cx.notify();
                return;
            }
        };
        let accepted = editor.update(cx, |editor, cx| {
            editor.remove_link(request.selection, existing, cx)
        });
        self.finish_rich_link_edit(request.session_id, editor, accepted, window, cx);
    }

    fn finish_rich_link_edit(
        &mut self,
        session_id: DocumentSessionId,
        editor: Entity<RichEditor>,
        accepted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !accepted {
            self.rich_link_error = Some(
                editor
                    .read(cx)
                    .last_error()
                    .unwrap_or("The exact link edit was rejected.")
                    .to_owned(),
            );
            cx.notify();
            return;
        }
        self.pending_rich_link_edit = None;
        self.rich_link_error = None;
        if self.tabs.active() == Some(session_id) {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    fn cancel_rich_link_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.pending_rich_link_edit.take() else {
            return;
        };
        self.rich_link_error = None;
        if let Ok(editor) = self.current_rich_link_editor(&request, cx) {
            editor.update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    fn confirm_rich_link_edit_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_rich_link_edit(window, cx);
    }

    fn remove_rich_link_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove_rich_link(window, cx);
    }

    fn cancel_rich_link_edit_click(
        &mut self,
        _: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_rich_link_edit(window, cx);
    }

    fn handle_committed_document_change(
        &mut self,
        session_id: DocumentSessionId,
        origin: DocumentEditOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let document_state = if let Some(DocumentLoadState::Ready { session, .. }) = self
            .sessions
            .get_mut(&session_id)
            .map(|session| &mut session.load_state)
        {
            match origin {
                DocumentEditOrigin::Source => session.sync_after_source_edit(cx),
                DocumentEditOrigin::Rich => session.sync_after_rich_edit(cx),
                DocumentEditOrigin::Attachment => {}
            }
            let dirty = session.synchronize_document_dirty(cx);
            let external_state = session.persistence().external_file_state();
            let composition_active = session.document().read(cx).composition().is_some();
            let saving = matches!(
                session.persistence().state(),
                DocumentPersistenceState::Saving { .. }
            ) || session.persistence().has_pending_latest();
            Some((dirty, external_state, composition_active || saving))
        } else {
            None
        };
        if let Some((dirty, external_state, persistence_interaction_active)) = document_state {
            let interaction_active = persistence_interaction_active
                || self.conflict_prompt_sessions.contains(&session_id)
                || self.conflict_reload_requests.contains_key(&session_id);
            match document_change_reconciliation(dirty, external_state, interaction_active) {
                DocumentChangeReconciliation::None => {}
                DocumentChangeReconciliation::Defer => {
                    self.file_watch_deferred_sessions.insert(session_id);
                    self.autosave_tasks.remove(&session_id);
                }
                DocumentChangeReconciliation::Probe => {
                    self.autosave_tasks.remove(&session_id);
                    self.schedule_current_file_watch_probe(session_id, window, cx);
                }
            }
        }
        Self::emit_document_persistence_changed(session_id, cx);
        let autosave_allowed = document_state.is_some_and(|(_, external_state, _)| {
            external_state == ExternalFileState::InSync
                && !self.file_watch_fail_closed_sessions.contains(&session_id)
                && !self
                    .persistence_identity_fail_closed_sessions
                    .contains(&session_id)
        });
        if autosave_allowed {
            self.schedule_debounced_autosave(session_id, window, cx);
        }
        self.schedule_debounced_recovery(session_id, window, cx);
        self.schedule_initial_document_analysis(session_id, cx);
        self.synchronize_window_document_state(window, cx);
        cx.notify();
    }

    fn handle_document_composition_change(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composition_active = self.sessions.get(&session_id).is_some_and(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if session.document().read(cx).composition().is_some()
            )
        });
        if composition_active {
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.analysis_mut().invalidate_debounced_request();
                let _ = session.analysis_mut().invalidate_pending_parse();
            }
            return;
        }
        self.resume_deferred_file_watch_session(session_id, window, cx);
        let dirty_file = self.sessions.get(&session_id).is_some_and(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if session.is_dirty(cx) && !session.persistence().is_untitled()
            )
        });
        if dirty_file {
            self.schedule_debounced_autosave(session_id, window, cx);
        }
        self.schedule_debounced_recovery(session_id, window, cx);
        self.schedule_initial_document_analysis(session_id, cx);
    }

    fn paste_images_or_dispatch_source(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(clipboard) = cx.read_from_clipboard() else {
            self.dispatch_source_paste(session_id, window, cx);
            return;
        };
        if !clipboard_contains_images(&clipboard) {
            self.dispatch_source_paste(session_id, window, cx);
            return;
        }
        self.start_clipboard_image_import(session_id, clipboard, window, cx);
    }

    fn paste_images_or_dispatch_rich(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(clipboard) = cx.read_from_clipboard() else {
            self.dispatch_rich_paste(session_id, window, cx);
            return;
        };
        if !clipboard_contains_images(&clipboard) {
            self.dispatch_rich_paste(session_id, window, cx);
            return;
        }
        self.start_clipboard_image_import(session_id, clipboard, window, cx);
    }

    fn dispatch_source_paste(
        &self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(focus) =
            self.sessions
                .get(&session_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.source_editor().read(cx).focus_handle(cx))
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
        else {
            return;
        };
        focus.dispatch_action(&SourceEditorPaste, window, cx);
    }

    fn dispatch_rich_paste(
        &self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(focus) =
            self.sessions
                .get(&session_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.rich_editor().read(cx).focus_handle(cx))
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
        else {
            return;
        };
        focus.dispatch_action(&RichPaste, window, cx);
    }

    fn start_clipboard_image_import(
        &mut self,
        session_id: DocumentSessionId,
        clipboard: gpui::ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document_path) = self.image_import_document_path(session_id, cx) else {
            self.record_shell_notice(
                String::from("Save the Untitled document before importing image attachments."),
                cx,
            );
            return;
        };
        let Some(naming_generation) = self.image_import_naming_generation.checked_add(1) else {
            self.record_shell_error(
                String::from("Image paste naming generation is exhausted."),
                cx,
            );
            return;
        };
        self.image_import_naming_generation = naming_generation;
        let extracted =
            attachment_requests_from_clipboard(clipboard, &document_path, naming_generation);
        if extracted.requests.is_empty() {
            return;
        }
        let origin = if extracted
            .origins
            .contains(&ImageImportOrigin::ClipboardBitmap)
        {
            ImageImportOrigin::ClipboardBitmap
        } else {
            ImageImportOrigin::ClipboardFile
        };
        self.start_image_import_batch(session_id, extracted.requests, origin, window, cx);
    }

    fn image_import_document_path(
        &self,
        session_id: DocumentSessionId,
        _cx: &Context<Self>,
    ) -> Option<PathBuf> {
        self.sessions
            .get(&session_id)
            .and_then(|session| match &session.load_state {
                DocumentLoadState::Ready { session, .. } => {
                    session.persistence().target().map(Path::to_path_buf)
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            })
            .filter(|path| {
                self.tabs
                    .descriptor(session_id)
                    .and_then(|descriptor| descriptor.canonical_path())
                    == Some(path.as_path())
                    && !path.as_os_str().is_empty()
                    && path.is_absolute()
            })
    }

    fn start_image_import_batch(
        &mut self,
        session_id: DocumentSessionId,
        requests: Vec<AttachmentImportRequest>,
        origin: ImageImportOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if requests.is_empty() {
            return;
        }
        if self.file_operation_active || self.file_operation_sessions.contains(&session_id) {
            self.record_shell_notice(
                String::from("Image import is blocked during a Workspace file operation."),
                cx,
            );
            return;
        }
        let Some((
            ready_generation,
            canonical_path,
            document_identity,
            document_revision,
            selection,
            lane,
        )) = self.sessions.get(&session_id).and_then(|ui_session| {
            let (generation, session) = match &ui_session.load_state {
                DocumentLoadState::Ready {
                    generation,
                    session,
                } => (generation.get(), session.as_ref()),
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                    return None;
                }
            };
            let lane = match ui_session.view_mode() {
                DocumentViewMode::Edit => ImageInsertionLane::Rich,
                DocumentViewMode::Split => ImageInsertionLane::Source,
                DocumentViewMode::Preview => return None,
            };
            if session.editing_mode() != RealFileEditingMode::Editable
                || session.persistence().external_file_state() != ExternalFileState::InSync
                || session.persistence().has_pending_save_work()
                || !matches!(
                    session.persistence().state(),
                    DocumentPersistenceState::Clean | DocumentPersistenceState::Dirty
                )
                || session.document().read(cx).composition().is_some()
                || self.conflict_prompt_sessions.contains(&session_id)
                || self.conflict_reload_requests.contains_key(&session_id)
                || self.file_watch_fail_closed_sessions.contains(&session_id)
                || self
                    .persistence_identity_fail_closed_sessions
                    .contains(&session_id)
            {
                return None;
            }
            let canonical_path = session.persistence().target()?.to_path_buf();
            let snapshot = session.document().read(cx).snapshot();
            let selection = match lane {
                ImageInsertionLane::Rich => session.rich_editor().read(cx).selection(),
                ImageInsertionLane::Source => session.source_editor().read(cx).selection(),
            };
            Some((
                generation,
                canonical_path,
                snapshot.document_identity().clone(),
                snapshot.revision(),
                selection,
                lane,
            ))
        })
        else {
            let message = if self
                .sessions
                .get(&session_id)
                .is_some_and(|session| session.view_mode() == DocumentViewMode::Preview)
            {
                "Preview is read-only. Switch to Edit or Split to insert images."
            } else {
                "Image import is unavailable while the document is read-only, saving, conflicting, inaccessible, deleted on disk, or composing text."
            };
            self.record_shell_notice(String::from(message), cx);
            return;
        };
        if requests
            .iter()
            .any(|request| request.document_path() != canonical_path)
        {
            self.record_shell_error(
                String::from("Image import request path changed before background work started."),
                cx,
            );
            return;
        }
        let item_count = requests.len();
        let ticket = match self
            .image_import_coordinator
            .as_mut()
            .and_then(|coordinator| {
                coordinator
                    .prepare(
                        session_id,
                        ready_generation,
                        canonical_path,
                        document_identity,
                        document_revision,
                        selection,
                        lane,
                        origin,
                        item_count,
                    )
                    .ok()
            }) {
            Some(ticket) => ticket,
            None => {
                self.record_shell_error(
                    String::from("Image import coordinator could not prepare the user action."),
                    cx,
                );
                return;
            }
        };
        self.image_import_progress
            .insert(session_id, (ticket.generation(), item_count));
        self.last_shell_notice = None;
        cx.notify();
        let policy = self.attachment_policy.clone();
        let task = cx
            .background_executor()
            .spawn(async move { ImageImportBatchJob::new(requests, policy).run_blocking() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_image_import_batch(ticket, result, window, cx);
            }) {
                eprintln!("Umark image import completion lost its window: {error}");
            }
        })
        .detach();
    }

    fn observed_image_import_state(
        &self,
        ticket: &ImageImportTicket,
        cx: &Context<Self>,
    ) -> Option<ImageImportObservedState> {
        let ui_session = self.sessions.get(&ticket.session_id())?;
        let (generation, session) = match &ui_session.load_state {
            DocumentLoadState::Ready {
                generation,
                session,
            } => (generation.get(), session.as_ref()),
            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => return None,
        };
        let lane = match ui_session.view_mode() {
            DocumentViewMode::Edit => ImageInsertionLane::Rich,
            DocumentViewMode::Split => ImageInsertionLane::Source,
            DocumentViewMode::Preview => ticket.lane(),
        };
        let snapshot = session.document().read(cx).snapshot();
        let selection = match ticket.lane() {
            ImageInsertionLane::Rich => session.rich_editor().read(cx).selection(),
            ImageInsertionLane::Source => session.source_editor().read(cx).selection(),
        };
        Some(ImageImportObservedState {
            ready_generation: generation,
            canonical_path: session.persistence().target()?.to_path_buf(),
            document_identity: snapshot.document_identity().clone(),
            document_revision: snapshot.revision(),
            selection,
            lane,
            eligible: ui_session.view_mode() != DocumentViewMode::Preview
                && session.editing_mode() == RealFileEditingMode::Editable
                && session.persistence().external_file_state() == ExternalFileState::InSync
                && !session.persistence().has_pending_save_work()
                && matches!(
                    session.persistence().state(),
                    DocumentPersistenceState::Clean | DocumentPersistenceState::Dirty
                )
                && session.document().read(cx).composition().is_none()
                && !self.file_operation_active
                && !self.file_operation_sessions.contains(&ticket.session_id())
                && !self.conflict_prompt_sessions.contains(&ticket.session_id())
                && !self
                    .conflict_reload_requests
                    .contains_key(&ticket.session_id())
                && !self
                    .file_watch_fail_closed_sessions
                    .contains(&ticket.session_id())
                && !self
                    .persistence_identity_fail_closed_sessions
                    .contains(&ticket.session_id()),
        })
    }

    fn accept_image_import_batch(
        &mut self,
        ticket: ImageImportTicket,
        mut result: ImageImportBatchResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .image_import_progress
            .get(&ticket.session_id())
            .is_some_and(|(generation, _)| *generation == ticket.generation())
        {
            self.image_import_progress.remove(&ticket.session_id());
        }
        let observed = self.observed_image_import_state(&ticket, cx);
        let acceptance = self
            .image_import_coordinator
            .as_mut()
            .map_or(ImageImportAcceptance::ForeignCoordinator, |coordinator| {
                coordinator.accept(&ticket, observed.as_ref())
            });
        if acceptance != ImageImportAcceptance::Accepted {
            eprintln!(
                "Umark image import rejected: session={} generation={} origin={:?} acceptance={acceptance:?}",
                ticket.session_id().get(),
                ticket.generation(),
                ticket.origin()
            );
            self.cleanup_rejected_image_import(result, acceptance, window, cx);
            return;
        }
        let failure_messages = result.failure_messages();
        let transaction = match image_import_transaction(&ticket, &result) {
            Ok(Some(transaction)) => transaction,
            Ok(None) => {
                self.report_image_import_result(0, failure_messages, cx);
                return;
            }
            Err(error) => {
                self.cleanup_rejected_image_import(
                    result,
                    ImageImportAcceptance::DocumentChanged,
                    window,
                    cx,
                );
                self.record_shell_error(
                    format!("Image Markdown transaction could not be constructed: {error}"),
                    cx,
                );
                return;
            }
        };
        let selection_after = transaction.selection_after();
        let Some((document, source_editor, rich_editor)) = self
            .sessions
            .get(&ticket.session_id())
            .and_then(|ui_session| match &ui_session.load_state {
                DocumentLoadState::Ready { session, .. } => Some((
                    session.document().clone(),
                    session.source_editor().clone(),
                    session.rich_editor().clone(),
                )),
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            })
        else {
            self.cleanup_rejected_image_import(result, ImageImportAcceptance::Closed, window, cx);
            return;
        };
        if let Err(error) =
            document.update(cx, |document, _| document.apply_transaction(transaction))
        {
            self.cleanup_rejected_image_import(
                result,
                ImageImportAcceptance::DocumentChanged,
                window,
                cx,
            );
            self.record_shell_error(
                format!("Image Markdown transaction failed atomically: {error}"),
                cx,
            );
            return;
        }
        source_editor.update(cx, |editor, cx| {
            editor.sync_with_external_revision(cx);
            editor.set_selection(selection_after, cx);
        });
        let rich_selection_result = rich_editor.update(cx, |editor, cx| {
            editor.sync_with_external_revision(cx);
            editor.set_selection(selection_after, cx)
        });
        if let Err(error) = rich_selection_result {
            self.record_shell_error(
                format!("Rich image insertion selection reconciliation failed: {error}"),
                cx,
            );
        }
        self.handle_committed_document_change(
            ticket.session_id(),
            DocumentEditOrigin::Attachment,
            window,
            cx,
        );
        let success_count = result.success_count();
        self.report_image_import_result(success_count, failure_messages, cx);
        let task = cx
            .background_executor()
            .spawn(async move { result.finalize_after_commit_blocking() });
        cx.spawn_in(window, async move |this, cx| {
            let errors = task.await;
            if errors.is_empty() {
                return;
            }
            if let Err(error) = this.update_in(cx, |this, _, cx| {
                this.record_shell_error(
                    format!(
                        "Image import committed, but Move source finalization failed: {}",
                        errors
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("; ")
                    ),
                    cx,
                );
            }) {
                eprintln!("Umark image Move diagnostic lost its window: {error}");
            }
        })
        .detach();
    }

    fn cleanup_rejected_image_import(
        &mut self,
        mut result: ImageImportBatchResult,
        acceptance: ImageImportAcceptance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = cx
            .background_executor()
            .spawn(async move { result.cleanup_after_rejection_blocking() });
        cx.spawn_in(window, async move |this, cx| {
            let orphans = task.await;
            if let Err(error) = this.update_in(cx, |this, _, cx| {
                if orphans.is_empty() {
                    this.record_shell_notice(
                        format!("Image import was cancelled safely ({acceptance:?})."),
                        cx,
                    );
                } else {
                    this.record_shell_error(
                        format!(
                            "Image import was rejected ({acceptance:?}); exact cleanup left orphan diagnostics: {}",
                            orphans
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join("; ")
                        ),
                        cx,
                    );
                }
            }) {
                eprintln!("Umark image cleanup diagnostic lost its window: {error}");
            }
        })
        .detach();
    }

    fn report_image_import_result(
        &mut self,
        success_count: usize,
        failure_messages: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if failure_messages.is_empty() {
            self.record_shell_notice(format!("Inserted {success_count} image(s)."), cx);
        } else if success_count == 0 {
            self.record_shell_error(
                format!("Image import failed: {}", failure_messages.join("; ")),
                cx,
            );
        } else {
            self.record_shell_notice(
                format!(
                    "Inserted {success_count} image(s); {} item(s) failed: {}",
                    failure_messages.len(),
                    failure_messages.join("; ")
                ),
                cx,
            );
        }
    }

    fn schedule_debounced_autosave(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_operation_sessions.contains(&session_id)
            || self
                .persistence_identity_fail_closed_sessions
                .contains(&session_id)
            || !self.durability.has_session(session_id)
        {
            return;
        }
        let Some(revision) = self.ready_document_revision(session_id, cx) else {
            return;
        };
        let intent = match self
            .durability
            .prepare_debounced_autosave(session_id, revision)
        {
            Ok(Some(intent)) => intent,
            Ok(None) => {
                self.autosave_tasks.remove(&session_id);
                return;
            }
            Err(error) => {
                self.record_shell_error(format!("Autosave could not be scheduled: {error}"), cx);
                return;
            }
        };
        self.autosave_tasks.remove(&session_id);
        let delay = Duration::from_millis(intent.delay_ms());
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.evaluate_autosave_intent(intent, window, cx);
            }) {
                eprintln!("Umark autosave timer could not reach its window: {error}");
            }
        });
        self.autosave_tasks.insert(session_id, task);
    }

    fn schedule_immediate_autosave(
        &mut self,
        session_id: DocumentSessionId,
        trigger: AutosaveTrigger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_operation_sessions.contains(&session_id)
            || self
                .persistence_identity_fail_closed_sessions
                .contains(&session_id)
            || !self.durability.has_session(session_id)
        {
            return;
        }
        let Some(revision) = self.ready_document_revision(session_id, cx) else {
            return;
        };
        let intent = match self
            .durability
            .prepare_immediate_autosave(session_id, revision, trigger)
        {
            Ok(Some(intent)) => intent,
            Ok(None) => return,
            Err(error) => {
                self.record_shell_error(format!("Autosave could not be flushed: {error}"), cx);
                return;
            }
        };
        self.autosave_tasks.remove(&session_id);
        self.evaluate_autosave_intent(intent, window, cx);
    }

    fn evaluate_autosave_intent(
        &mut self,
        intent: umark_workspace::AutosaveIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session_id = intent.ticket().session_id();
        if self
            .persistence_identity_fail_closed_sessions
            .contains(&session_id)
        {
            eprintln!(
                "Umark autosave rejected for identity-fail-closed session {}",
                session_id.get()
            );
            return;
        }
        if self.file_operation_active || self.file_operation_sessions.contains(&session_id) {
            eprintln!(
                "Umark autosave deferred during Workspace file operation: session={}",
                session_id.get()
            );
            return;
        }
        let Some(revision) = self.ready_document_revision(session_id, cx) else {
            return;
        };
        match self.durability.accept_autosave(&intent, revision) {
            AutosaveAcceptance::Accepted { .. } => {
                let disposition =
                    self.sessions
                        .get(&session_id)
                        .map_or(AutosaveDisposition::Pause, |session| {
                            match &session.load_state {
                                DocumentLoadState::Ready { session, .. } => autosave_disposition(
                                    !session.persistence().is_untitled(),
                                    session.is_dirty(cx),
                                    session.document().read(cx).composition().is_some(),
                                    session.persistence().state(),
                                    self.native_termination_review_active,
                                ),
                                DocumentLoadState::Loading(_)
                                | DocumentLoadState::Failed { .. } => AutosaveDisposition::Pause,
                            }
                        });
                if disposition == AutosaveDisposition::StartSave {
                    let _ = self.start_document_save(
                        session_id,
                        None,
                        DocumentSaveOrigin::Autosave,
                        window,
                        cx,
                    );
                } else if disposition == AutosaveDisposition::RearmAfterActiveSave {
                    // The intent was consumed while an older immutable save
                    // candidate was running. Re-arm the latest revision so the
                    // edit cannot remain dirty without another user event.
                    self.schedule_debounced_autosave(session_id, window, cx);
                }
            }
            AutosaveAcceptance::Disabled
            | AutosaveAcceptance::StaleGeneration
            | AutosaveAcceptance::StaleRevision
            | AutosaveAcceptance::Duplicate
            | AutosaveAcceptance::Closed => {}
            AutosaveAcceptance::ForeignCoordinator => self.record_shell_error(
                format!(
                    "A foreign autosave intent reached document session {}.",
                    session_id.get()
                ),
                cx,
            ),
        }
    }

    fn schedule_debounced_recovery(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.durability.has_session(session_id) {
            return;
        }
        self.recovery_debounce_tasks.remove(&session_id);
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(650))
                .await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.prepare_current_recovery_write(session_id, window, cx);
            }) {
                eprintln!("Umark Recovery debounce could not reach its window: {error}");
            }
        });
        self.recovery_debounce_tasks.insert(session_id, task);
    }

    fn prepare_current_recovery_write(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.durability.has_session(session_id) {
            return;
        }
        if self.native_termination_review_active {
            eprintln!(
                "Umark Recovery debounce suppressed during native termination review: session={}",
                session_id.get()
            );
            return;
        }
        let Some((document, source_path, source_revision, dirty)) = self
            .sessions
            .get(&session_id)
            .and_then(|session| match &session.load_state {
                DocumentLoadState::Ready { session, .. } => Some((
                    session.document().clone(),
                    session.persistence().target().map(Path::to_path_buf),
                    session.persistence().file_revision(),
                    session.is_dirty(cx),
                )),
                _ => None,
            })
        else {
            return;
        };
        if !dirty {
            self.schedule_recovery_cleanup_current(session_id, window, cx);
            return;
        }
        let snapshot = match document.read(cx).committed_snapshot() {
            Ok(snapshot) => snapshot,
            Err(umark_document::TransactionError::CompositionInProgress { .. }) => {
                eprintln!(
                    "Umark Recovery deferred for session {} because marked text is active",
                    session_id.get()
                );
                return;
            }
            Err(error) => {
                self.record_shell_error(
                    format!(
                        "Recovery snapshot failed for document session {}: {error}",
                        session_id.get()
                    ),
                    cx,
                );
                return;
            }
        };
        match self.durability.prepare_recovery_write(
            session_id,
            snapshot,
            source_path,
            source_revision,
        ) {
            Ok(preparation) => {
                if let Some(job) = preparation.into_job() {
                    self.spawn_recovery_job(job, window, cx);
                }
            }
            Err(error) => self.record_shell_error(
                format!(
                    "Recovery could not be scheduled for document session {}: {error}",
                    session_id.get()
                ),
                cx,
            ),
        }
    }

    fn ready_document_revision(
        &self,
        session_id: DocumentSessionId,
        cx: &Context<Self>,
    ) -> Option<umark_document::DocumentRevision> {
        self.sessions.get(&session_id).and_then(|session| {
            if let DocumentLoadState::Ready { session, .. } = &session.load_state {
                Some(session.document().read(cx).revision())
            } else {
                None
            }
        })
    }

    fn handle_document_preview_event(
        &mut self,
        session_id: DocumentSessionId,
        generation: PreviewDocumentGeneration,
        event: PreviewEvent,
        cx: &mut Context<Self>,
    ) {
        let current_generation = self
            .sessions
            .get(&session_id)
            .map(UiDocumentSession::preview_generation);
        if current_generation != Some(generation) {
            eprintln!(
                "Umark preview event ignored: session={} event-generation={} current-generation={:?} reason=stale-generation",
                session_id.get(),
                generation.get(),
                current_generation.map(PreviewDocumentGeneration::get)
            );
            return;
        }
        match event {
            PreviewEvent::FocusChanged { focused } => {
                let changed = self.sessions.get_mut(&session_id).is_some_and(|session| {
                    let next = source_focused_after_event(
                        session.source_focused(),
                        DocumentPane::Preview,
                        focused,
                    );
                    session.set_source_focused(next)
                });
                if changed {
                    self.mark_document_view_state_changed(session_id, cx);
                    cx.notify();
                }
            }
            PreviewEvent::VisibleHeadingChanged(heading) => {
                let updated = self.sessions.get_mut(&session_id).is_some_and(|session| {
                    let reveal =
                        heading.and_then(|node| session.analysis().preview_reveal_request(node));
                    session.update_preview_heading(generation, reveal)
                });
                if !updated {
                    self.record_shell_error(
                        format!(
                            "Preview heading generation invariant failed: session={} generation={}",
                            session_id.get(),
                            generation.get()
                        ),
                        cx,
                    );
                }
                self.mark_document_view_state_changed(session_id, cx);
                cx.notify();
            }
            PreviewEvent::ScrollPositionChanged => {
                self.mark_document_view_state_changed(session_id, cx);
            }
            PreviewEvent::LinkActivated(link) => {
                self.handle_document_preview_link(session_id, generation, link, cx);
            }
            PreviewEvent::CopyCodeRequested(_) => {
                self.record_shell_notice(
                    String::from("Code copied to the clipboard without changing the document."),
                    cx,
                );
            }
            PreviewEvent::ImageResourceRequested {
                node_id,
                destination,
            } => {
                let Some(document_path) = self
                    .sessions
                    .get(&session_id)
                    .and_then(|session| session.descriptor.canonical_path().map(Path::to_path_buf))
                else {
                    self.record_shell_notice(
                        String::from(
                            "Relative Preview resources are unavailable until this Untitled document is saved.",
                        ),
                        cx,
                    );
                    return;
                };
                let Some(coordinator) = self.image_load_coordinator.as_mut() else {
                    self.record_shell_error(
                        String::from("Local image coordinator is unavailable."),
                        cx,
                    );
                    return;
                };
                let ticket = match coordinator.prepare(session_id, generation, node_id.get()) {
                    Ok(LocalImageLoadPreparation::Spawn(ticket)) => ticket,
                    Ok(LocalImageLoadPreparation::Coalesced(_)) => return,
                    Err(error) => {
                        self.record_shell_error(
                            format!("Local image request rejected: {error}"),
                            cx,
                        );
                        return;
                    }
                };
                let task = cx
                    .background_executor()
                    .spawn(async move { load_local_image_blocking(&document_path, &destination) });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    if let Err(error) = this.update(cx, move |this, cx| {
                        let current_generation = this
                            .sessions
                            .get(&ticket.session_id())
                            .map(UiDocumentSession::preview_generation);
                        let acceptance = match this.image_load_coordinator.as_mut() {
                            Some(coordinator) => coordinator.accept(&ticket, current_generation),
                            None => return,
                        };
                        match acceptance {
                            LocalImageLoadAcceptance::Accepted => {}
                            LocalImageLoadAcceptance::StaleGeneration
                            | LocalImageLoadAcceptance::Closed => return,
                            LocalImageLoadAcceptance::ForeignCoordinator => {
                                this.record_shell_error(
                                    String::from(
                                        "A local image result came from a foreign coordinator.",
                                    ),
                                    cx,
                                );
                                return;
                            }
                            LocalImageLoadAcceptance::Duplicate => {
                                this.record_shell_error(
                                    String::from(
                                        "A local image result was delivered more than once.",
                                    ),
                                    cx,
                                );
                                return;
                            }
                        }
                        let preview = this.sessions.get(&ticket.session_id()).and_then(|session| {
                            match &session.load_state {
                                DocumentLoadState::Ready { session, .. } => {
                                    Some(session.preview().clone())
                                }
                                _ => None,
                            }
                        });
                        let Some(preview) = preview else {
                            return;
                        };
                        match result {
                            Ok(image) => {
                                let installed = preview.update(cx, |preview, cx| {
                                    preview.set_image_loaded(node_id, image.image(), cx)
                                });
                                if !installed {
                                    this.record_shell_error(
                                        format!(
                                            "Preview image node invariant failed: session={} generation={} node={}",
                                            ticket.session_id().get(),
                                            ticket.preview_generation().get(),
                                            node_id.get()
                                        ),
                                        cx,
                                    );
                                }
                            }
                            Err(error) => {
                                let recorded = preview.update(cx, |preview, cx| {
                                    preview.set_image_failed(node_id, error.to_string(), cx)
                                });
                                if !recorded {
                                    this.record_shell_error(
                                        format!(
                                            "Preview image failure node invariant failed: session={} generation={} node={}",
                                            ticket.session_id().get(),
                                            ticket.preview_generation().get(),
                                            node_id.get()
                                        ),
                                        cx,
                                    );
                                }
                            }
                        }
                        cx.notify();
                    }) {
                        eprintln!("Umark local image completion lost its shell: {error}");
                    }
                })
                .detach();
            }
            PreviewEvent::ImageRevealRequested {
                node_id,
                destination,
            } => {
                self.reveal_preview_image_resource(
                    session_id,
                    generation,
                    node_id.get(),
                    destination,
                    cx,
                );
            }
        }
    }

    fn reveal_preview_image_resource(
        &mut self,
        session_id: DocumentSessionId,
        generation: PreviewDocumentGeneration,
        node_id: u64,
        destination: String,
        cx: &mut Context<Self>,
    ) {
        let Some(document_path) = self.sessions.get(&session_id).and_then(|session| {
            (session.preview_generation() == generation)
                .then(|| session.descriptor.canonical_path().map(Path::to_path_buf))
                .flatten()
        }) else {
            self.record_shell_error(
                String::from("The Preview image source document is no longer current."),
                cx,
            );
            return;
        };
        let request_document_path = document_path.clone();
        let task = cx.background_executor().spawn(async move {
            resolve_local_image_path_blocking(&request_document_path, &destination)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update(cx, move |this, cx| {
                let request_is_current = this.sessions.get(&session_id).is_some_and(|session| {
                    session.preview_generation() == generation
                        && session.descriptor.canonical_path() == Some(document_path.as_path())
                });
                if !request_is_current {
                    eprintln!(
                        "Umark Preview image reveal ignored after source changed: session={} generation={} node={} source={}",
                        session_id.get(),
                        generation.get(),
                        node_id,
                        document_path.display()
                    );
                    return;
                }
                match result {
                    Ok(path) => this.reveal_path_in_finder(&path, cx),
                    Err(error) => this.record_shell_error(
                        format!("Preview image could not be revealed in Finder: {error}"),
                        cx,
                    ),
                }
            }) {
                eprintln!("Umark Preview image reveal completion lost its shell: {error}");
            }
        })
        .detach();
    }

    fn handle_document_preview_link(
        &mut self,
        session_id: DocumentSessionId,
        generation: PreviewDocumentGeneration,
        link: PreviewLink,
        cx: &mut Context<Self>,
    ) {
        if self
            .sessions
            .get(&session_id)
            .is_none_or(|session| session.preview_generation() != generation)
        {
            return;
        }
        match link.kind {
            PreviewLinkKind::InDocumentAnchor => {
                let Some(anchor) = link.destination.strip_prefix('#') else {
                    self.record_shell_error(String::from("Malformed Preview anchor rejected."), cx);
                    return;
                };
                let reveal = self
                    .sessions
                    .get(&session_id)
                    .and_then(|session| session.analysis().reveal_for_anchor(anchor));
                let preview =
                    self.sessions
                        .get(&session_id)
                        .and_then(|session| match &session.load_state {
                            DocumentLoadState::Ready { session, .. } => {
                                Some(session.preview().clone())
                            }
                            _ => None,
                        });
                match (reveal, preview) {
                    (Some(reveal), Some(preview)) => {
                        let revealed = preview
                            .update(cx, |preview, cx| preview.reveal_node(reveal.heading_id, cx));
                        if !revealed {
                            self.record_shell_error(
                                format!(
                                    "Preview anchor mapping invariant failed: session={} generation={} node={}",
                                    session_id.get(),
                                    generation.get(),
                                    reveal.heading_id.get()
                                ),
                                cx,
                            );
                        }
                    }
                    _ => self.record_shell_error(
                        String::from("The in-document Preview anchor was not found."),
                        cx,
                    ),
                }
            }
            PreviewLinkKind::ExternalHttp | PreviewLinkKind::ExternalMail => {
                match umark_macos::external_url::CheckedExternalUrl::parse(&link.destination) {
                    Ok(url) => {
                        cx.open_url(url.as_str());
                        self.record_shell_notice(
                            String::from("External link submitted to the macOS system opener."),
                            cx,
                        );
                    }
                    Err(error) => self
                        .record_shell_error(format!("External Preview link rejected: {error}"), cx),
                }
            }
            PreviewLinkKind::RelativeDocument => {
                let Some(source_canonical_path) = self
                    .sessions
                    .get(&session_id)
                    .and_then(|session| session.descriptor.canonical_path().map(Path::to_path_buf))
                else {
                    self.record_shell_error(
                        String::from(
                            "Relative Markdown navigation requires a file-backed source document.",
                        ),
                        cx,
                    );
                    return;
                };
                self.pending_relative_link_navigation
                    .push_back(PendingRelativeLinkNavigation {
                        source_session_id: session_id,
                        source_preview_generation: generation,
                        source_canonical_path,
                        destination: link.destination,
                    });
                cx.notify();
            }
            PreviewLinkKind::RelativeResource => self.record_shell_error(
                String::from("This relative Preview resource is not a navigable document."),
                cx,
            ),
            PreviewLinkKind::UnsupportedScheme => self.record_shell_error(
                String::from("Unsafe or unsupported Preview link scheme rejected."),
                cx,
            ),
        }
    }

    fn start_pending_relative_link_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_operation_active {
            return;
        }
        let Some(request) = self.pending_relative_link_navigation.pop_front() else {
            return;
        };
        if !self.pending_relative_link_navigation.is_empty() {
            cx.notify();
        }
        let request_is_current =
            self.sessions
                .get(&request.source_session_id)
                .is_some_and(|session| {
                    session.preview_generation() == request.source_preview_generation
                        && session.descriptor.canonical_path()
                            == Some(request.source_canonical_path.as_path())
                });
        if !request_is_current {
            eprintln!(
                "Umark relative link ignored because its source session, generation, or path is stale: session={} generation={} source={}",
                request.source_session_id.get(),
                request.source_preview_generation.get(),
                request.source_canonical_path.display()
            );
            return;
        }
        let source_path = request.source_canonical_path.clone();
        let link = match RelativeMarkdownLink::try_new(request.destination.clone()) {
            Ok(link) => link,
            Err(error) => {
                self.record_shell_error(format!("Relative Markdown link rejected: {error}"), cx);
                return;
            }
        };
        let active_root = self.workspace_ui.root().cloned();
        let task = cx.background_executor().spawn(async move {
            let root = match active_root {
                Some(root) => Ok(root),
                None => source_path
                    .parent()
                    .ok_or_else(|| String::from("The source document has no parent directory."))
                    .and_then(|parent| {
                        WorkspaceRoot::from_path_blocking(parent).map_err(|error| error.to_string())
                    }),
            }?;
            link.resolve_blocking(&root, &source_path)
                .map_err(|error| error.to_string())
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_relative_link_navigation(request, result, window, cx);
            }) {
                eprintln!("Umark relative-link completion lost its window: {error}");
            }
        })
        .detach();
    }

    fn accept_relative_link_navigation(
        &mut self,
        request: PendingRelativeLinkNavigation,
        result: Result<ResolvedRelativeMarkdownLink, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request_is_current =
            self.sessions
                .get(&request.source_session_id)
                .is_some_and(|session| {
                    session.preview_generation() == request.source_preview_generation
                        && session.descriptor.canonical_path()
                            == Some(request.source_canonical_path.as_path())
                });
        if !request_is_current {
            eprintln!(
                "Umark relative-link completion ignored after source changed: session={} generation={} source={}",
                request.source_session_id.get(),
                request.source_preview_generation.get(),
                request.source_canonical_path.display()
            );
            self.record_shell_notice(
                String::from(
                    "Relative link navigation was cancelled because the source document moved; activate the link again.",
                ),
                cx,
            );
            return;
        }
        let resolved = match result {
            Ok(resolved) => resolved,
            Err(error) => {
                self.record_shell_error(
                    format!("Relative Markdown link could not open: {error}"),
                    cx,
                );
                return;
            }
        };
        let canonical_path = resolved.canonical_path().to_path_buf();
        let fragment = resolved.fragment().map(str::to_owned);
        let Some(intent_generation) = self.next_document_intent_generation(cx) else {
            return;
        };
        self.open_prepared_document(
            PreparedDocumentPath {
                display_path: canonical_path.clone(),
                canonical_path: canonical_path.clone(),
            },
            DocumentOpenIntent::User(intent_generation),
            window,
            cx,
        );
        let Some(target_session_id) = self
            .tabs
            .descriptor_for_canonical_path(&canonical_path)
            .map(|descriptor| descriptor.id)
        else {
            self.record_shell_error(
                String::from("Relative Markdown target did not produce an open document tab."),
                cx,
            );
            return;
        };
        if let Some(fragment) = fragment {
            self.pending_relative_link_anchors
                .insert(target_session_id, fragment);
            self.reveal_pending_relative_link_anchor(target_session_id, cx);
        }
    }

    fn reveal_pending_relative_link_anchor(
        &mut self,
        session_id: DocumentSessionId,
        cx: &mut Context<Self>,
    ) {
        let Some(anchor) = self.pending_relative_link_anchors.get(&session_id).cloned() else {
            return;
        };
        let Some((reveal, ready)) = self.sessions.get(&session_id).and_then(|session| {
            session.analysis().current_render_document()?;
            let reveal = session.analysis().reveal_for_anchor(&anchor);
            let ready = match &session.load_state {
                DocumentLoadState::Ready { session, .. } => {
                    Some((session.source_editor().clone(), session.preview().clone()))
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            }?;
            Some((reveal, ready))
        }) else {
            return;
        };
        self.pending_relative_link_anchors.remove(&session_id);
        let Some(reveal) = reveal else {
            self.record_shell_notice(
                format!("Opened the linked Markdown file, but heading #{anchor} was not found."),
                cx,
            );
            return;
        };
        let (editor, preview) = ready;
        editor.update(cx, |editor, cx| {
            editor.set_selection(
                Selection::collapsed_at(reveal.source_span.start(), AnchorBias::After),
                cx,
            );
            editor.reveal_offset(reveal.source_span.start().get(), cx);
        });
        let revealed = preview.update(cx, |preview, cx| preview.reveal_node(reveal.heading_id, cx));
        if !revealed {
            self.record_shell_error(
                format!(
                    "Relative Markdown heading mapping failed for document session {}.",
                    session_id.get()
                ),
                cx,
            );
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
                self.source_surfaces.remove(&session_id);
                self.pending_relative_link_anchors.remove(&session_id);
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
        let previous = self.tabs.active();
        match self.tabs.activate(id) {
            Ok(()) => {
                if let Some(previous) = previous.filter(|previous| *previous != id) {
                    self.schedule_immediate_autosave(
                        previous,
                        AutosaveTrigger::TabSwitch,
                        window,
                        cx,
                    );
                    self.recovery_debounce_tasks.remove(&previous);
                    self.prepare_current_recovery_write(previous, window, cx);
                }
                self.show_product_surface();
                self.reveal_active_document(cx);
                self.focus_active_document(window, cx);
                self.mark_tab_state_changed(cx);
                self.synchronize_window_document_state(window, cx);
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
        if !self.sessions.contains_key(&id) {
            return;
        }
        cx.defer_in(window, move |this, window, cx| {
            if this.should_preserve_transient_focus(window) || this.tabs.active() != Some(id) {
                return;
            }
            let focus_target = this.sessions.get(&id).map(|session| {
                document_focus_target(session.view_mode(), session.source_focused())
            });
            match focus_target {
                Some(DocumentFocusTarget::Rich) => {
                    if let Some(rich) =
                        this.sessions
                            .get(&id)
                            .and_then(|session| match &session.load_state {
                                DocumentLoadState::Ready { session, .. } => {
                                    Some(session.rich_editor().clone())
                                }
                                DocumentLoadState::Loading(_)
                                | DocumentLoadState::Failed { .. } => None,
                            })
                    {
                        rich.update(cx, |editor, cx| editor.focus(window, cx));
                    }
                }
                Some(DocumentFocusTarget::Source) => {
                    if let Some(surface) = this.source_surfaces.get(&id).cloned() {
                        surface.update(cx, |surface, cx| surface.focus_editor(window, cx));
                    }
                }
                Some(DocumentFocusTarget::Preview) => {
                    if let Some(preview) = this.sessions.get(&id).and_then(|session| match &session
                        .load_state
                    {
                        DocumentLoadState::Ready { session, .. } => Some(session.preview().clone()),
                        _ => None,
                    }) {
                        cx.focus_view(&preview, window);
                    }
                }
                None => {}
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
            .and_then(|tab| tab.canonical_path().map(Path::to_path_buf))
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

    fn save_as_panel_active(&self) -> bool {
        self.save_as_interaction
            .is_some_and(|interaction| interaction.phase == SaveAsInteractionPhase::Panel)
    }

    fn save_as_interaction_is(
        &self,
        ticket: SaveAsInteractionTicket,
        phase: SaveAsInteractionPhase,
    ) -> bool {
        self.save_as_interaction
            .is_some_and(|interaction| interaction.ticket == ticket && interaction.phase == phase)
    }

    fn begin_save_as_interaction(
        &mut self,
        session_id: DocumentSessionId,
        conflict_queue_policy: SaveAsConflictQueuePolicy,
        cx: &mut Context<Self>,
    ) -> Option<SaveAsInteractionTicket> {
        if self.native_termination_review_active {
            self.record_shell_notice(
                String::from(
                    "Save As was blocked while macOS application termination is being reviewed.",
                ),
                cx,
            );
            return None;
        }
        if self.save_as_interaction.is_some() {
            self.record_shell_notice(
                String::from("Another Save As interaction is already in progress."),
                cx,
            );
            return None;
        }
        let Some(generation) = self.save_as_interaction_generation.checked_add(1) else {
            self.record_shell_error(
                String::from("Save As interaction generation is exhausted."),
                cx,
            );
            return None;
        };
        self.save_as_interaction_generation = generation;
        let ticket = SaveAsInteractionTicket {
            session_id,
            generation,
            conflict_queue_policy,
        };
        self.save_as_interaction = Some(SaveAsInteraction {
            ticket,
            phase: SaveAsInteractionPhase::Panel,
        });
        eprintln!(
            "Umark Save As: opened panel interaction generation {generation} for session {}",
            session_id.get()
        );
        cx.notify();
        Some(ticket)
    }

    fn transition_save_as_to_inspection(&mut self, ticket: SaveAsInteractionTicket) -> bool {
        let Some(interaction) = self.save_as_interaction.as_mut() else {
            return false;
        };
        if interaction.ticket != ticket || interaction.phase != SaveAsInteractionPhase::Panel {
            return false;
        }
        interaction.phase = SaveAsInteractionPhase::InspectingTarget;
        true
    }

    fn finish_save_as_interaction(&mut self, ticket: SaveAsInteractionTicket) -> bool {
        if !self
            .save_as_interaction
            .is_some_and(|interaction| interaction.ticket == ticket)
        {
            return false;
        }
        self.save_as_interaction = None;
        eprintln!(
            "Umark Save As: finished interaction generation {} for session {}",
            ticket.generation,
            ticket.session_id.get()
        );
        true
    }

    fn requeue_conflict_save_as(&mut self, ticket: SaveAsInteractionTicket) {
        if ticket.conflict_queue_policy == SaveAsConflictQueuePolicy::AdvanceAfterPanel {
            self.deferred_conflict_sessions.insert(ticket.session_id);
        }
    }

    fn abort_close_guard_save_as(&mut self, ticket: SaveAsInteractionTicket) {
        if ticket.conflict_queue_policy == SaveAsConflictQueuePolicy::CloseGuard
            && self.close_save_waiting == Some(ticket.session_id)
        {
            self.abort_pending_close();
        }
    }

    fn advance_deferred_conflicts_after_save_as_panel(
        &mut self,
        ticket: SaveAsInteractionTicket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.native_termination_review_active {
            return;
        }
        if ticket.conflict_queue_policy == SaveAsConflictQueuePolicy::AdvanceAfterPanel
            || !self.deferred_conflict_sessions.is_empty()
        {
            self.advance_deferred_conflict_queue(window, cx);
        }
    }

    fn save_document_action(
        &mut self,
        _: &SaveDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tabs.active() else {
            return;
        };
        self.save_document_by_id(id, window, cx);
    }

    fn save_document_by_id(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_operation_active {
            self.record_shell_notice(
                String::from("Wait for the active Workspace file operation before saving."),
                cx,
            );
            return;
        }
        let requires_save_as = self.sessions.get(&id).is_some_and(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. } if session.persistence().is_untitled()
            )
        });
        let requires_external_resolution = self.sessions.get(&id).is_some_and(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if session.persistence().external_file_state() != ExternalFileState::InSync
            )
        });
        if requires_external_resolution {
            self.show_save_conflict_prompt(id, window, cx);
        } else if requires_save_as {
            self.prompt_for_save_as(id, SaveAsConflictQueuePolicy::Independent, window, cx);
        } else {
            let _ = self.start_document_save(id, None, DocumentSaveOrigin::User, window, cx);
        }
    }

    fn save_document_as_action(
        &mut self,
        _: &SaveDocumentAs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tabs.active() else {
            return;
        };
        self.save_document_as_by_id(id, window, cx);
    }

    fn save_document_as_by_id(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_operation_active {
            self.record_shell_notice(
                String::from("Wait for the active Workspace file operation before Save As."),
                cx,
            );
            return;
        }
        self.prompt_for_save_as(id, SaveAsConflictQueuePolicy::Independent, window, cx);
    }

    fn prompt_for_save_as(
        &mut self,
        id: DocumentSessionId,
        conflict_queue_policy: SaveAsConflictQueuePolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(descriptor) = self.tabs.descriptor(id) else {
            self.record_shell_error(String::from("Save As target tab no longer exists."), cx);
            if conflict_queue_policy == SaveAsConflictQueuePolicy::AdvanceAfterPanel {
                self.advance_deferred_conflict_queue(window, cx);
            }
            return;
        };
        if !matches!(
            self.sessions.get(&id).map(|session| &session.load_state),
            Some(DocumentLoadState::Ready { .. })
        ) {
            self.record_shell_error(String::from("Only a ready document can be saved."), cx);
            if conflict_queue_policy == SaveAsConflictQueuePolicy::AdvanceAfterPanel {
                self.advance_deferred_conflict_queue(window, cx);
            }
            return;
        }
        if self.sessions.get(&id).is_some_and(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if matches!(
                        session.persistence().state(),
                        DocumentPersistenceState::Saving { .. }
                    )
            )
        }) {
            self.record_shell_notice(
                String::from("Wait for the active save before choosing another Save As target."),
                cx,
            );
            if conflict_queue_policy == SaveAsConflictQueuePolicy::AdvanceAfterPanel {
                self.advance_deferred_conflict_queue(window, cx);
            }
            return;
        }
        let default_directory = descriptor
            .path()
            .and_then(Path::parent)
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let suggested_name = descriptor
            .path()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .map_or_else(
                || format!("{}.md", descriptor.title.to_string_lossy()),
                str::to_owned,
            );
        let Some(ticket) = self.begin_save_as_interaction(id, conflict_queue_policy, cx) else {
            if conflict_queue_policy == SaveAsConflictQueuePolicy::AdvanceAfterPanel {
                self.deferred_conflict_sessions.insert(id);
            }
            return;
        };
        let receiver = cx.prompt_for_new_path(&default_directory, Some(&suggested_name));
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            if let Err(update_error) = this.update_in(cx, |this, window, cx| {
                if !this.save_as_interaction_is(ticket, SaveAsInteractionPhase::Panel) {
                    eprintln!(
                        "Umark Save As: ignored stale panel completion generation {} for session {}",
                        ticket.generation,
                        ticket.session_id.get()
                    );
                    return;
                }
                match result {
                    Ok(Ok(Some(path))) => {
                        if this.native_termination_review_active {
                            this.finish_save_as_interaction(ticket);
                            this.requeue_conflict_save_as(ticket);
                            this.abort_close_guard_save_as(ticket);
                            this.record_shell_notice(
                                String::from(
                                    "Save As selection was not written because application termination review had begun.",
                                ),
                                cx,
                            );
                        } else if this.transition_save_as_to_inspection(ticket) {
                            this.inspect_save_as_target(ticket, path, window, cx);
                        }
                    }
                    Ok(Ok(None)) => {
                        this.finish_save_as_interaction(ticket);
                        this.requeue_conflict_save_as(ticket);
                        this.abort_close_guard_save_as(ticket);
                    }
                    Ok(Err(error)) => {
                        this.finish_save_as_interaction(ticket);
                        this.requeue_conflict_save_as(ticket);
                        this.abort_close_guard_save_as(ticket);
                        this.record_shell_error(format!("Save As panel failed: {error}"), cx);
                    }
                    Err(error) => {
                        this.finish_save_as_interaction(ticket);
                        this.requeue_conflict_save_as(ticket);
                        this.abort_close_guard_save_as(ticket);
                        this.record_shell_error(
                            format!("Save As panel was canceled internally: {error}"),
                            cx,
                        );
                    }
                }
                this.advance_deferred_conflicts_after_save_as_panel(ticket, window, cx);
                cx.notify();
            }) {
                eprintln!(
                    "Umark Save As panel completion could not reach its window: {update_error}"
                );
            }
        })
        .detach();
    }

    fn inspect_save_as_target(
        &mut self,
        ticket: SaveAsInteractionTicket,
        selected_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = cx
            .background_executor()
            .spawn(async move { prepare_save_as_target(selected_path) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_save_as_target_inspection(ticket, result, window, cx);
            }) {
                eprintln!("Umark Save As inspection could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn accept_save_as_target_inspection(
        &mut self,
        ticket: SaveAsInteractionTicket,
        result: Result<PreparedSaveAsTarget, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.save_as_interaction_is(ticket, SaveAsInteractionPhase::InspectingTarget) {
            eprintln!(
                "Umark Save As: ignored stale target inspection generation {} for session {}",
                ticket.generation,
                ticket.session_id.get()
            );
            return;
        }
        if self.native_termination_review_active {
            self.finish_save_as_interaction(ticket);
            self.requeue_conflict_save_as(ticket);
            self.abort_close_guard_save_as(ticket);
            self.record_shell_notice(
                String::from(
                    "Save As target inspection completed after termination review began; no write was started.",
                ),
                cx,
            );
            return;
        }

        let started = match result {
            Ok(target) => {
                if let Some(existing) = self
                    .tabs
                    .descriptor_for_canonical_path(&target.canonical_path)
                    && existing.id != ticket.session_id
                {
                    self.record_shell_error(
                        format!(
                            "Save As target is already open in tab {}: {}",
                            existing.id.get(),
                            target.canonical_path.display()
                        ),
                        cx,
                    );
                    false
                } else if let Some(existing) = self.save_targets.owner(&target.canonical_path)
                    && existing != ticket.session_id
                {
                    self.record_shell_error(
                        format!(
                            "Save As target is reserved by document session {}: {}",
                            existing.get(),
                            target.canonical_path.display()
                        ),
                        cx,
                    );
                    false
                } else {
                    self.start_document_save(
                        ticket.session_id,
                        Some(target),
                        DocumentSaveOrigin::SaveAsInteraction(ticket),
                        window,
                        cx,
                    )
                }
            }
            Err(message) => {
                self.record_shell_error(message, cx);
                false
            }
        };
        self.finish_save_as_interaction(ticket);
        if !started {
            self.requeue_conflict_save_as(ticket);
            self.abort_close_guard_save_as(ticket);
        }
        if !self.native_termination_review_active && !self.deferred_conflict_sessions.is_empty() {
            self.advance_deferred_conflict_queue(window, cx);
        }
        cx.notify();
    }

    fn start_document_save(
        &mut self,
        id: DocumentSessionId,
        save_as: Option<PreparedSaveAsTarget>,
        origin: DocumentSaveOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.file_operation_active || self.file_operation_sessions.contains(&id) {
            self.record_shell_notice(
                String::from("Save was blocked during a Workspace file operation."),
                cx,
            );
            return false;
        }
        if save_as.is_none() && self.persistence_identity_fail_closed_sessions.contains(&id) {
            self.record_shell_notice(
                String::from(
                    "Saving to this path is disabled because its filesystem identity is no longer trusted. Use Save As to choose a verified target.",
                ),
                cx,
            );
            return false;
        }
        if !self.durability.has_session(id) {
            self.record_shell_error(
                String::from("Saving is disabled because crash Recovery storage is unavailable."),
                cx,
            );
            return false;
        }
        if self.native_termination_review_active && !origin.is_native_termination_coordinator() {
            self.record_shell_notice(
                String::from(
                    "Save was blocked while macOS application termination is being reviewed.",
                ),
                cx,
            );
            return false;
        }
        if let DocumentSaveOrigin::SaveAsInteraction(ticket) = origin
            && !self.save_as_interaction_is(ticket, SaveAsInteractionPhase::InspectingTarget)
        {
            self.record_shell_error(
                String::from("A stale Save As interaction attempted to start a write."),
                cx,
            );
            return false;
        }
        if save_as.is_some()
            && self.sessions.get(&id).is_some_and(|session| {
                matches!(
                    &session.load_state,
                    DocumentLoadState::Ready { session, .. }
                        if matches!(
                            session.persistence().state(),
                            DocumentPersistenceState::Saving { .. }
                        )
                )
            })
        {
            self.record_shell_notice(
                String::from("A Save As target cannot change while another save is active."),
                cx,
            );
            return false;
        }
        let Some(document) = self.sessions.get(&id).and_then(|session| {
            if let DocumentLoadState::Ready { session, .. } = &session.load_state {
                Some(session.document().clone())
            } else {
                None
            }
        }) else {
            self.record_shell_error(String::from("Only a ready document can be saved."), cx);
            return false;
        };
        let save_pair = document.update(cx, |document, _| document.snapshot_for_save());
        let (snapshot, save_point) = match save_pair {
            Ok(pair) => pair,
            Err(error) => {
                self.record_shell_error(
                    format!("Save is blocked until the active text composition finishes: {error}"),
                    cx,
                );
                return false;
            }
        };

        let introduced_stage = save_as.is_some();
        if let Some(target) = save_as {
            if let Some(existing) = self.save_targets.owner(&target.canonical_path)
                && existing != id
            {
                self.record_shell_error(
                    format!(
                        "Save target is already reserved by document session {}: {}",
                        existing.get(),
                        target.canonical_path.display()
                    ),
                    cx,
                );
                return false;
            }
            if let Err(existing) = self.save_targets.reserve(id, target) {
                self.record_shell_error(
                    format!(
                        "Save target reservation raced with document session {}.",
                        existing.get()
                    ),
                    cx,
                );
                return false;
            }
        }
        let staged_target = self.save_targets.staged(id);

        let Some(DocumentLoadState::Ready { session, .. }) = self
            .sessions
            .get_mut(&id)
            .map(|session| &mut session.load_state)
        else {
            self.record_shell_error(String::from("Document became unavailable before save."), cx);
            return false;
        };
        let preparation = match staged_target {
            Some(target) => session.persistence_mut().prepare_save_to(
                snapshot,
                save_point,
                target.canonical_path,
                target.precondition,
            ),
            None => session.persistence_mut().prepare_save(snapshot, save_point),
        };
        match preparation {
            Ok(SavePreparation::Spawn(job)) => {
                Self::emit_document_persistence_changed(id, cx);
                self.spawn_save_job(job, window, cx);
            }
            Ok(SavePreparation::PendingLatest { .. }) => {
                Self::emit_document_persistence_changed(id, cx);
                self.last_shell_notice = Some(String::from(
                    "The latest edit is queued behind the active save.",
                ));
            }
            Err(error) => {
                if introduced_stage {
                    self.release_save_target_reservation(id);
                }
                self.record_shell_error(format!("Save could not be prepared: {error}"), cx);
                return false;
            }
        }
        self.synchronize_window_document_state(window, cx);
        cx.notify();
        true
    }

    fn spawn_save_job(&mut self, job: SaveJob, window: &mut Window, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move { job.run() });
        cx.spawn_in(window, async move |this, cx| {
            let completion = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_save_completion(completion, window, cx);
            }) {
                eprintln!("Umark save completion could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn spawn_recovery_job(
        &mut self,
        job: umark_workspace::RecoveryJob,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let task = cx.background_executor().spawn(async move { job.run() });
        cx.spawn_in(window, async move |this, cx| {
            let completion = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                let accepted = this.durability.accept_recovery(completion);
                let session_id = accepted.session_id;
                let completion_failed = accepted.error.is_some();
                if let Some(message) = accepted.error {
                    this.record_shell_error(
                        format!(
                            "Recovery failed for document session {}: {message}",
                            session_id.get()
                        ),
                        cx,
                    );
                }
                if let Some(follow_up) = accepted.follow_up {
                    this.spawn_recovery_job(follow_up, window, cx);
                } else if this.closing_recovery_sessions.contains(&session_id)
                    && !this.native_termination_review_active
                    && let Some(message) = this.finish_closing_recovery_session(session_id)
                    && !completion_failed
                {
                    this.record_shell_error(message, cx);
                }
            }) {
                eprintln!("Umark Recovery completion could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn accept_save_completion(
        &mut self,
        completion: SaveCompletion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = completion.ticket().session_id();
        let acceptance = {
            let Some(DocumentLoadState::Ready { session, .. }) = self
                .sessions
                .get_mut(&id)
                .map(|session| &mut session.load_state)
            else {
                eprintln!(
                    "Umark save completion rejected because session {} is no longer ready",
                    id.get()
                );
                return;
            };
            session.persistence_mut().accept(completion)
        };

        let (completion, follow_up) = match acceptance {
            SaveAcceptance::Accepted {
                completion,
                follow_up,
            } => (completion, follow_up),
            other => {
                match other {
                    SaveAcceptance::StaleGeneration => eprintln!(
                        "Umark save completion rejected as stale for session {}",
                        id.get()
                    ),
                    SaveAcceptance::ForeignCoordinator => self.record_shell_error(
                        format!("A foreign save completion reached session {}.", id.get()),
                        cx,
                    ),
                    SaveAcceptance::Duplicate => self.record_shell_error(
                        format!("A duplicate save completion reached session {}.", id.get()),
                        cx,
                    ),
                    SaveAcceptance::Closed => eprintln!(
                        "Umark save completion rejected for closed session {}",
                        id.get()
                    ),
                    SaveAcceptance::Accepted { .. } => {
                        self.record_shell_error(
                            format!(
                                "Save acceptance classification failed for session {}.",
                                id.get()
                            ),
                            cx,
                        );
                    }
                }
                return;
            }
        };
        Self::emit_document_persistence_changed(id, cx);

        let target = completion.target().to_path_buf();
        let succeeded = completion.result().is_ok();
        let committed = completion.committed_revision().is_some();
        if let Some(committed_revision) = completion.committed_revision()
            && let Err(error) = self.self_save_registry.record_successful_save(
                &target,
                committed_revision,
                completion.ticket().generation(),
                Instant::now(),
            )
        {
            self.record_shell_error(
                format!("Exact self-save watcher evidence could not be recorded: {error}"),
                cx,
            );
        }
        let completion_error = completion.error();

        if succeeded {
            let document = self.sessions.get(&id).and_then(|session| {
                if let DocumentLoadState::Ready { session, .. } = &session.load_state {
                    Some(session.document().clone())
                } else {
                    None
                }
            });
            let Some(document) = document else {
                self.abort_pending_close_for(id);
                self.record_shell_error(
                    format!("Saved session {} lost its document entity.", id.get()),
                    cx,
                );
                return;
            };
            if let Err(error) = document.update(cx, |document, _| {
                document.acknowledge_saved(completion.save_point())
            }) {
                self.abort_pending_close_for(id);
                self.record_shell_error(
                    format!("Saved bytes could not be acknowledged exactly: {error}"),
                    cx,
                );
                return;
            }
        }

        let staged_save_as = self
            .save_targets
            .staged(id)
            .as_ref()
            .filter(|staged| staged.canonical_path == target)
            .cloned();
        if committed && let Some(staged) = staged_save_as {
            let previous_view_identity = self.document_view_identity(id);
            let previous_canonical_path = self
                .tabs
                .descriptor(id)
                .and_then(|descriptor| descriptor.canonical_path().map(Path::to_path_buf));
            match self
                .tabs
                .retarget_file(id, staged.display_path, target.clone())
            {
                Ok(()) => {
                    if let (Some(descriptor), Some(session)) = (
                        self.tabs.descriptor(id).cloned(),
                        self.sessions.get_mut(&id),
                    ) {
                        session.descriptor = descriptor;
                    }
                    if previous_canonical_path.as_deref() != Some(target.as_path()) {
                        self.invalidate_path_sensitive_preview_resources(id, cx);
                    }
                    if let Some(PersistedDocumentViewIdentity::Recovery { recovery_id }) =
                        previous_view_identity
                    {
                        self.document_view_state_touched.insert(
                            PersistedDocumentViewIdentity::Recovery {
                                recovery_id: recovery_id.clone(),
                            },
                        );
                        if let Ok(recovery_id) = RecoveryId::from_hex(&recovery_id) {
                            self.pending_recovery_document_view_restores
                                .remove(&recovery_id);
                        }
                    }
                    self.mark_document_view_state_changed(id, cx);
                    self.mark_tab_state_changed(cx);
                    self.file_watch_probes.remove(&id);
                    self.file_watch_deferred_sessions.remove(&id);
                    self.persistence_identity_fail_closed_sessions.remove(&id);
                    self.file_watch_fail_closed_sessions.remove(&id);
                    self.reconfigure_file_watching(window, cx);
                    if self
                        .workspace_ui
                        .root()
                        .is_some_and(|root| root.contains(&target))
                    {
                        self.refresh_workspace(window, cx);
                    }
                    self.release_save_target_reservation(id);
                }
                Err(error) => self.record_shell_error(
                    format!(
                        "Saved bytes committed, but the tab path could not be retargeted: {error}"
                    ),
                    cx,
                ),
            }
        }

        let (dirty, composition_active) =
            if let Some(DocumentLoadState::Ready { session, .. }) = self
                .sessions
                .get_mut(&id)
                .map(|session| &mut session.load_state)
            {
                let dirty = session.synchronize_document_dirty(cx);
                let composition_active = session
                    .document()
                    .read_with(cx, |document, _| document.composition().is_some());
                (dirty, composition_active)
            } else {
                (false, false)
            };

        if let Some(error) = completion_error {
            if !committed {
                self.release_save_target_reservation(id);
            }
            self.abort_pending_close_for(id);
            match error.as_ref() {
                DocumentSaveError::Conflict { .. } => {
                    self.record_shell_error(
                        String::from(
                            "The file changed on disk. Local text was preserved and not overwritten.",
                        ),
                        cx,
                    );
                    if self.native_termination_review_active {
                        self.deferred_conflict_sessions.insert(id);
                    } else if self.pending_close_batch.is_none() && !self.close_prompt_active {
                        self.show_save_conflict_prompt(id, window, cx);
                    }
                }
                DocumentSaveError::CommittedButDirectorySyncFailed { .. } => {
                    self.record_shell_error(
                        format!(
                            "The new bytes are visible, but directory durability is uncertain: {error}"
                        ),
                        cx,
                    );
                }
                _ => self.record_shell_error(
                    format!("Save failed; in-memory text was preserved: {error}"),
                    cx,
                ),
            }
        } else {
            self.last_shell_error = None;
            self.last_shell_notice = None;
        }

        let has_follow_up = follow_up.is_some();
        if let Some(job) = follow_up {
            self.spawn_save_job(*job, window, cx);
        }
        if self.file_watch_deferred_sessions.contains(&id) && !has_follow_up {
            self.resume_deferred_file_watch_session(id, window, cx);
        }
        if succeeded && !has_follow_up && !dirty {
            self.schedule_recovery_cleanup_current(id, window, cx);
        }
        let reschedule = persistence_reschedule_after_completion(
            succeeded,
            has_follow_up,
            dirty,
            composition_active,
        );
        if reschedule.recovery {
            // The just-committed file revision is now the Recovery
            // precondition for still-dirty latest text. A terminal follow-up
            // failure must also rewrite Recovery against the last successful
            // disk revision. Save As similarly turns pathless Recovery metadata
            // into path-associated metadata without changing its session slot.
            self.schedule_debounced_recovery(id, window, cx);
        }
        if reschedule.autosave
            && !self.file_watch_fail_closed_sessions.contains(&id)
            && !self.persistence_identity_fail_closed_sessions.contains(&id)
        {
            self.schedule_debounced_autosave(id, window, cx);
        }
        if succeeded && !has_follow_up && self.close_save_waiting == Some(id) {
            self.close_save_waiting = None;
            if !dirty && !composition_active {
                self.approve_current_close_session(id, window, cx);
            }
            self.continue_pending_close(window, cx);
        }
        Self::emit_document_persistence_changed(id, cx);
        self.synchronize_window_document_state(window, cx);
        cx.notify();
    }

    fn schedule_recovery_cleanup_current(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.durability.has_session(session_id) {
            return;
        }
        match self.durability.prepare_recovery_cleanup(session_id) {
            Ok(preparation) => {
                if let Some(job) = preparation.into_job() {
                    self.spawn_recovery_job(job, window, cx);
                }
            }
            Err(error) => self.record_shell_error(
                format!(
                    "Recovery cleanup could not be prepared for document session {}: {error}",
                    session_id.get()
                ),
                cx,
            ),
        }
    }

    fn begin_closing_recovery_session(
        &mut self,
        session_id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.durability.has_session(session_id) {
            let safe_unregistered_close = self.sessions.get(&session_id).is_some_and(|session| {
                matches!(
                    &session.load_state,
                    DocumentLoadState::Ready { session, .. }
                        if matches!(
                            session.editing_mode(),
                            RealFileEditingMode::ReadOnlySafeTerminationUnavailable
                                | RealFileEditingMode::ReadOnlyFileWatchingUnavailable
                        )
                            && !session.is_dirty(cx)
                            && !session.persistence().is_untitled()
                )
            });
            if safe_unregistered_close {
                return true;
            }
            self.record_shell_error(
                format!(
                    "Tab close refused an unregistered durability lane for document session {}.",
                    session_id.get()
                ),
                cx,
            );
            return false;
        }
        match self.durability.prepare_recovery_cleanup(session_id) {
            Ok(umark_workspace::RecoveryPreparation::NoRecord) => {
                self.durability.close_session(session_id);
                true
            }
            Ok(umark_workspace::RecoveryPreparation::Spawn(job)) => {
                self.closing_recovery_sessions.insert(session_id);
                self.spawn_recovery_job(job, window, cx);
                true
            }
            Ok(umark_workspace::RecoveryPreparation::PendingLatest { .. }) => {
                self.closing_recovery_sessions.insert(session_id);
                true
            }
            Err(error) => {
                self.record_shell_error(
                    format!(
                        "Tab close could not revision-guard Recovery for document session {}: {error}",
                        session_id.get()
                    ),
                    cx,
                );
                false
            }
        }
    }

    fn finish_closing_recovery_session(&mut self, session_id: DocumentSessionId) -> Option<String> {
        match self.durability.recovery_status(
            session_id,
            None,
            NativeTerminationRecoveryIntent::EnsureDurable,
        ) {
            RecoveryStatus::Pending => None,
            RecoveryStatus::Complete { .. } => {
                self.closing_recovery_sessions.remove(&session_id);
                self.durability.close_session(session_id);
                None
            }
            RecoveryStatus::Failed(message) => Some(format!(
                "Closed document session {} retained Recovery because cleanup failed: {message}",
                session_id.get()
            )),
        }
    }

    fn finish_terminal_closing_recovery_sessions(&mut self, cx: &mut Context<Self>) {
        let session_ids = self
            .closing_recovery_sessions
            .iter()
            .copied()
            .collect::<Vec<_>>();
        for session_id in session_ids {
            if let Some(message) = self.finish_closing_recovery_session(session_id) {
                self.record_shell_error(message, cx);
            }
        }
    }

    fn show_save_conflict_prompt(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.conflict_prompt_sessions.contains(&id) {
            self.file_watch_deferred_sessions.insert(id);
            return;
        }
        if self.native_termination_review_active
            || self.file_operation_active
            || self.save_as_panel_active()
            || !self.conflict_prompt_sessions.is_empty()
        {
            self.deferred_conflict_sessions.insert(id);
            return;
        }
        self.deferred_conflict_sessions.remove(&id);
        if !self.conflict_prompt_sessions.insert(id) {
            return;
        }
        let title = self
            .tabs
            .descriptor(id)
            .map(|descriptor| descriptor.title.to_string_lossy().into_owned())
            .unwrap_or_else(|| String::from("this document"));
        let Some(prompt_evidence) = self.external_conflict_prompt_evidence(id, cx) else {
            self.conflict_prompt_sessions.remove(&id);
            self.record_shell_error(
                String::from("External-file prompt lost its Ready document evidence."),
                cx,
            );
            return;
        };
        let external_state = prompt_evidence.external_state;
        let prompt = match external_state {
            ExternalFileState::ChangedOnDisk { .. } | ExternalFileState::InSync => window.prompt(
                PromptLevel::Warning,
                &format!("{title} changed on disk"),
                Some(
                    "Umark did not overwrite the disk file. Reload discards local changes; Keep Local preserves them while Save and Autosave remain paused.",
                ),
                &["Reload from Disk", "Keep Local", "Save As", "Cancel"],
                cx,
            ),
            ExternalFileState::DeletedOnDisk => window.prompt(
                PromptLevel::Warning,
                &format!("{title} was deleted on disk"),
                Some(
                    "Umark kept the in-memory document. Recreate writes it back only after this explicit choice; Autosave will not recreate a deleted file.",
                ),
                &["Recreate", "Save As", "Close", "Cancel"],
                cx,
            ),
            ExternalFileState::Inaccessible => window.prompt(
                PromptLevel::Warning,
                &format!("{title} cannot be accessed"),
                Some(
                    "Umark could not safely inspect the file. Local content is retained and automatic saving is paused.",
                ),
                &["Save As", "Close", "Cancel"],
                cx,
            ),
        };
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.conflict_prompt_sessions.remove(&id);
                let deferred_reconciliation =
                    this.file_watch_deferred_sessions.remove(&id);
                let current_evidence = this.external_conflict_prompt_evidence(id, cx);
                if external_conflict_prompt_disposition(
                    &prompt_evidence,
                    current_evidence.as_ref(),
                    deferred_reconciliation,
                ) == ExternalConflictPromptDisposition::ReconcileExactState
                {
                    this.record_shell_notice(
                        String::from(
                            "The document or disk evidence changed while the conflict prompt was open. The stale choice was ignored and exact disk reconciliation was restarted.",
                        ),
                        cx,
                    );
                    if !this.schedule_current_file_watch_probe(id, window, cx)
                        && current_evidence.is_some()
                    {
                        this.show_save_conflict_prompt(id, window, cx);
                    }
                    this.advance_deferred_conflict_queue(window, cx);
                    return;
                }
                let starts_save_as = match (external_state, answer) {
                    (ExternalFileState::ChangedOnDisk { .. } | ExternalFileState::InSync, Ok(0)) => {
                        this.reload_conflicted_document(id, window, cx);
                        false
                    }
                    (ExternalFileState::ChangedOnDisk { .. } | ExternalFileState::InSync, Ok(1)) => {
                        this.record_shell_notice(
                            String::from(
                                "Local changes remain in memory. Save and Autosave remain paused until Reload or Save As resolves the disk conflict.",
                            ),
                            cx,
                        );
                        false
                    }
                    (ExternalFileState::ChangedOnDisk { .. } | ExternalFileState::InSync, Ok(2))
                    | (ExternalFileState::DeletedOnDisk, Ok(1))
                    | (ExternalFileState::Inaccessible, Ok(0)) => {
                        this.prompt_for_save_as(
                            id,
                            SaveAsConflictQueuePolicy::AdvanceAfterPanel,
                            window,
                            cx,
                        );
                        true
                    }
                    (ExternalFileState::DeletedOnDisk, Ok(0)) => {
                        this.recreate_deleted_document(id, window, cx);
                        false
                    }
                    (ExternalFileState::DeletedOnDisk, Ok(2))
                    | (ExternalFileState::Inaccessible, Ok(1)) => {
                        this.close_tab(id, window, cx);
                        false
                    }
                    (ExternalFileState::ChangedOnDisk { .. } | ExternalFileState::InSync, Ok(3))
                    | (ExternalFileState::DeletedOnDisk, Ok(3))
                    | (ExternalFileState::Inaccessible, Ok(2)) => false,
                    (_, Ok(other)) => {
                        this.record_shell_error(
                            format!("External-file prompt returned unexpected choice {other}."),
                            cx,
                        );
                        false
                    }
                    (_, Err(error)) => {
                        this.record_shell_error(
                            format!("External-file prompt failed: {error}"),
                            cx,
                        );
                        false
                    }
                };
                if !starts_save_as {
                    this.advance_deferred_conflict_queue(window, cx);
                }
            }) {
                eprintln!("Umark conflict prompt could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn external_conflict_prompt_evidence(
        &self,
        id: DocumentSessionId,
        cx: &Context<Self>,
    ) -> Option<ExternalConflictPromptEvidence> {
        self.sessions.get(&id).and_then(|ui_session| {
            let DocumentLoadState::Ready {
                generation,
                session,
            } = &ui_session.load_state
            else {
                return None;
            };
            let canonical_path = session.persistence().target()?.to_path_buf();
            let snapshot = session.document().read(cx).snapshot();
            Some(ExternalConflictPromptEvidence {
                ready_generation: generation.get(),
                canonical_path,
                document_identity: snapshot.document_identity().clone(),
                document_revision: snapshot.revision(),
                file_revision: session.persistence().file_revision(),
                external_state: session.persistence().external_file_state(),
                dirty: session.is_dirty(cx),
                composition_active: session.document().read(cx).composition().is_some(),
                saving: matches!(
                    session.persistence().state(),
                    DocumentPersistenceState::Saving { .. }
                ) || session.persistence().has_pending_latest(),
            })
        })
    }

    fn recreate_deleted_document(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.tabs.descriptor(id).and_then(|descriptor| {
            Some(PreparedSaveAsTarget {
                display_path: descriptor.path()?.to_path_buf(),
                canonical_path: descriptor.canonical_path()?.to_path_buf(),
                precondition: SavePrecondition::Missing,
            })
        });
        let Some(target) = target else {
            self.record_shell_error(
                String::from("Deleted-file recreation lost its exact target identity."),
                cx,
            );
            return;
        };
        if !self.start_document_save(id, Some(target), DocumentSaveOrigin::User, window, cx) {
            self.record_shell_error(
                String::from("Deleted-file recreation could not start safely."),
                cx,
            );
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
        self.begin_close_batch(std::iter::once(id).collect(), window, cx);
    }

    fn force_close_tab(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let closed_view_identity = self.document_view_identity(id);
        let was_ready = matches!(
            self.sessions.get(&id).map(|session| &session.load_state),
            Some(DocumentLoadState::Ready { .. })
        );
        if was_ready && !self.begin_closing_recovery_session(id, window, cx) {
            return;
        }
        match self.tabs.close(id) {
            Ok(closed) => {
                if let Some(identity) = closed_view_identity {
                    if let Ok(Some(recovery_id)) = identity.parsed_recovery_id() {
                        self.pending_recovery_document_view_restores
                            .remove(&recovery_id);
                    }
                    self.document_view_state_touched.insert(identity);
                }
                if !was_ready {
                    self.durability.close_session(id);
                }
                if let Some(canonical_path) = closed.canonical_path().map(Path::to_path_buf) {
                    self.record_document_close_intents(std::iter::once(canonical_path), cx);
                }
                if let Some(coordinator) = self.load_coordinator.as_mut() {
                    coordinator.close(id);
                }
                if let Some(mut session) = self.sessions.remove(&id) {
                    session.close();
                }
                self.pending_document_view_restores.remove(&id);
                self.pending_outline_heading_restores.remove(&id);
                if self
                    .pending_rich_link_edit
                    .as_ref()
                    .is_some_and(|request| request.session_id == id)
                {
                    self.pending_rich_link_edit = None;
                    self.rich_link_error = None;
                }
                self.pending_relative_link_anchors.remove(&id);
                self.autosave_tasks.remove(&id);
                self.recovery_debounce_tasks.remove(&id);
                self.source_surfaces.remove(&id);
                self.session_subscriptions.remove(&id);
                self.conflict_prompt_sessions.remove(&id);
                self.deferred_conflict_sessions.remove(&id);
                self.conflict_reload_requests.remove(&id);
                self.file_watch_probes.remove(&id);
                self.file_watch_deferred_sessions.remove(&id);
                self.file_watch_fail_closed_sessions.remove(&id);
                self.persistence_identity_fail_closed_sessions.remove(&id);
                if let Some(path) = closed.canonical_path()
                    && let Err(error) = self.self_save_registry.remove(path)
                {
                    eprintln!(
                        "Umark file-watch could not discard closed-path save evidence: {error}"
                    );
                }
                if self
                    .save_as_interaction
                    .is_some_and(|interaction| interaction.ticket.session_id == id)
                {
                    self.save_as_interaction = None;
                    eprintln!(
                        "Umark Save As: cancelled interaction because session {} closed",
                        id.get()
                    );
                }
                self.release_save_target_reservation(id);
                self.reconfigure_file_watching(window, cx);
                if let Some(coordinator) = self.image_load_coordinator.as_mut() {
                    coordinator.close(id);
                }
                if let Some(coordinator) = self.image_import_coordinator.as_mut() {
                    coordinator.close_session(id);
                }
                self.image_import_progress.remove(&id);
                self.reveal_active_document(cx);
                self.focus_active_document(window, cx);
                self.mark_tab_state_changed(cx);
                Self::emit_document_persistence_changed(id, cx);
                self.synchronize_window_document_state(window, cx);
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
        if self.tabs.descriptor(id).is_none() {
            self.record_shell_error(String::from("Close Others target no longer exists."), cx);
            return;
        }
        let ids = self
            .tabs
            .tabs()
            .iter()
            .filter_map(|tab| (tab.id != id).then_some(tab.id))
            .collect();
        self.begin_close_batch(ids, window, cx);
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
        let Some(index) = self.tabs.tabs().iter().position(|tab| tab.id == id) else {
            self.record_shell_error(String::from("Close Right target no longer exists."), cx);
            return;
        };
        let ids = self
            .tabs
            .tabs()
            .iter()
            .skip(index.saturating_add(1))
            .map(|tab| tab.id)
            .collect();
        self.begin_close_batch(ids, window, cx);
    }

    fn begin_close_batch(
        &mut self,
        sessions: VecDeque<DocumentSessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_operation_active {
            self.record_shell_notice(
                String::from("Wait for the active Workspace file operation before closing tabs."),
                cx,
            );
            return;
        }
        if sessions
            .iter()
            .any(|id| self.file_operation_sessions.contains(id))
        {
            self.record_shell_notice(
                String::from("Wait for the active workspace file operation before closing tabs."),
                cx,
            );
            return;
        }
        if self.native_termination_review_active {
            self.record_shell_notice(
                String::from(
                    "Tab closing is blocked while macOS application termination is being reviewed.",
                ),
                cx,
            );
            return;
        }
        if self.save_as_interaction.is_some() {
            self.record_shell_notice(
                String::from("Finish the active Save As interaction before closing tabs."),
                cx,
            );
            return;
        }
        if self.pending_close_batch.is_some() || self.close_prompt_active {
            self.record_shell_notice(
                String::from("A document close decision is already in progress."),
                cx,
            );
            return;
        }
        self.pending_close_batch = Some(PendingCloseBatch { sessions });
        self.continue_pending_close(window, cx);
    }

    fn continue_pending_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_prompt_active || self.close_save_waiting.is_some() {
            return;
        }
        loop {
            let Some(id) = self
                .pending_close_batch
                .as_ref()
                .and_then(|batch| batch.sessions.front().copied())
            else {
                self.finish_pending_close();
                return;
            };
            if self.tabs.descriptor(id).is_none() {
                if let Some(batch) = self.pending_close_batch.as_mut() {
                    batch.sessions.pop_front();
                }
                continue;
            }
            let (dirty, saving, composition_active) =
                self.sessions
                    .get(&id)
                    .map_or((false, false, false), |session| {
                        if let DocumentLoadState::Ready { session, .. } = &session.load_state {
                            (
                                session.document().read(cx).is_dirty(),
                                matches!(
                                    session.persistence().state(),
                                    DocumentPersistenceState::Saving { .. }
                                ),
                                session
                                    .document()
                                    .read_with(cx, |document, _| document.composition().is_some()),
                            )
                        } else {
                            (false, false, false)
                        }
                    });
            if saving {
                self.close_save_waiting = Some(id);
                return;
            }
            if !dirty && !composition_active {
                self.approve_current_close_session(id, window, cx);
                continue;
            }
            self.prompt_to_close_dirty_document(id, window, cx);
            return;
        }
    }

    fn prompt_to_close_dirty_document(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_prompt_active {
            return;
        }
        self.close_prompt_active = true;
        let title = self
            .tabs
            .descriptor(id)
            .map(|descriptor| descriptor.title.to_string_lossy().into_owned())
            .unwrap_or_else(|| String::from("this document"));
        let composition_active = self.sessions.get(&id).is_some_and(|session| {
            if let DocumentLoadState::Ready { session, .. } = &session.load_state {
                session
                    .document()
                    .read_with(cx, |document, _| document.composition().is_some())
            } else {
                false
            }
        });
        let detail = if composition_active {
            "This document contains uncommitted input-method marked text. Save cannot proceed until composition finishes; Don't Save explicitly discards it."
        } else {
            "Your unsaved changes will be lost if you don't save them."
        };
        let prompt = window.prompt(
            PromptLevel::Warning,
            &format!("Save changes to {title}?"),
            Some(detail),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.close_prompt_active = false;
                match answer {
                    Ok(0) => {
                        this.close_save_waiting = Some(id);
                        let requires_save_as = this.sessions.get(&id).is_some_and(|session| {
                            matches!(
                                &session.load_state,
                                DocumentLoadState::Ready { session, .. }
                                    if session.persistence().is_untitled()
                            )
                        });
                        if requires_save_as {
                            this.prompt_for_save_as(
                                id,
                                SaveAsConflictQueuePolicy::CloseGuard,
                                window,
                                cx,
                            );
                            if !this.save_as_interaction.is_some_and(|interaction| {
                                interaction.ticket.session_id == id
                                    && interaction.ticket.conflict_queue_policy
                                        == SaveAsConflictQueuePolicy::CloseGuard
                            }) {
                                this.abort_pending_close();
                            }
                        } else if !this.start_document_save(
                            id,
                            None,
                            DocumentSaveOrigin::CloseGuard,
                            window,
                            cx,
                        ) {
                            this.close_save_waiting = None;
                            this.abort_pending_close();
                        }
                    }
                    Ok(1) => {
                        this.approve_current_close_session(id, window, cx);
                        this.continue_pending_close(window, cx);
                    }
                    Ok(2) => this.abort_pending_close(),
                    Ok(other) => {
                        this.abort_pending_close();
                        this.record_shell_error(
                            format!("Close prompt returned unexpected choice {other}."),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.abort_pending_close();
                        this.record_shell_error(format!("Close prompt failed: {error}"), cx);
                    }
                }
            }) {
                eprintln!("Umark close prompt could not reach its window: {error}");
            }
        })
        .detach();
    }

    fn approve_current_close_session(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_operation_sessions.contains(&id) {
            self.abort_pending_close();
            self.record_shell_error(
                format!(
                    "Document session {} could not close while its Workspace path operation is active.",
                    id.get()
                ),
                cx,
            );
            return;
        }
        if let Some(batch) = self.pending_close_batch.as_mut()
            && batch.sessions.front().copied() == Some(id)
        {
            batch.sessions.pop_front();
        }
        self.force_close_tab(id, window, cx);
    }

    fn finish_pending_close(&mut self) {
        if self.pending_close_batch.take().is_none() {
            return;
        }
        self.close_prompt_active = false;
        self.close_save_waiting = None;
    }

    fn abort_pending_close(&mut self) {
        self.pending_close_batch = None;
        self.close_prompt_active = false;
        self.close_save_waiting = None;
    }

    fn abort_pending_close_for(&mut self, id: DocumentSessionId) {
        let related = save_failure_blocks_pending_close(
            self.close_save_waiting,
            self.pending_close_batch
                .as_ref()
                .and_then(|batch| batch.sessions.front().copied()),
            id,
        );
        if related {
            self.abort_pending_close();
        }
    }

    fn release_save_target_reservation(&mut self, id: DocumentSessionId) {
        self.save_targets.release(id);
    }

    fn request_native_termination(&mut self, cx: &mut Context<Self>) {
        eprintln!(
            "Umark termination: scheduling NSApplication terminate: for the next AppKit run-loop turn"
        );
        if let Err(error) = umark_macos::termination::request_native_application_termination() {
            self.record_shell_error(
                format!("Native application termination request failed: {error}"),
                cx,
            );
        }
    }

    fn quit_action(&mut self, _: &QuitUmark, _: &mut Window, cx: &mut Context<Self>) {
        self.request_native_termination(cx);
    }

    #[cfg(debug_assertions)]
    fn request_native_termination_action(
        &mut self,
        _: &RequestNativeTermination,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_native_termination(cx);
    }

    /// Routes main-window close through the same cancellable native termination
    /// pipeline used by menu, keyboard, Dock, and Apple Event requests.
    #[must_use]
    pub fn window_should_close(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        self.request_native_termination(cx);
        false
    }

    fn next_tab_action(&mut self, _: &NextTab, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.tabs.active();
        if self.tabs.activate_next().is_some() {
            if let Some(previous) = previous.filter(|id| Some(*id) != self.tabs.active()) {
                self.schedule_immediate_autosave(previous, AutosaveTrigger::TabSwitch, window, cx);
                self.recovery_debounce_tasks.remove(&previous);
                self.prepare_current_recovery_write(previous, window, cx);
            }
            self.show_product_surface();
            self.reveal_active_document(cx);
            self.focus_active_document(window, cx);
            self.mark_tab_state_changed(cx);
            self.synchronize_window_document_state(window, cx);
            cx.notify();
        }
    }

    fn previous_tab_action(
        &mut self,
        _: &PreviousTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.tabs.active();
        if self.tabs.activate_previous().is_some() {
            if let Some(previous) = previous.filter(|id| Some(*id) != self.tabs.active()) {
                self.schedule_immediate_autosave(previous, AutosaveTrigger::TabSwitch, window, cx);
                self.recovery_debounce_tasks.remove(&previous);
                self.prepare_current_recovery_write(previous, window, cx);
            }
            self.show_product_surface();
            self.reveal_active_document(cx);
            self.focus_active_document(window, cx);
            self.mark_tab_state_changed(cx);
            self.synchronize_window_document_state(window, cx);
            cx.notify();
        }
    }

    fn new_workspace_markdown_file_action(
        &mut self,
        _: &NewWorkspaceMarkdownFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, parent)) = self.workspace_creation_context(cx) else {
            return;
        };
        let Some(generation) = self.begin_file_operation(cx) else {
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { WorkspaceDirectoryPreflightJob::new(root, parent).run() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                match result {
                    Ok(authorization) => this.prompt_for_workspace_markdown_file(
                        generation,
                        authorization,
                        window,
                        cx,
                    ),
                    Err(error) => {
                        this.reject_workspace_file_operation_preflight(
                            generation,
                            &[],
                            "New Markdown File",
                            error,
                            window,
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark New Markdown File preflight lost its window: {error}");
            }
        })
        .detach();
    }

    fn prompt_for_workspace_markdown_file(
        &mut self,
        generation: u64,
        authorization: WorkspaceDirectoryAuthorization,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial_parent = authorization.path().to_path_buf();
        let receiver = cx.prompt_for_new_path(&initial_parent, Some("Untitled.md"));
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                match result {
                    Ok(Ok(Some(path))) => {
                        if path.parent() != Some(initial_parent.as_path()) {
                            this.finish_file_operation(generation, &[], window, cx);
                            this.record_shell_error(
                                String::from(
                                    "Create the Markdown file in the preflighted Workspace directory; start the action again after selecting another directory.",
                                ),
                                cx,
                            );
                            return;
                        }
                        let Some(name) = path.file_name().map(OsString::from) else {
                            this.finish_file_operation(generation, &[], window, cx);
                            this.record_shell_error(
                                String::from("New Markdown File requires a filename."),
                                cx,
                            );
                            return;
                        };
                        let requested_name = (name.as_os_str() != "Untitled.md").then_some(name);
                        this.spawn_workspace_file_operation(
                            generation,
                            WorkspaceFileOperationJob::new_markdown_file(
                                authorization,
                                requested_name,
                            ),
                            Vec::new(),
                            window,
                            cx,
                        );
                    }
                    Ok(Ok(None)) => this.finish_file_operation(generation, &[], window, cx),
                    Ok(Err(error)) => {
                        this.finish_file_operation(generation, &[], window, cx);
                        this.record_shell_error(
                            format!("New Markdown File panel failed: {error}"),
                            cx,
                        );
                    }
                    Err(error) => {
                        this.finish_file_operation(generation, &[], window, cx);
                        this.record_shell_error(
                            format!("New Markdown File panel was canceled internally: {error}"),
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark New Markdown File panel lost its window: {error}");
            }
        })
        .detach();
    }

    fn new_workspace_folder_action(
        &mut self,
        _: &NewWorkspaceFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, parent)) = self.workspace_creation_context(cx) else {
            return;
        };
        let Some(generation) = self.begin_file_operation(cx) else {
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { WorkspaceDirectoryPreflightJob::new(root, parent).run() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                match result {
                    Ok(authorization) => this.prompt_for_new_workspace_folder_entry(
                        generation,
                        authorization,
                        window,
                        cx,
                    ),
                    Err(error) => {
                        this.reject_workspace_file_operation_preflight(
                            generation,
                            &[],
                            "New Folder",
                            error,
                            window,
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark New Folder preflight lost its window: {error}");
            }
        })
        .detach();
    }

    fn prompt_for_new_workspace_folder_entry(
        &mut self,
        generation: u64,
        authorization: WorkspaceDirectoryAuthorization,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial_parent = authorization.path().to_path_buf();
        let receiver = cx.prompt_for_new_path(&initial_parent, Some("New Folder"));
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                match result {
                    Ok(Ok(Some(path))) => {
                        if path.parent() != Some(initial_parent.as_path()) {
                            this.finish_file_operation(generation, &[], window, cx);
                            this.record_shell_error(
                                String::from(
                                    "Create the folder in the preflighted Workspace directory; start the action again after selecting another directory.",
                                ),
                                cx,
                            );
                            return;
                        }
                        let Some(name) = path.file_name().map(OsString::from) else {
                            this.finish_file_operation(generation, &[], window, cx);
                            this.record_shell_error(
                                String::from("New Folder requires a folder name."),
                                cx,
                            );
                            return;
                        };
                        this.spawn_workspace_file_operation(
                            generation,
                            WorkspaceFileOperationJob::new_folder(authorization, name),
                            Vec::new(),
                            window,
                            cx,
                        );
                    }
                    Ok(Ok(None)) => this.finish_file_operation(generation, &[], window, cx),
                    Ok(Err(error)) => {
                        this.finish_file_operation(generation, &[], window, cx);
                        this.record_shell_error(format!("New Folder panel failed: {error}"), cx);
                    }
                    Err(error) => {
                        this.finish_file_operation(generation, &[], window, cx);
                        this.record_shell_error(
                            format!("New Folder panel was canceled internally: {error}"),
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark New Folder panel lost its window: {error}");
            }
        })
        .detach();
    }

    fn rename_workspace_entry_action(
        &mut self,
        _: &RenameWorkspaceEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, source)) = self.selected_workspace_operation_source(cx) else {
            return;
        };
        let Some(generation) = self.begin_file_operation(cx) else {
            return;
        };
        let affected = self.session_ids_at_or_below(&source);
        self.suspend_sessions_for_file_operation(&affected);
        let task = cx
            .background_executor()
            .spawn(async move { WorkspaceSourcePreflightJob::new(root, source).run() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                match result {
                    Ok(authorization) => this.prompt_for_workspace_rename(
                        generation,
                        authorization,
                        affected,
                        window,
                        cx,
                    ),
                    Err(error) => {
                        this.reject_workspace_file_operation_preflight(
                            generation,
                            &affected,
                            "Rename source",
                            error,
                            window,
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark Rename source preflight lost its window: {error}");
            }
        })
        .detach();
    }

    fn prompt_for_workspace_rename(
        &mut self,
        generation: u64,
        authorization: WorkspaceSourceAuthorization,
        affected: Vec<DocumentSessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = authorization.path().to_path_buf();
        let Some(parent) = source.parent().map(Path::to_path_buf) else {
            self.finish_file_operation(generation, &affected, window, cx);
            self.record_shell_error(
                String::from("The Workspace root cannot be renamed here."),
                cx,
            );
            return;
        };
        let suggested_name = lossless_rename_prompt_default(&source);
        if source.file_name().is_some() && suggested_name.is_none() {
            self.record_shell_notice(
                String::from(
                    "This filename is not valid UTF-8, so Rename cannot prefill a lossy replacement. Enter the new name explicitly or cancel.",
                ),
                cx,
            );
        }
        let receiver = cx.prompt_for_new_path(&parent, suggested_name.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                match result {
                    Ok(Ok(Some(path))) => {
                        if path.parent() != Some(parent.as_path()) {
                            this.finish_file_operation(generation, &affected, window, cx);
                            this.record_shell_error(
                                String::from(
                                    "Rename keeps the item in its current directory; use Move for another directory.",
                                ),
                                cx,
                            );
                            return;
                        }
                        let Some(name) = path.file_name().map(OsString::from) else {
                            this.finish_file_operation(generation, &affected, window, cx);
                            this.record_shell_error(String::from("Rename requires a filename."), cx);
                            return;
                        };
                        let destination = parent.join(&name);
                        let plans = match this.prepare_file_operation_retargets(
                            &source,
                            &destination,
                        ) {
                            Ok(plans) => plans,
                            Err(message) => {
                                this.finish_file_operation(generation, &affected, window, cx);
                                this.record_shell_error(message, cx);
                                return;
                            }
                        };
                        this.spawn_workspace_file_operation(
                            generation,
                            WorkspaceFileOperationJob::rename(authorization, name),
                            plans,
                            window,
                            cx,
                        );
                    }
                    Ok(Ok(None)) => {
                        this.finish_file_operation(generation, &affected, window, cx)
                    }
                    Ok(Err(error)) => {
                        this.finish_file_operation(generation, &affected, window, cx);
                        this.record_shell_error(format!("Rename panel failed: {error}"), cx);
                    }
                    Err(error) => {
                        this.finish_file_operation(generation, &affected, window, cx);
                        this.record_shell_error(
                            format!("Rename panel was canceled internally: {error}"),
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark Rename panel lost its window: {error}");
            }
        })
        .detach();
    }

    fn move_workspace_entry_action(
        &mut self,
        _: &MoveWorkspaceEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((root, source)) = self.selected_workspace_operation_source(cx) else {
            return;
        };
        let Some(generation) = self.begin_file_operation(cx) else {
            return;
        };
        let affected = self.session_ids_at_or_below(&source);
        self.suspend_sessions_for_file_operation(&affected);
        let task = cx
            .background_executor()
            .spawn(async move { WorkspaceSourcePreflightJob::new(root, source).run() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                match result {
                    Ok(authorization) => this.prompt_for_workspace_move(
                        generation,
                        authorization,
                        affected,
                        window,
                        cx,
                    ),
                    Err(error) => {
                        this.reject_workspace_file_operation_preflight(
                            generation,
                            &affected,
                            "Move source",
                            error,
                            window,
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark Move source preflight lost its window: {error}");
            }
        })
        .detach();
    }

    fn prompt_for_workspace_move(
        &mut self,
        generation: u64,
        source_authorization: WorkspaceSourceAuthorization,
        affected: Vec<DocumentSessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Move to Workspace Folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        let Some(destination_directory) = paths.into_iter().next() else {
                            this.finish_file_operation(generation, &affected, window, cx);
                            return;
                        };
                        this.preflight_workspace_move_destination(
                            generation,
                            source_authorization,
                            destination_directory,
                            affected,
                            window,
                            cx,
                        );
                    }
                    Ok(Ok(None)) => this.finish_file_operation(generation, &affected, window, cx),
                    Ok(Err(error)) => {
                        this.finish_file_operation(generation, &affected, window, cx);
                        this.record_shell_error(format!("Move panel failed: {error}"), cx);
                    }
                    Err(error) => {
                        this.finish_file_operation(generation, &affected, window, cx);
                        this.record_shell_error(
                            format!("Move panel was canceled internally: {error}"),
                            cx,
                        );
                    }
                }
            }) {
                eprintln!("Umark Move panel lost its window: {error}");
            }
        })
        .detach();
    }

    fn preflight_workspace_move_destination(
        &mut self,
        generation: u64,
        source_authorization: WorkspaceSourceAuthorization,
        destination_directory: PathBuf,
        affected: Vec<DocumentSessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = source_authorization.workspace_root().clone();
        let task = cx.background_executor().spawn(async move {
            WorkspaceDirectoryPreflightJob::new(root, destination_directory).run()
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                if !this.file_operation_is_current(generation) {
                    return;
                }
                let destination_authorization = match result {
                    Ok(authorization) => authorization,
                    Err(error) => {
                        this.reject_workspace_file_operation_preflight(
                            generation,
                            &affected,
                            "Move destination",
                            error,
                            window,
                            cx,
                        );
                        return;
                    }
                };
                let source = source_authorization.path().to_path_buf();
                let Some(file_name) = source.file_name() else {
                    this.finish_file_operation(generation, &affected, window, cx);
                    this.record_shell_error(
                        String::from("The Workspace root cannot be moved here."),
                        cx,
                    );
                    return;
                };
                let destination = destination_authorization.path().join(file_name);
                let plans = match this.prepare_file_operation_retargets(&source, &destination) {
                    Ok(plans) => plans,
                    Err(message) => {
                        this.finish_file_operation(generation, &affected, window, cx);
                        this.record_shell_error(message, cx);
                        return;
                    }
                };
                let job = match WorkspaceFileOperationJob::move_to_directory(
                    source_authorization,
                    destination_authorization,
                ) {
                    Ok(job) => job,
                    Err(error) => {
                        this.finish_file_operation(generation, &affected, window, cx);
                        this.record_shell_error(format!("Move authorization failed: {error}"), cx);
                        return;
                    }
                };
                this.spawn_workspace_file_operation(generation, job, plans, window, cx);
            }) {
                eprintln!("Umark Move destination preflight lost its window: {error}");
            }
        })
        .detach();
    }

    fn workspace_creation_context(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(WorkspaceRoot, PathBuf)> {
        let root = self.workspace_ui.root().cloned();
        let Some(root) = root else {
            self.record_shell_error(
                String::from("Open a Workspace before creating files or folders."),
                cx,
            );
            return None;
        };
        let parent = self
            .workspace_ui
            .selected_id()
            .and_then(|id| self.workspace_ui.node(id))
            .and_then(|node| match node.kind {
                WorkspaceEntryKind::Directory => Some(node.path.clone()),
                _ => node.path.parent().map(Path::to_path_buf),
            })
            .unwrap_or_else(|| root.canonical_path().to_path_buf());
        Some((root, parent))
    }

    fn selected_workspace_operation_source(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(WorkspaceRoot, PathBuf)> {
        let Some(root) = self.workspace_ui.root().cloned() else {
            self.record_shell_error(String::from("No Workspace is open."), cx);
            return None;
        };
        let Some(source) = self.workspace_ui.selected_path().map(Path::to_path_buf) else {
            self.record_shell_error(String::from("Select a Workspace entry first."), cx);
            return None;
        };
        if source == root.canonical_path() {
            self.record_shell_error(
                String::from("The Workspace root cannot be renamed or moved by this action."),
                cx,
            );
            return None;
        }
        Some((root, source))
    }

    fn select_workspace_tree_context_identity(
        &mut self,
        identity: &WorkspaceTreeContextIdentity,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.workspace_ui.root() != Some(&identity.root) {
            self.record_shell_error(
                String::from(
                    "This file-tree menu belongs to an earlier Workspace. Reopen the menu on the current tree.",
                ),
                cx,
            );
            return false;
        }
        let current_kind = self
            .workspace_ui
            .tree()
            .and_then(|tree| tree.node_for_path(&identity.path))
            .map(|node| node.kind);
        if current_kind != Some(identity.kind) {
            self.record_shell_error(
                format!(
                    "This file-tree menu is stale because {:?} is no longer the same tree entry. Reopen the menu before continuing.",
                    identity.path
                ),
                cx,
            );
            return false;
        }
        if let Err(error) = self.workspace_ui.select_path(&identity.path) {
            self.record_shell_error(
                format!("This file-tree menu is stale and was not applied: {error}"),
                cx,
            );
            return false;
        }
        true
    }

    fn prepare_file_operation_retargets(
        &self,
        source: &Path,
        destination: &Path,
    ) -> Result<Vec<FileOperationRetarget>, String> {
        let affected = self
            .tabs
            .tabs()
            .iter()
            .filter_map(|descriptor| {
                let canonical = descriptor.canonical_path()?;
                let display = descriptor.path()?;
                let new_display = retarget_path_prefix(display, source, destination);
                let new_canonical = retarget_path_prefix(canonical, source, destination);
                if new_display.is_none() && new_canonical.is_none() {
                    return None;
                }
                let new_canonical_path = new_canonical.unwrap_or_else(|| canonical.to_path_buf());
                let new_path = new_display.unwrap_or_else(|| new_canonical_path.clone());
                Some((
                    descriptor,
                    canonical.to_path_buf(),
                    new_path,
                    new_canonical_path,
                ))
            })
            .collect::<Vec<_>>();
        let affected_ids = affected
            .iter()
            .map(|(descriptor, _, _, _)| descriptor.id)
            .collect::<HashSet<_>>();
        let mut planned_targets = HashSet::new();
        let mut plans = Vec::with_capacity(affected.len());
        for (descriptor, old_canonical_path, new_path, new_canonical_path) in affected {
            let ready = self
                .sessions
                .get(&descriptor.id)
                .ok_or_else(|| {
                    format!(
                        "Open document session {} is unavailable for the file operation.",
                        descriptor.id.get()
                    )
                })
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Ok(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => Err(
                        format!(
                            "Wait until document session {} finishes loading before renaming or moving its path.",
                            descriptor.id.get()
                        ),
                    ),
                })?;
            ready
                .persistence()
                .preflight_file_operation_retarget()
                .map_err(|error| {
                    format!(
                        "Resolve saving or external-file state before renaming or moving this entry: {error}"
                    )
                })?;
            if !planned_targets.insert(new_canonical_path.clone()) {
                return Err(String::from(
                    "The file operation would assign two open tabs the same canonical path.",
                ));
            }
            if let Some(existing) = self
                .tabs
                .descriptor_for_canonical_path(&new_canonical_path)
                .filter(|existing| !affected_ids.contains(&existing.id))
            {
                return Err(format!(
                    "The destination is already open in document session {}.",
                    existing.id.get()
                ));
            }
            if let Some(owner) = self.save_targets.owner(&new_canonical_path)
                && !affected_ids.contains(&owner)
            {
                return Err(format!(
                    "The destination is reserved by Save As in document session {}.",
                    owner.get()
                ));
            }
            plans.push(FileOperationRetarget {
                session_id: descriptor.id,
                old_canonical_path,
                new_path,
                new_canonical_path,
            });
        }
        Ok(plans)
    }

    fn reject_workspace_file_operation_preflight(
        &mut self,
        generation: u64,
        affected: &[DocumentSessionId],
        operation: &str,
        error: umark_workspace::WorkspaceFileOperationError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            error,
            umark_workspace::WorkspaceFileOperationError::WorkspaceRootChanged { .. }
        ) {
            self.fail_closed_after_uncommitted_workspace_root_change(affected, &error, window, cx);
        } else {
            self.record_shell_error(format!("{operation} preflight failed: {error}"), cx);
        }
        self.finish_file_operation(generation, affected, window, cx);
        cx.notify();
    }

    fn spawn_workspace_file_operation(
        &mut self,
        generation: u64,
        job: WorkspaceFileOperationJob,
        plans: Vec<FileOperationRetarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.file_operation_is_current(generation) {
            return;
        }
        let task = cx.background_executor().spawn(async move { job.run() });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_workspace_file_operation(generation, plans, result, window, cx);
            }) {
                eprintln!("Umark workspace file operation lost its window: {error}");
            }
        })
        .detach();
    }

    fn accept_workspace_file_operation(
        &mut self,
        generation: u64,
        plans: Vec<FileOperationRetarget>,
        result: Result<WorkspaceFileOperationOutcome, umark_workspace::WorkspaceFileOperationError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.file_operation_is_current(generation) {
            eprintln!("Umark ignored stale workspace file-operation generation {generation}");
            return;
        }
        let affected = plans.iter().map(|plan| plan.session_id).collect::<Vec<_>>();
        match result {
            Ok(outcome) => {
                if outcome.commit_state() == WorkspaceFileOperationCommitState::PathChanged {
                    self.fail_closed_after_committed_workspace_path_change(
                        &affected,
                        outcome.source(),
                        outcome.destination(),
                        window,
                        cx,
                    );
                    self.finish_file_operation(generation, &affected, window, cx);
                    cx.notify();
                    return;
                }
                if self.workspace_ui.root() != Some(outcome.workspace_root()) {
                    self.fail_closed_after_revalidation_error(
                        &affected,
                        &umark_workspace::WorkspaceFileOperationError::WorkspaceRootChanged {
                            stage: umark_workspace::WorkspaceFileOperationStage::ResolveParent,
                            path: outcome.workspace_root().canonical_path().to_path_buf(),
                        },
                        window,
                        cx,
                    );
                    self.finish_file_operation(generation, &affected, window, cx);
                    cx.notify();
                    return;
                }
                let task = cx.background_executor().spawn(async move {
                    let revalidation =
                        umark_workspace::revalidate_committed_workspace_file_operation(&outcome);
                    (outcome, revalidation)
                });
                cx.spawn_in(window, async move |this, cx| {
                    let (outcome, revalidation) = task.await;
                    if let Err(error) = this.update_in(cx, |this, window, cx| {
                        this.accept_workspace_file_operation_revalidation(
                            generation,
                            plans,
                            outcome,
                            revalidation,
                            window,
                            cx,
                        );
                    }) {
                        eprintln!(
                            "Umark workspace completion revalidation lost its window: {error}"
                        );
                    }
                })
                .detach();
                return;
            }
            Err(
                error @ umark_workspace::WorkspaceFileOperationError::WorkspaceRootChanged {
                    ..
                },
            ) => {
                self.fail_closed_after_uncommitted_workspace_root_change(
                    &affected, &error, window, cx,
                );
                self.finish_file_operation(generation, &affected, window, cx);
                cx.notify();
                return;
            }
            Err(error) => self.record_shell_error(
                format!("Workspace file operation failed without overwriting its target: {error}"),
                cx,
            ),
        }
        self.finish_file_operation(generation, &affected, window, cx);
        cx.notify();
    }

    fn accept_workspace_file_operation_revalidation(
        &mut self,
        generation: u64,
        plans: Vec<FileOperationRetarget>,
        outcome: WorkspaceFileOperationOutcome,
        revalidation: Result<(), umark_workspace::WorkspaceFileOperationError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.file_operation_is_current(generation) {
            eprintln!(
                "Umark ignored stale workspace completion revalidation generation {generation}"
            );
            return;
        }
        let affected = plans.iter().map(|plan| plan.session_id).collect::<Vec<_>>();
        let revalidation = if self.workspace_ui.root() == Some(outcome.workspace_root()) {
            revalidation
        } else {
            Err(
                umark_workspace::WorkspaceFileOperationError::WorkspaceRootChanged {
                    stage: umark_workspace::WorkspaceFileOperationStage::ResolveParent,
                    path: outcome.workspace_root().canonical_path().to_path_buf(),
                },
            )
        };
        if let Err(error) = revalidation {
            self.fail_closed_after_revalidation_error(&affected, &error, window, cx);
            self.finish_file_operation(generation, &affected, window, cx);
            cx.notify();
            return;
        }
        self.apply_verified_workspace_file_operation(generation, plans, outcome, window, cx);
    }

    fn apply_verified_workspace_file_operation(
        &mut self,
        generation: u64,
        plans: Vec<FileOperationRetarget>,
        outcome: WorkspaceFileOperationOutcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let affected = plans.iter().map(|plan| plan.session_id).collect::<Vec<_>>();
        let mut opened_document = None;
        let source = outcome.source().map(Path::to_path_buf);
        let destination = outcome.destination().to_path_buf();
        let actual_plans = source
            .as_deref()
            .map(|source| {
                self.prepare_file_operation_retargets(source, &destination)
                    .and_then(|actual| {
                        let expected_ids = plans
                            .iter()
                            .map(|plan| plan.session_id)
                            .collect::<HashSet<_>>();
                        let actual_ids = actual
                            .iter()
                            .map(|plan| plan.session_id)
                            .collect::<HashSet<_>>();
                        if actual_ids == expected_ids {
                            Ok(actual)
                        } else {
                            Err(String::from(
                                "Open-tab membership changed while the file operation was running; path reconciliation stopped.",
                            ))
                        }
                    })
            })
            .transpose();
        let apply_result = match actual_plans {
            Ok(Some(actual)) => self.apply_file_operation_retargets(&actual, cx),
            Ok(None) => Ok(()),
            Err(message) => Err(message),
        };
        if let Err(message) = apply_result {
            let diagnostic = format!(
                "The filesystem operation committed, but Umark could not reconcile every affected document session atomically: {message}. The Workspace and all root-backed persistence were disabled; reopen and inspect the Workspace before continuing."
            );
            self.fail_closed_after_workspace_root_trust_loss(&affected, diagnostic, window, cx);
            self.finish_file_operation(generation, &affected, window, cx);
            cx.notify();
            return;
        } else {
            if let Some(source) = source.as_deref() {
                self.workspace_ui
                    .retarget_paths_after_file_operation(source, &destination);
                self.mark_workspace_expansion_changed(cx);
                self.record_shell_notice(
                    String::from(
                        "Workspace path updated. Relative Markdown links and images were not rewritten automatically.",
                    ),
                    cx,
                );
            } else {
                match outcome.kind() {
                    WorkspaceFileOperationKind::NewMarkdownFile => {
                        opened_document = Some(destination.clone());
                        self.record_shell_notice(String::from("Created a new Markdown file."), cx);
                    }
                    WorkspaceFileOperationKind::NewFolder => {
                        if let Some(parent) = destination.parent() {
                            let mut expanded = self.workspace_ui.expanded_paths().clone();
                            expanded.insert(parent.to_path_buf());
                            if let Err(error) = self.workspace_ui.restore_expanded_paths(expanded) {
                                self.record_shell_error(
                                    format!(
                                        "The new folder was created, but its parent could not be expanded: {error}"
                                    ),
                                    cx,
                                );
                            } else {
                                self.mark_workspace_expansion_changed(cx);
                            }
                        }
                        self.record_shell_notice(String::from("Created a new folder."), cx);
                    }
                    WorkspaceFileOperationKind::RenameFile
                    | WorkspaceFileOperationKind::RenameDirectory
                    | WorkspaceFileOperationKind::MoveFile
                    | WorkspaceFileOperationKind::MoveDirectory => {}
                }
            }
            self.refresh_workspace(window, cx);
            if source.is_some() {
                self.reconfigure_file_watching(window, cx);
                self.mark_tab_state_changed(cx);
                for id in &affected {
                    self.prepare_current_recovery_write(*id, window, cx);
                    Self::emit_document_persistence_changed(*id, cx);
                }
            }
        }
        self.finish_file_operation(generation, &affected, window, cx);
        if let Some(path) = opened_document {
            self.prepare_document_paths(vec![path], window, cx);
        }
        cx.notify();
    }

    fn fail_closed_after_revalidation_error(
        &mut self,
        affected: &[DocumentSessionId],
        error: &umark_workspace::WorkspaceFileOperationError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let diagnostic = format!(
            "The filesystem operation committed, but its Workspace root or exact destination identity changed before Umark could reconcile the completion: {error}. Umark did not open or retarget to the replacement path. Reopen and inspect the Workspace before continuing."
        );
        self.fail_closed_after_workspace_root_trust_loss(affected, diagnostic, window, cx);
    }

    fn fail_closed_after_committed_workspace_path_change(
        &mut self,
        affected: &[DocumentSessionId],
        source: Option<&Path>,
        destination: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = source.map_or_else(
            || String::from("a new Workspace entry"),
            |path| path.display().to_string(),
        );
        let diagnostic = format!(
            "The filesystem operation from {source} to {} committed through the original Workspace directory, but the Workspace path changed concurrently. Umark did not open or retarget to the unverified path. Reopen the Workspace and inspect the filesystem before continuing.",
            destination.display()
        );
        self.fail_closed_after_workspace_root_trust_loss(affected, diagnostic, window, cx);
    }

    fn fail_closed_after_uncommitted_workspace_root_change(
        &mut self,
        affected: &[DocumentSessionId],
        error: &umark_workspace::WorkspaceFileOperationError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let diagnostic = format!(
            "The Workspace root path changed before the filesystem operation could mutate anything: {error}. Umark closed the untrusted Workspace and disabled affected document persistence. Reopen the intended Workspace before continuing."
        );
        self.fail_closed_after_workspace_root_trust_loss(affected, diagnostic, window, cx);
    }

    fn fail_closed_after_workspace_root_trust_loss(
        &mut self,
        affected: &[DocumentSessionId],
        diagnostic: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace_session_ids = self
            .workspace_ui
            .root()
            .map(|root| {
                let mut ids = self.session_ids_at_or_below(root.canonical_path());
                ids.extend(self.session_ids_at_or_below(root.display_path()));
                ids.sort();
                ids.dedup();
                ids
            })
            .unwrap_or_default();
        let mut fail_closed_ids = affected.iter().copied().collect::<HashSet<_>>();
        fail_closed_ids.extend(workspace_session_ids);
        let mut fail_closed_ids = fail_closed_ids.into_iter().collect::<Vec<_>>();
        fail_closed_ids.sort();
        let mut non_ready_ids = Vec::new();

        for id in &fail_closed_ids {
            self.persistence_identity_fail_closed_sessions.insert(*id);
            self.file_watch_fail_closed_sessions.insert(*id);
            self.autosave_tasks.remove(id);
            let mark_error = self
                .sessions
                .get_mut(id)
                .map(|session| &mut session.load_state)
                .and_then(|state| match state {
                    DocumentLoadState::Ready { session, .. } => {
                        let result = session
                            .persistence_mut()
                            .mark_external_state(ExternalFileState::Inaccessible);
                        session.set_editing_mode(
                            RealFileEditingMode::ReadOnlyFileWatchingUnavailable,
                            cx,
                        );
                        Some(result)
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                        non_ready_ids.push(*id);
                        None
                    }
                })
                .and_then(Result::err);
            if let Some(error) = mark_error {
                if let Some(session) = self.sessions.get_mut(id) {
                    session.close();
                }
                self.record_shell_error(
                    format!(
                        "A committed file operation could not mark session {} inaccessible: {error}. Its persistence coordinator was permanently closed and editing remains disabled.",
                        id.get()
                    ),
                    cx,
                );
            }
            self.file_watch_probes.remove(id);
            self.file_watch_deferred_sessions.remove(id);
            Self::emit_document_persistence_changed(*id, cx);
        }

        // Loading and Failed tabs have no accepted in-memory document bytes to
        // preserve. Closing them invalidates their coordinator tickets and
        // removes Retry paths into the concurrently replaced Workspace.
        for id in non_ready_ids {
            self.force_close_tab(id, window, cx);
        }

        self.workspace_ui.close_workspace();
        self.workspace_scan_loading = false;
        self.workspace_scan_error = None;
        self.workspace_scan_diagnostic = None;
        self.workspace_root_request_error = Some(diagnostic.clone());
        self.mark_workspace_root_changed(cx);
        self.record_shell_error(diagnostic, cx);
        self.reconfigure_file_watching(window, cx);
    }

    fn apply_file_operation_retargets(
        &mut self,
        plans: &[FileOperationRetarget],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        for plan in plans {
            let ready = self
                .sessions
                .get(&plan.session_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .ok_or_else(|| {
                    format!(
                        "File operation completed, but document session {} is no longer Ready.",
                        plan.session_id.get()
                    )
                })?;
            ready
                .persistence()
                .preflight_file_operation_retarget()
                .map_err(|error| {
                    format!(
                        "File operation completed, but its retarget invariant changed unexpectedly: {error}"
                    )
                })?;
        }
        for plan in plans {
            self.document_view_state_touched
                .insert(PersistedDocumentViewIdentity::file(
                    plan.old_canonical_path.clone(),
                ));
            if plan.old_canonical_path != plan.new_canonical_path {
                self.self_save_registry
                    .remove(&plan.old_canonical_path)
                    .map_err(|error| {
                        format!("Old self-save evidence could not be retired: {error}")
                    })?;
            }
            self.tabs
                .retarget_file(
                    plan.session_id,
                    plan.new_path.clone(),
                    plan.new_canonical_path.clone(),
                )
                .map_err(|error| format!("Tab path retarget failed: {error}"))?;
            let descriptor = self
                .tabs
                .descriptor(plan.session_id)
                .cloned()
                .ok_or_else(|| String::from("Retargeted tab descriptor disappeared."))?;
            let session = self.sessions.get_mut(&plan.session_id).ok_or_else(|| {
                format!(
                    "Retargeted document session {} disappeared.",
                    plan.session_id.get()
                )
            })?;
            let ready = match &mut session.load_state {
                DocumentLoadState::Ready { session, .. } => session,
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                    return Err(format!(
                        "Retargeted document session {} stopped being Ready.",
                        plan.session_id.get()
                    ));
                }
            };
            if plan.old_canonical_path != plan.new_canonical_path {
                ready
                    .persistence_mut()
                    .retarget_after_file_operation(plan.new_canonical_path.clone())
                    .map_err(|error| format!("Persistence path retarget failed: {error}"))?;
            }
            session.descriptor = descriptor;
            self.invalidate_path_sensitive_preview_resources(plan.session_id, cx);
            self.file_watch_probes.remove(&plan.session_id);
            self.file_watch_deferred_sessions.insert(plan.session_id);
            self.conflict_reload_requests.remove(&plan.session_id);
            self.pending_relative_link_anchors.remove(&plan.session_id);
            self.mark_document_view_state_changed(plan.session_id, cx);
        }
        Ok(())
    }

    fn invalidate_path_sensitive_preview_resources(
        &mut self,
        session_id: DocumentSessionId,
        cx: &mut Context<Self>,
    ) {
        if let Some(coordinator) = self.image_load_coordinator.as_mut() {
            coordinator.invalidate_session(session_id);
        }
        let entities =
            self.sessions
                .get(&session_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some((session.rich_editor().clone(), session.preview().clone()))
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                });
        if let Some((rich, preview)) = entities {
            rich.update(cx, |editor, cx| {
                editor.invalidate_image_resources(cx);
            });
            preview.update(cx, |preview, cx| {
                preview.invalidate_image_resources(cx);
            });
        }
    }

    fn reveal_in_finder_action(
        &mut self,
        _: &RevealInFinder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tabs.active() else {
            self.record_shell_error(String::from("No active document to reveal."), cx);
            return;
        };
        self.reveal_document_in_finder(id, cx);
    }

    fn reveal_workspace_entry_in_finder_action(
        &mut self,
        _: &RevealWorkspaceEntryInFinder,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self
            .workspace_ui
            .selected_path()
            .map(Path::to_path_buf)
            .or_else(|| {
                self.workspace_ui
                    .root()
                    .map(|root| root.canonical_path().to_path_buf())
            })
        else {
            self.record_shell_error(String::from("No Workspace entry to reveal."), cx);
            return;
        };
        self.reveal_path_in_finder(&path, cx);
    }

    fn reveal_captured_workspace_root(
        &mut self,
        captured: Option<&WorkspaceRoot>,
        cx: &mut Context<Self>,
    ) {
        let Some(captured) = captured else {
            self.record_shell_error(String::from("No Workspace root to reveal."), cx);
            return;
        };
        if self.workspace_ui.root() != Some(captured) {
            self.record_shell_error(
                String::from(
                    "This Workspace menu belongs to an earlier root. Reopen the menu on the current Workspace.",
                ),
                cx,
            );
            return;
        }
        self.reveal_path_in_finder(captured.display_path(), cx);
    }

    fn reveal_document_in_finder(&mut self, id: DocumentSessionId, cx: &mut Context<Self>) {
        let Some(path) = self
            .tabs
            .descriptor(id)
            .and_then(|tab| tab.path().map(Path::to_path_buf))
        else {
            self.record_shell_error(
                String::from("This document has no file path to reveal."),
                cx,
            );
            return;
        };
        self.reveal_path_in_finder(&path, cx);
    }

    fn reveal_path_in_finder(&mut self, path: &Path, cx: &mut Context<Self>) {
        match umark_macos::reveal_item_in_finder(path) {
            Ok(umark_macos::FinderRevealOutcome::SelectedItem(_)) => {
                self.record_shell_notice(String::from("Revealed the item in Finder."), cx);
            }
            Ok(umark_macos::FinderRevealOutcome::SelectedExistingParent { .. }) => {
                self.record_shell_notice(
                    String::from("The item is missing; Finder revealed its existing parent."),
                    cx,
                );
            }
            Err(error) => {
                self.record_shell_error(format!("Finder reveal failed: {error}"), cx);
            }
        }
    }

    fn trash_active_document_action(
        &mut self,
        _: &MoveActiveDocumentToTrash,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.tabs.active() else {
            self.record_shell_error(String::from("No active document to move to Trash."), cx);
            return;
        };
        self.request_trash_document(id, window, cx);
    }

    fn trash_workspace_entry_action(
        &mut self,
        _: &MoveWorkspaceEntryToTrash,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.workspace_ui.selected_path().map(Path::to_path_buf) else {
            self.record_shell_error(
                String::from("Select a Workspace entry to move to Trash."),
                cx,
            );
            return;
        };
        self.request_trash_path(path, window, cx);
    }

    fn trash_captured_workspace_root(
        &mut self,
        captured: Option<&WorkspaceRoot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(captured) = captured else {
            self.record_shell_error(String::from("No Workspace root to move to Trash."), cx);
            return;
        };
        if self.workspace_ui.root() != Some(captured) {
            self.record_shell_error(
                String::from(
                    "This Workspace menu belongs to an earlier root. The current Workspace was not moved to Trash.",
                ),
                cx,
            );
            return;
        }
        let (display_path, canonical_path) = workspace_root_trash_paths(captured);
        self.request_trash_path_with_identity(display_path, canonical_path, true, window, cx);
    }

    fn request_trash_document(
        &mut self,
        id: DocumentSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.sessions.get(&id) else {
            self.record_shell_error(String::from("The active document session is missing."), cx);
            return;
        };
        match &session.load_state {
            DocumentLoadState::Loading(_) => {
                self.record_shell_notice(
                    String::from(
                        "Wait for this document to finish loading before moving it to Trash.",
                    ),
                    cx,
                );
                return;
            }
            DocumentLoadState::Failed { .. } => {
                self.record_shell_notice(
                    String::from(
                        "A document that failed to load cannot be moved to Trash from its tab.",
                    ),
                    cx,
                );
                return;
            }
            DocumentLoadState::Ready { session, .. }
                if session.persistence().external_file_state() != ExternalFileState::InSync =>
            {
                self.record_shell_notice(
                    String::from(
                        "Resolve the external file conflict or use Save As before moving this document to Trash.",
                    ),
                    cx,
                );
                return;
            }
            DocumentLoadState::Ready { .. } => {}
        }
        let Some((operation_path, canonical_identity)) =
            self.tabs.descriptor(id).and_then(document_trash_paths)
        else {
            self.record_shell_error(
                String::from("Only a file-backed document can be moved to Trash."),
                cx,
            );
            return;
        };
        self.request_trash_path_with_identity(
            operation_path,
            canonical_identity,
            false,
            window,
            cx,
        );
    }

    fn request_trash_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.request_trash_path_with_identity(path.clone(), path, false, window, cx);
    }

    fn request_trash_path_with_identity(
        &mut self,
        operation_path: PathBuf,
        affected_identity: PathBuf,
        trashes_workspace_root: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(generation) = self.begin_file_operation(cx) else {
            return;
        };
        let affected = self.session_ids_for_trash(&operation_path, &affected_identity);
        if affected.iter().any(|id| self.session_has_active_save(*id)) {
            self.finish_file_operation(generation, &affected, window, cx);
            self.record_shell_notice(
                String::from("Wait for active saves before moving files to Trash."),
                cx,
            );
            return;
        }
        let unresolved_external_state = affected.iter().any(|id| {
            self.sessions.get(id).is_some_and(|session| {
                matches!(
                    &session.load_state,
                    DocumentLoadState::Ready { session, .. }
                        if session.persistence().external_file_state()
                            != ExternalFileState::InSync
                )
            })
        });
        if unresolved_external_state {
            self.finish_file_operation(generation, &affected, window, cx);
            self.record_shell_notice(
                String::from(
                    "Resolve external file conflicts for every affected tab before moving this item to Trash.",
                ),
                cx,
            );
            return;
        }
        self.suspend_sessions_for_file_operation(&affected);
        let (workspace_root, workspace_identity_path) = workspace_trash_guard(
            self.workspace_ui.root(),
            &operation_path,
            &affected_identity,
        );
        let plan = TrashPreflightPlan {
            operation_path,
            affected_identity,
            trashes_workspace_root,
            affected,
            workspace_root,
            workspace_identity_path,
        };
        let worker_plan = plan.clone();
        let task = cx.background_executor().spawn(async move {
            let expected_identity = if let (Some(root), Some(identity_path)) = (
                worker_plan.workspace_root.as_ref(),
                worker_plan.workspace_identity_path.as_deref(),
            ) {
                umark_workspace::prepare_workspace_trash_identity(
                    root,
                    &worker_plan.operation_path,
                    identity_path,
                )
                .map(workspace_identity_for_native_trash)
                .map_err(TrashOperationFailure::WorkspaceBeforeMutation)?
            } else {
                umark_macos::inspect_file_system_item_identity(&worker_plan.operation_path)
                    .map_err(TrashOperationFailure::NativeSafe)?
            };
            Ok(PreparedTrashRequest {
                plan: worker_plan,
                expected_identity,
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_trash_preflight(generation, plan, result, window, cx);
            }) {
                eprintln!("Umark Trash identity preflight lost its window: {error}");
            }
        })
        .detach();
    }

    fn accept_trash_preflight(
        &mut self,
        generation: u64,
        plan: TrashPreflightPlan,
        result: Result<PreparedTrashRequest, TrashOperationFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.file_operation_is_current(generation) {
            eprintln!("Umark Trash ignored stale identity preflight generation {generation}");
            return;
        }
        let prepared = match result {
            Ok(prepared) => prepared,
            Err(TrashOperationFailure::WorkspaceBeforeMutation(
                error @ umark_workspace::WorkspaceFileOperationError::WorkspaceRootChanged {
                    ..
                },
            )) => {
                self.fail_closed_after_uncommitted_workspace_root_change(
                    &plan.affected,
                    &error,
                    window,
                    cx,
                );
                self.finish_file_operation(generation, &plan.affected, window, cx);
                return;
            }
            Err(TrashOperationFailure::WorkspaceBeforeMutation(error)) => {
                self.record_shell_error(
                    format!("Move to Trash was cancelled before confirmation: {error}"),
                    cx,
                );
                self.finish_file_operation(generation, &plan.affected, window, cx);
                return;
            }
            Err(TrashOperationFailure::NativeSafe(error)) => {
                self.record_shell_error(
                    format!("Move to Trash was cancelled before confirmation: {error}"),
                    cx,
                );
                self.finish_file_operation(generation, &plan.affected, window, cx);
                return;
            }
            Err(
                TrashOperationFailure::WorkspaceAfterNative(_)
                | TrashOperationFailure::IdentityUncertain(_),
            ) => {
                self.record_shell_error(
                    String::from("Move to Trash preflight returned an invalid completion state."),
                    cx,
                );
                self.finish_file_operation(generation, &plan.affected, window, cx);
                return;
            }
        };
        let display = prepared.plan.operation_path.to_string_lossy().into_owned();
        let prompt = window.prompt(
            PromptLevel::Warning,
            "Move this item to Trash?",
            Some(&format!(
                "{}\n\nThis uses the macOS Trash and never permanently deletes the item. Open tabs stay available; unsaved local text remains in memory and Recovery.",
                display
            )),
            &["Move to Trash", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let answer = prompt.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| match answer {
                Ok(0) => this.spawn_trash_operation(generation, prepared, window, cx),
                Ok(_) | Err(_) => {
                    this.finish_file_operation(generation, &plan.affected, window, cx);
                }
            }) {
                eprintln!("Umark Trash confirmation lost its window: {error}");
            }
        })
        .detach();
    }

    fn spawn_trash_operation(
        &mut self,
        generation: u64,
        request: PreparedTrashRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.file_operation_is_current(generation) {
            return;
        }
        let worker_request = request.clone();
        let task = cx
            .background_executor()
            .spawn(async move { run_guarded_trash_operation(&worker_request) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            if let Err(error) = this.update_in(cx, |this, window, cx| {
                this.accept_trash_completion(generation, request, result, window, cx);
            }) {
                eprintln!("Umark Trash completion lost its window: {error}");
            }
        })
        .detach();
    }

    fn accept_trash_completion(
        &mut self,
        generation: u64,
        request: PreparedTrashRequest,
        result: Result<(PathBuf, umark_macos::TrashItemOutcome), TrashOperationFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.file_operation_is_current(generation) {
            eprintln!("Umark Trash ignored stale file-operation generation {generation}");
            return;
        }
        let affected = request.plan.affected.clone();
        match result {
            Ok((_path, outcome)) => {
                if let Err(error) = self.reconcile_successful_trash(&request, &outcome, cx) {
                    self.fail_closed_after_ambiguous_loose_trash(&affected, error, window, cx);
                }
                if request.plan.trashes_workspace_root {
                    self.workspace_ui.close_workspace();
                    self.workspace_scan_loading = false;
                    self.workspace_scan_error = None;
                    self.workspace_scan_diagnostic = None;
                    self.workspace_root_request_error = Some(String::from(
                        "The Workspace root was moved to Trash. Open tabs remain available.",
                    ));
                    self.mark_workspace_root_changed(cx);
                } else {
                    self.refresh_workspace(window, cx);
                }
                let notice = if outcome.source_was_symbolic_link {
                    "Moved the symbolic link to macOS Trash. Open tabs now use their existing canonical targets."
                } else {
                    "Moved the item to macOS Trash. Open tabs were retained and now reflect DeletedOnDisk."
                };
                self.record_shell_notice(String::from(notice), cx);
                self.reconfigure_file_watching(window, cx);
            }
            Err(TrashOperationFailure::WorkspaceBeforeMutation(
                error @ umark_workspace::WorkspaceFileOperationError::WorkspaceRootChanged {
                    ..
                },
            )) => self.fail_closed_after_uncommitted_workspace_root_change(
                &affected,
                &error,
                window,
                cx,
            ),
            Err(TrashOperationFailure::WorkspaceBeforeMutation(error)) => {
                self.record_shell_error(
                    format!(
                        "Move to Trash failed; the original item was not permanently deleted: {error}"
                    ),
                    cx,
                );
            }
            Err(TrashOperationFailure::NativeSafe(error)) => self.record_shell_error(
                format!(
                    "Move to Trash failed before a committed removal; no permanent-delete fallback was used: {error}"
                ),
                cx,
            ),
            Err(TrashOperationFailure::WorkspaceAfterNative(error)) => {
                let diagnostic = format!(
                    "The macOS Trash operation started, but Workspace root identity was lost before its result could be reconciled: {error}. Umark closed the untrusted Workspace and disabled affected persistence."
                );
                self.fail_closed_after_workspace_root_trust_loss(
                    &affected,
                    diagnostic,
                    window,
                    cx,
                );
            }
            Err(TrashOperationFailure::IdentityUncertain(error)) => {
                let diagnostic = format!(
                    "macOS could not prove whether the confirmed item reached Trash: {error}. Persistence was disabled until the file location is reopened and verified."
                );
                if request.plan.workspace_root.is_some() {
                    self.fail_closed_after_workspace_root_trust_loss(
                        &affected,
                        diagnostic,
                        window,
                        cx,
                    );
                } else {
                    self.fail_closed_after_ambiguous_loose_trash(
                        &affected,
                        diagnostic,
                        window,
                        cx,
                    );
                }
            }
        }
        self.finish_file_operation(generation, &affected, window, cx);
        cx.notify();
    }

    fn reconcile_successful_trash(
        &mut self,
        request: &PreparedTrashRequest,
        outcome: &umark_macos::TrashItemOutcome,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut deleted = Vec::new();
        let mut aliases = Vec::new();
        for id in &request.plan.affected {
            let descriptor = self.tabs.descriptor(*id).ok_or_else(|| {
                format!(
                    "Trash completed, but affected tab {} disappeared before reconciliation.",
                    id.get()
                )
            })?;
            let display_removed = descriptor.path().is_some_and(|path| {
                path == request.plan.operation_path
                    || path.starts_with(&request.plan.operation_path)
            });
            let canonical_removed = descriptor.canonical_path().is_some_and(|path| {
                path == request.plan.affected_identity
                    || path.starts_with(&request.plan.affected_identity)
            });
            if outcome.source_was_symbolic_link {
                if display_removed {
                    aliases.push(*id);
                }
            } else if canonical_removed {
                deleted.push(*id);
            } else if display_removed {
                // A real directory may contain a symlink alias whose canonical
                // target is outside that directory. Trash removed the alias
                // path, not the target document.
                aliases.push(*id);
            } else {
                return Err(format!(
                    "Trash completed, but tab {} matched neither the removed canonical subtree nor its display alias.",
                    id.get()
                ));
            }
        }

        for id in deleted {
            self.mark_session_deleted_after_trash(id, cx)?;
        }
        self.retarget_trashed_aliases(&aliases, cx)?;
        Ok(())
    }

    fn mark_session_deleted_after_trash(
        &mut self,
        id: DocumentSessionId,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let failed_before_ready = self
            .sessions
            .get_mut(&id)
            .is_some_and(UiDocumentSession::fail_unready_after_trash);
        if failed_before_ready {
            if let Some(coordinator) = self.load_coordinator.as_mut() {
                coordinator.close(id);
            }
            self.pending_relative_link_anchors.remove(&id);
            self.file_watch_probes.remove(&id);
            self.file_watch_deferred_sessions.remove(&id);
            Self::emit_document_persistence_changed(id, cx);
            return Ok(());
        }
        let mark_result = self
            .sessions
            .get_mut(&id)
            .map(|session| &mut session.load_state)
            .and_then(|state| match state {
                DocumentLoadState::Ready { session, .. } => Some(
                    session
                        .persistence_mut()
                        .mark_external_state(ExternalFileState::DeletedOnDisk),
                ),
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            })
            .ok_or_else(|| format!("Trashed document session {} is missing.", id.get()))?;
        mark_result.map_err(|error| {
            format!("A trashed tab could not record DeletedOnDisk safely: {error}")
        })?;
        // The old path can no longer authorize either renderer's local-image
        // cache or any in-flight image ticket. Keep document/view identity and
        // history intact, but force both Rich and Preview resources stale.
        self.invalidate_path_sensitive_preview_resources(id, cx);
        // A user-confirmed Trash removes the identity Umark was authorized to
        // persist. A same-path, same-byte replacement is still a different
        // filesystem object and must not regain watcher or Autosave authority.
        // Save As/Recreate commits through an explicit verified target and is
        // the only path (besides closing the session) that clears this latch.
        self.persistence_identity_fail_closed_sessions.insert(id);
        self.file_watch_fail_closed_sessions.insert(id);
        self.autosave_tasks.remove(&id);
        self.file_watch_probes.remove(&id);
        self.file_watch_deferred_sessions.remove(&id);
        Self::emit_document_persistence_changed(id, cx);
        Ok(())
    }

    fn retarget_trashed_aliases(
        &mut self,
        affected: &[DocumentSessionId],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let retargets = affected
            .iter()
            .map(|id| {
                self.tabs
                    .descriptor(*id)
                    .and_then(|descriptor| descriptor.canonical_path())
                    .map(Path::to_path_buf)
                    .map(|canonical_path| (*id, canonical_path))
                    .ok_or_else(|| {
                        format!(
                            "The alias was moved to Trash, but tab {} has no canonical target.",
                            id.get()
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;

        for (id, canonical_path) in retargets {
            self.tabs
                .retarget_file(id, canonical_path.clone(), canonical_path)
                .map_err(|error| {
                    format!(
                        "The symbolic link was moved to Trash, but tab {} could not switch to its canonical target: {error}",
                        id.get()
                    )
                })?;
            let descriptor = self.tabs.descriptor(id).cloned().ok_or_else(|| {
                format!(
                    "The symbolic link was moved to Trash, but tab {} disappeared during path reconciliation.",
                    id.get()
                )
            })?;
            let session = self.sessions.get_mut(&id).ok_or_else(|| {
                format!(
                    "The symbolic link was moved to Trash, but session {} disappeared during path reconciliation.",
                    id.get()
                )
            })?;
            session.descriptor = descriptor;
            self.invalidate_path_sensitive_preview_resources(id, cx);
            self.mark_document_view_state_changed(id, cx);
        }
        self.mark_tab_state_changed(cx);
        Ok(())
    }

    fn fail_closed_after_ambiguous_loose_trash(
        &mut self,
        affected: &[DocumentSessionId],
        diagnostic: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut non_ready = Vec::new();
        for id in affected {
            self.persistence_identity_fail_closed_sessions.insert(*id);
            self.file_watch_fail_closed_sessions.insert(*id);
            let mut persistence_error = None;
            match self
                .sessions
                .get_mut(id)
                .map(|session| &mut session.load_state)
            {
                Some(DocumentLoadState::Ready { session, .. }) => {
                    if let Err(error) = session
                        .persistence_mut()
                        .mark_external_state(ExternalFileState::Inaccessible)
                    {
                        persistence_error = Some(error.to_string());
                    }
                    session
                        .set_editing_mode(RealFileEditingMode::ReadOnlyFileWatchingUnavailable, cx);
                }
                Some(DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. }) => {
                    non_ready.push(*id);
                }
                None => {}
            }
            if let Some(error) = persistence_error {
                if let Some(session) = self.sessions.get_mut(id) {
                    session.close();
                }
                self.record_shell_error(
                    format!(
                        "Ambiguous Trash state could not mark session {} inaccessible: {error}. Its persistence coordinator was closed.",
                        id.get()
                    ),
                    cx,
                );
            }
            self.autosave_tasks.remove(id);
            self.file_watch_probes.remove(id);
            self.file_watch_deferred_sessions.remove(id);
            Self::emit_document_persistence_changed(*id, cx);
        }
        for id in non_ready {
            self.force_close_tab(id, window, cx);
        }
        self.record_shell_error(diagnostic, cx);
        self.reconfigure_file_watching(window, cx);
    }

    fn begin_file_operation(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        let save_in_flight = self.sessions.values().any(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if session.persistence().has_pending_save_work()
            )
        });
        if self.file_operation_active
            || self.save_as_interaction.is_some()
            || !self.save_targets.is_empty()
            || save_in_flight
            || self.workspace_root_request_loading
            || self.pending_close_batch.is_some()
            || self.close_prompt_active
            || self.close_save_waiting.is_some()
            || self.recovery_prompt_active
            || !self.conflict_prompt_sessions.is_empty()
        {
            self.record_shell_notice(
                String::from(
                    "Finish the current close decision, file dialog, or Workspace operation first.",
                ),
                cx,
            );
            return None;
        }
        if self.native_termination_review_active {
            self.record_shell_notice(
                String::from("File operations are blocked during application termination review."),
                cx,
            );
            return None;
        }
        let Some(generation) = self.file_operation_generation.checked_add(1) else {
            self.record_shell_error(String::from("File-operation generation is exhausted."), cx);
            return None;
        };
        self.file_operation_generation = generation;
        self.file_operation_active = true;
        Some(generation)
    }

    fn file_operation_is_current(&self, generation: u64) -> bool {
        self.file_operation_active && self.file_operation_generation == generation
    }

    fn finish_file_operation(
        &mut self,
        generation: u64,
        affected: &[DocumentSessionId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.file_operation_is_current(generation) {
            return;
        }
        self.file_operation_active = false;
        for id in affected {
            self.file_operation_sessions.remove(id);
            self.resume_deferred_file_watch_session(*id, window, cx);
        }
        let autosave_sessions = self
            .sessions
            .iter()
            .filter_map(|(id, session)| match &session.load_state {
                DocumentLoadState::Ready { session, .. }
                    if session.is_dirty(cx)
                        && !session.persistence().is_untitled()
                        && !self.persistence_identity_fail_closed_sessions.contains(id)
                        && session.persistence().target().is_some_and(|path| {
                            file_watch_targets_cover_path(&self.file_watch_active_targets, path)
                        }) =>
                {
                    Some(*id)
                }
                DocumentLoadState::Ready { .. }
                | DocumentLoadState::Loading(_)
                | DocumentLoadState::Failed { .. } => None,
            })
            .collect::<Vec<_>>();
        for id in autosave_sessions {
            self.schedule_debounced_autosave(id, window, cx);
        }
        self.advance_deferred_conflict_queue(window, cx);
        cx.notify();
    }

    fn suspend_sessions_for_file_operation(&mut self, affected: &[DocumentSessionId]) {
        for id in affected {
            self.file_operation_sessions.insert(*id);
            self.autosave_tasks.remove(id);
            self.file_watch_deferred_sessions.insert(*id);
        }
    }

    fn session_ids_at_or_below(&self, path: &Path) -> Vec<DocumentSessionId> {
        self.tabs
            .tabs()
            .iter()
            .filter(|descriptor| {
                let contains = |candidate: &Path| candidate == path || candidate.starts_with(path);
                descriptor.canonical_path().is_some_and(contains)
                    || descriptor.path().is_some_and(contains)
            })
            .map(|descriptor| descriptor.id)
            .collect()
    }

    fn session_ids_for_trash(
        &self,
        operation_path: &Path,
        affected_identity: &Path,
    ) -> Vec<DocumentSessionId> {
        let mut affected = self.session_ids_at_or_below(affected_identity);
        affected.extend(self.session_ids_at_or_below(operation_path));
        affected.sort();
        affected.dedup();
        affected
    }

    fn session_has_active_save(&self, id: DocumentSessionId) -> bool {
        self.sessions.get(&id).is_some_and(|session| {
            matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if matches!(session.persistence().state(), DocumentPersistenceState::Saving { .. })
            )
        })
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
        if self.file_operation_active {
            self.record_shell_notice(
                String::from(
                    "Finder drops are blocked during a Workspace file operation. Drop the items again after it finishes.",
                ),
                cx,
            );
            return;
        }
        let dropped = paths.paths().to_vec();
        let (image_paths, dropped): (Vec<_>, Vec<_>) = dropped
            .into_iter()
            .partition(|path| is_attachment_image_path(path));
        if !image_paths.is_empty() {
            let Some(session_id) = self.tabs.active() else {
                self.record_shell_notice(
                    String::from("Open a document before dropping image attachments."),
                    cx,
                );
                return;
            };
            let Some(document_path) = self.image_import_document_path(session_id, cx) else {
                self.record_shell_notice(
                    String::from("Save the Untitled document before importing image attachments."),
                    cx,
                );
                return;
            };
            let requests = image_paths
                .into_iter()
                .map(|path| AttachmentImportRequest::new(path, document_path.clone()))
                .collect();
            self.start_image_import_batch(
                session_id,
                requests,
                ImageImportOrigin::FinderDrop,
                window,
                cx,
            );
        }
        if dropped.is_empty() {
            return;
        }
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
        if self.file_operation_active {
            self.record_shell_notice(
                String::from(
                    "A Finder drop completed during a Workspace file operation and was rejected. Drop the items again after it finishes.",
                ),
                cx,
            );
            return;
        }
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
            self.reconfigure_file_watching(window, cx);
            self.start_workspace_scan(root, false, window, cx);
        }
        if restore_tabs_are_current {
            for document in prepared.documents {
                let canonical_path = document.canonical_path.clone();
                self.open_prepared_document(document, DocumentOpenIntent::Restore, window, cx);
                if let Some(view) = prepared.document_views.get(&canonical_path).cloned()
                    && let Some(session_id) = self
                        .tabs
                        .descriptor_for_canonical_path(&canonical_path)
                        .map(|descriptor| descriptor.id)
                {
                    let was_touched =
                        self.document_view_identity(session_id)
                            .is_some_and(|identity| {
                                self.document_view_state_touched.contains(&identity)
                            });
                    let ready = self.sessions.get(&session_id).is_some_and(|session| {
                        matches!(&session.load_state, DocumentLoadState::Ready { .. })
                    });
                    match document_view_restore_disposition(was_touched, ready) {
                        DocumentViewRestoreDisposition::SkipTouched => {}
                        DocumentViewRestoreDisposition::ApplyReady => {
                            self.pending_document_view_restores.insert(session_id, view);
                            self.apply_pending_document_view_restore(session_id, cx);
                        }
                        DocumentViewRestoreDisposition::DeferUntilReady => {
                            self.pending_document_view_restores
                                .entry(session_id)
                                .or_insert(view);
                        }
                    }
                }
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
        let Some(canonical_path) = descriptor.canonical_path().map(Path::to_path_buf) else {
            self.record_shell_error(
                String::from("Untitled documents do not load from disk."),
                cx,
            );
            return;
        };
        let Some(display_path) = descriptor.path().map(Path::to_path_buf) else {
            self.record_shell_error(String::from("Untitled documents have no retry path."), cx);
            return;
        };
        let ticket = match coordinator.prepare_retry(id, canonical_path) {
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
        self.source_surfaces.remove(&id);
        self.spawn_document_load(ticket, display_path, window, cx);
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

    #[cfg(debug_assertions)]
    fn show_rich_editor_development_action(
        &mut self,
        _: &ShowRichEditorDevelopment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.invalidate_pending_restore(cx);
        self.developer_surface = Some(DeveloperSurface::RichEditor);
        cx.defer_in(window, |this, window, cx| {
            this.rich_editor_demo
                .update(cx, |demo, cx| demo.focus_editor(window, cx));
        });
        cx.notify();
    }

    fn surface_label(&self) -> &'static str {
        #[cfg(debug_assertions)]
        if let Some(surface) = self.developer_surface {
            return match surface {
                DeveloperSurface::ImeSpike => "Dev: IME Spike",
                DeveloperSurface::LowLevelInputSpike => "Dev: Low-Level Input Spike",
                DeveloperSurface::RichEditor => "Dev: Rich Editor",
            };
        }

        surface_label(self.state.active_surface)
    }

    fn mode_switcher_state(&self, _cx: &Context<Self>) -> ModeSwitcherState {
        #[cfg(debug_assertions)]
        if self.developer_surface.is_some() {
            return ModeSwitcherState::default();
        }
        if self.state.active_surface == ShellSurface::SourceEditorDevelopment {
            // Raw Source is a development-only surface and is intentionally
            // outside the product Edit/Preview/Split mode model.
            return ModeSwitcherState::default();
        }
        if self.showing_welcome {
            return ModeSwitcherState::default();
        }
        self.tabs
            .active()
            .and_then(|id| self.sessions.get(&id))
            .filter(|session| matches!(session.load_state, DocumentLoadState::Ready { .. }))
            .map_or_else(ModeSwitcherState::default, |session| ModeSwitcherState {
                active: Some(session.view_mode()),
                edit_enabled: true,
                preview_enabled: true,
                split_enabled: true,
            })
    }

    fn set_active_view_mode(
        &mut self,
        mode: DocumentViewMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(debug_assertions)]
        if self.developer_surface.is_some() {
            return;
        }
        if self.state.active_surface == ShellSurface::SourceEditorDevelopment {
            return;
        }
        let Some(active) = self.tabs.active() else {
            return;
        };
        let changed = self
            .sessions
            .get_mut(&active)
            .filter(|session| matches!(session.load_state, DocumentLoadState::Ready { .. }))
            .is_some_and(|session| session.set_view_mode(mode));
        if changed {
            self.mark_document_view_state_changed(active, cx);
            self.focus_active_document(window, cx);
            cx.notify();
        }
    }

    fn route_product_find_to_source(
        &mut self,
        session_id: DocumentSessionId,
        command: ProductFindCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.active() != Some(session_id)
            || self.showing_welcome
            || self.state.active_surface == ShellSurface::SourceEditorDevelopment
        {
            return;
        }
        #[cfg(debug_assertions)]
        if self.developer_surface.is_some() {
            return;
        }
        let source = self.sessions.get_mut(&session_id).and_then(|session| {
            let source = match &session.load_state {
                DocumentLoadState::Ready { session, .. } => session.source_editor().clone(),
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => return None,
            };
            session.set_view_mode(DocumentViewMode::Split);
            session.set_source_focused(true);
            Some(source)
        });
        let Some(source) = source else {
            return;
        };
        source.update(cx, |editor, cx| {
            match command {
                ProductFindCommand::Open => editor.set_find_open(true, window, cx),
                ProductFindCommand::Next => {
                    editor.find_next(cx);
                    editor.select_current_match(cx);
                }
                ProductFindCommand::Previous => {
                    editor.find_previous(cx);
                    editor.select_current_match(cx);
                }
            }
            editor.focus(window, cx);
        });
        self.mark_document_view_state_changed(session_id, cx);
        cx.notify();
    }

    fn retry_document_analysis(&mut self, id: DocumentSessionId, cx: &mut Context<Self>) {
        self.schedule_document_analysis(id, true, cx);
    }

    fn render_native_preview_surface(
        &self,
        id: DocumentSessionId,
        session: &UiDocumentSession,
        palette: &ShellPalette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let has_last_good = session.analysis().current_revision().is_some();
        let retry_available = matches!(
            session.analysis().state(),
            DocumentAnalysisState::Failed { .. }
        );
        let (label, error_without_fallback) = match session.analysis().state() {
            DocumentAnalysisState::Unparsed => ("Preparing preview…", false),
            DocumentAnalysisState::Pending { .. } if has_last_good => ("Updating preview…", false),
            DocumentAnalysisState::Pending { .. } => ("Preparing preview…", false),
            DocumentAnalysisState::Ready { .. } => ("NATIVE PREVIEW · READ-ONLY", false),
            DocumentAnalysisState::Failed {
                last_good: Some(_), ..
            } => ("Latest parse failed · showing last good preview", false),
            DocumentAnalysisState::Failed {
                last_good: None, ..
            } => ("Preview unavailable", true),
        };
        let preview = match &session.load_state {
            DocumentLoadState::Ready { session, .. } => Some(session.preview().clone()),
            _ => None,
        };
        let preview_for_menu = preview.clone();
        let mut surface = v_flex()
            .size_full()
            .min_h_0()
            .bg(palette.content_background)
            .text_color(palette.text_primary)
            .child(
                h_flex()
                    .h(px(36.0))
                    .w_full()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .border_b_1()
                    .border_color(palette.border_subtle)
                    .child(div().text_xs().text_color(palette.text_muted).child(label))
                    .when(retry_available, |bar| {
                        bar.child(
                            gpui_component::button::Button::new("retry-preview-analysis")
                                .label("Retry")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.retry_document_analysis(id, cx);
                                })),
                        )
                    }),
            );
        if has_last_good {
            if let Some(preview) = preview {
                surface = surface.child(div().min_h_0().flex_1().overflow_hidden().child(preview));
            }
        } else {
            surface = surface.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .text_color(if error_without_fallback {
                        palette.destructive
                    } else {
                        palette.text_muted
                    })
                    .child(label),
            );
        }
        let surface = surface.into_any_element();
        match preview_for_menu {
            Some(preview) => self.render_preview_menu_adapter(id, preview, surface, cx),
            None => surface,
        }
    }

    fn outline_status(&self, cx: &Context<Self>) -> OutlineSidebarStatus {
        #[cfg(debug_assertions)]
        if self.developer_surface.is_some() {
            return OutlineSidebarStatus::NoDocument;
        }
        if self.state.active_surface == ShellSurface::SourceEditorDevelopment {
            let demo = self.source_editor_demo.read(cx);
            return outline_status_for_analysis(
                demo.analysis_state(),
                demo.outline_rows().is_empty(),
                demo.has_accepted_analysis(),
            );
        }
        if self.showing_welcome {
            return OutlineSidebarStatus::NoDocument;
        }
        let Some(session) = self
            .tabs
            .active()
            .and_then(|id| self.sessions.get(&id))
            .filter(|session| matches!(session.load_state, DocumentLoadState::Ready { .. }))
        else {
            return OutlineSidebarStatus::NoDocument;
        };
        outline_status_for_analysis(
            session.analysis().state(),
            session.outline_rows().is_empty(),
            session.analysis().current_revision().is_some(),
        )
    }

    fn outline_row_count(&self, cx: &Context<Self>) -> usize {
        if self.state.active_surface == ShellSurface::SourceEditorDevelopment {
            return self.source_editor_demo.read(cx).outline_rows().len();
        }
        self.tabs
            .active()
            .and_then(|id| self.sessions.get(&id))
            .map_or(0, |session| session.outline_rows().len())
    }

    fn outline_row_at(
        &self,
        index: usize,
        cx: &Context<Self>,
    ) -> Option<(OutlineOwner, DocumentOutlineEntry, bool)> {
        if self.state.active_surface == ShellSurface::SourceEditorDevelopment {
            let demo = self.source_editor_demo.read(cx);
            let row = demo.outline_rows().get(index)?.clone();
            return Some((
                OutlineOwner::Development(demo.preview_generation()),
                row.clone(),
                demo.current_heading() == Some(row.reveal),
            ));
        }
        let session_id = self.tabs.active()?;
        let session = self.sessions.get(&session_id)?;
        let row = session.outline_rows().get(index)?.clone();
        Some((
            OutlineOwner::Document {
                session_id,
                generation: session.preview_generation(),
            },
            row.clone(),
            session.current_heading() == Some(row.reveal),
        ))
    }

    fn render_outline_content(
        &mut self,
        status: OutlineSidebarStatus,
        palette: &ShellPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let count = self.outline_row_count(cx);
        if count == 0 {
            return matches!(
                status,
                OutlineSidebarStatus::PendingWithLastGood | OutlineSidebarStatus::ErrorWithLastGood
            )
            .then(|| {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_3()
                    .text_center()
                    .text_xs()
                    .text_color(palette.text_muted)
                    .child("No headings in the last accepted revision")
                    .into_any_element()
            });
        }
        let row_palette = *palette;
        Some(
            uniform_list(
                "outline-virtual-list",
                count,
                cx.processor(move |this, range: Range<usize>, _, cx| {
                    range
                        .filter_map(|index| this.outline_row_at(index, cx))
                        .map(|(owner, row, active)| {
                            let reveal = row.reveal;
                            let weak = cx.weak_entity();
                            render_outline_row(
                                format!("outline-row-{}", reveal.heading_id.get()).into(),
                                row.title.into(),
                                row.level,
                                active,
                                &row_palette,
                                Rc::new(move |window, cx| {
                                    if let Some(shell) = weak.upgrade() {
                                        shell.update(cx, |this, cx| {
                                            this.outline_row_clicked(owner, reveal, window, cx);
                                        });
                                    }
                                }),
                            )
                        })
                        .collect()
                }),
            )
            .h_full()
            .w_full()
            .track_scroll(&self.outline_scroll)
            .into_any_element(),
        )
    }

    fn outline_row_clicked(
        &mut self,
        owner: OutlineOwner,
        reveal: PreviewRevealRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(debug_assertions)]
        let developer_surface_open = self.developer_surface.is_some();
        #[cfg(not(debug_assertions))]
        let developer_surface_open = false;
        let active_document = self.tabs.active().and_then(|session_id| {
            self.sessions
                .get(&session_id)
                .map(|session| (session_id, session.preview_generation()))
        });
        let current_owner = visible_outline_owner(
            developer_surface_open,
            self.state.active_surface,
            self.showing_welcome,
            self.source_editor_demo.read(cx).preview_generation(),
            active_document,
        );
        let owner_is_current = current_owner == Some(owner);
        if !owner_is_current {
            eprintln!("Umark outline activation ignored: reason=stale-owner owner={owner:?}");
            return;
        }
        if matches!(owner, OutlineOwner::Development(_)) {
            let moved = self
                .source_editor_demo
                .update(cx, |demo, cx| match demo.view_mode() {
                    SourceEditorDevelopmentViewMode::Source => {
                        demo.reveal_source_heading(reveal, window, cx)
                    }
                    SourceEditorDevelopmentViewMode::Preview => {
                        demo.reveal_preview_heading(reveal, cx)
                    }
                });
            if !moved {
                self.record_shell_error(
                    String::from("The selected Outline row is no longer current."),
                    cx,
                );
            }
            return;
        }
        let Some(active) = self.tabs.active() else {
            return;
        };
        let Some((mode, source_focused, accepted_revision, document, rich, editor, preview)) =
            self.sessions.get(&active).and_then(|session| {
                let revision = session.analysis().current_revision()?;
                match &session.load_state {
                    DocumentLoadState::Ready { session: ready, .. } => Some((
                        session.view_mode(),
                        session.source_focused(),
                        revision,
                        ready.document().clone(),
                        ready.rich_editor().clone(),
                        ready.source_editor().clone(),
                        ready.preview().clone(),
                    )),
                    _ => None,
                }
            })
        else {
            return;
        };
        let before = document.read(cx).revision();
        let targets = outline_reveal_targets(mode, source_focused);
        if (targets.rich || targets.source) && before != accepted_revision {
            self.record_shell_error(
                String::from(
                    "The selected Outline source span belongs to an older document revision.",
                ),
                cx,
            );
            return;
        }
        if targets.preview {
            let revealed =
                preview.update(cx, |preview, cx| preview.reveal_node(reveal.heading_id, cx));
            if !revealed {
                self.record_shell_error(
                    format!(
                        "Outline/Preview node mapping invariant failed: session={} generation={} node={}",
                        active.get(),
                        owner_generation(owner).get(),
                        reveal.heading_id.get()
                    ),
                    cx,
                );
                return;
            }
        }
        if targets.source {
            let selection = Selection::collapsed_at(reveal.source_span.start(), AnchorBias::After);
            editor.update(cx, |editor, cx| {
                editor.set_selection(selection, cx);
                editor.reveal_offset(reveal.source_span.start().get(), cx);
                if targets.focus_source {
                    editor.focus(window, cx);
                }
            });
            if mode == DocumentViewMode::Split
                && self
                    .sessions
                    .get_mut(&active)
                    .is_some_and(|session| session.set_source_focused(true))
            {
                self.mark_document_view_state_changed(active, cx);
            }
        } else if targets.rich {
            let selection = Selection::collapsed_at(reveal.source_span.start(), AnchorBias::After);
            let revealed = rich.update(cx, |editor, cx| {
                let selected = editor.set_selection(selection, cx);
                let revealed = editor.reveal_source_span(reveal.source_span, cx);
                if targets.focus_rich {
                    editor.focus(window, cx);
                }
                selected.map(|_| revealed)
            });
            if let Err(error) = revealed {
                self.record_shell_error(
                    format!("Outline/Rich source mapping invariant failed: {error}"),
                    cx,
                );
                return;
            }
        } else if targets.preview {
            cx.focus_view(&preview, window);
        }
        if document.read(cx).revision() != before {
            self.record_shell_error(
                String::from("Outline navigation unexpectedly changed the document revision."),
                cx,
            );
        }
    }

    fn render_rich_menu_adapter(
        &self,
        editor: Entity<RichEditor>,
        surface: gpui::AnyElement,
        product_session: Option<DocumentSessionId>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let (focus, read_only) = editor.read_with(cx, |editor, cx| {
            (editor.focus_handle(cx), editor.is_read_only())
        });
        let policy = rich_menu_adapter_policy(read_only);
        let undo_focus = focus.clone();
        let redo_focus = focus.clone();
        let cut_focus = focus.clone();
        let copy_focus = focus.clone();
        let paste_focus = focus.clone();
        let paste_session = product_session;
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
                    copy_focus.dispatch_action(&RichCopy, window, cx);
                }
            }))
            .on_action(cx.listener(move |_, _: &MenuSelectAll, window, cx| {
                if select_all_focus.is_focused(window) {
                    select_all_focus.dispatch_action(&RichSelectAll, window, cx);
                }
            }))
            .when_some(product_session, |adapter, session_id| {
                adapter
                    .on_action(cx.listener(move |this, _: &MenuFind, window, cx| {
                        if find_focus.is_focused(window) {
                            this.route_product_find_to_source(
                                session_id,
                                ProductFindCommand::Open,
                                window,
                                cx,
                            );
                        }
                    }))
                    .on_action(cx.listener(move |this, _: &MenuFindNext, window, cx| {
                        if find_next_focus.is_focused(window) {
                            this.route_product_find_to_source(
                                session_id,
                                ProductFindCommand::Next,
                                window,
                                cx,
                            );
                        }
                    }))
                    .on_action(cx.listener(move |this, _: &MenuFindPrevious, window, cx| {
                        if find_previous_focus.is_focused(window) {
                            this.route_product_find_to_source(
                                session_id,
                                ProductFindCommand::Previous,
                                window,
                                cx,
                            );
                        }
                    }))
            })
            .when(policy.mutation_actions, |adapter| {
                adapter
                    .on_action(cx.listener(move |_, _: &MenuUndo, window, cx| {
                        if undo_focus.is_focused(window) {
                            undo_focus.dispatch_action(&RichUndo, window, cx);
                        }
                    }))
                    .on_action(cx.listener(move |_, _: &MenuRedo, window, cx| {
                        if redo_focus.is_focused(window) {
                            redo_focus.dispatch_action(&RichRedo, window, cx);
                        }
                    }))
                    .on_action(cx.listener(move |_, _: &MenuCut, window, cx| {
                        if cut_focus.is_focused(window) {
                            cut_focus.dispatch_action(&RichCut, window, cx);
                        }
                    }))
                    .on_action(cx.listener(move |this, _: &MenuPaste, window, cx| {
                        if paste_focus.is_focused(window) {
                            if let Some(session_id) = paste_session {
                                this.paste_images_or_dispatch_rich(session_id, window, cx);
                            } else {
                                paste_focus.dispatch_action(&RichPaste, window, cx);
                            }
                        }
                    }))
            })
            .child(surface)
            .into_any_element()
    }

    fn render_preview_menu_adapter(
        &self,
        session_id: DocumentSessionId,
        preview: Entity<NativePreview>,
        surface: gpui::AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let focus = preview.read(cx).focus_handle(cx);
        let paste_focus = focus.clone();
        let find_focus = focus.clone();
        let find_next_focus = focus.clone();
        let find_previous_focus = focus;
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .on_action(cx.listener(move |this, _: &MenuPaste, window, cx| {
                if paste_focus.is_focused(window) {
                    this.record_shell_notice(
                        String::from(
                            "Preview is read-only. Switch to Edit or Split to insert images.",
                        ),
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(move |this, _: &MenuFind, window, cx| {
                if find_focus.is_focused(window) {
                    this.route_product_find_to_source(
                        session_id,
                        ProductFindCommand::Open,
                        window,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(move |this, _: &MenuFindNext, window, cx| {
                if find_next_focus.is_focused(window) {
                    this.route_product_find_to_source(
                        session_id,
                        ProductFindCommand::Next,
                        window,
                        cx,
                    );
                }
            }))
            .on_action(cx.listener(move |this, _: &MenuFindPrevious, window, cx| {
                if find_previous_focus.is_focused(window) {
                    this.route_product_find_to_source(
                        session_id,
                        ProductFindCommand::Previous,
                        window,
                        cx,
                    );
                }
            }))
            .child(surface)
            .into_any_element()
    }

    fn render_source_document_surface(
        &self,
        active: DocumentSessionId,
        session: &UiDocumentSession,
        palette: &ShellPalette,
        _cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(surface) = self.source_surfaces.get(&active) else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.content_background)
                .text_color(palette.destructive)
                .child("Source editor surface unavailable")
                .into_any_element();
        };
        let DocumentLoadState::Ready { .. } = &session.load_state else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.content_background)
                .text_color(palette.destructive)
                .child("Source editor session unavailable")
                .into_any_element();
        };
        surface.clone().into_any_element()
    }

    fn render_rich_document_surface(
        &self,
        session_id: DocumentSessionId,
        session: &UiDocumentSession,
        palette: &ShellPalette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match &session.load_state {
            DocumentLoadState::Ready { session, .. } => self.render_rich_menu_adapter(
                session.rich_editor().clone(),
                session.rich_editor().clone().into_any_element(),
                Some(session_id),
                cx,
            ),
            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.content_background)
                .text_color(palette.destructive)
                .child("Rich Editor surface unavailable")
                .into_any_element(),
        }
    }

    fn render_split_document_surface(
        &self,
        active: DocumentSessionId,
        session: &UiDocumentSession,
        source_ratio: crate::split_layout::SplitRatio,
        palette: &ShellPalette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let source = self.render_source_document_surface(active, session, palette, cx);
        let preview = self.render_native_preview_surface(active, session, palette, cx);
        h_flex()
            .id(("document-split", active.get()))
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .on_drag_move::<SplitResizeDrag>(cx.listener(Self::resize_split_drag))
            .child(
                div()
                    .h_full()
                    .min_w(px(MIN_SPLIT_PANE_WIDTH))
                    .min_h_0()
                    .flex_basis(DefiniteLength::Fraction(source_ratio.get()))
                    .overflow_hidden()
                    .child(source),
            )
            .child(render_split_divider(active, palette))
            .child(
                div()
                    .h_full()
                    .min_w(px(MIN_SPLIT_PANE_WIDTH))
                    .min_h_0()
                    .flex_basis(DefiniteLength::Fraction(1.0 - source_ratio.get()))
                    .overflow_hidden()
                    .child(preview),
            )
            .into_any_element()
    }

    fn render_surface(
        &self,
        palette: &ShellPalette,
        center_width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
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
                DeveloperSurface::RichEditor => self.render_rich_menu_adapter(
                    self.rich_editor_demo.read(cx).editor().clone(),
                    self.rich_editor_demo.clone().into_any_element(),
                    None,
                    cx,
                ),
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
            DocumentLoadState::Ready { .. } => match resolve_document_layout(
                session.view_mode(),
                session.split_ratio(),
                center_width,
                session.source_focused(),
            ) {
                EffectiveDocumentLayout::Edit => {
                    self.render_rich_document_surface(active, session, palette, cx)
                }
                EffectiveDocumentLayout::Source => {
                    self.render_source_document_surface(active, session, palette, cx)
                }
                EffectiveDocumentLayout::Preview => {
                    self.render_native_preview_surface(active, session, palette, cx)
                }
                EffectiveDocumentLayout::Split { source_ratio } => {
                    self.render_split_document_surface(active, session, source_ratio, palette, cx)
                }
            },
            DocumentLoadState::Failed { error, .. } => {
                let retry_id = active;
                let close_id = active;
                render_document_error_surface(
                    title,
                    error.message().into(),
                    palette,
                    error.is_retryable(),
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

    fn render_rich_link_overlay(
        &self,
        palette: &ShellPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let request = self.pending_rich_link_edit.as_ref()?;
        let can_remove = request.existing.is_some();
        let input_focus = self.rich_link_input.read(cx).focus_handle(cx);
        let undo_focus = input_focus.clone();
        let redo_focus = input_focus.clone();
        let cut_focus = input_focus.clone();
        let copy_focus = input_focus.clone();
        let paste_focus = input_focus.clone();
        let select_all_focus = input_focus;
        Some(
            div()
                .id("umark-product-rich-link-overlay")
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .left_0()
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .bg(palette.shadow)
                .child(
                    v_flex()
                        .id("umark-product-rich-link-editor")
                        .w(px(420.0))
                        .max_w_full()
                        .gap_3()
                        .p_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(palette.border)
                        .bg(palette.surface_elevated)
                        .text_color(palette.text_primary)
                        .child(div().text_sm().font_bold().child(request.title()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(palette.text_muted)
                                .child(
                                    "The destination is preserved exactly as Markdown source and is never opened by this dialog.",
                                ),
                        )
                        .children(self.rich_link_error.as_ref().map(|error| {
                            div()
                                .text_xs()
                                .text_color(palette.destructive)
                                .child(error.clone())
                        }))
                        .child(
                            div()
                                .w_full()
                                .rounded_md()
                                .border_1()
                                .border_color(palette.border)
                                .px_2()
                                .py_1()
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
                                .on_action(cx.listener(
                                    move |_, _: &MenuSelectAll, window, cx| {
                                        if select_all_focus.is_focused(window) {
                                            select_all_focus.dispatch_action(
                                                &InputSelectAll,
                                                window,
                                                cx,
                                            );
                                        }
                                    },
                                ))
                                .on_action(cx.listener(
                                    |this, _: &InputEscape, window, cx| {
                                        this.cancel_rich_link_edit(window, cx);
                                    },
                                ))
                                .child(Input::new(&self.rich_link_input)),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .justify_end()
                                .gap_2()
                                .children(can_remove.then(|| {
                                    Button::new("product-rich-link-remove")
                                        .label("Remove Link")
                                        .on_click(cx.listener(Self::remove_rich_link_click))
                                }))
                                .child(
                                    Button::new("product-rich-link-cancel")
                                        .label("Cancel")
                                        .on_click(cx.listener(Self::cancel_rich_link_edit_click)),
                                )
                                .child(
                                    Button::new("product-rich-link-confirm")
                                        .primary()
                                        .label("Confirm")
                                        .on_click(cx.listener(Self::confirm_rich_link_edit_click)),
                                ),
                        ),
                )
                .into_any_element(),
        )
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
                let full_path: SharedString = descriptor
                    .path()
                    .map_or_else(
                        || String::from("Unsaved document · Recovery protected"),
                        |path| path.to_string_lossy().into_owned(),
                    )
                    .into();
                let visual_state = match self.sessions.get(&id).map(|session| &session.load_state) {
                    Some(DocumentLoadState::Loading(_)) | None => DocumentTabVisualState::Loading,
                    Some(DocumentLoadState::Ready { session, .. }) => {
                        DocumentTabVisualState::from_persistence_and_external(
                            session.persistence().state(),
                            session.persistence().external_file_state(),
                        )
                        .unwrap_or(DocumentTabVisualState::SaveFailed)
                    }
                    Some(DocumentLoadState::Failed { .. }) => DocumentTabVisualState::LoadFailed,
                };
                let operations_enabled = !self.file_operation_active
                    && self.save_as_interaction.is_none()
                    && self.sessions.get(&id).is_some_and(|session| {
                        matches!(&session.load_state, DocumentLoadState::Ready { .. })
                    });
                let file_backed = descriptor.path().is_some();
                let activate_weak = weak.clone();
                let close_weak = weak.clone();
                let menu_close_weak = weak.clone();
                let menu_others_weak = weak.clone();
                let menu_right_weak = weak.clone();
                let menu_save_weak = weak.clone();
                let menu_save_as_weak = weak.clone();
                let menu_reveal_weak = weak.clone();
                let menu_trash_weak = weak.clone();
                render_document_tab(
                    format!("document-tab-{}", id.get()).into(),
                    title,
                    full_path,
                    DocumentTabState {
                        active: self.tabs.active() == Some(id),
                        visual: visual_state,
                        operations_enabled,
                        file_backed,
                    },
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
                        save: Rc::new(move |window, cx| {
                            if let Some(shell) = menu_save_weak.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.save_document_by_id(id, window, cx);
                                });
                            }
                        }),
                        save_as: Rc::new(move |window, cx| {
                            if let Some(shell) = menu_save_as_weak.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.save_document_as_by_id(id, window, cx);
                                });
                            }
                        }),
                        reveal: Rc::new(move |_, cx| {
                            if let Some(shell) = menu_reveal_weak.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.reveal_document_in_finder(id, cx);
                                });
                            }
                        }),
                        trash: Rc::new(move |window, cx| {
                            if let Some(shell) = menu_trash_weak.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.request_trash_document(id, window, cx);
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
        let root = self.workspace_ui.root()?.clone();
        let kind = node.kind;
        let depth = node.depth;
        let path = node.path.clone();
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
        let operations_enabled = !self.file_operation_active && self.save_as_interaction.is_none();
        let context_weak = cx.weak_entity();
        let context_identity = WorkspaceTreeContextIdentity { root, path, kind };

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
                .context_menu(move |menu, _, cx| {
                    if let Some(shell) = context_weak.upgrade() {
                        let opened_identity = context_identity.clone();
                        shell.update(cx, |this, cx| {
                            let _ =
                                this.select_workspace_tree_context_identity(&opened_identity, cx);
                        });
                    }
                    let new_file_weak = context_weak.clone();
                    let new_folder_weak = context_weak.clone();
                    let rename_weak = context_weak.clone();
                    let move_weak = context_weak.clone();
                    let reveal_weak = context_weak.clone();
                    let trash_weak = context_weak.clone();
                    let refresh_weak = context_weak.clone();
                    let new_file_identity = context_identity.clone();
                    let new_folder_identity = context_identity.clone();
                    let rename_identity = context_identity.clone();
                    let move_identity = context_identity.clone();
                    let reveal_identity = context_identity.clone();
                    let trash_identity = context_identity.clone();
                    menu.item(
                        PopupMenuItem::new("New Markdown File…")
                            .disabled(!operations_enabled)
                            .on_click(move |_, window, cx| {
                                if let Some(shell) = new_file_weak.upgrade() {
                                    shell.update(cx, |this, cx| {
                                        if this.select_workspace_tree_context_identity(
                                            &new_file_identity,
                                            cx,
                                        ) {
                                            this.new_workspace_markdown_file_action(
                                                &NewWorkspaceMarkdownFile,
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                }
                            }),
                    )
                    .item(
                        PopupMenuItem::new("New Folder…")
                            .disabled(!operations_enabled)
                            .on_click(move |_, window, cx| {
                                if let Some(shell) = new_folder_weak.upgrade() {
                                    shell.update(cx, |this, cx| {
                                        if this.select_workspace_tree_context_identity(
                                            &new_folder_identity,
                                            cx,
                                        ) {
                                            this.new_workspace_folder_action(
                                                &NewWorkspaceFolder,
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                }
                            }),
                    )
                    .item(PopupMenuItem::separator())
                    .item(
                        PopupMenuItem::new("Rename…")
                            .disabled(!operations_enabled)
                            .on_click(move |_, window, cx| {
                                if let Some(shell) = rename_weak.upgrade() {
                                    shell.update(cx, |this, cx| {
                                        if this.select_workspace_tree_context_identity(
                                            &rename_identity,
                                            cx,
                                        ) {
                                            this.rename_workspace_entry_action(
                                                &RenameWorkspaceEntry,
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                }
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Move…")
                            .disabled(!operations_enabled)
                            .on_click(move |_, window, cx| {
                                if let Some(shell) = move_weak.upgrade() {
                                    shell.update(cx, |this, cx| {
                                        if this.select_workspace_tree_context_identity(
                                            &move_identity,
                                            cx,
                                        ) {
                                            this.move_workspace_entry_action(
                                                &MoveWorkspaceEntry,
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                }
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Reveal in Finder").on_click(move |_, window, cx| {
                            if let Some(shell) = reveal_weak.upgrade() {
                                shell.update(cx, |this, cx| {
                                    if this.select_workspace_tree_context_identity(
                                        &reveal_identity,
                                        cx,
                                    ) {
                                        this.reveal_workspace_entry_in_finder_action(
                                            &RevealWorkspaceEntryInFinder,
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            }
                        }),
                    )
                    .item(
                        PopupMenuItem::new("Move to Trash…")
                            .disabled(!operations_enabled)
                            .on_click(move |_, window, cx| {
                                if let Some(shell) = trash_weak.upgrade() {
                                    shell.update(cx, |this, cx| {
                                        if this.select_workspace_tree_context_identity(
                                            &trash_identity,
                                            cx,
                                        ) {
                                            this.trash_workspace_entry_action(
                                                &MoveWorkspaceEntryToTrash,
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                }
                            }),
                    )
                    .item(PopupMenuItem::separator())
                    .item(
                        PopupMenuItem::new("Refresh Workspace").on_click(move |_, window, cx| {
                            if let Some(shell) = refresh_weak.upgrade() {
                                shell.update(cx, |this, cx| {
                                    this.refresh_workspace(window, cx);
                                });
                            }
                        }),
                    )
                })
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
        self.start_pending_relative_link_navigation(window, cx);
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
        let reveal_root_identity = self.workspace_ui.root().cloned();
        let trash_root_identity = reveal_root_identity.clone();
        let mode_state = self.mode_switcher_state(cx);
        let edit_mode_weak = cx.weak_entity();
        let preview_mode_weak = edit_mode_weak.clone();
        let split_mode_weak = edit_mode_weak.clone();
        let mode_handlers = ModeSwitcherHandlers {
            edit: Rc::new(move |_, window, cx| {
                if let Some(shell) = edit_mode_weak.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.set_active_view_mode(DocumentViewMode::Edit, window, cx);
                    });
                }
            }),
            preview: Rc::new(move |_, window, cx| {
                if let Some(shell) = preview_mode_weak.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.set_active_view_mode(DocumentViewMode::Preview, window, cx);
                    });
                }
            }),
            split: Rc::new(move |_, window, cx| {
                if let Some(shell) = split_mode_weak.upgrade() {
                    shell.update(cx, |this, cx| {
                        this.set_active_view_mode(DocumentViewMode::Split, window, cx);
                    });
                }
            }),
        };
        let title_bar = render_workspace_title_bar(
            &palette,
            workspace_title,
            layout.left_visible,
            layout.right_visible,
            mode_state,
            mode_handlers,
            TitleBarHandlers {
                toggle_left: Rc::new(cx.listener(Self::toggle_left_click)),
                open_settings: Rc::new(cx.listener(Self::open_settings_click)),
                toggle_right: Rc::new(cx.listener(Self::toggle_right_click)),
            },
        );
        let surface = self.render_surface(&palette, layout.center_width, cx);
        let tab_bar = self.render_tab_bar(&palette, cx);
        let workspace_tree = self.render_workspace_tree(&palette, cx);
        let outline_status = self.outline_status(cx);
        let outline_content = self.render_outline_content(outline_status, &palette, cx);
        let rich_link_overlay = self.render_rich_link_overlay(&palette, cx);
        let visible_error = self
            .workspace_root_request_error
            .as_ref()
            .map(|error| format!("Workspace root rejected: {error}"))
            .or_else(|| {
                self.workspace_scan_error
                    .as_ref()
                    .map(|error| format!("Workspace scan failed: {error}"))
            })
            .or_else(|| self.workspace_scan_diagnostic.clone())
            .or_else(|| {
                (self.safe_termination_availability() == SafeTerminationAvailability::Unavailable)
                    .then(|| String::from(SAFE_TERMINATION_UNAVAILABLE_DIAGNOSTIC))
            })
            .or_else(|| self.last_shell_error.clone());
        let visible_notice = visible_error
            .is_none()
            .then(|| self.last_shell_notice.clone())
            .flatten();
        let visible_image_progress = self.tabs.active().and_then(|session_id| {
            self.image_import_progress
                .get(&session_id)
                .map(|(_, count)| format!("Importing {count} image(s)…"))
        });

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
            .on_action(cx.listener(Self::new_document_action))
            .on_action(cx.listener(Self::new_workspace_markdown_file_action))
            .on_action(cx.listener(Self::new_workspace_folder_action))
            .on_action(cx.listener(Self::open_folder_action))
            .on_action(cx.listener(Self::save_document_action))
            .on_action(cx.listener(Self::save_document_as_action))
            .on_action(cx.listener(Self::close_current_tab_action))
            .on_action(cx.listener(Self::close_other_tabs_action))
            .on_action(cx.listener(Self::close_tabs_to_right_action))
            .on_action(cx.listener(Self::next_tab_action))
            .on_action(cx.listener(Self::previous_tab_action))
            .on_action(cx.listener(Self::refresh_workspace_action))
            .on_action(cx.listener(Self::reveal_in_finder_action))
            .on_action(cx.listener(Self::reveal_workspace_entry_in_finder_action))
            .on_action(cx.listener(Self::rename_workspace_entry_action))
            .on_action(cx.listener(Self::move_workspace_entry_action))
            .on_action(cx.listener(Self::trash_workspace_entry_action))
            .on_action(cx.listener(Self::trash_active_document_action))
            .on_action(cx.listener(Self::open_selected_workspace_entry_action))
            .on_action(cx.listener(Self::quit_action))
            .when(cfg!(debug_assertions), |root| {
                #[cfg(debug_assertions)]
                {
                    root.on_action(cx.listener(Self::request_native_termination_action))
                }
                #[cfg(not(debug_assertions))]
                {
                    root
                }
            })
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
                            WorkspaceSidebarHandlers {
                                open_folder: Rc::new(cx.listener(Self::open_folder_click)),
                                refresh: Rc::new(cx.listener(Self::refresh_workspace_click)),
                                reveal_root: {
                                    let captured = reveal_root_identity.clone();
                                    Rc::new(cx.listener(move |this, _, _, cx| {
                                        this.reveal_captured_workspace_root(captured.as_ref(), cx);
                                    }))
                                },
                                trash_root: {
                                    let captured = trash_root_identity.clone();
                                    Rc::new(cx.listener(move |this, _, window, cx| {
                                        this.trash_captured_workspace_root(
                                            captured.as_ref(),
                                            window,
                                            cx,
                                        );
                                    }))
                                },
                                collapse: Rc::new(cx.listener(Self::toggle_left_click)),
                            },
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
                            outline_status,
                            outline_content,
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
            .children(visible_image_progress.map(|message| {
                div()
                    .absolute()
                    .top(px(52.0))
                    .right_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(palette.selection)
                    .text_color(palette.text_primary)
                    .text_sm()
                    .child(message)
            }))
            .children(visible_error.map(|message| {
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
            }))
            .children(visible_notice.map(|message| {
                div()
                    .absolute()
                    .bottom_2()
                    .left_2()
                    .right_2()
                    .p_2()
                    .rounded_md()
                    .bg(palette.selection)
                    .text_color(palette.text_primary)
                    .text_sm()
                    .child(message)
            }))
            .children(rich_link_overlay);

        #[cfg(debug_assertions)]
        let root = {
            root.on_action(cx.listener(Self::show_ime_spike_action))
                .on_action(cx.listener(Self::show_low_level_input_spike_action))
                .on_action(cx.listener(Self::show_rich_editor_development_action))
        };

        root
    }
}

fn collect_file_watch_targets(
    workspace_root: Option<&WorkspaceRoot>,
    tabs: &TabModel,
    excluded_sessions: &HashSet<DocumentSessionId>,
) -> Vec<FileWatchTarget> {
    let mut targets = Vec::new();
    if let Some(root) = workspace_root {
        targets.push(FileWatchTarget::workspace_root(
            root.canonical_path().to_path_buf(),
        ));
    }
    for descriptor in tabs.tabs() {
        if excluded_sessions.contains(&descriptor.id) {
            continue;
        }
        let Some(path) = descriptor.canonical_path() else {
            continue;
        };
        if workspace_root.is_some_and(|root| root.contains(path)) {
            continue;
        }
        targets.push(FileWatchTarget::loose_file(path.to_path_buf()));
    }
    targets.sort();
    targets.dedup();
    targets
}

fn file_watch_targets_cover_path(targets: &[FileWatchTarget], path: &Path) -> bool {
    targets.iter().any(|target| match target {
        FileWatchTarget::WorkspaceRoot(root) => path == root || path.starts_with(root),
        FileWatchTarget::LooseFile(file) => path == file,
    })
}

fn normalized_file_event_paths(event: &NormalizedFileEvent) -> Vec<&Path> {
    let mut paths = event.primary_path().into_iter().collect::<Vec<_>>();
    if let NormalizedFileEventKind::Renamed {
        destination: Some(destination),
        ..
    } = event.kind()
    {
        paths.push(destination.as_path());
    }
    paths
}

const fn normalized_event_requires_tree_refresh(event: &NormalizedFileEvent) -> bool {
    matches!(
        event.kind(),
        NormalizedFileEventKind::Created
            | NormalizedFileEventKind::Removed
            | NormalizedFileEventKind::Renamed { .. }
            | NormalizedFileEventKind::RescanRequired
            | NormalizedFileEventKind::BackendError { .. }
    )
}

fn event_affects_workspace_root(event: &NormalizedFileEvent, root: Option<&WorkspaceRoot>) -> bool {
    let Some(root) = root else {
        return false;
    };
    let paths = normalized_file_event_paths(event);
    paths.is_empty() || paths.into_iter().any(|path| root.contains(path))
}

fn ready_file_session_ids(
    sessions: &HashMap<DocumentSessionId, UiDocumentSession>,
) -> Vec<DocumentSessionId> {
    sessions
        .iter()
        .filter_map(|(session_id, session)| match &session.load_state {
            DocumentLoadState::Ready { session, .. }
                if session.persistence().target().is_some()
                    && session.persistence().file_revision().is_some() =>
            {
                Some(*session_id)
            }
            DocumentLoadState::Ready { .. }
            | DocumentLoadState::Loading(_)
            | DocumentLoadState::Failed { .. } => None,
        })
        .collect()
}

fn outline_status_for_analysis(
    state: &DocumentAnalysisState,
    rows_empty: bool,
    has_last_good: bool,
) -> OutlineSidebarStatus {
    match state {
        DocumentAnalysisState::Unparsed => OutlineSidebarStatus::Parsing,
        DocumentAnalysisState::Pending { .. } if has_last_good => {
            OutlineSidebarStatus::PendingWithLastGood
        }
        DocumentAnalysisState::Pending { .. } => OutlineSidebarStatus::Parsing,
        DocumentAnalysisState::Ready { .. } if rows_empty => OutlineSidebarStatus::NoHeadings,
        DocumentAnalysisState::Ready { .. } => OutlineSidebarStatus::Ready,
        DocumentAnalysisState::Failed {
            last_good: Some(_), ..
        } => OutlineSidebarStatus::ErrorWithLastGood,
        DocumentAnalysisState::Failed {
            last_good: None, ..
        } => OutlineSidebarStatus::ParseError,
    }
}

const fn owner_generation(owner: OutlineOwner) -> PreviewDocumentGeneration {
    match owner {
        OutlineOwner::Development(generation) | OutlineOwner::Document { generation, .. } => {
            generation
        }
    }
}

fn preview_projection_invariant_error(
    session_id: DocumentSessionId,
    generation: PreviewDocumentGeneration,
    revision: umark_document::DocumentRevision,
    projected: bool,
) -> Option<String> {
    (!projected).then(|| {
        format!(
            "Accepted Preview projection did not replace the render document: session={} generation={} revision={}",
            session_id.get(),
            generation.get(),
            revision.get()
        )
    })
}

fn visible_outline_owner(
    developer_surface_open: bool,
    shell_surface: ShellSurface,
    showing_welcome: bool,
    development_generation: PreviewDocumentGeneration,
    active_document: Option<(DocumentSessionId, PreviewDocumentGeneration)>,
) -> Option<OutlineOwner> {
    if developer_surface_open {
        return None;
    }
    if shell_surface == ShellSurface::SourceEditorDevelopment {
        return Some(OutlineOwner::Development(development_generation));
    }
    if showing_welcome {
        return None;
    }
    active_document.map(|(session_id, generation)| OutlineOwner::Document {
        session_id,
        generation,
    })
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

fn prepare_save_as_target(mut display_path: PathBuf) -> Result<PreparedSaveAsTarget, String> {
    if display_path.extension().is_none() {
        display_path.set_extension("md");
    }
    if !is_markdown_path(&display_path) {
        return Err(format!(
            "Save As requires a Markdown extension (.md, .markdown, .mdown, .mkd, or .mkdn): {}",
            display_path.display()
        ));
    }
    let file_name = display_path.file_name().ok_or_else(|| {
        format!(
            "Save As target has no usable file name: {}",
            display_path.display()
        )
    })?;
    let parent = display_path.parent().ok_or_else(|| {
        format!(
            "Save As target has no usable parent directory: {}",
            display_path.display()
        )
    })?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let canonical_parent = std::fs::canonicalize(parent).map_err(|error| {
        format!(
            "Save As parent directory could not be resolved at {}: {error}",
            parent.display()
        )
    })?;
    let proposed_canonical_path = canonical_parent.join(file_name);
    let (canonical_path, precondition) = match read_file_revision_blocking(&proposed_canonical_path)
    {
        Ok(revision) => {
            let canonical_path =
                std::fs::canonicalize(&proposed_canonical_path).map_err(|error| {
                    format!(
                        "Existing Save As target could not be canonicalized at {}: {error}",
                        proposed_canonical_path.display()
                    )
                })?;
            (canonical_path, SavePrecondition::Unmodified(revision))
        }
        Err(FileIoError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            (proposed_canonical_path, SavePrecondition::Missing)
        }
        Err(error) => {
            return Err(format!(
                "Save As target could not be inspected safely at {}: {error}",
                proposed_canonical_path.display()
            ));
        }
    };
    Ok(PreparedSaveAsTarget {
        display_path,
        canonical_path,
        precondition,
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

#[derive(Clone, Copy)]
struct RestoreUserTouches<'a> {
    shell_preferences: bool,
    autosave_preferences: bool,
    workspace_root: bool,
    workspace_expansion: bool,
    tabs: bool,
    document_views: &'a HashSet<PersistedDocumentViewIdentity>,
}

fn merge_restore_with_user_state(
    mut saved: PersistedApplicationStateV4,
    current: PersistedApplicationStateV4,
    touched: RestoreUserTouches<'_>,
) -> (PersistedApplicationStateV4, bool) {
    if touched.shell_preferences {
        saved.shell = current.shell;
    }
    if touched.autosave_preferences {
        saved.autosave = current.autosave;
    }
    if touched.workspace_root {
        saved.workspace.root = current.workspace.root;
        saved.workspace.expanded_directories = current.workspace.expanded_directories.clone();
    } else if touched.workspace_expansion {
        saved.workspace.expanded_directories = current.workspace.expanded_directories.clone();
    }

    let mut tabs_truncated = false;
    if touched.tabs {
        let (open_tabs, active_tab, truncated) =
            bounded_user_tab_state(current.workspace.open_tabs, current.workspace.active_tab);
        saved.workspace.open_tabs = open_tabs;
        saved.workspace.active_tab = active_tab;
        tabs_truncated = truncated;
    }

    let open_paths = saved
        .workspace
        .open_tabs
        .iter()
        .cloned()
        .collect::<HashSet<_>>();
    let mut merged_views = saved
        .document_views
        .into_iter()
        .filter(|view| match &view.identity {
            PersistedDocumentViewIdentity::File { path } => open_paths.contains(path),
            PersistedDocumentViewIdentity::Recovery { .. } => true,
        })
        .map(|view| (view.identity.clone(), view))
        .collect::<HashMap<_, _>>();
    for identity in touched.document_views {
        merged_views.remove(identity);
    }
    for view in current.document_views {
        if matches!(
            &view.identity,
            PersistedDocumentViewIdentity::File { path } if !open_paths.contains(path)
        ) {
            continue;
        }
        if touched.document_views.contains(&view.identity)
            || !merged_views.contains_key(&view.identity)
        {
            merged_views.insert(view.identity.clone(), view);
        }
    }
    let mut document_views = saved
        .workspace
        .open_tabs
        .iter()
        .filter_map(|path| merged_views.remove(&PersistedDocumentViewIdentity::file(path.clone())))
        .collect::<Vec<_>>();
    let mut recovery_views = merged_views
        .into_iter()
        .filter_map(|(identity, view)| match identity {
            PersistedDocumentViewIdentity::Recovery { recovery_id } => Some((recovery_id, view)),
            PersistedDocumentViewIdentity::File { .. } => None,
        })
        .collect::<Vec<_>>();
    recovery_views.sort_by(|left, right| left.0.cmp(&right.0));
    document_views.extend(recovery_views.into_iter().map(|(_, view)| view));
    saved.document_views = document_views;
    (saved, tabs_truncated)
}

const fn persisted_document_view_mode(mode: DocumentViewMode) -> PersistedDocumentViewMode {
    match mode {
        DocumentViewMode::Edit => PersistedDocumentViewMode::Edit,
        DocumentViewMode::Preview => PersistedDocumentViewMode::Preview,
        DocumentViewMode::Split => PersistedDocumentViewMode::Split,
    }
}

const fn restored_document_view_mode(mode: PersistedDocumentViewMode) -> DocumentViewMode {
    match mode {
        PersistedDocumentViewMode::Edit => DocumentViewMode::Edit,
        PersistedDocumentViewMode::Preview => DocumentViewMode::Preview,
        PersistedDocumentViewMode::Split => DocumentViewMode::Split,
    }
}

const fn persisted_split_focus(source_focused: bool) -> PersistedSplitFocus {
    if source_focused {
        PersistedSplitFocus::Source
    } else {
        PersistedSplitFocus::Preview
    }
}

const fn restored_source_focused(focus: PersistedSplitFocus) -> bool {
    match focus {
        PersistedSplitFocus::Source => true,
        PersistedSplitFocus::Preview => false,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct OutlineRevealTargets {
    rich: bool,
    source: bool,
    preview: bool,
    focus_rich: bool,
    focus_source: bool,
}

const fn outline_reveal_targets(
    mode: DocumentViewMode,
    _source_focused: bool,
) -> OutlineRevealTargets {
    match mode {
        DocumentViewMode::Edit => OutlineRevealTargets {
            rich: true,
            source: false,
            preview: false,
            focus_rich: true,
            focus_source: false,
        },
        DocumentViewMode::Preview => OutlineRevealTargets {
            rich: false,
            source: false,
            preview: true,
            focus_rich: false,
            focus_source: false,
        },
        DocumentViewMode::Split => OutlineRevealTargets {
            rich: false,
            source: true,
            preview: true,
            focus_rich: false,
            focus_source: true,
        },
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DocumentFocusTarget {
    Rich,
    Source,
    Preview,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DocumentEditOrigin {
    Source,
    Rich,
    Attachment,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DocumentPane {
    Source,
    Preview,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProductFindCommand {
    Open,
    Next,
    Previous,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct EditorMenuAdapterPolicy {
    mutation_actions: bool,
}

const fn rich_menu_adapter_policy(read_only: bool) -> EditorMenuAdapterPolicy {
    EditorMenuAdapterPolicy {
        mutation_actions: !read_only,
    }
}

const fn source_focused_after_event(current: bool, pane: DocumentPane, focused: bool) -> bool {
    if !focused {
        return current;
    }
    matches!(pane, DocumentPane::Source)
}

const fn document_focus_target(
    mode: DocumentViewMode,
    source_focused: bool,
) -> DocumentFocusTarget {
    match mode {
        DocumentViewMode::Edit => DocumentFocusTarget::Rich,
        DocumentViewMode::Preview => DocumentFocusTarget::Preview,
        DocumentViewMode::Split if source_focused => DocumentFocusTarget::Source,
        DocumentViewMode::Split => DocumentFocusTarget::Preview,
    }
}

const fn persisted_anchor_bias(bias: AnchorBias) -> PersistedAnchorBias {
    match bias {
        AnchorBias::Before => PersistedAnchorBias::Before,
        AnchorBias::After => PersistedAnchorBias::After,
    }
}

const fn restored_anchor_bias(bias: PersistedAnchorBias) -> AnchorBias {
    match bias {
        PersistedAnchorBias::Before => AnchorBias::Before,
        PersistedAnchorBias::After => AnchorBias::After,
    }
}

fn persisted_utf8_offset(value: usize, session_id: DocumentSessionId) -> Option<u64> {
    match u64::try_from(value) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!(
                "Umark state snapshot omitted one UTF-8 position for session {} because it could not be represented: {error}",
                session_id.get()
            );
            None
        }
    }
}

fn persisted_text_anchor(
    anchor: TextAnchor,
    session_id: DocumentSessionId,
) -> Option<PersistedTextAnchor> {
    Some(PersistedTextAnchor {
        utf8_offset: persisted_utf8_offset(anchor.offset.get(), session_id)?,
        bias: persisted_anchor_bias(anchor.bias),
    })
}

fn persisted_selection(
    selection: Selection,
    session_id: DocumentSessionId,
) -> Option<PersistedTextSelection> {
    Some(PersistedTextSelection {
        anchor: persisted_text_anchor(selection.anchor, session_id)?,
        head: persisted_text_anchor(selection.head, session_id)?,
    })
}

fn restored_utf8_offset(document: &DocumentBuffer, requested: u64) -> Utf8Offset {
    let requested = match usize::try_from(requested) {
        Ok(requested) => requested,
        Err(error) => {
            eprintln!(
                "Umark document view restore clamped an architecture-sized UTF-8 offset: {error}"
            );
            usize::MAX
        }
    };
    let mut candidate = requested.min(document.len_bytes());
    loop {
        let offset = Utf8Offset::new(candidate);
        if document.utf8_to_char(offset).is_ok() {
            return offset;
        }
        if candidate == 0 {
            eprintln!(
                "Umark document view restore could not locate a valid UTF-8 boundary; using document start"
            );
            return Utf8Offset::new(0);
        }
        candidate -= 1;
    }
}

fn restored_selection(document: &DocumentBuffer, selection: PersistedTextSelection) -> Selection {
    Selection::new(
        TextAnchor::new(
            restored_utf8_offset(document, selection.anchor.utf8_offset),
            restored_anchor_bias(selection.anchor.bias),
        ),
        TextAnchor::new(
            restored_utf8_offset(document, selection.head.utf8_offset),
            restored_anchor_bias(selection.head.bias),
        ),
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RestoredDocumentPresentation {
    mode: DocumentViewMode,
    source_focused: bool,
    split_ratio: f32,
    source_scroll_x: f32,
    source_scroll_y: f32,
    preview_scroll: PreviewScrollPosition,
    source_selection: Selection,
    rich_selection: Selection,
    rich_scroll: RichScrollPosition,
    outline_heading: Option<Utf8Offset>,
}

fn restored_document_presentation(
    document: &DocumentBuffer,
    restored: &PersistedDocumentViewState,
    session_id: DocumentSessionId,
) -> RestoredDocumentPresentation {
    let preview_index = match usize::try_from(restored.preview_scroll.item_index) {
        Ok(index) => index,
        Err(error) => {
            eprintln!(
                "Umark document view restore clamped Preview item index for session {}: {error}",
                session_id.get()
            );
            usize::MAX
        }
    };
    let source_selection = restored_selection(document, restored.source_selection);
    let rich_selection = restored_selection(document, restored.rich_selection);
    let rich_scroll = restored.rich_scroll_anchor.map_or_else(
        || RichScrollPosition::new(rich_selection.head, 0.0),
        |scroll| {
            RichScrollPosition::new(
                TextAnchor::new(
                    restored_utf8_offset(document, scroll.source_anchor.utf8_offset),
                    restored_anchor_bias(scroll.source_anchor.bias),
                ),
                scroll.offset_within_block,
            )
        },
    );
    RestoredDocumentPresentation {
        mode: restored_document_view_mode(restored.mode),
        source_focused: restored_source_focused(restored.split_focus),
        split_ratio: restored.split_ratio.get(),
        source_scroll_x: restored.source_scroll.offset_x,
        source_scroll_y: restored.source_scroll.offset_y,
        preview_scroll: PreviewScrollPosition::new(
            preview_index,
            restored.preview_scroll.offset_within_item,
        ),
        source_selection,
        rich_selection,
        rich_scroll,
        outline_heading: restored
            .outline_heading_utf8_offset
            .map(|offset| restored_utf8_offset(document, offset)),
    }
}

fn bounded_document_view_snapshot(
    mut pending_recovery_views: Vec<PersistedDocumentViewState>,
    live_document_views: Vec<PersistedDocumentViewState>,
    limit: usize,
) -> (Vec<PersistedDocumentViewState>, usize) {
    pending_recovery_views.sort_by(|left, right| left.identity.cmp(&right.identity));
    let capacity = (pending_recovery_views.len() + live_document_views.len()).min(limit);
    let mut seen = HashSet::with_capacity(capacity);
    let mut bounded = Vec::with_capacity(capacity);
    let mut omitted = 0;
    for view in pending_recovery_views
        .into_iter()
        .chain(live_document_views)
    {
        if !seen.insert(view.identity.clone()) {
            continue;
        }
        if bounded.len() < limit {
            bounded.push(view);
        } else {
            omitted += 1;
        }
    }
    (bounded, omitted)
}

fn format_recovery_prompt_detail(
    source: &str,
    source_status: &str,
    captured_revision: u64,
    recovery_id: RecoveryId,
    record_revision: umark_document::FileRevision,
    recovered_bytes: usize,
) -> String {
    let slot = recovery_id.to_hex();
    let record_hash = record_revision.content_hash().to_hex();
    format!(
        "Source: {source}\nStatus: {source_status}\nCaptured document revision: {captured_revision}\nRecovery slot: {}\nRecovery record: {} / {} bytes\n{recovered_bytes} bytes of committed unsaved text. This Recovery format does not store a wall-clock timestamp; revision identity is used instead.",
        &slot[..12],
        &record_hash[..12],
        record_revision.byte_len(),
    )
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DocumentViewRestoreDisposition {
    SkipTouched,
    ApplyReady,
    DeferUntilReady,
}

const fn document_view_restore_disposition(
    was_touched: bool,
    session_ready: bool,
) -> DocumentViewRestoreDisposition {
    if was_touched {
        DocumentViewRestoreDisposition::SkipTouched
    } else if session_ready {
        DocumentViewRestoreDisposition::ApplyReady
    } else {
        DocumentViewRestoreDisposition::DeferUntilReady
    }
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

fn observed_recovery_ids(
    candidate_ids: impl IntoIterator<Item = RecoveryId>,
    diagnostic_ids: impl IntoIterator<Item = Option<RecoveryId>>,
) -> HashSet<RecoveryId> {
    candidate_ids
        .into_iter()
        .chain(diagnostic_ids.into_iter().flatten())
        .collect()
}

const fn folder_drop_epoch_is_current(completion_epoch: u64, current_epoch: u64) -> bool {
    completion_epoch == current_epoch
}

#[derive(Debug)]
struct PreparedRestoreState {
    root: Option<WorkspaceRoot>,
    expanded_directories: Vec<PathBuf>,
    documents: Vec<PreparedDocumentPath>,
    document_views: HashMap<PathBuf, PersistedDocumentViewState>,
    active_canonical_path: Option<PathBuf>,
    diagnostics: Vec<String>,
}

fn prepare_restore_state_blocking(
    state: PersistedApplicationStateV4,
) -> Result<PreparedRestoreState, String> {
    let mut view_by_display_path = state
        .document_views
        .into_iter()
        .filter_map(|view| {
            let path = view.identity.file_path()?.clone();
            Some((path, view))
        })
        .collect::<HashMap<_, _>>();
    let load = state
        .workspace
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
    let mut document_views = HashMap::with_capacity(view_by_display_path.len());
    let mut display_path_by_canonical = HashMap::with_capacity(normalized.open_tabs.len());
    let mut active_canonical_path = None;
    for path in normalized.open_tabs {
        match prepare_document_path_blocking(path.clone()) {
            Ok(document) => {
                if active_display_path.as_ref() == Some(&path) {
                    active_canonical_path = Some(document.canonical_path.clone());
                }
                if let Some(retained_display_path) = display_path_by_canonical
                    .get(&document.canonical_path)
                    .cloned()
                {
                    if let Some(mut view) = view_by_display_path.remove(&path) {
                        view.identity = PersistedDocumentViewIdentity::file(retained_display_path);
                        if document_views
                            .insert(document.canonical_path.clone(), view)
                            .is_some()
                        {
                            diagnostics.push(format!(
                                "Restore found multiple saved presentation records for {} after canonicalization; the final tab-order record was retained under the surviving tab identity.",
                                document.canonical_path.to_string_lossy()
                            ));
                        }
                    }
                    diagnostics.push(format!(
                        "Restore coalesced duplicate tab aliases for {} after canonicalization.",
                        document.canonical_path.to_string_lossy()
                    ));
                    continue;
                }
                display_path_by_canonical.insert(
                    document.canonical_path.clone(),
                    document.display_path.clone(),
                );
                if let Some(mut view) = view_by_display_path.remove(&path) {
                    view.identity =
                        PersistedDocumentViewIdentity::file(document.display_path.clone());
                    document_views.insert(document.canonical_path.clone(), view);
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
        document_views,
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

fn render_split_divider(session_id: DocumentSessionId, palette: &ShellPalette) -> gpui::AnyElement {
    deferred(
        div()
            .relative()
            .h_full()
            .w(px(SPLIT_DIVIDER_WIDTH))
            .flex_none()
            .bg(palette.border_subtle)
            .child(
                div()
                    .id(("document-split-resize-handle", session_id.get()))
                    .absolute()
                    .left(px(-4.0))
                    .top_0()
                    .h_full()
                    .w(px(9.0))
                    .cursor_col_resize()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_drag(SplitResizeDrag { session_id }, |dragged, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| *dragged)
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

fn retarget_path_prefix(path: &Path, source: &Path, destination: &Path) -> Option<PathBuf> {
    if path == source {
        return Some(destination.to_path_buf());
    }
    path.strip_prefix(source)
        .ok()
        .map(|suffix| destination.join(suffix))
}

fn lossless_rename_prompt_default(source: &Path) -> Option<String> {
    source.file_name()?.to_str().map(str::to_owned)
}

fn workspace_root_trash_paths(root: &WorkspaceRoot) -> (PathBuf, PathBuf) {
    (
        root.display_path().to_path_buf(),
        root.canonical_path().to_path_buf(),
    )
}

fn document_trash_paths(descriptor: &umark_workspace::TabDescriptor) -> Option<(PathBuf, PathBuf)> {
    Some((
        descriptor.path()?.to_path_buf(),
        descriptor.canonical_path()?.to_path_buf(),
    ))
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use gpui::TestAppContext;
    use umark_document::{
        EditKind, EditTransaction, FileContentHash, RecoveryStore, SourceSpan, TextEdit,
        TransientEdit, Utf8Offset,
    };

    use super::*;
    use crate::shell_state::ShellUiPreferences;
    use umark_source_editor::actions::{
        SourceEditorCopy, SourceEditorCut, SourceEditorFindOpen, SourceEditorPaste,
        SourceEditorRedo, SourceEditorSelectAll, SourceEditorUndo,
    };

    fn one_pixel_png() -> &'static [u8] {
        &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x64, 0xf8, 0x0f, 0x00, 0x01, 0x05, 0x01, 0x01, 0x27, 0x18, 0xe3, 0x66,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ]
    }

    #[gpui::test]
    fn finder_drop_and_public_clipboard_bitmap_commit_one_transaction_each(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("image-import-shell");
        std::fs::create_dir_all(&scratch)
            .unwrap_or_else(|error| panic!("failed to create image import fixture: {error}"));
        let file = scratch.join("document.md");
        let finder_image = scratch.join("Finder 中文 😀.PNG");
        std::fs::write(&file, b"replace tail")
            .unwrap_or_else(|error| panic!("failed to write image import document: {error}"));
        std::fs::write(&finder_image, one_pixel_png())
            .unwrap_or_else(|error| panic!("failed to write Finder image: {error}"));
        let canonical = std::fs::canonicalize(&file).unwrap_or_else(|error| {
            panic!("failed to canonicalize image import document: {error}")
        });
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load image import document: {error}"));
        let finder_for_window = finder_image.clone();

        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable image import fixture: {error}"));
            let (source, rich) = {
                let session = root
                    .sessions
                    .get_mut(&id)
                    .unwrap_or_else(|| panic!("image import session missing"));
                session.set_view_mode(DocumentViewMode::Split);
                match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => (
                        session.source_editor().clone(),
                        session.rich_editor().clone(),
                    ),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                        panic!("image import session not Ready")
                    }
                }
            };
            root.session_subscriptions.insert(
                id,
                DocumentSessionSubscriptions {
                    _source: cx.subscribe(&source, |_, _, _, _| {}),
                    _source_surface: cx.subscribe(&source, |_, _, _, _| {}),
                    _rich: cx.subscribe(&rich, |_, _, _, _| {}),
                    preview: None,
                },
            );
            source.update(cx, |editor, cx| {
                editor.set_selection(
                    Selection::new(
                        TextAnchor::new(Utf8Offset::new(0), AnchorBias::Before),
                        TextAnchor::new(Utf8Offset::new(7), AnchorBias::After),
                    ),
                    cx,
                );
            });
            root.external_paths_dropped(&ExternalPaths(vec![finder_for_window].into()), window, cx);
            root
        });
        cx.run_until_parked();

        root.update(cx, |root, cx| {
            let id = root
                .tabs
                .active()
                .unwrap_or_else(|| panic!("image import tab disappeared"));
            let session = root
                .sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("image import session disappeared"));
            session.set_view_mode(DocumentViewMode::Edit);
            let ready = match &session.load_state {
                DocumentLoadState::Ready { session, .. } => session,
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                    panic!("image import Ready session disappeared")
                }
            };
            let first_text = ready.document().read(cx).materialize_text();
            assert!(first_text.starts_with("![Finder 中文 😀]("));
            assert!(first_text.ends_with(" tail"));
            assert!(scratch.join("assets/document/Finder 中文 😀.png").exists());
            let end = ready.document().read(cx).len_bytes();
            ready.rich_editor().update(cx, |editor, cx| {
                editor
                    .set_selection(
                        Selection::collapsed_at(Utf8Offset::new(end), AnchorBias::After),
                        cx,
                    )
                    .unwrap_or_else(|error| {
                        panic!("failed to place Rich image selection: {error}")
                    });
            });
            cx.write_to_clipboard(gpui::ClipboardItem {
                entries: vec![gpui::ClipboardEntry::Image(gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    one_pixel_png().to_vec(),
                ))],
            });
        });
        cx.update(|window, app| {
            root.update(app, |root, cx| {
                let id = root
                    .tabs
                    .active()
                    .unwrap_or_else(|| panic!("clipboard image tab disappeared"));
                root.paste_images_or_dispatch_rich(id, window, cx);
            });
        });
        cx.run_until_parked();

        root.read_with(cx, |root, cx| {
            let id = root
                .tabs
                .active()
                .unwrap_or_else(|| panic!("clipboard result tab disappeared"));
            let text = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.document().read(cx).materialize_text())
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("clipboard image document disappeared"));
            assert!(text.contains("![pasted-image-1-1]("));
            assert!(
                scratch
                    .join("assets/document/pasted-image-1-1.png")
                    .exists()
            );
            assert!(root.image_import_progress.is_empty());
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean image import fixture: {error}"));
    }

    #[test]
    fn file_watch_targets_use_one_recursive_root_and_only_outside_loose_files()
    -> Result<(), Box<dyn std::error::Error>> {
        let root_path = scratch_directory("watch-target-root");
        let loose_root = scratch_directory("watch-target-loose");
        std::fs::create_dir_all(&root_path)?;
        std::fs::create_dir_all(&loose_root)?;
        let inside = root_path.join("inside.md");
        let loose = loose_root.join("loose.md");
        std::fs::write(&inside, b"inside")?;
        std::fs::write(&loose, b"loose")?;
        let root = WorkspaceRoot::from_path_blocking(&root_path)?;
        let inside = std::fs::canonicalize(inside)?;
        let loose = std::fs::canonicalize(loose)?;
        let mut tabs = TabModel::new();
        tabs.open_or_focus(inside.clone(), inside)?;
        tabs.open_or_focus(loose.clone(), loose.clone())?;
        tabs.open_or_focus(loose.clone(), loose.clone())?;

        let targets = collect_file_watch_targets(Some(&root), &tabs, &HashSet::new());
        assert_eq!(targets.len(), 2);
        assert!(targets.contains(&FileWatchTarget::workspace_root(
            root.canonical_path().to_path_buf()
        )));
        assert!(targets.contains(&FileWatchTarget::loose_file(loose)));

        std::fs::remove_dir_all(root_path)?;
        std::fs::remove_dir_all(loose_root)?;
        Ok(())
    }

    #[test]
    fn deleted_tabs_do_not_poison_watcher_targets_after_one_tab_save_as()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut tabs = TabModel::new();
        let first_path = PathBuf::from("/missing/trashed-workspace/first.md");
        let second_path = PathBuf::from("/missing/trashed-workspace/second.md");
        let first = tabs.open_or_focus(first_path.clone(), first_path)?.id;
        let second = tabs.open_or_focus(second_path.clone(), second_path)?.id;
        let mut excluded = HashSet::from([first, second]);

        assert!(collect_file_watch_targets(None, &tabs, &excluded).is_empty());

        let saved_as = PathBuf::from("/existing/new-location/first.md");
        tabs.retarget_file(first, saved_as.clone(), saved_as.clone())?;
        excluded.remove(&first);
        assert_eq!(
            collect_file_watch_targets(None, &tabs, &excluded),
            vec![FileWatchTarget::loose_file(saved_as)]
        );
        Ok(())
    }

    #[test]
    fn file_watch_shutdown_job_is_send_for_background_join() {
        fn assert_send<T: Send>() {}
        assert_send::<FileWatchShutdownJob>();
    }

    #[test]
    fn file_watch_shutdown_job_joins_every_owned_stop_handle() {
        let stops = vec![
            FileWatchService::start()
                .unwrap_or_else(|error| panic!("first test watcher should start: {error}"))
                .begin_stop(),
            FileWatchService::start()
                .unwrap_or_else(|error| panic!("second test watcher should start: {error}"))
                .begin_stop(),
        ];

        FileWatchShutdownJob { stops }
            .run()
            .unwrap_or_else(|error| panic!("shutdown barrier should join every stop: {error}"));
    }

    #[gpui::test]
    fn file_watch_shutdown_handoff_is_a_terminal_tombstone_and_includes_retirements(
        cx: &mut TestAppContext,
    ) {
        let (_root, _cx) = cx.add_window_view(|window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("empty-shell review should start: {error}"));
            root.cancel_native_termination_review(window, cx);
            assert!(
                !root.file_watch_shutdown_committed,
                "Cancel before watcher handoff must leave the runtime restartable"
            );
            root.file_watch_service = Some(
                FileWatchService::start()
                    .unwrap_or_else(|error| panic!("active test watcher should start: {error}")),
            );
            let retiring = FileWatchService::start()
                .unwrap_or_else(|error| panic!("retiring test watcher should start: {error}"));
            root.file_watch_retirements.push(retiring.begin_stop());

            let shutdown = root
                .take_file_watch_shutdown_job()
                .unwrap_or_else(|| panic!("active and retiring watchers require a barrier"));
            assert_eq!(shutdown.stops.len(), 2);
            assert!(root.file_watch_shutdown_committed);
            assert!(root.file_watch_retirements.is_empty());
            assert!(root.file_watch_service.is_none());
            assert!(root.ensure_file_watch_runtime(window, cx).is_err());
            assert!(root.take_file_watch_shutdown_job().is_none());
            shutdown
                .run()
                .unwrap_or_else(|error| panic!("test shutdown barrier should join: {error}"));
            root
        });
    }

    #[test]
    fn file_watch_target_plan_coalesces_latest_desired_and_preserves_active_coverage()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = PathBuf::from("/tmp/umark-watch-active");
        let inside = root.join("notes/inside.md");
        let loose = PathBuf::from("/tmp/umark-watch-loose.md");
        let newer = PathBuf::from("/tmp/umark-watch-newer.md");
        let active = vec![FileWatchTarget::workspace_root(root.clone())];
        let desired = vec![
            FileWatchTarget::workspace_root(root.clone()),
            FileWatchTarget::loose_file(loose.clone()),
        ];
        let mut coordinator = FileWatchCoordinator::new()?;
        let submitted = coordinator.prepare_targets(desired.clone())?;
        let latest_desired = vec![
            FileWatchTarget::workspace_root(root.clone()),
            FileWatchTarget::loose_file(newer.clone()),
        ];

        assert_eq!(
            file_watch_target_plan_decision(&active, Some(&submitted), &latest_desired),
            FileWatchTargetPlanDecision::AwaitSubmitted,
            "one native configuration must remain in flight while latest desired coalesces"
        );
        assert_eq!(
            file_watch_target_plan_decision(&active, None, &latest_desired),
            FileWatchTargetPlanDecision::SubmitDesired,
            "a failed submission keeps active and latest desired distinct for retry"
        );
        assert_eq!(
            file_watch_target_plan_decision(&active, None, &active),
            FileWatchTargetPlanDecision::Satisfied
        );
        assert!(file_watch_targets_cover_path(&active, &inside));
        assert!(!file_watch_targets_cover_path(&active, &loose));
        assert!(file_watch_targets_cover_path(
            &[FileWatchTarget::loose_file(loose.clone())],
            &loose
        ));
        assert!(!file_watch_targets_cover_path(
            &[FileWatchTarget::loose_file(loose)],
            &newer
        ));
        Ok(())
    }

    #[test]
    fn path_retarget_is_prefix_exact_and_does_not_touch_siblings() {
        let source = Path::new("/workspace/notes");
        let destination = Path::new("/workspace/archive/notes");
        assert_eq!(
            retarget_path_prefix(
                Path::new("/workspace/notes/中文 😀.md"),
                source,
                destination
            ),
            Some(PathBuf::from("/workspace/archive/notes/中文 😀.md"))
        );
        assert_eq!(
            retarget_path_prefix(source, source, destination),
            Some(destination.to_path_buf())
        );
        assert_eq!(
            retarget_path_prefix(
                Path::new("/workspace/notes-other/a.md"),
                source,
                destination
            ),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn rename_prompt_never_roundtrips_a_non_utf8_filename_through_lossy_text() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let raw_name = OsString::from_vec(vec![b'n', b'o', b't', b'e', 0xff, b'.', b'm', b'd']);
        let source = PathBuf::from("/workspace").join(&raw_name);
        assert!(lossless_rename_prompt_default(&source).is_none());
        assert_eq!(
            source
                .file_name()
                .unwrap_or_else(|| panic!("non-UTF-8 source lost its filename"))
                .as_bytes(),
            raw_name.as_os_str().as_bytes(),
            "a displayed replacement character must never become a rename default"
        );
    }

    #[gpui::test]
    fn stale_tree_context_path_never_falls_back_to_prior_selection_or_starts_an_operation(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("stale-tree-context");
        let workspace = scratch.join("workspace");
        std::fs::create_dir_all(&workspace)
            .unwrap_or_else(|error| panic!("failed to create stale-tree Workspace: {error}"));
        let prior = workspace.join("prior.md");
        let stale = workspace.join("stale.md");
        std::fs::write(&prior, b"prior")
            .unwrap_or_else(|error| panic!("failed to write prior row: {error}"));
        std::fs::write(&stale, b"stale")
            .unwrap_or_else(|error| panic!("failed to write stale row: {error}"));
        let prior = std::fs::canonicalize(&prior)
            .unwrap_or_else(|error| panic!("failed to canonicalize prior row: {error}"));
        let stale = std::fs::canonicalize(&stale)
            .unwrap_or_else(|error| panic!("failed to canonicalize stale row: {error}"));
        let root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to resolve stale-tree Workspace: {error}"));
        let initial_tree = scan_test_workspace(&root);
        let stale_kind = initial_tree
            .node_for_path(&stale)
            .map(|node| node.kind)
            .unwrap_or_else(|| panic!("initial tree omitted stale row"));
        let identity = WorkspaceTreeContextIdentity {
            root: root.clone(),
            path: stale.clone(),
            kind: stale_kind,
        };
        std::fs::remove_file(&stale)
            .unwrap_or_else(|error| panic!("failed to remove stale row: {error}"));
        let refreshed_tree = scan_test_workspace(&root);

        let (_shell, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(root);
            shell
                .workspace_ui
                .apply_tree(initial_tree)
                .unwrap_or_else(|error| panic!("failed to apply initial tree: {error}"));
            shell
                .workspace_ui
                .select_path(&prior)
                .unwrap_or_else(|error| panic!("failed to select prior row: {error}"));
            shell
                .workspace_ui
                .apply_tree(refreshed_tree)
                .unwrap_or_else(|error| panic!("failed to apply refreshed tree: {error}"));

            assert!(!shell.select_workspace_tree_context_identity(&identity, cx));
            assert_eq!(shell.workspace_ui.selected_path(), Some(prior.as_path()));
            assert!(!shell.file_operation_active);
            assert!(prior.exists());
            assert!(!stale.exists());
            assert!(
                shell
                    .last_shell_error
                    .as_deref()
                    .is_some_and(|error| error.contains("file-tree menu is stale"))
            );
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean stale-tree fixture: {error}"));
    }

    #[gpui::test]
    fn stale_workspace_root_menu_never_targets_the_replacement_root(cx: &mut TestAppContext) {
        let scratch = scratch_directory("stale-root-context");
        let old_path = scratch.join("old-root");
        let current_path = scratch.join("current-root");
        std::fs::create_dir_all(&old_path)
            .unwrap_or_else(|error| panic!("failed to create old root: {error}"));
        std::fs::create_dir_all(&current_path)
            .unwrap_or_else(|error| panic!("failed to create current root: {error}"));
        let old_root = WorkspaceRoot::from_path_blocking(&old_path)
            .unwrap_or_else(|error| panic!("failed to resolve old root: {error}"));
        let current_root = WorkspaceRoot::from_path_blocking(&current_path)
            .unwrap_or_else(|error| panic!("failed to resolve current root: {error}"));
        let current_for_window = current_root.clone();

        let (_shell, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(current_for_window.clone());
            shell.trash_captured_workspace_root(Some(&old_root), window, cx);
            assert_eq!(shell.workspace_ui.root(), Some(&current_for_window));
            assert!(!shell.file_operation_active);
            assert!(old_path.is_dir());
            assert!(current_path.is_dir());
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean stale-root fixture: {error}"));
    }

    #[cfg(unix)]
    #[test]
    fn symlink_workspace_root_trash_targets_selected_link_not_canonical_directory()
    -> Result<(), Box<dyn std::error::Error>> {
        let scratch = scratch_directory("symlink-root-trash-identity");
        let target = scratch.join("real-workspace");
        let selected_link = scratch.join("selected-workspace");
        std::fs::create_dir_all(&target)?;
        std::os::unix::fs::symlink(&target, &selected_link)?;
        let root = WorkspaceRoot::from_path_blocking(&selected_link)?;

        let (operation_path, affected_identity) = workspace_root_trash_paths(&root);
        assert_eq!(operation_path, selected_link);
        assert_eq!(affected_identity, std::fs::canonicalize(&target)?);
        assert_ne!(operation_path, affected_identity);
        assert!(target.is_dir());
        let (guard, identity_path) =
            workspace_trash_guard(Some(&root), &operation_path, &affected_identity);
        assert_eq!(guard, Some(root.clone()));
        assert_eq!(
            identity_path,
            Some(root.canonical_path().to_path_buf()),
            "core preflight must bind the selected root symlink and its canonical target"
        );

        let file_target = target.join("note.md");
        let selected_file_link = scratch.join("selected-note.md");
        std::fs::write(&file_target, b"target")?;
        std::os::unix::fs::symlink(&file_target, &selected_file_link)?;
        let mut tabs = TabModel::new();
        let opened = tabs.open_or_focus(
            selected_file_link.clone(),
            std::fs::canonicalize(&file_target)?,
        )?;
        let (document_operation, document_identity) = tabs
            .descriptor(opened.id)
            .and_then(document_trash_paths)
            .ok_or("file-backed descriptor expected")?;
        assert_eq!(document_operation, selected_file_link);
        assert_eq!(document_identity, std::fs::canonicalize(&file_target)?);

        let in_root_alias = root.canonical_path().join("alias.md");
        std::os::unix::fs::symlink(Path::new("note.md"), &in_root_alias)?;
        let (_, identity_path) = workspace_trash_guard(Some(&root), &in_root_alias, &file_target);
        assert_eq!(identity_path, Some(in_root_alias.clone()));

        std::fs::remove_file(operation_path)?;
        std::fs::remove_dir_all(scratch)?;
        Ok(())
    }

    #[cfg(unix)]
    #[gpui::test]
    fn renaming_symlink_file_retargets_display_alias_without_moving_target(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("rename-symlink-file");
        let workspace = scratch.join("workspace");
        std::fs::create_dir_all(&workspace)
            .unwrap_or_else(|error| panic!("failed to create symlink Workspace: {error}"));
        let target = workspace.join("target.md");
        let alias = workspace.join("alias.md");
        let renamed_alias = workspace.join("renamed-alias.md");
        std::fs::write(&target, b"# target\n")
            .unwrap_or_else(|error| panic!("failed to write symlink target: {error}"));
        std::os::unix::fs::symlink(Path::new("target.md"), &alias)
            .unwrap_or_else(|error| panic!("failed to create Markdown symlink: {error}"));
        let workspace_root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to open symlink Workspace: {error}"));
        let canonical_target = std::fs::canonicalize(&target)
            .unwrap_or_else(|error| panic!("failed to canonicalize symlink target: {error}"));
        let loaded = load_utf8_file_blocking(&canonical_target)
            .unwrap_or_else(|error| panic!("failed to load symlink target: {error}"));

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(workspace_root.clone());
            let id = install_ready_test_document(
                &mut shell,
                alias.clone(),
                canonical_target.clone(),
                loaded,
                true,
                window,
                cx,
            );
            let plans = shell
                .prepare_file_operation_retargets(&alias, &renamed_alias)
                .unwrap_or_else(|error| panic!("symlink rename preflight failed: {error}"));
            assert_eq!(plans.len(), 1);
            assert_eq!(plans[0].new_path, renamed_alias);
            assert_eq!(plans[0].new_canonical_path, canonical_target);

            let authorization = WorkspaceSourcePreflightJob::new(workspace_root, alias.clone())
                .run()
                .unwrap_or_else(|error| panic!("symlink authorization failed: {error}"));
            let outcome = WorkspaceFileOperationJob::rename(authorization, "renamed-alias.md")
                .run()
                .unwrap_or_else(|error| panic!("symlink rename failed: {error}"));
            let actual_destination = outcome.destination().to_path_buf();
            let exact_plans = shell
                .prepare_file_operation_retargets(&alias, &actual_destination)
                .unwrap_or_else(|error| panic!("symlink reconciliation failed: {error}"));
            shell
                .apply_file_operation_retargets(&exact_plans, cx)
                .unwrap_or_else(|error| panic!("symlink retarget failed: {error}"));

            let descriptor = shell
                .tabs
                .descriptor(id)
                .unwrap_or_else(|| panic!("symlink tab disappeared"));
            assert_eq!(descriptor.path(), Some(actual_destination.as_path()));
            assert_eq!(
                descriptor.canonical_path(),
                Some(canonical_target.as_path())
            );
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("symlink Ready session disappeared"));
            assert_eq!(
                ready.persistence().target(),
                Some(canonical_target.as_path())
            );
            assert!(target.is_file());
            assert!(!alias.exists());
            assert!(actual_destination.is_symlink());
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean symlink rename fixture: {error}"));
    }

    #[gpui::test]
    fn ten_mib_rename_and_move_preserve_document_editor_preview_and_undo_entities(
        cx: &mut TestAppContext,
    ) {
        const TEN_MIB: usize = 10 * 1024 * 1024;
        let scratch = scratch_directory("file-operation-10-mib");
        let workspace = scratch.join("workspace");
        let notes = workspace.join("notes");
        let archive = workspace.join("archive");
        std::fs::create_dir_all(&notes)
            .unwrap_or_else(|error| panic!("failed to create notes fixture: {error}"));
        std::fs::create_dir_all(&archive)
            .unwrap_or_else(|error| panic!("failed to create archive fixture: {error}"));
        let source = notes.join("large.md");
        std::fs::write(&source, vec![b'a'; TEN_MIB])
            .unwrap_or_else(|error| panic!("failed to write 10 MiB fixture: {error}"));
        let root_identity = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to create Workspace root: {error}"));
        let source = std::fs::canonicalize(source)
            .unwrap_or_else(|error| panic!("failed to canonicalize 10 MiB fixture: {error}"));
        let loaded = load_utf8_file_blocking(&source)
            .unwrap_or_else(|error| panic!("failed to load 10 MiB fixture: {error}"));
        let renamed = notes.join("renamed-large.md");
        let moved = archive.join("renamed-large.md");

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(root_identity.clone());
            let id = install_ready_test_document(
                &mut shell,
                source.clone(),
                source.clone(),
                loaded,
                true,
                window,
                cx,
            );
            let snapshot = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        session.document().read(cx).committed_snapshot().ok()
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("10 MiB committed snapshot missing"));
            let completion = shell
                .sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("10 MiB analysis session missing"))
                .analysis_mut()
                .prepare_default(snapshot)
                .unwrap_or_else(|error| panic!("10 MiB parse preparation failed: {error}"))
                .into_job()
                .unwrap_or_else(|| panic!("10 MiB first parse unexpectedly coalesced"))
                .run();
            assert_eq!(
                shell
                    .sessions
                    .get_mut(&id)
                    .unwrap_or_else(|| panic!("10 MiB analysis session disappeared"))
                    .analysis_mut()
                    .accept_classified(completion),
                AnalysisCompletionAcceptance::Accepted
            );
            let (rich, accepted_parsed) = shell
                .sessions
                .get(&id)
                .and_then(|session| {
                    let parsed = session.analysis().current_parsed()?.clone();
                    match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            Some((session.rich_editor().clone(), parsed))
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    }
                })
                .unwrap_or_else(|| panic!("10 MiB accepted Rich parse missing"));
            assert!(matches!(
                rich.update(cx, |editor, cx| {
                    editor.set_parsed_document(accepted_parsed.clone(), cx)
                }),
                Ok(true)
            ));
            let identities = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        session.document().entity_id(),
                        session.source_editor().entity_id(),
                        session.rich_editor().entity_id(),
                        session.preview().entity_id(),
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("10 MiB Ready session missing"));
            let (source_selection, rich_selection, rich_parsed) = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        session.source_editor().read(cx).selection(),
                        session.rich_editor().read(cx).selection(),
                        session.rich_editor().read(cx).parsed_document().cloned(),
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("10 MiB Ready view state missing"));
            let rich_parsed =
                rich_parsed.unwrap_or_else(|| panic!("10 MiB Rich parse was not installed"));
            assert!(Arc::ptr_eq(&rich_parsed, &accepted_parsed));
            let preview_generation = shell
                .sessions
                .get(&id)
                .map(UiDocumentSession::preview_generation)
                .unwrap_or_else(|| panic!("10 MiB Preview generation missing"));
            let old_path_image_ticket = match shell
                .image_load_coordinator
                .as_mut()
                .unwrap_or_else(|| panic!("10 MiB image coordinator missing"))
                .prepare(id, preview_generation, 10_000)
                .unwrap_or_else(|error| panic!("image request preparation failed: {error}"))
            {
                LocalImageLoadPreparation::Spawn(ticket) => ticket,
                LocalImageLoadPreparation::Coalesced(_) => {
                    panic!("first 10 MiB image request unexpectedly coalesced")
                }
            };
            let _rename_preflight = shell
                .prepare_file_operation_retargets(&source, &renamed)
                .unwrap_or_else(|error| panic!("rename preflight failed: {error}"));
            let rename_authorization =
                WorkspaceSourcePreflightJob::new(root_identity.clone(), source.clone())
                    .run()
                    .unwrap_or_else(|error| panic!("10 MiB rename authorization failed: {error}"));
            let rename =
                WorkspaceFileOperationJob::rename(rename_authorization, "renamed-large.md")
                    .run()
                    .unwrap_or_else(|error| panic!("10 MiB rename failed: {error}"));
            let actual_renamed = rename.destination().to_path_buf();
            let rename_plans = shell
                .prepare_file_operation_retargets(&source, &actual_renamed)
                .unwrap_or_else(|error| panic!("exact rename reconciliation failed: {error}"));
            shell
                .apply_file_operation_retargets(&rename_plans, cx)
                .unwrap_or_else(|error| panic!("rename reconciliation failed: {error}"));
            assert_eq!(
                shell
                    .image_load_coordinator
                    .as_mut()
                    .unwrap_or_else(|| panic!("10 MiB image coordinator missing after rename"))
                    .accept(&old_path_image_ticket, Some(preview_generation)),
                LocalImageLoadAcceptance::StaleGeneration
            );
            let renamed_path_image_ticket = match shell
                .image_load_coordinator
                .as_mut()
                .unwrap_or_else(|| panic!("10 MiB image coordinator missing after invalidation"))
                .prepare(id, preview_generation, 10_000)
                .unwrap_or_else(|error| panic!("renamed image request failed: {error}"))
            {
                LocalImageLoadPreparation::Spawn(ticket) => ticket,
                LocalImageLoadPreparation::Coalesced(_) => {
                    panic!("renamed path image request unexpectedly coalesced")
                }
            };
            assert!(actual_renamed.ends_with(Path::new("notes/renamed-large.md")));

            let _move_preflight = shell
                .prepare_file_operation_retargets(&actual_renamed, &moved)
                .unwrap_or_else(|error| panic!("move preflight failed: {error}"));
            let move_source =
                WorkspaceSourcePreflightJob::new(root_identity.clone(), actual_renamed.clone())
                    .run()
                    .unwrap_or_else(|error| {
                        panic!("10 MiB move source authorization failed: {error}")
                    });
            let move_destination = WorkspaceDirectoryPreflightJob::new(root_identity, archive)
                .run()
                .unwrap_or_else(|error| {
                    panic!("10 MiB move destination authorization failed: {error}")
                });
            let moved_outcome =
                WorkspaceFileOperationJob::move_to_directory(move_source, move_destination)
                    .unwrap_or_else(|error| panic!("10 MiB move authorization failed: {error}"))
                    .run()
                    .unwrap_or_else(|error| panic!("10 MiB move failed: {error}"));
            let actual_moved = moved_outcome.destination().to_path_buf();
            let move_plans = shell
                .prepare_file_operation_retargets(&actual_renamed, &actual_moved)
                .unwrap_or_else(|error| panic!("exact move reconciliation failed: {error}"));
            shell
                .apply_file_operation_retargets(&move_plans, cx)
                .unwrap_or_else(|error| panic!("move reconciliation failed: {error}"));
            assert_eq!(
                shell
                    .image_load_coordinator
                    .as_mut()
                    .unwrap_or_else(|| panic!("10 MiB image coordinator missing after move"))
                    .accept(&renamed_path_image_ticket, Some(preview_generation)),
                LocalImageLoadAcceptance::StaleGeneration
            );
            assert!(actual_moved.ends_with(Path::new("archive/renamed-large.md")));

            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("retargeted 10 MiB Ready session missing"));
            assert_eq!(
                identities,
                (
                    ready.document().entity_id(),
                    ready.source_editor().entity_id(),
                    ready.rich_editor().entity_id(),
                    ready.preview().entity_id(),
                )
            );
            assert_eq!(ready.source_editor().read(cx).selection(), source_selection);
            assert_eq!(ready.rich_editor().read(cx).selection(), rich_selection);
            let current_rich_parsed = ready
                .rich_editor()
                .read(cx)
                .parsed_document()
                .cloned()
                .unwrap_or_else(|| panic!("10 MiB Rich parse disappeared after retarget"));
            assert!(Arc::ptr_eq(&rich_parsed, &current_rich_parsed));
            assert!(ready.document().read(cx).can_undo());
            assert_eq!(
                ready.document().read(cx).len_bytes(),
                TEN_MIB + " dirty".len()
            );
            assert_eq!(ready.persistence().target(), Some(actual_moved.as_path()));
            assert_eq!(
                shell
                    .tabs
                    .descriptor(id)
                    .and_then(|tab| tab.canonical_path()),
                Some(actual_moved.as_path())
            );
            let persisted = shell.persistence_snapshot(cx);
            assert_eq!(persisted.workspace.open_tabs, vec![actual_moved.clone()]);
            assert_eq!(persisted.workspace.active_tab, Some(actual_moved.clone()));
            let watcher_targets =
                collect_file_watch_targets(shell.workspace_ui.root(), &shell.tabs, &HashSet::new());
            assert_eq!(
                watcher_targets,
                vec![FileWatchTarget::workspace_root(
                    shell
                        .workspace_ui
                        .root()
                        .unwrap_or_else(|| panic!("Workspace root disappeared"))
                        .canonical_path()
                        .to_path_buf()
                )]
            );
            assert_eq!(
                std::fs::metadata(&actual_moved)
                    .unwrap_or_else(|error| panic!("moved file missing: {error}"))
                    .len(),
                TEN_MIB as u64
            );
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean 10 MiB fixture: {error}"));
    }

    #[gpui::test]
    fn relative_link_fragment_reveals_heading_and_missing_anchor_keeps_document_open(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("relative-link-anchor");
        std::fs::create_dir_all(&scratch)
            .unwrap_or_else(|error| panic!("failed to create link fixture: {error}"));
        let path = scratch.join("linked.md");
        std::fs::write(&path, b"# Target Heading\n\nBody")
            .unwrap_or_else(|error| panic!("failed to write link fixture: {error}"));
        let canonical = std::fs::canonicalize(&path)
            .unwrap_or_else(|error| panic!("failed to canonicalize link fixture: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load link fixture: {error}"));

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            let id = install_ready_test_document(
                &mut shell,
                canonical.clone(),
                canonical,
                loaded,
                false,
                window,
                cx,
            );
            let snapshot = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.document().read(cx).snapshot())
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("relative-link Ready session missing"));
            let completion = shell
                .sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("relative-link UI session missing"))
                .analysis_mut()
                .prepare_default(snapshot)
                .unwrap_or_else(|error| panic!("relative-link parse preparation failed: {error}"))
                .into_job()
                .unwrap_or_else(|| panic!("relative-link first parse unexpectedly coalesced"))
                .run();
            let acceptance = shell
                .sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("relative-link UI session missing for acceptance"))
                .analysis_mut()
                .accept_classified(completion);
            assert_eq!(acceptance, AnalysisCompletionAcceptance::Accepted);
            let (render_document, preview) = shell
                .sessions
                .get(&id)
                .and_then(|session| {
                    let document = session.analysis().current_render_document()?;
                    let preview = match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => session.preview().clone(),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                            return None;
                        }
                    };
                    Some((document, preview))
                })
                .unwrap_or_else(|| panic!("relative-link accepted render document missing"));
            preview.update(cx, |preview, cx| preview.set_document(render_document, cx));

            shell
                .pending_relative_link_anchors
                .insert(id, String::from("target-heading"));
            shell.reveal_pending_relative_link_anchor(id, cx);
            assert!(!shell.pending_relative_link_anchors.contains_key(&id));
            let selection = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.source_editor().read(cx).selection())
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("relative-link editor missing"));
            assert_eq!(selection.head.offset, Utf8Offset::new(0));

            shell
                .pending_relative_link_anchors
                .insert(id, String::from("missing-heading"));
            shell.reveal_pending_relative_link_anchor(id, cx);
            assert!(!shell.pending_relative_link_anchors.contains_key(&id));
            assert!(shell.last_shell_notice.as_deref().is_some_and(|notice| {
                notice.contains("heading #missing-heading was not found")
            }));
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean link fixture: {error}"));
    }

    #[gpui::test]
    fn late_relative_link_completion_is_rejected_after_source_path_moves(cx: &mut TestAppContext) {
        let scratch = scratch_directory("relative-link-source-move");
        let old_parent = scratch.join("old");
        let new_parent = scratch.join("new");
        std::fs::create_dir_all(&old_parent)
            .unwrap_or_else(|error| panic!("failed to create old parent: {error}"));
        std::fs::create_dir_all(&new_parent)
            .unwrap_or_else(|error| panic!("failed to create new parent: {error}"));
        let source = old_parent.join("document.md");
        let old_target = old_parent.join("other.md");
        let new_target = new_parent.join("other.md");
        std::fs::write(&source, b"[Other](other.md)")
            .unwrap_or_else(|error| panic!("failed to write source: {error}"));
        std::fs::write(&old_target, b"# Old target")
            .unwrap_or_else(|error| panic!("failed to write old target: {error}"));
        std::fs::write(&new_target, b"# New target")
            .unwrap_or_else(|error| panic!("failed to write new target: {error}"));
        let workspace = WorkspaceRoot::from_path_blocking(&scratch)
            .unwrap_or_else(|error| panic!("failed to resolve Workspace: {error}"));
        let canonical_source = std::fs::canonicalize(&source)
            .unwrap_or_else(|error| panic!("failed to canonicalize source: {error}"));
        let loaded = load_utf8_file_blocking(&canonical_source)
            .unwrap_or_else(|error| panic!("failed to load source: {error}"));
        let old_resolution = RelativeMarkdownLink::try_new("other.md")
            .unwrap_or_else(|error| panic!("failed to parse relative link: {error}"))
            .resolve_blocking(&workspace, &canonical_source)
            .unwrap_or_else(|error| panic!("failed to resolve old relative link: {error}"));

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(workspace.clone());
            let id = install_ready_test_document(
                &mut shell,
                canonical_source.clone(),
                canonical_source.clone(),
                loaded,
                true,
                window,
                cx,
            );
            let request = PendingRelativeLinkNavigation {
                source_session_id: id,
                source_preview_generation: shell
                    .sessions
                    .get(&id)
                    .map(UiDocumentSession::preview_generation)
                    .unwrap_or_else(|| panic!("source Preview generation missing")),
                source_canonical_path: canonical_source.clone(),
                destination: String::from("other.md"),
            };
            let move_source =
                WorkspaceSourcePreflightJob::new(workspace.clone(), canonical_source.clone())
                    .run()
                    .unwrap_or_else(|error| panic!("failed to authorize source move: {error}"));
            let move_destination = WorkspaceDirectoryPreflightJob::new(workspace, new_parent)
                .run()
                .unwrap_or_else(|error| panic!("failed to authorize move destination: {error}"));
            let outcome =
                WorkspaceFileOperationJob::move_to_directory(move_source, move_destination)
                    .unwrap_or_else(|error| panic!("failed to prepare source move: {error}"))
                    .run()
                    .unwrap_or_else(|error| panic!("failed to move source: {error}"));
            let moved_source = outcome.destination().to_path_buf();
            let plans = shell
                .prepare_file_operation_retargets(&canonical_source, &moved_source)
                .unwrap_or_else(|error| panic!("failed to prepare move reconciliation: {error}"));
            shell
                .apply_file_operation_retargets(&plans, cx)
                .unwrap_or_else(|error| panic!("failed to reconcile source move: {error}"));

            shell.accept_relative_link_navigation(request, Ok(old_resolution), window, cx);
            assert_eq!(shell.tabs.tabs().len(), 1);
            assert_eq!(
                shell
                    .tabs
                    .descriptor(id)
                    .and_then(|descriptor| descriptor.canonical_path()),
                Some(moved_source.as_path())
            );
            assert!(shell.last_shell_notice.as_deref().is_some_and(|notice| {
                notice.contains("cancelled because the source document moved")
            }));
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean relative-link race fixture: {error}"));
    }

    #[gpui::test]
    fn confirmed_trash_identity_latch_survives_same_byte_watcher_activation(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("trash-same-byte-replacement");
        let workspace = scratch.join("workspace");
        std::fs::create_dir_all(&workspace)
            .unwrap_or_else(|error| panic!("failed to create Trash replacement fixture: {error}"));
        let file = workspace.join("note.md");
        let trashed = scratch.join("trashed-note.md");
        std::fs::write(&file, b"baseline")
            .unwrap_or_else(|error| panic!("failed to write Trash replacement fixture: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize Trash fixture: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load Trash replacement fixture: {error}"));
        let workspace_for_window = workspace.clone();

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            let id = install_ready_test_document(
                &mut shell,
                file.clone(),
                canonical,
                loaded,
                true,
                window,
                cx,
            );
            let revision = shell
                .ready_document_revision(id, cx)
                .unwrap_or_else(|| panic!("dirty Trash replacement revision missing"));
            let (identities, source_selection, rich_selection) = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        (
                            session.document().entity_id(),
                            session.source_editor().entity_id(),
                            session.rich_editor().entity_id(),
                            session.preview().entity_id(),
                        ),
                        session.source_editor().read(cx).selection(),
                        session.rich_editor().read(cx).selection(),
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Trash Ready view identities missing"));
            let preview_generation = shell
                .sessions
                .get(&id)
                .map(UiDocumentSession::preview_generation)
                .unwrap_or_else(|| panic!("Trash Preview generation missing"));
            let old_path_image_ticket = match shell
                .image_load_coordinator
                .as_mut()
                .unwrap_or_else(|| panic!("Trash image coordinator missing"))
                .prepare(id, preview_generation, 77)
                .unwrap_or_else(|error| panic!("Trash image request failed: {error}"))
            {
                LocalImageLoadPreparation::Spawn(ticket) => ticket,
                LocalImageLoadPreparation::Coalesced(_) => {
                    panic!("first Trash image request unexpectedly coalesced")
                }
            };
            let delayed_autosave = shell
                .durability
                .prepare_debounced_autosave(id, revision)
                .unwrap_or_else(|error| panic!("failed to prepare delayed Autosave: {error}"))
                .unwrap_or_else(|| panic!("delayed Autosave unexpectedly disabled"));

            std::fs::rename(&file, &trashed)
                .unwrap_or_else(|error| panic!("failed to stage confirmed Trash: {error}"));
            shell
                .mark_session_deleted_after_trash(id, cx)
                .unwrap_or_else(|error| panic!("failed to record confirmed Trash: {error}"));
            std::fs::write(&file, b"baseline").unwrap_or_else(|error| {
                panic!("failed to create same-byte path replacement: {error}")
            });

            let mut coordinator = FileWatchCoordinator::new()
                .unwrap_or_else(|error| panic!("failed to create watch coordinator: {error}"));
            let configuration = coordinator
                .prepare_targets([FileWatchTarget::workspace_root(workspace_for_window)])
                .unwrap_or_else(|error| panic!("failed to prepare watch activation: {error}"));
            let token = configuration.token();
            shell.file_watch_desired_targets = configuration.targets().to_vec();
            shell.file_watch_submitted_configuration = Some(configuration);
            shell.file_watch_coordinator = Some(coordinator);
            shell.accept_file_watch_status(
                FileWatchServiceStatus::Reconfigured { token },
                window,
                cx,
            );

            assert!(
                shell
                    .persistence_identity_fail_closed_sessions
                    .contains(&id)
            );
            assert!(shell.file_watch_fail_closed_sessions.contains(&id));
            assert!(!shell.file_watch_probes.contains_key(&id));
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("confirmed-Trash Ready session missing"));
            assert_eq!(
                identities,
                (
                    ready.document().entity_id(),
                    ready.source_editor().entity_id(),
                    ready.rich_editor().entity_id(),
                    ready.preview().entity_id(),
                )
            );
            assert_eq!(ready.source_editor().read(cx).selection(), source_selection);
            assert_eq!(ready.rich_editor().read(cx).selection(), rich_selection);
            assert!(ready.document().read(cx).can_undo());
            assert_eq!(
                ready.persistence().external_file_state(),
                ExternalFileState::DeletedOnDisk
            );
            assert!(ready.source_editor().read(cx).is_read_only());
            assert_eq!(
                shell
                    .image_load_coordinator
                    .as_mut()
                    .unwrap_or_else(|| panic!("Trash image coordinator disappeared"))
                    .accept(&old_path_image_ticket, Some(preview_generation)),
                LocalImageLoadAcceptance::StaleGeneration
            );

            shell.evaluate_autosave_intent(delayed_autosave, window, cx);
            assert!(shell.autosave_tasks.is_empty());
            assert!(
                !shell.start_document_save(id, None, DocumentSaveOrigin::Autosave, window, cx,)
            );
            assert_eq!(
                std::fs::read_to_string(&file)
                    .unwrap_or_else(|error| panic!("failed to read replacement file: {error}")),
                "baseline"
            );
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean Trash replacement fixture: {error}"));
    }

    #[gpui::test]
    fn trash_directory_and_workspace_root_keep_dirty_tabs_and_mark_deleted_on_disk(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("trash-reconciliation");
        let workspace = scratch.join("workspace");
        let notes = workspace.join("notes");
        std::fs::create_dir_all(&notes)
            .unwrap_or_else(|error| panic!("failed to create Trash fixture: {error}"));
        let first = notes.join("first.md");
        let second = notes.join("second.md");
        let delayed = notes.join("delayed.md");
        std::fs::write(&first, b"first")
            .unwrap_or_else(|error| panic!("failed to write first Trash fixture: {error}"));
        std::fs::write(&second, b"second")
            .unwrap_or_else(|error| panic!("failed to write second Trash fixture: {error}"));
        std::fs::write(&delayed, b"delayed")
            .unwrap_or_else(|error| panic!("failed to write delayed Trash fixture: {error}"));
        let workspace_root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to resolve Trash Workspace: {error}"));
        let canonical_workspace = workspace_root.canonical_path().to_path_buf();
        let canonical_notes = canonical_workspace.join("notes");
        let canonical_first = canonical_notes.join("first.md");
        let canonical_second = canonical_notes.join("second.md");
        let canonical_delayed = canonical_notes.join("delayed.md");
        let first_loaded = load_utf8_file_blocking(&canonical_first)
            .unwrap_or_else(|error| panic!("failed to load first Trash fixture: {error}"));
        let second_loaded = load_utf8_file_blocking(&canonical_second)
            .unwrap_or_else(|error| panic!("failed to load second Trash fixture: {error}"));
        let late_loaded = load_utf8_file_blocking(&canonical_delayed)
            .unwrap_or_else(|error| panic!("failed to load delayed Trash fixture: {error}"));
        let trashed_notes = scratch.join("trashed-notes");
        let trashed_workspace = scratch.join("trashed-workspace");

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(workspace_root);
            shell.scan_coordinator = None;
            let first_id = install_ready_test_document(
                &mut shell,
                canonical_first.clone(),
                canonical_first,
                first_loaded,
                true,
                window,
                cx,
            );
            let second_id = install_ready_test_document(
                &mut shell,
                canonical_second.clone(),
                canonical_second,
                second_loaded,
                false,
                window,
                cx,
            );
            let (delayed_id, delayed_ticket) = prepare_loading_test_document(
                &mut shell,
                canonical_delayed.clone(),
                canonical_delayed,
            );
            let affected = shell.session_ids_at_or_below(&canonical_notes);
            assert_eq!(affected.len(), 3);
            let generation = shell
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("Trash directory operation should start"));
            shell.suspend_sessions_for_file_operation(&affected);
            std::fs::rename(&canonical_notes, &trashed_notes)
                .unwrap_or_else(|error| panic!("failed to stage directory Trash: {error}"));
            let trash_request = prepared_test_trash_request(
                canonical_notes.clone(),
                canonical_notes.clone(),
                false,
                affected.clone(),
                umark_macos::FileSystemItemKind::Directory,
            );
            shell.accept_trash_completion(
                generation,
                trash_request,
                Ok((
                    canonical_notes.clone(),
                    umark_macos::TrashItemOutcome {
                        source_path: canonical_notes,
                        source_was_symbolic_link: false,
                        trashed_path: Some(trashed_notes),
                    },
                )),
                window,
                cx,
            );
            for id in [first_id, second_id] {
                let ready = shell
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("trashed Ready session missing"));
                assert_eq!(
                    ready.persistence().external_file_state(),
                    ExternalFileState::DeletedOnDisk
                );
            }
            let first_ready = shell
                .sessions
                .get(&first_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("dirty trashed Ready session missing"));
            assert!(first_ready.is_dirty(cx));
            assert!(first_ready.document().read(cx).can_undo());
            let delayed_error = shell
                .sessions
                .get(&delayed_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Failed { error, .. } => Some(error),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Ready { .. } => None,
                })
                .unwrap_or_else(|| panic!("trashed loading session did not become Failed"));
            assert_eq!(delayed_error.kind(), DocumentOpenErrorKind::MovedToTrash);
            assert!(!delayed_error.is_retryable());
            shell.accept_document_load(delayed_ticket, Ok(late_loaded), window, cx);
            assert!(matches!(
                shell
                    .sessions
                    .get(&delayed_id)
                    .map(|session| &session.load_state),
                Some(DocumentLoadState::Failed { error, .. })
                    if error.kind() == DocumentOpenErrorKind::MovedToTrash
            ));

            let root_affected = shell.session_ids_at_or_below(&canonical_workspace);
            let root_generation = shell
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("Trash Workspace operation should start"));
            shell.suspend_sessions_for_file_operation(&root_affected);
            std::fs::rename(&canonical_workspace, &trashed_workspace)
                .unwrap_or_else(|error| panic!("failed to stage Workspace Trash: {error}"));
            let root_trash_request = prepared_test_trash_request(
                canonical_workspace.clone(),
                canonical_workspace.clone(),
                true,
                root_affected,
                umark_macos::FileSystemItemKind::Directory,
            );
            shell.accept_trash_completion(
                root_generation,
                root_trash_request,
                Ok((
                    canonical_workspace.clone(),
                    umark_macos::TrashItemOutcome {
                        source_path: canonical_workspace,
                        source_was_symbolic_link: false,
                        trashed_path: Some(trashed_workspace),
                    },
                )),
                window,
                cx,
            );
            assert!(shell.workspace_ui.root().is_none());
            assert_eq!(shell.sessions.len(), 3);
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean Trash fixture: {error}"));
    }

    #[cfg(unix)]
    #[test]
    fn workspace_alias_to_outside_target_keeps_root_guard_for_trash() {
        use std::os::unix::fs::symlink;

        let scratch = scratch_directory("trash-alias-root-guard");
        let workspace = scratch.join("workspace");
        let outside = scratch.join("outside.md");
        std::fs::create_dir_all(&workspace)
            .unwrap_or_else(|error| panic!("failed to create alias Workspace: {error}"));
        std::fs::write(&outside, b"outside")
            .unwrap_or_else(|error| panic!("failed to create alias target: {error}"));
        let alias = workspace.join("alias.md");
        symlink(&outside, &alias)
            .unwrap_or_else(|error| panic!("failed to create file alias: {error}"));
        let root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to resolve alias Workspace: {error}"));
        let canonical = std::fs::canonicalize(&alias)
            .unwrap_or_else(|error| panic!("failed to resolve alias target: {error}"));

        let (guard, identity_path) = workspace_trash_guard(Some(&root), &alias, &canonical);
        let expected_identity_path = root.canonical_path().join("alias.md");
        assert_eq!(guard, Some(root));
        assert_eq!(identity_path, Some(expected_identity_path));
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean alias guard fixture: {error}"));
    }

    #[cfg(unix)]
    #[test]
    fn guarded_worker_trashes_symlink_root_and_revalidates_canonical_target() {
        use std::os::unix::fs::symlink;

        let scratch = scratch_directory("trash-symlink-root-worker");
        let target = scratch.join("real-workspace");
        let selected = scratch.join("selected-workspace");
        std::fs::create_dir_all(&target)
            .unwrap_or_else(|error| panic!("failed to create worker target: {error}"));
        symlink(&target, &selected)
            .unwrap_or_else(|error| panic!("failed to create worker root link: {error}"));
        let root = WorkspaceRoot::from_path_blocking(&selected)
            .unwrap_or_else(|error| panic!("failed to resolve worker root: {error}"));
        let expected = umark_macos::inspect_file_system_item_identity(&selected)
            .unwrap_or_else(|error| panic!("failed to inspect worker root link: {error}"));
        let request = PreparedTrashRequest {
            plan: TrashPreflightPlan {
                operation_path: selected.clone(),
                affected_identity: root.canonical_path().to_path_buf(),
                trashes_workspace_root: true,
                affected: Vec::new(),
                workspace_identity_path: Some(root.canonical_path().to_path_buf()),
                workspace_root: Some(root),
            },
            expected_identity: expected,
        };
        let (_, outcome) = run_guarded_trash_operation(&request).unwrap_or_else(|error| {
            panic!("guarded worker rejected symlink-root Trash: {error:?}")
        });
        assert!(outcome.source_was_symbolic_link);
        assert!(target.is_dir(), "canonical target must survive link Trash");
        let trashed_path = outcome
            .trashed_path
            .unwrap_or_else(|| panic!("macOS did not return a recoverable Trash path"));
        std::fs::rename(trashed_path, &selected)
            .unwrap_or_else(|error| panic!("failed to restore worker root link: {error}"));
        std::fs::remove_file(selected)
            .unwrap_or_else(|error| panic!("failed to remove restored root link: {error}"));
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean worker root fixture: {error}"));
    }

    #[cfg(unix)]
    #[gpui::test]
    fn trashing_real_directory_retargets_alias_only_tab_instead_of_marking_deleted(
        cx: &mut TestAppContext,
    ) {
        use std::os::unix::fs::symlink;

        let scratch = scratch_directory("trash-directory-alias-only");
        let workspace = scratch.join("workspace");
        let removed_directory = workspace.join("aliases");
        let outside = scratch.join("outside");
        std::fs::create_dir_all(&removed_directory)
            .unwrap_or_else(|error| panic!("failed to create alias directory: {error}"));
        std::fs::create_dir_all(&outside)
            .unwrap_or_else(|error| panic!("failed to create outside directory: {error}"));
        let canonical_file = outside.join("note.md");
        std::fs::write(&canonical_file, b"outside target")
            .unwrap_or_else(|error| panic!("failed to create outside document: {error}"));
        symlink(&outside, removed_directory.join("outside-link"))
            .unwrap_or_else(|error| panic!("failed to create directory alias: {error}"));
        let display_file = removed_directory.join("outside-link/note.md");
        let canonical_file = std::fs::canonicalize(&canonical_file)
            .unwrap_or_else(|error| panic!("failed to canonicalize outside document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical_file)
            .unwrap_or_else(|error| panic!("failed to load outside document: {error}"));
        let workspace_root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to resolve Workspace: {error}"));
        let staged_trash = scratch.join("trashed-alias-directory");

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(workspace_root);
            shell.scan_coordinator = None;
            let id = install_ready_test_document(
                &mut shell,
                display_file,
                canonical_file.clone(),
                loaded,
                true,
                window,
                cx,
            );
            let affected = shell.session_ids_at_or_below(&removed_directory);
            assert_eq!(affected, vec![id]);
            let generation = shell
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("alias directory Trash should start"));
            shell.suspend_sessions_for_file_operation(&affected);
            std::fs::rename(&removed_directory, &staged_trash)
                .unwrap_or_else(|error| panic!("failed to stage alias directory Trash: {error}"));
            let request = prepared_test_trash_request(
                removed_directory.clone(),
                removed_directory.clone(),
                false,
                affected,
                umark_macos::FileSystemItemKind::Directory,
            );
            shell.accept_trash_completion(
                generation,
                request,
                Ok((
                    removed_directory.clone(),
                    umark_macos::TrashItemOutcome {
                        source_path: removed_directory,
                        source_was_symbolic_link: false,
                        trashed_path: Some(staged_trash),
                    },
                )),
                window,
                cx,
            );
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("alias-only Ready session missing"));
            assert_eq!(
                ready.persistence().external_file_state(),
                ExternalFileState::InSync
            );
            assert!(ready.persistence().target().is_some_and(Path::exists));
            assert_eq!(
                shell
                    .tabs
                    .descriptor(id)
                    .and_then(|descriptor| descriptor.path()),
                Some(canonical_file.as_path())
            );
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean alias-only fixture: {error}"));
    }

    #[gpui::test]
    fn trash_completion_root_loss_after_prompt_closes_workspace_and_freezes_sessions(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("trash-prompt-root-loss");
        let workspace = scratch.join("workspace");
        let displaced = scratch.join("workspace-displaced");
        std::fs::create_dir_all(&workspace)
            .unwrap_or_else(|error| panic!("failed to create Workspace: {error}"));
        let file = workspace.join("note.md");
        std::fs::write(&file, b"retained")
            .unwrap_or_else(|error| panic!("failed to write document: {error}"));
        let workspace_root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to resolve Workspace: {error}"));
        let canonical_file = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical_file)
            .unwrap_or_else(|error| panic!("failed to load document: {error}"));

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(workspace_root.clone());
            let id = install_ready_test_document(
                &mut shell,
                canonical_file.clone(),
                canonical_file.clone(),
                loaded,
                true,
                window,
                cx,
            );
            let affected = vec![id];
            let generation = shell
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("Trash operation should start"));
            shell.suspend_sessions_for_file_operation(&affected);
            std::fs::rename(&workspace, &displaced)
                .unwrap_or_else(|error| panic!("failed to displace Workspace: {error}"));
            std::fs::create_dir(&workspace)
                .unwrap_or_else(|error| panic!("failed to install replacement Workspace: {error}"));
            let request = PreparedTrashRequest {
                plan: TrashPreflightPlan {
                    operation_path: canonical_file.clone(),
                    affected_identity: canonical_file,
                    trashes_workspace_root: false,
                    affected,
                    workspace_root: Some(workspace_root),
                    workspace_identity_path: Some(file),
                },
                expected_identity: umark_macos::FileSystemItemIdentity::new(
                    1,
                    1,
                    umark_macos::FileSystemItemKind::RegularFile,
                ),
            };
            shell.accept_trash_completion(
                generation,
                request,
                Err(TrashOperationFailure::WorkspaceBeforeMutation(
                    umark_workspace::WorkspaceFileOperationError::WorkspaceRootChanged {
                        stage: umark_workspace::WorkspaceFileOperationStage::ResolveSource,
                        path: workspace,
                    },
                )),
                window,
                cx,
            );
            assert!(shell.workspace_ui.root().is_none());
            assert!(!shell.file_operation_active);
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("root-loss Ready session missing"));
            assert_eq!(
                ready.persistence().external_file_state(),
                ExternalFileState::Inaccessible
            );
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean root-loss fixture: {error}"));
    }

    #[gpui::test]
    fn committed_but_path_changed_operation_never_applies_unverified_destination(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("committed-path-changed");
        let workspace = scratch.join("workspace");
        std::fs::create_dir_all(&workspace)
            .unwrap_or_else(|error| panic!("failed to create changed-path Workspace: {error}"));
        let source = workspace.join("source.md");
        let sibling = workspace.join("sibling.md");
        let loading = workspace.join("loading.md");
        let failed = workspace.join("failed.md");
        std::fs::write(&source, b"# retained\n")
            .unwrap_or_else(|error| panic!("failed to write changed-path fixture: {error}"));
        std::fs::write(&sibling, b"# sibling\n")
            .unwrap_or_else(|error| panic!("failed to write changed-path sibling: {error}"));
        std::fs::write(&loading, b"# delayed\n")
            .unwrap_or_else(|error| panic!("failed to write changed-path loading file: {error}"));
        std::fs::write(&failed, b"# failed\n")
            .unwrap_or_else(|error| panic!("failed to write changed-path failed file: {error}"));
        let workspace_root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to resolve changed-path Workspace: {error}"));
        let canonical_source = std::fs::canonicalize(&source)
            .unwrap_or_else(|error| panic!("failed to canonicalize changed-path source: {error}"));
        let loaded = load_utf8_file_blocking(&canonical_source)
            .unwrap_or_else(|error| panic!("failed to load changed-path source: {error}"));
        let canonical_sibling = std::fs::canonicalize(&sibling)
            .unwrap_or_else(|error| panic!("failed to canonicalize changed-path sibling: {error}"));
        let sibling_loaded = load_utf8_file_blocking(&canonical_sibling)
            .unwrap_or_else(|error| panic!("failed to load changed-path sibling: {error}"));
        let canonical_loading = std::fs::canonicalize(&loading)
            .unwrap_or_else(|error| panic!("failed to canonicalize loading file: {error}"));
        let late_loaded = load_utf8_file_blocking(&canonical_loading)
            .unwrap_or_else(|error| panic!("failed to load delayed fixture: {error}"));
        let canonical_failed = std::fs::canonicalize(&failed)
            .unwrap_or_else(|error| panic!("failed to canonicalize failed file: {error}"));
        let destination = workspace.join("renamed.md");

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(workspace_root);
            let id = install_ready_test_document(
                &mut shell,
                source.clone(),
                canonical_source.clone(),
                loaded,
                true,
                window,
                cx,
            );
            let sibling_id = install_ready_test_document(
                &mut shell,
                sibling.clone(),
                canonical_sibling,
                sibling_loaded,
                false,
                window,
                cx,
            );
            let (loading_id, loading_ticket) =
                prepare_loading_test_document(&mut shell, loading.clone(), canonical_loading);
            let (failed_id, failed_ticket) =
                prepare_loading_test_document(&mut shell, failed.clone(), canonical_failed);
            let failed_generation = failed_ticket.generation();
            assert_eq!(
                shell
                    .load_coordinator
                    .as_mut()
                    .map(|coordinator| coordinator.accept(&failed_ticket)),
                Some(DocumentLoadAcceptance::Accepted(failed_id))
            );
            assert_eq!(
                shell
                    .sessions
                    .get_mut(&failed_id)
                    .map(|session| session.apply_failed(
                        failed_generation,
                        DocumentOpenErrorView::new(
                            DocumentOpenErrorKind::Unexpected,
                            Some(failed.clone()),
                        ),
                    )),
                Some(SessionTransition::Applied)
            );
            let document_entity = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.document().entity_id())
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("changed-path Ready session missing"));
            let sibling_document_entity = shell
                .sessions
                .get(&sibling_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.document().entity_id())
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("changed-path sibling session missing"));

            shell.fail_closed_after_committed_workspace_path_change(
                &[id],
                Some(&source),
                &destination,
                window,
                cx,
            );

            assert!(shell.workspace_ui.root().is_none());
            assert!(shell.file_watch_desired_targets.is_empty());
            assert_eq!(
                shell
                    .tabs
                    .descriptor(id)
                    .and_then(|descriptor| descriptor.path()),
                Some(source.as_path()),
                "unverified destination must not retarget the tab"
            );
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("changed-path session disappeared"));
            assert_eq!(ready.document().entity_id(), document_entity);
            assert_eq!(
                ready.persistence().external_file_state(),
                ExternalFileState::Inaccessible
            );
            let sibling_ready = shell
                .sessions
                .get(&sibling_id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("changed-path sibling disappeared"));
            assert_eq!(
                sibling_ready.document().entity_id(),
                sibling_document_entity
            );
            assert_eq!(
                sibling_ready.persistence().external_file_state(),
                ExternalFileState::Inaccessible,
                "every tab under the untrusted Workspace root must fail closed"
            );
            assert_eq!(
                shell
                    .tabs
                    .descriptor(sibling_id)
                    .and_then(|descriptor| descriptor.path()),
                Some(sibling.as_path())
            );
            assert!(shell.tabs.descriptor(loading_id).is_none());
            assert!(!shell.sessions.contains_key(&loading_id));
            assert!(shell.tabs.descriptor(failed_id).is_none());
            assert!(!shell.sessions.contains_key(&failed_id));

            shell.accept_document_load(loading_ticket, Ok(late_loaded), window, cx);
            assert!(shell.tabs.descriptor(loading_id).is_none());
            assert!(!shell.sessions.contains_key(&loading_id));
            assert!(shell.last_shell_error.as_deref().is_some_and(|error| {
                error.contains("committed") && error.contains("did not open or retarget")
            }));
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean changed-path fixture: {error}"));
    }

    #[gpui::test]
    fn completion_revalidates_exact_destination_before_retargeting_same_byte_replacement(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("completion-destination-revalidation");
        let workspace = scratch.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap_or_else(|error| {
            panic!("failed to create completion revalidation Workspace: {error}")
        });
        let source = workspace.join("source.md");
        let destination = workspace.join("renamed.md");
        let displaced_commit = scratch.join("committed-original.md");
        std::fs::write(&source, b"same bytes").unwrap_or_else(|error| {
            panic!("failed to write completion revalidation source: {error}")
        });
        let workspace_root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to resolve completion Workspace: {error}"));
        let canonical_source = std::fs::canonicalize(&source)
            .unwrap_or_else(|error| panic!("failed to canonicalize completion source: {error}"));
        let loaded = load_utf8_file_blocking(&canonical_source)
            .unwrap_or_else(|error| panic!("failed to load completion source: {error}"));
        let operation_root = workspace_root.clone();
        let original_entity = Rc::new(RefCell::new(None));
        let original_entity_for_window = Rc::clone(&original_entity);
        let source_for_assertion = source.clone();
        let destination_for_assertion = destination.clone();

        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(workspace_root);
            let id = install_ready_test_document(
                &mut shell,
                source.clone(),
                canonical_source,
                loaded,
                true,
                window,
                cx,
            );
            let entity = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.document().entity_id())
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("completion Ready session missing"));
            *original_entity_for_window.borrow_mut() = Some(entity);
            let plans = shell
                .prepare_file_operation_retargets(&source, &destination)
                .unwrap_or_else(|error| panic!("failed to prepare completion retarget: {error}"));
            let affected = plans.iter().map(|plan| plan.session_id).collect::<Vec<_>>();
            let generation = shell
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("completion operation should start"));
            shell.suspend_sessions_for_file_operation(&affected);
            let authorization = WorkspaceSourcePreflightJob::new(operation_root, source.clone())
                .run()
                .unwrap_or_else(|error| panic!("completion authorization failed: {error}"));
            let outcome =
                WorkspaceFileOperationJob::rename(authorization, OsString::from("renamed.md"))
                    .run()
                    .unwrap_or_else(|error| panic!("completion rename failed: {error}"));
            assert_eq!(
                outcome.commit_state(),
                WorkspaceFileOperationCommitState::PathVerified
            );

            std::fs::rename(&destination, &displaced_commit).unwrap_or_else(|error| {
                panic!("failed to displace committed destination: {error}")
            });
            std::fs::write(&destination, b"same bytes").unwrap_or_else(|error| {
                panic!("failed to create same-byte destination replacement: {error}")
            });
            shell.accept_workspace_file_operation(generation, plans, Ok(outcome), window, cx);
            assert!(shell.file_operation_active);
            shell
        });
        cx.run_until_parked();
        root.read_with(cx, |shell, cx| {
            let id = shell
                .tabs
                .active()
                .unwrap_or_else(|| panic!("completion tab disappeared"));
            assert!(shell.workspace_ui.root().is_none());
            assert!(!shell.file_operation_active);
            assert!(
                shell
                    .persistence_identity_fail_closed_sessions
                    .contains(&id)
            );
            assert_eq!(
                shell.tabs.descriptor(id).and_then(|tab| tab.path()),
                Some(source_for_assertion.as_path()),
                "same-byte replacement must never become the persistence target"
            );
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("completion session disappeared"));
            assert_eq!(
                Some(ready.document().entity_id()),
                *original_entity.borrow()
            );
            assert_eq!(
                ready.persistence().external_file_state(),
                ExternalFileState::Inaccessible
            );
            assert!(ready.source_editor().read(cx).is_read_only());
        });
        assert_eq!(
            std::fs::read_to_string(&destination_for_assertion).unwrap_or_else(|error| {
                panic!("failed to read same-byte destination replacement: {error}")
            }),
            "same bytes"
        );
        std::fs::remove_dir_all(scratch).unwrap_or_else(|error| {
            panic!("failed to clean completion revalidation fixture: {error}")
        });
    }

    #[gpui::test]
    fn uncommitted_workspace_root_change_closes_root_and_freezes_sessions(cx: &mut TestAppContext) {
        let scratch = scratch_directory("uncommitted-root-change");
        let workspace = scratch.join("workspace");
        let displaced = scratch.join("workspace-displaced");
        std::fs::create_dir_all(&workspace)
            .unwrap_or_else(|error| panic!("failed to create root-change Workspace: {error}"));
        let file = workspace.join("note.md");
        std::fs::write(&file, b"# retained\n")
            .unwrap_or_else(|error| panic!("failed to write root-change fixture: {error}"));
        let workspace_root = WorkspaceRoot::from_path_blocking(&workspace)
            .unwrap_or_else(|error| panic!("failed to resolve root-change Workspace: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize root-change file: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load root-change file: {error}"));

        let workspace_for_window = workspace.clone();
        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            shell.workspace_ui.set_root(workspace_root);
            let id =
                install_ready_test_document(&mut shell, file, canonical, loaded, true, window, cx);
            let revision = shell
                .ready_document_revision(id, cx)
                .unwrap_or_else(|| panic!("dirty root-change revision missing"));
            let delayed_autosave = shell
                .durability
                .prepare_debounced_autosave(id, revision)
                .unwrap_or_else(|error| panic!("failed to prepare delayed autosave: {error}"))
                .unwrap_or_else(|| panic!("delayed autosave unexpectedly disabled"));
            let expected_file_revision = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        session.persistence().file_revision()
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("root-change file revision missing"));
            std::fs::rename(&workspace_for_window, &displaced).unwrap_or_else(|error| {
                panic!("failed to displace root-change Workspace: {error}")
            });
            std::fs::create_dir(&workspace_for_window)
                .unwrap_or_else(|error| panic!("failed to create replacement Workspace: {error}"));
            std::fs::write(workspace_for_window.join("note.md"), b"# retained\n")
                .unwrap_or_else(|error| panic!("failed to write same-byte replacement: {error}"));
            let generation = shell
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("root-change operation should start"));
            shell.accept_workspace_file_operation(
                generation,
                Vec::new(),
                Err(
                    umark_workspace::WorkspaceFileOperationError::WorkspaceRootChanged {
                        stage: umark_workspace::WorkspaceFileOperationStage::ResolveParent,
                        path: workspace_for_window.clone(),
                    },
                ),
                window,
                cx,
            );

            assert!(!shell.file_operation_active);
            assert!(shell.workspace_ui.root().is_none());
            assert!(shell.file_watch_desired_targets.is_empty());
            assert!(
                shell
                    .persistence_identity_fail_closed_sessions
                    .contains(&id)
            );
            assert!(shell.file_watch_fail_closed_sessions.contains(&id));
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("root-change Ready session missing"));
            assert_eq!(
                ready.persistence().external_file_state(),
                ExternalFileState::Inaccessible
            );
            assert!(ready.source_editor().read(cx).is_read_only());
            shell.refresh_file_watch_editing_gate(cx);
            assert!(
                shell
                    .persistence_identity_fail_closed_sessions
                    .contains(&id)
            );
            assert!(shell.file_watch_fail_closed_sessions.contains(&id));
            shell.apply_confirmed_file_watch_state(
                id,
                expected_file_revision,
                ConfirmedFileWatchState::InSync,
                None,
                window,
                cx,
            );
            assert!(shell.sessions.get(&id).is_some_and(|session| {
                matches!(
                    &session.load_state,
                    DocumentLoadState::Ready { session, .. }
                        if session.persistence().external_file_state()
                            == ExternalFileState::Inaccessible
                )
            }));
            shell.evaluate_autosave_intent(delayed_autosave, window, cx);
            assert!(shell.autosave_tasks.is_empty());
            assert!(
                !shell.start_document_save(id, None, DocumentSaveOrigin::Autosave, window, cx,)
            );
            assert_eq!(
                std::fs::read_to_string(workspace_for_window.join("note.md"))
                    .unwrap_or_else(|error| panic!("failed to read replacement file: {error}")),
                "# retained\n"
            );
            assert!(shell.last_shell_error.as_deref().is_some_and(|error| {
                error.contains("before the filesystem operation could mutate anything")
                    && error.contains("closed the untrusted Workspace")
            }));
            shell
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean root-change fixture: {error}"));
    }

    #[cfg(unix)]
    #[gpui::test]
    fn trashing_symlink_workspace_root_keeps_target_sessions_in_sync(cx: &mut TestAppContext) {
        let scratch = scratch_directory("trash-symlink-workspace-root");
        let target = scratch.join("real-workspace");
        let selected_link = scratch.join("selected-workspace");
        let staged_trash = scratch.join("trashed-selected-link");
        std::fs::create_dir_all(&target)
            .unwrap_or_else(|error| panic!("failed to create real Workspace: {error}"));
        let file = target.join("note.md");
        std::fs::write(&file, b"# keep\n")
            .unwrap_or_else(|error| panic!("failed to write target document: {error}"));
        std::os::unix::fs::symlink(&target, &selected_link)
            .unwrap_or_else(|error| panic!("failed to create Workspace link: {error}"));
        let workspace = WorkspaceRoot::from_path_blocking(&selected_link)
            .unwrap_or_else(|error| panic!("failed to resolve linked Workspace: {error}"));
        let canonical_file = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize target file: {error}"));
        let display_file = selected_link.join("note.md");
        let loaded = load_utf8_file_blocking(&canonical_file)
            .unwrap_or_else(|error| panic!("failed to load target file: {error}"));
        let selected_link_for_window = selected_link.clone();
        let staged_trash_for_window = staged_trash.clone();
        let canonical_file_for_window = canonical_file.clone();

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            let canonical_root = workspace.canonical_path().to_path_buf();
            shell.workspace_ui.set_root(workspace);
            let id = install_ready_test_document(
                &mut shell,
                display_file,
                canonical_file_for_window.clone(),
                loaded,
                true,
                window,
                cx,
            );
            assert_eq!(
                shell.session_ids_at_or_below(&selected_link_for_window),
                vec![id],
                "tree-path operations must include tabs opened through the alias"
            );
            let affected = shell.session_ids_at_or_below(&canonical_root);
            assert_eq!(affected, vec![id]);
            let generation = shell
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("linked Workspace Trash should start"));
            shell.suspend_sessions_for_file_operation(&affected);
            std::fs::rename(&selected_link_for_window, &staged_trash_for_window)
                .unwrap_or_else(|error| panic!("failed to stage linked root Trash: {error}"));
            let trash_request = prepared_test_trash_request(
                selected_link_for_window.clone(),
                canonical_root,
                true,
                affected,
                umark_macos::FileSystemItemKind::SymbolicLink,
            );
            shell.accept_trash_completion(
                generation,
                trash_request,
                Ok((
                    selected_link_for_window.clone(),
                    umark_macos::TrashItemOutcome {
                        source_path: selected_link_for_window.clone(),
                        source_was_symbolic_link: true,
                        trashed_path: Some(staged_trash_for_window.clone()),
                    },
                )),
                window,
                cx,
            );
            assert!(shell.workspace_ui.root().is_none());
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("target-backed session disappeared"));
            assert_eq!(
                ready.persistence().external_file_state(),
                ExternalFileState::InSync
            );
            assert!(ready.persistence().target().is_some_and(Path::exists));
            assert!(ready.is_dirty(cx));
            assert_eq!(
                shell
                    .tabs
                    .descriptor(id)
                    .and_then(|descriptor| descriptor.path()),
                Some(canonical_file_for_window.as_path())
            );
            shell
        });
        std::fs::rename(staged_trash, selected_link)
            .unwrap_or_else(|error| panic!("failed to restore linked root fixture: {error}"));
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean linked-root Trash fixture: {error}"));
    }

    #[cfg(unix)]
    #[gpui::test]
    fn trashing_symlink_workspace_root_retargets_nested_alias_to_outside_target(
        cx: &mut TestAppContext,
    ) {
        use std::os::unix::fs::symlink;

        let scratch = scratch_directory("trash-nested-root-alias");
        let real_root = scratch.join("real-workspace");
        let selected_root = scratch.join("selected-workspace");
        let outside = scratch.join("outside");
        let staged_trash = scratch.join("trashed-selected-workspace");
        std::fs::create_dir_all(&real_root)
            .unwrap_or_else(|error| panic!("failed to create real Workspace: {error}"));
        std::fs::create_dir_all(&outside)
            .unwrap_or_else(|error| panic!("failed to create outside directory: {error}"));
        let outside_file = outside.join("outside.md");
        std::fs::write(&outside_file, b"outside")
            .unwrap_or_else(|error| panic!("failed to create outside file: {error}"));
        symlink(&outside, real_root.join("outside-link"))
            .unwrap_or_else(|error| panic!("failed to create nested alias: {error}"));
        symlink(&real_root, &selected_root)
            .unwrap_or_else(|error| panic!("failed to create root alias: {error}"));
        let workspace = WorkspaceRoot::from_path_blocking(&selected_root)
            .unwrap_or_else(|error| panic!("failed to resolve linked Workspace: {error}"));
        let canonical_outside = std::fs::canonicalize(&outside_file)
            .unwrap_or_else(|error| panic!("failed to canonicalize outside file: {error}"));
        let display_file = selected_root.join("outside-link/outside.md");
        let loaded = load_utf8_file_blocking(&canonical_outside)
            .unwrap_or_else(|error| panic!("failed to load outside file: {error}"));
        let selected_root_for_window = selected_root.clone();
        let staged_trash_for_window = staged_trash.clone();
        let canonical_outside_for_window = canonical_outside.clone();

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut shell = UmarkRoot::new(window, cx);
            let canonical_root = workspace.canonical_path().to_path_buf();
            shell.workspace_ui.set_root(workspace);
            let id = install_ready_test_document(
                &mut shell,
                display_file,
                canonical_outside_for_window.clone(),
                loaded,
                true,
                window,
                cx,
            );
            assert!(shell.session_ids_at_or_below(&canonical_root).is_empty());
            let affected = shell.session_ids_for_trash(&selected_root_for_window, &canonical_root);
            assert_eq!(affected, vec![id]);
            let generation = shell
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("linked root Trash should start"));
            shell.suspend_sessions_for_file_operation(&affected);
            std::fs::rename(&selected_root_for_window, &staged_trash_for_window)
                .unwrap_or_else(|error| panic!("failed to stage linked root Trash: {error}"));
            let request = prepared_test_trash_request(
                selected_root_for_window.clone(),
                canonical_root,
                true,
                affected,
                umark_macos::FileSystemItemKind::SymbolicLink,
            );
            shell.accept_trash_completion(
                generation,
                request,
                Ok((
                    selected_root_for_window.clone(),
                    umark_macos::TrashItemOutcome {
                        source_path: selected_root_for_window,
                        source_was_symbolic_link: true,
                        trashed_path: Some(staged_trash_for_window),
                    },
                )),
                window,
                cx,
            );
            let descriptor_path = shell
                .tabs
                .descriptor(id)
                .and_then(|descriptor| descriptor.path())
                .map(Path::to_path_buf);
            assert_eq!(descriptor_path, Some(canonical_outside_for_window.clone()));
            let ready = shell
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("nested alias Ready session missing"));
            assert_eq!(
                ready.persistence().external_file_state(),
                ExternalFileState::InSync
            );
            let state = shell.persistence_snapshot(cx);
            assert_eq!(
                state.workspace.open_tabs,
                vec![canonical_outside_for_window]
            );
            shell
        });
        std::fs::rename(staged_trash, selected_root)
            .unwrap_or_else(|error| panic!("failed to restore root link fixture: {error}"));
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean nested alias fixture: {error}"));
    }

    #[test]
    fn conflict_prompt_and_undo_to_clean_use_one_exact_reconciliation_lane() {
        let path = PathBuf::from("/tmp/umark-conflict-evidence.md");
        let buffer = DocumentBuffer::from_text("local");
        let snapshot = buffer.snapshot();
        let disk_revision = FileRevision::new(FileContentHash::from_bytes([7; 32]), 4);
        let evidence = ExternalConflictPromptEvidence {
            ready_generation: 3,
            canonical_path: path,
            document_identity: snapshot.document_identity().clone(),
            document_revision: snapshot.revision(),
            file_revision: Some(disk_revision),
            external_state: ExternalFileState::ChangedOnDisk {
                revision: disk_revision,
            },
            dirty: true,
            composition_active: false,
            saving: false,
        };
        assert_eq!(
            external_conflict_prompt_disposition(&evidence, Some(&evidence), false),
            ExternalConflictPromptDisposition::ApplyChoice
        );
        assert_eq!(
            external_conflict_prompt_disposition(&evidence, Some(&evidence), true),
            ExternalConflictPromptDisposition::ReconcileExactState,
            "an event deferred behind the prompt invalidates its old choice"
        );
        let mut undone = evidence.clone();
        undone.dirty = false;
        assert_eq!(
            external_conflict_prompt_disposition(&evidence, Some(&undone), false),
            ExternalConflictPromptDisposition::ReconcileExactState
        );
        assert_eq!(
            document_change_reconciliation(false, evidence.external_state, true),
            DocumentChangeReconciliation::Defer,
            "Undo-to-clean cannot race an active prompt or reload"
        );
        assert_eq!(
            document_change_reconciliation(false, evidence.external_state, false),
            DocumentChangeReconciliation::Probe
        );
        assert_eq!(
            document_change_reconciliation(true, evidence.external_state, false),
            DocumentChangeReconciliation::None
        );
    }

    #[gpui::test]
    fn loaded_file_is_read_only_until_active_watcher_coverage_exists(cx: &mut TestAppContext) {
        let root_path = scratch_directory("watch-loading-pending");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("pending.md");
        std::fs::write(&file, b"pending")
            .unwrap_or_else(|error| panic!("failed to write pending document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize pending document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load pending document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let (id, ticket) = prepare_loading_test_document(&mut root, file, canonical.clone());
            root.file_watch_desired_targets = vec![FileWatchTarget::loose_file(canonical.clone())];
            root.accept_document_load(ticket, Ok(loaded), window, cx);
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("pending Ready document missing"));
            assert_eq!(
                ready.editing_mode(),
                RealFileEditingMode::ReadOnlyFileWatchingUnavailable
            );
            assert!(ready.source_editor().read(cx).is_read_only());
            assert!(root.file_watch_fail_closed_sessions.contains(&id));
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.sessions.len()), 1);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn ready_transition_after_active_watch_schedules_exact_probe_for_loading_race(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("watch-loading-race");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("race.md");
        std::fs::write(&file, b"race")
            .unwrap_or_else(|error| panic!("failed to write race document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize race document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load race document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let (id, ticket) = prepare_loading_test_document(&mut root, file, canonical.clone());
            let mut coordinator = FileWatchCoordinator::new()
                .unwrap_or_else(|error| panic!("failed to create watch coordinator: {error}"));
            let configuration = coordinator
                .prepare_targets([FileWatchTarget::loose_file(canonical.clone())])
                .unwrap_or_else(|error| panic!("failed to prepare watch target: {error}"));
            assert_eq!(
                coordinator.activate_configuration(&configuration),
                FileWatchActivation::Activated
            );
            root.file_watch_active_targets = configuration.targets().to_vec();
            root.file_watch_desired_targets = configuration.targets().to_vec();
            root.file_watch_coordinator = Some(coordinator);

            root.accept_document_load(ticket, Ok(loaded), window, cx);
            assert!(root.file_watch_probes.contains_key(&id));
            assert!(!root.file_watch_fail_closed_sessions.contains(&id));
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.sessions.len()), 1);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn undo_to_savepoint_defers_probe_until_conflict_prompt_finishes(cx: &mut TestAppContext) {
        let root_path = scratch_directory("watch-undo-clean-conflict");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("undo.md");
        std::fs::write(&file, b"baseline")
            .unwrap_or_else(|error| panic!("failed to write undo document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize undo document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load undo document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id = install_ready_test_document(
                &mut root,
                file,
                canonical.clone(),
                loaded,
                false,
                window,
                cx,
            );
            let mut coordinator = FileWatchCoordinator::new()
                .unwrap_or_else(|error| panic!("failed to create watch coordinator: {error}"));
            let configuration = coordinator
                .prepare_targets([FileWatchTarget::loose_file(canonical)])
                .unwrap_or_else(|error| panic!("failed to prepare watch target: {error}"));
            assert_eq!(
                coordinator.activate_configuration(&configuration),
                FileWatchActivation::Activated
            );
            root.file_watch_active_targets = configuration.targets().to_vec();
            root.file_watch_desired_targets = configuration.targets().to_vec();
            root.file_watch_coordinator = Some(coordinator);

            let document = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("undo Ready document missing"));
            document.update(cx, |document, _| {
                let at = Utf8Offset::new(document.len_bytes());
                let selection = Selection::collapsed_at(at, AnchorBias::After);
                let edit = EditTransaction::try_new(
                    [TextEdit::new(SourceSpan::empty_at(at), " local")],
                    selection,
                    selection,
                    EditKind::Insert,
                    document.revision(),
                )
                .unwrap_or_else(|error| panic!("failed to prepare undo edit: {error}"));
                document
                    .apply_transaction(edit)
                    .unwrap_or_else(|error| panic!("failed to apply undo edit: {error}"));
            });
            let changed_revision = FileRevision::new(FileContentHash::from_bytes([6; 32]), 8);
            let ready = root
                .sessions
                .get_mut(&id)
                .and_then(|session| match &mut session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("undo persistence missing"));
            assert!(ready.synchronize_document_dirty(cx));
            ready
                .persistence_mut()
                .mark_external_state(ExternalFileState::ChangedOnDisk {
                    revision: changed_revision,
                })
                .unwrap_or_else(|error| panic!("failed to mark undo conflict: {error}"));
            document.update(cx, |document, _| {
                assert!(
                    document
                        .undo()
                        .unwrap_or_else(|error| panic!("failed to undo to savepoint: {error}"))
                        .is_some()
                );
                assert!(!document.is_dirty());
            });

            root.conflict_prompt_sessions.insert(id);
            let revision = document.read(cx).revision();
            root.handle_document_source_event(
                id,
                umark_source_editor::SourceEditorEvent::DocumentChanged { revision },
                window,
                cx,
            );
            assert!(root.file_watch_deferred_sessions.contains(&id));
            assert!(!root.file_watch_probes.contains_key(&id));
            root.conflict_prompt_sessions.remove(&id);
            root.resume_deferred_file_watch_session(id, window, cx);
            assert!(!root.file_watch_deferred_sessions.contains(&id));
            assert!(root.file_watch_probes.contains_key(&id));
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.sessions.len()), 1);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[test]
    fn reload_ticket_rejects_new_edit_ime_save_as_and_second_disk_revision() {
        let canonical_path = PathBuf::from("/tmp/umark-reload-ticket.md");
        let retargeted_path = PathBuf::from("/tmp/umark-reload-retargeted.md");
        let opened_revision = FileRevision::new(FileContentHash::from_bytes([1; 32]), 3);
        let external_revision = FileRevision::new(FileContentHash::from_bytes([2; 32]), 4);
        let second_external_revision = FileRevision::new(FileContentHash::from_bytes([3; 32]), 5);
        let buffer = DocumentBuffer::from_text("old");
        let snapshot = buffer.snapshot();
        let mut edited_buffer = DocumentBuffer::from_text("old");
        let insertion = Utf8Offset::new(edited_buffer.len_bytes());
        let selection = Selection::collapsed_at(insertion, AnchorBias::After);
        let transaction = EditTransaction::try_new(
            [TextEdit::new(SourceSpan::empty_at(insertion), "!")],
            selection,
            selection,
            EditKind::Insert,
            edited_buffer.revision(),
        )
        .unwrap_or_else(|error| panic!("failed to create edit revision fixture: {error}"));
        edited_buffer
            .apply_transaction(transaction)
            .unwrap_or_else(|error| panic!("failed to advance edit revision fixture: {error}"));
        let request = DiskReloadRequest {
            generation: 9,
            origin: DiskReloadOrigin::AutomaticCleanChange,
            ready_generation: 4,
            canonical_path: canonical_path.clone(),
            document_identity: snapshot.document_identity().clone(),
            document_revision: snapshot.revision(),
            expected_file_revision: opened_revision,
            expected_external_state: ExternalFileState::ChangedOnDisk {
                revision: external_revision,
            },
        };
        let current = DiskReloadObservedState {
            ready_generation: 4,
            tab_canonical_path: Some(&canonical_path),
            persistence_target: Some(&canonical_path),
            document_identity: snapshot.document_identity(),
            document_revision: snapshot.revision(),
            file_revision: Some(opened_revision),
            external_state: request.expected_external_state,
            composition_active: false,
            saving: false,
            dirty: false,
            loaded_revision: external_revision,
        };
        assert!(disk_reload_request_is_current(&request, &current));

        assert!(!disk_reload_request_is_current(
            &request,
            &DiskReloadObservedState {
                document_revision: edited_buffer.revision(),
                ..current
            }
        ));
        assert!(!disk_reload_request_is_current(
            &request,
            &DiskReloadObservedState {
                composition_active: true,
                ..current
            }
        ));
        assert!(!disk_reload_request_is_current(
            &request,
            &DiskReloadObservedState {
                tab_canonical_path: Some(&retargeted_path),
                persistence_target: Some(&retargeted_path),
                ..current
            }
        ));
        assert!(!disk_reload_request_is_current(
            &request,
            &DiskReloadObservedState {
                loaded_revision: second_external_revision,
                ..current
            }
        ));
        assert!(!disk_reload_request_is_current(
            &request,
            &DiskReloadObservedState {
                dirty: true,
                ..current
            }
        ));
    }

    #[gpui::test]
    fn dirty_close_prompt_blocks_file_operation_and_defensively_preserves_tab(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("deleted-dirty-close-guard");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("deleted.md");
        std::fs::write(&file, b"disk")
            .unwrap_or_else(|error| panic!("failed to write test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            let ready = root
                .sessions
                .get_mut(&id)
                .and_then(|session| match &mut session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("dirty Ready session missing"));
            assert!(ready.synchronize_document_dirty(cx));
            ready
                .persistence_mut()
                .mark_external_state(ExternalFileState::DeletedOnDisk)
                .unwrap_or_else(|error| panic!("failed to mark deleted state: {error}"));

            root.close_tab(id, window, cx);
            assert!(root.sessions.contains_key(&id));
            assert!(root.close_prompt_active);
            assert_eq!(
                root.pending_close_batch
                    .as_ref()
                    .and_then(|batch| batch.sessions.front().copied()),
                Some(id)
            );
            assert!(root.begin_file_operation(cx).is_none());
            assert!(!root.file_operation_active);

            root.file_operation_sessions.insert(id);
            root.approve_current_close_session(id, window, cx);
            assert!(root.sessions.contains_key(&id));
            assert!(root.tabs.descriptor(id).is_some());
            assert!(root.pending_close_batch.is_none());
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.sessions.len()), 1);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn failed_reload_resumes_latest_deferred_exact_probe(cx: &mut TestAppContext) {
        let root_path = scratch_directory("failed-reload-resumes-probe");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("reload.md");
        std::fs::write(&file, b"baseline")
            .unwrap_or_else(|error| panic!("failed to write reload document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize reload document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load reload document: {error}"));
        let missing = root_path.join("missing.md");
        let load_error = load_utf8_file_blocking(&missing)
            .err()
            .unwrap_or_else(|| panic!("missing reload fixture unexpectedly loaded"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id = install_ready_test_document(
                &mut root,
                file,
                canonical.clone(),
                loaded,
                false,
                window,
                cx,
            );
            let mut coordinator = FileWatchCoordinator::new()
                .unwrap_or_else(|error| panic!("failed to create watch coordinator: {error}"));
            let configuration = coordinator
                .prepare_targets([FileWatchTarget::loose_file(canonical.clone())])
                .unwrap_or_else(|error| panic!("failed to prepare watch target: {error}"));
            assert_eq!(
                coordinator.activate_configuration(&configuration),
                FileWatchActivation::Activated
            );
            root.file_watch_active_targets = configuration.targets().to_vec();
            root.file_watch_desired_targets = configuration.targets().to_vec();
            root.file_watch_coordinator = Some(coordinator);

            let (ready_generation, request) = root
                .sessions
                .get_mut(&id)
                .and_then(|ui_session| match &mut ui_session.load_state {
                    DocumentLoadState::Ready {
                        generation,
                        session,
                    } => {
                        let snapshot = session.document().read(cx).snapshot();
                        let opened_revision = session
                            .persistence()
                            .file_revision()
                            .unwrap_or_else(|| panic!("reload baseline revision missing"));
                        let changed_revision = FileRevision::new(
                            FileContentHash::from_bytes([9; 32]),
                            opened_revision.byte_len(),
                        );
                        session
                            .persistence_mut()
                            .mark_external_state(ExternalFileState::ChangedOnDisk {
                                revision: changed_revision,
                            })
                            .unwrap_or_else(|error| {
                                panic!("failed to mark reload conflict: {error}")
                            });
                        Some((
                            generation.get(),
                            DiskReloadRequest {
                                generation: 1,
                                origin: DiskReloadOrigin::AutomaticCleanChange,
                                ready_generation: generation.get(),
                                canonical_path: canonical.clone(),
                                document_identity: snapshot.document_identity().clone(),
                                document_revision: snapshot.revision(),
                                expected_file_revision: opened_revision,
                                expected_external_state: ExternalFileState::ChangedOnDisk {
                                    revision: changed_revision,
                                },
                            },
                        ))
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("reload Ready session missing"));
            assert_ne!(ready_generation, 0);
            root.conflict_reload_requests.insert(id, request);
            // Models event C arriving while the B reload is still in flight.
            root.file_watch_deferred_sessions.insert(id);
            root.accept_conflict_reload(id, 1, Err(load_error), window, cx);
            assert!(!root.conflict_reload_requests.contains_key(&id));
            assert!(!root.file_watch_deferred_sessions.contains(&id));
            assert!(root.file_watch_probes.contains_key(&id));
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.sessions.len()), 1);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    fn prepare_loading_test_document(
        root: &mut UmarkRoot,
        display_path: PathBuf,
        canonical_path: PathBuf,
    ) -> (DocumentSessionId, DocumentLoadTicket) {
        let outcome = root
            .tabs
            .open_or_focus(display_path, canonical_path.clone())
            .unwrap_or_else(|error| panic!("failed to create loading test tab: {error}"));
        let ticket = match root
            .load_coordinator
            .as_mut()
            .unwrap_or_else(|| panic!("test shell has no load coordinator"))
            .prepare(outcome.id, canonical_path)
            .unwrap_or_else(|error| panic!("failed to prepare loading test document: {error}"))
        {
            DocumentLoadPreparation::Spawn(ticket) => ticket,
            DocumentLoadPreparation::Coalesced(_) => {
                panic!("loading test document unexpectedly coalesced")
            }
        };
        let descriptor = root
            .tabs
            .descriptor(outcome.id)
            .cloned()
            .unwrap_or_else(|| panic!("loading test descriptor missing"));
        root.sessions.insert(
            outcome.id,
            UiDocumentSession::loading(descriptor, ticket.clone())
                .unwrap_or_else(|error| panic!("failed to create loading test session: {error}")),
        );
        (outcome.id, ticket)
    }

    fn prepared_test_trash_request(
        operation_path: PathBuf,
        affected_identity: PathBuf,
        trashes_workspace_root: bool,
        affected: Vec<DocumentSessionId>,
        kind: umark_macos::FileSystemItemKind,
    ) -> PreparedTrashRequest {
        PreparedTrashRequest {
            plan: TrashPreflightPlan {
                operation_path,
                affected_identity,
                trashes_workspace_root,
                affected,
                workspace_root: None,
                workspace_identity_path: None,
            },
            expected_identity: umark_macos::FileSystemItemIdentity::new(1, 1, kind),
        }
    }

    fn install_ready_test_document(
        root: &mut UmarkRoot,
        display_path: PathBuf,
        canonical_path: PathBuf,
        loaded: LoadedDocument,
        dirty: bool,
        window: &mut Window,
        cx: &mut Context<UmarkRoot>,
    ) -> DocumentSessionId {
        if !file_watch_targets_cover_path(&root.file_watch_active_targets, &canonical_path) {
            root.file_watch_active_targets
                .push(FileWatchTarget::loose_file(canonical_path.clone()));
            root.file_watch_active_targets.sort();
            root.file_watch_active_targets.dedup();
        }
        if !root.durability.is_configured() {
            let recovery_directory = canonical_path
                .parent()
                .unwrap_or_else(|| Path::new("/tmp"))
                .join(".umark-test-recovery");
            root.configure_recovery_directory(recovery_directory, cx)
                .unwrap_or_else(|error| panic!("failed to configure test Recovery: {error}"));
        }
        root.durability.mark_scan_validated_for_test();
        let outcome = root
            .tabs
            .open_or_focus(display_path, canonical_path.clone())
            .unwrap_or_else(|error| panic!("failed to create test tab: {error}"));
        let preparation = root
            .load_coordinator
            .as_mut()
            .unwrap_or_else(|| panic!("test shell has no load coordinator"))
            .prepare(outcome.id, canonical_path)
            .unwrap_or_else(|error| panic!("failed to prepare test load: {error}"));
        let ticket = match preparation {
            DocumentLoadPreparation::Spawn(ticket) => ticket,
            DocumentLoadPreparation::Coalesced(_) => panic!("test load unexpectedly coalesced"),
        };
        let generation = ticket.generation();
        let descriptor = root
            .tabs
            .descriptor(outcome.id)
            .cloned()
            .unwrap_or_else(|| panic!("test tab descriptor missing"));
        root.sessions.insert(
            outcome.id,
            UiDocumentSession::loading(descriptor, ticket)
                .unwrap_or_else(|error| panic!("failed to create test UI session: {error}")),
        );
        let recovery_id = root
            .allocate_session_recovery_id()
            .unwrap_or_else(|error| panic!("failed to allocate test Recovery id: {error}"));
        root.durability
            .register_session(outcome.id, recovery_id, root.autosave_preferences)
            .unwrap_or_else(|error| panic!("failed to register test durability: {error}"));
        let (ready, _) = root
            .build_ready_document_session(outcome.id, loaded, recovery_id, window, cx)
            .unwrap_or_else(|error| panic!("failed to build test Ready session: {error}"));
        assert_eq!(
            root.sessions
                .get_mut(&outcome.id)
                .map(|session| session.apply_ready(generation, ready)),
            Some(SessionTransition::Applied)
        );
        if dirty {
            let document = root
                .sessions
                .get(&outcome.id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("test Ready document missing"));
            document.update(cx, |document, _| {
                let at = Utf8Offset::new(document.len_bytes());
                let selection = Selection::collapsed_at(at, AnchorBias::After);
                let transaction = EditTransaction::try_new(
                    [TextEdit::new(SourceSpan::empty_at(at), " dirty")],
                    selection,
                    selection,
                    EditKind::Insert,
                    document.revision(),
                )
                .unwrap_or_else(|error| panic!("failed to build dirty test edit: {error}"));
                document
                    .apply_transaction(transaction)
                    .unwrap_or_else(|error| panic!("failed to dirty test document: {error}"));
            });
        }
        outcome.id
    }

    fn append_ready_test_document(
        root: &UmarkRoot,
        session_id: DocumentSessionId,
        text: &str,
        cx: &mut Context<UmarkRoot>,
    ) {
        let document = root
            .sessions
            .get(&session_id)
            .and_then(|session| match &session.load_state {
                DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
            })
            .unwrap_or_else(|| panic!("Ready test document missing"));
        document.update(cx, |document, _| {
            let at = Utf8Offset::new(document.len_bytes());
            let selection = Selection::collapsed_at(at, AnchorBias::After);
            let transaction = EditTransaction::try_new(
                [TextEdit::new(SourceSpan::empty_at(at), text)],
                selection,
                selection,
                EditKind::Insert,
                document.revision(),
            )
            .unwrap_or_else(|error| panic!("failed to build test edit: {error}"));
            document
                .apply_transaction(transaction)
                .unwrap_or_else(|error| panic!("failed to apply test edit: {error}"));
        });
    }

    fn write_recovery_candidate(
        store: &RecoveryStore,
        id: RecoveryId,
        text: &str,
        source_path: Option<&Path>,
        source_revision: Option<umark_document::FileRevision>,
    ) -> RecoveryCandidate {
        let document = DocumentBuffer::from_text(text);
        let snapshot = document
            .committed_snapshot()
            .unwrap_or_else(|error| panic!("failed to snapshot Recovery fixture: {error}"));
        store
            .write_blocking(id, &snapshot, source_path, source_revision)
            .unwrap_or_else(|error| panic!("failed to write Recovery fixture: {error}"));
        RecoveryCandidate::inspect_source_blocking(
            store
                .read_blocking(id)
                .unwrap_or_else(|error| panic!("failed to read Recovery fixture: {error}")),
        )
    }

    fn accept_loaded_test_document(
        root: &mut UmarkRoot,
        display_path: PathBuf,
        canonical_path: PathBuf,
        loaded: LoadedDocument,
        window: &mut Window,
        cx: &mut Context<UmarkRoot>,
    ) -> DocumentSessionId {
        if !file_watch_targets_cover_path(&root.file_watch_active_targets, &canonical_path) {
            root.file_watch_active_targets
                .push(FileWatchTarget::loose_file(canonical_path.clone()));
            root.file_watch_active_targets.sort();
            root.file_watch_active_targets.dedup();
        }
        let outcome = root
            .tabs
            .open_or_focus(display_path, canonical_path.clone())
            .unwrap_or_else(|error| panic!("failed to create test tab: {error}"));
        let ticket = match root
            .load_coordinator
            .as_mut()
            .unwrap_or_else(|| panic!("test shell has no load coordinator"))
            .prepare(outcome.id, canonical_path)
            .unwrap_or_else(|error| panic!("failed to prepare test load: {error}"))
        {
            DocumentLoadPreparation::Spawn(ticket) => ticket,
            DocumentLoadPreparation::Coalesced(_) => panic!("test load unexpectedly coalesced"),
        };
        let descriptor = root
            .tabs
            .descriptor(outcome.id)
            .cloned()
            .unwrap_or_else(|| panic!("test tab descriptor missing"));
        root.sessions.insert(
            outcome.id,
            UiDocumentSession::loading(descriptor, ticket.clone())
                .unwrap_or_else(|error| panic!("failed to create test UI session: {error}")),
        );
        root.accept_document_load(ticket, Ok(loaded), window, cx);
        outcome.id
    }

    #[gpui::test]
    fn clean_tab_close_finishes_cleanup_queued_behind_active_recovery_write(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("close-recovery-lane");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("close.md");
        std::fs::write(&file, b"# close\n")
            .unwrap_or_else(|error| panic!("failed to write test file: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test file: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test file: {error}"));
        let recovery_directory = root_path.join(".umark-test-recovery");
        let active_job = Rc::new(RefCell::new(None));
        let active_job_for_window = Rc::clone(&active_job);
        let session_id = Rc::new(RefCell::new(None));
        let session_id_for_window = Rc::clone(&session_id);
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id = install_ready_test_document(
                &mut root,
                file,
                canonical.clone(),
                loaded,
                true,
                window,
                cx,
            );
            let document = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready close test document missing"));
            let recovery_snapshot = document
                .read(cx)
                .committed_snapshot()
                .unwrap_or_else(|error| panic!("failed to capture Recovery snapshot: {error}"));
            let job = root
                .durability
                .prepare_recovery_write(id, recovery_snapshot, None, None)
                .unwrap_or_else(|error| panic!("failed to prepare Recovery write: {error}"))
                .into_job()
                .unwrap_or_else(|| panic!("first Recovery write was not runnable"));
            let (_, save_point) = document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to capture test save point: {error}"));
            document
                .update(cx, |document, _| document.acknowledge_saved(&save_point))
                .unwrap_or_else(|error| panic!("failed to acknowledge test save point: {error}"));
            *active_job_for_window.borrow_mut() = Some(job);
            *session_id_for_window.borrow_mut() = Some(id);
            root.force_close_tab(id, window, cx);
            assert!(root.closing_recovery_sessions.contains(&id));
            assert!(!root.sessions.contains_key(&id));
            root
        });
        let id = session_id
            .borrow()
            .unwrap_or_else(|| panic!("close test session id missing"));
        let first_completion = active_job
            .borrow_mut()
            .take()
            .unwrap_or_else(|| panic!("active Recovery job missing"))
            .run();
        let cleanup = root.update(cx, |root, _| {
            root.durability
                .accept_recovery(first_completion)
                .follow_up
                .unwrap_or_else(|| panic!("queued cleanup was not promoted"))
        });
        let cleanup_completion = cleanup.run();
        root.update(cx, |root, _| {
            let accepted = root.durability.accept_recovery(cleanup_completion);
            assert!(accepted.error.is_none());
            assert!(accepted.follow_up.is_none());
            assert!(root.finish_closing_recovery_session(id).is_none());
            assert!(!root.closing_recovery_sessions.contains(&id));
        });
        assert!(
            RecoveryStore::new(recovery_directory)
                .list_blocking()
                .unwrap_or_else(|error| panic!("failed to list Recovery store: {error}"))
                .is_empty()
        );
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn isolated_recovery_uses_a_distinct_untitled_slot(cx: &mut TestAppContext) {
        let source_id = RecoveryId::from_source_path(Path::new("/tmp/umark-source.md"))
            .unwrap_or_else(|error| panic!("failed to derive source Recovery id: {error}"));
        let (root, cx) = cx.add_window_view(UmarkRoot::new);
        root.update(cx, |root, _| {
            let first = root
                .allocate_session_recovery_id()
                .unwrap_or_else(|error| panic!("failed to allocate isolated Recovery id: {error}"));
            let second = root
                .allocate_session_recovery_id()
                .unwrap_or_else(|error| panic!("failed to allocate second Recovery id: {error}"));
            assert_ne!(first, source_id);
            assert_ne!(second, source_id);
            assert_ne!(first, second);
        });
    }

    #[gpui::test]
    fn queued_recovery_prompt_retries_after_an_unrelated_dialog_closes(cx: &mut TestAppContext) {
        let root_path = scratch_directory("recovery-prompt-retry");
        let recovery_directory = root_path.join("recovery");
        let store = RecoveryStore::new(recovery_directory.clone());
        let recovery_id = RecoveryId::from_stable_key(b"recovery-prompt-retry");
        let document = DocumentBuffer::from_text("# recovered\n");
        let snapshot = document
            .committed_snapshot()
            .unwrap_or_else(|error| panic!("failed to snapshot Recovery fixture: {error}"));
        store
            .write_blocking(recovery_id, &snapshot, None, None)
            .unwrap_or_else(|error| panic!("failed to write Recovery fixture: {error}"));
        let candidate = RecoveryCandidate::inspect_source_blocking(
            store
                .read_blocking(recovery_id)
                .unwrap_or_else(|error| panic!("failed to read Recovery fixture: {error}")),
        );

        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_directory, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery: {error}"));
            root.recovery_candidates.push_back(candidate);
            root.present_next_recovery_candidate_with_dialog_state(true, window, cx);
            assert!(root.recovery_prompt_retry_scheduled);
            assert!(!root.recovery_prompt_active);

            // This helper is the testable policy seam for the same callback
            // after the unrelated component dialog has closed. The scheduled
            // retry remains live and is harmless because the prompt-active
            // guard is checked before consulting the component Root again.
            root.present_next_recovery_candidate_with_dialog_state(false, window, cx);
            assert!(root.recovery_prompt_active);
            assert!(!root.recovery_prompt_retry_scheduled);
            root
        });
        assert!(root.read_with(cx, |root, _| root.recovery_prompt_active));
        assert!(!root.read_with(cx, |root, _| root.recovery_prompt_retry_scheduled));
        cx.simulate_prompt_answer("Later");
        cx.run_until_parked();
        assert!(!root.read_with(cx, |root, _| root.recovery_prompt_active));
        assert!(root.read_with(cx, |root, _| root.recovery_candidates.is_empty()));
        assert!(
            store.read_blocking(recovery_id).is_ok(),
            "Later must leave the physical Recovery record for the next launch"
        );
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn new_document_is_pathless_and_save_routes_to_save_as(cx: &mut TestAppContext) {
        let root_path = scratch_directory("untitled-save-as-action");
        let recovery_directory = root_path.join("recovery");
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_directory, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery: {error}"));
            root.durability.mark_scan_validated_for_test();
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable safe editing: {error}"));
            root.new_document_action(&NewDocument, window, cx);
            let id = root
                .tabs
                .active()
                .unwrap_or_else(|| panic!("Cmd-N did not create an active Untitled tab"));
            let descriptor = root
                .tabs
                .descriptor(id)
                .unwrap_or_else(|| panic!("Untitled tab descriptor missing"));
            assert!(descriptor.is_untitled());
            assert!(descriptor.path().is_none());
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Untitled Ready session missing"));
            assert!(ready.persistence().target().is_none());
            root.save_document_action(&SaveDocument, window, cx);
            assert!(root.save_as_interaction.is_some());
            root
        });
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();
        assert!(root.read_with(cx, |root, _| root.save_as_interaction.is_none()));
        assert!(root.read_with(cx, |root, _| {
            root.tabs
                .active()
                .and_then(|id| root.tabs.descriptor(id))
                .is_some_and(|descriptor| descriptor.path().is_none())
        }));
        assert!(!root_path.join("Untitled.md").exists());
        if root_path.exists() {
            std::fs::remove_dir_all(root_path)
                .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
        }
    }

    #[gpui::test]
    fn recovery_restore_preserves_file_backing_and_untitled_identity(cx: &mut TestAppContext) {
        let root_path = scratch_directory("recovery-restore-backing");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let source = root_path.join("source.md");
        std::fs::write(&source, b"# disk\n")
            .unwrap_or_else(|error| panic!("failed to write source file: {error}"));
        let source = std::fs::canonicalize(source)
            .unwrap_or_else(|error| panic!("failed to canonicalize source: {error}"));
        let source_revision = read_file_revision_blocking(&source)
            .unwrap_or_else(|error| panic!("failed to read source revision: {error}"));
        let recovery_directory = root_path.join("recovery");
        let store = RecoveryStore::new(recovery_directory.clone());
        let file_id = RecoveryId::from_stable_key(b"path-backed-restore");
        let untitled_id = RecoveryId::from_stable_key(b"untitled-restore");
        let file_candidate = write_recovery_candidate(
            &store,
            file_id,
            "# recovered file\n",
            Some(&source),
            Some(source_revision),
        );
        let untitled_candidate =
            write_recovery_candidate(&store, untitled_id, "# recovered untitled\n", None, None);
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_directory, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery: {error}"));
            root.durability.mark_scan_validated_for_test();
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable safe editing: {error}"));
            assert!(root.install_recovery_candidate(file_candidate, window, cx));
            assert!(root.install_recovery_candidate(untitled_candidate, window, cx));

            let file_descriptor = root
                .tabs
                .descriptor_for_canonical_path(&source)
                .unwrap_or_else(|| panic!("path-backed Recovery did not retain its source"));
            let file_ready = root
                .sessions
                .get(&file_descriptor.id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("path-backed recovered session missing"));
            assert_eq!(file_ready.recovery_id(), file_id);
            assert_eq!(file_ready.persistence().target(), Some(source.as_path()));

            let untitled_descriptor = root
                .tabs
                .tabs()
                .iter()
                .find(|descriptor| descriptor.recovery_id() == Some(untitled_id))
                .unwrap_or_else(|| panic!("Untitled Recovery tab missing"));
            assert!(untitled_descriptor.is_untitled());
            let untitled_ready = root
                .sessions
                .get(&untitled_descriptor.id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Untitled recovered session missing"));
            assert_eq!(untitled_ready.recovery_id(), untitled_id);
            assert!(untitled_ready.persistence().target().is_none());
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.tabs.len()), 2);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn recovery_later_advances_to_discardable_sibling(cx: &mut TestAppContext) {
        let root_path = scratch_directory("recovery-later-sibling");
        let recovery_directory = root_path.join("recovery");
        let store = RecoveryStore::new(recovery_directory.clone());
        let later_id = RecoveryId::from_stable_key(b"later-recovery");
        let discard_id = RecoveryId::from_stable_key(b"discard-recovery");
        let later = write_recovery_candidate(&store, later_id, "later", None, None);
        let discard = write_recovery_candidate(&store, discard_id, "discard", None, None);
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_directory, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery: {error}"));
            root.recovery_candidates.extend([later, discard]);
            root.defer_current_recovery_candidate(cx);
            assert_eq!(root.recovery_candidates.len(), 1);
            root.present_next_recovery_candidate_with_dialog_state(false, window, cx);
            root
        });
        assert!(root.read_with(cx, |root, _| root.recovery_prompt_active));
        assert_eq!(
            root.read_with(cx, |root, _| root.recovery_candidates.len()),
            1
        );
        cx.simulate_prompt_answer("Discard");
        cx.run_until_parked();
        assert!(!root.read_with(cx, |root, _| root.recovery_prompt_active));
        assert!(root.read_with(cx, |root, _| root.recovery_candidates.is_empty()));
        assert!(store.read_blocking(later_id).is_ok());
        assert!(store.read_blocking(discard_id).is_err());
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn native_termination_makes_dirty_untitled_recovery_durable(cx: &mut TestAppContext) {
        let root_path = scratch_directory("native-untitled-recovery");
        let recovery_directory = root_path.join("recovery");
        let outcome = Rc::new(RefCell::new(None));
        let outcome_for_window = Rc::clone(&outcome);
        let recovery_id = Rc::new(RefCell::new(None));
        let recovery_id_for_window = Rc::clone(&recovery_id);
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_directory, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery: {error}"));
            root.durability.mark_scan_validated_for_test();
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable safe editing: {error}"));
            root.new_document_action(&NewDocument, window, cx);
            let id = root
                .tabs
                .active()
                .unwrap_or_else(|| panic!("Untitled session missing"));
            let id_for_store = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.recovery_id()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Untitled Recovery identity missing"));
            *recovery_id_for_window.borrow_mut() = Some(id_for_store);
            append_ready_test_document(&root, id, "durable untitled", cx);
            root.begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("failed to begin native review: {error}"));
            let task = root
                .prepare_recovery_for_native_termination(
                    NativeTerminationRecoveryIntent::EnsureDurable,
                    window,
                    cx,
                )
                .unwrap_or_else(|error| panic!("failed to prepare native Recovery: {error}"));
            cx.spawn_in(window, async move |_, _| {
                *outcome_for_window.borrow_mut() = Some(task.await);
            })
            .detach();
            root
        });
        cx.run_until_parked();
        let result = outcome
            .borrow_mut()
            .take()
            .unwrap_or_else(|| panic!("native Recovery task did not finish"));
        assert!(matches!(
            result,
            Ok(NativeTerminationRecoveryOutcome {
                processed: 1,
                retained: 1,
                ..
            })
        ));
        let id = recovery_id
            .borrow()
            .unwrap_or_else(|| panic!("Recovery id missing"));
        let recovered = RecoveryStore::new(root_path.join("recovery"))
            .read_blocking(id)
            .unwrap_or_else(|error| panic!("durable Untitled Recovery missing: {error}"));
        assert_eq!(recovered.source_path(), None);
        assert!(
            recovered
                .into_document()
                .materialize_text()
                .contains("durable untitled")
        );
        assert_eq!(root.read_with(cx, |root, _| root.tabs.len()), 1);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn native_termination_denies_when_untitled_recovery_write_fails(cx: &mut TestAppContext) {
        let root_path = scratch_directory("native-untitled-recovery-failure");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let recovery_path = root_path.join("recovery-is-a-file");
        std::fs::write(&recovery_path, b"not a directory")
            .unwrap_or_else(|error| panic!("failed to create Recovery failure fixture: {error}"));
        let outcome = Rc::new(RefCell::new(None));
        let outcome_for_window = Rc::clone(&outcome);
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_path, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery: {error}"));
            root.durability.mark_scan_validated_for_test();
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable safe editing: {error}"));
            root.new_document_action(&NewDocument, window, cx);
            let id = root
                .tabs
                .active()
                .unwrap_or_else(|| panic!("Untitled session missing"));
            append_ready_test_document(&root, id, "must survive", cx);
            root.begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("failed to begin native review: {error}"));
            let task = root
                .prepare_recovery_for_native_termination(
                    NativeTerminationRecoveryIntent::EnsureDurable,
                    window,
                    cx,
                )
                .unwrap_or_else(|error| panic!("failed to prepare native Recovery: {error}"));
            cx.spawn_in(window, async move |_, _| {
                *outcome_for_window.borrow_mut() = Some(task.await);
            })
            .detach();
            root
        });
        cx.run_until_parked();
        assert!(matches!(
            outcome.borrow_mut().take(),
            Some(Err(TerminationRecoveryError::WorkerFailed { .. }))
        ));
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn tab_switch_window_blur_and_composition_end_drive_durability_boundaries(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("durability-boundaries");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let first = root_path.join("first.md");
        let second = root_path.join("second.md");
        std::fs::write(&first, b"# first\n")
            .unwrap_or_else(|error| panic!("failed to write first test file: {error}"));
        std::fs::write(&second, b"# second\n")
            .unwrap_or_else(|error| panic!("failed to write second test file: {error}"));
        let first_canonical = std::fs::canonicalize(&first)
            .unwrap_or_else(|error| panic!("failed to canonicalize first file: {error}"));
        let second_canonical = std::fs::canonicalize(&second)
            .unwrap_or_else(|error| panic!("failed to canonicalize second file: {error}"));
        let first_loaded = load_utf8_file_blocking(&first_canonical)
            .unwrap_or_else(|error| panic!("failed to load first file: {error}"));
        let second_loaded = load_utf8_file_blocking(&second_canonical)
            .unwrap_or_else(|error| panic!("failed to load second file: {error}"));
        let second_id = Rc::new(RefCell::new(None));
        let second_id_for_window = Rc::clone(&second_id);
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let first_id = install_ready_test_document(
                &mut root,
                first,
                first_canonical,
                first_loaded,
                true,
                window,
                cx,
            );
            let second_id = install_ready_test_document(
                &mut root,
                second,
                second_canonical,
                second_loaded,
                false,
                window,
                cx,
            );
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable safe editing: {error}"));
            root.activate_tab(first_id, window, cx);
            root.activate_tab(second_id, window, cx);
            assert!(matches!(
                root.sessions.get(&first_id).map(|session| &session.load_state),
                Some(DocumentLoadState::Ready { session, .. })
                    if matches!(session.persistence().state(), DocumentPersistenceState::Saving { .. })
            ));

            append_ready_test_document(&root, second_id, " blur-dirty", cx);
            if let Some(DocumentLoadState::Ready { session, .. }) = root
                .sessions
                .get_mut(&second_id)
                .map(|session| &mut session.load_state)
            {
                session.synchronize_document_dirty(cx);
            }
            root.autosave_tasks.clear();
            root.recovery_debounce_tasks.clear();
            root.handle_document_source_event(
                second_id,
                umark_source_editor::SourceEditorEvent::CompositionChanged,
                window,
                cx,
            );
            assert!(root.autosave_tasks.contains_key(&second_id));
            assert!(root.recovery_debounce_tasks.contains_key(&second_id));
            root.autosave_tasks.clear();
            root.recovery_debounce_tasks.clear();
            *second_id_for_window.borrow_mut() = Some(second_id);
            root
        });
        cx.deactivate_window();
        cx.update(|window, app| {
            root.update(app, |root, cx| {
                root.window_activation_changed(window, cx);
            });
        });
        cx.run_until_parked();
        let id = second_id
            .borrow()
            .unwrap_or_else(|| panic!("second session id missing"));
        assert!(root.read_with(cx, |root, cx| matches!(
            root.sessions.get(&id).map(|session| &session.load_state),
            Some(DocumentLoadState::Ready { session, .. }) if !session.is_dirty(cx)
        )));
        let saved = std::fs::read_to_string(root_path.join("second.md"))
            .unwrap_or_else(|error| panic!("failed to read blurred save: {error}"));
        assert!(saved.ends_with(" blur-dirty"));
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn autosave_rearms_while_save_is_active_and_after_native_review_cancel(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("autosave-rearm");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("rearm.md");
        std::fs::write(&file, b"# rearm\n")
            .unwrap_or_else(|error| panic!("failed to write test file: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test file: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test file: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            let document = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready autosave test document missing"));
            let (snapshot, save_point) = document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to capture active save: {error}"));
            let ready = root
                .sessions
                .get_mut(&id)
                .and_then(|session| match &mut session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready autosave persistence missing"));
            ready.synchronize_document_dirty(cx);
            let active_save = match ready
                .persistence_mut()
                .prepare_save(snapshot, save_point)
                .unwrap_or_else(|error| panic!("failed to prepare active save: {error}"))
            {
                SavePreparation::Spawn(job) => job,
                SavePreparation::PendingLatest { .. } => {
                    panic!("first save unexpectedly became pending")
                }
            };
            document.update(cx, |document, _| {
                let at = Utf8Offset::new(document.len_bytes());
                let selection = Selection::collapsed_at(at, AnchorBias::After);
                let transaction = EditTransaction::try_new(
                    [TextEdit::new(SourceSpan::empty_at(at), " latest")],
                    selection,
                    selection,
                    EditKind::Insert,
                    document.revision(),
                )
                .unwrap_or_else(|error| panic!("failed to build latest edit: {error}"));
                document
                    .apply_transaction(transaction)
                    .unwrap_or_else(|error| panic!("failed to apply latest edit: {error}"));
            });
            let revision = document.read(cx).revision();
            let intent = root
                .durability
                .prepare_debounced_autosave(id, revision)
                .unwrap_or_else(|error| panic!("failed to prepare autosave intent: {error}"))
                .unwrap_or_else(|| panic!("autosave intent was disabled"));
            root.evaluate_autosave_intent(intent, window, cx);
            assert!(root.autosave_tasks.contains_key(&id));
            root.autosave_tasks.clear();
            root.recovery_debounce_tasks.clear();
            root.accept_save_completion(active_save.run(), window, cx);
            assert!(root.autosave_tasks.contains_key(&id));
            assert!(root.recovery_debounce_tasks.contains_key(&id));

            root.begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("failed to begin native review: {error}"));
            assert!(root.autosave_tasks.is_empty());
            assert!(root.recovery_debounce_tasks.is_empty());
            root.prepare_current_recovery_write(id, window, cx);
            assert!(!root.durability.has_recovery_activity(id));
            root.cancel_native_termination_review(window, cx);
            assert!(root.autosave_tasks.contains_key(&id));
            assert!(root.recovery_debounce_tasks.contains_key(&id));
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.sessions.len()), 1);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn cancelled_file_operation_rearms_globally_deferred_autosave(cx: &mut TestAppContext) {
        let root_path = scratch_directory("file-operation-autosave-rearm");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("dirty.md");
        std::fs::write(&file, b"# dirty\n")
            .unwrap_or_else(|error| panic!("failed to write test file: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test file: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test file: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            let revision = root
                .ready_document_revision(id, cx)
                .unwrap_or_else(|| panic!("dirty document revision missing"));
            let intent = root
                .durability
                .prepare_debounced_autosave(id, revision)
                .unwrap_or_else(|error| panic!("failed to prepare autosave intent: {error}"))
                .unwrap_or_else(|| panic!("autosave intent unexpectedly disabled"));
            root.autosave_tasks.clear();
            let generation = root
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("file operation should start"));

            root.evaluate_autosave_intent(intent, window, cx);
            assert!(!root.autosave_tasks.contains_key(&id));
            assert!(root.sessions.get(&id).is_some_and(|session| {
                matches!(
                    &session.load_state,
                    DocumentLoadState::Ready { session, .. } if session.is_dirty(cx)
                )
            }));

            // Models cancelling a New/Rename/Move system dialog before any
            // filesystem job or affected-session list exists.
            root.finish_file_operation(generation, &[], window, cx);
            assert!(root.autosave_tasks.contains_key(&id));
            root
        });
        assert!(root.read_with(cx, |root, _| !root.file_operation_active));
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn restored_and_toggled_autosave_preferences_rearm_dirty_file_sessions(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("autosave-preference-rearm");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("preferences.md");
        std::fs::write(&file, b"# preferences\n")
            .unwrap_or_else(|error| panic!("failed to write test file: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test file: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test file: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            root.autosave_tasks.clear();
            let restored = PersistedApplicationStateV4 {
                autosave: AutosavePreferences::try_new(true, 1_200)
                    .unwrap_or_else(|error| panic!("invalid restored preferences: {error}")),
                ..PersistedApplicationStateV4::default()
            };
            root.restore_application_state(restored, window, cx);
            assert_eq!(root.autosave_preferences.delay_ms, 1_200);
            assert!(root.autosave_tasks.contains_key(&id));

            root.set_autosave_enabled(false, window, cx);
            assert!(!root.autosave_preferences.enabled);
            assert!(root.autosave_tasks.is_empty());
            root.set_autosave_enabled(true, window, cx);
            assert!(root.autosave_preferences.enabled);
            assert!(root.autosave_tasks.contains_key(&id));
            root
        });
        assert!(root.read_with(cx, |root, _| root.autosave_preferences.enabled));
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[test]
    fn terminal_follow_up_failure_rearms_recovery_against_last_successful_revision() {
        let successful_with_follow_up =
            persistence_reschedule_after_completion(true, true, true, false);
        assert_eq!(
            successful_with_follow_up,
            PersistenceReschedule {
                autosave: false,
                recovery: false,
            }
        );
        let terminal_failure = persistence_reschedule_after_completion(false, false, true, false);
        assert_eq!(
            terminal_failure,
            PersistenceReschedule {
                autosave: false,
                recovery: true,
            }
        );
    }

    #[test]
    fn autosave_pauses_after_conflict_or_save_failure_instead_of_blind_retry() {
        let session_id = DocumentSessionId::try_new(77)
            .unwrap_or_else(|error| panic!("invalid test session id: {error}"));
        let conflict = DocumentPersistenceState::Conflict {
            disk_revision: None,
        };
        let failed = DocumentPersistenceState::SaveFailed {
            error: Arc::new(DocumentSaveError::SaveAsRequired { session_id }),
        };
        assert_eq!(
            autosave_disposition(true, true, false, &conflict, false),
            AutosaveDisposition::Pause
        );
        assert_eq!(
            autosave_disposition(true, true, false, &failed, false),
            AutosaveDisposition::Pause
        );
        assert_eq!(
            autosave_disposition(true, true, false, &DocumentPersistenceState::Dirty, false,),
            AutosaveDisposition::StartSave
        );
        assert_eq!(
            autosave_disposition(false, true, false, &DocumentPersistenceState::Dirty, false,),
            AutosaveDisposition::Pause,
            "Untitled documents rely on Recovery until explicit Save As"
        );
    }

    #[gpui::test]
    fn confirmed_disk_reload_cancels_timers_and_exact_cleans_recovery(cx: &mut TestAppContext) {
        let root_path = scratch_directory("reload-recovery-cleanup");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("reload.md");
        std::fs::write(&file, b"# disk\n")
            .unwrap_or_else(|error| panic!("failed to write test file: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test file: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load initial test file: {error}"));
        let recovery_directory = root_path.join(".umark-test-recovery");
        let identities = Rc::new(RefCell::new(None));
        let identities_for_window = Rc::clone(&identities);
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id = install_ready_test_document(
                &mut root,
                file,
                canonical.clone(),
                loaded,
                true,
                window,
                cx,
            );
            let (document, editor_id, preview_id, source_revision) = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        session.document().clone(),
                        session.source_editor().entity_id(),
                        session.preview().entity_id(),
                        session.persistence().file_revision(),
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready reload test document missing"));
            *identities_for_window.borrow_mut() =
                Some((document.clone(), editor_id, preview_id, id));
            let snapshot = document
                .read(cx)
                .committed_snapshot()
                .unwrap_or_else(|error| panic!("failed to capture Recovery snapshot: {error}"));
            let write = root
                .durability
                .prepare_recovery_write(id, snapshot, Some(canonical.clone()), source_revision)
                .unwrap_or_else(|error| panic!("failed to prepare Recovery write: {error}"))
                .into_job()
                .unwrap_or_else(|| panic!("Recovery write was not runnable"));
            let accepted = root.durability.accept_recovery(write.run());
            assert!(accepted.error.is_none());

            root.schedule_debounced_autosave(id, window, cx);
            root.schedule_debounced_recovery(id, window, cx);
            assert!(root.autosave_tasks.contains_key(&id));
            assert!(root.recovery_debounce_tasks.contains_key(&id));

            std::fs::write(&canonical, b"# external\n")
                .unwrap_or_else(|error| panic!("failed to write external text: {error}"));
            let disk_revision = read_file_revision_blocking(&canonical)
                .unwrap_or_else(|error| panic!("failed to hash external text: {error}"));
            if let Some(DocumentLoadState::Ready { session, .. }) = root
                .sessions
                .get_mut(&id)
                .map(|session| &mut session.load_state)
            {
                session
                    .persistence_mut()
                    .mark_external_state(ExternalFileState::ChangedOnDisk {
                        revision: disk_revision,
                    })
                    .unwrap_or_else(|error| panic!("failed to mark conflict: {error}"));
            }
            root.reload_conflicted_document(id, window, cx);
            root
        });
        cx.run_until_parked();
        let (document, editor_id, preview_id, id) = identities
            .borrow()
            .as_ref()
            .cloned()
            .unwrap_or_else(|| panic!("reload identity fixture missing"));
        root.read_with(cx, |root, cx| {
            assert_eq!(root.sessions.len(), 1);
            let ready = root
                .sessions
                .values()
                .find_map(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("reloaded session is not Ready"));
            assert_eq!(ready.document().entity_id(), document.entity_id());
            assert_eq!(ready.source_editor().entity_id(), editor_id);
            assert_eq!(ready.preview().entity_id(), preview_id);
            assert_eq!(ready.document().read(cx).materialize_text(), "# external\n");
            assert!(!ready.document().read(cx).is_dirty());
            assert!(!root.autosave_tasks.contains_key(&id));
            assert!(!root.recovery_debounce_tasks.contains_key(&id));
        });
        assert!(
            RecoveryStore::new(recovery_directory)
                .list_blocking()
                .unwrap_or_else(|error| panic!("failed to list Recovery store: {error}"))
                .is_empty()
        );
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn save_as_with_a_newer_edit_rearms_path_associated_recovery(cx: &mut TestAppContext) {
        let root_path = scratch_directory("save-as-recovery-rearm");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let recovery_directory = root_path.join("recovery");
        let target = root_path.join("saved.md");
        let target_for_window = target.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_directory, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery: {error}"));
            let recovery_id = root
                .allocate_session_recovery_id()
                .unwrap_or_else(|error| panic!("failed to allocate Recovery identity: {error}"));
            let id = root
                .install_pathless_document(recovery_id, DocumentBuffer::new(), None, window, cx)
                .unwrap_or_else(|| panic!("failed to install Untitled session"));
            let preview_generation = root
                .sessions
                .get(&id)
                .map(UiDocumentSession::preview_generation)
                .unwrap_or_else(|| panic!("Untitled Preview generation missing"));
            let old_path_image_ticket = match root
                .image_load_coordinator
                .as_mut()
                .unwrap_or_else(|| panic!("image coordinator missing"))
                .prepare(id, preview_generation, 700)
                .unwrap_or_else(|error| panic!("image request preparation failed: {error}"))
            {
                LocalImageLoadPreparation::Spawn(ticket) => ticket,
                LocalImageLoadPreparation::Coalesced(_) => {
                    panic!("first path-sensitive image request unexpectedly coalesced")
                }
            };
            let document = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Untitled document missing"));
            document.update(cx, |document, _| {
                let at = Utf8Offset::new(0);
                let selection = Selection::collapsed_at(at, AnchorBias::After);
                let transaction = EditTransaction::try_new(
                    [TextEdit::new(SourceSpan::empty_at(at), "v1")],
                    selection,
                    selection,
                    EditKind::Insert,
                    document.revision(),
                )
                .unwrap_or_else(|error| panic!("failed to build first edit: {error}"));
                document
                    .apply_transaction(transaction)
                    .unwrap_or_else(|error| panic!("failed to apply first edit: {error}"));
            });
            let (snapshot, save_point) = document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to capture Save As candidate: {error}"));
            let staged = PreparedSaveAsTarget {
                display_path: target_for_window.clone(),
                canonical_path: target_for_window.clone(),
                precondition: SavePrecondition::Missing,
            };
            root.save_targets
                .reserve(id, staged.clone())
                .unwrap_or_else(|owner| panic!("Save As target owned by session {}", owner.get()));
            let save_job = root
                .sessions
                .get_mut(&id)
                .and_then(|session| match &mut session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Untitled persistence missing"))
                .persistence_mut()
                .prepare_save_to(
                    snapshot,
                    save_point,
                    staged.canonical_path,
                    staged.precondition,
                )
                .unwrap_or_else(|error| panic!("failed to prepare Save As: {error}"))
                .into_job()
                .unwrap_or_else(|| panic!("Save As unexpectedly became pending"));
            document.update(cx, |document, _| {
                let at = Utf8Offset::new(document.len_bytes());
                let selection = Selection::collapsed_at(at, AnchorBias::After);
                let transaction = EditTransaction::try_new(
                    [TextEdit::new(SourceSpan::empty_at(at), " v2")],
                    selection,
                    selection,
                    EditKind::Insert,
                    document.revision(),
                )
                .unwrap_or_else(|error| panic!("failed to build newer edit: {error}"));
                document
                    .apply_transaction(transaction)
                    .unwrap_or_else(|error| panic!("failed to apply newer edit: {error}"));
            });
            root.accept_save_completion(save_job.run(), window, cx);
            assert_eq!(
                root.image_load_coordinator
                    .as_mut()
                    .unwrap_or_else(|| panic!("image coordinator missing after Save As"))
                    .accept(&old_path_image_ticket, Some(preview_generation)),
                LocalImageLoadAcceptance::StaleGeneration
            );
            assert!(matches!(
                root.image_load_coordinator
                    .as_mut()
                    .unwrap_or_else(|| panic!("image coordinator missing after invalidation"))
                    .prepare(id, preview_generation, 700)
                    .unwrap_or_else(|error| panic!("fresh image request failed: {error}")),
                LocalImageLoadPreparation::Spawn(_)
            ));
            let descriptor = root
                .tabs
                .descriptor(id)
                .unwrap_or_else(|| panic!("retargeted tab missing"));
            assert_eq!(
                descriptor.canonical_path(),
                Some(target_for_window.as_path())
            );
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("retargeted Ready session missing"));
            assert!(ready.persistence().file_revision().is_some());
            assert!(ready.is_dirty(cx));
            assert_eq!(
                ready.editing_mode(),
                RealFileEditingMode::ReadOnlyFileWatchingUnavailable
            );
            assert!(root.file_watch_fail_closed_sessions.contains(&id));
            assert!(!root.autosave_tasks.contains_key(&id));
            assert!(root.recovery_debounce_tasks.contains_key(&id));
            root
        });
        assert_eq!(
            std::fs::read_to_string(&target)
                .unwrap_or_else(|error| panic!("failed to read Save As target: {error}")),
            "v1"
        );
        assert_eq!(root.read_with(cx, |root, _| root.sessions.len()), 1);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn safe_termination_gate_enables_all_ready_editors_only_outside_review(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("termination-gate");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("gated.md");
        std::fs::write(&file, b"# gated\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let second_file = root_path.join("second.md");
        std::fs::write(&second_file, b"# second\n")
            .unwrap_or_else(|error| panic!("failed to create second test document: {error}"));
        let second_canonical = std::fs::canonicalize(&second_file)
            .unwrap_or_else(|error| panic!("failed to canonicalize second test document: {error}"));
        let second_loaded = load_utf8_file_blocking(&second_canonical)
            .unwrap_or_else(|error| panic!("failed to load second test document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            install_ready_test_document(
                &mut root,
                second_file,
                second_canonical,
                second_loaded,
                false,
                window,
                cx,
            );
            root
        });

        cx.update(|window, app| {
            root.update(app, |root, cx| {
                assert_eq!(
                    root.safe_termination_availability(),
                    SafeTerminationAvailability::Unavailable
                );
                assert!(root.sessions.values().all(|session| {
                    matches!(
                        &session.load_state,
                        DocumentLoadState::Ready { session, .. }
                            if session.editing_mode()
                                == RealFileEditingMode::ReadOnlySafeTerminationUnavailable
                                && session.source_editor().read(cx).is_read_only()
                    )
                }));
                let snapshot = root
                    .begin_native_termination_review(cx)
                    .unwrap_or_else(|error| panic!("termination review failed: {error}"));
                assert_eq!(snapshot.documents.len(), 2);
                assert!(
                    snapshot
                        .documents
                        .iter()
                        .all(|document| document.state == TerminationDocumentState::Clean)
                );
                assert!(matches!(
                    root.enable_safe_termination_editing(cx),
                    Err(TerminationControlError::NativeTerminationReviewActive)
                ));
                assert!(root.sessions.values().all(|session| {
                    matches!(
                        &session.load_state,
                        DocumentLoadState::Ready { session, .. }
                            if session.editing_mode()
                                == RealFileEditingMode::SuspendedForTerminationReview
                                && session.source_editor().read(cx).is_read_only()
                    )
                }));
                root.cancel_native_termination_review(window, cx);
                assert!(root.sessions.values().all(|session| {
                    matches!(
                        &session.load_state,
                        DocumentLoadState::Ready { session, .. }
                            if session.editing_mode()
                                == RealFileEditingMode::ReadOnlySafeTerminationUnavailable
                                && session.source_editor().read(cx).is_read_only()
                    )
                }));

                root.enable_safe_termination_editing(cx)
                    .unwrap_or_else(|error| panic!("failed to enable safe editing: {error}"));
                assert_eq!(
                    root.safe_termination_availability(),
                    SafeTerminationAvailability::Available
                );
                assert!(root.sessions.values().all(|session| {
                    matches!(
                        &session.load_state,
                        DocumentLoadState::Ready { session, .. }
                            if session.editing_mode() == RealFileEditingMode::Editable
                                && !session.source_editor().read(cx).is_read_only()
                    )
                }));
                root.file_watch_active_targets.clear();
                root.refresh_file_watch_editing_gate(cx);
                assert!(root.sessions.values().all(|session| {
                    matches!(
                        &session.load_state,
                        DocumentLoadState::Ready { session, .. }
                            if session.editing_mode()
                                == RealFileEditingMode::ReadOnlyFileWatchingUnavailable
                                && session.source_editor().read(cx).is_read_only()
                    )
                }));
                root.begin_native_termination_review(cx)
                    .unwrap_or_else(|error| panic!("second termination review failed: {error}"));
                root.cancel_native_termination_review(window, cx);
                assert!(root.sessions.values().all(|session| {
                    matches!(
                        &session.load_state,
                        DocumentLoadState::Ready { session, .. }
                            if session.editing_mode()
                                == RealFileEditingMode::ReadOnlyFileWatchingUnavailable
                                && session.source_editor().read(cx).is_read_only()
                    )
                }));
                assert!(matches!(
                    root.enable_safe_termination_editing(cx),
                    Err(TerminationControlError::SafeTerminationAlreadyAvailable)
                ));
                root.disable_safe_termination_editing(
                    String::from("termination coordinator detached"),
                    cx,
                );
                assert!(matches!(
                    root.enable_safe_termination_editing(cx),
                    Err(TerminationControlError::SafeTerminationPermanentlyUnavailable)
                ));
            });
        });
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn termination_snapshot_uses_authoritative_dirty_state_and_never_skips_missing_sessions(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("termination-snapshot");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("dirty.md");
        std::fs::write(&file, b"# dirty\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let missing_path = root_path.join("missing-session.md");
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let dirty_id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable test gate: {error}"));
            let snapshot = root
                .termination_snapshot(cx)
                .unwrap_or_else(|error| panic!("dirty termination snapshot failed: {error}"));
            assert_eq!(snapshot.documents.len(), 1);
            assert_eq!(snapshot.documents[0].id, dirty_id);
            assert_eq!(snapshot.documents[0].state, TerminationDocumentState::Dirty);
            let missing = root
                .tabs
                .open_or_focus(missing_path.clone(), missing_path)
                .unwrap_or_else(|error| panic!("failed to create missing-session tab: {error}"));
            assert!(matches!(
                root.termination_snapshot(cx),
                Err(TerminationControlError::MissingSession { session_id })
                    if session_id == missing.id
            ));
            root
        });
        assert_eq!(
            root.read_with(cx, |root, _| root.safe_termination_availability()),
            SafeTerminationAvailability::Available
        );
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn termination_snapshot_rejects_orphan_ready_dirty_session(cx: &mut TestAppContext) {
        let root_path = scratch_directory("termination-orphan-ready");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("orphan.md");
        std::fs::write(&file, b"# orphan\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let orphan_id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            root.tabs
                .close(orphan_id)
                .unwrap_or_else(|error| panic!("failed to orphan test session: {error}"));
            assert!(matches!(
                root.termination_snapshot(cx),
                Err(TerminationControlError::OrphanSession {
                    session_id,
                    load_state: TerminationSessionLoadState::Ready,
                }) if session_id == orphan_id
            ));
            root
        });
        assert_eq!(
            root.read_with(cx, |root, _| root.sessions.len()),
            1,
            "the regression fixture must retain the orphan Ready session"
        );
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn unavailable_recovery_keeps_real_files_ready_read_only_and_cleanly_closable(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("recovery-unavailable-read-only");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("read-only.md");
        std::fs::write(&file, b"# still visible\n")
            .unwrap_or_else(|error| panic!("failed to write test file: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test file: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test file: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            assert!(!root.durability.is_configured());
            let outcome = root
                .tabs
                .open_or_focus(file, canonical.clone())
                .unwrap_or_else(|error| panic!("failed to create test tab: {error}"));
            let ticket = match root
                .load_coordinator
                .as_mut()
                .unwrap_or_else(|| panic!("test shell has no load coordinator"))
                .prepare(outcome.id, canonical)
                .unwrap_or_else(|error| panic!("failed to prepare test load: {error}"))
            {
                DocumentLoadPreparation::Spawn(ticket) => ticket,
                DocumentLoadPreparation::Coalesced(_) => {
                    panic!("test load unexpectedly coalesced")
                }
            };
            let descriptor = root
                .tabs
                .descriptor(outcome.id)
                .cloned()
                .unwrap_or_else(|| panic!("test tab descriptor missing"));
            root.sessions.insert(
                outcome.id,
                UiDocumentSession::loading(descriptor, ticket.clone())
                    .unwrap_or_else(|error| panic!("failed to create test UI session: {error}")),
            );
            root.accept_document_load(ticket, Ok(loaded), window, cx);
            let ready = root
                .sessions
                .get(&outcome.id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("file did not become Ready without Recovery"));
            assert!(ready.source_editor().read(cx).is_read_only());
            assert!(!ready.is_dirty(cx));
            assert!(!root.durability.has_session(outcome.id));
            assert!(!root.start_document_save(
                outcome.id,
                None,
                DocumentSaveOrigin::User,
                window,
                cx,
            ));
            root.begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("clean termination review failed: {error}"));
            let recovery = root.prepare_recovery_for_native_termination(
                NativeTerminationRecoveryIntent::EnsureDurable,
                window,
                cx,
            );
            assert!(recovery.is_ok());
            root.cancel_native_termination_review(window, cx);

            let document = root
                .sessions
                .get(&outcome.id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("read-only test document disappeared"));
            document.update(cx, |document, _| {
                let at = Utf8Offset::new(document.len_bytes());
                let selection = Selection::collapsed_at(at, AnchorBias::After);
                let transaction = EditTransaction::try_new(
                    [TextEdit::new(SourceSpan::empty_at(at), " synthetic-dirty")],
                    selection,
                    selection,
                    EditKind::Insert,
                    document.revision(),
                )
                .unwrap_or_else(|error| panic!("failed to build synthetic dirty edit: {error}"));
                document
                    .apply_transaction(transaction)
                    .unwrap_or_else(|error| {
                        panic!("failed to apply synthetic dirty edit: {error}")
                    });
            });
            root.begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("dirty termination review failed: {error}"));
            assert!(matches!(
                root.prepare_recovery_for_native_termination(
                    NativeTerminationRecoveryIntent::EnsureDurable,
                    window,
                    cx,
                ),
                Err(TerminationRecoveryError::RuntimeNotConfigured)
            ));
            root.cancel_native_termination_review(window, cx);
            root.force_close_tab(outcome.id, window, cx);
            assert!(root.tabs.descriptor(outcome.id).is_some());

            let (_, save_point) = document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to snapshot synthetic dirty edit: {error}"));
            document
                .update(cx, |document, _| document.acknowledge_saved(&save_point))
                .unwrap_or_else(|error| panic!("failed to acknowledge synthetic save: {error}"));
            root.force_close_tab(outcome.id, window, cx);
            assert!(root.tabs.is_empty());
            assert!(root.sessions.is_empty());
            assert!(root.closing_recovery_sessions.is_empty());
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.tabs.len()), 0);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn recovery_storage_must_pass_background_probe_before_editing_unlocks(cx: &mut TestAppContext) {
        let root_path = scratch_directory("recovery-validation-gate");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let document_path = root_path.join("visible.md");
        std::fs::write(&document_path, b"# visible read-only\n")
            .unwrap_or_else(|error| panic!("failed to write test document: {error}"));
        let canonical = std::fs::canonicalize(&document_path)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let invalid_recovery_root = root_path.join("recovery-is-a-file");
        std::fs::write(&invalid_recovery_root, b"not a directory")
            .unwrap_or_else(|error| panic!("failed to create invalid Recovery root: {error}"));
        let recovery_root_for_repair = invalid_recovery_root.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(invalid_recovery_root, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery path: {error}"));
            let id = accept_loaded_test_document(
                &mut root,
                document_path,
                canonical,
                loaded,
                window,
                cx,
            );
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to request safe editing: {error}"));
            assert_eq!(
                root.safe_termination_gate_state,
                SafeTerminationGateState::RecoveryValidationPending
            );
            assert_eq!(
                root.safe_termination_availability(),
                SafeTerminationAvailability::Unavailable
            );
            assert!(matches!(
                root.sessions.get(&id).map(|session| &session.load_state),
                Some(DocumentLoadState::Ready { session, .. })
                    if session.source_editor().read(cx).is_read_only()
            ));
            root.start_recovery_scan(window, cx)
                .unwrap_or_else(|error| panic!("failed to start Recovery probe: {error}"));
            root
        });
        cx.run_until_parked();
        assert!(root.read_with(cx, |root, cx| {
            root.safe_termination_gate_state == SafeTerminationGateState::RecoveryValidationFailed
                && root.safe_termination_availability() == SafeTerminationAvailability::Unavailable
                && root
                    .sessions
                    .values()
                    .all(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            session.source_editor().read(cx).is_read_only()
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => true,
                    })
                && root
                    .last_shell_error
                    .as_deref()
                    .is_some_and(|message| message.contains("storage validation failed"))
        }));
        std::fs::remove_file(&recovery_root_for_repair)
            .unwrap_or_else(|error| panic!("failed to repair Recovery root: {error}"));
        cx.update(|window, app| {
            root.update(app, |root, cx| {
                root.start_recovery_scan(window, cx)
                    .unwrap_or_else(|error| panic!("failed to retry Recovery probe: {error}"));
            });
        });
        cx.run_until_parked();
        assert!(root.read_with(cx, |root, cx| {
            root.safe_termination_gate_state == SafeTerminationGateState::Enabled
                && root.safe_termination_availability() == SafeTerminationAvailability::Available
                && root
                    .sessions
                    .values()
                    .all(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            !session.source_editor().read(cx).is_read_only()
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => true,
                    })
        }));
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn successful_background_recovery_probe_opens_a_pending_editing_gate(cx: &mut TestAppContext) {
        let root_path = scratch_directory("recovery-validation-success");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let document_path = root_path.join("editable-after-probe.md");
        std::fs::write(&document_path, b"# probe first\n")
            .unwrap_or_else(|error| panic!("failed to write test document: {error}"));
        let canonical = std::fs::canonicalize(&document_path)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let recovery_root = root_path.join("new-recovery-root");
        let recovery_root_for_assert = recovery_root.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_root, cx)
                .unwrap_or_else(|error| panic!("failed to configure Recovery path: {error}"));
            let id = accept_loaded_test_document(
                &mut root,
                document_path,
                canonical,
                loaded,
                window,
                cx,
            );
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to request safe editing: {error}"));
            assert!(matches!(
                root.sessions.get(&id).map(|session| &session.load_state),
                Some(DocumentLoadState::Ready { session, .. })
                    if session.source_editor().read(cx).is_read_only()
            ));
            root.start_recovery_scan(window, cx)
                .unwrap_or_else(|error| panic!("failed to start Recovery probe: {error}"));
            root
        });
        cx.run_until_parked();
        assert!(root.read_with(cx, |root, cx| {
            root.safe_termination_gate_state == SafeTerminationGateState::Enabled
                && root.safe_termination_availability() == SafeTerminationAvailability::Available
                && root
                    .sessions
                    .values()
                    .all(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            !session.source_editor().read(cx).is_read_only()
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => true,
                    })
        }));
        assert!(recovery_root_for_assert.is_dir());
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn native_termination_fails_closed_without_freezing_active_ime_composition(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("termination-active-composition");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("composition.md");
        std::fs::write(&file, b"# composition\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable editing gate: {error}"));
            let document = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready composition document missing"));
            document.update(cx, |document, _| {
                let start = Utf8Offset::new(document.len_bytes());
                let before = Selection::collapsed_at(start, AnchorBias::After);
                let after_offset = Utf8Offset::new(start.get() + "中".len());
                let after = Selection::collapsed_at(after_offset, AnchorBias::After);
                let transient = TransientEdit::new(
                    TextEdit::new(SourceSpan::empty_at(start), "中"),
                    after,
                    document.revision(),
                );
                document
                    .begin_composition(transient, before)
                    .unwrap_or_else(|error| panic!("failed to begin composition: {error}"));
                assert!(!document.is_dirty());
                assert!(document.composition().is_some());
            });
            root
        });

        cx.update(|_window, app| {
            root.update(app, |root, cx| {
                let id = root
                    .tabs
                    .active()
                    .unwrap_or_else(|| panic!("composition document is not active"));
                assert!(matches!(
                    root.termination_snapshot(cx),
                    Err(TerminationControlError::CompositionInProgress { session_id })
                        if session_id == id
                ));
                assert!(matches!(
                    root.begin_native_termination_review(cx),
                    Err(TerminationControlError::CompositionInProgress { session_id })
                        if session_id == id
                ));
                assert!(!root.native_termination_review_active);
                let ready = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready composition session missing after denial"));
                assert_eq!(ready.editing_mode(), RealFileEditingMode::Editable);
                ready.document().read_with(cx, |document, _| {
                    assert!(document.composition().is_some());
                    assert!(document.materialize_text().ends_with('中'));
                });
            });
        });
        cx.update(|window, app| {
            root.update(app, |root, root_cx| {
                let id = root
                    .tabs
                    .active()
                    .unwrap_or_else(|| panic!("composition document is not active"));
                root.begin_close_batch(VecDeque::from([id]), window, root_cx);
                assert!(root.close_prompt_active);
                assert!(root.pending_close_batch.is_some());
                assert!(root.tabs.descriptor(id).is_some());
                let ready = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("composition session vanished before a choice"));
                ready.document().read_with(root_cx, |document, _| {
                    assert!(document.composition().is_some());
                    assert!(document.materialize_text().ends_with('中'));
                });
            });
        });
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn completed_save_waits_for_explicit_close_choice_when_ime_composition_is_active(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("close-save-active-composition");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("composition.md");
        std::fs::write(&file, b"# composition\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let save_job = Rc::new(RefCell::new(None));
        let save_job_for_window = Rc::clone(&save_job);
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable editing gate: {error}"));
            let document = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready composition document missing"));
            let (snapshot, save_point) = document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to capture active save: {error}"));
            let ready = root
                .sessions
                .get_mut(&id)
                .and_then(|session| match &mut session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready persistence missing"));
            let job = match ready
                .persistence_mut()
                .prepare_save(snapshot, save_point)
                .unwrap_or_else(|error| panic!("failed to prepare active save: {error}"))
            {
                SavePreparation::Spawn(job) => job,
                SavePreparation::PendingLatest { .. } => {
                    panic!("first save unexpectedly became pending")
                }
            };
            *save_job_for_window.borrow_mut() = Some(job);

            document.update(cx, |document, _| {
                let start = Utf8Offset::new(document.len_bytes());
                let before = Selection::collapsed_at(start, AnchorBias::After);
                let after = Selection::collapsed_at(
                    Utf8Offset::new(start.get() + "中".len()),
                    AnchorBias::After,
                );
                let transient = TransientEdit::new(
                    TextEdit::new(SourceSpan::empty_at(start), "中"),
                    after,
                    document.revision(),
                );
                document
                    .begin_composition(transient, before)
                    .unwrap_or_else(|error| panic!("failed to begin composition: {error}"));
            });
            root
        });
        let id = root
            .read_with(cx, |root, _| root.tabs.active())
            .unwrap_or_else(|| panic!("composition document is not active"));

        cx.update(|window, app| {
            root.update(app, |root, root_cx| {
                root.begin_close_batch(VecDeque::from([id]), window, root_cx);
                assert_eq!(root.close_save_waiting, Some(id));
                assert!(!root.close_prompt_active);
                assert!(root.tabs.descriptor(id).is_some());
            });
        });
        let completion = save_job
            .borrow_mut()
            .take()
            .unwrap_or_else(|| panic!("active save job missing"))
            .run();
        cx.update(|window, app| {
            root.update(app, |root, root_cx| {
                root.accept_save_completion(completion, window, root_cx);
                assert!(root.close_prompt_active);
                assert!(root.pending_close_batch.is_some());
                assert!(root.tabs.descriptor(id).is_some());
                let ready = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("composition session was closed without a choice"));
                ready.document().read_with(root_cx, |document, _| {
                    assert!(document.composition().is_some());
                    assert!(document.materialize_text().ends_with('中'));
                });
            });
        });
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn deferred_conflicts_wait_for_denial_and_present_one_in_tab_order(cx: &mut TestAppContext) {
        let root_path = scratch_directory("termination-deferred-conflicts");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let first_file = root_path.join("first.md");
        let second_file = root_path.join("second.md");
        std::fs::write(&first_file, b"# first\n")
            .unwrap_or_else(|error| panic!("failed to create first document: {error}"));
        std::fs::write(&second_file, b"# second\n")
            .unwrap_or_else(|error| panic!("failed to create second document: {error}"));
        let first_canonical = std::fs::canonicalize(&first_file)
            .unwrap_or_else(|error| panic!("failed to canonicalize first document: {error}"));
        let second_canonical = std::fs::canonicalize(&second_file)
            .unwrap_or_else(|error| panic!("failed to canonicalize second document: {error}"));
        let first_loaded = load_utf8_file_blocking(&first_canonical)
            .unwrap_or_else(|error| panic!("failed to load first document: {error}"));
        let second_loaded = load_utf8_file_blocking(&second_canonical)
            .unwrap_or_else(|error| panic!("failed to load second document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let first = install_ready_test_document(
                &mut root,
                first_file,
                first_canonical,
                first_loaded,
                true,
                window,
                cx,
            );
            let second = install_ready_test_document(
                &mut root,
                second_file,
                second_canonical,
                second_loaded,
                true,
                window,
                cx,
            );
            root.begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("termination review failed: {error}"));
            root.show_save_conflict_prompt(second, window, cx);
            root.show_save_conflict_prompt(first, window, cx);
            assert!(root.conflict_prompt_sessions.is_empty());
            assert_eq!(root.deferred_conflict_sessions.len(), 2);
            assert!(matches!(
                root.present_next_deferred_conflict(window, cx),
                Err(TerminationControlError::NativeTerminationReviewActive)
            ));
            root.cancel_native_termination_review(window, cx);
            assert_eq!(root.next_deferred_conflict_in_tab_order(), Some(first));
            assert_eq!(
                conflict_queue_continuation(&Ok::<usize, ()>(0)),
                ConflictQueueContinuation::Immediate
            );
            assert_eq!(
                conflict_queue_continuation(&Ok::<usize, ()>(2)),
                ConflictQueueContinuation::AfterSaveAsPanel
            );

            // Model the first prompt becoming visible without launching a
            // second real test prompt. While it is active the second conflict
            // must remain queued and cannot overlap.
            assert!(root.deferred_conflict_sessions.remove(&first));
            assert!(root.conflict_prompt_sessions.insert(first));
            root.show_save_conflict_prompt(second, window, cx);
            assert_eq!(root.conflict_prompt_sessions.len(), 1);
            assert!(root.conflict_prompt_sessions.contains(&first));
            assert!(root.deferred_conflict_sessions.contains(&second));
            assert_eq!(
                root.present_next_deferred_conflict(window, cx)
                    .unwrap_or_else(|error| panic!("overlap guard failed: {error}")),
                None
            );
            assert!(root.conflict_prompt_sessions.contains(&first));
            assert!(root.deferred_conflict_sessions.contains(&second));

            // Resolving the first prompt makes the second item presentable.
            assert!(root.conflict_prompt_sessions.remove(&first));
            assert_eq!(
                root.present_next_deferred_conflict(window, cx)
                    .unwrap_or_else(|error| panic!("failed to present second conflict: {error}")),
                Some(second)
            );
            assert!(root.conflict_prompt_sessions.contains(&second));
            assert!(root.deferred_conflict_sessions.is_empty());
            root
        });
        assert_eq!(
            root.read_with(cx, |root, _| root.deferred_conflict_sessions.len()),
            0
        );
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn ordinary_conflict_prompts_are_serialized_without_native_review(cx: &mut TestAppContext) {
        let root_path = scratch_directory("ordinary-serialized-conflicts");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let first_file = root_path.join("first.md");
        let second_file = root_path.join("second.md");
        std::fs::write(&first_file, b"# first\n")
            .unwrap_or_else(|error| panic!("failed to create first document: {error}"));
        std::fs::write(&second_file, b"# second\n")
            .unwrap_or_else(|error| panic!("failed to create second document: {error}"));
        let first_canonical = std::fs::canonicalize(&first_file)
            .unwrap_or_else(|error| panic!("failed to canonicalize first document: {error}"));
        let second_canonical = std::fs::canonicalize(&second_file)
            .unwrap_or_else(|error| panic!("failed to canonicalize second document: {error}"));
        let first_loaded = load_utf8_file_blocking(&first_canonical)
            .unwrap_or_else(|error| panic!("failed to load first document: {error}"));
        let second_loaded = load_utf8_file_blocking(&second_canonical)
            .unwrap_or_else(|error| panic!("failed to load second document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let first = install_ready_test_document(
                &mut root,
                first_file,
                first_canonical,
                first_loaded,
                true,
                window,
                cx,
            );
            let second = install_ready_test_document(
                &mut root,
                second_file,
                second_canonical,
                second_loaded,
                true,
                window,
                cx,
            );

            assert!(!root.native_termination_review_active);
            root.show_save_conflict_prompt(first, window, cx);
            assert_eq!(root.conflict_prompt_sessions.len(), 1);
            assert!(root.conflict_prompt_sessions.contains(&first));
            assert!(root.begin_file_operation(cx).is_none());
            assert!(!root.file_operation_active);

            root.show_save_conflict_prompt(second, window, cx);
            assert_eq!(root.conflict_prompt_sessions.len(), 1);
            assert!(root.conflict_prompt_sessions.contains(&first));
            assert!(!root.conflict_prompt_sessions.contains(&second));
            assert_eq!(root.deferred_conflict_sessions.len(), 1);
            assert!(root.deferred_conflict_sessions.contains(&second));
            root
        });
        root.read_with(cx, |root, _| {
            assert_eq!(root.conflict_prompt_sessions.len(), 1);
            assert_eq!(root.deferred_conflict_sessions.len(), 1);
        });
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn conflict_arriving_during_file_operation_is_deferred_until_completion(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("file-operation-defers-conflict");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("note.md");
        std::fs::write(&file, b"# note\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            let generation = root
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("file operation should start"));

            root.show_save_conflict_prompt(id, window, cx);
            assert!(root.conflict_prompt_sessions.is_empty());
            assert!(root.deferred_conflict_sessions.contains(&id));
            assert_eq!(
                root.present_next_deferred_conflict(window, cx)
                    .unwrap_or_else(|error| panic!("deferred conflict check failed: {error}")),
                None
            );

            root.finish_file_operation(generation, &[], window, cx);
            assert!(!root.file_operation_active);
            assert!(root.conflict_prompt_sessions.contains(&id));
            assert!(!root.deferred_conflict_sessions.contains(&id));
            root
        });
        assert_eq!(
            root.read_with(cx, |root, _| root.conflict_prompt_sessions.len()),
            1
        );
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn workspace_file_operation_waits_for_every_active_document_save(cx: &mut TestAppContext) {
        let root_path = scratch_directory("file-operation-active-save");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("saving.md");
        std::fs::write(&file, b"# saving\n")
            .unwrap_or_else(|error| panic!("failed to create saving fixture: {error}"));
        let workspace_root = WorkspaceRoot::from_path_blocking(&root_path)
            .unwrap_or_else(|error| panic!("failed to resolve Workspace: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize saving fixture: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load saving fixture: {error}"));

        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.workspace_ui.set_root(workspace_root);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            let document = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("saving document missing"));
            let (snapshot, save_point) = document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to capture save candidate: {error}"));
            let ready = root
                .sessions
                .get_mut(&id)
                .and_then(|session| match &mut session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("saving persistence missing"));
            let _save_job = match ready
                .persistence_mut()
                .prepare_save(snapshot, save_point)
                .unwrap_or_else(|error| panic!("failed to prepare active save: {error}"))
            {
                SavePreparation::Spawn(job) => job,
                SavePreparation::PendingLatest { .. } => {
                    panic!("first save unexpectedly became pending")
                }
            };
            assert!(ready.persistence().has_pending_save_work());
            assert!(root.begin_file_operation(cx).is_none());
            assert!(!root.file_operation_active);
            root
        });
        assert!(root.read_with(cx, |root, _| !root.file_operation_active));
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn termination_snapshot_accounts_for_loading_and_failed_sessions(cx: &mut TestAppContext) {
        let (root, cx) = cx.add_window_view(|window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let loading_path = PathBuf::from("/tmp/umark-loading-session.md");
            let loading = root
                .tabs
                .open_or_focus(loading_path.clone(), loading_path.clone())
                .unwrap_or_else(|error| panic!("failed to create loading tab: {error}"));
            let loading_ticket = match root
                .load_coordinator
                .as_mut()
                .unwrap_or_else(|| panic!("test shell has no load coordinator"))
                .prepare(loading.id, loading_path)
                .unwrap_or_else(|error| panic!("failed to prepare loading session: {error}"))
            {
                DocumentLoadPreparation::Spawn(ticket) => ticket,
                DocumentLoadPreparation::Coalesced(_) => {
                    panic!("loading session unexpectedly coalesced")
                }
            };
            let loading_descriptor = root
                .tabs
                .descriptor(loading.id)
                .cloned()
                .unwrap_or_else(|| panic!("loading descriptor missing"));
            root.sessions.insert(
                loading.id,
                UiDocumentSession::loading(loading_descriptor, loading_ticket)
                    .unwrap_or_else(|error| panic!("failed to create loading session: {error}")),
            );

            let failed_path = PathBuf::from("/tmp/umark-failed-session.md");
            let failed = root
                .tabs
                .open_or_focus(failed_path.clone(), failed_path.clone())
                .unwrap_or_else(|error| panic!("failed to create failed tab: {error}"));
            let failed_ticket = match root
                .load_coordinator
                .as_mut()
                .unwrap_or_else(|| panic!("test shell has no load coordinator"))
                .prepare(failed.id, failed_path.clone())
                .unwrap_or_else(|error| panic!("failed to prepare failed session: {error}"))
            {
                DocumentLoadPreparation::Spawn(ticket) => ticket,
                DocumentLoadPreparation::Coalesced(_) => {
                    panic!("failed session unexpectedly coalesced")
                }
            };
            let failed_generation = failed_ticket.generation();
            let failed_descriptor = root
                .tabs
                .descriptor(failed.id)
                .cloned()
                .unwrap_or_else(|| panic!("failed descriptor missing"));
            let mut failed_session = UiDocumentSession::loading(failed_descriptor, failed_ticket)
                .unwrap_or_else(|error| panic!("failed to create failed session: {error}"));
            assert_eq!(
                failed_session.apply_failed(
                    failed_generation,
                    DocumentOpenErrorView::new(
                        DocumentOpenErrorKind::Unexpected,
                        Some(failed_path)
                    ),
                ),
                SessionTransition::Applied
            );
            root.sessions.insert(failed.id, failed_session);

            let snapshot = root
                .termination_snapshot(cx)
                .unwrap_or_else(|error| panic!("non-Ready snapshot failed: {error}"));
            assert!(snapshot.documents.is_empty());
            assert_eq!(snapshot.loading_session_count, 1);
            assert_eq!(snapshot.failed_session_count, 1);
            root
        });
        assert_eq!(root.read_with(cx, |root, _| root.tabs.len()), 2);
    }

    #[gpui::test]
    fn save_as_lifecycle_blocks_quit_and_delayed_write_during_native_review(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("termination-save-as-lifecycle");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("source.md");
        let target = root_path.join("selected-target.md");
        std::fs::write(&file, b"# source\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let target_for_window = target.clone();
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            let ticket = root
                .begin_save_as_interaction(id, SaveAsConflictQueuePolicy::Independent, cx)
                .unwrap_or_else(|| panic!("failed to begin Save As interaction"));
            let panel_snapshot = root
                .termination_snapshot(cx)
                .unwrap_or_else(|error| panic!("panel snapshot failed: {error}"));
            assert!(panel_snapshot.local_close_interaction_active);
            assert!(root.transition_save_as_to_inspection(ticket));
            let inspection_snapshot = root
                .begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("inspection review failed: {error}"));
            assert!(inspection_snapshot.local_close_interaction_active);
            assert_eq!(
                root.prepare_native_termination_dont_save(cx)
                    .unwrap_or_else(|error| panic!("Don't Save preparation failed: {error}")),
                0
            );
            assert!(root.save_as_interaction.is_none());
            root.cancel_native_termination_review(window, cx);
            root.accept_save_as_target_inspection(
                ticket,
                Ok(PreparedSaveAsTarget {
                    display_path: target_for_window.clone(),
                    canonical_path: target_for_window,
                    precondition: SavePrecondition::Missing,
                }),
                window,
                cx,
            );
            assert!(root.save_targets.staged(id).is_none());
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready session missing after delayed inspection"));
            assert!(!matches!(
                ready.persistence().state(),
                DocumentPersistenceState::Saving { .. }
            ));
            assert!(
                ready
                    .document()
                    .read_with(cx, |document, _| document.is_dirty())
            );
            root
        });
        assert!(!root.read_with(cx, |root, _| root.native_termination_review_active));
        assert!(
            !target.exists(),
            "delayed Save As must not create the target"
        );
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn termination_save_emits_document_persistence_change(cx: &mut TestAppContext) {
        let root_path = scratch_directory("termination-save-event");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("save-event.md");
        std::fs::write(&file, b"# save event\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable test gate: {error}"));
            root
        });
        let id = root
            .read_with(cx, |root, _| root.tabs.active())
            .unwrap_or_else(|| panic!("test document is not active"));
        let events = Rc::new(RefCell::new(Vec::new()));
        let observed = Rc::clone(&events);
        let _subscription = cx.update(|_, app| {
            app.subscribe(&root, move |_, event: &UmarkShellEvent, _| {
                if let UmarkShellEvent::DocumentPersistenceChanged { session_id } = event {
                    observed.borrow_mut().push(*session_id);
                }
            })
        });
        cx.update(|window, app| {
            root.update(app, |root, root_cx| {
                assert!(matches!(
                    root.start_native_termination_save(id, window, root_cx),
                    Err(TerminationControlError::NativeTerminationReviewNotActive)
                ));
                root.begin_native_termination_review(root_cx)
                    .unwrap_or_else(|error| panic!("termination review failed: {error}"));
                assert!(!root.start_document_save(
                    id,
                    None,
                    DocumentSaveOrigin::User,
                    window,
                    root_cx,
                ));
                let ready = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready session missing after blocked manual save"));
                assert!(!matches!(
                    ready.persistence().state(),
                    DocumentPersistenceState::Saving { .. }
                ));
                assert!(
                    ready
                        .document()
                        .read_with(root_cx, |document, _| document.is_dirty())
                );
                root.start_native_termination_save(id, window, root_cx)
                    .unwrap_or_else(|error| panic!("termination save failed to start: {error}"));
                let ready = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready session missing after coordinator save"));
                assert!(matches!(
                    ready.persistence().state(),
                    DocumentPersistenceState::Saving { .. }
                ));
            });
        });
        cx.run_until_parked();
        assert!(events.borrow().contains(&id));
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn native_dont_save_discards_unstarted_pending_candidate_and_keeps_active_save(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("termination-dont-save");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("pending.md");
        std::fs::write(&file, b"# pending\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            let document = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.document().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready test document missing"));
            let (active_snapshot, active_point) = document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to capture active save: {error}"));
            let (pending_snapshot, pending_point) = document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to capture pending save: {error}"));
            let ready = root
                .sessions
                .get_mut(&id)
                .and_then(|session| match &mut session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready test persistence missing"));
            assert!(matches!(
                ready
                    .persistence_mut()
                    .prepare_save(active_snapshot, active_point),
                Ok(SavePreparation::Spawn(_))
            ));
            assert!(matches!(
                ready
                    .persistence_mut()
                    .prepare_save(pending_snapshot, pending_point),
                Ok(SavePreparation::PendingLatest { .. })
            ));
            assert!(ready.persistence().has_pending_latest());
            root
        });
        let id = root
            .read_with(cx, |root, _| root.tabs.active())
            .unwrap_or_else(|| panic!("test document is not active"));
        let events = Rc::new(RefCell::new(Vec::new()));
        let observed = Rc::clone(&events);
        let _subscription = cx.update(|_, app| {
            app.subscribe(&root, move |_, event: &UmarkShellEvent, _| {
                if let UmarkShellEvent::DocumentPersistenceChanged { session_id } = event {
                    observed.borrow_mut().push(*session_id);
                }
            })
        });

        root.update(cx, |root, cx| {
            assert!(matches!(
                root.prepare_native_termination_dont_save(cx),
                Err(TerminationControlError::NativeTerminationReviewNotActive)
            ));
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready test persistence missing before review"));
            assert!(ready.persistence().has_pending_latest());
            root.begin_native_termination_review(cx)
                .unwrap_or_else(|error| panic!("termination review failed: {error}"));
            assert_eq!(
                root.prepare_native_termination_dont_save(cx)
                    .unwrap_or_else(|error| panic!("Don't Save preparation failed: {error}")),
                1
            );
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Ready test persistence missing after discard"));
            assert!(!ready.persistence().has_pending_latest());
            assert!(matches!(
                ready.persistence().state(),
                DocumentPersistenceState::Saving { .. }
            ));
        });
        assert_eq!(events.borrow().as_slice(), &[id]);
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[gpui::test]
    fn native_review_and_cancel_preserve_pending_save_for_normal_promotion(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("termination-review-pending-race");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create test directory: {error}"));
        let file = root_path.join("race.md");
        std::fs::write(&file, b"# race\n")
            .unwrap_or_else(|error| panic!("failed to create test document: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize test document: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load test document: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            install_ready_test_document(&mut root, file, canonical, loaded, true, window, cx);
            root
        });

        cx.update(|window, app| {
            root.update(app, |root, cx| {
                let id = root
                    .tabs
                    .active()
                    .unwrap_or_else(|| panic!("test document is not active"));
                let document = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            Some(session.document().clone())
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready test document missing"));
                let (active_snapshot, active_point) = document
                    .update(cx, |document, _| document.snapshot_for_save())
                    .unwrap_or_else(|error| panic!("failed to capture active save: {error}"));
                let active_job = {
                    let ready =
                        root.sessions
                            .get_mut(&id)
                            .and_then(|session| match &mut session.load_state {
                                DocumentLoadState::Ready { session, .. } => Some(session),
                                DocumentLoadState::Loading(_)
                                | DocumentLoadState::Failed { .. } => None,
                            })
                            .unwrap_or_else(|| panic!("Ready test persistence missing"));
                    match ready
                        .persistence_mut()
                        .prepare_save(active_snapshot, active_point)
                        .unwrap_or_else(|error| panic!("failed to prepare active save: {error}"))
                    {
                        SavePreparation::Spawn(job) => job,
                        SavePreparation::PendingLatest { .. } => {
                            panic!("first save unexpectedly became pending")
                        }
                    }
                };

                document.update(cx, |document, _| {
                    let at = Utf8Offset::new(document.len_bytes());
                    let selection = Selection::collapsed_at(at, AnchorBias::After);
                    let transaction = EditTransaction::try_new(
                        [TextEdit::new(SourceSpan::empty_at(at), " latest")],
                        selection,
                        selection,
                        EditKind::Insert,
                        document.revision(),
                    )
                    .unwrap_or_else(|error| panic!("failed to build latest edit: {error}"));
                    document
                        .apply_transaction(transaction)
                        .unwrap_or_else(|error| panic!("failed to apply latest edit: {error}"));
                });
                let (pending_snapshot, pending_point) = document
                    .update(cx, |document, _| document.snapshot_for_save())
                    .unwrap_or_else(|error| panic!("failed to capture pending save: {error}"));
                let ready = root
                    .sessions
                    .get_mut(&id)
                    .and_then(|session| match &mut session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready test persistence missing"));
                assert!(matches!(
                    ready
                        .persistence_mut()
                        .prepare_save(pending_snapshot, pending_point),
                    Ok(SavePreparation::PendingLatest { .. })
                ));
                assert!(ready.persistence().has_pending_latest());

                root.begin_native_termination_review(cx)
                    .unwrap_or_else(|error| panic!("termination review failed: {error}"));
                let ready = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready test persistence missing after review"));
                assert!(ready.persistence().has_pending_latest());
                root.cancel_native_termination_review(window, cx);
                let ready = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready test persistence missing after cancel"));
                assert!(ready.persistence().has_pending_latest());

                let acceptance = root
                    .sessions
                    .get_mut(&id)
                    .and_then(|session| match &mut session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready test persistence missing for completion"))
                    .persistence_mut()
                    .accept(active_job.run());
                let (completion, follow_up) = match acceptance {
                    SaveAcceptance::Accepted {
                        completion,
                        follow_up,
                    } => (completion, follow_up),
                    other => panic!("active completion was not accepted: {other:?}"),
                };
                let follow_up = follow_up.unwrap_or_else(|| {
                    panic!("pending latest save was not promoted after active save")
                });
                assert_eq!(follow_up.ticket().session_id(), id);
                document
                    .update(cx, |document, _| {
                        document.acknowledge_saved(completion.save_point())
                    })
                    .unwrap_or_else(|error| panic!("failed to acknowledge active save: {error}"));
                let ready = root
                    .sessions
                    .get_mut(&id)
                    .and_then(|session| match &mut session.load_state {
                        DocumentLoadState::Ready { session, .. } => Some(session),
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("Ready test persistence missing after completion"));
                assert!(ready.synchronize_document_dirty(cx));
                assert!(matches!(
                    ready.persistence().state(),
                    DocumentPersistenceState::Saving { .. }
                ));
            });
        });
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to remove test directory: {error}"));
    }

    #[test]
    fn application_exit_paths_do_not_call_gpui_quit_or_remove_the_window() {
        let source = include_str!("shell.rs");
        assert!(!source.contains(concat!("cx", ".quit()")));
        assert!(!source.contains(concat!("window", ".remove_window()")));
        assert!(source.contains(concat!("request_native_application_", "termination()")));
    }

    #[test]
    fn labels_describe_real_shell_surfaces_only() {
        assert_eq!(surface_label(ShellSurface::Welcome), "Welcome");
        assert_eq!(
            surface_label(ShellSurface::SourceEditorDevelopment),
            "Source Editor"
        );
    }

    #[test]
    fn visible_outline_owner_rejects_stale_surface_tab_and_generation()
    -> Result<(), Box<dyn std::error::Error>> {
        let generation_one = PreviewDocumentGeneration::INITIAL.checked_next()?;
        let generation_two = generation_one.checked_next()?;
        let session_one = DocumentSessionId::try_new(1)?;
        let session_two = DocumentSessionId::try_new(2)?;

        assert_eq!(
            visible_outline_owner(
                false,
                ShellSurface::SourceEditorDevelopment,
                false,
                generation_one,
                Some((session_one, generation_two)),
            ),
            Some(OutlineOwner::Development(generation_one))
        );
        assert_eq!(
            visible_outline_owner(
                true,
                ShellSurface::SourceEditorDevelopment,
                false,
                generation_one,
                Some((session_one, generation_one)),
            ),
            None
        );
        assert_eq!(
            visible_outline_owner(
                false,
                ShellSurface::Welcome,
                true,
                generation_one,
                Some((session_one, generation_one)),
            ),
            None
        );

        let owner = visible_outline_owner(
            false,
            ShellSurface::Welcome,
            false,
            generation_one,
            Some((session_one, generation_one)),
        );
        assert_eq!(
            owner,
            Some(OutlineOwner::Document {
                session_id: session_one,
                generation: generation_one,
            })
        );
        assert_ne!(
            owner,
            Some(OutlineOwner::Document {
                session_id: session_two,
                generation: generation_one,
            })
        );
        assert_ne!(
            owner,
            Some(OutlineOwner::Document {
                session_id: session_one,
                generation: generation_two,
            })
        );
        Ok(())
    }

    #[test]
    fn accepted_projection_invariant_is_observable_with_full_identity()
    -> Result<(), Box<dyn std::error::Error>> {
        let session_id = DocumentSessionId::try_new(17)?;
        let generation = PreviewDocumentGeneration::INITIAL.checked_next()?;
        let revision = umark_document::DocumentRevision::INITIAL;

        assert_eq!(
            preview_projection_invariant_error(session_id, generation, revision, true),
            None
        );
        assert_eq!(
            preview_projection_invariant_error(session_id, generation, revision, false),
            Some(String::from(
                "Accepted Preview projection did not replace the render document: session=17 generation=1 revision=0"
            ))
        );
        Ok(())
    }

    #[gpui::test]
    fn rich_origin_edit_drives_persistence_durability_analysis_and_termination(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("rich-origin-lifecycle");
        std::fs::create_dir_all(&scratch)
            .unwrap_or_else(|error| panic!("failed to create Rich lifecycle fixture: {error}"));
        let file = scratch.join("rich-lifecycle.md");
        let baseline = "# Rich lifecycle\n\nBody\n";
        std::fs::write(&file, baseline.as_bytes())
            .unwrap_or_else(|error| panic!("failed to write Rich lifecycle fixture: {error}"));
        let canonical = std::fs::canonicalize(&file).unwrap_or_else(|error| {
            panic!("failed to canonicalize Rich lifecycle fixture: {error}")
        });
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load Rich lifecycle fixture: {error}"));
        let recovery_directory = scratch.join("recovery");

        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            root.configure_recovery_directory(recovery_directory, cx)
                .unwrap_or_else(|error| {
                    panic!("failed to configure Rich lifecycle Recovery: {error}")
                });
            root.durability.mark_scan_validated_for_test();
            let id = accept_loaded_test_document(&mut root, file, canonical, loaded, window, cx);
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable Rich lifecycle editing: {error}"));
            assert_eq!(root.tabs.active(), Some(id));
            root
        });
        cx.run_until_parked();

        let (id, document, rich) = root.read_with(cx, |root, cx| {
            let id = root
                .tabs
                .active()
                .unwrap_or_else(|| panic!("Rich lifecycle tab missing"));
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Rich lifecycle Ready session missing"));
            assert!(ready.rich_editor().read(cx).parsed_document().is_some());
            assert!(!ready.rich_editor().read(cx).is_read_only());
            (id, ready.document().clone(), ready.rich_editor().clone())
        });
        let insertion = Utf8Offset::new(
            baseline
                .len()
                .checked_sub(1)
                .unwrap_or_else(|| panic!("Rich lifecycle baseline unexpectedly empty")),
        );
        rich.update(cx, |editor, cx| {
            editor
                .set_selection(Selection::collapsed_at(insertion, AnchorBias::After), cx)
                .unwrap_or_else(|error| panic!("failed to set Rich lifecycle caret: {error}"));
            editor.replace_committed(None, " updated", cx);
        });

        root.read_with(cx, |root, cx| {
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Rich lifecycle session disappeared after edit"));
            assert!(ready.is_dirty(cx));
            assert!(matches!(
                ready.persistence().state(),
                DocumentPersistenceState::Dirty
            ));
            assert!(root.autosave_tasks.contains_key(&id));
            assert!(root.recovery_debounce_tasks.contains_key(&id));
            assert!(matches!(
                root.sessions
                    .get(&id)
                    .unwrap_or_else(|| panic!("Rich lifecycle analysis session missing"))
                    .analysis()
                    .state(),
                DocumentAnalysisState::Pending { .. }
            ));
            let termination = root.termination_snapshot(cx).unwrap_or_else(|error| {
                panic!("Rich lifecycle termination snapshot failed: {error}")
            });
            assert_eq!(termination.documents.len(), 1);
            assert_eq!(termination.documents[0].id, id);
            assert_eq!(
                termination.documents[0].state,
                TerminationDocumentState::Dirty
            );
        });
        assert_eq!(
            std::fs::read_to_string(scratch.join("rich-lifecycle.md"))
                .unwrap_or_else(|error| panic!("failed to read Rich lifecycle disk file: {error}")),
            baseline,
            "a Rich edit must not bypass debounce and synchronously write the file",
        );
        assert!(
            document
                .read_with(cx, |document, _| document.materialize_text())
                .contains("Body updated")
        );

        rich.update(cx, |editor, cx| editor.undo(cx));

        root.read_with(cx, |root, cx| {
            let ready = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Rich lifecycle session disappeared after undo"));
            assert!(!ready.is_dirty(cx));
            assert!(matches!(
                ready.persistence().state(),
                DocumentPersistenceState::Clean
            ));
            assert!(ready.document().read(cx).can_redo());
            assert!(matches!(
                root.sessions
                    .get(&id)
                    .unwrap_or_else(|| panic!("Rich lifecycle analysis missing after undo"))
                    .analysis()
                    .state(),
                DocumentAnalysisState::Pending { .. }
            ));
            let termination = root
                .termination_snapshot(cx)
                .unwrap_or_else(|error| panic!("Rich lifecycle clean snapshot failed: {error}"));
            assert_eq!(termination.documents.len(), 1);
            assert_eq!(
                termination.documents[0].state,
                TerminationDocumentState::Clean
            );
        });
        assert_eq!(
            document.read_with(cx, |document, _| document.materialize_text()),
            baseline
        );
        assert_eq!(
            std::fs::read_to_string(scratch.join("rich-lifecycle.md"))
                .unwrap_or_else(|error| panic!("failed to re-read Rich lifecycle file: {error}")),
            baseline,
            "undo to the save point must leave disk bytes unchanged",
        );

        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean Rich lifecycle fixture: {error}"));
    }

    #[gpui::test]
    fn foreign_document_projection_failure_preserves_rich_preview_outline_and_generation(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("foreign-projection");
        std::fs::create_dir_all(&scratch)
            .unwrap_or_else(|error| panic!("failed to create projection fixture: {error}"));
        let file = scratch.join("projection.md");
        std::fs::write(&file, b"# Last Good\n")
            .unwrap_or_else(|error| panic!("failed to write projection fixture: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize projection fixture: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load projection fixture: {error}"));

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            let (document, source, rich, preview) = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        session.document().clone(),
                        session.source_editor().clone(),
                        session.rich_editor().clone(),
                        session.preview().clone(),
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("projection Ready entities missing"));
            root.session_subscriptions.insert(
                id,
                DocumentSessionSubscriptions {
                    _source: cx.subscribe(&source, |_, _, _, _| {}),
                    _source_surface: cx.subscribe(&source, |_, _, _, _| {}),
                    _rich: cx.subscribe(&rich, |_, _, _, _| {}),
                    preview: None,
                },
            );

            let actual_snapshot = document
                .read(cx)
                .committed_snapshot()
                .unwrap_or_else(|error| panic!("actual projection snapshot failed: {error}"));
            let mut baseline_analysis = umark_workspace::DocumentAnalysisSession::new(
                DocumentSessionId::try_new(999_991)
                    .unwrap_or_else(|error| panic!("baseline session id failed: {error}")),
            );
            let baseline_completion = baseline_analysis
                .prepare_default(actual_snapshot)
                .unwrap_or_else(|error| panic!("baseline parse preparation failed: {error}"))
                .into_job()
                .unwrap_or_else(|| panic!("baseline parse unexpectedly coalesced"))
                .run();
            assert_eq!(
                baseline_analysis.accept_classified(baseline_completion),
                AnalysisCompletionAcceptance::Accepted
            );
            let baseline_parsed = baseline_analysis
                .current_parsed()
                .unwrap_or_else(|| panic!("baseline ParsedDocument missing"));
            assert!(matches!(
                rich.update(cx, |editor, cx| {
                    editor.set_parsed_document(baseline_parsed.clone(), cx)
                }),
                Ok(true)
            ));
            assert!(preview.update(cx, |preview, cx| {
                preview.set_document(Arc::clone(&baseline_parsed.render_document), cx)
            }));

            let generation_before = root
                .sessions
                .get(&id)
                .map(UiDocumentSession::preview_generation)
                .unwrap_or_else(|| panic!("projection generation missing"));
            let outline_before = root
                .sessions
                .get(&id)
                .map(|session| session.outline_rows().to_vec())
                .unwrap_or_else(|| panic!("projection outline missing"));
            let rich_before = rich
                .read(cx)
                .parsed_document()
                .cloned()
                .unwrap_or_else(|| panic!("baseline Rich parse missing"));
            let preview_before = Arc::clone(preview.read(cx).document());

            let foreign = DocumentBuffer::from_text(
                "# Foreign document identity\n\nThis source span is intentionally longer than the Ready document.\n",
            );
            assert_eq!(foreign.revision(), document.read(cx).revision());
            let foreign_completion = root
                .sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("foreign analysis session missing"))
                .analysis_mut()
                .prepare_default(foreign.snapshot())
                .unwrap_or_else(|error| panic!("foreign parse preparation failed: {error}"))
                .into_job()
                .unwrap_or_else(|| panic!("foreign parse unexpectedly coalesced"))
                .run();
            assert_eq!(
                root.sessions
                    .get_mut(&id)
                    .unwrap_or_else(|| panic!("foreign analysis session disappeared"))
                    .analysis_mut()
                    .accept_classified(foreign_completion),
                AnalysisCompletionAcceptance::Accepted
            );
            let foreign_parsed = root
                .sessions
                .get(&id)
                .and_then(|session| session.analysis().current_parsed())
                .unwrap_or_else(|| panic!("foreign accepted parse missing"));
            assert!(!Arc::ptr_eq(&baseline_parsed, &foreign_parsed));

            root.project_accepted_document_analysis(id, cx);

            let session = root
                .sessions
                .get(&id)
                .unwrap_or_else(|| panic!("projection session disappeared"));
            assert_eq!(session.preview_generation(), generation_before);
            assert_eq!(session.outline_rows(), outline_before);
            let rich_after = rich
                .read(cx)
                .parsed_document()
                .cloned()
                .unwrap_or_else(|| panic!("Rich last-good parse disappeared"));
            assert!(Arc::ptr_eq(&rich_before, &rich_after));
            assert!(Arc::ptr_eq(&preview_before, preview.read(cx).document()));
            assert!(
                root.last_shell_error
                    .as_deref()
                    .is_some_and(|error| { error.contains("Accepted Rich projection failed") })
            );
            root
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean projection fixture: {error}"));
    }

    #[gpui::test]
    fn accepted_analysis_fans_out_one_arc_and_split_outline_reveals_both_panes(
        cx: &mut TestAppContext,
    ) {
        let scratch = scratch_directory("accepted-fanout");
        std::fs::create_dir_all(&scratch)
            .unwrap_or_else(|error| panic!("failed to create fanout fixture: {error}"));
        let file = scratch.join("fanout.md");
        std::fs::write(&file, b"# Shared Heading\n\nBody\n")
            .unwrap_or_else(|error| panic!("failed to write fanout fixture: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize fanout fixture: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load fanout fixture: {error}"));

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            let (document, source, rich, preview) = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        session.document().clone(),
                        session.source_editor().clone(),
                        session.rich_editor().clone(),
                        session.preview().clone(),
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("fanout Ready entities missing"));
            root.session_subscriptions.insert(
                id,
                DocumentSessionSubscriptions {
                    _source: cx.subscribe(&source, |_, _, _, _| {}),
                    _source_surface: cx.subscribe(&source, |_, _, _, _| {}),
                    _rich: cx.subscribe(&rich, |_, _, _, _| {}),
                    preview: None,
                },
            );
            let snapshot = document
                .read(cx)
                .committed_snapshot()
                .unwrap_or_else(|error| panic!("fanout snapshot failed: {error}"));
            let completion = root
                .sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("fanout analysis missing"))
                .analysis_mut()
                .prepare_default(snapshot)
                .unwrap_or_else(|error| panic!("fanout parse preparation failed: {error}"))
                .into_job()
                .unwrap_or_else(|| panic!("fanout parse unexpectedly coalesced"))
                .run();
            assert_eq!(
                root.sessions
                    .get_mut(&id)
                    .unwrap_or_else(|| panic!("fanout analysis disappeared"))
                    .analysis_mut()
                    .accept_classified(completion),
                AnalysisCompletionAcceptance::Accepted
            );
            let shared = root
                .sessions
                .get(&id)
                .and_then(|session| session.analysis().current_parsed())
                .unwrap_or_else(|| panic!("fanout shared parse missing"));
            root.project_accepted_document_analysis(id, cx);

            let session = root
                .sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("fanout session disappeared"));
            assert!(Arc::ptr_eq(
                rich.read(cx)
                    .parsed_document()
                    .unwrap_or_else(|| panic!("fanout Rich parse missing")),
                &shared,
            ));
            assert!(Arc::ptr_eq(
                preview.read(cx).document(),
                &shared.render_document,
            ));
            let row = session
                .outline_rows()
                .first()
                .cloned()
                .unwrap_or_else(|| panic!("fanout Outline row missing"));
            let generation = session.preview_generation();
            session.set_view_mode(DocumentViewMode::Split);
            session.set_source_focused(false);
            root.show_product_surface();
            let revision_before = document.read(cx).revision();
            root.outline_row_clicked(
                OutlineOwner::Document {
                    session_id: id,
                    generation,
                },
                row.reveal,
                window,
                cx,
            );
            assert_eq!(document.read(cx).revision(), revision_before);
            assert_eq!(
                source.read(cx).selection().head.offset,
                row.reveal.source_span.start()
            );
            assert!(source.read(cx).is_focused(window));
            assert!(
                root.sessions
                    .get(&id)
                    .is_some_and(UiDocumentSession::source_focused)
            );
            root
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean fanout fixture: {error}"));
    }

    #[gpui::test]
    fn composition_cancel_and_commit_invalidate_pending_parse_then_reschedule(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("composition-analysis");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create composition fixture: {error}"));
        let file = root_path.join("composition.md");
        std::fs::write(&file, b"# Composition\n")
            .unwrap_or_else(|error| panic!("failed to write composition fixture: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize composition fixture: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load composition fixture: {error}"));
        let (root, cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            let (source, rich) = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        session.source_editor().clone(),
                        session.rich_editor().clone(),
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("composition Ready entities missing"));
            let source_subscription = cx.subscribe(&source, |_, _, _, _| {});
            let rich_subscription = cx.subscribe(&rich, |_, _, _, _| {});
            root.session_subscriptions.insert(
                id,
                DocumentSessionSubscriptions {
                    _source: source_subscription,
                    _source_surface: cx.subscribe(&source, |_, _, _, _| {}),
                    _rich: rich_subscription,
                    preview: None,
                },
            );
            root.show_product_surface();
            root.schedule_initial_document_analysis(id, cx);
            root
        });
        cx.run_until_parked();

        cx.update(|window, app| {
            root.update(app, |root, cx| {
                let id = root
                    .tabs
                    .active()
                    .unwrap_or_else(|| panic!("composition tab missing"));
                append_ready_test_document(root, id, " pending", cx);
                root.schedule_initial_document_analysis(id, cx);
                assert!(matches!(
                    root.sessions
                        .get(&id)
                        .unwrap_or_else(|| panic!("composition session missing"))
                        .analysis()
                        .state(),
                    DocumentAnalysisState::Pending { .. }
                ));

                let document = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            Some(session.document().clone())
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("composition document missing"));
                let at = Utf8Offset::new(document.read(cx).len_bytes());
                let before = Selection::collapsed_at(at, AnchorBias::After);
                let after = Selection::collapsed_at(
                    Utf8Offset::new(
                        at.get()
                            .checked_add(1)
                            .unwrap_or_else(|| panic!("composition selection offset exhausted")),
                    ),
                    AnchorBias::After,
                );
                let revision = document.read(cx).revision();
                document
                    .update(cx, |document, _| {
                        document.begin_composition(
                            TransientEdit::new(
                                TextEdit::new(SourceSpan::empty_at(at), "x"),
                                after,
                                revision,
                            ),
                            before,
                        )
                    })
                    .unwrap_or_else(|error| {
                        panic!("failed to begin cancellable composition: {error}")
                    });
                root.handle_document_composition_change(id, window, cx);
                assert!(!matches!(
                    root.sessions
                        .get(&id)
                        .unwrap_or_else(|| panic!("composition session missing"))
                        .analysis()
                        .state(),
                    DocumentAnalysisState::Pending { .. }
                ));

                let revision = document.read(cx).revision();
                document
                    .update(cx, |document, _| document.cancel_composition(revision))
                    .unwrap_or_else(|error| panic!("failed to cancel composition: {error}"));
                root.handle_document_composition_change(id, window, cx);
                assert!(matches!(
                    root.sessions
                        .get(&id)
                        .unwrap_or_else(|| panic!("composition session missing"))
                        .analysis()
                        .state(),
                    DocumentAnalysisState::Pending { .. }
                ));
            });
        });
        cx.run_until_parked();

        cx.update(|window, app| {
            root.update(app, |root, cx| {
                let id = root
                    .tabs
                    .active()
                    .unwrap_or_else(|| panic!("composition tab missing after cancel"));
                let document = root
                    .sessions
                    .get(&id)
                    .and_then(|session| match &session.load_state {
                        DocumentLoadState::Ready { session, .. } => {
                            Some(session.document().clone())
                        }
                        DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                    })
                    .unwrap_or_else(|| panic!("composition document missing after cancel"));
                let accepted_revision = root
                    .sessions
                    .get(&id)
                    .and_then(|session| session.analysis().current_revision())
                    .unwrap_or_else(|| panic!("cancelled composition was not reparsed"));
                assert_eq!(accepted_revision, document.read(cx).revision());

                let at = Utf8Offset::new(document.read(cx).len_bytes());
                let end = Utf8Offset::new(
                    at.get()
                        .checked_add(1)
                        .unwrap_or_else(|| panic!("composition end exhausted")),
                );
                let before = Selection::collapsed_at(at, AnchorBias::After);
                let after = Selection::collapsed_at(end, AnchorBias::After);
                let revision = document.read(cx).revision();
                document
                    .update(cx, |document, _| {
                        document.begin_composition(
                            TransientEdit::new(
                                TextEdit::new(SourceSpan::empty_at(at), "y"),
                                after,
                                revision,
                            ),
                            before,
                        )
                    })
                    .unwrap_or_else(|error| {
                        panic!("failed to begin committed composition: {error}")
                    });
                root.handle_document_composition_change(id, window, cx);
                let revision = document.read(cx).revision();
                document
                    .update(cx, |document, _| {
                        document.commit_composition(TransientEdit::new(
                            TextEdit::new(
                                SourceSpan::try_new(at, end).unwrap_or_else(|error| {
                                    panic!("failed to build composition range: {error}")
                                }),
                                "y",
                            ),
                            after,
                            revision,
                        ))
                    })
                    .unwrap_or_else(|error| panic!("failed to commit composition: {error}"));
                root.handle_document_composition_change(id, window, cx);
                assert!(matches!(
                    root.sessions
                        .get(&id)
                        .unwrap_or_else(|| panic!("composition session missing"))
                        .analysis()
                        .state(),
                    DocumentAnalysisState::Pending { .. }
                ));
            });
        });
        cx.run_until_parked();

        root.read_with(cx, |root, cx| {
            let id = root
                .tabs
                .active()
                .unwrap_or_else(|| panic!("composition tab missing after commit"));
            let session = root
                .sessions
                .get(&id)
                .unwrap_or_else(|| panic!("composition session missing after commit"));
            let DocumentLoadState::Ready { session: ready, .. } = &session.load_state else {
                panic!("composition document is not Ready after commit");
            };
            assert_eq!(
                session.analysis().current_revision(),
                Some(ready.document().read(cx).revision())
            );
            assert!(ready.document().read(cx).materialize_text().ends_with('y'));
        });
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to clean composition fixture: {error}"));
    }

    #[test]
    fn failed_last_good_shell_retry_branch_schedules_fresh_parser_work()
    -> Result<(), Box<dyn std::error::Error>> {
        let document = DocumentBuffer::from_text("# Retry projection\n");
        let mut analysis =
            umark_workspace::DocumentAnalysisSession::new(DocumentSessionId::try_new(23)?);

        let initial = analysis
            .prepare_default(document.snapshot())?
            .into_job()
            .ok_or_else(|| std::io::Error::other("initial parser work unexpectedly coalesced"))?;
        let mut invalid_options = initial.options().clone();
        assert_eq!(
            analysis.accept_classified(initial.run()),
            AnalysisCompletionAcceptance::Accepted
        );

        invalid_options.sourcepos_chars = true;
        let failing = analysis
            .prepare(document.snapshot(), invalid_options)?
            .into_job()
            .ok_or_else(|| std::io::Error::other("failing parser work unexpectedly coalesced"))?;
        assert_eq!(
            analysis.accept_classified(failing.run()),
            AnalysisCompletionAcceptance::Accepted
        );
        assert!(matches!(
            analysis.state(),
            DocumentAnalysisState::Failed {
                last_good: Some(_),
                ..
            }
        ));

        let retry = analysis.retry_default(document.snapshot())?;
        assert!(retry.into_job().is_some());
        assert!(matches!(
            analysis.state(),
            DocumentAnalysisState::Pending { .. }
        ));
        Ok(())
    }

    #[test]
    fn edit_menu_actions_are_adapters_not_editor_action_aliases() {
        assert_ne!(TypeId::of::<MenuUndo>(), TypeId::of::<SourceEditorUndo>());
        assert_ne!(TypeId::of::<MenuUndo>(), TypeId::of::<RichUndo>());
        assert_ne!(TypeId::of::<MenuRedo>(), TypeId::of::<SourceEditorRedo>());
        assert_ne!(TypeId::of::<MenuRedo>(), TypeId::of::<RichRedo>());
        assert_ne!(TypeId::of::<MenuCut>(), TypeId::of::<SourceEditorCut>());
        assert_ne!(TypeId::of::<MenuCut>(), TypeId::of::<RichCut>());
        assert_ne!(TypeId::of::<MenuCopy>(), TypeId::of::<SourceEditorCopy>());
        assert_ne!(TypeId::of::<MenuCopy>(), TypeId::of::<RichCopy>());
        assert_ne!(TypeId::of::<MenuPaste>(), TypeId::of::<SourceEditorPaste>());
        assert_ne!(TypeId::of::<MenuPaste>(), TypeId::of::<RichPaste>());
        assert_ne!(
            TypeId::of::<MenuSelectAll>(),
            TypeId::of::<SourceEditorSelectAll>()
        );
        assert_ne!(TypeId::of::<MenuSelectAll>(), TypeId::of::<RichSelectAll>());
        assert_ne!(
            TypeId::of::<MenuFind>(),
            TypeId::of::<SourceEditorFindOpen>()
        );
    }

    #[test]
    fn editor_menu_adapter_policy_is_focus_scoped_and_read_only_safe() {
        assert_eq!(
            rich_menu_adapter_policy(false),
            EditorMenuAdapterPolicy {
                mutation_actions: true,
            }
        );
        assert_eq!(
            rich_menu_adapter_policy(true),
            EditorMenuAdapterPolicy {
                mutation_actions: false,
            }
        );
    }

    struct SourceMenuTestSurface {
        document: Entity<DocumentBuffer>,
        source: Entity<umark_source_editor::SourceEditor>,
        input: Entity<InputState>,
    }

    impl Render for SourceMenuTestSurface {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            h_flex()
                .size_full()
                .child(
                    crate::read_only_document_surface::render_input_menu_adapter(
                        self.input.clone(),
                        div()
                            .w(px(240.))
                            .child(self.input.clone())
                            .into_any_element(),
                        cx,
                    ),
                )
                .child(
                    crate::read_only_document_surface::render_source_editor_menu_adapter(
                        self.source.clone(),
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.source.clone())
                            .into_any_element(),
                        true,
                        cx,
                    ),
                )
        }
    }

    #[gpui::test]
    fn source_and_find_input_menu_actions_follow_the_exact_focused_subtree(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::init(cx);
        });
        let (surface, cx) = cx.add_window_view(|window, cx| {
            let document = cx.new(|_| DocumentBuffer::from_text("menu"));
            let editor_document = document.clone();
            let source = cx.new(|cx| {
                umark_source_editor::SourceEditor::new(
                    editor_document,
                    umark_theme::umark_light(),
                    window,
                    cx,
                )
            });
            let input = cx.new(|cx| InputState::new(window, cx));
            SourceMenuTestSurface {
                document,
                source,
                input,
            }
        });
        cx.run_until_parked();

        let (document, source, find_input) = cx.update(|window, app| {
            surface.update(app, |surface, cx| {
                let end = Utf8Offset::new(surface.document.read(cx).len_bytes());
                surface.source.update(cx, |editor, cx| {
                    editor.set_selection(Selection::collapsed_at(end, AnchorBias::After), cx);
                    editor.focus(window, cx);
                });
                (
                    surface.document.clone(),
                    surface.source.clone(),
                    surface.input.clone(),
                )
            })
        });
        cx.run_until_parked();

        cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::from("DOC")));
        assert!(cx.update(|window, app| window.is_action_available(&MenuPaste, app)));
        cx.dispatch_action(MenuPaste);
        assert_eq!(
            document.read_with(cx, |document, _| document.materialize_text()),
            "menuDOC"
        );
        cx.dispatch_action(MenuUndo);
        assert_eq!(
            document.read_with(cx, |document, _| document.materialize_text()),
            "menu"
        );

        cx.update(|window, app| {
            find_input.update(app, |input, cx| {
                input.set_value("needle", window, cx);
                input.focus(window, cx);
            });
        });
        cx.run_until_parked();
        let document_revision_before_find =
            document.read_with(cx, |document, _| document.revision());
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::from("query")));
        cx.dispatch_action(MenuSelectAll);
        cx.dispatch_action(MenuPaste);
        assert_eq!(
            find_input.read_with(cx, |input, _| input.value().to_string()),
            "query"
        );
        assert_eq!(
            document.read_with(cx, |document, _| document.revision()),
            document_revision_before_find
        );
        cx.dispatch_action(MenuUndo);
        assert_eq!(
            find_input.read_with(cx, |input, _| input.value().to_string()),
            "needle"
        );
        cx.dispatch_action(MenuRedo);
        assert_eq!(
            find_input.read_with(cx, |input, _| input.value().to_string()),
            "query"
        );
        assert_eq!(
            document.read_with(cx, |document, _| document.revision()),
            document_revision_before_find
        );

        cx.update(|window, app| {
            surface.update(app, |_, cx| {
                source.update(cx, |editor, cx| {
                    editor.set_read_only(true, cx);
                    editor.focus(window, cx);
                });
                cx.notify();
            });
        });
        cx.run_until_parked();
        assert!(!cx.update(|window, app| window.is_action_available(&MenuPaste, app)));
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::from("BLOCKED")));
        cx.dispatch_action(MenuPaste);
        assert_eq!(
            document.read_with(cx, |document, _| document.revision()),
            document_revision_before_find
        );
        assert_eq!(
            document.read_with(cx, |document, _| document.materialize_text()),
            "menu"
        );
    }

    #[gpui::test]
    fn product_find_from_rich_or_preview_enters_split_and_focuses_source(cx: &mut TestAppContext) {
        let scratch = scratch_directory("product-find-route");
        std::fs::create_dir_all(&scratch)
            .unwrap_or_else(|error| panic!("failed to create Find fixture: {error}"));
        let file = scratch.join("find.md");
        std::fs::write(&file, b"Find this text")
            .unwrap_or_else(|error| panic!("failed to write Find fixture: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize Find fixture: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load Find fixture: {error}"));

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable Find fixture: {error}"));
            root.show_product_surface();
            let (source, document, revision_before) = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some((
                        session.source_editor().clone(),
                        session.document().clone(),
                        session.document().read(cx).revision(),
                    )),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("Find Ready entities missing"));

            root.route_product_find_to_source(id, ProductFindCommand::Open, window, cx);
            let session = root
                .sessions
                .get(&id)
                .unwrap_or_else(|| panic!("Find session disappeared"));
            assert_eq!(session.view_mode(), DocumentViewMode::Split);
            assert!(session.source_focused());
            assert!(source.read(cx).is_find_open());
            assert!(source.read(cx).is_focused(window));
            assert_eq!(document.read(cx).revision(), revision_before);

            root.sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("Find session disappeared before Preview route"))
                .set_view_mode(DocumentViewMode::Preview);
            root.route_product_find_to_source(id, ProductFindCommand::Next, window, cx);
            let session = root
                .sessions
                .get(&id)
                .unwrap_or_else(|| panic!("Find session disappeared after Preview route"));
            assert_eq!(session.view_mode(), DocumentViewMode::Split);
            assert!(session.source_focused());
            assert_eq!(document.read(cx).revision(), revision_before);
            root
        });
        std::fs::remove_dir_all(scratch)
            .unwrap_or_else(|error| panic!("failed to clean Find fixture: {error}"));
    }

    #[gpui::test]
    fn rich_link_owner_ticket_rejects_stale_mode_generation_selection_and_revision(
        cx: &mut TestAppContext,
    ) {
        let root_path = scratch_directory("rich-link-owner");
        std::fs::create_dir_all(&root_path)
            .unwrap_or_else(|error| panic!("failed to create link-owner fixture: {error}"));
        let file = root_path.join("owner.md");
        std::fs::write(&file, b"link")
            .unwrap_or_else(|error| panic!("failed to write link-owner fixture: {error}"));
        let canonical = std::fs::canonicalize(&file)
            .unwrap_or_else(|error| panic!("failed to canonicalize link-owner fixture: {error}"));
        let loaded = load_utf8_file_blocking(&canonical)
            .unwrap_or_else(|error| panic!("failed to load link-owner fixture: {error}"));

        let (_root, _cx) = cx.add_window_view(move |window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id =
                install_ready_test_document(&mut root, file, canonical, loaded, false, window, cx);
            let selection = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => {
                        Some(session.rich_editor().read(cx).selection())
                    }
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("link-owner Rich Editor missing"));

            root.open_rich_link_edit(id, selection, None, window, cx);
            assert!(
                root.pending_rich_link_edit.is_none(),
                "read-only gate must reject link edit"
            );
            root.enable_safe_termination_editing(cx)
                .unwrap_or_else(|error| panic!("failed to enable link-owner editing: {error}"));
            root.open_rich_link_edit(id, selection, None, window, cx);
            let request = root
                .pending_rich_link_edit
                .clone()
                .unwrap_or_else(|| panic!("current link owner ticket missing"));
            assert!(root.current_rich_link_editor(&request, cx).is_ok());

            let mut stale_generation = request.clone();
            stale_generation.load_generation = stale_generation
                .load_generation
                .checked_add(1)
                .unwrap_or_else(|| panic!("test load generation exhausted"));
            assert!(
                root.current_rich_link_editor(&stale_generation, cx)
                    .is_err()
            );

            root.sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("link-owner UI session missing"))
                .set_view_mode(DocumentViewMode::Preview);
            assert!(root.current_rich_link_editor(&request, cx).is_err());
            root.sessions
                .get_mut(&id)
                .unwrap_or_else(|| panic!("link-owner UI session missing"))
                .set_view_mode(DocumentViewMode::Edit);

            let alternate = Selection::collapsed_at(Utf8Offset::new(1), AnchorBias::After);
            let rich = root
                .sessions
                .get(&id)
                .and_then(|session| match &session.load_state {
                    DocumentLoadState::Ready { session, .. } => Some(session.rich_editor().clone()),
                    DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => None,
                })
                .unwrap_or_else(|| panic!("link-owner Rich entity missing"));
            rich.update(cx, |editor, cx| {
                editor
                    .set_selection(alternate, cx)
                    .unwrap_or_else(|error| panic!("failed to move Rich selection: {error}"));
            });
            assert!(root.current_rich_link_editor(&request, cx).is_err());
            rich.update(cx, |editor, cx| {
                editor
                    .set_selection(selection, cx)
                    .unwrap_or_else(|error| panic!("failed to restore Rich selection: {error}"));
            });

            append_ready_test_document(&root, id, "!", cx);
            assert!(root.current_rich_link_editor(&request, cx).is_err());
            root.cancel_rich_link_edit(window, cx);
            assert!(root.pending_rich_link_edit.is_none());
            root
        });
        std::fs::remove_dir_all(root_path)
            .unwrap_or_else(|error| panic!("failed to clean link-owner fixture: {error}"));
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

    fn scan_test_workspace(root: &WorkspaceRoot) -> umark_workspace::WorkspaceTree {
        let mut coordinator = WorkspaceScanCoordinator::new()
            .unwrap_or_else(|error| panic!("failed to create test scan coordinator: {error}"));
        let job = match coordinator
            .prepare(root.clone(), ScanOptions::default())
            .unwrap_or_else(|error| panic!("failed to prepare test Workspace scan: {error}"))
        {
            ScanPreparation::Spawn(job) => job,
            ScanPreparation::Coalesced(_) => {
                panic!("first test Workspace scan unexpectedly coalesced")
            }
        };
        match coordinator.accept(job.run()) {
            ScanAcceptance::Accepted(Ok(tree)) => tree,
            other => panic!("test Workspace scan was not accepted: {other:?}"),
        }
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
    fn save_as_target_defaults_to_markdown_and_uses_missing_precondition()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_directory("save-as-missing");
        std::fs::create_dir_all(&root)?;
        let prepared =
            prepare_save_as_target(root.join("new note")).map_err(std::io::Error::other)?;

        assert_eq!(prepared.display_path, root.join("new note.md"));
        assert_eq!(
            prepared.canonical_path,
            std::fs::canonicalize(&root)?.join("new note.md")
        );
        assert_eq!(prepared.precondition, SavePrecondition::Missing);

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn save_as_target_preserves_markdown_extension_and_exact_existing_revision()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_directory("save-as-existing");
        std::fs::create_dir_all(&root)?;
        let target = root.join("中文 😀.MARKDOWN");
        std::fs::write(&target, b"existing bytes")?;
        let expected = read_file_revision_blocking(&target)?;

        let prepared = prepare_save_as_target(target.clone()).map_err(std::io::Error::other)?;

        assert_eq!(prepared.display_path, target.clone());
        assert_eq!(
            prepared.canonical_path,
            std::fs::canonicalize(&root)?.join("中文 😀.MARKDOWN")
        );
        assert_eq!(
            prepared.precondition,
            SavePrecondition::Unmodified(expected)
        );

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn save_as_target_rejects_non_markdown_and_symbolic_link_targets()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_directory("save-as-rejections");
        std::fs::create_dir_all(&root)?;
        let real = root.join("real.md");
        let symbolic = root.join("alias.md");
        std::fs::write(&real, b"real")?;
        std::os::unix::fs::symlink(&real, &symbolic)?;

        assert!(prepare_save_as_target(root.join("note.txt")).is_err());
        assert!(prepare_save_as_target(symbolic).is_err());

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn save_target_registry_prevents_cross_session_split_brain_and_tracks_staged_target()
    -> Result<(), Box<dyn std::error::Error>> {
        let first = DocumentSessionId::try_new(91)?;
        let second = DocumentSessionId::try_new(92)?;
        let canonical_path = PathBuf::from("/workspace/reserved.md");
        let first_target = PreparedSaveAsTarget {
            display_path: PathBuf::from("/display/first.md"),
            canonical_path: canonical_path.clone(),
            precondition: SavePrecondition::Missing,
        };
        let second_target = PreparedSaveAsTarget {
            display_path: PathBuf::from("/display/second.md"),
            canonical_path: canonical_path.clone(),
            precondition: SavePrecondition::Missing,
        };
        let mut registry = SaveTargetRegistry::default();

        registry
            .reserve(first, first_target)
            .map_err(|owner| std::io::Error::other(format!("unexpected owner: {owner:?}")))?;
        assert_eq!(registry.owner(&canonical_path), Some(first));
        assert_eq!(
            registry.staged(first).map(|target| target.canonical_path),
            Some(canonical_path.clone())
        );
        assert_eq!(registry.reserve(second, second_target), Err(first));
        assert!(registry.staged(second).is_none());
        assert!(!registry.is_empty());

        registry.release(first);
        assert_eq!(registry.owner(&canonical_path), None);
        assert!(registry.is_empty());
        Ok(())
    }

    #[gpui::test]
    fn pathless_save_as_reservation_blocks_rename_move_and_trash_lane(cx: &mut TestAppContext) {
        let (root, cx) = cx.add_window_view(|window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let id = DocumentSessionId::try_new(701)
                .unwrap_or_else(|error| panic!("valid test session required: {error}"));
            root.save_targets
                .reserve(
                    id,
                    PreparedSaveAsTarget {
                        display_path: PathBuf::from("/workspace/note.md"),
                        canonical_path: PathBuf::from("/workspace/note.md"),
                        precondition: SavePrecondition::Missing,
                    },
                )
                .unwrap_or_else(|owner| panic!("unexpected Save As owner: {owner:?}"));

            assert!(root.begin_file_operation(cx).is_none());
            assert!(!root.file_operation_active);
            root.release_save_target_reservation(id);
            let generation = root
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("file operation should start after reservation release"));
            root.finish_file_operation(generation, &[], window, cx);
            root
        });
        assert!(root.read_with(cx, |root, _| !root.file_operation_active));
    }

    #[test]
    fn unrelated_save_failure_does_not_cancel_a_pending_close_batch()
    -> Result<(), Box<dyn std::error::Error>> {
        let closing = DocumentSessionId::try_new(101)?;
        let unrelated = DocumentSessionId::try_new(102)?;

        assert!(save_failure_blocks_pending_close(
            Some(closing),
            Some(closing),
            closing,
        ));
        assert!(save_failure_blocks_pending_close(
            None,
            Some(closing),
            closing,
        ));
        assert!(!save_failure_blocks_pending_close(
            Some(closing),
            Some(closing),
            unrelated,
        ));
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

    #[gpui::test]
    fn finder_folder_drop_cannot_replace_workspace_during_file_operation(cx: &mut TestAppContext) {
        let (_root, _cx) = cx.add_window_view(|window, cx| {
            let mut root = UmarkRoot::new(window, cx);
            let generation = root
                .begin_file_operation(cx)
                .unwrap_or_else(|| panic!("test file operation should start"));
            let request_generation = root.workspace_root_request_generation;
            root.accept_dropped_paths(
                root.external_drop_epoch,
                1,
                DroppedPathClassification {
                    workspace_folder: Some(PathBuf::from("/tmp/rejected-drop-workspace")),
                    ..DroppedPathClassification::default()
                },
                window,
                cx,
            );
            assert_eq!(
                root.workspace_root_request_generation, request_generation,
                "drop completion must not start a root request inside the file-operation lane"
            );
            assert!(!root.workspace_root_request_loading);
            assert!(root.workspace_ui.root().is_none());
            root.finish_file_operation(generation, &[], window, cx);

            root.workspace_root_request_loading = true;
            assert!(
                root.begin_file_operation(cx).is_none(),
                "a pending root request must exclude physical file operations"
            );
            root.workspace_root_request_loading = false;
            root
        });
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
        let saved = PersistedApplicationStateV4 {
            shell: ShellUiPreferences {
                theme_preference: ThemePreference::Light,
                ..ShellUiPreferences::default()
            },
            autosave: AutosavePreferences::try_new(false, 800)
                .unwrap_or_else(|error| panic!("saved autosave fixture failed: {error}")),
            workspace: WorkspaceRestoreStateV1 {
                root: Some(saved_root.clone()),
                open_tabs: vec![PathBuf::from("/saved/one.md")],
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV4::default()
        };
        let current = PersistedApplicationStateV4 {
            shell: ShellUiPreferences {
                theme_preference: ThemePreference::CatppuccinMacchiato,
                ..ShellUiPreferences::default()
            },
            autosave: AutosavePreferences::try_new(true, 1_200)
                .unwrap_or_else(|error| panic!("current autosave fixture failed: {error}")),
            workspace: WorkspaceRestoreStateV1 {
                root: Some(PathBuf::from("/new/workspace")),
                open_tabs: vec![PathBuf::from("/new/two.md")],
                active_tab: Some(PathBuf::from("/new/two.md")),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV4::default()
        };

        let (shell_merged, truncated) = merge_restore_with_user_state(
            saved.clone(),
            current.clone(),
            RestoreUserTouches {
                shell_preferences: true,
                autosave_preferences: false,
                workspace_root: false,
                workspace_expansion: false,
                tabs: false,
                document_views: &HashSet::new(),
            },
        );
        assert!(!truncated);
        assert_eq!(
            shell_merged.shell.theme_preference,
            ThemePreference::CatppuccinMacchiato
        );
        assert!(!shell_merged.autosave.enabled);
        assert_eq!(shell_merged.autosave.delay_ms, 800);
        assert_eq!(shell_merged.workspace.root, Some(saved_root));

        let (autosave_merged, truncated) = merge_restore_with_user_state(
            saved.clone(),
            current.clone(),
            RestoreUserTouches {
                shell_preferences: false,
                autosave_preferences: true,
                workspace_root: false,
                workspace_expansion: false,
                tabs: false,
                document_views: &HashSet::new(),
            },
        );
        assert!(!truncated);
        assert_eq!(
            autosave_merged.shell.theme_preference,
            ThemePreference::Light
        );
        assert!(autosave_merged.autosave.enabled);
        assert_eq!(autosave_merged.autosave.delay_ms, 1_200);

        let (workspace_merged, truncated) = merge_restore_with_user_state(
            saved,
            current,
            RestoreUserTouches {
                shell_preferences: false,
                autosave_preferences: false,
                workspace_root: true,
                workspace_expansion: false,
                tabs: true,
                document_views: &HashSet::new(),
            },
        );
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
    fn document_view_merge_preserves_pending_state_until_that_path_is_touched() {
        let path = PathBuf::from("/workspace/note.md");
        let saved_view = PersistedDocumentViewState {
            mode: PersistedDocumentViewMode::Split,
            split_ratio: PersistedSplitRatio::try_new(0.64)
                .unwrap_or_else(|error| panic!("saved ratio fixture failed: {error}")),
            ..PersistedDocumentViewState::edit_default(path.clone())
        };
        let current_view = PersistedDocumentViewState {
            mode: PersistedDocumentViewMode::Preview,
            split_ratio: PersistedSplitRatio::try_new(0.38)
                .unwrap_or_else(|error| panic!("current ratio fixture failed: {error}")),
            ..PersistedDocumentViewState::edit_default(path.clone())
        };
        let state = |view: PersistedDocumentViewState| PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path.clone()],
                active_tab: Some(path.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![view],
            ..PersistedApplicationStateV4::default()
        };

        let (untouched, _) = merge_restore_with_user_state(
            state(saved_view.clone()),
            state(current_view.clone()),
            RestoreUserTouches {
                shell_preferences: false,
                autosave_preferences: false,
                workspace_root: false,
                workspace_expansion: false,
                tabs: false,
                document_views: &HashSet::new(),
            },
        );
        assert_eq!(untouched.document_views, vec![saved_view]);

        let (touched, _) = merge_restore_with_user_state(
            state(PersistedDocumentViewState::edit_default(path.clone())),
            state(current_view.clone()),
            RestoreUserTouches {
                shell_preferences: false,
                autosave_preferences: false,
                workspace_root: false,
                workspace_expansion: false,
                tabs: false,
                document_views: &HashSet::from([PersistedDocumentViewIdentity::file(path)]),
            },
        );
        assert_eq!(touched.document_views, vec![current_view]);
    }

    #[test]
    fn document_view_merge_preserves_and_removes_recovery_identity_explicitly() {
        let recovery_id = RecoveryId::from_stable_key(b"split-untitled-presentation");
        let saved_view = PersistedDocumentViewState {
            mode: PersistedDocumentViewMode::Split,
            split_ratio: PersistedSplitRatio::try_new(0.61)
                .unwrap_or_else(|error| panic!("saved Recovery ratio fixture failed: {error}")),
            ..PersistedDocumentViewState::edit_default_recovery(recovery_id)
        };
        let saved = PersistedApplicationStateV4 {
            document_views: vec![saved_view.clone()],
            ..PersistedApplicationStateV4::default()
        };

        let (untouched, _) = merge_restore_with_user_state(
            saved.clone(),
            PersistedApplicationStateV4::default(),
            RestoreUserTouches {
                shell_preferences: false,
                autosave_preferences: false,
                workspace_root: false,
                workspace_expansion: false,
                tabs: false,
                document_views: &HashSet::new(),
            },
        );
        assert_eq!(untouched.document_views, vec![saved_view]);

        let (closed, _) = merge_restore_with_user_state(
            saved,
            PersistedApplicationStateV4::default(),
            RestoreUserTouches {
                shell_preferences: false,
                autosave_preferences: false,
                workspace_root: false,
                workspace_expansion: false,
                tabs: false,
                document_views: &HashSet::from([PersistedDocumentViewIdentity::recovery(
                    recovery_id,
                )]),
            },
        );
        assert!(closed.document_views.is_empty());
    }

    #[test]
    fn bounded_view_snapshot_preserves_pending_recovery_until_review_resolves() {
        let pending_id = RecoveryId::from_stable_key(b"pending-recovery-view");
        let pending = PersistedDocumentViewState {
            mode: PersistedDocumentViewMode::Split,
            ..PersistedDocumentViewState::edit_default_recovery(pending_id)
        };
        let live_path = PathBuf::from("/workspace/live.md");
        let live = PersistedDocumentViewState::edit_default(live_path.clone());

        let (snapshot, omitted) =
            bounded_document_view_snapshot(vec![pending.clone()], vec![live.clone()], 2);
        assert_eq!(snapshot, vec![pending.clone(), live]);
        assert_eq!(omitted, 0);

        let (bounded, omitted) = bounded_document_view_snapshot(
            vec![pending.clone()],
            vec![pending, PersistedDocumentViewState::edit_default(live_path)],
            1,
        );
        assert_eq!(bounded.len(), 1);
        assert_eq!(
            bounded[0].identity,
            PersistedDocumentViewIdentity::recovery(pending_id)
        );
        assert_eq!(omitted, 1);
    }

    #[test]
    fn outline_reveal_plan_targets_rich_preview_or_both_split_panes() {
        assert_eq!(
            outline_reveal_targets(DocumentViewMode::Edit, false),
            OutlineRevealTargets {
                rich: true,
                source: false,
                preview: false,
                focus_rich: true,
                focus_source: false,
            }
        );
        assert_eq!(
            outline_reveal_targets(DocumentViewMode::Preview, true),
            OutlineRevealTargets {
                rich: false,
                source: false,
                preview: true,
                focus_rich: false,
                focus_source: false,
            }
        );
        assert_eq!(
            outline_reveal_targets(DocumentViewMode::Split, true),
            OutlineRevealTargets {
                rich: false,
                source: true,
                preview: true,
                focus_rich: false,
                focus_source: true,
            }
        );
        assert_eq!(
            outline_reveal_targets(DocumentViewMode::Split, false),
            OutlineRevealTargets {
                rich: false,
                source: true,
                preview: true,
                focus_rich: false,
                focus_source: true,
            }
        );
    }

    #[test]
    fn restore_disposition_applies_ready_defers_loading_and_never_overwrites_user_touch() {
        assert_eq!(
            document_view_restore_disposition(false, true),
            DocumentViewRestoreDisposition::ApplyReady
        );
        assert_eq!(
            document_view_restore_disposition(false, false),
            DocumentViewRestoreDisposition::DeferUntilReady
        );
        assert_eq!(
            document_view_restore_disposition(true, true),
            DocumentViewRestoreDisposition::SkipTouched
        );
        assert_eq!(
            document_view_restore_disposition(true, false),
            DocumentViewRestoreDisposition::SkipTouched
        );
    }

    #[test]
    fn split_activation_preserves_the_restored_authoritative_pane() {
        assert_eq!(
            document_focus_target(DocumentViewMode::Edit, false),
            DocumentFocusTarget::Rich
        );
        assert_eq!(
            document_focus_target(DocumentViewMode::Preview, true),
            DocumentFocusTarget::Preview
        );
        assert_eq!(
            document_focus_target(DocumentViewMode::Split, true),
            DocumentFocusTarget::Source
        );
        assert_eq!(
            document_focus_target(DocumentViewMode::Split, false),
            DocumentFocusTarget::Preview
        );

        let source_after_tab_blur = source_focused_after_event(true, DocumentPane::Source, false);
        assert!(source_after_tab_blur);
        assert_eq!(
            document_focus_target(DocumentViewMode::Split, source_after_tab_blur),
            DocumentFocusTarget::Source
        );

        let preview_after_focus = source_focused_after_event(true, DocumentPane::Preview, true);
        let preview_after_tab_blur =
            source_focused_after_event(preview_after_focus, DocumentPane::Preview, false);
        assert!(!preview_after_tab_blur);
        assert_eq!(
            document_focus_target(DocumentViewMode::Split, preview_after_tab_blur),
            DocumentFocusTarget::Preview
        );
    }

    #[test]
    fn restored_selection_clamps_to_exact_utf8_boundaries_and_preserves_direction() {
        let document = DocumentBuffer::from_text("a😀中");
        let restored = restored_selection(
            &document,
            PersistedTextSelection {
                anchor: PersistedTextAnchor {
                    utf8_offset: 3,
                    bias: PersistedAnchorBias::After,
                },
                head: PersistedTextAnchor {
                    utf8_offset: u64::MAX,
                    bias: PersistedAnchorBias::Before,
                },
            },
        );

        assert_eq!(restored.anchor.offset, Utf8Offset::new(1));
        assert_eq!(restored.anchor.bias, AnchorBias::After);
        assert_eq!(restored.head.offset, Utf8Offset::new(document.len_bytes()));
        assert_eq!(restored.head.bias, AnchorBias::Before);
        assert!(!restored.is_reversed());
    }

    #[test]
    fn full_document_presentation_restore_projects_every_persisted_field() {
        let document = DocumentBuffer::from_text("a😀中\n# heading");
        let session_id = DocumentSessionId::try_new(91)
            .unwrap_or_else(|error| panic!("restore fixture session failed: {error}"));
        let restored = PersistedDocumentViewState {
            identity: PersistedDocumentViewIdentity::recovery(RecoveryId::from_stable_key(
                b"full-split-restore",
            )),
            mode: PersistedDocumentViewMode::Split,
            split_focus: PersistedSplitFocus::Preview,
            split_ratio: PersistedSplitRatio::try_new(0.63)
                .unwrap_or_else(|error| panic!("restore ratio fixture failed: {error}")),
            source_scroll: PersistedSourceScrollPosition::try_new(17.5, 240.0)
                .unwrap_or_else(|error| panic!("Source scroll fixture failed: {error}")),
            preview_scroll: PersistedPreviewScrollPosition::try_new(7, 13.25)
                .unwrap_or_else(|error| panic!("Preview scroll fixture failed: {error}")),
            source_selection: PersistedTextSelection {
                anchor: PersistedTextAnchor {
                    utf8_offset: 3,
                    bias: PersistedAnchorBias::After,
                },
                head: PersistedTextAnchor {
                    utf8_offset: u64::MAX,
                    bias: PersistedAnchorBias::Before,
                },
            },
            rich_selection: PersistedTextSelection {
                anchor: PersistedTextAnchor {
                    utf8_offset: 5,
                    bias: PersistedAnchorBias::Before,
                },
                head: PersistedTextAnchor {
                    utf8_offset: 9,
                    bias: PersistedAnchorBias::After,
                },
            },
            rich_scroll_anchor: Some(
                PersistedRichScrollAnchor::try_new(
                    PersistedTextAnchor {
                        utf8_offset: 9,
                        bias: PersistedAnchorBias::Before,
                    },
                    4.5,
                )
                .unwrap_or_else(|error| panic!("Rich scroll fixture failed: {error}")),
            ),
            outline_heading_utf8_offset: Some(9),
        };

        let presentation = restored_document_presentation(&document, &restored, session_id);
        assert_eq!(presentation.mode, DocumentViewMode::Split);
        assert!(!presentation.source_focused);
        assert!((presentation.split_ratio - 0.63).abs() < f32::EPSILON);
        assert!((presentation.source_scroll_x - 17.5).abs() < f32::EPSILON);
        assert!((presentation.source_scroll_y - 240.0).abs() < f32::EPSILON);
        assert_eq!(presentation.preview_scroll.top_level_index, 7);
        assert!((presentation.preview_scroll.offset_within_block - 13.25).abs() < f32::EPSILON);
        assert_eq!(
            presentation.source_selection.anchor.offset,
            Utf8Offset::new(1)
        );
        assert_eq!(presentation.source_selection.anchor.bias, AnchorBias::After);
        assert_eq!(
            presentation.source_selection.head.offset,
            Utf8Offset::new(document.len_bytes())
        );
        assert_eq!(presentation.source_selection.head.bias, AnchorBias::Before);
        assert_eq!(
            presentation.rich_selection.anchor.offset,
            Utf8Offset::new(5)
        );
        assert_eq!(presentation.rich_selection.anchor.bias, AnchorBias::Before);
        assert_eq!(presentation.rich_selection.head.offset, Utf8Offset::new(9));
        assert_eq!(presentation.rich_selection.head.bias, AnchorBias::After);
        assert_eq!(
            presentation.rich_scroll.source_anchor(),
            TextAnchor::new(Utf8Offset::new(9), AnchorBias::Before)
        );
        assert!((presentation.rich_scroll.offset_within_block() - 4.5).abs() < f32::EPSILON);
        assert_eq!(presentation.outline_heading, Some(Utf8Offset::new(9)));
    }

    #[test]
    fn recovery_prompt_distinguishes_slot_record_and_document_revision() {
        let detail = format_recovery_prompt_detail(
            "/tmp/source.md",
            "Source exists",
            42,
            RecoveryId::from_stable_key(b"prompt-slot"),
            umark_document::FileRevision::new(
                umark_document::FileContentHash::from_bytes([0xab; 32]),
                4_096,
            ),
            321,
        );
        assert!(detail.contains("Source: /tmp/source.md\nStatus: Source exists"));
        assert!(detail.contains("Captured document revision: 42"));
        assert!(detail.contains("Recovery slot: "));
        assert!(detail.contains("Recovery record: abababababab / 4096 bytes"));
        assert!(detail.contains("321 bytes of committed unsaved text"));
        assert!(detail.contains("does not store a wall-clock timestamp"));
    }

    #[test]
    fn user_tab_state_is_authoritative_bounded_and_keeps_its_active_tab() {
        let saved = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![PathBuf::from("/saved/closed.md")],
                active_tab: Some(PathBuf::from("/saved/closed.md")),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV4::default()
        };
        let active = PathBuf::from("/current/active.md");
        let mut current_tabs = (0..MAX_APPLICATION_RESTORE_TABS)
            .map(|index| PathBuf::from(format!("/current/{index}.md")))
            .collect::<Vec<_>>();
        current_tabs.push(active.clone());
        current_tabs.push(PathBuf::from("/current/0.md"));
        let current = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: current_tabs,
                active_tab: Some(active.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV4::default()
        };

        let (merged, truncated) = merge_restore_with_user_state(
            saved,
            current,
            RestoreUserTouches {
                shell_preferences: false,
                autosave_preferences: false,
                workspace_root: false,
                workspace_expansion: false,
                tabs: true,
                document_views: &HashSet::new(),
            },
        );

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
        let state = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                root: Some(root.clone()),
                expanded_directories: vec![expanded],
                open_tabs: vec![first.clone(), second.clone()],
                active_tab: Some(first.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewState::edit_default(first.clone())],
            ..PersistedApplicationStateV4::default()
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
        assert_eq!(prepared.document_views.len(), 1);
        let debug = format!("{prepared:?}");
        assert!(!debug.contains("secret first document text"));
        assert!(!debug.contains("secret second document text"));

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn restore_preparation_coalesces_canonical_aliases_under_surviving_tab_identity()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_directory("restore-alias");
        let notes = root.join("notes");
        std::fs::create_dir_all(&notes)?;
        let surviving = notes.join("first.md");
        std::fs::write(&surviving, b"alias-safe presentation")?;
        let alias = notes.join("..").join("notes").join("first.md");
        let second_alias = notes
            .join("..")
            .join("notes")
            .join("..")
            .join("notes")
            .join("first.md");
        let state = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                root: Some(root.clone()),
                open_tabs: vec![surviving.clone(), alias.clone(), second_alias.clone()],
                active_tab: Some(second_alias.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![
                PersistedDocumentViewState::edit_default(surviving.clone()),
                PersistedDocumentViewState::edit_default(alias),
                PersistedDocumentViewState::edit_default(second_alias),
            ],
            ..PersistedApplicationStateV4::default()
        };

        let prepared = prepare_restore_state_blocking(state).map_err(std::io::Error::other)?;
        assert_eq!(prepared.documents.len(), 1);
        assert_eq!(prepared.documents[0].display_path, surviving);
        assert_eq!(
            prepared.active_canonical_path,
            Some(prepared.documents[0].canonical_path.clone())
        );
        let restored_view = prepared
            .document_views
            .get(&prepared.documents[0].canonical_path)
            .ok_or("canonical presentation record missing")?;
        assert_eq!(
            restored_view.identity,
            PersistedDocumentViewIdentity::file(prepared.documents[0].display_path.clone())
        );
        assert!(
            prepared
                .diagnostics
                .iter()
                .any(|message| message.contains("coalesced duplicate tab aliases"))
        );

        let normalized_state = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: prepared
                    .documents
                    .iter()
                    .map(|document| document.display_path.clone())
                    .collect(),
                active_tab: Some(prepared.documents[0].display_path.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: prepared.document_views.into_values().collect(),
            ..PersistedApplicationStateV4::default()
        };
        normalized_state.validate()?;
        PersistedApplicationStateV4::from_json(&normalized_state.to_json_pretty()?)?;

        let candidate = RecoveryId::from_stable_key(b"candidate");
        let unreadable = RecoveryId::from_stable_key(b"unreadable");
        let observed = observed_recovery_ids([candidate], [Some(unreadable), None]);
        assert_eq!(observed, HashSet::from([candidate, unreadable]));

        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
