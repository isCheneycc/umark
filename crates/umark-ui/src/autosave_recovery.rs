//! UI-owned executor integration for autosave and crash Recovery.
//!
//! The public application boundary sees only paths, choices, and aggregate
//! outcomes. `RecoveryStore`, document snapshots, and per-session arbitration
//! remain private to the renderer/session layer.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;

use umark_document::{
    DocumentRevision, DocumentSnapshot, FileRevision, RecoveredDocument, RecoveryId,
    RecoveryRemovalOutcome, RecoveryRevision, RecoveryStore,
};
use umark_workspace::{
    AutosaveAcceptance, AutosaveCoordinator, AutosaveIntent, AutosavePreferences,
    AutosavePreparation, AutosaveTrigger, DocumentSessionId, RecoveryAcceptance,
    RecoveryCompletion, RecoveryCoordinationError, RecoveryCoordinator, RecoveryJob,
    RecoveryPreparation, RecoveryScanJob,
};

/// Recovery operation requested by the native termination coordinator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminationRecoveryIntent {
    /// Make every latest committed dirty candidate durable before exit.
    EnsureDurable,
    /// Revision-guardedly remove records after explicit Don't Save.
    Discard,
}

/// Aggregate Recovery result safe for the application coordinator to inspect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminationRecoveryOutcome {
    /// Operation completed by the UI Recovery runtime.
    pub intent: NativeTerminationRecoveryIntent,
    /// Number of Ready document sessions covered by the operation.
    pub processed: usize,
    /// Number of current Recovery records retained after completion.
    pub retained: usize,
}

/// Fail-closed error returned while preparing native termination Recovery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminationRecoveryError {
    /// Native termination review was not active.
    NativeReviewNotActive,
    /// The application never supplied a Recovery directory.
    RuntimeNotConfigured,
    /// One document still contains transient marked text.
    CompositionInProgress {
        /// Session whose committed snapshot could not be captured.
        session_id: DocumentSessionId,
    },
    /// A committed snapshot or coordinator request failed.
    SnapshotFailed {
        /// Affected session.
        session_id: DocumentSessionId,
        /// Stable diagnostic without document contents.
        message: String,
    },
    /// A blocking Recovery operation failed.
    WorkerFailed {
        /// Stable diagnostic without document contents.
        message: String,
    },
    /// A newer aggregate termination request superseded this one.
    StaleGeneration,
    /// Recovery did not become durable within the bounded shutdown interval.
    TimedOut,
    /// The shell disappeared before the aggregate operation completed.
    ShellUnavailable,
}

impl fmt::Display for TerminationRecoveryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NativeReviewNotActive => {
                formatter.write_str("native termination Recovery requires an active review")
            }
            Self::RuntimeNotConfigured => {
                formatter.write_str("Recovery storage has not been configured")
            }
            Self::CompositionInProgress { session_id } => write!(
                formatter,
                "document session {} still has active marked text",
                session_id.get()
            ),
            Self::SnapshotFailed {
                session_id,
                message,
            } => write!(
                formatter,
                "document session {} Recovery snapshot failed: {message}",
                session_id.get()
            ),
            Self::WorkerFailed { message } => {
                write!(formatter, "Recovery worker failed: {message}")
            }
            Self::StaleGeneration => formatter
                .write_str("a newer native termination Recovery request superseded this one"),
            Self::TimedOut => formatter.write_str(
                "Recovery did not reach a durable terminal state before the shutdown timeout",
            ),
            Self::ShellUnavailable => {
                formatter.write_str("the Umark shell closed before Recovery completed")
            }
        }
    }
}

impl std::error::Error for TerminationRecoveryError {}

/// Failure while configuring or starting the launch Recovery runtime.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecoveryRuntimeError {
    /// A different directory was supplied after configuration.
    AlreadyConfigured {
        /// Existing immutable Recovery root.
        existing: PathBuf,
        /// Rejected replacement root.
        requested: PathBuf,
    },
    /// Scan was requested before configuration.
    NotConfigured,
    /// A checked scan or coordinator identity was exhausted.
    Coordination(String),
}

impl fmt::Display for RecoveryRuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyConfigured {
                existing,
                requested,
            } => write!(
                formatter,
                "Recovery is already configured at {existing:?}; rejected {requested:?}"
            ),
            Self::NotConfigured => formatter.write_str("Recovery storage is not configured"),
            Self::Coordination(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for RecoveryRuntimeError {}

pub(crate) struct RecoveryCandidate {
    pub(crate) document: RecoveredDocument,
    pub(crate) source_status: RecoverySourceStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RecoverySourceStatus {
    Untitled,
    Exists,
    Missing,
    Unavailable(std::io::ErrorKind),
}

impl RecoverySourceStatus {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Untitled => "Untitled (no source path)",
            Self::Exists => "Source exists",
            Self::Missing => "Source is missing",
            Self::Unavailable(_) => "Source status unavailable",
        }
    }
}

impl RecoveryCandidate {
    pub(crate) fn inspect_source_blocking(document: RecoveredDocument) -> Self {
        let source_status = match document.source_path() {
            None => RecoverySourceStatus::Untitled,
            Some(path) => match std::fs::symlink_metadata(path) {
                Ok(_) => RecoverySourceStatus::Exists,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    RecoverySourceStatus::Missing
                }
                Err(error) => RecoverySourceStatus::Unavailable(error.kind()),
            },
        };
        Self {
            document,
            source_status,
        }
    }

    pub(crate) const fn id(&self) -> RecoveryId {
        self.document.id()
    }

    pub(crate) const fn record_revision(&self) -> RecoveryRevision {
        self.document.record_revision()
    }
}

pub(crate) struct RecoveryCandidateDiscardJob {
    store: RecoveryStore,
    id: RecoveryId,
    revision: RecoveryRevision,
}

pub(crate) struct RecoveryCandidateReloadJob {
    store: RecoveryStore,
    id: RecoveryId,
}

impl RecoveryCandidateReloadJob {
    pub(crate) fn run(self) -> Result<RecoveryCandidate, umark_document::RecoveryError> {
        self.store
            .read_blocking(self.id)
            .map(RecoveryCandidate::inspect_source_blocking)
    }
}

impl RecoveryCandidateDiscardJob {
    pub(crate) fn run(self) -> Result<RecoveryRemovalOutcome, umark_document::RecoveryError> {
        self.store
            .remove_if_current_blocking(self.id, self.revision)
    }
}

struct SessionDurability {
    autosave: AutosaveCoordinator,
    recovery: RecoveryCoordinator,
    recovery_ticket_revisions: HashMap<u64, DocumentRevision>,
    durable_document_revision: Option<DocumentRevision>,
    last_error: Option<String>,
}

#[derive(Default)]
pub(crate) struct DurabilityRuntime {
    store: Option<RecoveryStore>,
    directory: Option<PathBuf>,
    scan_generation: u64,
    scan_started: bool,
    scan_validated: bool,
    sessions: HashMap<DocumentSessionId, SessionDurability>,
    termination_generation: u64,
}

impl DurabilityRuntime {
    pub(crate) fn configure(&mut self, directory: PathBuf) -> Result<(), RecoveryRuntimeError> {
        if let Some(existing) = &self.directory {
            if existing == &directory {
                return Ok(());
            }
            return Err(RecoveryRuntimeError::AlreadyConfigured {
                existing: existing.clone(),
                requested: directory,
            });
        }
        self.store = Some(RecoveryStore::new(directory.clone()));
        self.directory = Some(directory);
        Ok(())
    }

    pub(crate) const fn is_configured(&self) -> bool {
        self.store.is_some()
    }

    pub(crate) const fn is_validated(&self) -> bool {
        self.scan_validated
    }

    pub(crate) fn has_session(&self, session_id: DocumentSessionId) -> bool {
        self.sessions.contains_key(&session_id)
    }

    pub(crate) fn start_scan(
        &mut self,
    ) -> Result<Option<(u64, RecoveryScanJob)>, RecoveryRuntimeError> {
        if self.scan_started || self.scan_validated {
            return Ok(None);
        }
        let store = self
            .store
            .clone()
            .ok_or(RecoveryRuntimeError::NotConfigured)?;
        let generation = self.scan_generation.checked_add(1).ok_or_else(|| {
            RecoveryRuntimeError::Coordination(String::from(
                "Recovery scan generation is exhausted",
            ))
        })?;
        self.scan_generation = generation;
        self.scan_started = true;
        Ok(Some((generation, RecoveryScanJob::new(store))))
    }

    pub(crate) const fn scan_is_current(&self, generation: u64) -> bool {
        self.scan_generation == generation && self.scan_started
    }

    pub(crate) fn accept_scan_success(&mut self, generation: u64) -> bool {
        if !self.scan_is_current(generation) {
            return false;
        }
        self.scan_started = false;
        self.scan_validated = true;
        true
    }

    pub(crate) fn accept_scan_failure(&mut self, generation: u64) -> bool {
        if !self.scan_is_current(generation) {
            return false;
        }
        // A later explicit start may retry the same configured directory after
        // the external filesystem problem is repaired.
        self.scan_started = false;
        self.scan_validated = false;
        true
    }

    #[cfg(test)]
    pub(crate) fn mark_scan_validated_for_test(&mut self) {
        self.scan_validated = true;
    }

    pub(crate) fn prepare_candidate_discard(
        &self,
        candidate: &RecoveryCandidate,
    ) -> Result<RecoveryCandidateDiscardJob, RecoveryRuntimeError> {
        let store = self
            .store
            .clone()
            .ok_or(RecoveryRuntimeError::NotConfigured)?;
        Ok(RecoveryCandidateDiscardJob {
            store,
            id: candidate.id(),
            revision: candidate.record_revision(),
        })
    }

    pub(crate) fn prepare_candidate_reload(
        &self,
        candidate: &RecoveryCandidate,
    ) -> Result<RecoveryCandidateReloadJob, RecoveryRuntimeError> {
        let store = self
            .store
            .clone()
            .ok_or(RecoveryRuntimeError::NotConfigured)?;
        Ok(RecoveryCandidateReloadJob {
            store,
            id: candidate.id(),
        })
    }

    pub(crate) fn register_session(
        &mut self,
        session_id: DocumentSessionId,
        recovery_id: RecoveryId,
        autosave: AutosavePreferences,
    ) -> Result<(), RecoveryRuntimeError> {
        if self.sessions.contains_key(&session_id) {
            return Ok(());
        }
        let store = self
            .store
            .clone()
            .ok_or(RecoveryRuntimeError::NotConfigured)?;
        let autosave = AutosaveCoordinator::new(session_id, autosave)
            .map_err(|error| RecoveryRuntimeError::Coordination(error.to_string()))?;
        let recovery = RecoveryCoordinator::new(session_id, store, recovery_id)
            .map_err(|error| RecoveryRuntimeError::Coordination(error.to_string()))?;
        self.sessions.insert(
            session_id,
            SessionDurability {
                autosave,
                recovery,
                recovery_ticket_revisions: HashMap::new(),
                durable_document_revision: None,
                last_error: None,
            },
        );
        Ok(())
    }

    pub(crate) fn seed_recovered_session(
        &mut self,
        session_id: DocumentSessionId,
        revision: umark_document::RecoveryRevision,
    ) {
        if let Some(session) = self.sessions.get_mut(&session_id) {
            session.recovery.set_current_record_revision(revision);
        }
    }

    pub(crate) fn update_autosave_preferences(
        &mut self,
        preferences: AutosavePreferences,
    ) -> Result<(), String> {
        for session in self.sessions.values_mut() {
            session
                .autosave
                .set_preferences(preferences)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub(crate) fn prepare_debounced_autosave(
        &mut self,
        session_id: DocumentSessionId,
        revision: DocumentRevision,
    ) -> Result<Option<AutosaveIntent>, String> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| format!("autosave session {} is not registered", session_id.get()))?;
        session
            .autosave
            .prepare_debounced(revision)
            .map(AutosavePreparation::into_intent)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn prepare_immediate_autosave(
        &mut self,
        session_id: DocumentSessionId,
        revision: DocumentRevision,
        trigger: AutosaveTrigger,
    ) -> Result<Option<AutosaveIntent>, String> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| format!("autosave session {} is not registered", session_id.get()))?;
        session
            .autosave
            .prepare_immediate(revision, trigger)
            .map(AutosavePreparation::into_intent)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn accept_autosave(
        &mut self,
        intent: &AutosaveIntent,
        current_revision: DocumentRevision,
    ) -> AutosaveAcceptance {
        self.sessions
            .get_mut(&intent.ticket().session_id())
            .map_or(AutosaveAcceptance::Closed, |session| {
                session.autosave.accept(intent.ticket(), current_revision)
            })
    }

    pub(crate) fn prepare_recovery_write(
        &mut self,
        session_id: DocumentSessionId,
        snapshot: DocumentSnapshot,
        source_path: Option<PathBuf>,
        source_revision: Option<FileRevision>,
    ) -> Result<RecoveryPreparation, RecoveryCoordinationError> {
        let revision = snapshot.revision();
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(RecoveryCoordinationError::Closed { session_id })?;
        let preparation = session
            .recovery
            .prepare_write(snapshot, source_path, source_revision)?;
        let retained_generations = match &preparation {
            RecoveryPreparation::NoRecord => HashSet::new(),
            RecoveryPreparation::Spawn(job) => HashSet::from([job.ticket().generation().get()]),
            RecoveryPreparation::PendingLatest { active, pending } => {
                HashSet::from([active.generation().get(), pending.generation().get()])
            }
        };
        session
            .recovery_ticket_revisions
            .retain(|generation, _| retained_generations.contains(generation));
        if let Some(ticket) = preparation.request_ticket() {
            session
                .recovery_ticket_revisions
                .insert(ticket.generation().get(), revision);
        }
        session.last_error = None;
        Ok(preparation)
    }

    pub(crate) fn prepare_recovery_cleanup(
        &mut self,
        session_id: DocumentSessionId,
    ) -> Result<RecoveryPreparation, RecoveryCoordinationError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(RecoveryCoordinationError::Closed { session_id })?;
        let preparation = session.recovery.prepare_cleanup_current()?;
        match &preparation {
            RecoveryPreparation::PendingLatest { active, .. } => {
                let active_generation = active.generation().get();
                session
                    .recovery_ticket_revisions
                    .retain(|generation, _| *generation == active_generation);
            }
            RecoveryPreparation::NoRecord | RecoveryPreparation::Spawn(_) => {
                session.recovery_ticket_revisions.clear();
            }
        }
        // A deliberate cleanup request supersedes an earlier write failure.
        // The cleanup completion, if any, will install its own exact error.
        // `NoRecord` is also a successful terminal cleanup state.
        session.last_error = None;
        Ok(preparation)
    }

    pub(crate) fn accept_recovery(&mut self, completion: RecoveryCompletion) -> RecoveryAccepted {
        let session_id = completion.ticket().session_id();
        let generation = completion.ticket().generation().get();
        let Some(session) = self.sessions.get_mut(&session_id) else {
            return RecoveryAccepted {
                session_id,
                follow_up: None,
                error: Some(String::from("Recovery completion reached a closed session")),
            };
        };
        let revision = session.recovery_ticket_revisions.remove(&generation);
        match session.recovery.accept(completion) {
            RecoveryAcceptance::Accepted {
                completion,
                follow_up,
                follow_up_cleanup_no_record,
            } => {
                let completion_error = completion.error().map(|error| error.to_string());
                if completion_error.is_none() {
                    match completion.operation() {
                        umark_workspace::RecoveryOperation::Write => {
                            if let Some(revision) = revision {
                                session.durable_document_revision = Some(revision);
                            }
                        }
                        umark_workspace::RecoveryOperation::Cleanup { .. } => {
                            if session.recovery.current_record_revision().is_none() {
                                session.durable_document_revision = None;
                            }
                        }
                    }
                }
                if follow_up_cleanup_no_record {
                    if let Some(error) = &completion_error {
                        eprintln!(
                            "Umark Recovery: superseded failed write resolved by cleanup with no owned record: session={} error={error}",
                            session_id.get()
                        );
                    }
                    session.durable_document_revision = None;
                }
                let error = (!follow_up_cleanup_no_record)
                    .then_some(completion_error)
                    .flatten();
                session.last_error.clone_from(&error);
                RecoveryAccepted {
                    session_id,
                    follow_up: follow_up.map(|job| *job),
                    error,
                }
            }
            other => RecoveryAccepted {
                session_id,
                follow_up: None,
                error: Some(format!("Recovery completion was rejected as {other:?}")),
            },
        }
    }

    pub(crate) fn close_session(&mut self, session_id: DocumentSessionId) {
        if let Some(mut session) = self.sessions.remove(&session_id) {
            session.autosave.close();
            session.recovery.close();
        }
    }

    pub(crate) fn next_termination_generation(&mut self) -> Result<u64, TerminationRecoveryError> {
        let next = self
            .termination_generation
            .checked_add(1)
            .ok_or(TerminationRecoveryError::StaleGeneration)?;
        self.termination_generation = next;
        Ok(next)
    }

    pub(crate) const fn termination_generation_is_current(&self, generation: u64) -> bool {
        self.termination_generation == generation
    }

    pub(crate) fn recovery_status(
        &self,
        session_id: DocumentSessionId,
        expected: Option<DocumentRevision>,
        intent: NativeTerminationRecoveryIntent,
    ) -> RecoveryStatus {
        let Some(session) = self.sessions.get(&session_id) else {
            return RecoveryStatus::Failed(format!(
                "Recovery session {} is not registered",
                session_id.get()
            ));
        };
        if session.recovery.has_in_flight_job() || session.recovery.has_pending_latest() {
            return RecoveryStatus::Pending;
        }
        if let Some(error) = &session.last_error {
            return RecoveryStatus::Failed(error.clone());
        }
        match intent {
            NativeTerminationRecoveryIntent::EnsureDurable => match expected {
                Some(expected_revision)
                    if session.durable_document_revision == Some(expected_revision) =>
                {
                    RecoveryStatus::Complete {
                        retained: session.recovery.current_record_revision().is_some(),
                    }
                }
                Some(_) => RecoveryStatus::Pending,
                None if session.recovery.current_record_revision().is_none() => {
                    RecoveryStatus::Complete { retained: false }
                }
                None => RecoveryStatus::Failed(String::from(
                    "a stale Recovery record remained for a clean document",
                )),
            },
            NativeTerminationRecoveryIntent::Discard => {
                let retained = session.recovery.current_record_revision().is_some();
                if retained {
                    RecoveryStatus::Failed(String::from(
                        "a current Recovery record remained after explicit discard",
                    ))
                } else {
                    RecoveryStatus::Complete { retained: false }
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn has_recovery_activity(&self, session_id: DocumentSessionId) -> bool {
        self.sessions.get(&session_id).is_some_and(|session| {
            session.recovery.has_in_flight_job() || session.recovery.has_pending_latest()
        })
    }
}

pub(crate) struct RecoveryAccepted {
    pub(crate) session_id: DocumentSessionId,
    pub(crate) follow_up: Option<RecoveryJob>,
    pub(crate) error: Option<String>,
}

pub(crate) enum RecoveryStatus {
    Pending,
    Complete { retained: bool },
    Failed(String),
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use umark_document::{
        AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection, SourceSpan, TextEdit,
        Utf8Offset,
    };

    use super::*;

    fn scratch_directory(label: &str) -> PathBuf {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-ui-durability-{}-{label}-{timestamp}",
            std::process::id()
        ))
    }

    fn session(value: u64) -> Result<DocumentSessionId, Box<dyn Error>> {
        Ok(DocumentSessionId::try_new(value)?)
    }

    fn insert(document: &mut DocumentBuffer, text: &str) -> Result<(), Box<dyn Error>> {
        let at = Utf8Offset::new(document.len_bytes());
        let before = Selection::collapsed_at(at, AnchorBias::After);
        let after =
            Selection::collapsed_at(Utf8Offset::new(at.get() + text.len()), AnchorBias::After);
        let transaction = EditTransaction::try_new(
            [TextEdit::new(SourceSpan::empty_at(at), text)],
            before,
            after,
            EditKind::Insert,
            document.revision(),
        )?;
        let _ = document.apply_transaction(transaction)?;
        Ok(())
    }

    fn configured_runtime(
        label: &str,
        session_id: DocumentSessionId,
    ) -> Result<(DurabilityRuntime, PathBuf), Box<dyn Error>> {
        let directory = scratch_directory(label);
        let mut runtime = DurabilityRuntime::default();
        runtime.configure(directory.clone())?;
        runtime.register_session(
            session_id,
            RecoveryId::from_stable_key(label.as_bytes()),
            AutosavePreferences::default(),
        )?;
        Ok((runtime, directory))
    }

    #[test]
    fn accepted_scan_generation_is_terminal_and_duplicate_is_rejected() -> Result<(), Box<dyn Error>>
    {
        let directory = scratch_directory("scan-generation-terminal");
        let mut runtime = DurabilityRuntime::default();
        runtime.configure(directory.clone())?;
        let (generation, _job) = runtime
            .start_scan()?
            .ok_or("configured Recovery scan did not start")?;
        assert!(runtime.accept_scan_success(generation));
        assert!(runtime.is_validated());
        assert!(!runtime.accept_scan_success(generation));
        assert!(runtime.start_scan()?.is_none());
        Ok(())
    }

    #[test]
    fn repeated_pending_recovery_writes_retain_only_active_and_latest_revision()
    -> Result<(), Box<dyn Error>> {
        let session_id = session(1)?;
        let (mut runtime, directory) = configured_runtime("latest-write", session_id)?;
        let mut document = DocumentBuffer::new();
        insert(&mut document, "one")?;
        let first_revision = document.revision();
        let first = runtime
            .prepare_recovery_write(session_id, document.committed_snapshot()?, None, None)?
            .into_job()
            .ok_or("first Recovery write did not produce a runnable job")?;
        insert(&mut document, " two")?;
        let superseded_revision = document.revision();
        let second = runtime.prepare_recovery_write(
            session_id,
            document.committed_snapshot()?,
            None,
            None,
        )?;
        assert!(matches!(second, RecoveryPreparation::PendingLatest { .. }));
        insert(&mut document, " three")?;
        let latest_revision = document.revision();
        let third = runtime.prepare_recovery_write(
            session_id,
            document.committed_snapshot()?,
            None,
            None,
        )?;
        assert!(matches!(third, RecoveryPreparation::PendingLatest { .. }));

        let state = runtime
            .sessions
            .get(&session_id)
            .ok_or("registered durability session disappeared")?;
        assert_eq!(state.recovery_ticket_revisions.len(), 2);
        assert!(
            state
                .recovery_ticket_revisions
                .values()
                .any(|value| *value == first_revision)
        );
        assert!(
            state
                .recovery_ticket_revisions
                .values()
                .any(|value| *value == latest_revision)
        );
        assert!(
            !state
                .recovery_ticket_revisions
                .values()
                .any(|value| *value == superseded_revision)
        );

        let accepted = runtime.accept_recovery(first.run());
        let follow_up = accepted
            .follow_up
            .ok_or("latest pending Recovery write was not promoted")?;
        assert_eq!(
            runtime
                .sessions
                .get(&session_id)
                .ok_or("durability session disappeared after acceptance")?
                .recovery_ticket_revisions
                .len(),
            1
        );
        let accepted = runtime.accept_recovery(follow_up.run());
        assert!(accepted.follow_up.is_none());
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                Some(latest_revision),
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Complete { retained: true }
        ));
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn failed_active_write_stays_pending_while_latest_follow_up_can_succeed()
    -> Result<(), Box<dyn Error>> {
        let session_id = session(5)?;
        let (mut runtime, directory) = configured_runtime("failed-active-follow-up", session_id)?;
        let mut document = DocumentBuffer::new();
        insert(&mut document, "first")?;
        let active = runtime
            .prepare_recovery_write(
                session_id,
                document.committed_snapshot()?,
                Some(PathBuf::from("relative-source.md")),
                None,
            )?
            .into_job()
            .ok_or("first Recovery write did not produce a runnable job")?;
        insert(&mut document, " latest")?;
        let latest_revision = document.revision();
        assert!(matches!(
            runtime.prepare_recovery_write(
                session_id,
                document.committed_snapshot()?,
                None,
                None,
            )?,
            RecoveryPreparation::PendingLatest { .. }
        ));

        let accepted = runtime.accept_recovery(active.run());
        assert!(accepted.error.is_some());
        let follow_up = accepted
            .follow_up
            .ok_or("latest Recovery write was not promoted after active failure")?;
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                Some(latest_revision),
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Pending
        ));
        let accepted = runtime.accept_recovery(follow_up.run());
        assert!(accepted.error.is_none());
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                Some(latest_revision),
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Complete { retained: true }
        ));
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn cleanup_replaces_pending_write_and_blocks_until_exact_record_is_removed()
    -> Result<(), Box<dyn Error>> {
        let session_id = session(2)?;
        let (mut runtime, directory) = configured_runtime("cleanup-replaces", session_id)?;
        let mut document = DocumentBuffer::new();
        insert(&mut document, "first")?;
        let first = runtime
            .prepare_recovery_write(session_id, document.committed_snapshot()?, None, None)?
            .into_job()
            .ok_or("first Recovery write did not produce a runnable job")?;
        insert(&mut document, " pending")?;
        assert!(matches!(
            runtime.prepare_recovery_write(
                session_id,
                document.committed_snapshot()?,
                None,
                None,
            )?,
            RecoveryPreparation::PendingLatest { .. }
        ));
        assert!(matches!(
            runtime.prepare_recovery_cleanup(session_id)?,
            RecoveryPreparation::PendingLatest { .. }
        ));
        assert_eq!(
            runtime
                .sessions
                .get(&session_id)
                .ok_or("durability session disappeared")?
                .recovery_ticket_revisions
                .len(),
            1
        );
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                None,
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Pending
        ));

        let accepted = runtime.accept_recovery(first.run());
        let cleanup = accepted
            .follow_up
            .ok_or("cleanup was not promoted behind the active write")?;
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                None,
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Pending
        ));
        let accepted = runtime.accept_recovery(cleanup.run());
        assert!(accepted.error.is_none());
        assert!(accepted.follow_up.is_none());
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                None,
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Complete { retained: false }
        ));
        assert!(
            runtime
                .sessions
                .get(&session_id)
                .ok_or("durability session disappeared after cleanup")?
                .recovery_ticket_revisions
                .is_empty()
        );
        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn cleanup_failure_denies_clean_document_termination() -> Result<(), Box<dyn Error>> {
        let session_id = session(3)?;
        let (mut runtime, directory) = configured_runtime("cleanup-failure", session_id)?;
        let mut document = DocumentBuffer::new();
        insert(&mut document, "dirty")?;
        let write = runtime
            .prepare_recovery_write(session_id, document.committed_snapshot()?, None, None)?
            .into_job()
            .ok_or("Recovery write did not produce a runnable job")?;
        let accepted = runtime.accept_recovery(write.run());
        if let Some(error) = accepted.error {
            return Err(error.into());
        }

        fs::remove_dir_all(&directory)?;
        fs::write(&directory, b"not a directory")?;
        let cleanup = runtime
            .prepare_recovery_cleanup(session_id)?
            .into_job()
            .ok_or("Recovery cleanup did not produce a runnable job")?;
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                None,
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Pending
        ));
        let accepted = runtime.accept_recovery(cleanup.run());
        assert!(accepted.error.is_some());
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                None,
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Failed(_)
        ));
        fs::remove_file(directory)?;
        Ok(())
    }

    #[test]
    fn clean_cleanup_retry_clears_a_stale_write_error() -> Result<(), Box<dyn Error>> {
        let session_id = session(4)?;
        let (mut runtime, directory) = configured_runtime("stale-write-error", session_id)?;
        let mut document = DocumentBuffer::new();
        insert(&mut document, "dirty")?;
        let failed_write = runtime
            .prepare_recovery_write(
                session_id,
                document.committed_snapshot()?,
                Some(PathBuf::from("relative-source.md")),
                None,
            )?
            .into_job()
            .ok_or("Recovery write did not produce a runnable job")?;
        let accepted = runtime.accept_recovery(failed_write.run());
        assert!(accepted.error.is_some());
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                Some(document.revision()),
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Failed(_)
        ));

        assert!(matches!(
            runtime.prepare_recovery_cleanup(session_id)?,
            RecoveryPreparation::NoRecord
        ));
        assert!(matches!(
            runtime.recovery_status(
                session_id,
                None,
                NativeTerminationRecoveryIntent::EnsureDurable,
            ),
            RecoveryStatus::Complete { retained: false }
        ));
        assert!(!directory.exists());
        Ok(())
    }

    #[test]
    fn failed_active_write_with_pending_cleanup_finishes_as_no_record() -> Result<(), Box<dyn Error>>
    {
        let session_id = session(6)?;
        let (mut runtime, directory) = configured_runtime("failed-write-cleanup", session_id)?;
        let mut document = DocumentBuffer::new();
        insert(&mut document, "dirty")?;
        let failed_write = runtime
            .prepare_recovery_write(
                session_id,
                document.committed_snapshot()?,
                Some(PathBuf::from("relative-source.md")),
                None,
            )?
            .into_job()
            .ok_or("Recovery write did not produce a runnable job")?;
        assert!(matches!(
            runtime.prepare_recovery_cleanup(session_id)?,
            RecoveryPreparation::PendingLatest { .. }
        ));
        assert!(matches!(
            runtime.recovery_status(session_id, None, NativeTerminationRecoveryIntent::Discard,),
            RecoveryStatus::Pending
        ));

        let accepted = runtime.accept_recovery(failed_write.run());
        assert!(accepted.follow_up.is_none());
        assert!(
            accepted.error.is_none(),
            "the queued cleanup resolved the failed uncommitted write to no record"
        );
        assert!(matches!(
            runtime.recovery_status(session_id, None, NativeTerminationRecoveryIntent::Discard,),
            RecoveryStatus::Complete { retained: false }
        ));
        assert!(!directory.exists());
        Ok(())
    }
}
