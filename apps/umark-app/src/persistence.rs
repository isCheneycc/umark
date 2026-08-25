//! Application-owned scheduling for versioned shell and workspace state.
//!
//! The UI emits structural events and owns the path-only DTO. This module
//! resolves the macOS state path, moves every filesystem operation to the
//! background executor, debounces ordinary writes, and exposes a bounded final
//! flush that the cancellable native-termination coordinator must await.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::{App, AppContext as _, Context, Entity, Task, WindowHandle};
use gpui_component::Root;
use umark_ui::{
    application_state::PersistedApplicationStateV4,
    shell::{UmarkRoot, UmarkShellEvent},
};

use crate::app_model::{
    ApplicationStateGeneration, ApplicationStateStoreError, ApplicationStateWriteCoordinator,
    ApplicationStateWriteJob, ApplicationStateWriteOutcome,
    backup_corrupt_application_state_blocking, read_application_state_bytes_blocking,
};
use crate::window::OpenedUmarkWindow;

const APPLICATION_STATE_DEBOUNCE: Duration = Duration::from_millis(400);

enum RestoreOutcome {
    Missing,
    Restored {
        state: PersistedApplicationStateV4,
        canonical_bytes: Vec<u8>,
    },
    CorruptBackedUp {
        reason: String,
        backup: Option<PathBuf>,
    },
    Failed(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RestorePhase {
    Reading,
    Applying,
    Settled,
    PreserveExisting,
}

const fn phase_after_serialization_failure(phase: RestorePhase) -> RestorePhase {
    if matches!(phase, RestorePhase::Reading) {
        RestorePhase::Reading
    } else {
        RestorePhase::PreserveExisting
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FinalFlushPreservationReason {
    RestoreReadInProgress,
    ExistingStateRequiresPreservation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum FinalFlushOutcome {
    Committed {
        generation: ApplicationStateGeneration,
        path: PathBuf,
    },
    PreservedExisting {
        reason: FinalFlushPreservationReason,
    },
}

#[derive(Debug)]
pub(crate) enum FinalFlushError {
    SnapshotSerialization(anyhow::Error),
    JobPreparation(Box<ApplicationStateStoreError>),
    Stale {
        generation: ApplicationStateGeneration,
        latest: ApplicationStateGeneration,
    },
    Write(Box<ApplicationStateStoreError>),
}

impl Display for FinalFlushError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::SnapshotSerialization(error) => {
                write!(
                    formatter,
                    "final application-state snapshot could not be serialized: {error:#}"
                )
            }
            Self::JobPreparation(error) => {
                write!(
                    formatter,
                    "final application-state write could not be prepared: {error}"
                )
            }
            Self::Stale { generation, latest } => write!(
                formatter,
                "final application-state generation {} was stale behind generation {}",
                generation.get(),
                latest.get()
            ),
            Self::Write(error) => {
                write!(formatter, "final application-state write failed: {error}")
            }
        }
    }
}

impl Error for FinalFlushError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::SnapshotSerialization(error) => Some(error.as_ref()),
            Self::JobPreparation(error) | Self::Write(error) => Some(error),
            Self::Stale { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FinalFlushPolicy {
    PreserveExisting(FinalFlushPreservationReason),
    UseCapturedSnapshot,
    CaptureLatestSnapshot,
}

const fn final_flush_policy(phase: RestorePhase) -> FinalFlushPolicy {
    match phase {
        RestorePhase::Reading => {
            FinalFlushPolicy::PreserveExisting(FinalFlushPreservationReason::RestoreReadInProgress)
        }
        RestorePhase::PreserveExisting => FinalFlushPolicy::PreserveExisting(
            FinalFlushPreservationReason::ExistingStateRequiresPreservation,
        ),
        RestorePhase::Applying => FinalFlushPolicy::UseCapturedSnapshot,
        RestorePhase::Settled => FinalFlushPolicy::CaptureLatestSnapshot,
    }
}

pub(crate) struct PersistenceRuntime {
    window: WindowHandle<Root>,
    root: Entity<UmarkRoot>,
    state_path: PathBuf,
    coordinator: ApplicationStateWriteCoordinator,
    latest_bytes: Vec<u8>,
    restore_phase: RestorePhase,
    pending_write_after_restore_read: bool,
    recovery_start_pending: bool,
    debounce_task: Option<Task<()>>,
    _shell_subscription: gpui::Subscription,
}

impl PersistenceRuntime {
    fn new(
        opened: OpenedUmarkWindow,
        state_path: PathBuf,
        recovery_configured: bool,
        latest_bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) -> Self {
        let root = opened.root;
        let shell_subscription = cx.subscribe(&root, |this, root, event: &UmarkShellEvent, cx| {
            this.shell_event(root, *event, cx);
        });

        Self {
            window: opened.window,
            root,
            coordinator: ApplicationStateWriteCoordinator::new(state_path.clone()),
            state_path,
            latest_bytes,
            restore_phase: RestorePhase::Reading,
            pending_write_after_restore_read: false,
            recovery_start_pending: recovery_configured,
            debounce_task: None,
            _shell_subscription: shell_subscription,
        }
    }

    fn start_restore(&mut self, cx: &mut Context<Self>) {
        let state_path = self.state_path.clone();
        let restore_task = cx
            .background_executor()
            .spawn(async move { load_restore_state_blocking(&state_path) });

        cx.spawn(async move |this, cx| {
            let outcome = restore_task.await;
            if let Err(error) = this.update(cx, |this, cx| {
                this.accept_restore(outcome, cx);
            }) {
                eprintln!("application-state restore could not reach its runtime: {error}");
            }
        })
        .detach();
    }

    fn accept_restore(&mut self, outcome: RestoreOutcome, cx: &mut Context<Self>) {
        match outcome {
            RestoreOutcome::Missing => self.finish_restore_read(cx),
            RestoreOutcome::Restored {
                state,
                canonical_bytes,
            } => {
                // Preserve the decoded state as the shutdown fallback even if
                // the asynchronous workspace restore has not completed yet.
                self.latest_bytes = canonical_bytes;
                self.pending_write_after_restore_read = false;
                self.restore_phase = RestorePhase::Applying;
                let root = self.root.clone();
                if let Err(error) = self.window.update(cx, move |_, window, cx| {
                    root.update(cx, |root, cx| {
                        root.restore_application_state(state, window, cx);
                    });
                }) {
                    self.report_diagnostic(
                        format!(
                            "Saved application state could not reach the Umark window: {error}"
                        ),
                        cx,
                    );
                    self.restore_phase = RestorePhase::PreserveExisting;
                    self.start_recovery(cx);
                }
            }
            RestoreOutcome::CorruptBackedUp { reason, backup } => {
                self.finish_restore_read(cx);
                let backup_description = backup.map_or_else(
                    || "the original state file was already absent".to_owned(),
                    |path| format!("it was preserved at {}", path.display()),
                );
                self.report_diagnostic(
                    format!(
                        "Saved application state was invalid ({reason}); {backup_description}. Defaults were used."
                    ),
                    cx,
                );
            }
            RestoreOutcome::Failed(message) => {
                self.restore_phase = RestorePhase::PreserveExisting;
                self.pending_write_after_restore_read = false;
                self.report_diagnostic(message, cx);
                self.start_recovery(cx);
            }
        }
    }

    fn finish_restore_read(&mut self, cx: &mut Context<Self>) {
        self.restore_phase = RestorePhase::Settled;
        if std::mem::take(&mut self.pending_write_after_restore_read) {
            self.schedule_debounced_write(cx);
        }
        self.start_recovery(cx);
    }

    fn shell_event(
        &mut self,
        root: Entity<UmarkRoot>,
        event: UmarkShellEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            UmarkShellEvent::PersistenceChanged => {
                match self.restore_phase {
                    RestorePhase::Reading => {
                        if !self.capture_changed_snapshot(&root, cx) {
                            return;
                        }
                        // Do not race a corrupt-state quarantine or bounded
                        // read. The captured user state is scheduled as soon
                        // as that read has resolved.
                        self.pending_write_after_restore_read = true;
                    }
                    RestorePhase::Applying => {
                        // Keep the merged, path-complete shutdown fallback
                        // current without committing an intermediate shell.
                        // RestoreFinished schedules the first durable write.
                        self.capture_changed_snapshot(&root, cx);
                    }
                    RestorePhase::Settled => {
                        if !self.capture_changed_snapshot(&root, cx) {
                            return;
                        }
                        self.schedule_debounced_write(cx);
                    }
                    RestorePhase::PreserveExisting => eprintln!(
                        "Umark application state: a persistence change remains in memory because the existing state file is being preserved"
                    ),
                }
            }
            UmarkShellEvent::DocumentPersistenceChanged { .. } => {
                // Dirty/save lifecycle belongs to the native termination
                // coordinator. Application-state JSON never contains document
                // text or transient persistence state.
            }
            UmarkShellEvent::RestorePrepared => {
                if self.restore_phase != RestorePhase::Applying {
                    eprintln!(
                        "Umark application state: ignored an unexpected restore-prepared event in phase {:?}",
                        self.restore_phase
                    );
                    return;
                }
                self.capture_changed_snapshot(&root, cx);
            }
            UmarkShellEvent::RestoreFinished => {
                if self.restore_phase != RestorePhase::Applying {
                    eprintln!(
                        "Umark application state: ignored an unexpected restore-finished event in phase {:?}",
                        self.restore_phase
                    );
                    return;
                }
                if !self.capture_changed_snapshot(&root, cx) {
                    return;
                }
                self.restore_phase = RestorePhase::Settled;
                self.schedule_debounced_write(cx);
                self.start_recovery(cx);
            }
            UmarkShellEvent::RestoreFailed => {
                self.debounce_task.take();
                self.pending_write_after_restore_read = false;
                self.restore_phase = RestorePhase::PreserveExisting;
                eprintln!(
                    "Umark application state: startup restore failed; the existing state file will be preserved"
                );
                self.start_recovery(cx);
            }
        }
    }

    fn start_recovery(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.recovery_start_pending) {
            return;
        }
        let root = self.root.clone();
        let result = self.window.update(cx, move |_, window, cx| {
            root.update(cx, |root, cx| root.start_recovery_scan(window, cx))
        });
        match result {
            Ok(Ok(())) => {
                eprintln!("Umark Recovery: startup scan scheduled after application-state restore")
            }
            Ok(Err(error)) => {
                self.report_diagnostic(format!("Crash Recovery could not be started: {error}"), cx)
            }
            Err(error) => self.report_diagnostic(
                format!("Crash Recovery could not reach the Umark window: {error}"),
                cx,
            ),
        }
    }

    fn capture_changed_snapshot(
        &mut self,
        root: &Entity<UmarkRoot>,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Err(error) = self.capture_snapshot(root, cx) {
            self.debounce_task.take();
            if let Err(invalidation_error) = self.coordinator.invalidate_pending() {
                self.report_diagnostic(
                    format!(
                        "Application-state write invalidation failed after serialization failed: {invalidation_error}"
                    ),
                    cx,
                );
            }
            self.pending_write_after_restore_read = false;
            self.restore_phase = phase_after_serialization_failure(self.restore_phase);
            self.report_diagnostic(
                format!("Application state could not be serialized: {error}"),
                cx,
            );
            return false;
        }
        true
    }

    fn capture_snapshot(&mut self, root: &Entity<UmarkRoot>, cx: &App) -> Result<()> {
        let snapshot = root.read(cx).persistence_snapshot_for_storage(cx);
        self.latest_bytes = snapshot
            .to_json_pretty()
            .context("encode the current application-state snapshot")?;
        Ok(())
    }

    fn schedule_debounced_write(&mut self, cx: &mut Context<Self>) {
        // Preparing is non-blocking and invalidates every older writer at the
        // coordinator immediately. The job itself remains held behind the
        // debounce timer, so no filesystem work occurs before the quiet period.
        let job = match self.coordinator.prepare(self.latest_bytes.clone()) {
            Ok(job) => job,
            Err(error) => {
                self.report_diagnostic(
                    format!("Application-state write could not be prepared: {error}"),
                    cx,
                );
                return;
            }
        };
        // Replacing the held GPUI task cancels the previous timer. A write job
        // reaches the blocking executor only after a full quiet period.
        self.debounce_task.take();
        let timer = cx.background_executor().timer(APPLICATION_STATE_DEBOUNCE);
        self.debounce_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            if let Err(error) = this.update(cx, move |this, cx| {
                this.run_write_in_background(job, cx);
            }) {
                eprintln!("debounced application-state write lost its runtime: {error}");
            }
        }));
    }

    fn run_write_in_background(&mut self, job: ApplicationStateWriteJob, cx: &mut Context<Self>) {
        let write_task = cx.background_executor().spawn(async move { job.run() });
        cx.spawn(async move |this, cx| {
            let result = write_task.await;
            if let Err(error) = this.update(cx, |this, cx| {
                this.accept_write_result(result, cx);
            }) {
                eprintln!("application-state write result lost its runtime: {error}");
            }
        })
        .detach();
    }

    fn accept_write_result(
        &mut self,
        result: Result<ApplicationStateWriteOutcome, ApplicationStateStoreError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(ApplicationStateWriteOutcome::Committed { .. }) => {}
            Ok(ApplicationStateWriteOutcome::Stale { generation, latest }) => eprintln!(
                "application-state generation {} was rejected because generation {} is newer",
                generation.get(),
                latest.get()
            ),
            Err(error) => self.report_diagnostic(
                format!("Application state could not be written: {error}"),
                cx,
            ),
        }
    }

    fn report_diagnostic(&self, message: String, cx: &mut Context<Self>) {
        eprintln!("Umark application state: {message}");
        self.root.update(cx, |root, cx| {
            root.report_application_diagnostic(message, cx);
        });
    }

    pub(crate) fn prepare_termination_flush(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<Task<Result<FinalFlushOutcome, FinalFlushError>>, FinalFlushError> {
        // Dropping the held task cancels a pending debounce before preparing a
        // strictly newer final generation.
        self.debounce_task.take();
        match final_flush_policy(self.restore_phase) {
            FinalFlushPolicy::PreserveExisting(reason) => {
                // Reading has not established whether an existing payload is
                // valid, and PreserveExisting records a read/serialization
                // failure. In both cases the caller receives an explicit
                // preservation outcome and decides whether termination is safe.
                return Ok(Task::ready(Ok(FinalFlushOutcome::PreservedExisting {
                    reason,
                })));
            }
            FinalFlushPolicy::UseCapturedSnapshot => {
                // `latest_bytes` is the complete saved/current merge emitted
                // before path validation and refreshed by later user intent.
                // It is safe to flush without serializing a partial shell.
            }
            FinalFlushPolicy::CaptureLatestSnapshot => {
                let root = self.root.clone();
                self.capture_snapshot(&root, cx)
                    .map_err(FinalFlushError::SnapshotSerialization)?;
            }
        }

        let job = prepare_final_write_job(&mut self.coordinator, self.latest_bytes.clone())?;

        Ok(cx
            .background_executor()
            .spawn(async move { classify_final_write(job.run()) }))
    }

    /// Confirms that an accepted final outcome still represents current
    /// application state.
    ///
    /// A newer UI event can prepare another generation after the worker's
    /// final stale check but before its committed result reaches the main
    /// thread. The termination coordinator must retry in that case instead of
    /// allowing AppKit to exit with an older state snapshot. A preservation
    /// outcome is likewise current only while the exact restore phase that
    /// justified preserving the on-disk payload remains active.
    pub(crate) fn termination_flush_is_current(&self, outcome: &FinalFlushOutcome) -> bool {
        final_flush_matches_latest(
            outcome,
            self.coordinator.latest_generation(),
            self.restore_phase,
        )
    }
}

fn final_flush_matches_latest(
    outcome: &FinalFlushOutcome,
    latest: Option<ApplicationStateGeneration>,
    restore_phase: RestorePhase,
) -> bool {
    match outcome {
        FinalFlushOutcome::Committed { generation, .. } => latest == Some(*generation),
        FinalFlushOutcome::PreservedExisting {
            reason: FinalFlushPreservationReason::RestoreReadInProgress,
        } => restore_phase == RestorePhase::Reading,
        FinalFlushOutcome::PreservedExisting {
            reason: FinalFlushPreservationReason::ExistingStateRequiresPreservation,
        } => restore_phase == RestorePhase::PreserveExisting,
    }
}

/// Installs persistence only after the first window and shell are visible.
pub(crate) fn install(
    opened: OpenedUmarkWindow,
    recovery_configured: bool,
    cx: &mut App,
) -> Result<Entity<PersistenceRuntime>> {
    let state_path = umark_macos::application::application_state_path()
        .context("resolve the Umark application-state path")?;
    let initial_snapshot = opened.root.read(cx).persistence_snapshot(cx);
    let latest_bytes = initial_snapshot
        .to_json_pretty()
        .context("encode the initial application-state snapshot")?;

    let runtime = cx.new(|cx| {
        PersistenceRuntime::new(opened, state_path, recovery_configured, latest_bytes, cx)
    });
    runtime.update(cx, PersistenceRuntime::start_restore);
    Ok(runtime)
}

fn classify_final_write(
    result: Result<ApplicationStateWriteOutcome, ApplicationStateStoreError>,
) -> Result<FinalFlushOutcome, FinalFlushError> {
    match result {
        Ok(ApplicationStateWriteOutcome::Committed { generation, path }) => {
            Ok(FinalFlushOutcome::Committed { generation, path })
        }
        Ok(ApplicationStateWriteOutcome::Stale { generation, latest }) => {
            Err(FinalFlushError::Stale { generation, latest })
        }
        Err(error) => Err(FinalFlushError::Write(Box::new(error))),
    }
}

fn prepare_final_write_job(
    coordinator: &mut ApplicationStateWriteCoordinator,
    bytes: Vec<u8>,
) -> Result<ApplicationStateWriteJob, FinalFlushError> {
    coordinator
        .prepare(bytes)
        .map_err(|error| FinalFlushError::JobPreparation(Box::new(error)))
}

fn load_restore_state_blocking(path: &Path) -> RestoreOutcome {
    let bytes = match read_application_state_bytes_blocking(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return RestoreOutcome::Missing,
        Err(error @ ApplicationStateStoreError::StateTooLarge { .. }) => {
            return backup_invalid_state(path, error.to_string());
        }
        Err(error) => {
            return RestoreOutcome::Failed(format!(
                "Saved application state could not be read: {error}. Defaults were used."
            ));
        }
    };

    let state = match PersistedApplicationStateV4::from_json(&bytes) {
        Ok(state) => state,
        Err(error) => return backup_invalid_state(path, error.to_string()),
    };
    let canonical_bytes = match state.to_json_pretty() {
        Ok(bytes) => bytes,
        Err(error) => {
            return backup_invalid_state(
                path,
                format!("decoded application state could not be normalized: {error}"),
            );
        }
    };

    RestoreOutcome::Restored {
        state,
        canonical_bytes,
    }
}

fn backup_invalid_state(path: &Path, reason: String) -> RestoreOutcome {
    match backup_corrupt_application_state_blocking(path) {
        Ok(backup) => RestoreOutcome::CorruptBackedUp { reason, backup },
        Err(error) => RestoreOutcome::Failed(format!(
            "Saved application state was invalid ({reason}) and could not be preserved: {error}. Defaults were used."
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use umark_ui::application_state::{
        APPLICATION_STATE_VERSION, PersistedApplicationStateV1, PersistedApplicationStateV2,
        PersistedApplicationStateV3, PersistedApplicationStateV4, PersistedDocumentViewMode,
        PersistedDocumentViewModeV3, PersistedDocumentViewState, PersistedDocumentViewStateV3,
        PersistedSplitRatio,
    };

    use super::{
        FinalFlushError, FinalFlushOutcome, FinalFlushPolicy, FinalFlushPreservationReason,
        RestoreOutcome, RestorePhase, classify_final_write, final_flush_matches_latest,
        final_flush_policy, load_restore_state_blocking, phase_after_serialization_failure,
        prepare_final_write_job,
    };
    use crate::app_model::{ApplicationStateWriteCoordinator, MAX_APPLICATION_STATE_BYTES};

    #[test]
    fn serialization_failure_does_not_end_an_inflight_restore_read() {
        assert_eq!(
            phase_after_serialization_failure(RestorePhase::Reading),
            RestorePhase::Reading
        );
        assert_eq!(
            phase_after_serialization_failure(RestorePhase::Settled),
            RestorePhase::PreserveExisting
        );
    }

    #[test]
    fn final_flush_policy_preserves_unresolved_restore_state() {
        assert_eq!(
            final_flush_policy(RestorePhase::Reading),
            FinalFlushPolicy::PreserveExisting(FinalFlushPreservationReason::RestoreReadInProgress)
        );
        assert_eq!(
            final_flush_policy(RestorePhase::PreserveExisting),
            FinalFlushPolicy::PreserveExisting(
                FinalFlushPreservationReason::ExistingStateRequiresPreservation
            )
        );
        assert_eq!(
            final_flush_policy(RestorePhase::Applying),
            FinalFlushPolicy::UseCapturedSnapshot
        );
        assert_eq!(
            final_flush_policy(RestorePhase::Settled),
            FinalFlushPolicy::CaptureLatestSnapshot
        );
    }

    #[test]
    fn final_flush_classifies_stale_generation_as_error() {
        let mut coordinator = ApplicationStateWriteCoordinator::new(PathBuf::from("state.json"));
        let stale = coordinator
            .prepare(vec![1])
            .unwrap_or_else(|error| panic!("first application-state job should prepare: {error}"));
        let _newest = coordinator
            .prepare(vec![2])
            .unwrap_or_else(|error| panic!("second application-state job should prepare: {error}"));

        let result = classify_final_write(stale.run());

        assert!(matches!(result, Err(FinalFlushError::Stale { .. })));
    }

    #[test]
    fn final_flush_reports_prepare_failure_before_spawning_a_job() {
        let mut coordinator = ApplicationStateWriteCoordinator::new(PathBuf::from("state.json"));
        let oversized = vec![0; MAX_APPLICATION_STATE_BYTES + 1];

        let result = prepare_final_write_job(&mut coordinator, oversized);

        assert!(matches!(result, Err(FinalFlushError::JobPreparation(_))));
    }

    #[test]
    fn committed_final_flush_must_still_be_the_latest_requested_generation() {
        let path = PathBuf::from("state.json");
        let mut coordinator = ApplicationStateWriteCoordinator::new(path.clone());
        let committed_job = coordinator
            .prepare(vec![1])
            .unwrap_or_else(|error| panic!("final state job should prepare: {error}"));
        let outcome = FinalFlushOutcome::Committed {
            generation: committed_job.generation(),
            path,
        };

        assert!(final_flush_matches_latest(
            &outcome,
            coordinator.latest_generation(),
            RestorePhase::Settled,
        ));
        let _newer_job = coordinator
            .prepare(vec![2])
            .unwrap_or_else(|error| panic!("newer state job should prepare: {error}"));
        assert!(!final_flush_matches_latest(
            &outcome,
            coordinator.latest_generation(),
            RestorePhase::Settled,
        ));
    }

    #[test]
    fn preserve_existing_outcome_is_current_only_while_its_exact_policy_remains_active() {
        let reading = FinalFlushOutcome::PreservedExisting {
            reason: FinalFlushPreservationReason::RestoreReadInProgress,
        };
        assert!(final_flush_matches_latest(
            &reading,
            None,
            RestorePhase::Reading,
        ));
        assert!(!final_flush_matches_latest(
            &reading,
            None,
            RestorePhase::Applying,
        ));
        assert!(!final_flush_matches_latest(
            &reading,
            None,
            RestorePhase::Settled,
        ));

        let preserve_after_failure = FinalFlushOutcome::PreservedExisting {
            reason: FinalFlushPreservationReason::ExistingStateRequiresPreservation,
        };
        assert!(final_flush_matches_latest(
            &preserve_after_failure,
            None,
            RestorePhase::PreserveExisting,
        ));
        assert!(!final_flush_matches_latest(
            &preserve_after_failure,
            None,
            RestorePhase::Settled,
        ));
    }

    #[test]
    fn restore_loader_migrates_v1_to_canonical_v4_without_losing_paths()
    -> Result<(), Box<dyn std::error::Error>> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "umark-application-state-migration-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&directory)?;
        let state_path = directory.join("state.json");

        let mut legacy = PersistedApplicationStateV1::default();
        legacy.workspace.open_tabs = vec![PathBuf::from("/tmp/legacy-note.md")];
        legacy.workspace.active_tab = legacy.workspace.open_tabs.first().cloned();
        fs::write(&state_path, legacy.to_json_pretty()?)?;

        match load_restore_state_blocking(&state_path) {
            RestoreOutcome::Restored {
                state,
                canonical_bytes,
            } => {
                assert_eq!(state.version, APPLICATION_STATE_VERSION);
                assert_eq!(
                    state.autosave,
                    PersistedApplicationStateV4::default().autosave
                );
                assert_eq!(state.workspace, legacy.workspace);

                let canonical = PersistedApplicationStateV4::from_json(&canonical_bytes)?;
                assert_eq!(canonical, state);
            }
            RestoreOutcome::Missing => panic!("legacy state unexpectedly disappeared"),
            RestoreOutcome::CorruptBackedUp { reason, .. } => {
                panic!("valid legacy state was quarantined: {reason}")
            }
            RestoreOutcome::Failed(message) => {
                panic!("valid legacy state could not be restored: {message}")
            }
        }

        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn restore_loader_migrates_v2_to_canonical_v4_without_losing_autosave_or_paths()
    -> Result<(), Box<dyn std::error::Error>> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "umark-application-state-v2-migration-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&directory)?;
        let state_path = directory.join("state.json");

        let mut legacy = PersistedApplicationStateV2::default();
        legacy.autosave.enabled = false;
        legacy.autosave.delay_ms = 2_000;
        legacy.workspace.open_tabs = vec![PathBuf::from("/tmp/legacy-v2-note.md")];
        legacy.workspace.active_tab = legacy.workspace.open_tabs.first().cloned();
        fs::write(&state_path, legacy.to_json_pretty()?)?;

        match load_restore_state_blocking(&state_path) {
            RestoreOutcome::Restored {
                state,
                canonical_bytes,
            } => {
                assert_eq!(state.version, APPLICATION_STATE_VERSION);
                assert_eq!(state.autosave, legacy.autosave);
                assert_eq!(state.workspace, legacy.workspace);
                assert!(state.document_views.is_empty());

                let canonical = PersistedApplicationStateV4::from_json(&canonical_bytes)?;
                assert_eq!(canonical, state);
            }
            RestoreOutcome::Missing => panic!("legacy version-2 state unexpectedly disappeared"),
            RestoreOutcome::CorruptBackedUp { reason, .. } => {
                panic!("valid legacy version-2 state was quarantined: {reason}")
            }
            RestoreOutcome::Failed(message) => {
                panic!("valid legacy version-2 state could not be restored: {message}")
            }
        }

        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn restore_loader_migrates_version_three_document_views_to_canonical_v4()
    -> Result<(), Box<dyn std::error::Error>> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "umark-application-state-v3-roundtrip-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&directory)?;
        let state_path = directory.join("state.json");
        let document_path = PathBuf::from("/tmp/version-three-note.md");
        let mut state = PersistedApplicationStateV3::default();
        state.workspace.open_tabs = vec![document_path.clone()];
        state.workspace.active_tab = Some(document_path.clone());
        state.document_views = vec![PersistedDocumentViewStateV3 {
            mode: PersistedDocumentViewModeV3::Split,
            split_ratio: PersistedSplitRatio::try_new(0.625)?,
            ..PersistedDocumentViewStateV3::source_default(document_path)
        }];
        fs::write(&state_path, state.to_json_pretty()?)?;

        match load_restore_state_blocking(&state_path) {
            RestoreOutcome::Restored {
                state: restored,
                canonical_bytes,
            } => {
                assert_eq!(restored.version, APPLICATION_STATE_VERSION);
                assert_eq!(restored.workspace, state.workspace);
                assert_eq!(restored.document_views.len(), 1);
                assert_eq!(
                    restored.document_views[0].mode,
                    PersistedDocumentViewMode::Split
                );
                assert_eq!(
                    PersistedApplicationStateV4::from_json(&canonical_bytes)?,
                    restored
                );
            }
            RestoreOutcome::Missing => panic!("version-3 state unexpectedly disappeared"),
            RestoreOutcome::CorruptBackedUp { reason, .. } => {
                panic!("valid version-3 state was quarantined: {reason}")
            }
            RestoreOutcome::Failed(message) => {
                panic!("valid version-3 state could not be restored: {message}")
            }
        }

        fs::remove_dir_all(directory)?;
        Ok(())
    }

    #[test]
    fn restore_loader_preserves_canonical_version_four_document_views()
    -> Result<(), Box<dyn std::error::Error>> {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "umark-application-state-v4-roundtrip-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&directory)?;
        let state_path = directory.join("state.json");
        let document_path = PathBuf::from("/tmp/version-four-note.md");
        let mut state = PersistedApplicationStateV4::default();
        state.workspace.open_tabs = vec![document_path.clone()];
        state.workspace.active_tab = Some(document_path.clone());
        state.document_views = vec![PersistedDocumentViewState {
            mode: PersistedDocumentViewMode::Edit,
            split_ratio: PersistedSplitRatio::try_new(0.625)?,
            ..PersistedDocumentViewState::edit_default(document_path)
        }];
        fs::write(&state_path, state.to_json_pretty()?)?;

        match load_restore_state_blocking(&state_path) {
            RestoreOutcome::Restored {
                state: restored,
                canonical_bytes,
            } => {
                assert_eq!(restored, state);
                assert_eq!(
                    PersistedApplicationStateV4::from_json(&canonical_bytes)?,
                    state
                );
            }
            RestoreOutcome::Missing => panic!("version-4 state unexpectedly disappeared"),
            RestoreOutcome::CorruptBackedUp { reason, .. } => {
                panic!("valid version-4 state was quarantined: {reason}")
            }
            RestoreOutcome::Failed(message) => {
                panic!("valid version-4 state could not be restored: {message}")
            }
        }

        fs::remove_dir_all(directory)?;
        Ok(())
    }
}
