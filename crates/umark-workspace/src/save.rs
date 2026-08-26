//! Renderer-neutral coordination for safe document persistence.
//!
//! The coordinator owns identities, immutable save requests, and completion
//! arbitration. It deliberately owns no UI entity, executor, timer, mutable
//! document, or materialized Markdown string. Callers capture a
//! [`DocumentSnapshot`] and its exact [`DocumentSavePoint`] together, move the
//! resulting [`SaveJob`] to a blocking executor, then return the completion to
//! the originating session.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;
use umark_document::{
    AtomicSaveOutcome, DocumentBuffer, DocumentError, DocumentReloadOutcome, DocumentSavePoint,
    DocumentSnapshot, FileIoError, FileRevision, LoadedDocument, SavePrecondition, Selection,
    save_snapshot_atomic_blocking,
};

use crate::DocumentSessionId;
use crate::file_watch::ExternalFileState;

static NEXT_SAVE_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

/// A checked, monotonically increasing save-request generation.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SaveGeneration(u64);

impl SaveGeneration {
    /// Returns the process-local generation number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Opaque identity pairing a save job with its session and coordinator.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SaveTicket {
    coordinator_id: u64,
    session_id: DocumentSessionId,
    generation: SaveGeneration,
}

impl SaveTicket {
    /// Returns the document session that issued this ticket.
    #[must_use]
    pub const fn session_id(&self) -> DocumentSessionId {
        self.session_id
    }

    /// Returns the save-request generation.
    #[must_use]
    pub const fn generation(&self) -> SaveGeneration {
        self.generation
    }
}

/// A typed failure from save coordination or blocking persistence.
#[derive(Debug, Error)]
pub enum DocumentSaveError {
    /// A process-local coordinator identity could not advance without wrapping.
    #[error("save coordinator identity space is exhausted")]
    CoordinatorIdentityExhausted,

    /// A session-local save generation could not advance without wrapping.
    #[error("save generation is exhausted for document session {session_id:?} at {current}")]
    GenerationExhausted {
        /// Session whose generation was exhausted.
        session_id: DocumentSessionId,
        /// Last allocated generation.
        current: u64,
    },

    /// The persistence session has been closed permanently.
    #[error("document persistence session {session_id:?} is closed")]
    Closed {
        /// Closed process-local document session.
        session_id: DocumentSessionId,
    },

    /// A pathless Untitled document requires an explicit Save As destination.
    #[error("untitled document session {session_id:?} requires Save As before it can be saved")]
    SaveAsRequired {
        /// Pathless document session.
        session_id: DocumentSessionId,
    },

    /// The current path has an unresolved external change, deletion, or
    /// accessibility failure and cannot be saved with the normal precondition.
    #[error(
        "document session {session_id:?} cannot save while external file state is unresolved: {state:?}"
    )]
    UnresolvedExternalState {
        /// Affected process-local session.
        session_id: DocumentSessionId,
        /// Exact disk-facing state awaiting an explicit user decision.
        state: ExternalFileState,
    },

    /// An external reload cannot be adopted while a save candidate may still
    /// write or complete against the prior document state.
    #[error("document session {session_id:?} cannot adopt an external reload while saving")]
    ExternalReloadWhileSaving {
        /// Affected process-local session.
        session_id: DocumentSessionId,
    },

    /// Watcher evidence arrived while a save job or queued candidate still
    /// owns the prior disk identity and must be deferred by the caller.
    #[error("document session {session_id:?} must defer external file state while saving")]
    ExternalStateWhileSaving {
        /// Affected process-local session.
        session_id: DocumentSessionId,
    },

    /// A pathless Untitled document cannot receive disk-watch state.
    #[error("untitled document session {session_id:?} has no external file state")]
    ExternalStateForUntitled {
        /// Affected process-local session.
        session_id: DocumentSessionId,
    },

    /// A Umark-initiated rename or move cannot retarget a session while a save
    /// or another terminal persistence state owns its current path.
    #[error(
        "document session {session_id:?} cannot retarget after a file operation from its current persistence state"
    )]
    FileOperationRetargetBlocked {
        /// Affected process-local session.
        session_id: DocumentSessionId,
    },

    /// An in-sync acknowledgement did not match the session's exact known
    /// disk identity and therefore cannot clear conflict state.
    #[error(
        "document session {session_id:?} cannot acknowledge disk revision {observed:?} as in sync; expected {expected:?}"
    )]
    ExternalRevisionMismatch {
        /// Affected process-local session.
        session_id: DocumentSessionId,
        /// Session's exact known disk revision, if any.
        expected: Option<FileRevision>,
        /// Newly probed exact disk revision.
        observed: FileRevision,
    },

    /// The document core rejected a reload before persistence identity changed.
    #[error(transparent)]
    DocumentReload(#[from] DocumentError),

    /// The destination changed after it was loaded or last saved.
    #[error(
        "save conflict for {path}: expected {expected:?}, observed {disk_revision:?}; local text was not written"
    )]
    Conflict {
        /// Destination whose exact-byte precondition failed.
        path: PathBuf,
        /// Required destination identity.
        expected: SavePrecondition,
        /// Actual destination identity, or `None` when it disappeared.
        disk_revision: Option<FileRevision>,
    },

    /// Rename committed the new bytes but directory durability is uncertain.
    #[error(
        "save committed {path} as {committed_revision:?}, but parent-directory synchronization failed; durability is uncertain: {source}"
    )]
    CommittedButDirectorySyncFailed {
        /// Destination already replaced by the captured snapshot bytes.
        path: PathBuf,
        /// Exact identity of the bytes now visible at the destination.
        committed_revision: FileRevision,
        /// Parent-directory synchronization failure.
        #[source]
        source: io::Error,
    },

    /// A blocking file operation failed before committing new destination bytes.
    #[error(transparent)]
    FileOperation(#[from] FileIoError),
}

impl DocumentSaveError {
    /// Returns the disk revision observed by a precondition conflict.
    #[must_use]
    pub const fn conflict_disk_revision(&self) -> Option<Option<FileRevision>> {
        match self {
            Self::Conflict { disk_revision, .. } => Some(*disk_revision),
            _ => None,
        }
    }

    /// Returns a committed revision even when directory durability is unknown.
    ///
    /// A non-`None` value means the atomic rename already replaced the target;
    /// callers must not present this error as though the original file were
    /// still on disk.
    #[must_use]
    pub const fn committed_revision(&self) -> Option<FileRevision> {
        match self {
            Self::CommittedButDirectorySyncFailed {
                committed_revision, ..
            } => Some(*committed_revision),
            _ => None,
        }
    }
}

fn map_file_error(error: FileIoError) -> DocumentSaveError {
    match error {
        FileIoError::PreconditionFailed {
            path,
            expected,
            actual,
        } => DocumentSaveError::Conflict {
            path,
            expected,
            disk_revision: actual,
        },
        FileIoError::CommittedButDirectorySyncFailed {
            path,
            file_revision,
            source,
        } => DocumentSaveError::CommittedButDirectorySyncFailed {
            path,
            committed_revision: file_revision,
            source,
        },
        other => DocumentSaveError::FileOperation(other),
    }
}

struct SaveRequest {
    ticket: SaveTicket,
    snapshot: DocumentSnapshot,
    save_point: DocumentSavePoint,
    target: PathBuf,
    precondition: SavePrecondition,
}

impl fmt::Debug for SaveRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SaveRequest")
            .field("ticket", &self.ticket)
            .field("snapshot_revision", &self.snapshot.revision())
            .field("snapshot_bytes", &self.snapshot.len_bytes())
            .field("target", &self.target)
            .field("precondition", &self.precondition)
            .finish_non_exhaustive()
    }
}

impl SaveRequest {
    fn into_job(self) -> SaveJob {
        SaveJob {
            ticket: self.ticket,
            snapshot: self.snapshot,
            save_point: self.save_point,
            target: self.target,
            precondition: self.precondition,
        }
    }
}

/// A self-contained immutable save operation for a blocking executor.
///
/// The job streams the snapshot's Rope chunks through the document crate's
/// atomic writer. It never materializes the complete document.
pub struct SaveJob {
    ticket: SaveTicket,
    snapshot: DocumentSnapshot,
    save_point: DocumentSavePoint,
    target: PathBuf,
    precondition: SavePrecondition,
}

impl SaveJob {
    /// Executes atomic persistence on the caller's blocking worker.
    #[must_use]
    pub fn run(self) -> SaveCompletion {
        let result = save_snapshot_atomic_blocking(&self.target, &self.snapshot, self.precondition)
            .map_err(|error| Arc::new(map_file_error(error)));
        SaveCompletion {
            ticket: self.ticket,
            save_point: self.save_point,
            target: self.target,
            precondition: self.precondition,
            result,
        }
    }

    /// Returns the job's opaque arbitration ticket.
    #[must_use]
    pub const fn ticket(&self) -> &SaveTicket {
        &self.ticket
    }

    /// Returns the immutable snapshot captured for this exact save candidate.
    #[must_use]
    pub const fn snapshot(&self) -> &DocumentSnapshot {
        &self.snapshot
    }

    /// Returns the exact document save point paired with the snapshot.
    #[must_use]
    pub const fn save_point(&self) -> &DocumentSavePoint {
        &self.save_point
    }

    /// Returns the destination path without converting it to UTF-8.
    #[must_use]
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Returns the destination precondition checked immediately before rename.
    #[must_use]
    pub const fn precondition(&self) -> SavePrecondition {
        self.precondition
    }
}

impl fmt::Debug for SaveJob {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SaveJob")
            .field("ticket", &self.ticket)
            .field("snapshot_revision", &self.snapshot.revision())
            .field("snapshot_bytes", &self.snapshot.len_bytes())
            .field("target", &self.target)
            .field("precondition", &self.precondition)
            .finish_non_exhaustive()
    }
}

/// The exact result returned by one background save job.
pub struct SaveCompletion {
    ticket: SaveTicket,
    save_point: DocumentSavePoint,
    target: PathBuf,
    precondition: SavePrecondition,
    result: Result<AtomicSaveOutcome, Arc<DocumentSaveError>>,
}

impl SaveCompletion {
    /// Returns the ticket carried from the originating job.
    #[must_use]
    pub const fn ticket(&self) -> &SaveTicket {
        &self.ticket
    }

    /// Returns the exact save point paired with the bytes written by the job.
    #[must_use]
    pub const fn save_point(&self) -> &DocumentSavePoint {
        &self.save_point
    }

    /// Returns the destination used by the job.
    #[must_use]
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Returns the exact destination precondition used by the job.
    #[must_use]
    pub const fn precondition(&self) -> SavePrecondition {
        self.precondition
    }

    /// Borrows the save result without discarding its exact candidate.
    pub fn result(&self) -> Result<AtomicSaveOutcome, &DocumentSaveError> {
        self.result.as_ref().map_err(Arc::as_ref).copied()
    }

    /// Returns an owned shared error for UI state and diagnostics.
    #[must_use]
    pub fn error(&self) -> Option<Arc<DocumentSaveError>> {
        self.result.as_ref().err().cloned()
    }

    /// Returns the exact committed disk revision on success or uncertain
    /// directory durability.
    #[must_use]
    pub fn committed_revision(&self) -> Option<FileRevision> {
        match &self.result {
            Ok(outcome) => Some(outcome.file_revision()),
            Err(error) => error.committed_revision(),
        }
    }

    fn succeeded(&self) -> Option<AtomicSaveOutcome> {
        self.result.as_ref().ok().copied()
    }
}

impl fmt::Debug for SaveCompletion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SaveCompletion")
            .field("ticket", &self.ticket)
            .field("target", &self.target)
            .field("precondition", &self.precondition)
            .field("result", &self.result)
            .finish_non_exhaustive()
    }
}

/// Result of preparing a save request.
#[must_use]
#[derive(Debug)]
pub enum SavePreparation {
    /// No save was active, so this job must be scheduled now.
    Spawn(SaveJob),
    /// A save was active; this request replaced any older pending intent.
    PendingLatest {
        /// Ticket of the only job currently allowed to execute.
        active: SaveTicket,
        /// Ticket reserved for the latest immutable pending candidate.
        pending: SaveTicket,
    },
}

impl SavePreparation {
    /// Consumes the preparation and returns a schedulable job when present.
    #[must_use]
    pub fn into_job(self) -> Option<SaveJob> {
        match self {
            Self::Spawn(job) => Some(job),
            Self::PendingLatest { .. } => None,
        }
    }

    /// Returns the ticket for the current request, whether spawned or pending.
    #[must_use]
    pub const fn request_ticket(&self) -> &SaveTicket {
        match self {
            Self::Spawn(job) => job.ticket(),
            Self::PendingLatest { pending, .. } => pending,
        }
    }
}

/// Outcome of explicitly dropping an immutable save candidate that has not
/// started running yet.
///
/// This operation never cancels or invalidates the single job already in
/// flight. It exists for flows such as an explicit native "Don't Save" choice,
/// where a queued latest candidate must not be promoted after the active
/// atomic write finishes.
#[must_use]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PendingSaveDiscard {
    /// One pending-latest candidate was dropped before it became runnable.
    Discarded {
        /// Opaque ticket of the discarded candidate.
        ticket: SaveTicket,
    },
    /// No unstarted pending-latest candidate existed.
    NonePending,
}

/// Classification returned when a background completion reaches a coordinator.
#[must_use]
pub enum SaveAcceptance {
    /// The unique in-flight completion was accepted.
    Accepted {
        /// Completion for exactly the snapshot and save point that ran.
        completion: Box<SaveCompletion>,
        /// Latest pending request promoted only after this completion succeeded.
        follow_up: Option<Box<SaveJob>>,
    },
    /// The completion no longer represents the coordinator's active job.
    StaleGeneration,
    /// The completion belongs to another session or coordinator.
    ForeignCoordinator,
    /// The exact completion ticket was already accepted once.
    Duplicate,
    /// The owning persistence session was closed before completion arrived.
    Closed,
}

impl fmt::Debug for SaveAcceptance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Accepted {
                completion,
                follow_up,
            } => formatter
                .debug_struct("Accepted")
                .field("completion", completion)
                .field(
                    "follow_up_generation",
                    &follow_up.as_ref().map(|job| job.ticket().generation()),
                )
                .finish(),
            Self::StaleGeneration => formatter.write_str("StaleGeneration"),
            Self::ForeignCoordinator => formatter.write_str("ForeignCoordinator"),
            Self::Duplicate => formatter.write_str("Duplicate"),
            Self::Closed => formatter.write_str("Closed"),
        }
    }
}

/// Low-level single-flight save arbitration for one document session.
///
/// At most one returned [`SaveJob`] is runnable at a time. While it runs, each
/// new request replaces the previous pending candidate. A pending job is
/// released only after the active completion succeeds, so two writes for one
/// session cannot race each other.
#[derive(Debug)]
pub struct SaveCoordinator {
    coordinator_id: u64,
    session_id: DocumentSessionId,
    generation: u64,
    in_flight: Option<SaveTicket>,
    pending_latest: Option<SaveRequest>,
    last_accepted: Option<SaveTicket>,
    closed: bool,
}

impl SaveCoordinator {
    /// Creates a coordinator with a checked process-local identity.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentSaveError::CoordinatorIdentityExhausted`] if the
    /// process-local counter cannot advance without wrapping.
    pub fn new(session_id: DocumentSessionId) -> Result<Self, DocumentSaveError> {
        let coordinator_id = NEXT_SAVE_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| DocumentSaveError::CoordinatorIdentityExhausted)?;
        Ok(Self {
            coordinator_id,
            session_id,
            generation: 0,
            in_flight: None,
            pending_latest: None,
            last_accepted: None,
            closed: false,
        })
    }

    /// Captures a runnable request or replaces the pending-latest intent.
    ///
    /// The snapshot and save point must be the exact pair returned by
    /// `DocumentBuffer::snapshot_for_save`. This layer retains both without
    /// sampling mutable document state.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentSaveError::Closed`] after [`Self::close`], or
    /// [`DocumentSaveError::GenerationExhausted`] instead of wrapping.
    pub fn prepare(
        &mut self,
        snapshot: DocumentSnapshot,
        save_point: DocumentSavePoint,
        target: PathBuf,
        precondition: SavePrecondition,
    ) -> Result<SavePreparation, DocumentSaveError> {
        if self.closed {
            return Err(DocumentSaveError::Closed {
                session_id: self.session_id,
            });
        }
        let generation = self.next_generation()?;
        let ticket = SaveTicket {
            coordinator_id: self.coordinator_id,
            session_id: self.session_id,
            generation,
        };
        let request = SaveRequest {
            ticket: ticket.clone(),
            snapshot,
            save_point,
            target,
            precondition,
        };
        if let Some(active) = &self.in_flight {
            let active = active.clone();
            self.pending_latest = Some(request);
            Ok(SavePreparation::PendingLatest {
                active,
                pending: ticket,
            })
        } else {
            self.pending_latest = None;
            self.in_flight = Some(ticket);
            Ok(SavePreparation::Spawn(request.into_job()))
        }
    }

    /// Accepts only the unique completion for the currently runnable job.
    ///
    /// A successful completion promotes the latest pending request. Its
    /// precondition is chained to the just-written revision when it targets
    /// the same path. Failures retain the pending intent but do not trigger an
    /// automatic retry. A durability-uncertain completion is a failure for
    /// presentation even though its committed revision remains observable.
    pub fn accept(&mut self, completion: SaveCompletion) -> SaveAcceptance {
        if self.closed {
            return SaveAcceptance::Closed;
        }
        if completion.ticket.coordinator_id != self.coordinator_id
            || completion.ticket.session_id != self.session_id
        {
            return SaveAcceptance::ForeignCoordinator;
        }
        if self
            .last_accepted
            .as_ref()
            .is_some_and(|ticket| ticket == &completion.ticket)
        {
            return SaveAcceptance::Duplicate;
        }
        let is_current = self
            .in_flight
            .as_ref()
            .is_some_and(|ticket| ticket == &completion.ticket);
        if !is_current {
            return SaveAcceptance::StaleGeneration;
        }

        self.in_flight = None;
        self.last_accepted = Some(completion.ticket.clone());
        let follow_up = completion.succeeded().and_then(|outcome| {
            let mut pending = self.pending_latest.take()?;
            if pending.target == completion.target {
                pending.precondition = SavePrecondition::Unmodified(outcome.file_revision());
            }
            self.in_flight = Some(pending.ticket.clone());
            Some(pending.into_job())
        });
        SaveAcceptance::Accepted {
            completion: Box::new(completion),
            follow_up: follow_up.map(Box::new),
        }
    }

    /// Drops only the latest immutable request waiting behind an active job.
    ///
    /// The currently runnable job, its ticket, and its exact save point remain
    /// untouched. Consequently, accepting that active job after a discard can
    /// never promote the discarded candidate into a follow-up write.
    /// Repeated calls are safe and return [`PendingSaveDiscard::NonePending`].
    pub fn discard_pending_latest(&mut self) -> PendingSaveDiscard {
        self.pending_latest
            .take()
            .map_or(PendingSaveDiscard::NonePending, |request| {
                PendingSaveDiscard::Discarded {
                    ticket: request.ticket,
                }
            })
    }

    /// Permanently closes the coordinator and drops all unscheduled requests.
    pub fn close(&mut self) {
        self.closed = true;
        self.in_flight = None;
        self.pending_latest = None;
    }

    /// Returns the latest allocated request generation.
    #[must_use]
    pub const fn generation(&self) -> SaveGeneration {
        SaveGeneration(self.generation)
    }

    /// Reports whether one actual background job is currently permitted.
    #[must_use]
    pub const fn has_in_flight_job(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Reports whether a newer immutable candidate is waiting behind the job.
    #[must_use]
    pub const fn has_pending_latest(&self) -> bool {
        self.pending_latest.is_some()
    }

    /// Returns whether this coordinator rejects all future work.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    fn next_generation(&mut self) -> Result<SaveGeneration, DocumentSaveError> {
        let next =
            self.generation
                .checked_add(1)
                .ok_or(DocumentSaveError::GenerationExhausted {
                    session_id: self.session_id,
                    current: self.generation,
                })?;
        self.generation = next;
        Ok(SaveGeneration(next))
    }
}

/// Observable persistence state for a UI document session.
#[derive(Clone, Debug)]
pub enum DocumentPersistenceState {
    /// The UI's latest synchronization reported the document clean.
    Clean,
    /// The UI's latest synchronization reported the document dirty.
    Dirty,
    /// One save job is running; at most one newer candidate may be pending.
    Saving {
        /// Ticket for the actual job currently allowed to execute.
        ticket: SaveTicket,
    },
    /// Saving failed without a precondition conflict.
    SaveFailed {
        /// Shared typed failure suitable for UI state and diagnostics.
        error: Arc<DocumentSaveError>,
    },
    /// Atomic rename committed, but parent-directory durability is uncertain.
    DurabilityUncertain {
        /// Exact identity of the bytes already visible at the destination.
        committed_revision: FileRevision,
        /// Shared directory-sync failure for explicit user-visible reporting.
        error: Arc<DocumentSaveError>,
    },
    /// Disk identity no longer matches the session's exact precondition.
    Conflict {
        /// Actual disk revision, or `None` when the destination disappeared.
        disk_revision: Option<FileRevision>,
    },
    /// The owning tab/session has been closed permanently.
    Closed,
}

/// Renderer-neutral persistence state for one document UI session.
///
/// `document_dirty` is only a presentation synchronization hint. The single
/// source of truth remains `DocumentBuffer::is_dirty`; callers must recompute
/// it after acknowledging an accepted completion's exact save point.
#[derive(Debug)]
pub struct DocumentPersistenceSession {
    session_id: DocumentSessionId,
    target: Option<PathBuf>,
    file_revision: Option<FileRevision>,
    external_file_state: ExternalFileState,
    document_dirty: bool,
    state: DocumentPersistenceState,
    coordinator: SaveCoordinator,
}

impl DocumentPersistenceSession {
    /// Creates a clean session for a file whose exact disk revision was loaded.
    ///
    /// # Errors
    ///
    /// Returns a coordinator identity error if checked process-local identity
    /// allocation is exhausted.
    pub fn for_loaded_file(
        session_id: DocumentSessionId,
        target: PathBuf,
        file_revision: FileRevision,
    ) -> Result<Self, DocumentSaveError> {
        Self::new(session_id, Some(target), Some(file_revision))
    }

    /// Creates a clean session whose chosen target must still be absent.
    ///
    /// This supports a future untitled-document Save As flow without using an
    /// overwrite-permitting precondition.
    ///
    /// # Errors
    ///
    /// Returns a coordinator identity error if checked process-local identity
    /// allocation is exhausted.
    pub fn for_missing_target(
        session_id: DocumentSessionId,
        target: PathBuf,
    ) -> Result<Self, DocumentSaveError> {
        Self::new(session_id, Some(target), None)
    }

    /// Creates a clean pathless Untitled persistence session.
    ///
    /// Autosave must not invent a destination for this session. Explicit save
    /// uses [`Self::prepare_save_to`] after a Save As panel supplies a path.
    ///
    /// # Errors
    ///
    /// Returns a coordinator identity error if checked process-local identity
    /// allocation is exhausted.
    pub fn for_untitled(session_id: DocumentSessionId) -> Result<Self, DocumentSaveError> {
        Self::new(session_id, None, None)
    }

    fn new(
        session_id: DocumentSessionId,
        target: Option<PathBuf>,
        file_revision: Option<FileRevision>,
    ) -> Result<Self, DocumentSaveError> {
        Ok(Self {
            session_id,
            target,
            file_revision,
            external_file_state: ExternalFileState::InSync,
            document_dirty: false,
            state: DocumentPersistenceState::Clean,
            coordinator: SaveCoordinator::new(session_id)?,
        })
    }

    /// Synchronizes presentation state from `DocumentBuffer::is_dirty`.
    ///
    /// Saving, conflict, and failure states remain visible while active. A
    /// successful accepted completion should first be acknowledged against its
    /// exact save point and then synchronized through this method.
    pub fn set_document_dirty(&mut self, dirty: bool) {
        self.document_dirty = dirty;
        match &self.state {
            DocumentPersistenceState::Saving { .. }
            | DocumentPersistenceState::SaveFailed { .. }
            | DocumentPersistenceState::DurabilityUncertain { .. }
            | DocumentPersistenceState::Closed => {}
            DocumentPersistenceState::Conflict { .. }
            | DocumentPersistenceState::Clean
            | DocumentPersistenceState::Dirty => {
                self.state = if dirty && self.external_file_state != ExternalFileState::InSync {
                    DocumentPersistenceState::Conflict {
                        disk_revision: external_disk_revision(self.external_file_state),
                    }
                } else if dirty {
                    DocumentPersistenceState::Dirty
                } else {
                    DocumentPersistenceState::Clean
                };
            }
        }
    }

    /// Prepares a save to the session's current target and exact disk revision.
    ///
    /// # Errors
    ///
    /// Returns a checked coordinator error when closed or exhausted.
    pub fn prepare_save(
        &mut self,
        snapshot: DocumentSnapshot,
        save_point: DocumentSavePoint,
    ) -> Result<SavePreparation, DocumentSaveError> {
        if self.external_file_state != ExternalFileState::InSync {
            return Err(DocumentSaveError::UnresolvedExternalState {
                session_id: self.session_id,
                state: self.external_file_state,
            });
        }
        let target = self
            .target
            .clone()
            .ok_or(DocumentSaveError::SaveAsRequired {
                session_id: self.session_id,
            })?;
        let precondition = self
            .file_revision
            .map_or(SavePrecondition::Missing, SavePrecondition::Unmodified);
        self.prepare_save_to(snapshot, save_point, target, precondition)
    }

    /// Prepares a Save As candidate without changing the current path first.
    ///
    /// The caller chooses a strict precondition from panel/disk evidence. Path,
    /// title, and persisted-session identity must change only after an accepted
    /// completion reports committed bytes.
    ///
    /// # Errors
    ///
    /// Returns a checked coordinator error when closed or exhausted.
    pub fn prepare_save_to(
        &mut self,
        snapshot: DocumentSnapshot,
        save_point: DocumentSavePoint,
        target: PathBuf,
        precondition: SavePrecondition,
    ) -> Result<SavePreparation, DocumentSaveError> {
        let targets_current_path = self.target.as_ref() == Some(&target);
        let explicitly_resolves_external = matches!(
            (self.external_file_state, precondition),
            (ExternalFileState::DeletedOnDisk, SavePrecondition::Missing)
                | (
                    ExternalFileState::ChangedOnDisk { .. },
                    SavePrecondition::Any
                )
        );
        if targets_current_path
            && self.external_file_state != ExternalFileState::InSync
            && !explicitly_resolves_external
        {
            return Err(DocumentSaveError::UnresolvedExternalState {
                session_id: self.session_id,
                state: self.external_file_state,
            });
        }
        let preparation = self
            .coordinator
            .prepare(snapshot, save_point, target, precondition)?;
        let active = match &preparation {
            SavePreparation::Spawn(job) => job.ticket().clone(),
            SavePreparation::PendingLatest { active, .. } => active.clone(),
        };
        self.state = DocumentPersistenceState::Saving { ticket: active };
        Ok(preparation)
    }

    /// Classifies a returned completion and updates only disk-facing state.
    ///
    /// On success the completion still carries its exact save point. The
    /// caller must acknowledge that point on the mutable document and then
    /// call [`Self::set_document_dirty`] with `DocumentBuffer::is_dirty()`.
    /// Durability-uncertain results update the known disk revision because the
    /// rename already committed, but remain a visible failure and never mark
    /// the document clean.
    pub fn accept(&mut self, completion: SaveCompletion) -> SaveAcceptance {
        let acceptance = self.coordinator.accept(completion);
        if let SaveAcceptance::Accepted {
            completion,
            follow_up,
        } = &acceptance
        {
            let retargeted = self.target.as_ref() != Some(&completion.target);
            let explicitly_overwrote = completion.precondition == SavePrecondition::Any;
            let explicitly_recreated = self.external_file_state == ExternalFileState::DeletedOnDisk
                && completion.precondition == SavePrecondition::Missing;
            match &completion.result {
                Ok(outcome) => {
                    self.target = Some(completion.target().to_path_buf());
                    self.file_revision = Some(outcome.file_revision());
                    if retargeted || explicitly_overwrote || explicitly_recreated {
                        self.external_file_state = ExternalFileState::InSync;
                    }
                    self.state = if self.external_file_state != ExternalFileState::InSync {
                        DocumentPersistenceState::Conflict {
                            disk_revision: external_disk_revision(self.external_file_state),
                        }
                    } else if let Some(job) = follow_up {
                        DocumentPersistenceState::Saving {
                            ticket: job.ticket().clone(),
                        }
                    } else if self.document_dirty {
                        DocumentPersistenceState::Dirty
                    } else {
                        DocumentPersistenceState::Clean
                    };
                }
                Err(error) => match error.as_ref() {
                    DocumentSaveError::Conflict { disk_revision, .. } => {
                        self.external_file_state = disk_revision
                            .map_or(ExternalFileState::DeletedOnDisk, |revision| {
                                ExternalFileState::ChangedOnDisk { revision }
                            });
                        self.state = DocumentPersistenceState::Conflict {
                            disk_revision: *disk_revision,
                        };
                    }
                    DocumentSaveError::CommittedButDirectorySyncFailed {
                        committed_revision,
                        ..
                    } => {
                        self.target = Some(completion.target().to_path_buf());
                        self.file_revision = Some(*committed_revision);
                        if retargeted || explicitly_overwrote || explicitly_recreated {
                            self.external_file_state = ExternalFileState::InSync;
                        }
                        self.document_dirty = true;
                        self.state = DocumentPersistenceState::DurabilityUncertain {
                            committed_revision: *committed_revision,
                            error: Arc::clone(error),
                        };
                    }
                    _ => {
                        self.state = DocumentPersistenceState::SaveFailed {
                            error: Arc::clone(error),
                        };
                    }
                },
            }
        }
        acceptance
    }

    /// Permanently closes the session so late completions cannot revive it.
    pub fn close(&mut self) {
        self.coordinator.close();
        self.state = DocumentPersistenceState::Closed;
    }

    /// Returns the process-local document session identity.
    #[must_use]
    pub const fn session_id(&self) -> DocumentSessionId {
        self.session_id
    }

    /// Returns the current committed file target, or `None` for Untitled.
    #[must_use]
    pub fn target(&self) -> Option<&Path> {
        self.target.as_deref()
    }

    /// Reports whether this session owns an active or queued immutable save.
    ///
    /// Application-level filesystem operations use this as a mutual-exclusion
    /// boundary: a Workspace rename, move, create, or Trash operation must not
    /// begin while any document save can still commit against the old tree.
    #[must_use]
    pub const fn has_pending_save_work(&self) -> bool {
        self.coordinator.has_in_flight_job() || self.coordinator.has_pending_latest()
    }

    /// Reports whether this session still has no chosen file path.
    #[must_use]
    pub const fn is_untitled(&self) -> bool {
        self.target.is_none()
    }

    /// Returns the exact revision last loaded or committed by this session.
    #[must_use]
    pub const fn file_revision(&self) -> Option<FileRevision> {
        self.file_revision
    }

    /// Verifies that path identity may be changed after a Umark-initiated
    /// rename or move without disturbing persistence state.
    ///
    /// Callers use this before starting blocking filesystem work. A successful
    /// preflight remains valid while the caller prevents new saves and defers
    /// watcher reconciliation for this session.
    ///
    /// # Errors
    ///
    /// Rejects pathless, closed, saving, failed, durability-uncertain,
    /// conflicting, or externally unresolved sessions.
    pub fn preflight_file_operation_retarget(&self) -> Result<(), DocumentSaveError> {
        if self.target.is_none()
            || self.external_file_state != ExternalFileState::InSync
            || !matches!(
                self.state,
                DocumentPersistenceState::Clean | DocumentPersistenceState::Dirty
            )
            || self.coordinator.has_in_flight_job()
            || self.coordinator.has_pending_latest()
        {
            return Err(DocumentSaveError::FileOperationRetargetBlocked {
                session_id: self.session_id,
            });
        }
        Ok(())
    }

    /// Retargets an existing file-backed session after a successful
    /// Umark-initiated same-volume rename or move.
    ///
    /// This changes only path identity. The exact content revision, dirty
    /// state, save point, document/Undo state, and Recovery slot remain
    /// untouched. Callers must complete the filesystem operation first and
    /// must preflight every affected session before starting it so this
    /// infallible-looking commit lane cannot partially update a subtree.
    ///
    /// # Errors
    ///
    /// Rejects Untitled, closed, saving, failed, durability-uncertain,
    /// conflicting, or externally unresolved sessions without changing the
    /// current target.
    pub fn retarget_after_file_operation(
        &mut self,
        target: PathBuf,
    ) -> Result<(), DocumentSaveError> {
        self.preflight_file_operation_retarget()?;
        self.target = Some(target);
        Ok(())
    }

    /// Returns the exact disk-facing state last accepted from the watcher path.
    #[must_use]
    pub const fn external_file_state(&self) -> ExternalFileState {
        self.external_file_state
    }

    /// Records an unresolved external change without touching document bytes.
    ///
    /// `InSync` is intentionally a no-op: an already presented conflict may be
    /// cleared only by an exact same-entity reload, successful Save As, or
    /// explicit overwrite. Dirty synchronization therefore cannot
    /// accidentally resume autosave after a transient event.
    pub fn mark_external_state(
        &mut self,
        state: ExternalFileState,
    ) -> Result<(), DocumentSaveError> {
        if matches!(self.state, DocumentPersistenceState::Closed) {
            return Err(DocumentSaveError::Closed {
                session_id: self.session_id,
            });
        }
        if self.target.is_none() {
            return Err(DocumentSaveError::ExternalStateForUntitled {
                session_id: self.session_id,
            });
        }
        if state == ExternalFileState::InSync {
            return Ok(());
        }
        if self.coordinator.has_in_flight_job() || self.coordinator.has_pending_latest() {
            return Err(DocumentSaveError::ExternalStateWhileSaving {
                session_id: self.session_id,
            });
        }
        self.external_file_state = state;
        // A watcher observation is orthogonal to an already-visible save or
        // durability failure. Preserve the original typed failure until an
        // explicit successful retry, Save As, or external reload resolves it;
        // `external_file_state()` remains separately observable and continues
        // to block unsafe normal saves.
        if !matches!(
            self.state,
            DocumentPersistenceState::SaveFailed { .. }
                | DocumentPersistenceState::DurabilityUncertain { .. }
        ) {
            self.state = if self.document_dirty {
                DocumentPersistenceState::Conflict {
                    disk_revision: external_disk_revision(state),
                }
            } else {
                DocumentPersistenceState::Clean
            };
        }
        Ok(())
    }

    /// Clears external state only when a fresh exact probe matches the
    /// session's current known disk revision.
    ///
    /// This handles an external editor changing a file and then restoring the
    /// original bytes before Umark reloads. Merely receiving an `InSync` event
    /// kind is insufficient; the SHA-256 plus byte length must match.
    pub fn acknowledge_external_in_sync(
        &mut self,
        observed: FileRevision,
    ) -> Result<(), DocumentSaveError> {
        if matches!(self.state, DocumentPersistenceState::Closed) {
            return Err(DocumentSaveError::Closed {
                session_id: self.session_id,
            });
        }
        if self.target.is_none() {
            return Err(DocumentSaveError::ExternalStateForUntitled {
                session_id: self.session_id,
            });
        }
        if self.coordinator.has_in_flight_job() || self.coordinator.has_pending_latest() {
            return Err(DocumentSaveError::ExternalStateWhileSaving {
                session_id: self.session_id,
            });
        }
        if self.file_revision != Some(observed) {
            return Err(DocumentSaveError::ExternalRevisionMismatch {
                session_id: self.session_id,
                expected: self.file_revision,
                observed,
            });
        }
        self.external_file_state = ExternalFileState::InSync;
        if matches!(
            self.state,
            DocumentPersistenceState::Clean
                | DocumentPersistenceState::Dirty
                | DocumentPersistenceState::Conflict { .. }
        ) {
            self.state = if self.document_dirty {
                DocumentPersistenceState::Dirty
            } else {
                DocumentPersistenceState::Clean
            };
        }
        Ok(())
    }

    /// Validates the persistence half of the unified external-reload operation.
    fn validate_external_reload(&self) -> Result<(), DocumentSaveError> {
        if matches!(self.state, DocumentPersistenceState::Closed) {
            return Err(DocumentSaveError::Closed {
                session_id: self.session_id,
            });
        }
        if self.target.is_none() {
            return Err(DocumentSaveError::ExternalStateForUntitled {
                session_id: self.session_id,
            });
        }
        if self.coordinator.has_in_flight_job() || self.coordinator.has_pending_latest() {
            return Err(DocumentSaveError::ExternalReloadWhileSaving {
                session_id: self.session_id,
            });
        }
        Ok(())
    }

    /// Infallibly commits persistence identity inside the unified reload.
    fn commit_external_reload(&mut self, revision: FileRevision) {
        self.file_revision = Some(revision);
        self.external_file_state = ExternalFileState::InSync;
        self.document_dirty = false;
        self.state = DocumentPersistenceState::Clean;
    }

    /// Atomically adopts freshly loaded disk bytes and their exact revision.
    ///
    /// This is the only public external-reload commit boundary. Every
    /// persistence invariant is validated before the document mutation; the
    /// persistence identity changes only after the document reload succeeds.
    /// Callers therefore cannot clear Dirty/Conflict state without performing
    /// the corresponding same-buffer reload.
    ///
    /// # Errors
    ///
    /// Returns a typed persistence error while saving, closed, or pathless, or
    /// forwards the document core's atomic reload error. All failures preserve
    /// both document bytes and persistence identity.
    pub fn reload_external_document(
        &mut self,
        document: &mut DocumentBuffer,
        loaded: LoadedDocument,
        selection_before: Selection,
    ) -> Result<DocumentReloadOutcome, DocumentSaveError> {
        self.validate_external_reload()?;
        let file_revision = loaded.file_revision();
        let outcome = document.reload_from_loaded_document(loaded, selection_before)?;
        self.commit_external_reload(file_revision);
        Ok(outcome)
    }

    /// Returns the current renderer-neutral presentation state.
    #[must_use]
    pub const fn state(&self) -> &DocumentPersistenceState {
        &self.state
    }

    /// Returns the latest dirty hint synchronized from the document.
    #[must_use]
    pub const fn document_dirty(&self) -> bool {
        self.document_dirty
    }

    /// Reports whether a newer immutable save candidate is waiting.
    #[must_use]
    pub const fn has_pending_latest(&self) -> bool {
        self.coordinator.has_pending_latest()
    }

    /// Drops only an immutable save candidate that has not started running.
    ///
    /// An already-running atomic save remains active and its completion must
    /// still be accepted and acknowledged against its exact save point. This
    /// method does not change the document dirty hint or persistence state.
    /// Repeated calls are safe and report [`PendingSaveDiscard::NonePending`].
    pub fn discard_pending_latest(&mut self) -> PendingSaveDiscard {
        self.coordinator.discard_pending_latest()
    }
}

const fn external_disk_revision(state: ExternalFileState) -> Option<FileRevision> {
    match state {
        ExternalFileState::ChangedOnDisk { revision } => Some(revision),
        ExternalFileState::InSync
        | ExternalFileState::DeletedOnDisk
        | ExternalFileState::Inaccessible => None,
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::io;
    use std::time::{Instant, SystemTime, UNIX_EPOCH};

    use umark_document::{
        AnchorBias, DocumentBuffer, EditKind, EditTransaction, FileContentHash, Selection,
        SourceSpan, TextAnchor, TextEdit, Utf8Offset, load_utf8_file_blocking,
        read_file_revision_blocking,
    };

    use super::*;

    fn scratch_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-save-core-{}-{label}-{nanos}",
            std::process::id()
        ))
    }

    fn session_id(value: u64) -> Result<DocumentSessionId, Box<dyn Error>> {
        Ok(DocumentSessionId::try_new(value)?)
    }

    fn span(start: usize, end: usize) -> Result<SourceSpan, Box<dyn Error>> {
        Ok(SourceSpan::try_new(
            Utf8Offset::new(start),
            Utf8Offset::new(end),
        )?)
    }

    fn collapsed(offset: usize) -> Selection {
        Selection::collapsed(TextAnchor::new(Utf8Offset::new(offset), AnchorBias::After))
    }

    fn replace_all(buffer: &mut DocumentBuffer, replacement: &str) -> Result<(), Box<dyn Error>> {
        let transaction = EditTransaction::try_new(
            [TextEdit::new(span(0, buffer.len_bytes())?, replacement)],
            collapsed(0),
            collapsed(replacement.len()),
            EditKind::Source,
            buffer.revision(),
        )?;
        let _ = buffer.apply_transaction(transaction)?;
        Ok(())
    }

    fn save_pair(
        buffer: &mut DocumentBuffer,
    ) -> Result<(DocumentSnapshot, DocumentSavePoint), Box<dyn Error>> {
        Ok(buffer.snapshot_for_save()?)
    }

    fn spawned(preparation: SavePreparation) -> Result<SaveJob, Box<dyn Error>> {
        match preparation {
            SavePreparation::Spawn(job) => Ok(job),
            SavePreparation::PendingLatest { .. } => Err("expected spawned save job".into()),
        }
    }

    fn accepted(
        acceptance: SaveAcceptance,
    ) -> Result<(SaveCompletion, Option<SaveJob>), Box<dyn Error>> {
        match acceptance {
            SaveAcceptance::Accepted {
                completion,
                follow_up,
            } => Ok((*completion, follow_up.map(|job| *job))),
            other => Err(format!("expected accepted save, got {other:?}").into()),
        }
    }

    fn synthetic_completion(ticket: SaveTicket) -> SaveCompletion {
        SaveCompletion {
            ticket,
            save_point: DocumentBuffer::new().save_point(),
            target: PathBuf::from("synthetic.md"),
            precondition: SavePrecondition::Missing,
            result: Err(Arc::new(DocumentSaveError::FileOperation(
                FileIoError::InvalidTargetPath {
                    path: PathBuf::from("synthetic.md"),
                },
            ))),
        }
    }

    fn assert_send_static<T: Send + 'static>() {}

    #[test]
    fn initial_clean_and_dirty_state_are_explicit() -> Result<(), Box<dyn Error>> {
        let revision = FileRevision::new(FileContentHash::from_bytes([1; 32]), 3);
        let mut session = DocumentPersistenceSession::for_loaded_file(
            session_id(1)?,
            PathBuf::from("note.md"),
            revision,
        )?;
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));
        assert!(!session.document_dirty());

        session.set_document_dirty(true);
        assert!(matches!(session.state(), DocumentPersistenceState::Dirty));
        assert!(session.document_dirty());
        session.set_document_dirty(false);
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));
        Ok(())
    }

    #[test]
    fn file_operation_retarget_preserves_revision_and_clean_or_dirty_state()
    -> Result<(), Box<dyn Error>> {
        let revision = FileRevision::new(FileContentHash::from_bytes([9; 32]), 12);
        let first = PathBuf::from("/tmp/umark-retarget-before.md");
        let second = PathBuf::from("/tmp/umark-retarget-after.md");
        let third = PathBuf::from("/tmp/umark-retarget-dirty.md");
        let mut session =
            DocumentPersistenceSession::for_loaded_file(session_id(40)?, first, revision)?;

        session.preflight_file_operation_retarget()?;
        session.retarget_after_file_operation(second.clone())?;
        assert_eq!(session.target(), Some(second.as_path()));
        assert_eq!(session.file_revision(), Some(revision));
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));

        session.set_document_dirty(true);
        session.preflight_file_operation_retarget()?;
        session.retarget_after_file_operation(third.clone())?;
        assert_eq!(session.target(), Some(third.as_path()));
        assert_eq!(session.file_revision(), Some(revision));
        assert!(matches!(session.state(), DocumentPersistenceState::Dirty));
        assert!(session.document_dirty());
        Ok(())
    }

    #[test]
    fn file_operation_retarget_rejects_save_and_external_uncertainty() -> Result<(), Box<dyn Error>>
    {
        let path = scratch_path("retarget-blocked.md");
        fs::write(&path, "base")?;
        let loaded = load_utf8_file_blocking(&path)?;
        let (mut buffer, revision) = loaded.into_parts();
        let mut saving =
            DocumentPersistenceSession::for_loaded_file(session_id(41)?, path.clone(), revision)?;
        replace_all(&mut buffer, "candidate")?;
        saving.set_document_dirty(true);
        let (snapshot, point) = save_pair(&mut buffer)?;
        let _job = spawned(saving.prepare_save(snapshot, point)?)?;
        assert!(matches!(
            saving.preflight_file_operation_retarget(),
            Err(DocumentSaveError::FileOperationRetargetBlocked { .. })
        ));

        let mut conflicted =
            DocumentPersistenceSession::for_loaded_file(session_id(42)?, path.clone(), revision)?;
        conflicted.mark_external_state(ExternalFileState::DeletedOnDisk)?;
        assert!(matches!(
            conflicted.retarget_after_file_operation(PathBuf::from("/tmp/new-target.md")),
            Err(DocumentSaveError::FileOperationRetargetBlocked { .. })
        ));
        assert_eq!(conflicted.target(), Some(path.as_path()));
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn untitled_is_pathless_and_requires_save_as_without_writing_a_default_file()
    -> Result<(), Box<dyn Error>> {
        let id = session_id(17)?;
        let mut session = DocumentPersistenceSession::for_untitled(id)?;
        let mut buffer = DocumentBuffer::new();
        replace_all(&mut buffer, "untitled text")?;
        session.set_document_dirty(buffer.is_dirty());
        let (snapshot, point) = save_pair(&mut buffer)?;

        assert!(session.is_untitled());
        assert_eq!(session.target(), None);
        assert!(matches!(
            session.prepare_save(snapshot, point),
            Err(DocumentSaveError::SaveAsRequired { session_id }) if session_id == id
        ));
        assert!(buffer.is_dirty());
        assert!(matches!(session.state(), DocumentPersistenceState::Dirty));
        Ok(())
    }

    #[test]
    fn untitled_becomes_file_backed_only_after_successful_save_as() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("untitled-save-as.md");
        let mut session = DocumentPersistenceSession::for_untitled(session_id(18)?)?;
        let mut buffer = DocumentBuffer::new();
        replace_all(&mut buffer, "saved untitled")?;
        session.set_document_dirty(buffer.is_dirty());
        let (snapshot, point) = save_pair(&mut buffer)?;
        let job = spawned(session.prepare_save_to(
            snapshot,
            point,
            path.clone(),
            SavePrecondition::Missing,
        )?)?;
        assert!(session.is_untitled());

        let (completion, follow_up) = accepted(session.accept(job.run()))?;
        assert!(follow_up.is_none());
        buffer.acknowledge_saved(completion.save_point())?;
        session.set_document_dirty(buffer.is_dirty());
        assert!(!session.is_untitled());
        assert_eq!(session.target(), Some(path.as_path()));
        assert_eq!(fs::read_to_string(&path)?, "saved untitled");
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn pending_latest_replaces_older_candidate_and_runs_serially() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("pending-latest.md");
        fs::write(&path, "base")?;
        let loaded = load_utf8_file_blocking(&path)?;
        let (mut buffer, revision) = loaded.into_parts();
        let mut session =
            DocumentPersistenceSession::for_loaded_file(session_id(2)?, path.clone(), revision)?;

        replace_all(&mut buffer, "first")?;
        session.set_document_dirty(buffer.is_dirty());
        let (snapshot, point) = save_pair(&mut buffer)?;
        let first = spawned(session.prepare_save(snapshot, point)?)?;

        replace_all(&mut buffer, "superseded")?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        assert!(matches!(
            session.prepare_save(snapshot, point)?,
            SavePreparation::PendingLatest { .. }
        ));

        replace_all(&mut buffer, "latest")?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        assert!(matches!(
            session.prepare_save(snapshot, point)?,
            SavePreparation::PendingLatest { .. }
        ));
        assert!(session.has_pending_latest());

        let (first_completion, follow_up) = accepted(session.accept(first.run()))?;
        buffer.acknowledge_saved(first_completion.save_point())?;
        assert!(buffer.is_dirty());
        assert_eq!(fs::read_to_string(&path)?, "first");

        let follow_up = follow_up.ok_or("missing latest follow-up save")?;
        assert_eq!(follow_up.snapshot().materialize_text(), "latest");
        assert!(matches!(
            follow_up.precondition(),
            SavePrecondition::Unmodified(_)
        ));
        let (latest_completion, no_follow_up) = accepted(session.accept(follow_up.run()))?;
        assert!(no_follow_up.is_none());
        buffer.acknowledge_saved(latest_completion.save_point())?;
        session.set_document_dirty(buffer.is_dirty());
        assert!(!buffer.is_dirty());
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));
        assert_eq!(fs::read_to_string(&path)?, "latest");
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn discard_pending_latest_never_promotes_newer_bytes_after_active_save()
    -> Result<(), Box<dyn Error>> {
        let path = scratch_path("discard-pending-latest.md");
        fs::write(&path, "base")?;
        let loaded = load_utf8_file_blocking(&path)?;
        let (mut buffer, revision) = loaded.into_parts();
        let mut session =
            DocumentPersistenceSession::for_loaded_file(session_id(15)?, path.clone(), revision)?;

        replace_all(&mut buffer, "active candidate")?;
        session.set_document_dirty(buffer.is_dirty());
        let (snapshot, active_save_point) = save_pair(&mut buffer)?;
        let active = spawned(session.prepare_save(snapshot, active_save_point.clone())?)?;

        replace_all(&mut buffer, "newer unsaved edit")?;
        session.set_document_dirty(buffer.is_dirty());
        let (snapshot, pending_save_point) = save_pair(&mut buffer)?;
        let pending_ticket = match session.prepare_save(snapshot, pending_save_point)? {
            SavePreparation::PendingLatest { pending, .. } => pending,
            SavePreparation::Spawn(_) => {
                return Err("latest candidate unexpectedly became runnable".into());
            }
        };
        assert!(session.has_pending_latest());

        assert_eq!(
            session.discard_pending_latest(),
            PendingSaveDiscard::Discarded {
                ticket: pending_ticket,
            }
        );
        assert!(!session.has_pending_latest());
        assert!(matches!(
            session.state(),
            DocumentPersistenceState::Saving { ticket } if ticket == active.ticket()
        ));

        let (completion, follow_up) = accepted(session.accept(active.run()))?;
        assert!(follow_up.is_none());
        assert_eq!(completion.save_point(), &active_save_point);
        buffer.acknowledge_saved(completion.save_point())?;
        session.set_document_dirty(buffer.is_dirty());

        assert_eq!(fs::read_to_string(&path)?, "active candidate");
        assert_eq!(buffer.materialize_text(), "newer unsaved edit");
        assert!(buffer.is_dirty());
        assert!(session.document_dirty());
        assert!(matches!(session.state(), DocumentPersistenceState::Dirty));
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn discard_pending_latest_is_typed_and_idempotent_when_none_exists()
    -> Result<(), Box<dyn Error>> {
        let mut session = DocumentPersistenceSession::for_missing_target(
            session_id(16)?,
            PathBuf::from("not-written.md"),
        )?;

        assert_eq!(
            session.discard_pending_latest(),
            PendingSaveDiscard::NonePending
        );
        assert_eq!(
            session.discard_pending_latest(),
            PendingSaveDiscard::NonePending
        );
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));
        assert!(!session.has_pending_latest());
        Ok(())
    }

    #[test]
    fn active_save_as_and_later_pending_edit_both_write_new_target() -> Result<(), Box<dyn Error>> {
        let original = scratch_path("save-as-active-original.md");
        let destination = scratch_path("save-as-active-destination.md");
        fs::write(&original, "original bytes")?;
        let loaded = load_utf8_file_blocking(&original)?;
        let (mut buffer, revision) = loaded.into_parts();
        let mut session = DocumentPersistenceSession::for_loaded_file(
            session_id(13)?,
            original.clone(),
            revision,
        )?;

        replace_all(&mut buffer, "first save-as candidate")?;
        session.set_document_dirty(buffer.is_dirty());
        let (snapshot, point) = save_pair(&mut buffer)?;
        let active = spawned(session.prepare_save_to(
            snapshot,
            point,
            destination.clone(),
            SavePrecondition::Missing,
        )?)?;

        replace_all(&mut buffer, "latest save-as candidate")?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        assert!(matches!(
            session.prepare_save_to(
                snapshot,
                point,
                destination.clone(),
                SavePrecondition::Missing,
            )?,
            SavePreparation::PendingLatest { .. }
        ));

        let (first_completion, follow_up) = accepted(session.accept(active.run()))?;
        buffer.acknowledge_saved(first_completion.save_point())?;
        assert!(buffer.is_dirty());
        assert_eq!(fs::read_to_string(&original)?, "original bytes");
        assert_eq!(fs::read_to_string(&destination)?, "first save-as candidate");

        let follow_up = follow_up.ok_or("missing save-as follow-up")?;
        assert_eq!(follow_up.target(), destination);
        assert_eq!(
            follow_up.snapshot().materialize_text(),
            "latest save-as candidate"
        );
        assert!(matches!(
            follow_up.precondition(),
            SavePrecondition::Unmodified(_)
        ));
        let (latest_completion, no_follow_up) = accepted(session.accept(follow_up.run()))?;
        assert!(no_follow_up.is_none());
        buffer.acknowledge_saved(latest_completion.save_point())?;
        session.set_document_dirty(buffer.is_dirty());
        assert!(!buffer.is_dirty());
        assert_eq!(session.target(), Some(destination.as_path()));
        assert_eq!(fs::read_to_string(&original)?, "original bytes");
        assert_eq!(
            fs::read_to_string(&destination)?,
            "latest save-as candidate"
        );
        fs::remove_file(original)?;
        fs::remove_file(destination)?;
        Ok(())
    }

    #[test]
    fn normal_save_then_replaced_pending_save_as_keeps_each_target_exact()
    -> Result<(), Box<dyn Error>> {
        let original = scratch_path("normal-then-save-as-original.md");
        let destination = scratch_path("normal-then-save-as-destination.md");
        fs::write(&original, "opened bytes")?;
        let loaded = load_utf8_file_blocking(&original)?;
        let (mut buffer, revision) = loaded.into_parts();
        let mut session = DocumentPersistenceSession::for_loaded_file(
            session_id(14)?,
            original.clone(),
            revision,
        )?;

        replace_all(&mut buffer, "normal save candidate")?;
        session.set_document_dirty(buffer.is_dirty());
        let (snapshot, point) = save_pair(&mut buffer)?;
        let active = spawned(session.prepare_save(snapshot, point)?)?;
        assert_eq!(active.target(), original);

        replace_all(&mut buffer, "superseded save-as candidate")?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        assert!(matches!(
            session.prepare_save_to(
                snapshot,
                point,
                destination.clone(),
                SavePrecondition::Missing,
            )?,
            SavePreparation::PendingLatest { .. }
        ));

        replace_all(&mut buffer, "latest save-as candidate")?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        assert!(matches!(
            session.prepare_save_to(
                snapshot,
                point,
                destination.clone(),
                SavePrecondition::Missing,
            )?,
            SavePreparation::PendingLatest { .. }
        ));

        let (normal_completion, follow_up) = accepted(session.accept(active.run()))?;
        buffer.acknowledge_saved(normal_completion.save_point())?;
        assert!(buffer.is_dirty());
        assert_eq!(session.target(), Some(original.as_path()));
        assert_eq!(fs::read_to_string(&original)?, "normal save candidate");
        assert!(!destination.exists());

        let follow_up = follow_up.ok_or("missing latest Save As follow-up")?;
        assert_eq!(follow_up.target(), destination);
        assert_eq!(
            follow_up.snapshot().materialize_text(),
            "latest save-as candidate"
        );
        assert_eq!(follow_up.precondition(), SavePrecondition::Missing);
        let (save_as_completion, no_follow_up) = accepted(session.accept(follow_up.run()))?;
        assert!(no_follow_up.is_none());
        buffer.acknowledge_saved(save_as_completion.save_point())?;
        session.set_document_dirty(buffer.is_dirty());
        assert!(!buffer.is_dirty());
        assert_eq!(session.target(), Some(destination.as_path()));
        assert_eq!(fs::read_to_string(&original)?, "normal save candidate");
        assert_eq!(
            fs::read_to_string(&destination)?,
            "latest save-as candidate"
        );
        fs::remove_file(original)?;
        fs::remove_file(destination)?;
        Ok(())
    }

    #[test]
    fn stale_foreign_duplicate_and_closed_completions_are_classified() -> Result<(), Box<dyn Error>>
    {
        let path = scratch_path("classification.md");
        let mut buffer = DocumentBuffer::from_text("value");
        let (snapshot, point) = save_pair(&mut buffer)?;
        let mut first = SaveCoordinator::new(session_id(3)?)?;
        let first_job =
            spawned(first.prepare(snapshot, point, path.clone(), SavePrecondition::Missing)?)?;
        let first_ticket = first_job.ticket().clone();

        let mut foreign = SaveCoordinator::new(session_id(4)?)?;
        assert!(matches!(
            foreign.accept(synthetic_completion(first_ticket.clone())),
            SaveAcceptance::ForeignCoordinator
        ));

        let _ = accepted(first.accept(first_job.run()))?;
        assert!(matches!(
            first.accept(synthetic_completion(first_ticket.clone())),
            SaveAcceptance::Duplicate
        ));

        let (snapshot, point) = save_pair(&mut buffer)?;
        let active = spawned(first.prepare(
            snapshot,
            point,
            path.clone(),
            SavePrecondition::Unmodified(read_file_revision_blocking(&path)?),
        )?)?;
        let mut stale_ticket = active.ticket().clone();
        stale_ticket.generation = SaveGeneration(1);
        stale_ticket.coordinator_id = first.coordinator_id;
        assert!(matches!(
            first.accept(synthetic_completion(stale_ticket)),
            SaveAcceptance::Duplicate
        ));

        first.close();
        assert!(matches!(
            first.accept(synthetic_completion(active.ticket().clone())),
            SaveAcceptance::Closed
        ));
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn pending_unscheduled_completion_is_stale() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("stale-pending.md");
        let mut buffer = DocumentBuffer::from_text("first");
        let mut coordinator = SaveCoordinator::new(session_id(5)?)?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        let _active = spawned(coordinator.prepare(
            snapshot,
            point,
            path.clone(),
            SavePrecondition::Missing,
        )?)?;
        replace_all(&mut buffer, "second")?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        let pending_ticket =
            match coordinator.prepare(snapshot, point, path, SavePrecondition::Missing)? {
                SavePreparation::PendingLatest { pending, .. } => pending,
                SavePreparation::Spawn(_) => {
                    return Err("pending request unexpectedly spawned".into());
                }
            };
        assert!(matches!(
            coordinator.accept(synthetic_completion(pending_ticket)),
            SaveAcceptance::StaleGeneration
        ));
        Ok(())
    }

    #[test]
    fn conflict_is_typed_and_never_overwrites_external_bytes() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("conflict.md");
        fs::write(&path, "opened")?;
        let loaded = load_utf8_file_blocking(&path)?;
        let (mut buffer, revision) = loaded.into_parts();
        replace_all(&mut buffer, "local")?;
        let mut session =
            DocumentPersistenceSession::for_loaded_file(session_id(6)?, path.clone(), revision)?;
        session.set_document_dirty(true);
        let (snapshot, point) = save_pair(&mut buffer)?;
        let job = spawned(session.prepare_save(snapshot, point)?)?;
        fs::write(&path, "external")?;
        let (completion, follow_up) = accepted(session.accept(job.run()))?;
        assert!(follow_up.is_none());
        assert!(matches!(
            completion.result(),
            Err(DocumentSaveError::Conflict { .. })
        ));
        assert!(matches!(
            session.state(),
            DocumentPersistenceState::Conflict {
                disk_revision: Some(_)
            }
        ));
        assert_eq!(fs::read_to_string(&path)?, "external");
        assert_eq!(buffer.materialize_text(), "local");
        assert!(buffer.is_dirty());
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn clean_external_state_stays_termination_clean_until_local_text_is_dirty()
    -> Result<(), Box<dyn Error>> {
        let path = scratch_path("external-clean.md");
        let opened = FileRevision::new(FileContentHash::from_bytes([1; 32]), 6);
        let changed = FileRevision::new(FileContentHash::from_bytes([2; 32]), 7);
        let mut session =
            DocumentPersistenceSession::for_loaded_file(session_id(30)?, path, opened)?;
        session.mark_external_state(ExternalFileState::ChangedOnDisk { revision: changed })?;
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));
        assert_eq!(
            session.external_file_state(),
            ExternalFileState::ChangedOnDisk { revision: changed }
        );

        session.set_document_dirty(true);
        assert!(matches!(
            session.state(),
            DocumentPersistenceState::Conflict {
                disk_revision: Some(observed)
            } if *observed == changed
        ));
        session.set_document_dirty(false);
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));
        assert_eq!(
            session.external_file_state(),
            ExternalFileState::ChangedOnDisk { revision: changed }
        );
        assert!(matches!(
            session.acknowledge_external_in_sync(changed),
            Err(DocumentSaveError::ExternalRevisionMismatch { .. })
        ));
        assert_eq!(
            session.external_file_state(),
            ExternalFileState::ChangedOnDisk { revision: changed }
        );
        session.acknowledge_external_in_sync(opened)?;
        assert_eq!(session.external_file_state(), ExternalFileState::InSync);
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));

        session.mark_external_state(ExternalFileState::ChangedOnDisk { revision: changed })?;
        session.set_document_dirty(true);
        session.acknowledge_external_in_sync(opened)?;
        assert_eq!(session.external_file_state(), ExternalFileState::InSync);
        assert!(matches!(session.state(), DocumentPersistenceState::Dirty));
        Ok(())
    }

    #[test]
    fn watcher_state_and_reload_are_deferred_while_save_is_in_flight() -> Result<(), Box<dyn Error>>
    {
        let path = scratch_path("external-saving.md");
        fs::write(&path, "disk")?;
        let loaded = load_utf8_file_blocking(&path)?;
        let mut buffer = DocumentBuffer::from_text("candidate");
        let revision = FileRevision::new(FileContentHash::from_bytes([3; 32]), 9);
        let mut session =
            DocumentPersistenceSession::for_loaded_file(session_id(31)?, path.clone(), revision)?;
        session.set_document_dirty(true);
        let (snapshot, point) = save_pair(&mut buffer)?;
        let job = spawned(session.prepare_save(snapshot, point)?)?;
        assert!(matches!(
            session.mark_external_state(ExternalFileState::DeletedOnDisk),
            Err(DocumentSaveError::ExternalStateWhileSaving { .. })
        ));
        assert!(matches!(
            session.reload_external_document(&mut buffer, loaded, collapsed(0)),
            Err(DocumentSaveError::ExternalReloadWhileSaving { .. })
        ));
        assert_eq!(buffer.materialize_text(), "candidate");
        drop(job);
        session.close();
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn unified_external_reload_commits_document_and_persistence_together()
    -> Result<(), Box<dyn Error>> {
        let path = scratch_path("external-reload.md");
        fs::write(&path, "disk-new")?;
        let loaded = load_utf8_file_blocking(&path)?;
        let opened = FileRevision::new(FileContentHash::from_bytes([4; 32]), 5);
        let reloaded = loaded.file_revision();
        let mut buffer = DocumentBuffer::from_text("local-old");
        replace_all(&mut buffer, "local-dirty")?;
        let mut session =
            DocumentPersistenceSession::for_loaded_file(session_id(32)?, path.clone(), opened)?;
        session.set_document_dirty(true);
        session.mark_external_state(ExternalFileState::ChangedOnDisk { revision: reloaded })?;
        let revision_before = buffer.revision();
        let outcome =
            session.reload_external_document(&mut buffer, loaded, collapsed(usize::MAX))?;
        assert_eq!(outcome.revision_before(), revision_before);
        assert_eq!(outcome.file_revision(), reloaded);
        assert_eq!(buffer.materialize_text(), "disk-new");
        assert!(!buffer.is_dirty());
        assert_eq!(session.file_revision(), Some(reloaded));
        assert_eq!(session.external_file_state(), ExternalFileState::InSync);
        assert!(!session.document_dirty());
        assert!(matches!(session.state(), DocumentPersistenceState::Clean));
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn watcher_state_preserves_save_and_durability_failures_until_explicit_resolution()
    -> Result<(), Box<dyn Error>> {
        let path = scratch_path("external-preserves-failures.md");
        fs::write(&path, "disk")?;
        let opened = read_file_revision_blocking(&path)?;
        let changed = FileRevision::new(FileContentHash::from_bytes([9; 32]), 99);
        let save_failure = Arc::new(DocumentSaveError::FileOperation(FileIoError::Io {
            operation: "test save failure",
            path: path.clone(),
            source: io::Error::new(io::ErrorKind::PermissionDenied, "test denial"),
        }));
        let mut failed =
            DocumentPersistenceSession::for_loaded_file(session_id(35)?, path.clone(), opened)?;
        failed.set_document_dirty(true);
        failed.state = DocumentPersistenceState::SaveFailed {
            error: Arc::clone(&save_failure),
        };
        failed.mark_external_state(ExternalFileState::ChangedOnDisk { revision: changed })?;
        assert_eq!(
            failed.external_file_state(),
            ExternalFileState::ChangedOnDisk { revision: changed }
        );
        assert!(matches!(
            failed.state(),
            DocumentPersistenceState::SaveFailed { error }
                if Arc::ptr_eq(error, &save_failure)
        ));

        let durability_failure = Arc::new(DocumentSaveError::CommittedButDirectorySyncFailed {
            path: path.clone(),
            committed_revision: opened,
            source: io::Error::other("test directory sync failure"),
        });
        let mut uncertain =
            DocumentPersistenceSession::for_loaded_file(session_id(36)?, path.clone(), opened)?;
        uncertain.set_document_dirty(true);
        uncertain.state = DocumentPersistenceState::DurabilityUncertain {
            committed_revision: opened,
            error: Arc::clone(&durability_failure),
        };
        uncertain.mark_external_state(ExternalFileState::DeletedOnDisk)?;
        assert_eq!(
            uncertain.external_file_state(),
            ExternalFileState::DeletedOnDisk
        );
        assert!(matches!(
            uncertain.state(),
            DocumentPersistenceState::DurabilityUncertain {
                committed_revision,
                error,
            } if *committed_revision == opened && Arc::ptr_eq(error, &durability_failure)
        ));

        // Explicitly adopting a successful reload resolves both orthogonal
        // failure and watcher states instead of an observation hiding either.
        let loaded = load_utf8_file_blocking(&path)?;
        let mut buffer = DocumentBuffer::from_text("local");
        let _ = failed.reload_external_document(&mut buffer, loaded, collapsed(0))?;
        assert!(matches!(failed.state(), DocumentPersistenceState::Clean));
        assert_eq!(failed.external_file_state(), ExternalFileState::InSync);

        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn explicit_recreate_and_overwrite_are_the_only_same_path_resolution_writes()
    -> Result<(), Box<dyn Error>> {
        let recreate_path = scratch_path("explicit-recreate.md");
        let old_revision = FileRevision::new(FileContentHash::from_bytes([6; 32]), 3);
        let mut recreate_buffer = DocumentBuffer::from_text("recreated");
        let mut recreate = DocumentPersistenceSession::for_loaded_file(
            session_id(33)?,
            recreate_path.clone(),
            old_revision,
        )?;
        recreate.set_document_dirty(true);
        recreate.mark_external_state(ExternalFileState::DeletedOnDisk)?;
        let (snapshot, point) = save_pair(&mut recreate_buffer)?;
        assert!(matches!(
            recreate.prepare_save_to(
                snapshot,
                point,
                recreate_path.clone(),
                SavePrecondition::Unmodified(old_revision),
            ),
            Err(DocumentSaveError::UnresolvedExternalState { .. })
        ));
        let (snapshot, point) = save_pair(&mut recreate_buffer)?;
        let recreate_job = spawned(recreate.prepare_save_to(
            snapshot,
            point,
            recreate_path.clone(),
            SavePrecondition::Missing,
        )?)?;
        let (recreate_completion, _) = accepted(recreate.accept(recreate_job.run()))?;
        assert!(recreate_completion.result().is_ok());
        assert_eq!(recreate.external_file_state(), ExternalFileState::InSync);
        assert_eq!(fs::read_to_string(&recreate_path)?, "recreated");

        let overwrite_path = scratch_path("explicit-overwrite.md");
        fs::write(&overwrite_path, "external")?;
        let external_revision = read_file_revision_blocking(&overwrite_path)?;
        let mut overwrite_buffer = DocumentBuffer::from_text("local");
        let mut overwrite = DocumentPersistenceSession::for_loaded_file(
            session_id(34)?,
            overwrite_path.clone(),
            old_revision,
        )?;
        overwrite.set_document_dirty(true);
        overwrite.mark_external_state(ExternalFileState::ChangedOnDisk {
            revision: external_revision,
        })?;
        let (snapshot, point) = save_pair(&mut overwrite_buffer)?;
        let overwrite_job = spawned(overwrite.prepare_save_to(
            snapshot,
            point,
            overwrite_path.clone(),
            SavePrecondition::Any,
        )?)?;
        let (overwrite_completion, _) = accepted(overwrite.accept(overwrite_job.run()))?;
        assert!(overwrite_completion.result().is_ok());
        assert_eq!(overwrite.external_file_state(), ExternalFileState::InSync);
        assert_eq!(fs::read_to_string(&overwrite_path)?, "local");

        fs::remove_file(recreate_path)?;
        fs::remove_file(overwrite_path)?;
        Ok(())
    }

    #[test]
    fn failed_save_preserves_text_and_current_path() -> Result<(), Box<dyn Error>> {
        let root = scratch_path("failure");
        let target = root.join("missing-parent").join("note.md");
        let mut buffer = DocumentBuffer::from_text("unsaved local text");
        replace_all(&mut buffer, "still local")?;
        let mut session =
            DocumentPersistenceSession::for_missing_target(session_id(7)?, target.clone())?;
        session.set_document_dirty(buffer.is_dirty());
        let (snapshot, point) = save_pair(&mut buffer)?;
        let job = spawned(session.prepare_save(snapshot, point)?)?;
        let (completion, follow_up) = accepted(session.accept(job.run()))?;
        assert!(follow_up.is_none());
        assert!(completion.result().is_err());
        assert!(matches!(
            session.state(),
            DocumentPersistenceState::SaveFailed { .. }
        ));
        assert_eq!(session.target(), Some(target.as_path()));
        assert_eq!(buffer.materialize_text(), "still local");
        assert!(buffer.is_dirty());
        Ok(())
    }

    #[test]
    fn save_as_changes_path_only_after_committed_success() -> Result<(), Box<dyn Error>> {
        let original = scratch_path("original.md");
        let destination = scratch_path("save-as.md");
        fs::write(&original, "base")?;
        let loaded = load_utf8_file_blocking(&original)?;
        let (mut buffer, revision) = loaded.into_parts();
        replace_all(&mut buffer, "saved as")?;
        let mut session = DocumentPersistenceSession::for_loaded_file(
            session_id(8)?,
            original.clone(),
            revision,
        )?;
        session.set_document_dirty(true);
        session.mark_external_state(ExternalFileState::ChangedOnDisk {
            revision: FileRevision::new(FileContentHash::from_bytes([4; 32]), 8),
        })?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        let job = spawned(session.prepare_save_to(
            snapshot,
            point,
            destination.clone(),
            SavePrecondition::Missing,
        )?)?;
        assert_eq!(session.target(), Some(original.as_path()));
        let (completion, _) = accepted(session.accept(job.run()))?;
        assert_eq!(session.target(), Some(destination.as_path()));
        let outcome = completion.result().map_err(ToString::to_string)?;
        assert_eq!(
            outcome.file_revision(),
            session.file_revision().ok_or("missing revision")?
        );
        buffer.acknowledge_saved(completion.save_point())?;
        session.set_document_dirty(buffer.is_dirty());
        assert_eq!(fs::read_to_string(&destination)?, "saved as");
        fs::remove_file(original)?;
        fs::remove_file(destination)?;
        Ok(())
    }

    #[test]
    fn close_rejects_late_work_and_new_requests() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("closed.md");
        let mut buffer = DocumentBuffer::from_text("value");
        let mut session =
            DocumentPersistenceSession::for_missing_target(session_id(9)?, path.clone())?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        let job = spawned(session.prepare_save(snapshot, point)?)?;
        session.close();
        assert!(matches!(session.state(), DocumentPersistenceState::Closed));
        assert!(matches!(session.accept(job.run()), SaveAcceptance::Closed));
        let (snapshot, point) = save_pair(&mut buffer)?;
        assert!(matches!(
            session.prepare_save(snapshot, point),
            Err(DocumentSaveError::Closed { .. })
        ));
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    #[test]
    fn generation_exhaustion_is_checked() -> Result<(), Box<dyn Error>> {
        let mut coordinator = SaveCoordinator::new(session_id(10)?)?;
        coordinator.generation = u64::MAX;
        let mut buffer = DocumentBuffer::from_text("value");
        let (snapshot, point) = save_pair(&mut buffer)?;
        assert!(matches!(
            coordinator.prepare(
                snapshot,
                point,
                PathBuf::from("value.md"),
                SavePrecondition::Missing,
            ),
            Err(DocumentSaveError::GenerationExhausted { .. })
        ));
        Ok(())
    }

    #[test]
    fn committed_directory_sync_failure_has_distinct_state_and_revision()
    -> Result<(), Box<dyn Error>> {
        let original = scratch_path("durability-original.md");
        let destination = scratch_path("durability-destination.md");
        let original_revision = FileRevision::new(FileContentHash::from_bytes([3; 32]), 4);
        let committed_revision = FileRevision::new(FileContentHash::from_bytes([9; 32]), 7);
        let mut buffer = DocumentBuffer::from_text("changed");
        let mut session = DocumentPersistenceSession::for_loaded_file(
            session_id(12)?,
            original.clone(),
            original_revision,
        )?;
        session.set_document_dirty(true);
        session.mark_external_state(ExternalFileState::ChangedOnDisk {
            revision: FileRevision::new(FileContentHash::from_bytes([4; 32]), 8),
        })?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        let job = spawned(session.prepare_save_to(
            snapshot,
            point,
            destination.clone(),
            SavePrecondition::Missing,
        )?)?;
        let SaveJob {
            ticket,
            save_point,
            target,
            precondition,
            ..
        } = job;
        let completion = SaveCompletion {
            ticket,
            save_point,
            target,
            precondition,
            result: Err(Arc::new(map_file_error(
                FileIoError::CommittedButDirectorySyncFailed {
                    path: destination.clone(),
                    file_revision: committed_revision,
                    source: io::Error::other("injected directory sync failure"),
                },
            ))),
        };
        let (completion, follow_up) = accepted(session.accept(completion))?;

        assert!(follow_up.is_none());
        assert_eq!(completion.committed_revision(), Some(committed_revision));
        assert_eq!(session.file_revision(), Some(committed_revision));
        assert_eq!(session.target(), Some(destination.as_path()));
        assert_eq!(session.external_file_state(), ExternalFileState::InSync);
        assert!(session.document_dirty());
        assert!(matches!(
            session.state(),
            DocumentPersistenceState::DurabilityUncertain {
                committed_revision: observed,
                ..
            } if *observed == committed_revision
        ));
        Ok(())
    }

    #[test]
    fn ten_mib_snapshot_streams_through_save_job() -> Result<(), Box<dyn Error>> {
        let path = scratch_path("ten-mib.md");
        let text = "x".repeat(10 * 1024 * 1024);
        let mut buffer = DocumentBuffer::from_text(&text);
        let (snapshot, point) = save_pair(&mut buffer)?;
        let mut coordinator = SaveCoordinator::new(session_id(11)?)?;
        let job = spawned(coordinator.prepare(
            snapshot,
            point,
            path.clone(),
            SavePrecondition::Missing,
        )?)?;
        assert_eq!(job.snapshot().len_bytes(), 10 * 1024 * 1024);
        let (completion, follow_up) = accepted(coordinator.accept(job.run()))?;
        assert!(follow_up.is_none());
        assert!(completion.result().is_ok());
        assert_eq!(fs::metadata(&path)?.len(), 10 * 1024 * 1024);
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    #[ignore = "run through scripts/run-stability-soak.sh"]
    fn persistence_session_soak_uses_only_temporary_files() -> Result<(), Box<dyn Error>> {
        use crate::{SelfSaveClassification, SelfSaveRegistry};

        let seed = std::env::var("UMARK_SOAK_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x554d_4152_4b14_0003);
        let directory = scratch_path("persistence-soak");
        fs::create_dir_all(&directory)?;
        let path = directory.join("session.md");
        fs::write(&path, "initial")?;
        let loaded = load_utf8_file_blocking(&path)?;
        let (mut buffer, opened_revision) = loaded.into_parts();
        let mut session = DocumentPersistenceSession::for_loaded_file(
            session_id(10_000)?,
            path.clone(),
            opened_revision,
        )?;
        let mut self_saves = SelfSaveRegistry::default();

        for cycle in 0..200 {
            let text = format!("cycle={cycle} seed={seed} 中文 😀\r\n");
            replace_all(&mut buffer, &text)?;
            session.set_document_dirty(buffer.is_dirty());
            let (snapshot, point) = save_pair(&mut buffer)?;
            let job = spawned(session.prepare_save(snapshot, point)?)?;
            let generation = job.ticket().generation();
            let (completion, follow_up) = accepted(session.accept(job.run()))?;
            assert!(follow_up.is_none());
            let committed = completion
                .committed_revision()
                .ok_or("successful save did not report a revision")?;
            buffer.acknowledge_saved(completion.save_point())?;
            session.set_document_dirty(buffer.is_dirty());
            assert!(!buffer.is_dirty());
            assert_eq!(fs::read_to_string(&path)?, text);
            if cycle < 100 {
                let now = Instant::now();
                self_saves.record_successful_save(&path, committed, generation, now)?;
                assert!(matches!(
                    self_saves.classify(&path, Some(committed), now)?,
                    SelfSaveClassification::SelfSave { save_generation }
                        if save_generation == generation.get()
                ));
            }
        }

        for cycle in 0..100 {
            let external = format!("external={cycle} seed={seed}\n");
            fs::write(&path, &external)?;
            let loaded = load_utf8_file_blocking(&path)?;
            let revision = loaded.file_revision();
            session.mark_external_state(ExternalFileState::ChangedOnDisk { revision })?;
            let _outcome =
                session.reload_external_document(&mut buffer, loaded, collapsed(usize::MAX))?;
            assert_eq!(buffer.materialize_text(), external);
            assert!(!buffer.is_dirty());
        }

        let current = read_file_revision_blocking(&path)?;
        for cycle in 0..100u64 {
            let mut dirty = DocumentPersistenceSession::for_loaded_file(
                session_id(20_000 + cycle)?,
                path.clone(),
                current,
            )?;
            dirty.set_document_dirty(true);
            let changed = FileRevision::new(
                FileContentHash::from_bytes([u8::try_from(cycle % 251)?; 32]),
                cycle + 1,
            );
            dirty.mark_external_state(ExternalFileState::ChangedOnDisk { revision: changed })?;
            assert!(matches!(
                dirty.state(),
                DocumentPersistenceState::Conflict {
                    disk_revision: Some(observed)
                } if *observed == changed
            ));
        }

        fs::remove_dir_all(&directory)?;
        eprintln!(
            "PersistenceSoakF1 seed={seed} save=100 autosave=100 selfSave=100 reload=100 conflict=100"
        );
        Ok(())
    }

    #[test]
    #[ignore = "run through scripts/run-stability-soak.sh"]
    fn save_generation_soak_retains_only_active_and_latest() -> Result<(), Box<dyn Error>> {
        let seed = std::env::var("UMARK_SOAK_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x554d_4152_4b14_0003);
        let directory = scratch_path("save-generation-soak");
        fs::create_dir_all(&directory)?;
        let path = directory.join("coalesced.md");
        let mut buffer = DocumentBuffer::from_text("initial");
        let mut coordinator = SaveCoordinator::new(session_id(30_000)?)?;
        let (snapshot, point) = save_pair(&mut buffer)?;
        let active = spawned(coordinator.prepare(
            snapshot,
            point,
            path.clone(),
            SavePrecondition::Missing,
        )?)?;
        let active_ticket = active.ticket().clone();

        for generation in 1..500 {
            replace_all(
                &mut buffer,
                &format!("seed={seed} generation={generation} 中文 😀\n"),
            )?;
            let (snapshot, point) = save_pair(&mut buffer)?;
            assert!(matches!(
                coordinator.prepare(snapshot, point, path.clone(), SavePrecondition::Missing,)?,
                SavePreparation::PendingLatest { .. }
            ));
            assert!(coordinator.has_in_flight_job());
            assert!(coordinator.has_pending_latest());
        }

        let (first_completion, follow_up) = accepted(coordinator.accept(active.run()))?;
        assert!(first_completion.result().is_ok());
        assert!(matches!(
            coordinator.accept(synthetic_completion(active_ticket)),
            SaveAcceptance::Duplicate
        ));
        let latest = follow_up.ok_or("latest save candidate was not promoted")?;
        assert!(!coordinator.has_pending_latest());
        let latest_point = latest.save_point().clone();
        let (latest_completion, no_more) = accepted(coordinator.accept(latest.run()))?;
        assert!(no_more.is_none());
        assert!(latest_completion.result().is_ok());
        assert_eq!(latest_completion.save_point(), &latest_point);
        buffer.acknowledge_saved(latest_completion.save_point())?;
        assert_eq!(fs::read_to_string(&path)?, buffer.materialize_text());
        assert!(!buffer.is_dirty());
        assert!(!coordinator.has_in_flight_job());
        assert!(!coordinator.has_pending_latest());
        let closed_path = directory.join("closed.md");
        let (snapshot, point) = save_pair(&mut buffer)?;
        let late = spawned(coordinator.prepare(
            snapshot,
            point,
            closed_path,
            SavePrecondition::Missing,
        )?)?;
        coordinator.close();
        assert!(matches!(
            coordinator.accept(late.run()),
            SaveAcceptance::Closed
        ));
        fs::remove_dir_all(&directory)?;
        eprintln!("SaveGenerationSoakF1 seed={seed} intents=500 runnable=2 closed=rejected");
        Ok(())
    }

    #[test]
    fn jobs_and_completions_are_send_static() {
        assert_send_static::<SaveJob>();
        assert_send_static::<SaveCompletion>();
    }
}
