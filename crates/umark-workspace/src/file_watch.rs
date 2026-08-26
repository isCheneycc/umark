//! Renderer-neutral file watching, event arbitration, and self-save suppression.
//!
//! [`FileWatchService`] owns the native `notify` backend on a dedicated,
//! explicitly stoppable thread. Its callback does no filesystem I/O: it only
//! translates a native notification into a lightweight [`FileWatchEvent`] and
//! sends it through a channel. Callers feed those events into a
//! [`FileWatchCoordinator`], wait for its semantic debounce, and perform the
//! final revision probe on their own blocking executor.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecursiveMode, Watcher};
use thiserror::Error;
use umark_document::{
    FileIoError, FileRevision, MAX_UTF8_FILE_BYTES, read_file_revision_capped_blocking,
};

use crate::SaveGeneration;

/// Minimum accepted semantic file-event debounce.
pub const MIN_FILE_WATCH_DEBOUNCE: Duration = Duration::from_millis(100);
/// Maximum accepted semantic file-event debounce.
pub const MAX_FILE_WATCH_DEBOUNCE: Duration = Duration::from_millis(250);
/// Default semantic file-event debounce.
pub const DEFAULT_FILE_WATCH_DEBOUNCE: Duration = Duration::from_millis(150);
/// Default exact-revision self-save suppression lifetime.
pub const DEFAULT_SELF_SAVE_WINDOW: Duration = Duration::from_secs(2);
/// Maximum number of native callback events retained between application polls.
pub const FILE_WATCH_EVENT_QUEUE_CAPACITY: usize = 4_096;
/// Maximum callback messages returned by one UI/application poll.
pub const FILE_WATCH_POLL_BATCH: usize = 512;
const MAX_OVERFLOW_TOKENS: usize = 64;

static NEXT_FILE_WATCH_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

/// Typed failures from native watch setup, coordination, or shutdown.
#[derive(Debug, Error)]
pub enum FileWatchError {
    /// A debounce outside Umark's bounded semantic range was requested.
    #[error(
        "file-watch debounce {requested_ms}ms is outside the supported {minimum_ms}ms..={maximum_ms}ms range"
    )]
    InvalidDebounce {
        /// Requested duration in milliseconds.
        requested_ms: u128,
        /// Minimum accepted duration in milliseconds.
        minimum_ms: u128,
        /// Maximum accepted duration in milliseconds.
        maximum_ms: u128,
    },
    /// A watch target was relative or otherwise could not be normalized.
    #[error("file-watch target must be an absolute, lexically normal path: {path:?}")]
    InvalidTarget {
        /// Rejected path.
        path: PathBuf,
    },
    /// A loose-file target had no parent directory to watch.
    #[error("loose-file watch target has no parent directory: {path:?}")]
    MissingParent {
        /// Rejected loose-file path.
        path: PathBuf,
    },
    /// A checked coordinator identity could not advance without wrapping.
    #[error("file-watch coordinator identity space is exhausted")]
    CoordinatorIdentityExhausted,
    /// A coordinator generation could not advance without wrapping.
    #[error("file-watch generation is exhausted at {current}")]
    GenerationExhausted {
        /// Last allocated generation.
        current: u64,
    },
    /// A closed coordinator was asked to create another configuration.
    #[error("file-watch coordinator is closed")]
    CoordinatorClosed,
    /// The native watcher thread could not be created.
    #[error("failed to spawn native file-watch thread: {source}")]
    ThreadSpawn {
        /// Operating-system thread creation error.
        #[source]
        source: io::Error,
    },
    /// The native notify backend could not be created or configured.
    #[error("native file-watch backend failed during {operation}: {message}")]
    Backend {
        /// Stable operation label.
        operation: &'static str,
        /// Notify diagnostic without document content.
        message: String,
    },
    /// The service worker stopped before accepting a command.
    #[error("native file-watch worker stopped before {operation}")]
    WorkerStopped {
        /// Requested operation.
        operation: &'static str,
    },
    /// The native file-watch worker panicked while shutting down.
    #[error("native file-watch worker panicked")]
    WorkerPanicked,

    /// Bounded overflow evidence could not be coordinated after mutex poison.
    #[error("native file-watch overflow state is poisoned")]
    OverflowStatePoisoned,
}

/// Checked generation tagging one complete set of native watch targets.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct FileWatchGeneration(u64);

impl FileWatchGeneration {
    /// Returns the process-local generation number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A renderer-neutral path Umark wants the native service to observe.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum FileWatchTarget {
    /// A workspace root observed recursively.
    WorkspaceRoot(PathBuf),
    /// One loose file observed by watching its parent non-recursively.
    LooseFile(PathBuf),
}

impl FileWatchTarget {
    /// Creates a recursively observed workspace-root target.
    #[must_use]
    pub fn workspace_root(path: impl Into<PathBuf>) -> Self {
        Self::WorkspaceRoot(path.into())
    }

    /// Creates an exact loose-file target.
    #[must_use]
    pub fn loose_file(path: impl Into<PathBuf>) -> Self {
        Self::LooseFile(path.into())
    }

    /// Returns the logical path represented by this target.
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Self::WorkspaceRoot(path) | Self::LooseFile(path) => path,
        }
    }
}

/// Immutable native-watch configuration issued by one coordinator generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileWatchConfiguration {
    coordinator_id: u64,
    generation: FileWatchGeneration,
    targets: Vec<FileWatchTarget>,
}

/// Opaque identity for one prepared native-watch configuration.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FileWatchConfigurationToken {
    coordinator_id: u64,
    generation: FileWatchGeneration,
}

impl FileWatchConfiguration {
    /// Returns the generation carried by native events from this configuration.
    #[must_use]
    pub const fn generation(&self) -> FileWatchGeneration {
        self.generation
    }

    /// Returns the foreign/stale-safe configuration identity.
    #[must_use]
    pub const fn token(&self) -> FileWatchConfigurationToken {
        FileWatchConfigurationToken {
            coordinator_id: self.coordinator_id,
            generation: self.generation,
        }
    }

    /// Borrows the normalized logical targets.
    #[must_use]
    pub fn targets(&self) -> &[FileWatchTarget] {
        &self.targets
    }

    /// Creates an event from a non-notify adapter or deterministic test source.
    ///
    /// Normal application code receives events from [`FileWatchService`]. This
    /// constructor exists so platform adapters do not need access to private
    /// coordinator identity fields.
    #[must_use]
    pub fn event(
        &self,
        kind: FileWatchEventKind,
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> FileWatchEvent {
        FileWatchEvent {
            coordinator_id: self.coordinator_id,
            generation: self.generation,
            kind,
            paths: paths.into_iter().collect(),
            diagnostic: None,
        }
    }
}

/// Rename detail retained from the native watcher without exposing notify types.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FileWatchRenameMode {
    /// Only the source path is known.
    From,
    /// Only the destination path is known.
    To,
    /// Source and destination are both known, in that order.
    Both,
    /// The backend reported a rename without sufficient direction detail.
    Unknown,
}

/// Lightweight native-event classification.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FileWatchEventKind {
    /// A path was created.
    Create,
    /// File content or metadata changed.
    Modify,
    /// A path was removed.
    Remove,
    /// A path was renamed or moved.
    Rename(FileWatchRenameMode),
    /// The backend reported that events may have been dropped.
    RescanRequired,
    /// The backend emitted a typed diagnostic.
    BackendError,
}

/// One lightweight event emitted by the native watcher callback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileWatchEvent {
    coordinator_id: u64,
    generation: FileWatchGeneration,
    kind: FileWatchEventKind,
    paths: Vec<PathBuf>,
    diagnostic: Option<String>,
}

/// Control-plane completion emitted by the dedicated service thread.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileWatchServiceStatus {
    /// A complete configuration replaced the prior native watcher.
    Reconfigured {
        /// Configuration identity now installed in the service.
        token: FileWatchConfigurationToken,
    },
    /// Native setup failed; the prior watcher remains installed.
    ReconfigurationFailed {
        /// Configuration identity that could not be installed.
        token: FileWatchConfigurationToken,
        /// Observable backend error.
        message: String,
    },
}

/// Result of activating an asynchronously installed native configuration.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileWatchActivation {
    /// The installed generation now owns target filtering and event acceptance.
    Activated,
    /// This configuration is older than or equal to the active generation.
    StaleConfiguration,
    /// The configuration belongs to another coordinator.
    ForeignCoordinator,
    /// The coordinator is permanently closed.
    Closed,
}

#[derive(Debug, Default)]
struct OverflowState {
    installed: Option<FileWatchConfigurationToken>,
    tokens: Vec<FileWatchConfigurationToken>,
    saturated: bool,
}

impl FileWatchEvent {
    /// Returns the configuration generation observed by the callback.
    #[must_use]
    pub const fn generation(&self) -> FileWatchGeneration {
        self.generation
    }

    /// Returns the native event classification.
    #[must_use]
    pub const fn kind(&self) -> FileWatchEventKind {
        self.kind
    }

    /// Borrows affected paths in backend order.
    #[must_use]
    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// Returns a backend diagnostic, if this is a backend-error event.
    #[must_use]
    pub fn diagnostic(&self) -> Option<&str> {
        self.diagnostic.as_deref()
    }

    fn backend_error(configuration: &FileWatchConfiguration, error: notify::Error) -> Self {
        Self {
            coordinator_id: configuration.coordinator_id,
            generation: configuration.generation,
            kind: FileWatchEventKind::BackendError,
            paths: error.paths.clone(),
            diagnostic: Some(error.to_string()),
        }
    }
}

/// Normalized event kind emitted after target filtering and semantic debounce.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NormalizedFileEventKind {
    /// A path was created.
    Created,
    /// A path was modified.
    Modified,
    /// A path was removed.
    Removed,
    /// A rename retained its direction and optional second endpoint.
    Renamed {
        /// Direction detail supplied by the backend.
        mode: FileWatchRenameMode,
        /// Destination when both endpoints were supplied.
        destination: Option<PathBuf>,
    },
    /// Native events may have been dropped; callers should refresh/probe.
    RescanRequired,
    /// Native backend diagnostic requiring a refresh/probe.
    BackendError {
        /// Non-content backend diagnostic.
        message: String,
    },
}

/// A target-filtered event ready for background revision confirmation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedFileEvent {
    generation: FileWatchGeneration,
    primary_path: Option<PathBuf>,
    kind: NormalizedFileEventKind,
}

impl NormalizedFileEvent {
    /// Returns the watch generation that produced this event.
    #[must_use]
    pub const fn generation(&self) -> FileWatchGeneration {
        self.generation
    }

    /// Returns the primary affected path when the backend supplied one.
    #[must_use]
    pub fn primary_path(&self) -> Option<&Path> {
        self.primary_path.as_deref()
    }

    /// Returns the normalized event kind.
    #[must_use]
    pub const fn kind(&self) -> &NormalizedFileEventKind {
        &self.kind
    }
}

/// Result of submitting one native event to a coordinator.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileWatchAcceptance {
    /// At least one normalized event was queued.
    Queued,
    /// A duplicate modification extended an existing semantic debounce.
    Coalesced,
    /// The event belonged to an older target generation.
    StaleGeneration,
    /// The event came from another process-local coordinator.
    ForeignCoordinator,
    /// The event did not affect any active logical target.
    OutsideTargets,
    /// A non-mutating access event was intentionally ignored.
    Ignored,
    /// The coordinator was already closed.
    Closed,
}

#[derive(Debug)]
struct PendingFileEvent {
    event: NormalizedFileEvent,
    ready_at: Instant,
}

/// Generation-aware semantic debounce and target-filtering coordinator.
#[derive(Debug)]
pub struct FileWatchCoordinator {
    coordinator_id: u64,
    issued_generation: u64,
    active_generation: u64,
    debounce: Duration,
    targets: Vec<FileWatchTarget>,
    pending: VecDeque<PendingFileEvent>,
    closed: bool,
}

impl FileWatchCoordinator {
    /// Creates a coordinator using Umark's default 150ms semantic debounce.
    pub fn new() -> Result<Self, FileWatchError> {
        Self::with_debounce(DEFAULT_FILE_WATCH_DEBOUNCE)
    }

    /// Creates a coordinator with a bounded 100–250ms semantic debounce.
    pub fn with_debounce(debounce: Duration) -> Result<Self, FileWatchError> {
        if !(MIN_FILE_WATCH_DEBOUNCE..=MAX_FILE_WATCH_DEBOUNCE).contains(&debounce) {
            return Err(FileWatchError::InvalidDebounce {
                requested_ms: debounce.as_millis(),
                minimum_ms: MIN_FILE_WATCH_DEBOUNCE.as_millis(),
                maximum_ms: MAX_FILE_WATCH_DEBOUNCE.as_millis(),
            });
        }
        let coordinator_id = NEXT_FILE_WATCH_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| FileWatchError::CoordinatorIdentityExhausted)?;
        Ok(Self {
            coordinator_id,
            issued_generation: 0,
            active_generation: 0,
            debounce,
            targets: Vec::new(),
            pending: VecDeque::new(),
            closed: false,
        })
    }

    /// Prepares a complete logical target set without activating it.
    ///
    /// Submit the result through [`FileWatchService::submit_configuration`].
    /// Only after a matching [`FileWatchServiceStatus::Reconfigured`] should
    /// the owner call [`Self::activate_configuration`]. Until then the prior
    /// generation remains accepted, so a backend failure creates no blind
    /// interval.
    pub fn prepare_targets(
        &mut self,
        targets: impl IntoIterator<Item = FileWatchTarget>,
    ) -> Result<FileWatchConfiguration, FileWatchError> {
        if self.closed {
            return Err(FileWatchError::CoordinatorClosed);
        }
        let next =
            self.issued_generation
                .checked_add(1)
                .ok_or(FileWatchError::GenerationExhausted {
                    current: self.issued_generation,
                })?;
        let mut normalized = targets
            .into_iter()
            .map(normalize_target)
            .collect::<Result<Vec<_>, _>>()?;
        normalized.sort();
        normalized.dedup();
        self.issued_generation = next;
        Ok(FileWatchConfiguration {
            coordinator_id: self.coordinator_id,
            generation: FileWatchGeneration(next),
            targets: normalized,
        })
    }

    /// Activates a configuration only after the service installed it.
    pub fn activate_configuration(
        &mut self,
        configuration: &FileWatchConfiguration,
    ) -> FileWatchActivation {
        if self.closed {
            return FileWatchActivation::Closed;
        }
        if configuration.coordinator_id != self.coordinator_id {
            return FileWatchActivation::ForeignCoordinator;
        }
        if configuration.generation.get() <= self.active_generation {
            return FileWatchActivation::StaleConfiguration;
        }
        self.active_generation = configuration.generation.get();
        self.targets.clone_from(&configuration.targets);
        self.pending.clear();
        // Native backends cannot provide an atomic hand-off between two
        // watcher instances. An old-generation callback may already be queued
        // when the replacement becomes active, while a mutation can also land
        // before the new backend starts observing. Always reconcile exact disk
        // state after activation instead of pretending that this interval is
        // lossless. The event is immediately ready so the owner's next drain
        // probes every live file and refreshes the workspace index.
        self.pending.push_back(PendingFileEvent {
            event: NormalizedFileEvent {
                generation: configuration.generation,
                primary_path: None,
                kind: NormalizedFileEventKind::RescanRequired,
            },
            ready_at: Instant::now(),
        });
        FileWatchActivation::Activated
    }

    /// Accepts a lightweight callback event without performing filesystem I/O.
    pub fn accept(&mut self, event: FileWatchEvent, now: Instant) -> FileWatchAcceptance {
        if self.closed {
            return FileWatchAcceptance::Closed;
        }
        if event.coordinator_id != self.coordinator_id {
            return FileWatchAcceptance::ForeignCoordinator;
        }
        if event.generation != FileWatchGeneration(self.active_generation) {
            return FileWatchAcceptance::StaleGeneration;
        }
        let normalized = self.normalize_event(event);
        if normalized.is_empty() {
            return FileWatchAcceptance::OutsideTargets;
        }
        let ready_at = now + self.debounce;
        let mut queued = false;
        let mut only_coalesced = true;
        for event in normalized {
            if matches!(event.kind, NormalizedFileEventKind::Modified)
                && self.coalesce_modify(&event, ready_at)
            {
                queued = true;
                continue;
            }
            self.pending.push_back(PendingFileEvent { event, ready_at });
            queued = true;
            only_coalesced = false;
        }
        if !queued {
            FileWatchAcceptance::Ignored
        } else if only_coalesced {
            FileWatchAcceptance::Coalesced
        } else {
            FileWatchAcceptance::Queued
        }
    }

    /// Drains every event whose semantic debounce has elapsed.
    ///
    /// Events touching the same path retain stable order. An unrelated ready
    /// path is not held behind a noisy path whose duplicate Modify deadline
    /// keeps extending.
    #[must_use]
    pub fn drain_ready(&mut self, now: Instant) -> Vec<NormalizedFileEvent> {
        let mut ready = Vec::new();
        let mut retained: VecDeque<PendingFileEvent> = VecDeque::with_capacity(self.pending.len());
        while let Some(pending) = self.pending.pop_front() {
            let blocked_by_earlier_path_event = retained
                .iter()
                .any(|earlier| normalized_events_overlap(&earlier.event, &pending.event));
            if pending.ready_at <= now && !blocked_by_earlier_path_event {
                ready.push(pending.event);
            } else {
                retained.push_back(pending);
            }
        }
        self.pending = retained;
        ready
    }

    /// Returns the next time the owner should poll, if events are pending.
    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.pending.iter().map(|pending| pending.ready_at).min()
    }

    /// Invalidates pending events and rejects all future work.
    pub fn close(&mut self) {
        self.closed = true;
        self.targets.clear();
        self.pending.clear();
    }

    /// Returns the current generation, or zero before first configuration.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.active_generation
    }

    /// Reports whether all future events will be rejected.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    fn normalize_event(&self, event: FileWatchEvent) -> Vec<NormalizedFileEvent> {
        match event.kind {
            FileWatchEventKind::Create => self.normalize_each_path(
                event.paths,
                NormalizedFileEventKind::Created,
                event.generation,
            ),
            FileWatchEventKind::Modify => self.normalize_each_path(
                event.paths,
                NormalizedFileEventKind::Modified,
                event.generation,
            ),
            FileWatchEventKind::Remove => self.normalize_each_path(
                event.paths,
                NormalizedFileEventKind::Removed,
                event.generation,
            ),
            FileWatchEventKind::Rename(mode) => {
                self.normalize_rename(event.paths, mode, event.generation)
            }
            FileWatchEventKind::RescanRequired => {
                let primary_path = event
                    .paths
                    .first()
                    .and_then(|path| normalize_absolute_path(path).ok());
                vec![NormalizedFileEvent {
                    generation: event.generation,
                    primary_path,
                    kind: NormalizedFileEventKind::RescanRequired,
                }]
            }
            FileWatchEventKind::BackendError => vec![NormalizedFileEvent {
                generation: event.generation,
                primary_path: event
                    .paths
                    .first()
                    .and_then(|path| normalize_absolute_path(path).ok()),
                kind: NormalizedFileEventKind::BackendError {
                    message: event
                        .diagnostic
                        .unwrap_or_else(|| String::from("native watcher reported an error")),
                },
            }],
        }
    }

    fn normalize_each_path(
        &self,
        paths: Vec<PathBuf>,
        kind: NormalizedFileEventKind,
        generation: FileWatchGeneration,
    ) -> Vec<NormalizedFileEvent> {
        paths
            .into_iter()
            .filter_map(|path| normalize_absolute_path(&path).ok())
            .filter(|path| self.path_is_targeted(path))
            .map(|path| NormalizedFileEvent {
                generation,
                primary_path: Some(path),
                kind: kind.clone(),
            })
            .collect()
    }

    fn normalize_rename(
        &self,
        paths: Vec<PathBuf>,
        mode: FileWatchRenameMode,
        generation: FileWatchGeneration,
    ) -> Vec<NormalizedFileEvent> {
        let mut normalized = paths
            .iter()
            .filter_map(|path| normalize_absolute_path(path).ok());
        let Some(primary) = normalized.next() else {
            return Vec::new();
        };
        let destination = normalized.next();
        if !self.path_is_targeted(&primary)
            && !destination
                .as_ref()
                .is_some_and(|path| self.path_is_targeted(path))
        {
            return Vec::new();
        }
        vec![NormalizedFileEvent {
            generation,
            primary_path: Some(primary),
            kind: NormalizedFileEventKind::Renamed { mode, destination },
        }]
    }

    fn path_is_targeted(&self, path: &Path) -> bool {
        self.targets.iter().any(|target| match target {
            FileWatchTarget::WorkspaceRoot(root) => path == root || path.starts_with(root),
            FileWatchTarget::LooseFile(file) => path == file,
        })
    }

    fn coalesce_modify(&mut self, candidate: &NormalizedFileEvent, ready_at: Instant) -> bool {
        let Some(path) = candidate.primary_path.as_ref() else {
            return false;
        };
        for pending in self.pending.iter_mut().rev() {
            if !normalized_event_touches_path(&pending.event, path) {
                continue;
            }
            if matches!(pending.event.kind, NormalizedFileEventKind::Modified)
                && pending.event.primary_path.as_ref() == Some(path)
            {
                pending.ready_at = ready_at;
                return true;
            }
            // Structural events are barriers: a post-rename/remove/create
            // Modify must never be merged into an older pre-structure event.
            return false;
        }
        false
    }
}

fn normalized_event_touches_path(event: &NormalizedFileEvent, path: &Path) -> bool {
    if event.primary_path.as_deref() == Some(path) {
        return true;
    }
    match &event.kind {
        NormalizedFileEventKind::Renamed { destination, .. } => {
            destination.as_deref() == Some(path)
        }
        NormalizedFileEventKind::RescanRequired | NormalizedFileEventKind::BackendError { .. } => {
            event.primary_path.is_none()
        }
        NormalizedFileEventKind::Created
        | NormalizedFileEventKind::Modified
        | NormalizedFileEventKind::Removed => false,
    }
}

fn normalized_events_overlap(earlier: &NormalizedFileEvent, later: &NormalizedFileEvent) -> bool {
    if earlier.primary_path.is_none() || later.primary_path.is_none() {
        return true;
    }
    normalized_event_paths(earlier)
        .into_iter()
        .any(|path| normalized_event_touches_path(later, path))
}

fn normalized_event_paths(event: &NormalizedFileEvent) -> Vec<&Path> {
    let mut paths = event
        .primary_path
        .as_deref()
        .into_iter()
        .collect::<Vec<_>>();
    if let NormalizedFileEventKind::Renamed {
        destination: Some(destination),
        ..
    } = &event.kind
    {
        paths.push(destination.as_path());
    }
    paths
}

fn normalize_target(target: FileWatchTarget) -> Result<FileWatchTarget, FileWatchError> {
    match target {
        FileWatchTarget::WorkspaceRoot(path) => {
            normalize_absolute_path(&path).map(FileWatchTarget::WorkspaceRoot)
        }
        FileWatchTarget::LooseFile(path) => {
            normalize_absolute_path(&path).map(FileWatchTarget::LooseFile)
        }
    }
}

fn normalize_absolute_path(path: &Path) -> Result<PathBuf, FileWatchError> {
    if !path.is_absolute() {
        return Err(FileWatchError::InvalidTarget {
            path: path.to_path_buf(),
        });
    }
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                normalized.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(FileWatchError::InvalidTarget {
                        path: path.to_path_buf(),
                    });
                }
            }
        }
    }
    Ok(normalized)
}

enum ServiceCommand {
    Reconfigure {
        configuration: FileWatchConfiguration,
    },
    Shutdown,
}

/// Dedicated native watch service with explicit reconfiguration and shutdown.
///
/// Reconfiguration builds an entirely new backend before dropping the old one.
/// Consequently, a callback already queued by an old root keeps its old
/// generation and is rejected by the coordinator instead of being relabelled.
/// Normal application shutdown should call [`Self::begin_stop`] without
/// blocking the renderer, then move the returned [`FileWatchStopHandle`] to a
/// blocking executor. `Drop` is only a leak-prevention fallback and joins on
/// the thread where the value is dropped.
pub struct FileWatchService {
    commands: Option<Sender<ServiceCommand>>,
    events: Receiver<FileWatchEvent>,
    statuses: Receiver<FileWatchServiceStatus>,
    overflow: Arc<Mutex<OverflowState>>,
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for FileWatchService {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileWatchService")
            .field("running", &self.worker.is_some())
            .finish_non_exhaustive()
    }
}

impl FileWatchService {
    /// Starts the controlled watcher owner thread without registering paths.
    pub fn start() -> Result<Self, FileWatchError> {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::sync_channel(FILE_WATCH_EVENT_QUEUE_CAPACITY);
        let (status_tx, status_rx) = mpsc::channel();
        let overflow = Arc::new(Mutex::new(OverflowState::default()));
        let worker_overflow = Arc::clone(&overflow);
        let worker = thread::Builder::new()
            .name(String::from("umark-file-watch"))
            .spawn(move || {
                run_service_worker(command_rx, event_tx, status_tx, worker_overflow);
            })
            .map_err(|source| FileWatchError::ThreadSpawn { source })?;
        Ok(Self {
            commands: Some(command_tx),
            events: event_rx,
            statuses: status_rx,
            overflow,
            worker: Some(worker),
        })
    }

    /// Queues an atomic replacement of all native paths and returns immediately.
    ///
    /// Native registration runs only on the dedicated service thread. The
    /// application observes success or failure through [`Self::poll_statuses`]
    /// and may discard a stale status by generation.
    pub fn submit_configuration(
        &self,
        configuration: FileWatchConfiguration,
    ) -> Result<(), FileWatchError> {
        let commands = self
            .commands
            .as_ref()
            .ok_or(FileWatchError::WorkerStopped {
                operation: "reconfigure",
            })?;
        commands
            .send(ServiceCommand::Reconfigure { configuration })
            .map_err(|_| FileWatchError::WorkerStopped {
                operation: "reconfigure",
            })
    }

    /// Drains at most [`FILE_WATCH_POLL_BATCH`] callback messages without
    /// blocking or reading watched files.
    ///
    /// After submitting a configuration, callers must process
    /// [`Self::poll_statuses`] and activate a successful configuration before
    /// accepting these events. Native registration may enqueue an event just
    /// before its success status is delivered.
    pub fn poll_events(&self) -> Result<Vec<FileWatchEvent>, FileWatchError> {
        let mut events = Vec::new();
        while events.len() < FILE_WATCH_POLL_BATCH {
            match self.events.try_recv() {
                Ok(event) => events.push(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Err(FileWatchError::WorkerStopped {
                        operation: "poll events",
                    });
                }
            }
        }
        let overflow_tokens = {
            let mut overflow = self
                .overflow
                .lock()
                .map_err(|_| FileWatchError::OverflowStatePoisoned)?;
            let mut tokens = std::mem::take(&mut overflow.tokens);
            if overflow.saturated {
                if let Some(installed) = overflow.installed
                    && !tokens.contains(&installed)
                {
                    tokens.push(installed);
                }
                overflow.saturated = false;
            }
            tokens
        };
        for token in overflow_tokens {
            events.push(FileWatchEvent {
                coordinator_id: token.coordinator_id,
                generation: token.generation,
                kind: FileWatchEventKind::RescanRequired,
                paths: Vec::new(),
                diagnostic: Some(String::from(
                    "native event queue overflowed; exact refresh is required",
                )),
            });
        }
        Ok(events)
    }

    /// Drains nonblocking native reconfiguration completions.
    pub fn poll_statuses(&self) -> Result<Vec<FileWatchServiceStatus>, FileWatchError> {
        let mut statuses = Vec::new();
        loop {
            match self.statuses.try_recv() {
                Ok(status) => statuses.push(status),
                Err(TryRecvError::Empty) => return Ok(statuses),
                Err(TryRecvError::Disconnected) => {
                    return Err(FileWatchError::WorkerStopped {
                        operation: "poll service status",
                    });
                }
            }
        }
    }

    /// Stops the native backend and joins its owner thread.
    ///
    /// Joining may wait for native watcher teardown. Application owners should
    /// move the service to a blocking executor during normal shutdown.
    pub fn stop(mut self) -> Result<(), FileWatchError> {
        self.begin_shutdown().join()
    }

    /// Sends the nonblocking shutdown command and transfers join ownership.
    ///
    /// This method performs no native teardown or thread join. The returned
    /// handle is the unique observable owner of the pending stop and must be
    /// retained until [`FileWatchStopHandle::join`] is called. This split lets
    /// renderer code atomically gather active and already-retiring watchers
    /// into one background shutdown barrier.
    #[must_use]
    pub fn begin_stop(mut self) -> FileWatchStopHandle {
        self.begin_shutdown()
    }

    /// Reports whether this handle still owns a joinable service thread.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.worker.is_some()
    }

    fn begin_shutdown(&mut self) -> FileWatchStopHandle {
        if let Some(commands) = self.commands.take() {
            let _send_result = commands.send(ServiceCommand::Shutdown);
        }
        FileWatchStopHandle {
            worker: self.worker.take(),
        }
    }
}

impl Drop for FileWatchService {
    fn drop(&mut self) {
        if let Err(error) = self.begin_shutdown().join() {
            eprintln!("Umark file-watch shutdown failed: {error}");
        }
    }
}

/// Unique, joinable ownership of a native file-watch shutdown.
///
/// The shutdown command has already been sent when this value is created.
/// Polling [`Self::is_finished`] never blocks; [`Self::join`] may block and is
/// intended for an explicit blocking/background boundary. Dropping the handle
/// joins as a leak-prevention fallback so no native owner thread is orphaned.
pub struct FileWatchStopHandle {
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for FileWatchStopHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FileWatchStopHandle")
            .field("finished", &self.is_finished())
            .finish_non_exhaustive()
    }
}

impl FileWatchStopHandle {
    /// Reports whether joining is known not to wait for worker execution.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Joins the native owner thread and reports a worker panic.
    ///
    /// Calling code should place this operation on a blocking executor unless
    /// [`Self::is_finished`] already returned `true`.
    pub fn join(mut self) -> Result<(), FileWatchError> {
        self.join_worker()
    }

    fn join_worker(&mut self) -> Result<(), FileWatchError> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        worker.join().map_err(|_| FileWatchError::WorkerPanicked)
    }
}

impl Drop for FileWatchStopHandle {
    fn drop(&mut self) {
        if let Err(error) = self.join_worker() {
            eprintln!("Umark file-watch stop-handle join failed: {error}");
        }
    }
}

fn run_service_worker(
    commands: Receiver<ServiceCommand>,
    events: SyncSender<FileWatchEvent>,
    statuses: Sender<FileWatchServiceStatus>,
    overflow: Arc<Mutex<OverflowState>>,
) {
    #[cfg(test)]
    ACTIVE_WATCH_WORKERS.fetch_add(1, Ordering::SeqCst);

    let mut watcher: Option<notify::RecommendedWatcher> = None;
    while let Ok(command) = commands.recv() {
        match command {
            ServiceCommand::Reconfigure { configuration } => {
                let token = configuration.token();
                let result = build_watcher(&configuration, events.clone(), Arc::clone(&overflow));
                match result {
                    Ok(replacement) => {
                        let installed = overflow.lock().map(|mut state| {
                            state.installed = Some(token);
                        });
                        if installed.is_ok() {
                            watcher = replacement;
                            let _status_result =
                                statuses.send(FileWatchServiceStatus::Reconfigured { token });
                        } else {
                            let _status_result =
                                statuses.send(FileWatchServiceStatus::ReconfigurationFailed {
                                    token,
                                    message: FileWatchError::OverflowStatePoisoned.to_string(),
                                });
                        }
                    }
                    Err(error) => {
                        let _status_result =
                            statuses.send(FileWatchServiceStatus::ReconfigurationFailed {
                                token,
                                message: error.to_string(),
                            });
                    }
                }
            }
            ServiceCommand::Shutdown => break,
        }
    }
    drop(watcher);

    #[cfg(test)]
    ACTIVE_WATCH_WORKERS.fetch_sub(1, Ordering::SeqCst);
}

fn build_watcher(
    configuration: &FileWatchConfiguration,
    events: SyncSender<FileWatchEvent>,
    overflow: Arc<Mutex<OverflowState>>,
) -> Result<Option<notify::RecommendedWatcher>, FileWatchError> {
    let registrations = native_registrations(configuration)?;
    if registrations.is_empty() {
        return Ok(None);
    }
    let callback_configuration = configuration.clone();
    let mut watcher = notify::recommended_watcher(move |result| match result {
        Ok(event) => {
            if let Some(event) = translate_notify_event(&callback_configuration, event) {
                send_callback_event(&events, event, &overflow);
            }
        }
        Err(error) => {
            let event = FileWatchEvent::backend_error(&callback_configuration, error);
            send_callback_event(&events, event, &overflow);
        }
    })
    .map_err(|error| FileWatchError::Backend {
        operation: "create watcher",
        message: error.to_string(),
    })?;
    for (path, recursive) in registrations {
        let mode = if recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        watcher
            .watch(&path, mode)
            .map_err(|error| FileWatchError::Backend {
                operation: "register path",
                message: format!("{path:?}: {error}"),
            })?;
    }
    Ok(Some(watcher))
}

fn send_callback_event(
    events: &SyncSender<FileWatchEvent>,
    event: FileWatchEvent,
    overflow: &Mutex<OverflowState>,
) {
    if let Err(TrySendError::Full(event)) = events.try_send(event) {
        let token = FileWatchConfigurationToken {
            coordinator_id: event.coordinator_id,
            generation: event.generation,
        };
        match overflow.lock() {
            Ok(mut state) => {
                if !state.tokens.contains(&token) {
                    if state.tokens.len() < MAX_OVERFLOW_TOKENS {
                        state.tokens.push(token);
                    } else {
                        state.saturated = true;
                    }
                }
            }
            Err(_) => {
                eprintln!("Umark file-watch overflow state was poisoned");
            }
        }
    }
}

fn native_registrations(
    configuration: &FileWatchConfiguration,
) -> Result<BTreeMap<PathBuf, bool>, FileWatchError> {
    let mut registrations = BTreeMap::new();
    for target in &configuration.targets {
        let (path, recursive) = match target {
            FileWatchTarget::WorkspaceRoot(path) => (path.clone(), true),
            FileWatchTarget::LooseFile(path) => {
                let parent = path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .ok_or_else(|| FileWatchError::MissingParent { path: path.clone() })?;
                (parent.to_path_buf(), false)
            }
        };
        registrations
            .entry(path)
            .and_modify(|existing| *existing |= recursive)
            .or_insert(recursive);
    }
    let recursive_roots = registrations
        .iter()
        .filter_map(|(path, recursive)| recursive.then_some(path.clone()))
        .collect::<Vec<_>>();
    registrations.retain(|path, recursive| {
        *recursive
            || !recursive_roots
                .iter()
                .any(|root| path != root && path.starts_with(root))
    });
    Ok(registrations)
}

fn translate_notify_event(
    configuration: &FileWatchConfiguration,
    event: notify::Event,
) -> Option<FileWatchEvent> {
    let kind = if event.need_rescan() {
        FileWatchEventKind::RescanRequired
    } else {
        match event.kind {
            EventKind::Access(_) => return None,
            EventKind::Create(_) => FileWatchEventKind::Create,
            EventKind::Modify(ModifyKind::Name(mode)) => {
                FileWatchEventKind::Rename(rename_mode(mode))
            }
            EventKind::Modify(_) => FileWatchEventKind::Modify,
            EventKind::Remove(_) => FileWatchEventKind::Remove,
            EventKind::Any | EventKind::Other => FileWatchEventKind::RescanRequired,
        }
    };
    Some(configuration.event(kind, event.paths))
}

const fn rename_mode(mode: RenameMode) -> FileWatchRenameMode {
    match mode {
        RenameMode::From => FileWatchRenameMode::From,
        RenameMode::To => FileWatchRenameMode::To,
        RenameMode::Both => FileWatchRenameMode::Both,
        RenameMode::Any | RenameMode::Other => FileWatchRenameMode::Unknown,
    }
}

/// Final disk-facing classification after a blocking exact-revision probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExternalFileState {
    /// The disk bytes still match the revision owned by the document session.
    InSync,
    /// Disk bytes differ from the session's exact revision.
    ChangedOnDisk {
        /// Exact SHA-256 plus byte-length identity currently on disk.
        revision: FileRevision,
    },
    /// The observed file no longer exists.
    DeletedOnDisk,
    /// Metadata or file bytes could not be inspected safely.
    Inaccessible,
}

/// Result of a blocking external-file revision probe.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExternalFileProbe {
    state: ExternalFileState,
    diagnostic: Option<String>,
}

impl ExternalFileProbe {
    /// Returns the disk-facing state.
    #[must_use]
    pub const fn state(&self) -> ExternalFileState {
        self.state
    }

    /// Returns a non-content diagnostic for inaccessible paths.
    #[must_use]
    pub fn diagnostic(&self) -> Option<&str> {
        self.diagnostic.as_deref()
    }
}

/// Reads and hashes a watched file on the caller's blocking executor.
///
/// This is deliberately separate from the native watcher callback. Exact hash
/// identity, rather than event kind or modification time, decides whether the
/// file is still synchronized.
#[must_use]
pub fn probe_external_file_blocking(path: &Path, expected: FileRevision) -> ExternalFileProbe {
    match read_file_revision_capped_blocking(path, MAX_UTF8_FILE_BYTES) {
        Ok(revision) if revision == expected => ExternalFileProbe {
            state: ExternalFileState::InSync,
            diagnostic: None,
        },
        Ok(revision) => ExternalFileProbe {
            state: ExternalFileState::ChangedOnDisk { revision },
            diagnostic: None,
        },
        Err(FileIoError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            ExternalFileProbe {
                state: ExternalFileState::DeletedOnDisk,
                diagnostic: None,
            }
        }
        Err(FileIoError::FileTooLarge { .. }) => ExternalFileProbe {
            state: ExternalFileState::Inaccessible,
            diagnostic: Some(format!(
                "watched file exceeds the {} byte document limit: {path:?}",
                MAX_UTF8_FILE_BYTES
            )),
        },
        Err(error) => ExternalFileProbe {
            state: ExternalFileState::Inaccessible,
            diagnostic: Some(error.to_string()),
        },
    }
}

#[derive(Clone, Copy, Debug)]
struct SelfSaveRecord {
    revision: FileRevision,
    save_generation: u64,
    expires_at: Instant,
}

/// Exact-revision classification for a post-save watcher notification.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelfSaveClassification {
    /// No unexpired successful save was registered for the path.
    NoRecord,
    /// Observed bytes exactly match a registered successful save.
    SelfSave {
        /// Save coordinator generation that committed these exact bytes.
        save_generation: u64,
    },
    /// A record existed, but the observed content hash/length did not match.
    ExternalChange,
}

/// Final classification after exact disk probing and self-save arbitration.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfirmedFileWatchState {
    /// Disk still matches the persistence session, independent of TTL.
    InSync,
    /// Disk matches exact bytes recently committed by Umark.
    SelfSave {
        /// Save coordinator generation that committed those bytes.
        save_generation: u64,
    },
    /// A real external state remains for reload/conflict handling.
    External(ExternalFileState),
}

/// Short-lived exact-content evidence for suppressing Umark's own save events.
#[derive(Debug)]
pub struct SelfSaveRegistry {
    lifetime: Duration,
    records: HashMap<PathBuf, SelfSaveRecord>,
}

impl Default for SelfSaveRegistry {
    fn default() -> Self {
        Self::new(DEFAULT_SELF_SAVE_WINDOW)
    }
}

impl SelfSaveRegistry {
    /// Creates a registry with an explicit short evidence lifetime.
    #[must_use]
    pub fn new(lifetime: Duration) -> Self {
        Self {
            lifetime,
            records: HashMap::new(),
        }
    }

    /// Records an accepted successful save and its exact committed revision.
    pub fn record_successful_save(
        &mut self,
        path: &Path,
        revision: FileRevision,
        save_generation: SaveGeneration,
        now: Instant,
    ) -> Result<(), FileWatchError> {
        self.record_raw(path, revision, save_generation.get(), now)
    }

    /// Classifies a newly probed disk revision using both lifetime and hash.
    ///
    /// A matching time window alone is never sufficient. A missing file is an
    /// external change even if Umark saved the same path moments earlier.
    pub fn classify(
        &mut self,
        path: &Path,
        observed: Option<FileRevision>,
        now: Instant,
    ) -> Result<SelfSaveClassification, FileWatchError> {
        self.prune(now);
        let path = normalize_absolute_path(path)?;
        let Some(record) = self.records.get(&path).copied() else {
            return Ok(SelfSaveClassification::NoRecord);
        };
        if observed == Some(record.revision) {
            self.records.remove(&path);
            Ok(SelfSaveClassification::SelfSave {
                save_generation: record.save_generation,
            })
        } else {
            self.records.remove(&path);
            Ok(SelfSaveClassification::ExternalChange)
        }
    }

    /// Combines a blocking exact-revision probe with short-lived save evidence.
    ///
    /// `InSync` always wins even after suppression evidence expires: matching
    /// the persistence session's current SHA-256 identity is independently
    /// authoritative. TTL is consulted only when the probed disk revision
    /// differs from that session identity.
    pub fn classify_probe(
        &mut self,
        path: &Path,
        probe: &ExternalFileProbe,
        now: Instant,
    ) -> Result<ConfirmedFileWatchState, FileWatchError> {
        match probe.state {
            ExternalFileState::InSync => {
                let _removed = self.remove(path)?;
                Ok(ConfirmedFileWatchState::InSync)
            }
            ExternalFileState::ChangedOnDisk { revision } => {
                match self.classify(path, Some(revision), now)? {
                    SelfSaveClassification::SelfSave { save_generation } => {
                        Ok(ConfirmedFileWatchState::SelfSave { save_generation })
                    }
                    SelfSaveClassification::NoRecord | SelfSaveClassification::ExternalChange => {
                        Ok(ConfirmedFileWatchState::External(probe.state))
                    }
                }
            }
            ExternalFileState::DeletedOnDisk | ExternalFileState::Inaccessible => {
                let _removed = self.remove(path)?;
                Ok(ConfirmedFileWatchState::External(probe.state))
            }
        }
    }

    /// Removes expired evidence and returns the number of remaining records.
    pub fn prune(&mut self, now: Instant) -> usize {
        self.records.retain(|_, record| record.expires_at > now);
        self.records.len()
    }

    /// Removes evidence for a closed or retargeted document session.
    pub fn remove(&mut self, path: &Path) -> Result<bool, FileWatchError> {
        let path = normalize_absolute_path(path)?;
        Ok(self.records.remove(&path).is_some())
    }

    fn record_raw(
        &mut self,
        path: &Path,
        revision: FileRevision,
        save_generation: u64,
        now: Instant,
    ) -> Result<(), FileWatchError> {
        let path = normalize_absolute_path(path)?;
        self.prune(now);
        self.records.insert(
            path,
            SelfSaveRecord {
                revision,
                save_generation,
                expires_at: now + self.lifetime,
            },
        );
        Ok(())
    }
}

#[cfg(test)]
static ACTIVE_WATCH_WORKERS: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static WATCH_SERVICE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use umark_document::{FileContentHash, read_file_revision_blocking};

    use super::*;

    const WATCH_SERVICE_TEST_TIMEOUT: Duration = Duration::from_secs(10);
    const WATCH_SERVICE_TEST_POLL_INTERVAL: Duration = Duration::from_millis(10);

    fn scratch_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-file-watch-{}-{label}-{nanos}",
            std::process::id()
        ))
    }

    fn revision(fill: u8, byte_len: u64) -> FileRevision {
        FileRevision::new(FileContentHash::from_bytes([fill; 32]), byte_len)
    }

    fn assert_send_static<T: Send + 'static>() {}
    fn assert_send_sync<T: Send + Sync>() {}

    fn activate_targets(
        coordinator: &mut FileWatchCoordinator,
        targets: impl IntoIterator<Item = FileWatchTarget>,
    ) -> Result<FileWatchConfiguration, Box<dyn Error>> {
        let configuration = coordinator.prepare_targets(targets)?;
        if coordinator.activate_configuration(&configuration) != FileWatchActivation::Activated {
            return Err("prepared watch configuration was not activated".into());
        }
        let reconciliation = coordinator.drain_ready(Instant::now());
        if reconciliation.len() != 1
            || !matches!(
                reconciliation[0].kind(),
                NormalizedFileEventKind::RescanRequired
            )
        {
            return Err("watch activation did not produce exact reconciliation evidence".into());
        }
        Ok(configuration)
    }

    fn wait_for_status(
        service: &FileWatchService,
        token: FileWatchConfigurationToken,
    ) -> Result<FileWatchServiceStatus, Box<dyn Error>> {
        let started_at = Instant::now();
        let deadline = started_at + WATCH_SERVICE_TEST_TIMEOUT;
        let mut unrelated_statuses = Vec::new();
        loop {
            for status in service.poll_statuses()? {
                let matches_token = match &status {
                    FileWatchServiceStatus::Reconfigured { token: observed }
                    | FileWatchServiceStatus::ReconfigurationFailed {
                        token: observed, ..
                    } => *observed == token,
                };
                if matches_token {
                    return Ok(status);
                }
                unrelated_statuses.push(status);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "timed out after {:?} waiting for native watch configuration {token:?}; \
                     service_running={}; unrelated_statuses={unrelated_statuses:?}",
                    started_at.elapsed(),
                    service.is_running()
                )
                .into());
            }
            thread::sleep(WATCH_SERVICE_TEST_POLL_INTERVAL);
        }
    }

    #[test]
    fn event_and_completion_types_cross_executor_boundaries() {
        assert_send_static::<FileWatchEvent>();
        assert_send_sync::<NormalizedFileEvent>();
        assert_send_sync::<ExternalFileProbe>();
        assert_send_static::<FileWatchService>();
        assert_send_static::<FileWatchStopHandle>();
    }

    #[test]
    fn debounce_range_is_strict() {
        assert!(matches!(
            FileWatchCoordinator::with_debounce(Duration::from_millis(99)),
            Err(FileWatchError::InvalidDebounce { .. })
        ));
        assert!(FileWatchCoordinator::with_debounce(MIN_FILE_WATCH_DEBOUNCE).is_ok());
        assert!(FileWatchCoordinator::with_debounce(MAX_FILE_WATCH_DEBOUNCE).is_ok());
        assert!(matches!(
            FileWatchCoordinator::with_debounce(Duration::from_millis(251)),
            Err(FileWatchError::InvalidDebounce { .. })
        ));
    }

    #[test]
    fn modify_events_normalize_and_debounce_without_io() -> Result<(), Box<dyn Error>> {
        let root = scratch_path("normalize");
        let mut coordinator = FileWatchCoordinator::new()?;
        let configuration =
            activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(&root)])?;
        let now = Instant::now();
        let event = configuration.event(
            FileWatchEventKind::Modify,
            [root.join("folder").join("..").join("note.md")],
        );
        assert_eq!(coordinator.accept(event, now), FileWatchAcceptance::Queued);
        assert!(coordinator.drain_ready(now).is_empty());
        let ready = coordinator.drain_ready(now + DEFAULT_FILE_WATCH_DEBOUNCE);
        assert_eq!(ready.len(), 1);
        assert_eq!(
            ready[0].primary_path(),
            Some(root.join("note.md").as_path())
        );
        assert!(matches!(ready[0].kind(), NormalizedFileEventKind::Modified));
        Ok(())
    }

    #[test]
    fn duplicate_modify_extends_one_pending_event() -> Result<(), Box<dyn Error>> {
        let root = scratch_path("duplicate");
        let path = root.join("note.md");
        let mut coordinator = FileWatchCoordinator::new()?;
        let configuration =
            activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(root)])?;
        let now = Instant::now();
        assert_eq!(
            coordinator.accept(
                configuration.event(FileWatchEventKind::Modify, [path.clone()]),
                now,
            ),
            FileWatchAcceptance::Queued
        );
        assert_eq!(
            coordinator.accept(
                configuration.event(FileWatchEventKind::Modify, [path]),
                now + Duration::from_millis(75),
            ),
            FileWatchAcceptance::Coalesced
        );
        assert!(
            coordinator
                .drain_ready(now + DEFAULT_FILE_WATCH_DEBOUNCE)
                .is_empty()
        );
        assert_eq!(
            coordinator
                .drain_ready(now + Duration::from_millis(225))
                .len(),
            1
        );
        Ok(())
    }

    #[test]
    fn structural_event_order_is_preserved() -> Result<(), Box<dyn Error>> {
        let root = scratch_path("order");
        let from = root.join("before.md");
        let to = root.join("after.md");
        let mut coordinator = FileWatchCoordinator::new()?;
        let configuration =
            activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(root)])?;
        let now = Instant::now();
        let events = [
            configuration.event(FileWatchEventKind::Create, [from.clone()]),
            configuration.event(
                FileWatchEventKind::Rename(FileWatchRenameMode::Both),
                [from, to.clone()],
            ),
            configuration.event(FileWatchEventKind::Remove, [to]),
        ];
        for event in events {
            assert_eq!(coordinator.accept(event, now), FileWatchAcceptance::Queued);
        }
        let ready = coordinator.drain_ready(now + DEFAULT_FILE_WATCH_DEBOUNCE);
        assert_eq!(ready.len(), 3);
        assert!(matches!(ready[0].kind(), NormalizedFileEventKind::Created));
        assert!(matches!(
            ready[1].kind(),
            NormalizedFileEventKind::Renamed { .. }
        ));
        assert!(matches!(ready[2].kind(), NormalizedFileEventKind::Removed));
        Ok(())
    }

    #[test]
    fn structural_event_is_a_modify_coalescing_barrier() -> Result<(), Box<dyn Error>> {
        let root = scratch_path("barrier");
        let path = root.join("note.md");
        let mut coordinator = FileWatchCoordinator::new()?;
        let configuration =
            activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(root)])?;
        let now = Instant::now();
        let events = [
            configuration.event(FileWatchEventKind::Modify, [path.clone()]),
            configuration.event(FileWatchEventKind::Remove, [path.clone()]),
            configuration.event(FileWatchEventKind::Create, [path.clone()]),
            configuration.event(FileWatchEventKind::Modify, [path]),
        ];
        for event in events {
            assert_eq!(coordinator.accept(event, now), FileWatchAcceptance::Queued);
        }
        let ready = coordinator.drain_ready(now + DEFAULT_FILE_WATCH_DEBOUNCE);
        assert_eq!(ready.len(), 4);
        assert!(matches!(ready[0].kind(), NormalizedFileEventKind::Modified));
        assert!(matches!(ready[1].kind(), NormalizedFileEventKind::Removed));
        assert!(matches!(ready[2].kind(), NormalizedFileEventKind::Created));
        assert!(matches!(ready[3].kind(), NormalizedFileEventKind::Modified));
        Ok(())
    }

    #[test]
    fn generation_rejects_stale_root_switch_and_foreign_events() -> Result<(), Box<dyn Error>> {
        let first = scratch_path("first-root");
        let second = scratch_path("second-root");
        let mut coordinator = FileWatchCoordinator::new()?;
        let old = activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(&first)])?;
        let current =
            activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(&second)])?;
        let now = Instant::now();
        assert_eq!(
            coordinator.accept(
                old.event(FileWatchEventKind::Modify, [first.join("old.md")]),
                now,
            ),
            FileWatchAcceptance::StaleGeneration
        );

        let mut foreign = FileWatchCoordinator::new()?;
        let foreign_configuration =
            activate_targets(&mut foreign, [FileWatchTarget::workspace_root(&second)])?;
        assert_eq!(
            coordinator.accept(
                foreign_configuration
                    .event(FileWatchEventKind::Modify, [second.join("foreign.md")]),
                now,
            ),
            FileWatchAcceptance::ForeignCoordinator
        );
        assert_eq!(
            coordinator.accept(
                current.event(FileWatchEventKind::Modify, [second.join("current.md")]),
                now,
            ),
            FileWatchAcceptance::Queued
        );
        Ok(())
    }

    #[test]
    fn prepared_configuration_does_not_blind_the_active_generation() -> Result<(), Box<dyn Error>> {
        let first = scratch_path("active-before-status");
        let second = scratch_path("prepared-before-status");
        let mut coordinator = FileWatchCoordinator::new()?;
        let active = activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(&first)])?;
        let prepared = coordinator.prepare_targets([FileWatchTarget::workspace_root(&second)])?;
        let now = Instant::now();
        assert_eq!(
            coordinator.accept(
                active.event(FileWatchEventKind::Modify, [first.join("still-active.md")]),
                now,
            ),
            FileWatchAcceptance::Queued
        );
        assert_eq!(
            coordinator.activate_configuration(&prepared),
            FileWatchActivation::Activated
        );
        let reconciliation = coordinator.drain_ready(Instant::now());
        assert_eq!(reconciliation.len(), 1);
        assert!(matches!(
            reconciliation[0].kind(),
            NormalizedFileEventKind::RescanRequired
        ));
        assert_eq!(reconciliation[0].generation(), prepared.generation());
        assert_eq!(
            coordinator.accept(
                active.event(FileWatchEventKind::Modify, [first.join("now-stale.md")]),
                now,
            ),
            FileWatchAcceptance::StaleGeneration
        );
        Ok(())
    }

    #[test]
    fn activation_reconciles_events_lost_during_generation_handoff() -> Result<(), Box<dyn Error>> {
        let root = scratch_path("activation-reconciliation");
        let path = root.join("note.md");
        let mut coordinator = FileWatchCoordinator::new()?;
        let first = coordinator.prepare_targets([FileWatchTarget::workspace_root(&root)])?;
        assert_eq!(
            coordinator.activate_configuration(&first),
            FileWatchActivation::Activated
        );
        let _initial_reconciliation = coordinator.drain_ready(Instant::now());

        let now = Instant::now();
        assert_eq!(
            coordinator.accept(first.event(FileWatchEventKind::Modify, [path.clone()]), now,),
            FileWatchAcceptance::Queued
        );
        let replacement = coordinator.prepare_targets([FileWatchTarget::workspace_root(root)])?;
        assert_eq!(
            coordinator.activate_configuration(&replacement),
            FileWatchActivation::Activated
        );

        // Activation invalidates old-generation callback details, but never
        // loses the need to reconcile exact disk state.
        let ready = coordinator.drain_ready(Instant::now());
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].generation(), replacement.generation());
        assert!(matches!(
            ready[0].kind(),
            NormalizedFileEventKind::RescanRequired
        ));
        assert_eq!(
            coordinator.accept(first.event(FileWatchEventKind::Modify, [path]), now),
            FileWatchAcceptance::StaleGeneration
        );
        Ok(())
    }

    #[test]
    fn noisy_path_does_not_starve_unrelated_ready_event() -> Result<(), Box<dyn Error>> {
        let root = scratch_path("per-path-debounce");
        let noisy = root.join("noisy.md");
        let unrelated = root.join("unrelated.md");
        let mut coordinator = FileWatchCoordinator::new()?;
        let configuration =
            activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(root)])?;
        let now = Instant::now();
        assert_eq!(
            coordinator.accept(
                configuration.event(FileWatchEventKind::Modify, [noisy.clone()]),
                now,
            ),
            FileWatchAcceptance::Queued
        );
        assert_eq!(
            coordinator.accept(
                configuration.event(FileWatchEventKind::Modify, [unrelated.clone()]),
                now,
            ),
            FileWatchAcceptance::Queued
        );
        assert_eq!(
            coordinator.accept(
                configuration.event(FileWatchEventKind::Modify, [noisy]),
                now + Duration::from_millis(149),
            ),
            FileWatchAcceptance::Coalesced
        );

        let ready = coordinator.drain_ready(now + DEFAULT_FILE_WATCH_DEBOUNCE);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].primary_path(), Some(unrelated.as_path()));
        assert_eq!(
            coordinator.next_deadline(),
            Some(now + Duration::from_millis(299))
        );
        Ok(())
    }

    #[test]
    fn closed_loose_watch_and_closed_coordinator_reject_events() -> Result<(), Box<dyn Error>> {
        let file = scratch_path("loose.md");
        let mut coordinator = FileWatchCoordinator::new()?;
        let open = activate_targets(&mut coordinator, [FileWatchTarget::loose_file(&file)])?;
        let closed_tab_configuration = activate_targets(&mut coordinator, [])?;
        let now = Instant::now();
        assert_eq!(
            coordinator.accept(open.event(FileWatchEventKind::Modify, [file.clone()]), now,),
            FileWatchAcceptance::StaleGeneration
        );
        assert_eq!(
            coordinator.accept(
                closed_tab_configuration.event(FileWatchEventKind::Modify, [file.clone()]),
                now,
            ),
            FileWatchAcceptance::OutsideTargets
        );
        coordinator.close();
        assert_eq!(
            coordinator.accept(
                closed_tab_configuration.event(FileWatchEventKind::Modify, [file]),
                now,
            ),
            FileWatchAcceptance::Closed
        );
        assert!(matches!(
            coordinator.prepare_targets([]),
            Err(FileWatchError::CoordinatorClosed)
        ));
        Ok(())
    }

    #[test]
    #[ignore = "run through scripts/run-stability-soak.sh"]
    fn watcher_generation_soak_is_latest_only_and_queue_bounded() -> Result<(), Box<dyn Error>> {
        let seed = std::env::var("UMARK_SOAK_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x554d_4152_4b14_0003);
        let root = scratch_path("generation-soak");
        let file = root.join("note.md");
        let mut coordinator = FileWatchCoordinator::new()?;
        let mut configurations = Vec::with_capacity(500);
        for _ in 0..500 {
            let configuration =
                coordinator.prepare_targets([FileWatchTarget::workspace_root(root.clone())])?;
            assert_eq!(
                coordinator.activate_configuration(&configuration),
                FileWatchActivation::Activated
            );
            assert_eq!(coordinator.drain_ready(Instant::now()).len(), 1);
            configurations.push(configuration);
        }
        let latest = configurations
            .pop()
            .ok_or("watcher soak needs configurations")?;
        let now = Instant::now();
        for stale in configurations.into_iter().rev() {
            assert_eq!(
                coordinator.accept(stale.event(FileWatchEventKind::Modify, [file.clone()]), now,),
                FileWatchAcceptance::StaleGeneration
            );
        }
        for _ in 0..1_000 {
            assert!(matches!(
                coordinator.accept(
                    latest.event(FileWatchEventKind::Modify, [file.clone()]),
                    now,
                ),
                FileWatchAcceptance::Queued | FileWatchAcceptance::Coalesced
            ));
        }
        let ready = coordinator.drain_ready(now + DEFAULT_FILE_WATCH_DEBOUNCE);
        assert_eq!(ready.len(), 1, "duplicate modifies must stay coalesced");
        coordinator.close();
        assert_eq!(
            coordinator.accept(latest.event(FileWatchEventKind::Modify, [file]), now),
            FileWatchAcceptance::Closed
        );
        eprintln!("WatcherSoakF1 seed={seed} generations=500 events=1000 pendingMax=1");
        Ok(())
    }

    #[test]
    fn loose_parent_registration_is_deduplicated() -> Result<(), Box<dyn Error>> {
        let parent = scratch_path("loose-parent");
        let mut coordinator = FileWatchCoordinator::new()?;
        let configuration = activate_targets(
            &mut coordinator,
            [
                FileWatchTarget::loose_file(parent.join("one.md")),
                FileWatchTarget::loose_file(parent.join("two.md")),
            ],
        )?;
        let registrations = native_registrations(&configuration)?;
        assert_eq!(registrations.len(), 1);
        assert_eq!(registrations.get(&parent), Some(&false));
        Ok(())
    }

    #[test]
    fn service_reconfigures_and_joins_without_worker_leak() -> Result<(), Box<dyn Error>> {
        let _guard = WATCH_SERVICE_TEST_LOCK
            .lock()
            .map_err(|_| "watch-service test lock was poisoned")?;
        let root = scratch_path("service");
        fs::create_dir_all(&root)?;
        let baseline = ACTIVE_WATCH_WORKERS.load(Ordering::SeqCst);
        let mut coordinator = FileWatchCoordinator::new()?;
        let configuration =
            coordinator.prepare_targets([FileWatchTarget::workspace_root(&root)])?;
        let service = FileWatchService::start()?;
        service.submit_configuration(configuration.clone())?;
        assert_eq!(
            wait_for_status(&service, configuration.token())?,
            FileWatchServiceStatus::Reconfigured {
                token: configuration.token(),
            }
        );
        assert_eq!(
            coordinator.activate_configuration(&configuration),
            FileWatchActivation::Activated
        );
        assert!(service.is_running());
        let empty = coordinator.prepare_targets([])?;
        service.submit_configuration(empty.clone())?;
        assert_eq!(
            wait_for_status(&service, empty.token())?,
            FileWatchServiceStatus::Reconfigured {
                token: empty.token(),
            }
        );
        assert_eq!(
            coordinator.activate_configuration(&empty),
            FileWatchActivation::Activated
        );
        service.stop()?;
        assert_eq!(ACTIVE_WATCH_WORKERS.load(Ordering::SeqCst), baseline);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn begin_stop_transfers_unique_join_ownership_without_a_worker_leak()
    -> Result<(), Box<dyn Error>> {
        let _guard = WATCH_SERVICE_TEST_LOCK
            .lock()
            .map_err(|_| "watch-service test lock was poisoned")?;
        let baseline = ACTIVE_WATCH_WORKERS.load(Ordering::SeqCst);
        let service = FileWatchService::start()?;
        let stop = service.begin_stop();

        stop.join()?;

        assert_eq!(ACTIVE_WATCH_WORKERS.load(Ordering::SeqCst), baseline);
        Ok(())
    }

    #[test]
    fn stop_handle_drop_is_a_join_fallback() -> Result<(), Box<dyn Error>> {
        let _guard = WATCH_SERVICE_TEST_LOCK
            .lock()
            .map_err(|_| "watch-service test lock was poisoned")?;
        let baseline = ACTIVE_WATCH_WORKERS.load(Ordering::SeqCst);
        let service = FileWatchService::start()?;

        drop(service.begin_stop());

        assert_eq!(ACTIVE_WATCH_WORKERS.load(Ordering::SeqCst), baseline);
        Ok(())
    }

    #[test]
    fn bounded_callback_overflow_becomes_rescan_evidence() -> Result<(), Box<dyn Error>> {
        let root = scratch_path("overflow");
        let mut coordinator = FileWatchCoordinator::new()?;
        let configuration =
            activate_targets(&mut coordinator, [FileWatchTarget::workspace_root(&root)])?;
        let (sender, receiver) = mpsc::sync_channel(1);
        let overflow = Mutex::new(OverflowState::default());
        send_callback_event(
            &sender,
            configuration.event(FileWatchEventKind::Modify, [root.join("one.md")]),
            &overflow,
        );
        send_callback_event(
            &sender,
            configuration.event(FileWatchEventKind::Modify, [root.join("two.md")]),
            &overflow,
        );
        assert!(receiver.try_recv().is_ok());
        let state = overflow
            .lock()
            .map_err(|_| "overflow test state was poisoned")?;
        assert_eq!(state.tokens, vec![configuration.token()]);
        Ok(())
    }

    #[test]
    fn drop_also_joins_the_worker() -> Result<(), Box<dyn Error>> {
        let _guard = WATCH_SERVICE_TEST_LOCK
            .lock()
            .map_err(|_| "watch-service test lock was poisoned")?;
        let baseline = ACTIVE_WATCH_WORKERS.load(Ordering::SeqCst);
        {
            let service = FileWatchService::start()?;
            assert!(service.is_running());
        }
        assert_eq!(ACTIVE_WATCH_WORKERS.load(Ordering::SeqCst), baseline);
        Ok(())
    }

    #[test]
    fn external_probe_uses_exact_content_hash_and_detects_delete() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("probe.md");
        fs::write(&path, b"alpha")?;
        let expected = read_file_revision_blocking(&path)?;
        assert_eq!(
            probe_external_file_blocking(&path, expected).state(),
            ExternalFileState::InSync
        );
        fs::write(&path, b"bravo")?;
        let changed = probe_external_file_blocking(&path, expected);
        assert!(matches!(
            changed.state(),
            ExternalFileState::ChangedOnDisk { revision } if revision.byte_len() == expected.byte_len()
        ));
        fs::remove_file(&path)?;
        assert_eq!(
            probe_external_file_blocking(&path, expected).state(),
            ExternalFileState::DeletedOnDisk
        );
        Ok(())
    }

    #[test]
    fn external_probe_rejects_oversized_files_before_hashing() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("probe-oversized.md");
        let file = fs::File::create(&path)?;
        file.set_len(MAX_UTF8_FILE_BYTES + 1)?;
        let probe = probe_external_file_blocking(&path, revision(1, 0));
        assert_eq!(probe.state(), ExternalFileState::Inaccessible);
        assert!(
            probe
                .diagnostic()
                .is_some_and(|message| message.contains("document limit"))
        );
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn self_save_requires_exact_hash_not_only_lifetime_or_length() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("self-save.md");
        let now = Instant::now();
        let mut registry = SelfSaveRegistry::default();
        registry.record_raw(&path, revision(1, 5), 7, now)?;
        assert_eq!(
            registry.classify(&path, Some(revision(2, 5)), now)?,
            SelfSaveClassification::ExternalChange
        );
        registry.record_raw(&path, revision(1, 5), 8, now)?;
        assert_eq!(
            registry.classify(&path, Some(revision(1, 5)), now)?,
            SelfSaveClassification::SelfSave { save_generation: 8 }
        );
        Ok(())
    }

    #[test]
    fn expired_self_save_evidence_does_not_suppress() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("expired.md");
        let now = Instant::now();
        let mut registry = SelfSaveRegistry::new(Duration::from_millis(10));
        registry.record_raw(&path, revision(3, 4), 11, now)?;
        assert_eq!(
            registry.classify(&path, Some(revision(3, 4)), now + Duration::from_millis(10),)?,
            SelfSaveClassification::NoRecord
        );
        Ok(())
    }

    #[test]
    fn current_persistence_revision_is_in_sync_even_after_ttl_expiry() -> Result<(), Box<dyn Error>>
    {
        let path = scratch_path("current-after-expiry.md");
        let now = Instant::now();
        let mut registry = SelfSaveRegistry::new(Duration::from_millis(10));
        registry.record_raw(&path, revision(4, 7), 12, now)?;
        let probe = ExternalFileProbe {
            state: ExternalFileState::InSync,
            diagnostic: None,
        };
        assert_eq!(
            registry.classify_probe(&path, &probe, now + Duration::from_secs(1))?,
            ConfirmedFileWatchState::InSync
        );
        Ok(())
    }
}
