//! Renderer-neutral workspace tree, scan, tab, and restore-state core.
//!
//! The crate deliberately owns no GPUI entities and performs no asynchronous
//! runtime integration. Callers move scan jobs onto their blocking executor,
//! then submit completions back through the generation-aware coordinator.

#![forbid(unsafe_code)]

mod autosave;
mod document_session;
mod file_filter;
mod file_operations;
mod file_tree;
mod file_watch;
mod persistence;
mod recovery;
mod relative_markdown_link;
mod save;
mod tabs;
mod workspace;

pub use autosave::{
    AutosaveAcceptance, AutosaveCoordinator, AutosaveError, AutosaveGeneration, AutosaveIntent,
    AutosavePreferences, AutosavePreparation, AutosaveTicket, AutosaveTrigger,
    DEFAULT_AUTOSAVE_DELAY_MS, MAX_AUTOSAVE_DELAY_MS, MIN_AUTOSAVE_DELAY_MS,
};
pub use document_session::{
    AnalysisCompletionAcceptance, AnalysisDebounceOutcome, AnalysisRequestRejection,
    AnalysisRequestToken, DocumentAnalysisDiagnostics, DocumentAnalysisError,
    DocumentAnalysisSession, DocumentAnalysisState, DocumentOutlineEntry, PreviewRevealRequest,
};
pub use file_filter::{WorkspaceEntryKind, classify_workspace_entry};
pub use file_operations::{
    WorkspaceDirectoryAuthorization, WorkspaceDirectoryPreflightJob, WorkspaceEntryNameErrorKind,
    WorkspaceFileOperationCommitState, WorkspaceFileOperationError, WorkspaceFileOperationJob,
    WorkspaceFileOperationKind, WorkspaceFileOperationOutcome, WorkspaceFileOperationStage,
    WorkspacePathIdentity, WorkspacePathKind, WorkspaceSourceAuthorization,
    WorkspaceSourcePreflightJob, prepare_workspace_trash_identity,
    revalidate_committed_workspace_file_operation, validate_workspace_entry_name,
    verify_workspace_root_identity,
};
pub use file_tree::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_NODES, ScanOptions, WorkspaceDiagnostic, WorkspaceScanOptions,
    WorkspaceTree, WorkspaceTreeNode,
};
pub use file_watch::{
    ConfirmedFileWatchState, DEFAULT_FILE_WATCH_DEBOUNCE, DEFAULT_SELF_SAVE_WINDOW,
    ExternalFileProbe, ExternalFileState, FILE_WATCH_EVENT_QUEUE_CAPACITY, FILE_WATCH_POLL_BATCH,
    FileWatchAcceptance, FileWatchActivation, FileWatchConfiguration, FileWatchConfigurationToken,
    FileWatchCoordinator, FileWatchError, FileWatchEvent, FileWatchEventKind, FileWatchGeneration,
    FileWatchRenameMode, FileWatchService, FileWatchServiceStatus, FileWatchStopHandle,
    FileWatchTarget, MAX_FILE_WATCH_DEBOUNCE, MIN_FILE_WATCH_DEBOUNCE, NormalizedFileEvent,
    NormalizedFileEventKind, SelfSaveClassification, SelfSaveRegistry,
    probe_external_file_blocking,
};
pub use persistence::{
    MAX_RESTORE_EXPANDED_DIRECTORIES, MAX_RESTORE_JSON_BYTES, MAX_RESTORE_TABS, RestoreDiagnostic,
    RestoreDiagnosticKind, WORKSPACE_RESTORE_VERSION, WorkspaceRestoreLoad,
    WorkspaceRestoreStateV1,
};
pub use recovery::{
    RecoveryAcceptance, RecoveryCompletion, RecoveryCoordinationError, RecoveryCoordinator,
    RecoveryGeneration, RecoveryJob, RecoveryJobOutcome, RecoveryOperation, RecoveryPreparation,
    RecoveryScanCompletion, RecoveryScanDiagnostic, RecoveryScanJob, RecoveryTicket,
};
pub use relative_markdown_link::{
    RelativeMarkdownLink, RelativeMarkdownLinkError, RelativeMarkdownTargetLocation,
    ResolvedRelativeMarkdownLink,
};
pub use save::{
    DocumentPersistenceSession, DocumentPersistenceState, DocumentSaveError, PendingSaveDiscard,
    SaveAcceptance, SaveCompletion, SaveCoordinator, SaveGeneration, SaveJob, SavePreparation,
    SaveTicket,
};
pub use tabs::{TabDescriptor, TabLocation, TabModel, TabOpenOutcome, TabOpenStatus};
pub use workspace::{
    DocumentSessionId, IdentityAllocator, ScanAcceptance, ScanPreparation, TreeNodeId,
    WorkspaceError, WorkspaceId, WorkspaceRoot, WorkspaceScanCompletion, WorkspaceScanCoordinator,
    WorkspaceScanGeneration, WorkspaceScanJob, WorkspaceScanTicket, WorkspaceStage,
};
