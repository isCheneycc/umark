//! Executor-neutral crash-recovery jobs, arbitration, cleanup, and launch scan.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use thiserror::Error;
use umark_document::{
    DocumentSnapshot, FileRevision, RecoveredDocument, RecoveryError, RecoveryId,
    RecoveryRemovalOutcome, RecoveryRevision, RecoveryStore, RecoveryWritePrecondition,
};

use crate::DocumentSessionId;

static NEXT_RECOVERY_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

/// Checked process-local Recovery operation generation.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RecoveryGeneration(u64);

impl RecoveryGeneration {
    /// Returns the process-local generation value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Opaque identity pairing a Recovery job with its session and coordinator.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct RecoveryTicket {
    coordinator_id: u64,
    session_id: DocumentSessionId,
    generation: RecoveryGeneration,
}

impl RecoveryTicket {
    /// Returns the document session that created this ticket.
    #[must_use]
    pub const fn session_id(&self) -> DocumentSessionId {
        self.session_id
    }

    /// Returns the operation generation.
    #[must_use]
    pub const fn generation(&self) -> RecoveryGeneration {
        self.generation
    }
}

/// Kind of blocking Recovery operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryOperation {
    /// Atomically write a committed document snapshot.
    Write,
    /// Remove one exact physical record if it is still current.
    Cleanup {
        /// Exact record identity supplied to guarded removal.
        expected: RecoveryRevision,
    },
}

enum RecoveryRequestKind {
    Write {
        snapshot: DocumentSnapshot,
        source_path: Option<PathBuf>,
        source_revision: Option<FileRevision>,
    },
    CleanupExact {
        expected: RecoveryRevision,
    },
    CleanupCurrent,
}

struct RecoveryRequest {
    ticket: RecoveryTicket,
    kind: RecoveryRequestKind,
}

impl fmt::Debug for RecoveryRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match &self.kind {
            RecoveryRequestKind::Write { .. } => "write",
            RecoveryRequestKind::CleanupExact { .. } => "cleanup-exact",
            RecoveryRequestKind::CleanupCurrent => "cleanup-current",
        };
        formatter
            .debug_struct("RecoveryRequest")
            .field("ticket", &self.ticket)
            .field("kind", &kind)
            .finish_non_exhaustive()
    }
}

impl RecoveryRequest {
    fn into_job(
        self,
        store: RecoveryStore,
        recovery_id: RecoveryId,
        current: Option<RecoveryRevision>,
    ) -> Option<RecoveryJob> {
        let operation = match self.kind {
            RecoveryRequestKind::Write {
                snapshot,
                source_path,
                source_revision,
            } => RecoveryJobOperation::Write {
                snapshot,
                source_path,
                source_revision,
                precondition: current.map_or(
                    RecoveryWritePrecondition::Missing,
                    RecoveryWritePrecondition::Unmodified,
                ),
            },
            RecoveryRequestKind::CleanupExact { expected } => {
                RecoveryJobOperation::Cleanup { expected }
            }
            RecoveryRequestKind::CleanupCurrent => {
                RecoveryJobOperation::Cleanup { expected: current? }
            }
        };
        Some(RecoveryJob {
            ticket: self.ticket,
            store,
            recovery_id,
            operation,
        })
    }
}

enum RecoveryJobOperation {
    Write {
        snapshot: DocumentSnapshot,
        source_path: Option<PathBuf>,
        source_revision: Option<FileRevision>,
        precondition: RecoveryWritePrecondition,
    },
    Cleanup {
        expected: RecoveryRevision,
    },
}

/// A self-contained blocking Recovery operation.
///
/// The job owns no executor or UI state and can be moved to a blocking worker.
pub struct RecoveryJob {
    ticket: RecoveryTicket,
    store: RecoveryStore,
    recovery_id: RecoveryId,
    operation: RecoveryJobOperation,
}

impl RecoveryJob {
    /// Executes the atomic write or guarded cleanup on the caller's worker.
    #[must_use]
    pub fn run(self) -> RecoveryCompletion {
        let operation = match self.operation {
            RecoveryJobOperation::Write {
                snapshot,
                source_path,
                source_revision,
                precondition,
            } => {
                let result = self
                    .store
                    .write_if_current_blocking(
                        self.recovery_id,
                        &snapshot,
                        source_path.as_deref(),
                        source_revision,
                        precondition,
                    )
                    .map(RecoveryJobOutcome::Written)
                    .map_err(Arc::new);
                return RecoveryCompletion {
                    ticket: self.ticket,
                    recovery_id: self.recovery_id,
                    operation: RecoveryOperation::Write,
                    result,
                };
            }
            RecoveryJobOperation::Cleanup { expected } => {
                let result = self
                    .store
                    .remove_if_current_blocking(self.recovery_id, expected)
                    .map(|outcome| RecoveryJobOutcome::Cleaned { expected, outcome })
                    .map_err(Arc::new);
                (RecoveryOperation::Cleanup { expected }, result)
            }
        };
        RecoveryCompletion {
            ticket: self.ticket,
            recovery_id: self.recovery_id,
            operation: operation.0,
            result: operation.1,
        }
    }

    /// Returns the arbitration ticket.
    #[must_use]
    pub const fn ticket(&self) -> &RecoveryTicket {
        &self.ticket
    }

    /// Returns the fixed Recovery slot identifier.
    #[must_use]
    pub const fn recovery_id(&self) -> RecoveryId {
        self.recovery_id
    }

    /// Returns the blocking operation kind.
    #[must_use]
    pub const fn operation(&self) -> RecoveryOperation {
        match &self.operation {
            RecoveryJobOperation::Write { .. } => RecoveryOperation::Write,
            RecoveryJobOperation::Cleanup { expected } => RecoveryOperation::Cleanup {
                expected: *expected,
            },
        }
    }
}

impl fmt::Debug for RecoveryJob {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecoveryJob")
            .field("ticket", &self.ticket)
            .field("recovery_id", &self.recovery_id)
            .field("operation", &self.operation())
            .finish_non_exhaustive()
    }
}

/// Successful output of one blocking Recovery operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryJobOutcome {
    /// A committed snapshot replaced the slot and produced this exact identity.
    Written(RecoveryRevision),
    /// Guarded cleanup completed without deleting a superseding record.
    Cleaned {
        /// Revision the cleanup attempted to remove.
        expected: RecoveryRevision,
        /// Exact guarded removal result.
        outcome: RecoveryRemovalOutcome,
    },
}

/// Result returned by one blocking Recovery job.
pub struct RecoveryCompletion {
    ticket: RecoveryTicket,
    recovery_id: RecoveryId,
    operation: RecoveryOperation,
    result: Result<RecoveryJobOutcome, Arc<RecoveryError>>,
}

impl RecoveryCompletion {
    /// Returns the originating arbitration ticket.
    #[must_use]
    pub const fn ticket(&self) -> &RecoveryTicket {
        &self.ticket
    }

    /// Returns the fixed Recovery slot identifier.
    #[must_use]
    pub const fn recovery_id(&self) -> RecoveryId {
        self.recovery_id
    }

    /// Returns the operation attempted by the worker.
    #[must_use]
    pub const fn operation(&self) -> RecoveryOperation {
        self.operation
    }

    /// Borrows the exact operation result.
    pub fn result(&self) -> Result<RecoveryJobOutcome, &RecoveryError> {
        self.result.as_ref().map_err(Arc::as_ref).copied()
    }

    /// Returns an owned shared error for diagnostics.
    #[must_use]
    pub fn error(&self) -> Option<Arc<RecoveryError>> {
        self.result.as_ref().err().cloned()
    }

    /// Returns the physical record identity when bytes reached the final path.
    ///
    /// This includes the durability-uncertain case where atomic rename
    /// succeeded but parent-directory synchronization failed. Callers must
    /// still surface that error and fail closed, while retaining the identity
    /// needed for later revision-guarded cleanup.
    #[must_use]
    pub fn committed_revision(&self) -> Option<RecoveryRevision> {
        match &self.result {
            Ok(RecoveryJobOutcome::Written(revision)) => Some(*revision),
            Err(error) => match error.as_ref() {
                RecoveryError::CommittedButDirectorySyncFailed { revision, .. } => Some(*revision),
                _ => None,
            },
            Ok(RecoveryJobOutcome::Cleaned { .. }) => None,
        }
    }
}

impl fmt::Debug for RecoveryCompletion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecoveryCompletion")
            .field("ticket", &self.ticket)
            .field("recovery_id", &self.recovery_id)
            .field("operation", &self.operation)
            .field("result", &self.result)
            .finish()
    }
}

/// Result of preparing a Recovery operation.
#[must_use]
#[derive(Debug)]
pub enum RecoveryPreparation {
    /// No operation is needed because no current record is known.
    NoRecord,
    /// No job was active, so the caller must schedule this one now.
    Spawn(RecoveryJob),
    /// A job was active; this request replaced any prior pending intent.
    PendingLatest {
        /// Ticket of the only currently runnable job.
        active: RecoveryTicket,
        /// Ticket reserved for the latest pending operation.
        pending: RecoveryTicket,
    },
}

impl RecoveryPreparation {
    /// Consumes the preparation and returns a runnable job when present.
    #[must_use]
    pub fn into_job(self) -> Option<RecoveryJob> {
        match self {
            Self::Spawn(job) => Some(job),
            Self::NoRecord | Self::PendingLatest { .. } => None,
        }
    }

    /// Returns the current request ticket when an operation was prepared.
    #[must_use]
    pub const fn request_ticket(&self) -> Option<&RecoveryTicket> {
        match self {
            Self::NoRecord => None,
            Self::Spawn(job) => Some(job.ticket()),
            Self::PendingLatest { pending, .. } => Some(pending),
        }
    }
}

/// Classification returned when a Recovery completion reaches a coordinator.
#[must_use]
pub enum RecoveryAcceptance {
    /// The unique in-flight completion was accepted.
    Accepted {
        /// Completion for the operation that actually ran.
        completion: Box<RecoveryCompletion>,
        /// Latest pending operation promoted after acceptance, when resolvable.
        follow_up: Option<Box<RecoveryJob>>,
        /// A pending cleanup-current request became a successful no-op because
        /// the completed operation left no owned record to remove.
        follow_up_cleanup_no_record: bool,
    },
    /// The completion no longer represents the active operation.
    StaleGeneration,
    /// The completion belongs to another session, coordinator, or Recovery slot.
    ForeignCoordinator,
    /// The exact completion ticket was already accepted.
    Duplicate,
    /// The owning session closed before completion arrived.
    Closed,
}

impl fmt::Debug for RecoveryAcceptance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Accepted {
                completion,
                follow_up,
                follow_up_cleanup_no_record,
            } => formatter
                .debug_struct("Accepted")
                .field("completion", completion)
                .field(
                    "follow_up_generation",
                    &follow_up.as_ref().map(|job| job.ticket().generation()),
                )
                .field("follow_up_cleanup_no_record", follow_up_cleanup_no_record)
                .finish(),
            Self::StaleGeneration => formatter.write_str("StaleGeneration"),
            Self::ForeignCoordinator => formatter.write_str("ForeignCoordinator"),
            Self::Duplicate => formatter.write_str("Duplicate"),
            Self::Closed => formatter.write_str("Closed"),
        }
    }
}

/// Checked Recovery coordination failure.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum RecoveryCoordinationError {
    /// The process-local coordinator identity counter cannot advance safely.
    #[error("Recovery coordinator identity space is exhausted")]
    CoordinatorIdentityExhausted,
    /// A session-local generation cannot advance without wrapping.
    #[error("Recovery generation is exhausted for document session {session_id:?} at {current}")]
    GenerationExhausted {
        /// Session whose generation was exhausted.
        session_id: DocumentSessionId,
        /// Last allocated generation.
        current: u64,
    },
    /// The coordinator has been closed permanently.
    #[error("Recovery coordinator for document session {session_id:?} is closed")]
    Closed {
        /// Closed session.
        session_id: DocumentSessionId,
    },
}

/// Single-flight latest-operation coordinator for one Recovery slot.
///
/// Writes and cleanup share one serial lane. While a job runs, a newer write or
/// cleanup replaces the prior pending intent. `prepare_cleanup_current` can be
/// queued behind an active write; after that write completes it resolves to the
/// exact resulting `RecoveryRevision`, preventing a save-clean race from
/// leaving an obsolete dirty record behind.
#[derive(Debug)]
pub struct RecoveryCoordinator {
    coordinator_id: u64,
    session_id: DocumentSessionId,
    store: RecoveryStore,
    recovery_id: RecoveryId,
    generation: u64,
    in_flight: Option<RecoveryTicket>,
    pending_latest: Option<RecoveryRequest>,
    last_accepted: Option<RecoveryTicket>,
    current_record_revision: Option<RecoveryRevision>,
    closed: bool,
}

impl RecoveryCoordinator {
    /// Creates a coordinator for one stable Recovery slot.
    ///
    /// # Errors
    ///
    /// Returns a checked process-local identity allocation failure.
    pub fn new(
        session_id: DocumentSessionId,
        store: RecoveryStore,
        recovery_id: RecoveryId,
    ) -> Result<Self, RecoveryCoordinationError> {
        let coordinator_id = NEXT_RECOVERY_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| RecoveryCoordinationError::CoordinatorIdentityExhausted)?;
        Ok(Self {
            coordinator_id,
            session_id,
            store,
            recovery_id,
            generation: 0,
            in_flight: None,
            pending_latest: None,
            last_accepted: None,
            current_record_revision: None,
            closed: false,
        })
    }

    /// Seeds the physical record already discovered during launch recovery.
    ///
    /// This does not perform I/O and is intended only for a revision returned by
    /// the same store's validated read path.
    pub fn set_current_record_revision(&mut self, revision: RecoveryRevision) {
        self.current_record_revision = Some(revision);
    }

    /// Prepares an atomic write of a committed snapshot.
    ///
    /// The document crate rejects transient composition snapshots even if a
    /// caller bypasses its `committed_snapshot` boundary.
    ///
    /// # Errors
    ///
    /// Returns a checked generation error after close or exhaustion.
    pub fn prepare_write(
        &mut self,
        snapshot: DocumentSnapshot,
        source_path: Option<PathBuf>,
        source_revision: Option<FileRevision>,
    ) -> Result<RecoveryPreparation, RecoveryCoordinationError> {
        self.prepare(RecoveryRequestKind::Write {
            snapshot,
            source_path,
            source_revision,
        })
    }

    /// Prepares guarded removal of one exact record revision.
    ///
    /// # Errors
    ///
    /// Returns a checked generation error after close or exhaustion.
    pub fn prepare_cleanup(
        &mut self,
        expected: RecoveryRevision,
    ) -> Result<RecoveryPreparation, RecoveryCoordinationError> {
        self.prepare(RecoveryRequestKind::CleanupExact { expected })
    }

    /// Removes the latest accepted record, resolving behind an active write.
    ///
    /// If no job is active and no current record is known, this returns
    /// [`RecoveryPreparation::NoRecord`] without allocating a generation.
    ///
    /// # Errors
    ///
    /// Returns a checked generation error after close or exhaustion.
    pub fn prepare_cleanup_current(
        &mut self,
    ) -> Result<RecoveryPreparation, RecoveryCoordinationError> {
        if self.closed {
            return Err(RecoveryCoordinationError::Closed {
                session_id: self.session_id,
            });
        }
        if self.in_flight.is_none() && self.current_record_revision.is_none() {
            return Ok(RecoveryPreparation::NoRecord);
        }
        self.prepare(RecoveryRequestKind::CleanupCurrent)
    }

    /// Accepts only the unique completion for the currently runnable job.
    ///
    /// The latest pending request is promoted after either success or failure;
    /// Recovery write failures never clear document dirty state and do not make
    /// a newer committed candidate disappear.
    pub fn accept(&mut self, completion: RecoveryCompletion) -> RecoveryAcceptance {
        if self.closed {
            return RecoveryAcceptance::Closed;
        }
        if completion.ticket.coordinator_id != self.coordinator_id
            || completion.ticket.session_id != self.session_id
            || completion.recovery_id != self.recovery_id
        {
            return RecoveryAcceptance::ForeignCoordinator;
        }
        if self
            .last_accepted
            .as_ref()
            .is_some_and(|ticket| ticket == &completion.ticket)
        {
            return RecoveryAcceptance::Duplicate;
        }
        if self.in_flight.as_ref() != Some(&completion.ticket) {
            return RecoveryAcceptance::StaleGeneration;
        }

        self.in_flight = None;
        self.last_accepted = Some(completion.ticket.clone());
        if let Some(revision) = completion.committed_revision() {
            self.current_record_revision = Some(revision);
        }
        if let Ok(outcome) = completion.result() {
            match outcome {
                RecoveryJobOutcome::Written(_) => {}
                RecoveryJobOutcome::Cleaned { expected, outcome } => match outcome {
                    RecoveryRemovalOutcome::Missing | RecoveryRemovalOutcome::Removed => {
                        if self.current_record_revision == Some(expected) {
                            self.current_record_revision = None;
                        }
                    }
                    RecoveryRemovalOutcome::Superseded { .. } => {
                        // The different record may belong to another session or
                        // process. Observing its identity does not transfer
                        // ownership: adopting it here would let a later cleanup
                        // delete, or a later write replace, foreign Recovery
                        // bytes after the first exact guard correctly preserved
                        // them.
                        self.current_record_revision = None;
                    }
                },
            }
        }

        let pending_latest = self.pending_latest.take();
        let follow_up_cleanup_no_record = pending_latest.as_ref().is_some_and(|request| {
            matches!(request.kind, RecoveryRequestKind::CleanupCurrent)
                && self.current_record_revision.is_none()
        });
        let follow_up = pending_latest.and_then(|request| {
            let job = request.into_job(
                self.store.clone(),
                self.recovery_id,
                self.current_record_revision,
            )?;
            self.in_flight = Some(job.ticket().clone());
            Some(job)
        });
        RecoveryAcceptance::Accepted {
            completion: Box::new(completion),
            follow_up: follow_up.map(Box::new),
            follow_up_cleanup_no_record,
        }
    }

    /// Permanently closes the coordinator and rejects late completions.
    pub fn close(&mut self) {
        self.closed = true;
        self.in_flight = None;
        self.pending_latest = None;
    }

    /// Returns the stable slot identifier.
    #[must_use]
    pub const fn recovery_id(&self) -> RecoveryId {
        self.recovery_id
    }

    /// Returns the latest physical record identity owned by this coordinator.
    ///
    /// A superseding record observed during cleanup is deliberately not
    /// adopted; ownership becomes unknown instead.
    #[must_use]
    pub const fn current_record_revision(&self) -> Option<RecoveryRevision> {
        self.current_record_revision
    }

    /// Reports whether one blocking job is currently permitted.
    #[must_use]
    pub const fn has_in_flight_job(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Reports whether a newer operation is waiting.
    #[must_use]
    pub const fn has_pending_latest(&self) -> bool {
        self.pending_latest.is_some()
    }

    /// Reports whether this coordinator rejects future work.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    fn prepare(
        &mut self,
        kind: RecoveryRequestKind,
    ) -> Result<RecoveryPreparation, RecoveryCoordinationError> {
        if self.closed {
            return Err(RecoveryCoordinationError::Closed {
                session_id: self.session_id,
            });
        }
        let generation = self.next_generation()?;
        let ticket = RecoveryTicket {
            coordinator_id: self.coordinator_id,
            session_id: self.session_id,
            generation,
        };
        let request = RecoveryRequest {
            ticket: ticket.clone(),
            kind,
        };
        if let Some(active) = &self.in_flight {
            let active = active.clone();
            self.pending_latest = Some(request);
            Ok(RecoveryPreparation::PendingLatest {
                active,
                pending: ticket,
            })
        } else {
            let Some(job) = request.into_job(
                self.store.clone(),
                self.recovery_id,
                self.current_record_revision,
            ) else {
                return Ok(RecoveryPreparation::NoRecord);
            };
            self.pending_latest = None;
            self.in_flight = Some(ticket);
            Ok(RecoveryPreparation::Spawn(job))
        }
    }

    fn next_generation(&mut self) -> Result<RecoveryGeneration, RecoveryCoordinationError> {
        let next = self.generation.checked_add(1).ok_or(
            RecoveryCoordinationError::GenerationExhausted {
                session_id: self.session_id,
                current: self.generation,
            },
        )?;
        self.generation = next;
        Ok(RecoveryGeneration(next))
    }
}

/// Per-entry failure discovered while scanning launch Recovery candidates.
#[derive(Debug)]
pub struct RecoveryScanDiagnostic {
    id: Option<RecoveryId>,
    error: RecoveryError,
}

impl RecoveryScanDiagnostic {
    /// Returns the candidate identifier, or `None` for a malformed directory entry.
    #[must_use]
    pub const fn id(&self) -> Option<RecoveryId> {
        self.id
    }

    /// Returns the exact validation or I/O failure.
    #[must_use]
    pub const fn error(&self) -> &RecoveryError {
        &self.error
    }
}

/// Valid launch Recovery candidates plus failures that did not hide siblings.
#[derive(Debug)]
pub struct RecoveryScanCompletion {
    candidates: Vec<RecoveredDocument>,
    diagnostics: Vec<RecoveryScanDiagnostic>,
}

impl RecoveryScanCompletion {
    /// Returns fully validated candidates in deterministic identifier order.
    #[must_use]
    pub fn candidates(&self) -> &[RecoveredDocument] {
        &self.candidates
    }

    /// Returns recoverable per-item scan failures.
    #[must_use]
    pub fn diagnostics(&self) -> &[RecoveryScanDiagnostic] {
        &self.diagnostics
    }

    /// Splits the completion into owned candidates and diagnostics.
    #[must_use]
    pub fn into_parts(self) -> (Vec<RecoveredDocument>, Vec<RecoveryScanDiagnostic>) {
        (self.candidates, self.diagnostics)
    }
}

/// A blocking launch scan that isolates corrupt Recovery items.
#[derive(Clone, Debug)]
pub struct RecoveryScanJob {
    store: RecoveryStore,
}

impl RecoveryScanJob {
    /// Creates a scan for one Recovery store.
    #[must_use]
    pub const fn new(store: RecoveryStore) -> Self {
        Self { store }
    }

    /// Scans and decodes candidates on the caller's blocking worker.
    ///
    /// # Errors
    ///
    /// Returns a top-level error when the store cannot pass its background
    /// write/durability probe or the root cannot be opened and validated.
    /// Entry-local listing and record errors become diagnostics.
    pub fn run(self) -> Result<RecoveryScanCompletion, RecoveryError> {
        self.store.probe_writable_blocking()?;
        let listing = self.store.list_tolerant_blocking()?;
        let (ids, listing_diagnostics) = listing.into_parts();
        let mut diagnostics = listing_diagnostics
            .into_iter()
            .map(|error| RecoveryScanDiagnostic { id: None, error })
            .collect::<Vec<_>>();
        let mut candidates = Vec::with_capacity(ids.len());
        for id in ids {
            match self.store.read_blocking(id) {
                Ok(candidate) => candidates.push(candidate),
                Err(error) => diagnostics.push(RecoveryScanDiagnostic {
                    id: Some(id),
                    error,
                }),
            }
        }
        Ok(RecoveryScanCompletion {
            candidates,
            diagnostics,
        })
    }

    /// Returns the configured store root.
    #[must_use]
    pub fn root(&self) -> &Path {
        self.store.root()
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::io;
    use std::time::{SystemTime, UNIX_EPOCH};

    use umark_document::{DocumentBuffer, SourceSpan, TextEdit, Utf8Offset};

    use super::*;

    fn scratch_store(label: &str) -> RecoveryStore {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        RecoveryStore::new(std::env::temp_dir().join(format!(
            "umark-workspace-recovery-{}-{label}-{nanos}",
            std::process::id()
        )))
    }

    fn session(value: u64) -> Result<DocumentSessionId, Box<dyn Error>> {
        Ok(DocumentSessionId::try_new(value)?)
    }

    fn changed_document(text: &str) -> Result<DocumentBuffer, Box<dyn Error>> {
        let mut document = DocumentBuffer::new();
        let selection = umark_document::Selection::collapsed(umark_document::TextAnchor::after(
            Utf8Offset::new(text.len()),
        ));
        let transaction = umark_document::EditTransaction::try_new(
            [TextEdit::new(
                SourceSpan::empty_at(Utf8Offset::new(0)),
                text,
            )],
            umark_document::Selection::collapsed(umark_document::TextAnchor::before(
                Utf8Offset::new(0),
            )),
            selection,
            umark_document::EditKind::Insert,
            document.revision(),
        )?;
        let _ = document.apply_transaction(transaction)?;
        Ok(document)
    }

    fn spawned(preparation: RecoveryPreparation) -> Result<RecoveryJob, Box<dyn Error>> {
        match preparation {
            RecoveryPreparation::Spawn(job) => Ok(job),
            RecoveryPreparation::NoRecord => Err("expected Recovery job, found no record".into()),
            RecoveryPreparation::PendingLatest { .. } => {
                Err("expected runnable Recovery job, found pending request".into())
            }
        }
    }

    fn accepted(
        acceptance: RecoveryAcceptance,
    ) -> Result<(RecoveryCompletion, Option<RecoveryJob>), Box<dyn Error>> {
        match acceptance {
            RecoveryAcceptance::Accepted {
                completion,
                follow_up,
                ..
            } => Ok((*completion, follow_up.map(|job| *job))),
            other => Err(format!("expected accepted Recovery completion, got {other:?}").into()),
        }
    }

    #[test]
    fn latest_write_runs_serially_and_replaces_older_pending_candidate()
    -> Result<(), Box<dyn Error>> {
        let store = scratch_store("latest");
        let id = RecoveryId::from_stable_key(b"latest");
        let mut coordinator = RecoveryCoordinator::new(session(1)?, store.clone(), id)?;
        let first = changed_document("first")?.committed_snapshot()?;
        let second = changed_document("superseded")?.committed_snapshot()?;
        let latest = changed_document("latest")?.committed_snapshot()?;
        let first_job = spawned(coordinator.prepare_write(first, None, None)?)?;
        assert!(matches!(
            coordinator.prepare_write(second, None, None)?,
            RecoveryPreparation::PendingLatest { .. }
        ));
        assert!(matches!(
            coordinator.prepare_write(latest, None, None)?,
            RecoveryPreparation::PendingLatest { .. }
        ));

        let (_, follow_up) = accepted(coordinator.accept(first_job.run()))?;
        let follow_up = follow_up.ok_or("latest Recovery write was not promoted")?;
        let (_, none) = accepted(coordinator.accept(follow_up.run()))?;
        assert!(none.is_none());
        assert_eq!(store.read_blocking(id)?.text(), "latest");
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn cleanup_current_queued_behind_write_removes_exact_written_revision()
    -> Result<(), Box<dyn Error>> {
        let store = scratch_store("cleanup-race");
        let id = RecoveryId::from_stable_key(b"cleanup-race");
        let mut coordinator = RecoveryCoordinator::new(session(2)?, store.clone(), id)?;
        let snapshot = changed_document("dirty")?.committed_snapshot()?;
        let write = spawned(coordinator.prepare_write(snapshot, None, None)?)?;
        assert!(matches!(
            coordinator.prepare_cleanup_current()?,
            RecoveryPreparation::PendingLatest { .. }
        ));

        let (_, cleanup) = accepted(coordinator.accept(write.run()))?;
        let cleanup = cleanup.ok_or("cleanup was not promoted after write")?;
        let expected = match cleanup.operation() {
            RecoveryOperation::Cleanup { expected } => expected,
            RecoveryOperation::Write => return Err("expected cleanup operation".into()),
        };
        assert_eq!(coordinator.current_record_revision(), Some(expected));
        let (completion, none) = accepted(coordinator.accept(cleanup.run()))?;
        assert!(none.is_none());
        let cleanup_result = match completion.result() {
            Ok(result) => result,
            Err(error) => return Err(error.to_string().into()),
        };
        assert!(matches!(
            cleanup_result,
            RecoveryJobOutcome::Cleaned {
                outcome: RecoveryRemovalOutcome::Removed,
                ..
            }
        ));
        assert_eq!(coordinator.current_record_revision(), None);
        assert!(store.list_blocking()?.is_empty());
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn superseded_cleanup_never_adopts_or_mutates_the_foreign_record() -> Result<(), Box<dyn Error>>
    {
        let store = scratch_store("superseded-ownership");
        let id = RecoveryId::from_stable_key(b"superseded-ownership");
        let mut coordinator = RecoveryCoordinator::new(session(8)?, store.clone(), id)?;

        let first = changed_document("owned A")?.committed_snapshot()?;
        let first_write = spawned(coordinator.prepare_write(first, None, None)?)?;
        let _ = accepted(coordinator.accept(first_write.run()))?;
        let owned = coordinator
            .current_record_revision()
            .ok_or("coordinator did not retain its accepted record")?;

        let foreign = changed_document("foreign B")?.committed_snapshot()?;
        let foreign_revision = store.write_blocking(id, &foreign, None, None)?;
        assert_ne!(foreign_revision, owned);

        let cleanup = spawned(coordinator.prepare_cleanup_current()?)?;
        let (completion, follow_up) = accepted(coordinator.accept(cleanup.run()))?;
        assert!(follow_up.is_none());
        assert!(matches!(
            completion.result(),
            Ok(RecoveryJobOutcome::Cleaned {
                expected,
                outcome: RecoveryRemovalOutcome::Superseded { current },
            }) if expected == owned && current == foreign_revision
        ));
        assert_eq!(coordinator.current_record_revision(), None);
        assert!(matches!(
            coordinator.prepare_cleanup_current()?,
            RecoveryPreparation::NoRecord
        ));

        let later = changed_document("later local")?.committed_snapshot()?;
        let later_write = spawned(coordinator.prepare_write(later, None, None)?)?;
        let (completion, none) = accepted(coordinator.accept(later_write.run()))?;
        assert!(none.is_none());
        assert!(matches!(
            completion.result(),
            Err(RecoveryError::FileIo(umark_document::FileIoError::PreconditionFailed {
                expected: umark_document::SavePrecondition::Missing,
                actual: Some(actual),
                ..
            })) if *actual == foreign_revision.file_revision()
        ));
        assert_eq!(store.read_blocking(id)?.text(), "foreign B");
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn failed_recovery_write_keeps_document_dirty_and_promotes_latest_candidate()
    -> Result<(), Box<dyn Error>> {
        let store = scratch_store("write-failure");
        let id = RecoveryId::from_stable_key(b"write-failure");
        let mut coordinator = RecoveryCoordinator::new(session(5)?, store.clone(), id)?;
        let document = changed_document("unsaved local")?;
        assert!(document.is_dirty());
        let failing = spawned(coordinator.prepare_write(
            document.committed_snapshot()?,
            Some(PathBuf::from("relative.md")),
            None,
        )?)?;
        assert!(matches!(
            coordinator.prepare_write(document.committed_snapshot()?, None, None)?,
            RecoveryPreparation::PendingLatest { .. }
        ));

        let (failed, follow_up) = accepted(coordinator.accept(failing.run()))?;
        assert!(matches!(
            failed.result(),
            Err(RecoveryError::InvalidSourcePath { .. })
        ));
        assert!(document.is_dirty());
        let follow_up = follow_up.ok_or("latest Recovery candidate was not promoted")?;
        let (written, none) = accepted(coordinator.accept(follow_up.run()))?;
        assert!(none.is_none());
        assert!(matches!(
            written.result(),
            Ok(RecoveryJobOutcome::Written(_))
        ));
        assert!(document.is_dirty());
        assert_eq!(store.read_blocking(id)?.text(), "unsaved local");
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn cleanup_queued_behind_failed_write_resolves_as_no_record() -> Result<(), Box<dyn Error>> {
        let store = scratch_store("failed-write-cleanup");
        let id = RecoveryId::from_stable_key(b"failed-write-cleanup");
        let mut coordinator = RecoveryCoordinator::new(session(9)?, store.clone(), id)?;
        let snapshot = changed_document("discard me")?.committed_snapshot()?;
        let write = spawned(coordinator.prepare_write(
            snapshot,
            Some(PathBuf::from("relative.md")),
            None,
        )?)?;
        assert!(matches!(
            coordinator.prepare_cleanup_current()?,
            RecoveryPreparation::PendingLatest { .. }
        ));

        match coordinator.accept(write.run()) {
            RecoveryAcceptance::Accepted {
                completion,
                follow_up,
                follow_up_cleanup_no_record,
            } => {
                assert!(completion.result().is_err());
                assert!(follow_up.is_none());
                assert!(follow_up_cleanup_no_record);
            }
            other => return Err(format!("unexpected acceptance: {other:?}").into()),
        }
        assert_eq!(coordinator.current_record_revision(), None);
        assert!(matches!(
            coordinator.prepare_cleanup_current()?,
            RecoveryPreparation::NoRecord
        ));
        assert!(!store.root().exists());
        Ok(())
    }

    #[test]
    fn unseeded_session_cannot_replace_an_unreviewed_crash_record() -> Result<(), Box<dyn Error>> {
        let store = scratch_store("unreviewed-record");
        let id = RecoveryId::from_stable_key(b"unreviewed-record");
        let previous = changed_document("previous crash")?.committed_snapshot()?;
        let previous_revision = store.write_if_current_blocking(
            id,
            &previous,
            None,
            None,
            RecoveryWritePrecondition::Missing,
        )?;

        let mut coordinator = RecoveryCoordinator::new(session(7)?, store.clone(), id)?;
        let current = changed_document("current launch")?.committed_snapshot()?;
        let completion = spawned(coordinator.prepare_write(current, None, None)?)?.run();
        let (completion, follow_up) = accepted(coordinator.accept(completion))?;
        assert!(follow_up.is_none());
        assert!(matches!(
            completion.result(),
            Err(RecoveryError::FileIo(umark_document::FileIoError::PreconditionFailed {
                expected: umark_document::SavePrecondition::Missing,
                actual: Some(actual),
                ..
            })) if *actual == previous_revision.file_revision()
        ));
        assert_eq!(coordinator.current_record_revision(), None);
        assert_eq!(store.read_blocking(id)?.text(), "previous crash");
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn committed_but_unsynced_write_retains_revision_for_exact_cleanup()
    -> Result<(), Box<dyn Error>> {
        let store = scratch_store("committed-unsynced");
        let id = RecoveryId::from_stable_key(b"committed-unsynced");
        let mut coordinator = RecoveryCoordinator::new(session(6)?, store.clone(), id)?;
        let snapshot = changed_document("durability uncertain")?.committed_snapshot()?;
        let job = spawned(coordinator.prepare_write(snapshot.clone(), None, None)?)?;

        // Model the observable filesystem state after rename succeeded but
        // parent-directory sync failed: the record exists at its final path
        // and its exact physical revision is known, while the completion must
        // still remain an error.
        let committed = store.write_blocking(id, &snapshot, None, None)?;
        let completion = RecoveryCompletion {
            ticket: job.ticket().clone(),
            recovery_id: id,
            operation: RecoveryOperation::Write,
            result: Err(Arc::new(RecoveryError::CommittedButDirectorySyncFailed {
                path: store.path_for(id),
                revision: committed,
                source: io::Error::other("injected directory sync failure"),
            })),
        };

        let (accepted_completion, none) = accepted(coordinator.accept(completion))?;
        assert!(none.is_none());
        assert!(accepted_completion.result().is_err());
        assert_eq!(accepted_completion.committed_revision(), Some(committed));
        assert_eq!(coordinator.current_record_revision(), Some(committed));

        let cleanup = spawned(coordinator.prepare_cleanup_current()?)?;
        assert_eq!(
            cleanup.operation(),
            RecoveryOperation::Cleanup {
                expected: committed
            }
        );
        let _ = accepted(coordinator.accept(cleanup.run()))?;
        assert!(store.list_blocking()?.is_empty());
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn stale_duplicate_foreign_and_closed_completions_are_rejected() -> Result<(), Box<dyn Error>> {
        let store = scratch_store("classification");
        let id = RecoveryId::from_stable_key(b"classification");
        let mut first = RecoveryCoordinator::new(session(3)?, store.clone(), id)?;
        let mut foreign = RecoveryCoordinator::new(session(4)?, store.clone(), id)?;
        let job = spawned(first.prepare_write(
            changed_document("first")?.committed_snapshot()?,
            None,
            None,
        )?)?;
        let completion = job.run();
        let duplicate_ticket = completion.ticket().clone();
        assert!(matches!(
            foreign.accept(RecoveryCompletion {
                ticket: duplicate_ticket.clone(),
                recovery_id: id,
                operation: RecoveryOperation::Write,
                result: Err(Arc::new(RecoveryError::NotFound { id })),
            }),
            RecoveryAcceptance::ForeignCoordinator
        ));
        let _ = accepted(first.accept(completion))?;
        assert!(matches!(
            first.accept(RecoveryCompletion {
                ticket: duplicate_ticket,
                recovery_id: id,
                operation: RecoveryOperation::Write,
                result: Err(Arc::new(RecoveryError::NotFound { id })),
            }),
            RecoveryAcceptance::Duplicate
        ));
        first.close();
        assert!(matches!(
            first.prepare_write(
                changed_document("closed")?.committed_snapshot()?,
                None,
                None
            ),
            Err(RecoveryCoordinationError::Closed { .. })
        ));
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn scan_keeps_valid_candidates_when_sibling_is_corrupt_or_malformed()
    -> Result<(), Box<dyn Error>> {
        let store = scratch_store("scan");
        let valid_id = RecoveryId::from_stable_key(b"valid");
        let corrupt_id = RecoveryId::from_stable_key(b"corrupt");
        let valid = changed_document("valid text")?.committed_snapshot()?;
        let corrupt = changed_document("corrupt text")?.committed_snapshot()?;
        let _ = store.write_blocking(valid_id, &valid, None, None)?;
        let _ = store.write_blocking(corrupt_id, &corrupt, None, None)?;
        fs::write(store.path_for(corrupt_id), b"not a Recovery record")?;
        fs::write(store.root().join("bad.umark-recovery"), b"bad")?;

        let scan = RecoveryScanJob::new(store.clone()).run()?;
        assert_eq!(scan.candidates().len(), 1);
        assert_eq!(scan.candidates()[0].id(), valid_id);
        assert_eq!(scan.diagnostics().len(), 2);
        assert!(
            scan.diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.id() == Some(corrupt_id))
        );
        assert!(
            scan.diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.id().is_none())
        );
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn scan_proves_the_store_is_writable_before_returning_success() -> Result<(), Box<dyn Error>> {
        let store = scratch_store("scan-writable-probe");
        assert!(!store.root().exists());

        let completion = RecoveryScanJob::new(store.clone()).run()?;

        assert!(completion.candidates().is_empty());
        assert!(completion.diagnostics().is_empty());
        assert!(fs::symlink_metadata(store.root())?.is_dir());
        assert!(fs::read_dir(store.root())?.next().is_none());
        fs::remove_dir_all(store.root())?;
        Ok(())
    }

    #[test]
    fn scan_rejects_a_non_directory_store_before_success() -> Result<(), Box<dyn Error>> {
        let store = scratch_store("scan-file-root");
        fs::write(store.root(), b"not a recovery directory")?;

        assert!(RecoveryScanJob::new(store.clone()).run().is_err());

        fs::remove_file(store.root())?;
        Ok(())
    }

    #[test]
    #[ignore = "run through scripts/run-stability-soak.sh"]
    fn recovery_write_list_remove_soak() -> Result<(), Box<dyn Error>> {
        let seed = std::env::var("UMARK_SOAK_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x554d_4152_4b14_0003);
        let store = scratch_store("soak");
        for cycle in 0..100u64 {
            let id =
                RecoveryId::from_stable_key(format!("recovery-soak-{seed}-{cycle}").as_bytes());
            let document = changed_document(&format!("seed={seed} cycle={cycle} 中文 😀\r\n"))?;
            let revision = store.write_blocking(id, &document.committed_snapshot()?, None, None)?;
            assert_eq!(store.list_blocking()?, vec![id]);
            let recovered = store.read_blocking(id)?;
            assert_eq!(recovered.id(), id);
            assert_eq!(recovered.record_revision(), revision);
            assert!(matches!(
                store.remove_if_current_blocking(id, revision)?,
                umark_document::RecoveryRemovalOutcome::Removed
            ));
            assert!(store.list_blocking()?.is_empty());
        }
        fs::remove_dir_all(store.root())?;
        eprintln!("RecoverySoakF1 seed={seed} write=100 list=100 remove=100");
        Ok(())
    }

    #[test]
    fn recovery_jobs_and_scan_results_cross_worker_boundaries() {
        fn assert_send_static<T: Send + 'static>() {}
        fn assert_send_sync<T: Send + Sync>() {}

        assert_send_static::<RecoveryJob>();
        assert_send_static::<RecoveryCompletion>();
        assert_send_static::<RecoveryScanJob>();
        assert_send_static::<RecoveryScanCompletion>();
        assert_send_sync::<RecoveryScanCompletion>();
    }
}
