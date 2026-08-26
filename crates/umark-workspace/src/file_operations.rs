//! Renderer-neutral workspace file-operation jobs.
//!
//! The jobs in this module perform blocking filesystem work and deliberately
//! own no executor, GPUI entity, watcher, or document buffer. Callers run a job
//! on their blocking executor and reconcile the returned old/new paths with
//! tabs, watchers, recovery metadata, and persisted application state.

use std::ffi::{OsStr, OsString};
use std::io;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, FileType, Mode, OFlags, fstat, mkdirat, openat, statat};
use thiserror::Error;

use crate::WorkspaceRoot;

/// Stable stage attached to a file-operation failure.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WorkspaceFileOperationStage {
    /// Resolving an existing parent directory.
    ResolveParent,
    /// Resolving an existing source entry.
    ResolveSource,
    /// Creating a new empty Markdown file.
    CreateMarkdownFile,
    /// Creating a new directory.
    CreateFolder,
    /// Renaming an entry within its current directory.
    Rename,
    /// Moving an entry to another workspace directory.
    Move,
}

/// Why a workspace entry name was rejected.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WorkspaceEntryNameErrorKind {
    /// The name contains no filename bytes.
    Empty,
    /// The name is `.` or `..`.
    ReservedComponent,
    /// The input contains a separator or more than one path component.
    PathComponent,
    /// The input contains a NUL byte and cannot be passed to the filesystem.
    NullByte,
    /// A new Markdown file was given a non-Markdown extension.
    UnsupportedMarkdownExtension,
}

/// Typed failures from a blocking workspace file operation.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum WorkspaceFileOperationError {
    /// A user-supplied filename is not one safe, non-reserved path component.
    #[error("invalid workspace entry name {name:?}: {reason:?}")]
    InvalidName {
        /// Rejected lossless platform filename.
        name: OsString,
        /// Exact validation failure.
        reason: WorkspaceEntryNameErrorKind,
    },
    /// A requested parent or move destination does not exist.
    #[error("directory does not exist during {stage:?}: {path:?}")]
    DirectoryNotFound {
        /// Failing operation stage.
        stage: WorkspaceFileOperationStage,
        /// Missing directory.
        path: PathBuf,
    },
    /// A requested parent or move destination is not a directory.
    #[error("path is not a directory during {stage:?}: {path:?}")]
    NotDirectory {
        /// Failing operation stage.
        stage: WorkspaceFileOperationStage,
        /// Rejected path.
        path: PathBuf,
    },
    /// A rename or move source does not exist.
    #[error("source entry does not exist: {path:?}")]
    SourceNotFound {
        /// Missing source entry.
        path: PathBuf,
    },
    /// A requested path resolves outside the active workspace.
    #[error("path {path:?} is outside workspace root {root:?}")]
    OutsideWorkspace {
        /// Canonical workspace root.
        root: PathBuf,
        /// Rejected path.
        path: PathBuf,
    },
    /// The workspace root itself cannot be renamed or moved by an entry job.
    #[error("the workspace root cannot be renamed or moved: {path:?}")]
    WorkspaceRootMutation {
        /// Canonical workspace root.
        path: PathBuf,
    },
    /// The canonical root path no longer identifies the directory selected for this workspace.
    #[error("workspace root identity changed before {stage:?}: {path:?}")]
    WorkspaceRootChanged {
        /// Operation that detected the replaced root.
        stage: WorkspaceFileOperationStage,
        /// Canonical root path whose physical identity changed.
        path: PathBuf,
    },
    /// A path authorized before user interaction no longer identifies the
    /// exact no-follow filesystem entry captured by that authorization.
    #[error(
        "workspace file-operation authorization changed before {stage:?}: {path:?}; expected {expected:?}, observed {observed:?}"
    )]
    AuthorizationChanged {
        /// Mutation stage that consumed the stale authorization.
        stage: WorkspaceFileOperationStage,
        /// Root-relative path whose physical identity changed.
        path: PathBuf,
        /// Exact no-follow identity captured before user interaction.
        expected: WorkspacePathIdentity,
        /// Current no-follow identity, or `None` when the entry disappeared.
        observed: Option<WorkspacePathIdentity>,
    },
    /// Source and destination authorizations belong to different Workspace
    /// root tokens and therefore cannot authorize one move.
    #[error(
        "workspace file-operation authorizations belong to different roots: {source_root:?} -> {destination_root:?}"
    )]
    AuthorizationRootMismatch {
        /// Canonical root carried by the source authorization.
        source_root: PathBuf,
        /// Canonical root carried by the destination-directory authorization.
        destination_root: PathBuf,
    },
    /// A committed destination no longer has the exact physical identity
    /// returned by the blocking mutation job.
    #[error("committed workspace destination identity changed before reconciliation: {path:?}")]
    CommittedDestinationChanged {
        /// Destination that can no longer be trusted by the caller.
        path: PathBuf,
    },
    /// A Workspace-contained Trash target no longer has the exact physical
    /// identity captured through the trusted root.
    #[error("workspace Trash target identity changed before confirmation: {path:?}")]
    TrashTargetChanged {
        /// Replaced or retargeted operation path.
        path: PathBuf,
    },
    /// The requested destination already exists and will not be overwritten.
    #[error("destination already exists and will not be overwritten: {path:?}")]
    TargetAlreadyExists {
        /// Existing destination.
        path: PathBuf,
    },
    /// Source and destination identify the same lexical workspace entry.
    #[error("source and destination are identical: {path:?}")]
    NoChange {
        /// Unchanged path.
        path: PathBuf,
    },
    /// A directory cannot be moved into itself or one of its descendants.
    #[error("cannot move directory {source_path:?} into its own descendant {destination:?}")]
    MoveIntoOwnDescendant {
        /// Directory being moved.
        source_path: PathBuf,
        /// Rejected destination directory.
        destination: PathBuf,
    },
    /// Source and destination are on different volumes.
    #[error("cross-volume move is not supported: {source_path:?} -> {destination:?}")]
    CrossVolume {
        /// Source entry.
        source_path: PathBuf,
        /// Requested destination.
        destination: PathBuf,
    },
    /// All checked default `Untitled` names were exhausted.
    #[error("default Markdown filename sequence is exhausted in {parent:?}")]
    DefaultNameExhausted {
        /// Destination directory.
        parent: PathBuf,
    },
    /// Access was denied without modifying document content.
    #[error("permission denied during {stage:?} for {path:?}")]
    PermissionDenied {
        /// Failing operation stage.
        stage: WorkspaceFileOperationStage,
        /// Associated path.
        path: PathBuf,
    },
    /// An unclassified filesystem failure occurred.
    #[error("filesystem failure during {stage:?} for {path:?}: {kind:?}")]
    Io {
        /// Failing operation stage.
        stage: WorkspaceFileOperationStage,
        /// Associated path.
        path: PathBuf,
        /// Stable operating-system error category.
        kind: io::ErrorKind,
    },
    /// A private staged folder could not be identity-proven or atomically
    /// published. It is deliberately retained rather than risking deletion of
    /// a pathname replacement.
    #[error("folder staging/publish failed ({kind:?}); retained for inspection: {path:?}")]
    StagingPublishFailed {
        /// Private staging directory retained inside the Workspace.
        path: PathBuf,
        /// Stable failure category.
        kind: io::ErrorKind,
    },
}

/// File-operation kind returned to application reconciliation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WorkspaceFileOperationKind {
    /// An empty Markdown file was created.
    NewMarkdownFile,
    /// A directory was created.
    NewFolder,
    /// A non-directory entry was renamed.
    RenameFile,
    /// A directory was renamed.
    RenameDirectory,
    /// A non-directory entry was moved.
    MoveFile,
    /// A directory was moved.
    MoveDirectory,
}

/// Whether the committed entry is still reachable at the returned lexical path.
///
/// File operations use stable directory handles for the mutation itself. An
/// external process may nevertheless rename or replace an ancestor after those
/// handles are acquired. `PathChanged` means the mutation did commit through
/// those handles, but callers must not retarget sessions or open the returned
/// path until they have reconciled the workspace from disk.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WorkspaceFileOperationCommitState {
    /// A fresh root-relative lookup resolved the expected destination entry.
    PathVerified,
    /// The mutation committed, but a fresh lookup could not prove the returned path identity.
    PathChanged,
}

/// Blocking preflight job that captures one Workspace directory authorization.
///
/// UI callers prepare and run this job on a background executor before a
/// mutation. When the directory is already the context the user acted on, the
/// capture happens before opening a filename dialog; a directory first chosen
/// by a system panel is captured immediately after that choice. The returned
/// authorization binds the eventual mutation to an exact root and no-follow
/// directory identity rather than merely to a replaceable pathname.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceDirectoryPreflightJob {
    root: WorkspaceRoot,
    path: PathBuf,
}

impl WorkspaceDirectoryPreflightJob {
    /// Prepares a directory authorization capture without performing I/O.
    #[must_use]
    pub fn new(root: WorkspaceRoot, path: impl Into<PathBuf>) -> Self {
        Self {
            root,
            path: path.into(),
        }
    }

    /// Captures the exact root-relative, no-follow directory identity.
    pub fn run(self) -> Result<WorkspaceDirectoryAuthorization, WorkspaceFileOperationError> {
        capture_directory_authorization(&self.root, &self.path)
    }
}

/// Blocking preflight job that captures one existing Workspace source entry.
///
/// The final entry is inspected without following a symbolic link. Its parent
/// directory is also identity-bound so a later rename or move cannot silently
/// switch to a same-named entry beneath a replacement directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceSourcePreflightJob {
    root: WorkspaceRoot,
    path: PathBuf,
}

impl WorkspaceSourcePreflightJob {
    /// Prepares a source authorization capture without performing I/O.
    #[must_use]
    pub fn new(root: WorkspaceRoot, path: impl Into<PathBuf>) -> Self {
        Self {
            root,
            path: path.into(),
        }
    }

    /// Captures the exact parent and final-entry no-follow identities.
    pub fn run(self) -> Result<WorkspaceSourceAuthorization, WorkspaceFileOperationError> {
        capture_source_authorization(&self.root, &self.path)
    }
}

/// Physical authorization for one existing Workspace directory.
///
/// This is an opaque, renderer-neutral capability. A file-operation job must
/// re-open the captured root-relative directory and match this physical token
/// before performing any mutation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceDirectoryAuthorization {
    root: WorkspaceRoot,
    path: PathBuf,
    relative_path: PathBuf,
    identity: WorkspacePathIdentity,
}

impl WorkspaceDirectoryAuthorization {
    /// Returns the Workspace root token captured by the preflight.
    #[must_use]
    pub const fn workspace_root(&self) -> &WorkspaceRoot {
        &self.root
    }

    /// Returns the canonical root-relative directory path captured by preflight.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the exact no-follow directory identity captured by preflight.
    #[must_use]
    pub const fn identity(&self) -> WorkspacePathIdentity {
        self.identity
    }
}

/// Physical authorization for one existing Workspace source entry.
///
/// The final symbolic link, when present, is the authorized entry; its target
/// is never followed. The parent directory and leaf identity are both checked
/// again through stable descriptors immediately before mutation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceSourceAuthorization {
    root: WorkspaceRoot,
    path: PathBuf,
    relative_path: PathBuf,
    parent_relative_path: PathBuf,
    parent_identity: WorkspacePathIdentity,
    identity: WorkspacePathIdentity,
    is_directory: bool,
}

impl WorkspaceSourceAuthorization {
    /// Returns the Workspace root token captured by the preflight.
    #[must_use]
    pub const fn workspace_root(&self) -> &WorkspaceRoot {
        &self.root
    }

    /// Returns the canonical root-relative source path captured by preflight.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the exact no-follow source identity captured by preflight.
    #[must_use]
    pub const fn identity(&self) -> WorkspacePathIdentity {
        self.identity
    }

    /// Reports whether the captured no-follow source is a directory.
    #[must_use]
    pub const fn is_directory(&self) -> bool {
        self.is_directory
    }
}

/// Reconciliation facts for a filesystem mutation that has committed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceFileOperationOutcome {
    kind: WorkspaceFileOperationKind,
    source: Option<PathBuf>,
    destination: PathBuf,
    commit_state: WorkspaceFileOperationCommitState,
    root: WorkspaceRoot,
    destination_identity: Option<WorkspacePathIdentity>,
}

impl WorkspaceFileOperationOutcome {
    /// Returns the completed operation kind.
    #[must_use]
    pub const fn kind(&self) -> WorkspaceFileOperationKind {
        self.kind
    }

    /// Returns the expected old path for rename/move, or `None` for creation.
    #[must_use]
    pub fn source(&self) -> Option<&Path> {
        self.source.as_deref()
    }

    /// Returns the expected canonical-root-relative destination path.
    ///
    /// Callers must first inspect [`Self::commit_state`]. When it is
    /// [`WorkspaceFileOperationCommitState::PathChanged`], this lexical path is
    /// not a verified identity and must not be opened or used to retarget a
    /// document session.
    #[must_use]
    pub fn destination(&self) -> &Path {
        &self.destination
    }

    /// Returns whether the destination path was identity-verified after commit.
    #[must_use]
    pub const fn commit_state(&self) -> WorkspaceFileOperationCommitState {
        self.commit_state
    }

    /// Returns the exact Workspace root token used by the mutation job.
    #[must_use]
    pub const fn workspace_root(&self) -> &WorkspaceRoot {
        &self.root
    }

    /// Returns the exact no-follow destination identity proven by the
    /// committing job.
    ///
    /// The token lets application reconciliation repeat the bounded physical
    /// completion check without exposing mutable filesystem handles.
    #[must_use]
    pub const fn destination_identity(&self) -> Option<WorkspacePathIdentity> {
        self.destination_identity
    }

    /// Returns whether the operation affected a directory.
    #[must_use]
    pub const fn is_directory(&self) -> bool {
        matches!(
            self.kind,
            WorkspaceFileOperationKind::NewFolder
                | WorkspaceFileOperationKind::RenameDirectory
                | WorkspaceFileOperationKind::MoveDirectory
        )
    }
}

/// Revalidates a committed destination immediately before UI reconciliation.
///
/// The blocking mutation job already performs a post-commit check, but an
/// external process can replace the root or destination while its completion
/// is queued for the main context. Callers perform this bounded metadata-only
/// check before opening or retargeting any session to the returned path.
///
/// # Errors
///
/// Returns a typed root/path error when the captured Workspace token or exact
/// no-follow destination device/inode/kind identity is no longer current.
pub fn revalidate_committed_workspace_file_operation(
    outcome: &WorkspaceFileOperationOutcome,
) -> Result<(), WorkspaceFileOperationError> {
    if outcome.commit_state != WorkspaceFileOperationCommitState::PathVerified {
        return Err(WorkspaceFileOperationError::CommittedDestinationChanged {
            path: outcome.destination.clone(),
        });
    }
    let expected = outcome.destination_identity.ok_or_else(|| {
        WorkspaceFileOperationError::CommittedDestinationChanged {
            path: outcome.destination.clone(),
        }
    })?;
    let relative = workspace_relative_path(&outcome.root, &outcome.destination)?;
    let name = relative.file_name().ok_or_else(|| {
        WorkspaceFileOperationError::CommittedDestinationChanged {
            path: outcome.destination.clone(),
        }
    })?;
    let parent_relative = relative.parent().unwrap_or_else(|| Path::new(""));
    let parent_path = outcome
        .destination
        .parent()
        .unwrap_or_else(|| outcome.root.canonical_path());
    let parent = open_workspace_directory_relative(
        &outcome.root,
        parent_relative,
        WorkspaceFileOperationStage::ResolveParent,
        parent_path,
    )?;
    let observed = physical_identity_at(&parent.fd, name).map_err(|_| {
        WorkspaceFileOperationError::CommittedDestinationChanged {
            path: outcome.destination.clone(),
        }
    })?;
    if observed != expected {
        return Err(WorkspaceFileOperationError::CommittedDestinationChanged {
            path: outcome.destination.clone(),
        });
    }
    Ok(())
}

/// One self-contained blocking workspace file operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceFileOperationJob {
    /// Create an empty Markdown file. `None` selects the first free Untitled name.
    NewMarkdownFile {
        /// Pre-dialog physical authorization for the receiving directory.
        parent: WorkspaceDirectoryAuthorization,
        /// Optional user-supplied lossless filename.
        requested_name: Option<OsString>,
    },
    /// Create a directory.
    NewFolder {
        /// Pre-dialog physical authorization for the receiving directory.
        parent: WorkspaceDirectoryAuthorization,
        /// User-supplied lossless filename.
        name: OsString,
    },
    /// Rename an existing file, symlink, or directory in place.
    Rename {
        /// Pre-dialog physical authorization for the existing entry.
        source: WorkspaceSourceAuthorization,
        /// New single-component name.
        new_name: OsString,
    },
    /// Move an existing file, symlink, or directory to a workspace directory.
    MoveToDirectory {
        /// Pre-dialog physical authorization for the existing entry.
        source: WorkspaceSourceAuthorization,
        /// Physical authorization for the selected destination directory.
        destination_directory: WorkspaceDirectoryAuthorization,
    },
}

impl WorkspaceFileOperationJob {
    /// Prepares an empty Markdown-file creation job without performing I/O.
    #[must_use]
    pub fn new_markdown_file(
        parent: WorkspaceDirectoryAuthorization,
        requested_name: Option<OsString>,
    ) -> Self {
        Self::NewMarkdownFile {
            parent,
            requested_name,
        }
    }

    /// Prepares a folder creation job without performing I/O.
    #[must_use]
    pub fn new_folder(parent: WorkspaceDirectoryAuthorization, name: impl Into<OsString>) -> Self {
        Self::NewFolder {
            parent,
            name: name.into(),
        }
    }

    /// Prepares a same-directory rename job without performing I/O.
    #[must_use]
    pub fn rename(source: WorkspaceSourceAuthorization, new_name: impl Into<OsString>) -> Self {
        Self::Rename {
            source,
            new_name: new_name.into(),
        }
    }

    /// Prepares a move-to-directory job without performing I/O.
    ///
    /// # Errors
    ///
    /// Rejects authorizations captured from different Workspace root tokens.
    pub fn move_to_directory(
        source: WorkspaceSourceAuthorization,
        destination_directory: WorkspaceDirectoryAuthorization,
    ) -> Result<Self, WorkspaceFileOperationError> {
        if source.root != destination_directory.root {
            return Err(WorkspaceFileOperationError::AuthorizationRootMismatch {
                source_root: source.root.canonical_path().to_path_buf(),
                destination_root: destination_directory.root.canonical_path().to_path_buf(),
            });
        }
        Ok(Self::MoveToDirectory {
            source,
            destination_directory,
        })
    }

    /// Performs the operation on the caller-provided blocking executor.
    pub fn run(self) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
        match self {
            Self::NewMarkdownFile {
                parent,
                requested_name,
            } => {
                let root = parent.root.clone();
                let result = create_markdown_file(&parent, requested_name.as_deref());
                finalize_job_result(
                    &root,
                    WorkspaceFileOperationStage::CreateMarkdownFile,
                    result,
                )
            }
            Self::NewFolder { parent, name } => {
                let root = parent.root.clone();
                let result = create_folder(&parent, &name);
                finalize_job_result(&root, WorkspaceFileOperationStage::CreateFolder, result)
            }
            Self::Rename { source, new_name } => {
                let root = source.root.clone();
                let result = rename_entry(&source, &new_name);
                finalize_job_result(&root, WorkspaceFileOperationStage::Rename, result)
            }
            Self::MoveToDirectory {
                source,
                destination_directory,
            } => {
                let root = source.root.clone();
                let result = move_entry(&source, &destination_directory);
                finalize_job_result(&root, WorkspaceFileOperationStage::Move, result)
            }
        }
    }
}

fn finalize_job_result(
    root: &WorkspaceRoot,
    stage: WorkspaceFileOperationStage,
    result: Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError>,
) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
    let original_error = match result {
        Ok(outcome) => return Ok(outcome),
        Err(error @ WorkspaceFileOperationError::WorkspaceRootChanged { .. }) => {
            return Err(error);
        }
        Err(error) => error,
    };

    // A lookup or mutation syscall can fail after the job opened its stable
    // root descriptor. Revalidate the lexical root before reporting a local
    // child error; otherwise the UI could keep sessions writable against a
    // replacement tree.
    match open_canonical_workspace_root(root, stage) {
        Ok(_) => Err(original_error),
        Err(root_error) => Err(root_error),
    }
}

/// Validates one lossless filename without filesystem access.
pub fn validate_workspace_entry_name(name: &OsStr) -> Result<(), WorkspaceFileOperationError> {
    if name.is_empty() {
        return Err(invalid_name(name, WorkspaceEntryNameErrorKind::Empty));
    }
    if entry_name_contains_nul(name) {
        return Err(invalid_name(name, WorkspaceEntryNameErrorKind::NullByte));
    }
    let mut components = Path::new(name).components();
    let first = components.next();
    if components.next().is_some() {
        return Err(invalid_name(
            name,
            WorkspaceEntryNameErrorKind::PathComponent,
        ));
    }
    match first {
        Some(Component::Normal(component)) if component == name => Ok(()),
        Some(Component::Normal(_)) => Err(invalid_name(
            name,
            WorkspaceEntryNameErrorKind::PathComponent,
        )),
        Some(Component::CurDir | Component::ParentDir) => Err(invalid_name(
            name,
            WorkspaceEntryNameErrorKind::ReservedComponent,
        )),
        Some(Component::Prefix(_) | Component::RootDir) | None => Err(invalid_name(
            name,
            WorkspaceEntryNameErrorKind::PathComponent,
        )),
    }
}

/// Captures the exact no-follow identity for one Workspace Trash request.
///
/// The canonical root is reopened and identity-verified first. Child identity
/// is then read through root-relative stable directory handles. The separate
/// operation path (which may use the selected root symlink) must currently
/// identify that same entry. Callers must capture this before confirmation and
/// require the native Trash adapter to revalidate it immediately before use.
pub fn prepare_workspace_trash_identity(
    root: &WorkspaceRoot,
    operation_path: &Path,
    canonical_identity_path: &Path,
) -> Result<WorkspacePathIdentity, WorkspaceFileOperationError> {
    let identity_result = if canonical_identity_path == root.canonical_path() {
        open_canonical_workspace_root(root, WorkspaceFileOperationStage::ResolveSource)?;
        if operation_path == root.display_path() {
            let (device, inode, is_symbolic_link) = root.display_physical_identity();
            Ok(WorkspacePathIdentity {
                device,
                inode,
                kind: if is_symbolic_link {
                    WorkspacePathKind::SymbolicLink
                } else {
                    WorkspacePathKind::Directory
                },
            })
        } else if operation_path == root.canonical_path() {
            let (device, inode) = root.physical_identity();
            Ok(WorkspacePathIdentity {
                device,
                inode,
                kind: WorkspacePathKind::Directory,
            })
        } else {
            Err(WorkspaceFileOperationError::OutsideWorkspace {
                root: root.canonical_path().to_path_buf(),
                path: operation_path.to_path_buf(),
            })
        }
    } else {
        resolve_workspace_source(root, canonical_identity_path).map(|source| source.identity)
    };
    let expected = finalize_identity_preflight(
        root,
        WorkspaceFileOperationStage::ResolveSource,
        identity_result,
    )?;
    let metadata = std::fs::symlink_metadata(operation_path).map_err(|error| {
        let original = if error.kind() == io::ErrorKind::NotFound {
            WorkspaceFileOperationError::SourceNotFound {
                path: operation_path.to_path_buf(),
            }
        } else {
            map_io_error(
                WorkspaceFileOperationStage::ResolveSource,
                operation_path.to_path_buf(),
                error,
            )
        };
        match open_canonical_workspace_root(root, WorkspaceFileOperationStage::ResolveSource) {
            Ok(_) => original,
            Err(root_error) => root_error,
        }
    })?;
    let observed = workspace_identity_from_std_metadata(&metadata);
    finalize_workspace_trash_observation(root, operation_path, expected, observed)
}

fn finalize_workspace_trash_observation(
    root: &WorkspaceRoot,
    operation_path: &Path,
    expected: WorkspacePathIdentity,
    observed: WorkspacePathIdentity,
) -> Result<WorkspacePathIdentity, WorkspaceFileOperationError> {
    // The absolute operation-path lookup above is intentionally the final
    // pathname observation before confirmation. Revalidate the canonical
    // Workspace root afterwards so an ancestor/root replacement that raced
    // either lookup is always reported as lost root trust, even when the two
    // leaf identities happen to compare equal.
    open_canonical_workspace_root(root, WorkspaceFileOperationStage::ResolveSource)?;
    if observed != expected {
        return Err(WorkspaceFileOperationError::TrashTargetChanged {
            path: operation_path.to_path_buf(),
        });
    }
    Ok(expected)
}

/// Revalidates that the canonical Workspace path still names the exact root
/// directory captured when the Workspace was opened.
///
/// Callers use this immediately before and after a confirmation-delayed native
/// operation. A failure means renderer state must no longer trust any path
/// beneath the old root identity.
pub fn verify_workspace_root_identity(
    root: &WorkspaceRoot,
) -> Result<(), WorkspaceFileOperationError> {
    open_canonical_workspace_root(root, WorkspaceFileOperationStage::ResolveSource).map(|_| ())
}

fn finalize_identity_preflight<T>(
    root: &WorkspaceRoot,
    stage: WorkspaceFileOperationStage,
    result: Result<T, WorkspaceFileOperationError>,
) -> Result<T, WorkspaceFileOperationError> {
    match result {
        Ok(identity) => Ok(identity),
        Err(error @ WorkspaceFileOperationError::WorkspaceRootChanged { .. }) => Err(error),
        Err(error) => match open_canonical_workspace_root(root, stage) {
            Ok(_) => Err(error),
            Err(root_error) => Err(root_error),
        },
    }
}

fn workspace_identity_from_std_metadata(metadata: &std::fs::Metadata) -> WorkspacePathIdentity {
    let file_type = metadata.file_type();
    WorkspacePathIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
        kind: if file_type.is_file() {
            WorkspacePathKind::RegularFile
        } else if file_type.is_dir() {
            WorkspacePathKind::Directory
        } else if file_type.is_symlink() {
            WorkspacePathKind::SymbolicLink
        } else {
            WorkspacePathKind::Other
        },
    }
}

#[cfg(unix)]
fn entry_name_contains_nul(name: &OsStr) -> bool {
    name.as_bytes().contains(&0)
}

#[cfg(not(unix))]
fn entry_name_contains_nul(name: &OsStr) -> bool {
    name.to_string_lossy().contains('\0')
}

fn invalid_name(name: &OsStr, reason: WorkspaceEntryNameErrorKind) -> WorkspaceFileOperationError {
    WorkspaceFileOperationError::InvalidName {
        name: name.to_os_string(),
        reason,
    }
}

fn normalized_markdown_name(requested: &OsStr) -> Result<OsString, WorkspaceFileOperationError> {
    validate_workspace_entry_name(requested)?;
    let mut name = requested.to_os_string();
    let extension = Path::new(requested).extension();
    if extension.is_none_or(OsStr::is_empty) {
        name.push(".md");
    } else if !extension.is_some_and(is_markdown_extension) {
        return Err(invalid_name(
            requested,
            WorkspaceEntryNameErrorKind::UnsupportedMarkdownExtension,
        ));
    }
    validate_workspace_entry_name(&name)?;
    Ok(name)
}

fn is_markdown_extension(extension: &OsStr) -> bool {
    ["md", "markdown", "mdown", "mkd", "mkdn"]
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

fn create_markdown_file(
    authorization: &WorkspaceDirectoryAuthorization,
    requested_name: Option<&OsStr>,
) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
    let parent = resolve_authorized_directory(
        authorization,
        WorkspaceFileOperationStage::CreateMarkdownFile,
    )?;
    create_markdown_file_in_directory(&authorization.root, &parent, requested_name)
}

fn create_markdown_file_in_directory(
    root: &WorkspaceRoot,
    parent: &AnchoredDirectory,
    requested_name: Option<&OsStr>,
) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
    let created = match requested_name {
        Some(requested) => {
            let name = normalized_markdown_name(requested)?;
            let destination = parent.path.join(&name);
            let identity = create_new_empty_file(parent, &name, &destination)?;
            CommittedEntry {
                name,
                destination,
                identity,
            }
        }
        None => create_default_markdown_file(parent)?,
    };
    Ok(WorkspaceFileOperationOutcome {
        kind: WorkspaceFileOperationKind::NewMarkdownFile,
        source: None,
        commit_state: verify_committed_destination(root, parent, &created.name, created.identity),
        destination: created.destination,
        root: root.clone(),
        destination_identity: created.identity,
    })
}

fn create_default_markdown_file(
    parent: &AnchoredDirectory,
) -> Result<CommittedEntry, WorkspaceFileOperationError> {
    let mut sequence = 1_u32;
    loop {
        let name = if sequence == 1 {
            OsString::from("Untitled.md")
        } else {
            OsString::from(format!("Untitled {sequence}.md"))
        };
        let destination = parent.path.join(&name);
        match openat(
            &parent.fd,
            name.as_os_str().as_bytes(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o666),
        ) {
            Ok(file) => {
                let identity = fstat(&file).ok().map(|metadata| WorkspacePathIdentity {
                    device: metadata.st_dev as u64,
                    inode: metadata.st_ino,
                    kind: WorkspacePathKind::RegularFile,
                });
                return Ok(CommittedEntry {
                    name,
                    destination,
                    identity,
                });
            }
            Err(error) if errno_to_io_error(error).kind() == io::ErrorKind::AlreadyExists => {
                sequence = sequence.checked_add(1).ok_or_else(|| {
                    WorkspaceFileOperationError::DefaultNameExhausted {
                        parent: parent.path.clone(),
                    }
                })?;
            }
            Err(error) => {
                return Err(map_io_error(
                    WorkspaceFileOperationStage::CreateMarkdownFile,
                    destination,
                    errno_to_io_error(error),
                ));
            }
        }
    }
}

fn create_new_empty_file(
    parent: &AnchoredDirectory,
    name: &OsStr,
    destination: &Path,
) -> Result<Option<WorkspacePathIdentity>, WorkspaceFileOperationError> {
    openat(
        &parent.fd,
        name.as_bytes(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o666),
    )
    .map(|file| {
        fstat(&file).ok().map(|metadata| WorkspacePathIdentity {
            device: metadata.st_dev as u64,
            inode: metadata.st_ino,
            kind: WorkspacePathKind::RegularFile,
        })
    })
    .map_err(|error| {
        map_io_error(
            WorkspaceFileOperationStage::CreateMarkdownFile,
            destination.to_path_buf(),
            errno_to_io_error(error),
        )
    })
}

fn create_folder(
    authorization: &WorkspaceDirectoryAuthorization,
    name: &OsStr,
) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
    validate_workspace_entry_name(name)?;
    let parent =
        resolve_authorized_directory(authorization, WorkspaceFileOperationStage::CreateFolder)?;
    let destination = parent.path.join(name);
    match statat(&parent.fd, name.as_bytes(), AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => {
            return Err(WorkspaceFileOperationError::TargetAlreadyExists { path: destination });
        }
        Err(error) if errno_to_io_error(error).kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(map_io_error(
                WorkspaceFileOperationStage::CreateFolder,
                destination,
                errno_to_io_error(error),
            ));
        }
    }
    let (staging_name, identity) = create_staged_folder(&parent)?;
    if let Err(error) = rename_noreplace(&parent.fd, &staging_name, &parent.fd, name) {
        return Err(WorkspaceFileOperationError::StagingPublishFailed {
            path: parent.path.join(staging_name),
            kind: error.kind(),
        });
    }
    Ok(WorkspaceFileOperationOutcome {
        kind: WorkspaceFileOperationKind::NewFolder,
        source: None,
        commit_state: verify_committed_destination(
            &authorization.root,
            &parent,
            name,
            Some(identity),
        ),
        destination,
        root: authorization.root.clone(),
        destination_identity: Some(identity),
    })
}

static NEXT_FOLDER_STAGING_ID: AtomicU64 = AtomicU64::new(1);

fn create_staged_folder(
    parent: &AnchoredDirectory,
) -> Result<(OsString, WorkspacePathIdentity), WorkspaceFileOperationError> {
    loop {
        let id = NEXT_FOLDER_STAGING_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| WorkspaceFileOperationError::DefaultNameExhausted {
                parent: parent.path.clone(),
            })?;
        let name = OsString::from(format!(".umark-folder-stage-{}-{id}", std::process::id()));
        match mkdirat(
            &parent.fd,
            name.as_os_str().as_bytes(),
            Mode::from_raw_mode(0o777),
        ) {
            Ok(()) => {
                let Some(identity) = opened_directory_identity_at(&parent.fd, &name) else {
                    let staging_path = parent.path.join(&name);
                    return Err(WorkspaceFileOperationError::StagingPublishFailed {
                        path: staging_path,
                        kind: io::ErrorKind::InvalidData,
                    });
                };
                return Ok((name, identity));
            }
            Err(error) if errno_to_io_error(error).kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(map_io_error(
                    WorkspaceFileOperationStage::CreateFolder,
                    parent.path.join(name),
                    errno_to_io_error(error),
                ));
            }
        }
    }
}

fn rename_entry(
    authorization: &WorkspaceSourceAuthorization,
    new_name: &OsStr,
) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
    validate_workspace_entry_name(new_name)?;
    let resolved = resolve_authorized_source(authorization, WorkspaceFileOperationStage::Rename)?;
    let destination = resolved.parent.path.join(new_name);
    move_without_overwrite(
        WorkspaceFileOperationStage::Rename,
        &resolved,
        &resolved.parent,
        new_name,
        &destination,
    )?;
    let commit_state = verify_committed_move(
        &authorization.root,
        &resolved.parent,
        &resolved.parent,
        new_name,
        resolved.identity,
    );
    Ok(WorkspaceFileOperationOutcome {
        kind: if resolved.is_directory {
            WorkspaceFileOperationKind::RenameDirectory
        } else {
            WorkspaceFileOperationKind::RenameFile
        },
        source: Some(resolved.path),
        commit_state,
        destination,
        root: authorization.root.clone(),
        destination_identity: Some(resolved.identity),
    })
}

fn move_entry(
    source_authorization: &WorkspaceSourceAuthorization,
    destination_authorization: &WorkspaceDirectoryAuthorization,
) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
    if source_authorization.root != destination_authorization.root {
        return Err(WorkspaceFileOperationError::AuthorizationRootMismatch {
            source_root: source_authorization.root.canonical_path().to_path_buf(),
            destination_root: destination_authorization
                .root
                .canonical_path()
                .to_path_buf(),
        });
    }
    let resolved =
        resolve_authorized_source(source_authorization, WorkspaceFileOperationStage::Move)?;
    let destination_directory =
        resolve_authorized_directory(destination_authorization, WorkspaceFileOperationStage::Move)?;
    if resolved.is_directory
        && (destination_directory.relative_path == resolved.relative_path
            || destination_directory
                .relative_path
                .starts_with(&resolved.relative_path))
    {
        return Err(WorkspaceFileOperationError::MoveIntoOwnDescendant {
            source_path: resolved.path,
            destination: destination_directory.path,
        });
    }
    let destination = destination_directory.path.join(&resolved.name);
    move_without_overwrite(
        WorkspaceFileOperationStage::Move,
        &resolved,
        &destination_directory,
        &resolved.name,
        &destination,
    )?;
    let commit_state = verify_committed_move(
        &source_authorization.root,
        &resolved.parent,
        &destination_directory,
        &resolved.name,
        resolved.identity,
    );
    Ok(WorkspaceFileOperationOutcome {
        kind: if resolved.is_directory {
            WorkspaceFileOperationKind::MoveDirectory
        } else {
            WorkspaceFileOperationKind::MoveFile
        },
        source: Some(resolved.path),
        commit_state,
        destination,
        root: source_authorization.root.clone(),
        destination_identity: Some(resolved.identity),
    })
}

/// Stable no-follow filesystem identity captured inside a trusted Workspace.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct WorkspacePathIdentity {
    device: u64,
    inode: u64,
    kind: WorkspacePathKind,
}

impl WorkspacePathIdentity {
    /// Returns the filesystem device identifier.
    #[must_use]
    pub const fn device(self) -> u64 {
        self.device
    }

    /// Returns the filesystem inode identifier.
    #[must_use]
    pub const fn inode(self) -> u64 {
        self.inode
    }

    /// Returns the no-follow kind of the exact entry.
    #[must_use]
    pub const fn kind(self) -> WorkspacePathKind {
        self.kind
    }
}

/// No-follow entry kind carried by a Workspace path identity.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WorkspacePathKind {
    /// A regular file.
    RegularFile,
    /// A directory.
    Directory,
    /// A symbolic link entry, not its target.
    SymbolicLink,
    /// Another visible filesystem entry type.
    Other,
}

fn workspace_path_kind(file_type: FileType) -> WorkspacePathKind {
    match file_type {
        FileType::RegularFile => WorkspacePathKind::RegularFile,
        FileType::Directory => WorkspacePathKind::Directory,
        FileType::Symlink => WorkspacePathKind::SymbolicLink,
        _ => WorkspacePathKind::Other,
    }
}

#[derive(Debug)]
struct CommittedEntry {
    name: OsString,
    destination: PathBuf,
    identity: Option<WorkspacePathIdentity>,
}

#[derive(Debug)]
struct AnchoredDirectory {
    fd: OwnedFd,
    path: PathBuf,
    relative_path: PathBuf,
    identity: WorkspacePathIdentity,
}

#[derive(Debug)]
struct ResolvedSource {
    parent: AnchoredDirectory,
    name: OsString,
    path: PathBuf,
    relative_path: PathBuf,
    is_directory: bool,
    identity: WorkspacePathIdentity,
}

fn capture_directory_authorization(
    root: &WorkspaceRoot,
    path: &Path,
) -> Result<WorkspaceDirectoryAuthorization, WorkspaceFileOperationError> {
    let directory = finalize_identity_preflight(
        root,
        WorkspaceFileOperationStage::ResolveParent,
        resolve_workspace_directory(root, path, WorkspaceFileOperationStage::ResolveParent),
    )?;
    Ok(WorkspaceDirectoryAuthorization {
        root: root.clone(),
        path: directory.path,
        relative_path: directory.relative_path,
        identity: directory.identity,
    })
}

fn capture_source_authorization(
    root: &WorkspaceRoot,
    path: &Path,
) -> Result<WorkspaceSourceAuthorization, WorkspaceFileOperationError> {
    let source = finalize_identity_preflight(
        root,
        WorkspaceFileOperationStage::ResolveSource,
        resolve_workspace_source(root, path),
    )?;
    Ok(WorkspaceSourceAuthorization {
        root: root.clone(),
        path: source.path,
        relative_path: source.relative_path,
        parent_relative_path: source.parent.relative_path,
        parent_identity: source.parent.identity,
        identity: source.identity,
        is_directory: source.is_directory,
    })
}

fn resolve_authorized_directory(
    authorization: &WorkspaceDirectoryAuthorization,
    stage: WorkspaceFileOperationStage,
) -> Result<AnchoredDirectory, WorkspaceFileOperationError> {
    let observed = match open_workspace_directory_relative(
        &authorization.root,
        &authorization.relative_path,
        stage,
        &authorization.path,
    ) {
        Ok(observed) => observed,
        Err(error @ WorkspaceFileOperationError::WorkspaceRootChanged { .. }) => {
            return Err(error);
        }
        Err(_) => {
            open_canonical_workspace_root(&authorization.root, stage)?;
            return Err(WorkspaceFileOperationError::AuthorizationChanged {
                stage,
                path: authorization.path.clone(),
                expected: authorization.identity,
                observed: None,
            });
        }
    };
    if observed.identity != authorization.identity {
        return Err(WorkspaceFileOperationError::AuthorizationChanged {
            stage,
            path: authorization.path.clone(),
            expected: authorization.identity,
            observed: Some(observed.identity),
        });
    }
    Ok(observed)
}

fn resolve_authorized_source(
    authorization: &WorkspaceSourceAuthorization,
    stage: WorkspaceFileOperationStage,
) -> Result<ResolvedSource, WorkspaceFileOperationError> {
    let parent_path = authorization
        .path
        .parent()
        .unwrap_or_else(|| authorization.root.canonical_path());
    let parent = match open_workspace_directory_relative(
        &authorization.root,
        &authorization.parent_relative_path,
        stage,
        parent_path,
    ) {
        Ok(parent) => parent,
        Err(error @ WorkspaceFileOperationError::WorkspaceRootChanged { .. }) => {
            return Err(error);
        }
        Err(_) => {
            open_canonical_workspace_root(&authorization.root, stage)?;
            return Err(WorkspaceFileOperationError::AuthorizationChanged {
                stage,
                path: parent_path.to_path_buf(),
                expected: authorization.parent_identity,
                observed: None,
            });
        }
    };
    if parent.identity != authorization.parent_identity {
        return Err(WorkspaceFileOperationError::AuthorizationChanged {
            stage,
            path: parent_path.to_path_buf(),
            expected: authorization.parent_identity,
            observed: Some(parent.identity),
        });
    }
    let name = authorization
        .relative_path
        .file_name()
        .ok_or_else(|| WorkspaceFileOperationError::WorkspaceRootMutation {
            path: authorization.path.clone(),
        })?
        .to_os_string();
    let observed = physical_identity_at(&parent.fd, &name).ok();
    if observed != Some(authorization.identity) {
        // The stable parent descriptor proves this leaf comparison belongs to
        // the exact authorized directory. Revalidate only the root pathname so
        // a concurrent root replacement keeps its stronger typed failure.
        open_canonical_workspace_root(&authorization.root, stage)?;
        return Err(WorkspaceFileOperationError::AuthorizationChanged {
            stage,
            path: authorization.path.clone(),
            expected: authorization.identity,
            observed,
        });
    }
    Ok(ResolvedSource {
        parent,
        name,
        path: authorization.path.clone(),
        relative_path: authorization.relative_path.clone(),
        is_directory: authorization.is_directory,
        identity: authorization.identity,
    })
}

fn resolve_workspace_source(
    root: &WorkspaceRoot,
    source: &Path,
) -> Result<ResolvedSource, WorkspaceFileOperationError> {
    let relative_path = workspace_relative_path(root, source)?;
    let name = relative_path
        .file_name()
        .ok_or_else(|| WorkspaceFileOperationError::WorkspaceRootMutation {
            path: root.canonical_path().join(&relative_path),
        })?
        .to_os_string();
    let parent_relative = relative_path.parent().unwrap_or_else(|| Path::new(""));
    let parent = open_workspace_directory_relative(
        root,
        parent_relative,
        WorkspaceFileOperationStage::ResolveSource,
        source,
    )?;
    let path = root.canonical_path().join(&relative_path);
    let metadata = statat(
        &parent.fd,
        name.as_os_str().as_bytes(),
        AtFlags::SYMLINK_NOFOLLOW,
    )
    .map_err(|error| {
        let error = errno_to_io_error(error);
        if error.kind() == io::ErrorKind::NotFound {
            WorkspaceFileOperationError::SourceNotFound { path: path.clone() }
        } else {
            map_io_error(
                WorkspaceFileOperationStage::ResolveSource,
                path.clone(),
                error,
            )
        }
    })?;
    let file_type = FileType::from_raw_mode(metadata.st_mode);
    let is_directory = file_type == FileType::Directory;
    Ok(ResolvedSource {
        parent,
        name,
        path,
        relative_path,
        is_directory,
        identity: WorkspacePathIdentity {
            device: metadata.st_dev as u64,
            inode: metadata.st_ino,
            kind: workspace_path_kind(file_type),
        },
    })
}

fn resolve_workspace_directory(
    root: &WorkspaceRoot,
    requested: &Path,
    stage: WorkspaceFileOperationStage,
) -> Result<AnchoredDirectory, WorkspaceFileOperationError> {
    let relative = workspace_relative_path(root, requested)?;
    open_workspace_directory_relative(root, &relative, stage, requested)
}

fn workspace_relative_path(
    root: &WorkspaceRoot,
    requested: &Path,
) -> Result<PathBuf, WorkspaceFileOperationError> {
    let relative = requested
        .strip_prefix(root.canonical_path())
        .or_else(|_| requested.strip_prefix(root.display_path()))
        .map_err(|_| WorkspaceFileOperationError::OutsideWorkspace {
            root: root.canonical_path().to_path_buf(),
            path: requested.to_path_buf(),
        })?;
    let mut normalized = PathBuf::new();
    for component in relative.components() {
        match component {
            Component::Normal(component) => normalized.push(component),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(WorkspaceFileOperationError::OutsideWorkspace {
                        root: root.canonical_path().to_path_buf(),
                        path: requested.to_path_buf(),
                    });
                }
            }
            Component::Prefix(_) | Component::RootDir => {
                return Err(WorkspaceFileOperationError::OutsideWorkspace {
                    root: root.canonical_path().to_path_buf(),
                    path: requested.to_path_buf(),
                });
            }
        }
    }
    Ok(normalized)
}

fn open_workspace_directory_relative(
    root: &WorkspaceRoot,
    relative: &Path,
    stage: WorkspaceFileOperationStage,
    requested: &Path,
) -> Result<AnchoredDirectory, WorkspaceFileOperationError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = open_canonical_workspace_root(root, stage)?;
    let mut path = root.canonical_path().to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(WorkspaceFileOperationError::OutsideWorkspace {
                root: root.canonical_path().to_path_buf(),
                path: requested.to_path_buf(),
            });
        };
        path.push(name);
        let metadata = statat(&fd, name.as_bytes(), AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|error| map_directory_component_error(stage, &path, error))?;
        match FileType::from_raw_mode(metadata.st_mode) {
            FileType::Directory => {}
            FileType::Symlink => {
                return Err(WorkspaceFileOperationError::OutsideWorkspace {
                    root: root.canonical_path().to_path_buf(),
                    path,
                });
            }
            _ => {
                return Err(WorkspaceFileOperationError::NotDirectory { stage, path });
            }
        }
        fd = openat(&fd, name.as_bytes(), flags, Mode::empty())
            .map_err(|error| map_directory_component_error(stage, &path, error))?;
    }
    let metadata = fstat(&fd).map_err(|error| {
        map_io_error(
            stage,
            root.canonical_path().join(relative),
            errno_to_io_error(error),
        )
    })?;
    Ok(AnchoredDirectory {
        fd,
        path: root.canonical_path().join(relative),
        relative_path: relative.to_path_buf(),
        identity: WorkspacePathIdentity {
            device: metadata.st_dev as u64,
            inode: metadata.st_ino,
            kind: workspace_path_kind(FileType::from_raw_mode(metadata.st_mode)),
        },
    })
}

fn open_canonical_workspace_root(
    root: &WorkspaceRoot,
    stage: WorkspaceFileOperationStage,
) -> Result<OwnedFd, WorkspaceFileOperationError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut fd = openat(rustix::fs::CWD, b"/".as_slice(), flags, Mode::empty()).map_err(|_| {
        WorkspaceFileOperationError::WorkspaceRootChanged {
            stage,
            path: root.canonical_path().to_path_buf(),
        }
    })?;
    let mut path = PathBuf::from("/");
    for component in root.canonical_path().components() {
        let name = match component {
            Component::RootDir | Component::CurDir => continue,
            Component::Normal(name) => name,
            Component::ParentDir | Component::Prefix(_) => {
                return Err(WorkspaceFileOperationError::WorkspaceRootChanged {
                    stage,
                    path: root.canonical_path().to_path_buf(),
                });
            }
        };
        path.push(name);
        let metadata = statat(&fd, name.as_bytes(), AtFlags::SYMLINK_NOFOLLOW).map_err(|_| {
            WorkspaceFileOperationError::WorkspaceRootChanged {
                stage,
                path: root.canonical_path().to_path_buf(),
            }
        })?;
        match FileType::from_raw_mode(metadata.st_mode) {
            FileType::Directory => {}
            FileType::Symlink => {
                return Err(WorkspaceFileOperationError::WorkspaceRootChanged {
                    stage,
                    path: root.canonical_path().to_path_buf(),
                });
            }
            _ => {
                return Err(WorkspaceFileOperationError::WorkspaceRootChanged {
                    stage,
                    path: root.canonical_path().to_path_buf(),
                });
            }
        }
        fd = openat(&fd, name.as_bytes(), flags, Mode::empty()).map_err(|_| {
            WorkspaceFileOperationError::WorkspaceRootChanged {
                stage,
                path: root.canonical_path().to_path_buf(),
            }
        })?;
    }
    let metadata = fstat(&fd).map_err(|_| WorkspaceFileOperationError::WorkspaceRootChanged {
        stage,
        path: root.canonical_path().to_path_buf(),
    })?;
    if root.physical_identity() != (metadata.st_dev as u64, metadata.st_ino) {
        return Err(WorkspaceFileOperationError::WorkspaceRootChanged {
            stage,
            path: root.canonical_path().to_path_buf(),
        });
    }
    Ok(fd)
}

fn physical_identity_at(
    parent: &OwnedFd,
    name: &OsStr,
) -> Result<WorkspacePathIdentity, rustix::io::Errno> {
    let metadata = statat(parent, name.as_bytes(), AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(WorkspacePathIdentity {
        device: metadata.st_dev as u64,
        inode: metadata.st_ino,
        kind: workspace_path_kind(FileType::from_raw_mode(metadata.st_mode)),
    })
}

fn opened_directory_identity_at(parent: &OwnedFd, name: &OsStr) -> Option<WorkspacePathIdentity> {
    let directory = openat(
        parent,
        name.as_bytes(),
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let metadata = fstat(&directory).ok()?;
    Some(WorkspacePathIdentity {
        device: metadata.st_dev as u64,
        inode: metadata.st_ino,
        kind: WorkspacePathKind::Directory,
    })
}

fn verify_directory_path(root: &WorkspaceRoot, expected: &AnchoredDirectory) -> bool {
    open_workspace_directory_relative(
        root,
        &expected.relative_path,
        WorkspaceFileOperationStage::ResolveParent,
        &expected.path,
    )
    .is_ok_and(|observed| observed.identity == expected.identity)
}

fn verify_committed_destination(
    root: &WorkspaceRoot,
    destination_parent: &AnchoredDirectory,
    destination_name: &OsStr,
    expected_identity: Option<WorkspacePathIdentity>,
) -> WorkspaceFileOperationCommitState {
    let is_verified = expected_identity.is_some_and(|expected_identity| {
        let Ok(observed_parent) = open_workspace_directory_relative(
            root,
            &destination_parent.relative_path,
            WorkspaceFileOperationStage::ResolveParent,
            &destination_parent.path,
        ) else {
            return false;
        };
        observed_parent.identity == destination_parent.identity
            && physical_identity_at(&observed_parent.fd, destination_name)
                .is_ok_and(|observed_identity| observed_identity == expected_identity)
    });
    if is_verified {
        WorkspaceFileOperationCommitState::PathVerified
    } else {
        WorkspaceFileOperationCommitState::PathChanged
    }
}

fn verify_committed_move(
    root: &WorkspaceRoot,
    source_parent: &AnchoredDirectory,
    destination_parent: &AnchoredDirectory,
    destination_name: &OsStr,
    expected_identity: WorkspacePathIdentity,
) -> WorkspaceFileOperationCommitState {
    if !verify_directory_path(root, source_parent) {
        return WorkspaceFileOperationCommitState::PathChanged;
    }
    verify_committed_destination(
        root,
        destination_parent,
        destination_name,
        Some(expected_identity),
    )
}

fn map_directory_component_error(
    stage: WorkspaceFileOperationStage,
    path: &Path,
    error: rustix::io::Errno,
) -> WorkspaceFileOperationError {
    if error == rustix::io::Errno::LOOP {
        return WorkspaceFileOperationError::NotDirectory {
            stage,
            path: path.to_path_buf(),
        };
    }
    let error = errno_to_io_error(error);
    match error.kind() {
        io::ErrorKind::NotFound => WorkspaceFileOperationError::DirectoryNotFound {
            stage,
            path: path.to_path_buf(),
        },
        io::ErrorKind::NotADirectory => WorkspaceFileOperationError::NotDirectory {
            stage,
            path: path.to_path_buf(),
        },
        _ => map_io_error(stage, path.to_path_buf(), error),
    }
}

fn move_without_overwrite(
    stage: WorkspaceFileOperationStage,
    source: &ResolvedSource,
    destination_parent: &AnchoredDirectory,
    destination_name: &OsStr,
    destination: &Path,
) -> Result<(), WorkspaceFileOperationError> {
    if source.path == destination {
        return Err(WorkspaceFileOperationError::NoChange {
            path: source.path.clone(),
        });
    }
    ensure_same_volume(source, destination_parent, destination)?;
    rename_noreplace(
        &source.parent.fd,
        &source.name,
        &destination_parent.fd,
        destination_name,
    )
    .map_err(|error| map_rename_error(stage, &source.path, destination, error))
}

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn rename_noreplace(
    source_parent: &OwnedFd,
    source_name: &OsStr,
    destination_parent: &OwnedFd,
    destination_name: &OsStr,
) -> io::Result<()> {
    use rustix::fs::{RenameFlags, renameat_with};

    renameat_with(
        source_parent,
        source_name.as_bytes(),
        destination_parent,
        destination_name.as_bytes(),
        RenameFlags::NOREPLACE,
    )
    .map_err(errno_to_io_error)
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
fn rename_noreplace(
    _source_parent: &OwnedFd,
    _source_name: &OsStr,
    _destination_parent: &OwnedFd,
    _destination_name: &OsStr,
) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(unix)]
fn ensure_same_volume(
    source: &ResolvedSource,
    destination_parent: &AnchoredDirectory,
    destination: &Path,
) -> Result<(), WorkspaceFileOperationError> {
    let destination_metadata = fstat(&destination_parent.fd).map_err(|error| {
        map_io_error(
            WorkspaceFileOperationStage::ResolveParent,
            destination_parent.path.clone(),
            errno_to_io_error(error),
        )
    })?;
    if source.identity.device != destination_metadata.st_dev as u64 {
        return Err(WorkspaceFileOperationError::CrossVolume {
            source_path: source.path.clone(),
            destination: destination.to_path_buf(),
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn ensure_same_volume(
    _source: &ResolvedSource,
    _destination_parent: &AnchoredDirectory,
    _destination: &Path,
) -> Result<(), WorkspaceFileOperationError> {
    Ok(())
}

fn errno_to_io_error(error: rustix::io::Errno) -> io::Error {
    io::Error::from_raw_os_error(error.raw_os_error())
}

fn map_rename_error(
    stage: WorkspaceFileOperationStage,
    source: &Path,
    destination: &Path,
    error: io::Error,
) -> WorkspaceFileOperationError {
    if error.kind() == io::ErrorKind::CrossesDevices {
        WorkspaceFileOperationError::CrossVolume {
            source_path: source.to_path_buf(),
            destination: destination.to_path_buf(),
        }
    } else {
        map_io_error(stage, destination.to_path_buf(), error)
    }
}

fn map_io_error(
    stage: WorkspaceFileOperationStage,
    path: PathBuf,
    error: io::Error,
) -> WorkspaceFileOperationError {
    match error.kind() {
        io::ErrorKind::AlreadyExists => WorkspaceFileOperationError::TargetAlreadyExists { path },
        io::ErrorKind::PermissionDenied => {
            WorkspaceFileOperationError::PermissionDenied { stage, path }
        }
        _ => WorkspaceFileOperationError::Io {
            stage,
            path,
            kind: error.kind(),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct ScratchWorkspace {
        path: PathBuf,
    }

    impl ScratchWorkspace {
        fn create(label: &str) -> Result<Self, Box<dyn Error>> {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "umark-file-operations-{}-{label}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        fn root(&self) -> Result<WorkspaceRoot, WorkspaceFileOperationError> {
            WorkspaceRoot::from_path_blocking(&self.path).map_err(|error| {
                WorkspaceFileOperationError::Io {
                    stage: WorkspaceFileOperationStage::ResolveParent,
                    path: self.path.clone(),
                    kind: match error {
                        crate::WorkspaceError::RootNotFound { .. } => io::ErrorKind::NotFound,
                        crate::WorkspaceError::PermissionDenied { kind, .. }
                        | crate::WorkspaceError::CanonicalizeFailed { kind, .. } => kind,
                        _ => io::ErrorKind::InvalidInput,
                    },
                }
            })
        }
    }

    impl Drop for ScratchWorkspace {
        fn drop(&mut self) {
            let _result = fs::remove_dir_all(&self.path);
        }
    }

    fn authorize_directory(
        root: &WorkspaceRoot,
        path: &Path,
    ) -> Result<WorkspaceDirectoryAuthorization, WorkspaceFileOperationError> {
        WorkspaceDirectoryPreflightJob::new(root.clone(), path).run()
    }

    fn authorize_source(
        root: &WorkspaceRoot,
        path: &Path,
    ) -> Result<WorkspaceSourceAuthorization, WorkspaceFileOperationError> {
        WorkspaceSourcePreflightJob::new(root.clone(), path).run()
    }

    fn run_new_markdown(
        root: &WorkspaceRoot,
        parent: &Path,
        requested_name: Option<OsString>,
    ) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
        WorkspaceFileOperationJob::new_markdown_file(
            authorize_directory(root, parent)?,
            requested_name,
        )
        .run()
    }

    fn run_new_folder(
        root: &WorkspaceRoot,
        parent: &Path,
        name: impl Into<OsString>,
    ) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
        WorkspaceFileOperationJob::new_folder(authorize_directory(root, parent)?, name).run()
    }

    fn run_rename(
        root: &WorkspaceRoot,
        source: &Path,
        new_name: impl Into<OsString>,
    ) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
        WorkspaceFileOperationJob::rename(authorize_source(root, source)?, new_name).run()
    }

    fn run_move(
        root: &WorkspaceRoot,
        source: &Path,
        destination: &Path,
    ) -> Result<WorkspaceFileOperationOutcome, WorkspaceFileOperationError> {
        WorkspaceFileOperationJob::move_to_directory(
            authorize_source(root, source)?,
            authorize_directory(root, destination)?,
        )?
        .run()
    }

    #[test]
    fn creates_requested_and_collision_safe_default_markdown_files() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("new-file")?;
        let root = scratch.root()?;
        let requested = run_new_markdown(&root, &scratch.path, Some(OsString::from("中文 😀")))?;
        let canonical_parent = fs::canonicalize(&scratch.path)?;
        assert_eq!(requested.destination(), canonical_parent.join("中文 😀.md"));
        assert_eq!(
            requested.commit_state(),
            WorkspaceFileOperationCommitState::PathVerified
        );
        let requested_identity = requested.destination_identity().ok_or_else(|| {
            io::Error::other("verified creation omitted its destination identity")
        })?;
        let requested_metadata = fs::symlink_metadata(requested.destination())?;
        assert_eq!(requested_identity.device(), requested_metadata.dev());
        assert_eq!(requested_identity.inode(), requested_metadata.ino());
        assert_eq!(requested_identity.kind(), WorkspacePathKind::RegularFile);
        assert_eq!(fs::read(requested.destination())?, b"");

        fs::write(scratch.path.join("Untitled.md"), "existing")?;
        let generated = run_new_markdown(&root, &scratch.path, None)?;
        assert_eq!(
            generated.destination(),
            canonical_parent.join("Untitled 2.md")
        );
        assert_eq!(fs::read(scratch.path.join("Untitled.md"))?, b"existing");
        Ok(())
    }

    #[test]
    fn concurrent_default_names_use_atomic_create_new() -> Result<(), Box<dyn Error>> {
        use std::collections::HashSet;
        use std::sync::{Arc, Barrier};
        use std::thread;

        let scratch = ScratchWorkspace::create("atomic-default")?;
        let root = scratch.root()?;
        let barrier = Arc::new(Barrier::new(5));
        let mut workers = Vec::new();
        let authorization = authorize_directory(&root, &scratch.path)?;
        for _ in 0..4 {
            let worker_authorization = authorization.clone();
            let worker_barrier = Arc::clone(&barrier);
            workers.push(thread::spawn(move || {
                worker_barrier.wait();
                WorkspaceFileOperationJob::new_markdown_file(worker_authorization, None).run()
            }));
        }
        barrier.wait();
        let mut destinations = HashSet::new();
        for worker in workers {
            let outcome = worker
                .join()
                .map_err(|_| io::Error::other("default-name worker panicked"))??;
            assert!(destinations.insert(outcome.destination().to_path_buf()));
        }
        assert_eq!(destinations.len(), 4);
        assert!(destinations.contains(&fs::canonicalize(&scratch.path)?.join("Untitled.md")));
        assert!(destinations.contains(&fs::canonicalize(&scratch.path)?.join("Untitled 4.md")));
        Ok(())
    }

    #[test]
    fn rejects_invalid_names_extensions_and_existing_targets_without_overwrite()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("invalid-name")?;
        let root = scratch.root()?;
        for name in ["", ".", "..", "a/b", "a/"] {
            assert!(run_new_folder(&root, &scratch.path, name).is_err());
        }
        assert!(matches!(
            run_new_markdown(&root, &scratch.path, Some(OsString::from("note.txt")),),
            Err(WorkspaceFileOperationError::InvalidName {
                reason: WorkspaceEntryNameErrorKind::UnsupportedMarkdownExtension,
                ..
            })
        ));
        let path = scratch.path.join("kept.md");
        fs::write(&path, "keep me")?;
        assert!(matches!(
            run_new_markdown(&root, &scratch.path, Some(OsString::from("kept.md")),),
            Err(WorkspaceFileOperationError::TargetAlreadyExists { .. })
        ));
        assert_eq!(fs::read_to_string(path)?, "keep me");
        Ok(())
    }

    #[test]
    fn creates_folder_without_readme_or_recursive_parents() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("new-folder")?;
        let root = scratch.root()?;
        let outcome = run_new_folder(&root, &scratch.path, "docs")?;
        assert!(outcome.is_directory());
        assert!(outcome.destination().is_dir());
        assert!(!outcome.destination().join("README.md").exists());
        assert!(matches!(
            run_new_folder(&root, &scratch.path, "docs"),
            Err(WorkspaceFileOperationError::TargetAlreadyExists { .. })
        ));
        assert!(
            fs::read_dir(&scratch.path)?.all(|entry| entry.is_ok_and(|entry| {
                !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".umark-folder-stage-")
            })),
            "an already-existing destination must be rejected before staging"
        );
        assert!(run_new_folder(&root, &scratch.path.join("missing"), "child").is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn committed_folder_identity_requires_a_nofollow_directory_handle() -> Result<(), Box<dyn Error>>
    {
        use std::os::unix::fs::symlink;

        let scratch = ScratchWorkspace::create("folder-leaf-identity")?;
        let root = scratch.root()?;
        let parent =
            open_canonical_workspace_root(&root, WorkspaceFileOperationStage::CreateFolder)?;
        fs::create_dir(scratch.path.join("directory"))?;
        fs::write(scratch.path.join("file"), b"not a directory")?;
        symlink(scratch.path.join("directory"), scratch.path.join("link"))?;

        assert!(opened_directory_identity_at(&parent, OsStr::new("directory")).is_some());
        assert!(opened_directory_identity_at(&parent, OsStr::new("file")).is_none());
        assert!(opened_directory_identity_at(&parent, OsStr::new("link")).is_none());
        Ok(())
    }

    #[test]
    fn renames_files_and_directories_without_rewriting_content() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("rename")?;
        let root = scratch.root()?;
        let file = scratch.path.join("old.md");
        let original = b"[relative](./other.md)\n";
        fs::write(&file, original)?;
        let renamed = run_rename(&root, &file, "new.md")?;
        assert_eq!(
            renamed.commit_state(),
            WorkspaceFileOperationCommitState::PathVerified
        );
        let canonical_source = fs::canonicalize(&scratch.path)?.join("old.md");
        assert_eq!(renamed.source(), Some(canonical_source.as_path()));
        assert_eq!(fs::read(renamed.destination())?, original);
        assert!(!file.exists());

        let directory = scratch.path.join("folder");
        fs::create_dir(&directory)?;
        fs::write(directory.join("child.md"), "child")?;
        let renamed_directory = run_rename(&root, &directory, "renamed")?;
        assert!(renamed_directory.is_directory());
        assert_eq!(
            fs::read_to_string(renamed_directory.destination().join("child.md"))?,
            "child"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlink_source_identity_remains_nofollow_and_commit_verifies() -> Result<(), Box<dyn Error>>
    {
        use std::os::unix::fs::symlink;

        let scratch = ScratchWorkspace::create("symlink-source-kind")?;
        let root = scratch.root()?;
        let target = scratch.path.join("target.md");
        let source = scratch.path.join("alias.md");
        fs::write(&target, "target")?;
        symlink(&target, &source)?;

        let prepared = resolve_workspace_source(&root, &source)?;
        assert_eq!(prepared.identity.kind(), WorkspacePathKind::SymbolicLink);
        assert!(!prepared.is_directory);
        let authorization = WorkspaceSourcePreflightJob::new(root, &source).run()?;
        let outcome = WorkspaceFileOperationJob::rename(authorization, "renamed-alias.md").run()?;
        assert_eq!(
            outcome.commit_state(),
            WorkspaceFileOperationCommitState::PathVerified
        );
        assert_eq!(
            fs::read_link(outcome.destination())?,
            target,
            "renaming the symlink must not follow or rewrite its target"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn source_authorization_rejects_same_kind_replacement_before_rename()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("authorized-source-replacement")?;
        let root = scratch.root()?;
        let source = scratch.path.join("note.md");
        let displaced = scratch.path.join("original.md");
        let destination = scratch.path.join("renamed.md");
        fs::write(&source, "original")?;
        let authorization = WorkspaceSourcePreflightJob::new(root, &source).run()?;
        let authorized_path = authorization.path().to_path_buf();

        fs::rename(&source, &displaced)?;
        fs::write(&source, "same-kind replacement")?;
        let result = WorkspaceFileOperationJob::rename(authorization, "renamed.md").run();

        assert!(matches!(
            result,
            Err(WorkspaceFileOperationError::AuthorizationChanged {
                stage: WorkspaceFileOperationStage::Rename,
                ref path,
                observed: Some(_),
                ..
            }) if path == &authorized_path
        ));
        assert_eq!(fs::read_to_string(&source)?, "same-kind replacement");
        assert_eq!(fs::read_to_string(displaced)?, "original");
        assert!(!destination.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn directory_authorization_rejects_same_kind_parent_replacement_before_create()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("authorized-parent-replacement")?;
        let root = scratch.root()?;
        let parent = scratch.path.join("parent");
        let displaced = scratch.path.join("parent-original");
        fs::create_dir(&parent)?;
        let authorization = WorkspaceDirectoryPreflightJob::new(root, &parent).run()?;
        let authorized_path = authorization.path().to_path_buf();

        fs::rename(&parent, &displaced)?;
        fs::create_dir(&parent)?;
        let result = WorkspaceFileOperationJob::new_folder(authorization, "child").run();

        assert!(matches!(
            result,
            Err(WorkspaceFileOperationError::AuthorizationChanged {
                stage: WorkspaceFileOperationStage::CreateFolder,
                ref path,
                observed: Some(_),
                ..
            }) if path == &authorized_path
        ));
        assert!(!parent.join("child").exists());
        assert!(!displaced.join("child").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn destination_authorization_rejects_same_kind_replacement_before_move()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("authorized-move-destination-replacement")?;
        let root = scratch.root()?;
        let source = scratch.path.join("note.md");
        let destination = scratch.path.join("destination");
        let displaced = scratch.path.join("destination-original");
        fs::write(&source, "source")?;
        fs::create_dir(&destination)?;
        let source_authorization = WorkspaceSourcePreflightJob::new(root.clone(), &source).run()?;
        let destination_authorization =
            WorkspaceDirectoryPreflightJob::new(root, &destination).run()?;
        let authorized_destination = destination_authorization.path().to_path_buf();

        fs::rename(&destination, &displaced)?;
        fs::create_dir(&destination)?;
        let result = WorkspaceFileOperationJob::move_to_directory(
            source_authorization,
            destination_authorization,
        )?
        .run();

        assert!(matches!(
            result,
            Err(WorkspaceFileOperationError::AuthorizationChanged {
                stage: WorkspaceFileOperationStage::Move,
                ref path,
                observed: Some(_),
                ..
            }) if path == &authorized_destination
        ));
        assert_eq!(fs::read_to_string(source)?, "source");
        assert!(!destination.join("note.md").exists());
        assert!(!displaced.join("note.md").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn trash_preflight_captures_regular_file_and_symlink_without_following()
    -> Result<(), Box<dyn Error>> {
        use std::os::unix::fs::symlink;

        let scratch = ScratchWorkspace::create("trash-entry-kinds")?;
        let root = scratch.root()?;
        let file = scratch.path.join("note.md");
        let link = scratch.path.join("alias.md");
        fs::write(&file, "target")?;
        symlink(&file, &link)?;

        assert_eq!(
            prepare_workspace_trash_identity(&root, &file, &file)?.kind(),
            WorkspacePathKind::RegularFile
        );
        assert_eq!(
            prepare_workspace_trash_identity(&root, &link, &link)?.kind(),
            WorkspacePathKind::SymbolicLink
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn trash_preflight_rejects_replaced_workspace_display_symlink() -> Result<(), Box<dyn Error>> {
        use std::os::unix::fs::symlink;

        let scratch = ScratchWorkspace::create("trash-replaced-root-link")?;
        let selected = scratch.path.join("selected-workspace");
        let original = scratch.path.join("original-workspace");
        let replacement = scratch.path.join("replacement-workspace");
        fs::create_dir(&original)?;
        fs::create_dir(&replacement)?;
        symlink(&original, &selected)?;
        let root = WorkspaceRoot::from_path_blocking(&selected)?;

        fs::remove_file(&selected)?;
        symlink(&replacement, &selected)?;

        let result = prepare_workspace_trash_identity(&root, &selected, root.canonical_path());
        assert!(matches!(
            result,
            Err(WorkspaceFileOperationError::TrashTargetChanged { ref path })
                if path == &selected
        ));
        assert!(original.is_dir());
        assert!(replacement.is_dir());
        assert!(selected.is_symlink());
        Ok(())
    }

    #[test]
    fn rename_and_move_reject_collisions_without_changing_either_entry()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("collision")?;
        let root = scratch.root()?;
        let source = scratch.path.join("source.md");
        let existing = scratch.path.join("existing.md");
        fs::write(&source, "source")?;
        fs::write(&existing, "existing")?;
        assert!(matches!(
            run_rename(&root, &source, "existing.md"),
            Err(WorkspaceFileOperationError::TargetAlreadyExists { .. })
        ));

        let destination = scratch.path.join("destination");
        fs::create_dir(&destination)?;
        fs::write(destination.join("source.md"), "destination")?;
        assert!(matches!(
            run_move(&root, &source, &destination),
            Err(WorkspaceFileOperationError::TargetAlreadyExists { .. })
        ));
        assert_eq!(fs::read_to_string(source)?, "source");
        assert_eq!(
            fs::read_to_string(destination.join("source.md"))?,
            "destination"
        );
        Ok(())
    }

    #[test]
    fn concurrent_renames_atomically_refuse_to_replace_the_winner() -> Result<(), Box<dyn Error>> {
        use std::sync::{Arc, Barrier};
        use std::thread;

        let scratch = ScratchWorkspace::create("atomic-noreplace")?;
        let root = scratch.root()?;
        let first_source = scratch.path.join("first.md");
        let second_source = scratch.path.join("second.md");
        fs::write(&first_source, "first")?;
        fs::write(&second_source, "second")?;
        let first_authorization = authorize_source(&root, &first_source)?;
        let second_authorization = authorize_source(&root, &second_source)?;
        let barrier = Arc::new(Barrier::new(3));

        let first_barrier = Arc::clone(&barrier);
        let first = thread::spawn(move || {
            first_barrier.wait();
            WorkspaceFileOperationJob::rename(first_authorization, "winner.md").run()
        });
        let second_barrier = Arc::clone(&barrier);
        let second = thread::spawn(move || {
            second_barrier.wait();
            WorkspaceFileOperationJob::rename(second_authorization, "winner.md").run()
        });
        barrier.wait();

        let first_result = first
            .join()
            .map_err(|_| io::Error::other("first rename worker panicked"))?;
        let second_result = second
            .join()
            .map_err(|_| io::Error::other("second rename worker panicked"))?;
        let success_count = usize::from(first_result.is_ok()) + usize::from(second_result.is_ok());
        let collision_count = usize::from(matches!(
            first_result,
            Err(WorkspaceFileOperationError::TargetAlreadyExists { .. })
        )) + usize::from(matches!(
            second_result,
            Err(WorkspaceFileOperationError::TargetAlreadyExists { .. })
        ));
        assert_eq!(success_count, 1);
        assert_eq!(collision_count, 1);
        let winner = fs::read_to_string(scratch.path.join("winner.md"))?;
        assert!(winner == "first" || winner == "second");
        assert_eq!(
            usize::from(scratch.path.join("first.md").exists())
                + usize::from(scratch.path.join("second.md").exists()),
            1
        );
        Ok(())
    }

    #[test]
    fn moves_files_and_directories_and_rejects_self_child_moves() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("move")?;
        let root = scratch.root()?;
        let destination = scratch.path.join("destination");
        fs::create_dir(&destination)?;
        let file = scratch.path.join("note.md");
        fs::write(&file, "ten megabytes are not copied by this operation")?;
        let moved = run_move(&root, &file, &destination)?;
        assert_eq!(
            fs::read_to_string(moved.destination())?,
            "ten megabytes are not copied by this operation"
        );

        let directory = scratch.path.join("tree");
        let child = directory.join("child");
        fs::create_dir_all(&child)?;
        fs::write(directory.join("link.md"), "[x](../x.md)")?;
        assert!(matches!(
            run_move(&root, &directory, &child),
            Err(WorkspaceFileOperationError::MoveIntoOwnDescendant { .. })
        ));
        assert!(directory.exists());

        let moved_directory = run_move(&root, &directory, &destination)?;
        assert_eq!(
            fs::read_to_string(moved_directory.destination().join("link.md"))?,
            "[x](../x.md)"
        );
        Ok(())
    }

    #[test]
    fn rejects_parents_and_sources_that_escape_through_paths_or_symlinks()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("containment")?;
        let outside = ScratchWorkspace::create("outside")?;
        let root = scratch.root()?;
        assert!(matches!(
            run_new_folder(&root, &outside.path, "bad"),
            Err(WorkspaceFileOperationError::OutsideWorkspace { .. })
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let link = scratch.path.join("outside-link");
            symlink(&outside.path, &link)?;
            assert!(matches!(
                run_new_folder(&root, &link, "bad"),
                Err(WorkspaceFileOperationError::OutsideWorkspace { .. })
            ));
        }
        Ok(())
    }

    #[test]
    fn move_job_rejects_authorizations_from_different_workspace_roots() -> Result<(), Box<dyn Error>>
    {
        let source_workspace = ScratchWorkspace::create("cross-root-source")?;
        let destination_workspace = ScratchWorkspace::create("cross-root-destination")?;
        let source_root = source_workspace.root()?;
        let destination_root = destination_workspace.root()?;
        let source = source_workspace.path.join("note.md");
        fs::write(&source, "source")?;

        let source_authorization = authorize_source(&source_root, &source)?;
        let destination_authorization =
            authorize_directory(&destination_root, &destination_workspace.path)?;
        let result = WorkspaceFileOperationJob::move_to_directory(
            source_authorization,
            destination_authorization,
        );

        assert!(matches!(
            result,
            Err(WorkspaceFileOperationError::AuthorizationRootMismatch {
                source_root: ref actual_source_root,
                destination_root: ref actual_destination_root,
            }) if actual_source_root == source_root.canonical_path()
                && actual_destination_root == destination_root.canonical_path()
        ));
        assert_eq!(fs::read_to_string(source)?, "source");
        assert!(!destination_workspace.path.join("note.md").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_real_directory_replacement_of_the_workspace_root() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("replaced-root")?;
        let root_path = scratch.path.join("workspace");
        let displaced_root = scratch.path.join("workspace-displaced");
        fs::create_dir(&root_path)?;
        let root = WorkspaceRoot::from_path_blocking(&root_path)?;
        let authorization = authorize_directory(&root, &root_path)?;

        fs::rename(&root_path, &displaced_root)?;
        fs::create_dir(&root_path)?;
        let result = WorkspaceFileOperationJob::new_folder(authorization, "must-not-create").run();

        assert!(matches!(
            result,
            Err(WorkspaceFileOperationError::WorkspaceRootChanged { .. })
        ));
        assert!(!root_path.join("must-not-create").exists());
        assert!(!displaced_root.join("must-not-create").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_symlink_replacement_of_a_canonical_root_ancestor() -> Result<(), Box<dyn Error>> {
        use std::os::unix::fs::symlink;

        let scratch = ScratchWorkspace::create("root-ancestor-swap")?;
        let outside = ScratchWorkspace::create("root-ancestor-outside")?;
        let ancestor = scratch.path.join("ancestor");
        let workspace_path = ancestor.join("workspace");
        fs::create_dir_all(&workspace_path)?;
        fs::create_dir(outside.path.join("workspace"))?;
        let root = WorkspaceRoot::from_path_blocking(&workspace_path)?;
        let authorization = authorize_directory(&root, &workspace_path)?;

        let displaced_ancestor = scratch.path.join("ancestor-displaced");
        fs::rename(&ancestor, &displaced_ancestor)?;
        symlink(&outside.path, &ancestor)?;
        let result = WorkspaceFileOperationJob::new_folder(authorization, "must-not-escape").run();

        assert!(matches!(
            result,
            Err(WorkspaceFileOperationError::WorkspaceRootChanged { .. })
        ));
        assert!(!outside.path.join("workspace/must-not-escape").exists());
        assert!(
            !displaced_ancestor
                .join("workspace/must-not-escape")
                .exists()
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn classifies_missing_or_non_directory_root_ancestors_as_root_changes()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("root-ancestor-type-change")?;

        let missing_ancestor = scratch.path.join("missing-ancestor");
        let missing_workspace = missing_ancestor.join("workspace");
        fs::create_dir_all(&missing_workspace)?;
        let missing_root = WorkspaceRoot::from_path_blocking(&missing_workspace)?;
        let missing_authorization = authorize_directory(&missing_root, &missing_workspace)?;
        let displaced_missing = scratch.path.join("missing-displaced");
        fs::rename(&missing_ancestor, &displaced_missing)?;
        assert!(matches!(
            WorkspaceFileOperationJob::new_folder(missing_authorization, "must-not-create").run(),
            Err(WorkspaceFileOperationError::WorkspaceRootChanged { .. })
        ));
        assert!(!displaced_missing.join("workspace/must-not-create").exists());

        let file_ancestor = scratch.path.join("file-ancestor");
        let file_workspace = file_ancestor.join("workspace");
        fs::create_dir_all(&file_workspace)?;
        let file_root = WorkspaceRoot::from_path_blocking(&file_workspace)?;
        let file_authorization = authorize_directory(&file_root, &file_workspace)?;
        let displaced_file = scratch.path.join("file-displaced");
        fs::rename(&file_ancestor, &displaced_file)?;
        fs::write(&file_ancestor, b"not a directory")?;
        assert!(matches!(
            WorkspaceFileOperationJob::new_folder(file_authorization, "must-not-create").run(),
            Err(WorkspaceFileOperationError::WorkspaceRootChanged { .. })
        ));
        assert!(!displaced_file.join("workspace/must-not-create").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn upgrades_mid_job_lookup_and_mutation_errors_when_root_trust_is_lost()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("mid-job-root-loss")?;

        let lookup_path = scratch.path.join("lookup-root");
        fs::create_dir(&lookup_path)?;
        let lookup_root = WorkspaceRoot::from_path_blocking(&lookup_path)?;
        fs::rename(&lookup_path, scratch.path.join("lookup-displaced"))?;
        fs::create_dir(&lookup_path)?;
        let lookup_error = WorkspaceFileOperationError::SourceNotFound {
            path: lookup_path.join("missing.md"),
        };
        assert!(matches!(
            finalize_job_result(
                &lookup_root,
                WorkspaceFileOperationStage::ResolveSource,
                Err(lookup_error),
            ),
            Err(WorkspaceFileOperationError::WorkspaceRootChanged { .. })
        ));

        let mutation_path = scratch.path.join("mutation-root");
        fs::create_dir(&mutation_path)?;
        let mutation_root = WorkspaceRoot::from_path_blocking(&mutation_path)?;
        fs::rename(&mutation_path, scratch.path.join("mutation-displaced"))?;
        fs::create_dir(&mutation_path)?;
        let mutation_error = WorkspaceFileOperationError::Io {
            stage: WorkspaceFileOperationStage::Rename,
            path: mutation_path.join("note.md"),
            kind: io::ErrorKind::Other,
        };
        assert!(matches!(
            finalize_job_result(
                &mutation_root,
                WorkspaceFileOperationStage::Rename,
                Err(mutation_error),
            ),
            Err(WorkspaceFileOperationError::WorkspaceRootChanged { .. })
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn trash_preflight_prioritizes_root_loss_after_matching_leaf_observation()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("trash-matching-root-loss")?;
        let root_path = scratch.path.join("workspace");
        fs::create_dir(&root_path)?;
        let source = root_path.join("note.md");
        fs::write(&source, "original")?;
        let root = WorkspaceRoot::from_path_blocking(&root_path)?;
        let observed = workspace_identity_from_std_metadata(&fs::symlink_metadata(&source)?);

        fs::rename(&root_path, scratch.path.join("workspace-displaced"))?;
        fs::create_dir(&root_path)?;

        assert!(matches!(
            finalize_workspace_trash_observation(&root, &source, observed, observed),
            Err(WorkspaceFileOperationError::WorkspaceRootChanged { .. })
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn trash_preflight_prioritizes_root_loss_over_leaf_mismatch() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("trash-mismatch-root-loss")?;
        let root_path = scratch.path.join("workspace");
        fs::create_dir(&root_path)?;
        let source = root_path.join("note.md");
        fs::write(&source, "original")?;
        let root = WorkspaceRoot::from_path_blocking(&root_path)?;
        let expected = workspace_identity_from_std_metadata(&fs::symlink_metadata(&source)?);

        fs::rename(&root_path, scratch.path.join("workspace-displaced"))?;
        fs::create_dir(&root_path)?;
        let replacement = root_path.join("replacement.md");
        fs::write(&replacement, "replacement")?;
        let observed = workspace_identity_from_std_metadata(&fs::symlink_metadata(replacement)?);

        assert_ne!(observed, expected);
        assert!(matches!(
            finalize_workspace_trash_observation(&root, &source, expected, observed),
            Err(WorkspaceFileOperationError::WorkspaceRootChanged { .. })
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn stable_parent_handle_never_follows_a_replaced_ancestor_and_reports_path_changed()
    -> Result<(), Box<dyn Error>> {
        use std::os::unix::fs::symlink;

        let scratch = ScratchWorkspace::create("stable-parent")?;
        let outside = ScratchWorkspace::create("stable-parent-outside")?;
        let ancestor = scratch.path.join("ancestor");
        let parent_path = ancestor.join("notes");
        fs::create_dir_all(&parent_path)?;
        fs::create_dir(outside.path.join("notes"))?;
        let root = scratch.root()?;
        let anchored_parent = resolve_workspace_directory(
            &root,
            &parent_path,
            WorkspaceFileOperationStage::ResolveParent,
        )?;

        let displaced_ancestor = scratch.path.join("ancestor-displaced");
        fs::rename(&ancestor, &displaced_ancestor)?;
        symlink(&outside.path, &ancestor)?;
        let outcome = create_markdown_file_in_directory(
            &root,
            &anchored_parent,
            Some(OsStr::new("safe.md")),
        )?;

        assert_eq!(
            outcome.commit_state(),
            WorkspaceFileOperationCommitState::PathChanged
        );
        assert_eq!(fs::read(displaced_ancestor.join("notes/safe.md"))?, b"");
        assert!(!outside.path.join("notes/safe.md").exists());
        assert!(!outcome.destination().exists());

        mkdirat(
            &anchored_parent.fd,
            b"safe-folder".as_slice(),
            Mode::from_raw_mode(0o777),
        )
        .map_err(errno_to_io_error)?;
        let folder_identity = physical_identity_at(&anchored_parent.fd, OsStr::new("safe-folder"))
            .map_err(errno_to_io_error)?;
        assert_eq!(
            verify_committed_destination(
                &root,
                &anchored_parent,
                OsStr::new("safe-folder"),
                Some(folder_identity),
            ),
            WorkspaceFileOperationCommitState::PathChanged
        );
        assert!(displaced_ancestor.join("notes/safe-folder").is_dir());
        assert!(!outside.path.join("notes/safe-folder").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn stable_handles_keep_rename_and_move_out_of_replaced_ancestors() -> Result<(), Box<dyn Error>>
    {
        use std::os::unix::fs::symlink;

        let scratch = ScratchWorkspace::create("stable-rename-move")?;
        let outside = ScratchWorkspace::create("stable-rename-move-outside")?;
        let root = scratch.root()?;

        let source_parent_path = scratch.path.join("source-parent");
        fs::create_dir(&source_parent_path)?;
        let source_path = source_parent_path.join("note.md");
        fs::write(&source_path, "inside")?;
        let outside_source_parent = outside.path.join("source-parent");
        fs::create_dir(&outside_source_parent)?;
        fs::write(outside_source_parent.join("note.md"), "outside")?;
        let resolved_rename = resolve_workspace_source(&root, &source_path)?;

        let displaced_source_parent = scratch.path.join("source-parent-displaced");
        fs::rename(&source_parent_path, &displaced_source_parent)?;
        symlink(&outside_source_parent, &source_parent_path)?;
        let renamed_destination = source_parent_path.join("renamed.md");
        move_without_overwrite(
            WorkspaceFileOperationStage::Rename,
            &resolved_rename,
            &resolved_rename.parent,
            OsStr::new("renamed.md"),
            &renamed_destination,
        )?;
        assert_eq!(
            verify_committed_move(
                &root,
                &resolved_rename.parent,
                &resolved_rename.parent,
                OsStr::new("renamed.md"),
                resolved_rename.identity,
            ),
            WorkspaceFileOperationCommitState::PathChanged
        );
        assert_eq!(
            fs::read_to_string(displaced_source_parent.join("renamed.md"))?,
            "inside"
        );
        assert_eq!(
            fs::read_to_string(outside_source_parent.join("note.md"))?,
            "outside"
        );
        assert!(!outside_source_parent.join("renamed.md").exists());

        let move_source_path = scratch.path.join("move.md");
        fs::write(&move_source_path, "move inside")?;
        let destination_path = scratch.path.join("destination");
        fs::create_dir(&destination_path)?;
        let outside_destination = outside.path.join("destination");
        fs::create_dir(&outside_destination)?;
        let resolved_move = resolve_workspace_source(&root, &move_source_path)?;
        let anchored_destination = resolve_workspace_directory(
            &root,
            &destination_path,
            WorkspaceFileOperationStage::ResolveParent,
        )?;

        let displaced_destination = scratch.path.join("destination-displaced");
        fs::rename(&destination_path, &displaced_destination)?;
        symlink(&outside_destination, &destination_path)?;
        let moved_destination = destination_path.join("move.md");
        move_without_overwrite(
            WorkspaceFileOperationStage::Move,
            &resolved_move,
            &anchored_destination,
            &resolved_move.name,
            &moved_destination,
        )?;
        assert_eq!(
            verify_committed_move(
                &root,
                &resolved_move.parent,
                &anchored_destination,
                &resolved_move.name,
                resolved_move.identity,
            ),
            WorkspaceFileOperationCommitState::PathChanged
        );
        assert_eq!(
            fs::read_to_string(displaced_destination.join("move.md"))?,
            "move inside"
        );
        assert!(!outside_destination.join("move.md").exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_filename_validation_is_lossless_and_does_not_panic() {
        use std::os::unix::ffi::OsStringExt;

        let source_name = OsString::from_vec(vec![b'n', 0x80, b'.', b'm', b'd']);
        assert_eq!(validate_workspace_entry_name(&source_name), Ok(()));
        assert_eq!(normalized_markdown_name(&source_name), Ok(source_name));
    }

    #[test]
    #[ignore = "run through scripts/run-stability-soak.sh"]
    fn rename_and_move_temporary_file_soak() -> Result<(), Box<dyn Error>> {
        let seed = std::env::var("UMARK_SOAK_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x554d_4152_4b14_0003);
        let scratch = ScratchWorkspace::create("rename-move-soak")?;
        let root = scratch.root()?;
        let destination = scratch.path.join("destination");
        fs::create_dir(&destination)?;
        for cycle in 0..100 {
            let source = scratch.path.join(format!("source-{cycle}.md"));
            let renamed_name = format!("renamed-{cycle}-中文-😀.md");
            let payload = format!("seed={seed} cycle={cycle}\r\n");
            fs::write(&source, &payload)?;
            let renamed = run_rename(&root, &source, &renamed_name)?;
            assert_eq!(
                renamed.commit_state(),
                WorkspaceFileOperationCommitState::PathVerified
            );
            let moved = run_move(&root, renamed.destination(), &destination)?;
            assert_eq!(
                moved.commit_state(),
                WorkspaceFileOperationCommitState::PathVerified
            );
            assert_eq!(fs::read_to_string(moved.destination())?, payload);
        }
        eprintln!("FileOperationSoakF1 seed={seed} rename=100 move=100");
        Ok(())
    }

    #[test]
    fn jobs_are_send_and_static() {
        fn assert_send_static<T: Send + 'static>() {}
        assert_send_static::<WorkspaceDirectoryPreflightJob>();
        assert_send_static::<WorkspaceSourcePreflightJob>();
        assert_send_static::<WorkspaceDirectoryAuthorization>();
        assert_send_static::<WorkspaceSourceAuthorization>();
        assert_send_static::<WorkspaceFileOperationJob>();
        assert_send_static::<WorkspaceFileOperationOutcome>();
    }

    #[test]
    fn ten_mebibyte_move_preserves_exact_bytes_without_copying_or_rewriting()
    -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("large-move")?;
        let root = scratch.root()?;
        let source = scratch.path.join("large.md");
        let bytes = vec![b'x'; 10 * 1024 * 1024];
        fs::write(&source, &bytes)?;
        let destination = scratch.path.join("archive");
        fs::create_dir(&destination)?;
        let outcome = run_move(&root, &source, &destination)?;
        assert_eq!(
            fs::metadata(outcome.destination())?.len(),
            bytes.len() as u64
        );
        assert_eq!(fs::read(outcome.destination())?, bytes);
        Ok(())
    }

    #[test]
    fn same_path_operations_are_rejected_without_mutation() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("same")?;
        let root = scratch.root()?;
        let file = scratch.path.join("note.md");
        fs::write(&file, "unchanged")?;
        assert!(matches!(
            run_rename(&root, &file, "note.md"),
            Err(WorkspaceFileOperationError::NoChange { .. })
        ));
        assert!(matches!(
            run_move(&root, &file, &scratch.path),
            Err(WorkspaceFileOperationError::NoChange { .. })
        ));
        assert_eq!(fs::read_to_string(file)?, "unchanged");
        Ok(())
    }

    #[test]
    fn source_lookup_does_not_accept_missing_entry() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchWorkspace::create("missing-source")?;
        let root = scratch.root()?;
        assert!(matches!(
            run_rename(&root, &scratch.path.join("missing.md"), "renamed.md"),
            Err(WorkspaceFileOperationError::SourceNotFound { .. })
        ));
        Ok(())
    }

    fn _assert_paths_are_borrowable(outcome: &WorkspaceFileOperationOutcome) {
        let _: Option<&Path> = outcome.source();
        let _: &Path = outcome.destination();
        let _: WorkspaceFileOperationCommitState = outcome.commit_state();
    }
}
