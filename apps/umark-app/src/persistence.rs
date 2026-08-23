//! Application-owned scheduling for versioned shell and workspace state.
//!
//! The UI emits structural events and owns the path-only DTO. This module
//! resolves the macOS state path, moves every filesystem operation to the
//! background executor, debounces ordinary writes, and performs the bounded
//! final write awaited by GPUI's normal quit lifecycle.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use gpui::{App, AppContext as _, Context, Entity, Task, WindowHandle};
use gpui_component::Root;
use umark_ui::{
    application_state::PersistedApplicationStateV1,
    shell::{UmarkRoot, UmarkShellEvent},
};

use crate::app_model::{
    ApplicationStateStoreError, ApplicationStateWriteCoordinator, ApplicationStateWriteJob,
    ApplicationStateWriteOutcome, backup_corrupt_application_state_blocking,
    read_application_state_bytes_blocking,
};
use crate::window::OpenedUmarkWindow;

const APPLICATION_STATE_DEBOUNCE: Duration = Duration::from_millis(400);

enum RestoreOutcome {
    Missing,
    Restored {
        state: PersistedApplicationStateV1,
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

struct PersistenceRuntime {
    window: WindowHandle<Root>,
    root: Entity<UmarkRoot>,
    state_path: PathBuf,
    coordinator: ApplicationStateWriteCoordinator,
    latest_bytes: Vec<u8>,
    restore_phase: RestorePhase,
    pending_write_after_restore_read: bool,
    debounce_task: Option<Task<()>>,
    _shell_subscription: gpui::Subscription,
}

impl PersistenceRuntime {
    fn new(
        opened: OpenedUmarkWindow,
        state_path: PathBuf,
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
            }
        }
    }

    fn finish_restore_read(&mut self, cx: &mut Context<Self>) {
        self.restore_phase = RestorePhase::Settled;
        if std::mem::take(&mut self.pending_write_after_restore_read) {
            self.schedule_debounced_write(cx);
        }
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
            }
            UmarkShellEvent::RestoreFailed => {
                self.debounce_task.take();
                self.pending_write_after_restore_read = false;
                self.restore_phase = RestorePhase::PreserveExisting;
                eprintln!(
                    "Umark application state: startup restore failed; the existing state file will be preserved"
                );
            }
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
        let snapshot = root.read(cx).persistence_snapshot_for_storage();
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

    fn prepare_final_write(&mut self, cx: &mut Context<Self>) -> Task<()> {
        // Dropping the held task cancels a pending debounce before preparing a
        // strictly newer final generation.
        self.debounce_task.take();
        match self.restore_phase {
            RestorePhase::Reading | RestorePhase::PreserveExisting => {
                // Reading has not established whether an existing payload is
                // valid, and PreserveExisting records a read/serialization
                // failure. In both cases, leaving the existing file untouched
                // is safer than replacing it with a partial/default snapshot.
                return Task::ready(());
            }
            RestorePhase::Applying => {
                // `latest_bytes` is the complete saved/current merge emitted
                // before path validation and refreshed by later user intent.
                // It is safe to flush without serializing a partial shell.
            }
            RestorePhase::Settled => {
                let root = self.root.clone();
                if let Err(error) = self.capture_snapshot(&root, cx) {
                    eprintln!(
                        "final application-state snapshot could not be serialized; preserving the existing state file: {error:#}"
                    );
                    return Task::ready(());
                }
            }
        }

        let job = match self.coordinator.prepare(self.latest_bytes.clone()) {
            Ok(job) => job,
            Err(error) => {
                eprintln!("final application-state write could not be prepared: {error}");
                return Task::ready(());
            }
        };

        cx.background_executor().spawn(async move {
            match job.run() {
                Ok(ApplicationStateWriteOutcome::Committed { .. }) => {}
                Ok(ApplicationStateWriteOutcome::Stale { generation, latest }) => eprintln!(
                    "final application-state generation {} was stale behind generation {}",
                    generation.get(),
                    latest.get()
                ),
                Err(error) => eprintln!("final application-state write failed: {error}"),
            }
        })
    }
}

/// Installs persistence only after the first window and shell are visible.
pub fn install(opened: OpenedUmarkWindow, cx: &mut App) -> Result<()> {
    let state_path = umark_macos::application::application_state_path()
        .context("resolve the Umark application-state path")?;
    let initial_snapshot = opened.root.read(cx).persistence_snapshot();
    let latest_bytes = initial_snapshot
        .to_json_pretty()
        .context("encode the initial application-state snapshot")?;

    let runtime = cx.new(|cx| PersistenceRuntime::new(opened, state_path, latest_bytes, cx));
    cx.on_app_quit({
        let runtime = runtime.clone();
        move |cx| runtime.update(cx, |runtime, cx| runtime.prepare_final_write(cx))
    })
    .detach();
    runtime.update(cx, PersistenceRuntime::start_restore);
    Ok(())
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

    let state = match PersistedApplicationStateV1::from_json(&bytes) {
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
    use super::{RestorePhase, phase_after_serialization_failure};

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
}
