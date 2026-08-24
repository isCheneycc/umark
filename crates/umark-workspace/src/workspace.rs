use std::fmt;
use std::fs;
use std::io;
use std::num::NonZeroU64;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;

use crate::file_tree::{ScanOptions, WorkspaceTree, scan_workspace};

/// The operation that produced a workspace error or diagnostic.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WorkspaceStage {
    /// Resolving the selected workspace root.
    RootCanonicalization,
    /// Inspecting the selected workspace root.
    RootMetadata,
    /// Walking workspace directory entries.
    ScanWalk,
    /// Validating the constructed tree.
    TreeValidation,
    /// Allocating a process-local identity.
    IdentityAllocation,
    /// Decoding persisted JSON.
    RestoreDecode,
    /// Encoding persisted JSON.
    RestoreEncode,
    /// Validating persisted state.
    RestoreValidation,
    /// Updating the tab model.
    TabModel,
}

impl fmt::Display for WorkspaceStage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::RootCanonicalization => "root canonicalization",
            Self::RootMetadata => "root metadata",
            Self::ScanWalk => "workspace scan",
            Self::TreeValidation => "tree validation",
            Self::IdentityAllocation => "identity allocation",
            Self::RestoreDecode => "restore decode",
            Self::RestoreEncode => "restore encode",
            Self::RestoreValidation => "restore validation",
            Self::TabModel => "tab model",
        })
    }
}

/// Typed failures raised by the renderer-neutral workspace core.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum WorkspaceError {
    /// The selected root does not exist.
    #[error("workspace root does not exist: {path:?}")]
    RootNotFound {
        /// The user-selected path.
        path: PathBuf,
    },
    /// The selected root resolves to a non-directory.
    #[error("workspace root is not a directory: {path:?}")]
    RootNotDirectory {
        /// The user-selected path.
        path: PathBuf,
    },
    /// The selected path or its canonical target changed while the root
    /// identity was being captured.
    #[error("workspace root changed during identity capture: {path:?}")]
    RootChangedDuringResolution {
        /// User-selected path whose observations could not be made coherent.
        path: PathBuf,
    },
    /// Canonicalizing a path failed.
    #[error("failed during {stage} for {path:?}: {kind:?}")]
    CanonicalizeFailed {
        /// Failing operation.
        stage: WorkspaceStage,
        /// Path being resolved.
        path: PathBuf,
        /// Underlying I/O category.
        kind: io::ErrorKind,
    },
    /// Access was denied while processing a path.
    #[error("permission denied during {stage} for {path:?}")]
    PermissionDenied {
        /// Failing operation.
        stage: WorkspaceStage,
        /// Path whose access failed.
        path: PathBuf,
        /// Underlying I/O category (normally `PermissionDenied`).
        kind: io::ErrorKind,
    },
    /// A path escaped the canonical workspace root.
    #[error("path {path:?} is outside workspace root {root:?}")]
    OutsideWorkspace {
        /// Canonical root.
        root: PathBuf,
        /// Rejected path.
        path: PathBuf,
    },
    /// The configured scan node budget was reached.
    #[error("workspace node limit reached: {limit}")]
    NodeLimitReached {
        /// Maximum number of nodes, including the root.
        limit: usize,
    },
    /// The configured directory depth budget was reached.
    #[error("workspace depth limit {limit} reached below {path:?}")]
    DepthLimitReached {
        /// First omitted path.
        path: PathBuf,
        /// Maximum accepted depth.
        limit: usize,
    },
    /// A checked process-local ID counter was exhausted.
    #[error("{identity} identity space is exhausted")]
    IdExhausted {
        /// Kind of identity that could no longer be allocated.
        identity: &'static str,
    },
    /// A directory walk failed for a recoverable entry.
    #[error("scan failed during {stage} for {path:?}: {kind:?}: {message}")]
    ScanFailed {
        /// Failing operation.
        stage: WorkspaceStage,
        /// Associated path when the walker supplied one.
        path: Option<PathBuf>,
        /// Underlying I/O category, when available.
        kind: Option<io::ErrorKind>,
        /// Non-content diagnostic summary.
        message: String,
    },
    /// A tree structural invariant was violated.
    #[error("invalid workspace tree: {detail}")]
    InvalidTree {
        /// Invariant description without document content.
        detail: String,
    },
    /// Persisted state uses an unsupported schema version.
    #[error("unsupported workspace state version {version}; expected {expected}")]
    UnsupportedStateVersion {
        /// Version found in JSON.
        version: u32,
        /// Version supported by this build.
        expected: u32,
    },
    /// Persisted state could not be decoded or encoded.
    #[error("corrupt workspace state during {stage}: {message}")]
    CorruptState {
        /// Failing serialization operation.
        stage: WorkspaceStage,
        /// Serde error summary.
        message: String,
    },
    /// A persisted collection exceeds its explicit resource budget.
    #[error("workspace state field {field} contains {actual} items; limit is {limit}")]
    StateLimitExceeded {
        /// JSON field name.
        field: &'static str,
        /// Configured limit.
        limit: usize,
        /// Input size.
        actual: usize,
    },
    /// A requested process-local tab session does not exist.
    #[error("unknown document session {id}")]
    UnknownDocumentSession {
        /// Missing numeric ID.
        id: u64,
    },
    /// A tab retarget would duplicate another open canonical file identity.
    #[error(
        "cannot retarget tab to {canonical_path:?}; canonical file is already open in document session {existing_session_id}"
    )]
    TabCanonicalPathConflict {
        /// Canonical target already owned by another open tab.
        canonical_path: PathBuf,
        /// Process-local identity of the existing owner.
        existing_session_id: u64,
    },
}

macro_rules! opaque_id {
    ($name:ident, $label:literal) => {
        #[doc = concat!("Opaque, non-zero process-local ", $label, " identity.")]
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(NonZeroU64);

        impl $name {
            #[doc = concat!("Creates a checked non-zero ", $label, " identity.")]
            pub fn try_new(value: u64) -> Result<Self, WorkspaceError> {
                NonZeroU64::new(value)
                    .map(Self)
                    .ok_or(WorkspaceError::IdExhausted { identity: $label })
            }

            #[doc = concat!("Returns the process-local ", $label, " numeric value.")]
            pub const fn get(self) -> u64 {
                self.0.get()
            }
        }
    };
}

opaque_id!(WorkspaceId, "workspace");
opaque_id!(TreeNodeId, "tree-node");
opaque_id!(DocumentSessionId, "document-session");

/// Renderer-development identity kept outside the product tab allocator's
/// practical range. It is never persisted or inserted into a `TabModel`.
pub(crate) const DEVELOPMENT_DEMO_DOCUMENT_SESSION_ID: DocumentSessionId =
    DocumentSessionId(NonZeroU64::MAX);

/// Checked allocator for process-local workspace identities.
#[derive(Clone, Debug, Default)]
pub struct IdentityAllocator {
    workspace: u64,
    tree_node: u64,
    document_session: u64,
}

impl IdentityAllocator {
    /// Allocates the next workspace ID.
    pub fn allocate_workspace(&mut self) -> Result<WorkspaceId, WorkspaceError> {
        allocate_counter(&mut self.workspace, "workspace").map(WorkspaceId)
    }

    /// Allocates the next tree-node ID.
    pub fn allocate_tree_node(&mut self) -> Result<TreeNodeId, WorkspaceError> {
        allocate_counter(&mut self.tree_node, "tree-node").map(TreeNodeId)
    }

    /// Allocates the next document-session ID.
    pub fn allocate_document_session(&mut self) -> Result<DocumentSessionId, WorkspaceError> {
        if self.document_session == u64::MAX - 1 {
            return Err(WorkspaceError::IdExhausted {
                identity: "document-session",
            });
        }
        allocate_counter(&mut self.document_session, "document-session").map(DocumentSessionId)
    }
}

fn allocate_counter(
    counter: &mut u64,
    identity: &'static str,
) -> Result<NonZeroU64, WorkspaceError> {
    let next = counter
        .checked_add(1)
        .ok_or(WorkspaceError::IdExhausted { identity })?;
    let value = NonZeroU64::new(next).ok_or(WorkspaceError::IdExhausted { identity })?;
    *counter = next;
    Ok(value)
}

/// A workspace root retaining both user-facing and canonical path identities.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceRoot {
    display_path: PathBuf,
    canonical_path: PathBuf,
    #[cfg(unix)]
    physical_identity: WorkspaceRootPhysicalIdentity,
    #[cfg(unix)]
    display_physical_identity: WorkspaceRootPhysicalIdentity,
    #[cfg(unix)]
    display_is_symbolic_link: bool,
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct WorkspaceRootPhysicalIdentity {
    device: u64,
    inode: u64,
}

impl WorkspaceRoot {
    /// Resolves and validates a directory on a caller-provided blocking path.
    ///
    /// If the selected path is a symbolic link, its target becomes the
    /// canonical identity while the original symlink remains the display path.
    pub fn from_path_blocking(display_path: impl Into<PathBuf>) -> Result<Self, WorkspaceError> {
        let display_path = display_path.into();
        let initial_display_metadata = fs::symlink_metadata(&display_path).map_err(|error| {
            root_io_error(WorkspaceStage::RootMetadata, display_path.clone(), error)
        })?;
        let canonical_path = fs::canonicalize(&display_path).map_err(|error| {
            root_io_error(
                WorkspaceStage::RootCanonicalization,
                display_path.clone(),
                error,
            )
        })?;
        let metadata = fs::metadata(&canonical_path).map_err(|error| {
            root_io_error(WorkspaceStage::RootMetadata, canonical_path.clone(), error)
        })?;
        if !metadata.is_dir() {
            return Err(WorkspaceError::RootNotDirectory { path: display_path });
        }
        let (display_metadata, metadata) = finish_workspace_root_identity_capture(
            &display_path,
            &canonical_path,
            &initial_display_metadata,
            &metadata,
        )?;
        Ok(Self {
            display_path,
            canonical_path,
            #[cfg(unix)]
            physical_identity: WorkspaceRootPhysicalIdentity {
                device: metadata.dev(),
                inode: metadata.ino(),
            },
            #[cfg(unix)]
            display_physical_identity: WorkspaceRootPhysicalIdentity {
                device: display_metadata.dev(),
                inode: display_metadata.ino(),
            },
            #[cfg(unix)]
            display_is_symbolic_link: display_metadata.file_type().is_symlink(),
        })
    }

    /// Returns the path selected by the user, which is suitable for display.
    pub fn display_path(&self) -> &Path {
        &self.display_path
    }

    /// Returns the canonical path used for containment and identity checks.
    pub fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }

    #[cfg(unix)]
    pub(crate) const fn physical_identity(&self) -> (u64, u64) {
        (self.physical_identity.device, self.physical_identity.inode)
    }

    #[cfg(unix)]
    pub(crate) const fn display_physical_identity(&self) -> (u64, u64, bool) {
        (
            self.display_physical_identity.device,
            self.display_physical_identity.inode,
            self.display_is_symbolic_link,
        )
    }

    /// Returns whether a lexically normalized path is within this root.
    pub fn contains(&self, path: &Path) -> bool {
        crate::persistence::lexically_within(&self.canonical_path, path)
    }
}

fn finish_workspace_root_identity_capture(
    display_path: &Path,
    canonical_path: &Path,
    initial_display_metadata: &fs::Metadata,
    initial_canonical_metadata: &fs::Metadata,
) -> Result<(fs::Metadata, fs::Metadata), WorkspaceError> {
    let display_metadata = fs::symlink_metadata(display_path).map_err(|error| {
        root_io_error(
            WorkspaceStage::RootMetadata,
            display_path.to_path_buf(),
            error,
        )
    })?;
    if !same_physical_entry(initial_display_metadata, &display_metadata) {
        return Err(WorkspaceError::RootChangedDuringResolution {
            path: display_path.to_path_buf(),
        });
    }
    let confirmed_canonical = fs::canonicalize(display_path).map_err(|error| {
        root_io_error(
            WorkspaceStage::RootCanonicalization,
            display_path.to_path_buf(),
            error,
        )
    })?;
    if confirmed_canonical != canonical_path {
        return Err(WorkspaceError::RootChangedDuringResolution {
            path: display_path.to_path_buf(),
        });
    }
    let canonical_metadata = fs::metadata(&confirmed_canonical).map_err(|error| {
        root_io_error(
            WorkspaceStage::RootMetadata,
            confirmed_canonical.clone(),
            error,
        )
    })?;
    if !same_physical_entry(initial_canonical_metadata, &canonical_metadata) {
        return Err(WorkspaceError::RootChangedDuringResolution {
            path: display_path.to_path_buf(),
        });
    }
    if !canonical_metadata.is_dir() {
        return Err(WorkspaceError::RootNotDirectory {
            path: display_path.to_path_buf(),
        });
    }
    Ok((display_metadata, canonical_metadata))
}

#[cfg(unix)]
fn same_physical_entry(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    left.dev() == right.dev() && left.ino() == right.ino() && left.file_type() == right.file_type()
}

#[cfg(not(unix))]
fn same_physical_entry(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    left.file_type() == right.file_type()
        && left.len() == right.len()
        && left.modified().ok() == right.modified().ok()
}

fn root_io_error(stage: WorkspaceStage, path: PathBuf, error: io::Error) -> WorkspaceError {
    match error.kind() {
        io::ErrorKind::NotFound => WorkspaceError::RootNotFound { path },
        io::ErrorKind::PermissionDenied => WorkspaceError::PermissionDenied {
            stage,
            path,
            kind: error.kind(),
        },
        kind => WorkspaceError::CanonicalizeFailed { stage, path, kind },
    }
}

/// Monotonic generation associated with a prepared scan.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct WorkspaceScanGeneration(u64);

impl WorkspaceScanGeneration {
    /// Returns the generation number.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Identity carried between a scan job and its coordinator.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceScanTicket {
    coordinator_id: u64,
    generation: WorkspaceScanGeneration,
    request_id: u64,
}

impl WorkspaceScanTicket {
    /// Returns the generation represented by this ticket.
    pub const fn generation(&self) -> WorkspaceScanGeneration {
        self.generation
    }
}

/// A self-contained scan operation that can run on any blocking executor.
#[derive(Debug)]
pub struct WorkspaceScanJob {
    ticket: WorkspaceScanTicket,
    root: WorkspaceRoot,
    options: ScanOptions,
}

impl WorkspaceScanJob {
    /// Runs the scan and returns a completion for coordinator arbitration.
    pub fn run(self) -> WorkspaceScanCompletion {
        let result = scan_workspace(&self.root, &self.options);
        WorkspaceScanCompletion {
            ticket: self.ticket,
            result,
        }
    }

    /// Returns the scan ticket without consuming the job.
    pub fn ticket(&self) -> &WorkspaceScanTicket {
        &self.ticket
    }

    /// Returns the selected workspace root.
    pub fn root(&self) -> &WorkspaceRoot {
        &self.root
    }

    /// Returns the immutable scan options.
    pub const fn options(&self) -> &ScanOptions {
        &self.options
    }
}

/// Result produced by a background scan job.
#[derive(Clone, Debug)]
pub struct WorkspaceScanCompletion {
    ticket: WorkspaceScanTicket,
    result: Result<WorkspaceTree, WorkspaceError>,
}

impl WorkspaceScanCompletion {
    /// Returns the scan ticket.
    pub fn ticket(&self) -> &WorkspaceScanTicket {
        &self.ticket
    }
}

/// Result of preparing a scan request.
#[derive(Debug)]
pub enum ScanPreparation {
    /// A new background job must be scheduled.
    Spawn(WorkspaceScanJob),
    /// An identical request is already in flight.
    Coalesced(WorkspaceScanTicket),
}

/// Classification applied when a completion returns to its coordinator.
#[derive(Debug)]
pub enum ScanAcceptance {
    /// The current generation completed and its result may update the caller.
    Accepted(Result<WorkspaceTree, WorkspaceError>),
    /// A newer generation superseded the completion.
    StaleGeneration,
    /// The completion came from another coordinator instance.
    ForeignCoordinator,
    /// The exact completion was already accepted.
    Duplicate,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ScanRequestKey {
    canonical_root: PathBuf,
    options: ScanOptions,
}

#[derive(Clone, Debug)]
struct InFlightScan {
    key: ScanRequestKey,
    ticket: WorkspaceScanTicket,
}

static NEXT_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

/// Rejects stale workspace scans without depending on a UI or async runtime.
#[derive(Debug)]
pub struct WorkspaceScanCoordinator {
    coordinator_id: u64,
    generation: u64,
    request_id: u64,
    in_flight: Option<InFlightScan>,
    last_accepted: Option<(WorkspaceScanGeneration, u64)>,
}

impl WorkspaceScanCoordinator {
    /// Creates a coordinator with a checked process-local identity.
    pub fn new() -> Result<Self, WorkspaceError> {
        let coordinator_id = NEXT_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| WorkspaceError::IdExhausted {
                identity: "scan-coordinator",
            })?;
        Ok(Self {
            coordinator_id,
            generation: 0,
            request_id: 0,
            in_flight: None,
            last_accepted: None,
        })
    }

    /// Prepares a request, coalescing an identical in-flight root/options pair.
    pub fn prepare(
        &mut self,
        root: WorkspaceRoot,
        options: ScanOptions,
    ) -> Result<ScanPreparation, WorkspaceError> {
        self.prepare_inner(root, options, false)
    }

    /// Forces a fresh generation even when an identical request is in flight.
    pub fn prepare_refresh(
        &mut self,
        root: WorkspaceRoot,
        options: ScanOptions,
    ) -> Result<ScanPreparation, WorkspaceError> {
        self.prepare_inner(root, options, true)
    }

    fn prepare_inner(
        &mut self,
        root: WorkspaceRoot,
        options: ScanOptions,
        force: bool,
    ) -> Result<ScanPreparation, WorkspaceError> {
        let key = ScanRequestKey {
            canonical_root: root.canonical_path().to_path_buf(),
            options: options.clone(),
        };
        if !force
            && let Some(in_flight) = &self.in_flight
            && in_flight.key == key
        {
            return Ok(ScanPreparation::Coalesced(in_flight.ticket.clone()));
        }

        self.generation = self
            .generation
            .checked_add(1)
            .ok_or(WorkspaceError::IdExhausted {
                identity: "scan-generation",
            })?;
        self.request_id = self
            .request_id
            .checked_add(1)
            .ok_or(WorkspaceError::IdExhausted {
                identity: "scan-request",
            })?;
        let ticket = WorkspaceScanTicket {
            coordinator_id: self.coordinator_id,
            generation: WorkspaceScanGeneration(self.generation),
            request_id: self.request_id,
        };
        self.in_flight = Some(InFlightScan {
            key,
            ticket: ticket.clone(),
        });
        Ok(ScanPreparation::Spawn(WorkspaceScanJob {
            ticket,
            root,
            options,
        }))
    }

    /// Accepts only the unique completion for the current coordinator/generation.
    pub fn accept(&mut self, completion: WorkspaceScanCompletion) -> ScanAcceptance {
        if completion.ticket.coordinator_id != self.coordinator_id {
            return ScanAcceptance::ForeignCoordinator;
        }
        let completion_key = (completion.ticket.generation, completion.ticket.request_id);
        if self.last_accepted == Some(completion_key) {
            return ScanAcceptance::Duplicate;
        }
        if completion.ticket.generation.0 != self.generation {
            return ScanAcceptance::StaleGeneration;
        }
        let is_current = self
            .in_flight
            .as_ref()
            .is_some_and(|in_flight| in_flight.ticket.request_id == completion.ticket.request_id);
        if !is_current {
            return ScanAcceptance::StaleGeneration;
        }
        self.in_flight = None;
        self.last_accepted = Some(completion_key);
        ScanAcceptance::Accepted(completion.result)
    }

    /// Returns the latest prepared generation, or zero before the first request.
    pub const fn generation(&self) -> WorkspaceScanGeneration {
        WorkspaceScanGeneration(self.generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-workspace-root-{}-{label}-{nanos}",
            std::process::id()
        ))
    }

    fn spawned(preparation: ScanPreparation) -> Result<WorkspaceScanJob, &'static str> {
        match preparation {
            ScanPreparation::Spawn(job) => Ok(job),
            ScanPreparation::Coalesced(_) => Err("expected a new scan job"),
        }
    }

    #[test]
    fn opaque_ids_reject_zero_and_allocate_checked_values() {
        assert!(WorkspaceId::try_new(0).is_err());
        assert!(TreeNodeId::try_new(0).is_err());
        assert!(DocumentSessionId::try_new(0).is_err());

        let mut allocator = IdentityAllocator::default();
        assert_eq!(allocator.allocate_workspace().map(WorkspaceId::get), Ok(1));
        assert_eq!(allocator.allocate_tree_node().map(TreeNodeId::get), Ok(1));
        assert_eq!(
            allocator
                .allocate_document_session()
                .map(DocumentSessionId::get),
            Ok(1)
        );
    }

    #[test]
    fn allocator_reports_exhaustion_without_wrapping() {
        let mut allocator = IdentityAllocator {
            workspace: u64::MAX,
            ..IdentityAllocator::default()
        };
        assert!(matches!(
            allocator.allocate_workspace(),
            Err(WorkspaceError::IdExhausted {
                identity: "workspace"
            })
        ));

        let mut document_allocator = IdentityAllocator {
            document_session: u64::MAX - 1,
            ..IdentityAllocator::default()
        };
        assert!(matches!(
            document_allocator.allocate_document_session(),
            Err(WorkspaceError::IdExhausted {
                identity: "document-session"
            })
        ));
    }

    #[test]
    fn root_validates_missing_file_spaces_and_unicode() -> Result<(), Box<dyn std::error::Error>> {
        let root_path = scratch_path("space 中文 😀");
        let file_path = root_path.with_extension("md");
        assert!(matches!(
            WorkspaceRoot::from_path_blocking(&root_path),
            Err(WorkspaceError::RootNotFound { .. })
        ));
        fs::write(&file_path, "")?;
        assert!(matches!(
            WorkspaceRoot::from_path_blocking(&file_path),
            Err(WorkspaceError::RootNotDirectory { .. })
        ));
        fs::create_dir_all(&root_path)?;
        let root = WorkspaceRoot::from_path_blocking(&root_path)?;
        assert_eq!(root.display_path(), root_path);
        assert!(root.canonical_path().is_absolute());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;

            let metadata = fs::metadata(root.canonical_path())?;
            assert_eq!(root.physical_identity(), (metadata.dev(), metadata.ino()));
        }
        fs::remove_file(file_path)?;
        fs::remove_dir_all(root_path)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlink_root_resolves_target_but_preserves_display_path()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let target = scratch_path("target");
        let selected = scratch_path("selected-link");
        fs::create_dir_all(&target)?;
        symlink(&target, &selected)?;
        let root = WorkspaceRoot::from_path_blocking(&selected)?;
        assert_eq!(root.display_path(), selected);
        assert_eq!(root.canonical_path(), fs::canonicalize(&target)?);
        let selected_metadata = fs::symlink_metadata(root.display_path())?;
        assert_eq!(
            root.display_physical_identity(),
            (selected_metadata.dev(), selected_metadata.ino(), true)
        );
        fs::remove_file(selected)?;
        fs::remove_dir_all(target)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn root_identity_capture_rejects_a_selected_path_replacement()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let first_target = scratch_path("capture-first-target");
        let second_target = scratch_path("capture-second-target");
        let selected = scratch_path("capture-selected-link");
        fs::create_dir_all(&first_target)?;
        fs::create_dir_all(&second_target)?;
        symlink(&first_target, &selected)?;
        let initial_display = fs::symlink_metadata(&selected)?;
        let canonical = fs::canonicalize(&selected)?;
        let initial_canonical = fs::metadata(&canonical)?;

        fs::remove_file(&selected)?;
        symlink(&second_target, &selected)?;

        assert!(matches!(
            finish_workspace_root_identity_capture(
                &selected,
                &canonical,
                &initial_display,
                &initial_canonical,
            ),
            Err(WorkspaceError::RootChangedDuringResolution { .. })
        ));
        fs::remove_file(selected)?;
        fs::remove_dir_all(first_target)?;
        fs::remove_dir_all(second_target)?;
        Ok(())
    }

    #[test]
    fn coordinator_coalesces_exact_in_flight_request() -> Result<(), Box<dyn std::error::Error>> {
        let path = scratch_path("coalesce");
        fs::create_dir_all(&path)?;
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let mut coordinator = WorkspaceScanCoordinator::new()?;
        let first = coordinator.prepare(root.clone(), ScanOptions::default())?;
        let first_ticket = match &first {
            ScanPreparation::Spawn(job) => job.ticket().clone(),
            ScanPreparation::Coalesced(_) => return Err("first request coalesced".into()),
        };
        let second = coordinator.prepare(root, ScanOptions::default())?;
        assert!(matches!(
            second,
            ScanPreparation::Coalesced(ticket) if ticket == first_ticket
        ));
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn coordinator_classifies_stale_foreign_and_duplicate_completions()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = scratch_path("acceptance");
        fs::create_dir_all(&path)?;
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let mut coordinator = WorkspaceScanCoordinator::new()?;
        let stale_job = spawned(coordinator.prepare(root.clone(), ScanOptions::default())?)?;
        let current_job =
            spawned(coordinator.prepare_refresh(root.clone(), ScanOptions::default())?)?;
        assert!(matches!(
            coordinator.accept(stale_job.run()),
            ScanAcceptance::StaleGeneration
        ));
        let current_completion = current_job.run();
        let duplicate = current_completion.clone();
        assert!(matches!(
            coordinator.accept(current_completion),
            ScanAcceptance::Accepted(Ok(_))
        ));
        assert!(matches!(
            coordinator.accept(duplicate),
            ScanAcceptance::Duplicate
        ));

        let mut foreign = WorkspaceScanCoordinator::new()?;
        let foreign_job = spawned(foreign.prepare(root, ScanOptions::default())?)?;
        assert!(matches!(
            coordinator.accept(foreign_job.run()),
            ScanAcceptance::ForeignCoordinator
        ));
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn scan_protocol_payloads_are_executor_safe() {
        fn assert_send_static<T: Send + 'static>() {}
        fn assert_send_sync<T: Send + Sync>() {}

        assert_send_static::<WorkspaceScanJob>();
        assert_send_sync::<WorkspaceScanCompletion>();
    }
}
