//! Application-owned coordination for cancellable native termination.
//!
//! AppKit owns the pending `NSTerminateLater` request, `umark-macos` owns the
//! Objective-C boundary, and this module owns the application decision.  Every
//! persistence event is treated only as a wake-up: the coordinator always
//! re-reads the authoritative document and save state before taking the next
//! step.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Subscription, WeakEntity, WindowHandle};
use gpui_component::Root;
use umark_macos::{
    NativeTerminationAlertRequest, NativeTerminationChoice, NativeTerminationState,
    TerminationBridgeError, TerminationInstallationReport, install_application_termination_bridge,
    present_native_termination_alert, reply_to_application_should_terminate,
    termination_bridge_state,
};
use umark_ui::{
    autosave_recovery::NativeTerminationRecoveryIntent,
    shell::{
        SafeTerminationAvailability, TerminationDocumentBacking, TerminationDocumentState,
        TerminationDocumentSummary, TerminationSnapshot, UmarkRoot, UmarkShellEvent,
    },
};

use crate::app_model::ApplicationStateGeneration;
use crate::persistence::{
    FinalFlushError, FinalFlushOutcome, FinalFlushPreservationReason, PersistenceRuntime,
};

const MAX_NATIVE_ALERT_DOCUMENT_NAMES: usize = 5;
const NATIVE_TERMINATION_AUTOMATIC_PHASE_TIMEOUT: Duration = Duration::from_secs(30);

/// Successfully installed application-level termination runtime.
///
/// The native handler retains the coordinator for the process lifetime.  The
/// returned value is used to attach the first shell and its persistence
/// runtime after the window becomes available.
pub(crate) struct InstalledApplicationTermination {
    coordinator: Entity<ApplicationTerminationCoordinator>,
    installation: TerminationInstallationReport,
}

impl InstalledApplicationTermination {
    /// Safe editing may be enabled because both the native bridge and handler
    /// were installed by construction.
    pub(crate) const fn safe_termination_availability(&self) -> SafeTerminationAvailability {
        SafeTerminationAvailability::Available
    }

    /// Returns the native installation evidence for startup diagnostics.
    pub(crate) const fn installation_report(&self) -> &TerminationInstallationReport {
        &self.installation
    }

    /// Attaches the authoritative shell and application-state writer.
    pub(crate) fn attach(
        &self,
        root: Entity<UmarkRoot>,
        window: WindowHandle<Root>,
        persistence: Option<Entity<PersistenceRuntime>>,
        cx: &mut App,
    ) -> Result<(), TerminationCoordinatorAttachError> {
        self.coordinator.update(cx, |coordinator, cx| {
            coordinator.attach(root, window, persistence, cx)
        })
    }
}

/// Typed failure while connecting an installed native bridge to the shell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TerminationCoordinatorAttachError {
    /// A different shell was already attached to this process-wide runtime.
    AlreadyAttached,
    /// AppKit termination review had already begun before attachment.
    RequestAlreadyActive,
}

impl Display for TerminationCoordinatorAttachError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyAttached => {
                formatter.write_str("an application termination shell is already attached")
            }
            Self::RequestAlreadyActive => formatter.write_str(
                "the application termination shell cannot attach during an active request",
            ),
        }
    }
}

impl Error for TerminationCoordinatorAttachError {}

/// Installs the native bridge and its next-turn application handler.
///
/// This must run on the AppKit main thread before a real-file shell is created.
/// A returned value is proof that the fail-closed editing gate may be opened.
pub(crate) fn install(
    cx: &mut App,
) -> Result<InstalledApplicationTermination, TerminationBridgeError> {
    let coordinator = cx.new(|_| ApplicationTerminationCoordinator::new());
    let handler_coordinator = coordinator.clone();
    let mut async_app = cx.to_async();

    let installation = install_application_termination_bridge(move || {
        let handler_panicked = application_handler_panicked(|| {
            let preparation = handler_coordinator.update(&mut async_app, |coordinator, cx| {
                coordinator.prepare_native_request(cx)
            });
            execute_request_preparation(&handler_coordinator, preparation, &mut async_app);
        });
        if handler_panicked {
            recover_after_application_handler_panic(&handler_coordinator, &mut async_app);
        }
    })?;

    Ok(InstalledApplicationTermination {
        coordinator,
        installation,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CoordinatorPhase {
    Idle,
    SettlingBeforeChoice,
    AwaitingChoice,
    SavingAll,
    Discarding,
    EnsuringRecovery,
    Flushing,
    StoppingFileWatcher,
    FlushingAfterFileWatcher,
    ReplyingAllow,
    ReplyingCancel,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FinalFlushStage {
    BeforeFileWatcher,
    AfterFileWatcher,
}

impl FinalFlushStage {
    const fn phase(self) -> CoordinatorPhase {
        match self {
            Self::BeforeFileWatcher => CoordinatorPhase::Flushing,
            Self::AfterFileWatcher => CoordinatorPhase::FlushingAfterFileWatcher,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum FileWatchShutdownLifecycle {
    NotStarted,
    InFlight {
        request_epoch: u64,
    },
    Completed,
    Failed {
        request_epoch: u64,
        diagnostic: String,
        late_completion: Option<Result<(), String>>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum FileWatchShutdownCompletion {
    CurrentSucceeded,
    CurrentFailed(String),
    StaleObserved,
    Ignored,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AutomaticPhaseDeadlineTicket {
    request_epoch: u64,
    generation: u64,
}

#[derive(Debug)]
enum RequestPreparation {
    None,
    ShowAlert(NativeTerminationAlertRequest),
    NativeEffect(NativeEffect),
}

#[derive(Debug)]
enum NativeEffect {
    Allow,
    Deny {
        diagnostic: Option<String>,
        conflict: Option<TerminationDocumentSummary>,
    },
}

#[derive(Debug)]
enum RecoveryContinuation {
    FinalFlush,
    Deny {
        diagnostic: String,
        conflict: Option<TerminationDocumentSummary>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SaveAllPlan {
    EnsureRecovery,
    Wait,
    StartSave(usize),
    Deny {
        index: usize,
        reason: BlockingDocumentState,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum InitialReviewPlan {
    EnsureRecovery,
    WaitForSaves,
    ShowAlert,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BlockingDocumentState {
    SaveFailed,
    Conflict,
    DurabilityUncertain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FlushAvailability {
    StartupWithoutShell,
    Ready,
    AttachedWithoutPersistence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AcceptedFinalFlush {
    Committed,
    PreservedExisting(FinalFlushPreservationReason),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FinalFlushRetryReason {
    WorkerRejectedStale {
        generation: ApplicationStateGeneration,
        latest: ApplicationStateGeneration,
    },
    AcceptedOutcomeSuperseded,
}

#[derive(Debug)]
enum FinalFlushCompletion {
    RetryLatest(FinalFlushRetryReason),
    BeginFileWatchShutdown,
    Allow,
    Prepared(RequestPreparation),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RootAvailability {
    Ready,
    StartupWithoutShell,
    LostAfterAttachment,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FileWatchShutdownRootAvailability {
    Reachable,
    AlreadyReleased,
}

/// Application-level owner of one native termination decision at a time.
pub(crate) struct ApplicationTerminationCoordinator {
    phase: CoordinatorPhase,
    root: Option<WeakEntity<UmarkRoot>>,
    window: Option<WindowHandle<Root>>,
    persistence: Option<Entity<PersistenceRuntime>>,
    ever_attached: bool,
    last_request_epoch: u64,
    active_request_epoch: Option<u64>,
    last_deadline_generation: u64,
    active_automatic_phase_deadline: Option<AutomaticPhaseDeadlineTicket>,
    handler_panic_recovery_reported: bool,
    reconcile_scheduled: bool,
    file_watch_shutdown_failed: bool,
    file_watch_shutdown_lifecycle: FileWatchShutdownLifecycle,
    _shell_subscription: Option<Subscription>,
}

impl ApplicationTerminationCoordinator {
    fn new() -> Self {
        Self {
            phase: CoordinatorPhase::Idle,
            root: None,
            window: None,
            persistence: None,
            ever_attached: false,
            last_request_epoch: 0,
            active_request_epoch: None,
            last_deadline_generation: 0,
            active_automatic_phase_deadline: None,
            handler_panic_recovery_reported: false,
            reconcile_scheduled: false,
            file_watch_shutdown_failed: false,
            file_watch_shutdown_lifecycle: FileWatchShutdownLifecycle::NotStarted,
            _shell_subscription: None,
        }
    }

    fn attach(
        &mut self,
        root: Entity<UmarkRoot>,
        window: WindowHandle<Root>,
        persistence: Option<Entity<PersistenceRuntime>>,
        cx: &mut Context<Self>,
    ) -> Result<(), TerminationCoordinatorAttachError> {
        if self.ever_attached {
            return Err(TerminationCoordinatorAttachError::AlreadyAttached);
        }
        if request_is_duplicate(self.phase) {
            return Err(TerminationCoordinatorAttachError::RequestAlreadyActive);
        }

        let subscription = cx.subscribe(&root, |coordinator, _, event: &UmarkShellEvent, cx| {
            coordinator.on_shell_event(*event, cx);
        });
        self.root = Some(root.downgrade());
        self.window = Some(window);
        self.persistence = persistence;
        self.ever_attached = true;
        self._shell_subscription = Some(subscription);
        eprintln!("Umark termination: application coordinator attached");
        Ok(())
    }

    fn transition(&mut self, next: CoordinatorPhase) {
        if !phase_uses_automatic_deadline(next)
            && self.active_automatic_phase_deadline.take().is_some()
        {
            eprintln!(
                "Umark termination: disarmed automatic-phase deadline before entering {next:?}"
            );
        }
        if self.phase != next {
            eprintln!("Umark termination: {:?} -> {next:?}", self.phase);
            self.phase = next;
        }
    }

    fn ensure_automatic_phase_deadline(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let request_epoch = self.active_request_epoch.ok_or_else(|| {
            String::from(
                "Automatic termination work cannot start without an active request identity.",
            )
        })?;
        if let Some(ticket) = self.active_automatic_phase_deadline {
            if ticket.request_epoch == request_epoch {
                return Ok(());
            }
            return Err(format!(
                "Automatic termination deadline {:?} outlived request epoch {request_epoch}.",
                ticket
            ));
        }

        let generation = self
            .last_deadline_generation
            .checked_add(1)
            .ok_or_else(|| {
                String::from(
                    "Automatic termination deadline identity was exhausted; restart Umark before trying to quit again.",
                )
            })?;
        self.last_deadline_generation = generation;
        let ticket = AutomaticPhaseDeadlineTicket {
            request_epoch,
            generation,
        };
        self.active_automatic_phase_deadline = Some(ticket);
        eprintln!(
            "Umark termination: armed automatic-phase deadline generation {generation} for request epoch {request_epoch}"
        );

        let timer = cx
            .background_executor()
            .timer(NATIVE_TERMINATION_AUTOMATIC_PHASE_TIMEOUT);
        cx.spawn(async move |this, cx| {
            timer.await;
            let preparation = match this.update(cx, |coordinator, _| {
                coordinator.handle_automatic_phase_timeout(ticket)
            }) {
                Ok(preparation) => preparation,
                Err(error) => RequestPreparation::NativeEffect(NativeEffect::Deny {
                    diagnostic: Some(format!(
                        "The termination coordinator was released while its automatic-phase deadline was pending: {error}"
                    )),
                    conflict: None,
                }),
            };
            execute_request_preparation_weak(&this, preparation, cx);
        })
        .detach();
        Ok(())
    }

    fn handle_automatic_phase_timeout(
        &mut self,
        ticket: AutomaticPhaseDeadlineTicket,
    ) -> RequestPreparation {
        if self.active_automatic_phase_deadline != Some(ticket)
            || !self.request_epoch_is_current(ticket.request_epoch)
            || !phase_uses_automatic_deadline(self.phase)
        {
            eprintln!(
                "Umark termination: ignored stale automatic-phase deadline generation {} for request epoch {} while {:?}",
                ticket.generation, ticket.request_epoch, self.phase
            );
            return RequestPreparation::None;
        }

        self.active_automatic_phase_deadline = None;
        self.reconcile_scheduled = false;
        if self.phase == CoordinatorPhase::StoppingFileWatcher {
            // The service has already been moved out of the shell. If its
            // background join stalls, cancellation must not re-enable real
            // file editing without external-change protection.
            self.file_watch_shutdown_failed = true;
        }
        self.fail_closed(format!(
            "Application termination was cancelled because automatic work exceeded {} seconds while the coordinator was {:?}.",
            NATIVE_TERMINATION_AUTOMATIC_PHASE_TIMEOUT.as_secs(),
            self.phase
        ))
    }

    fn request_epoch_is_current(&self, request_epoch: u64) -> bool {
        self.active_request_epoch == Some(request_epoch)
    }

    fn start_request_epoch(&mut self) -> Option<u64> {
        let request_epoch = self.last_request_epoch.checked_add(1)?;
        self.last_request_epoch = request_epoch;
        self.active_request_epoch = Some(request_epoch);
        self.handler_panic_recovery_reported = false;
        Some(request_epoch)
    }

    fn prepare_native_request(&mut self, cx: &mut Context<Self>) -> RequestPreparation {
        if self.phase != CoordinatorPhase::Idle {
            eprintln!(
                "Umark termination: ignored duplicate application request while {:?}",
                self.phase
            );
            return RequestPreparation::None;
        }
        let Some(_request_epoch) = self.start_request_epoch() else {
            return self.fail_closed(
                "Application termination request identity was exhausted; restart Umark before trying to quit again.",
            );
        };
        let shutdown_block =
            file_watch_shutdown_retry_diagnostic(&self.file_watch_shutdown_lifecycle);
        if let Some(diagnostic) = shutdown_block {
            return self.fail_closed(diagnostic);
        }

        let upgraded_root = self.root.as_ref().and_then(WeakEntity::upgrade);
        let root = match root_availability(self.ever_attached, upgraded_root.is_some()) {
            RootAvailability::Ready => {
                let Some(root) = upgraded_root else {
                    return self
                        .fail_closed("Termination root availability changed before review began.");
                };
                root
            }
            RootAvailability::StartupWithoutShell => {
                // Startup failed before any shell/document session existed.
                // There is no in-memory user document to lose and no state
                // runtime to flush, so leaving cannot remain stuck in Later.
                self.transition(CoordinatorPhase::ReplyingAllow);
                return RequestPreparation::NativeEffect(NativeEffect::Allow);
            }
            RootAvailability::LostAfterAttachment => {
                return self.fail_closed(
                    "The Umark shell was released before its dirty state could be reviewed.",
                );
            }
        };

        let snapshot = match root.update(cx, |root, cx| root.begin_native_termination_review(cx)) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return self.fail_closed(format!(
                    "Umark could not establish an authoritative termination snapshot: {error}"
                ));
            }
        };

        if snapshot.local_close_interaction_active {
            return self.fail_closed(
                "A document close or conflict decision is already active; application termination was cancelled.",
            );
        }

        match plan_initial_review(&snapshot.documents) {
            InitialReviewPlan::EnsureRecovery => {
                return self.begin_recovery(
                    NativeTerminationRecoveryIntent::EnsureDurable,
                    RecoveryContinuation::FinalFlush,
                    cx,
                );
            }
            InitialReviewPlan::WaitForSaves => {
                if let Err(error) = self.ensure_automatic_phase_deadline(cx) {
                    return self.fail_closed(error);
                }
                self.transition(CoordinatorPhase::SettlingBeforeChoice);
                return RequestPreparation::None;
            }
            InitialReviewPlan::ShowAlert => {}
        }

        self.transition(CoordinatorPhase::AwaitingChoice);
        RequestPreparation::ShowAlert(native_alert_request(&snapshot))
    }

    fn accept_native_choice(
        &mut self,
        choice: NativeTerminationChoice,
        cx: &mut Context<Self>,
    ) -> RequestPreparation {
        if self.phase != CoordinatorPhase::AwaitingChoice {
            return self.fail_closed(format!(
                "A native termination choice arrived while the coordinator was {:?}.",
                self.phase
            ));
        }

        match choice {
            NativeTerminationChoice::Save => {
                if let Err(error) = self.ensure_automatic_phase_deadline(cx) {
                    return self.fail_closed(error);
                }
                self.transition(CoordinatorPhase::SavingAll);
                self.reconcile(cx)
            }
            NativeTerminationChoice::DontSave => {
                if let Err(error) = self.discard_unstarted_saves(cx) {
                    return self.fail_closed(error);
                }
                if let Err(error) = self.ensure_automatic_phase_deadline(cx) {
                    return self.fail_closed(error);
                }
                self.transition(CoordinatorPhase::Discarding);
                self.reconcile(cx)
            }
            NativeTerminationChoice::Cancel => {
                self.transition(CoordinatorPhase::ReplyingCancel);
                RequestPreparation::NativeEffect(NativeEffect::Deny {
                    diagnostic: None,
                    conflict: None,
                })
            }
        }
    }

    fn reconcile(&mut self, cx: &mut Context<Self>) -> RequestPreparation {
        self.reconcile_scheduled = false;
        let snapshot = match self.authoritative_snapshot(cx) {
            Ok(snapshot) => snapshot,
            Err(error) => return self.fail_closed(error),
        };

        if snapshot.local_close_interaction_active {
            return self
                .fail_closed("A local close interaction began during native termination review.");
        }

        match self.phase {
            CoordinatorPhase::SettlingBeforeChoice => {
                match plan_initial_review(&snapshot.documents) {
                    InitialReviewPlan::EnsureRecovery => self.begin_recovery(
                        NativeTerminationRecoveryIntent::EnsureDurable,
                        RecoveryContinuation::FinalFlush,
                        cx,
                    ),
                    InitialReviewPlan::WaitForSaves => RequestPreparation::None,
                    InitialReviewPlan::ShowAlert => {
                        self.transition(CoordinatorPhase::AwaitingChoice);
                        RequestPreparation::ShowAlert(native_alert_request(&snapshot))
                    }
                }
            }
            CoordinatorPhase::SavingAll => match plan_save_all(&snapshot.documents) {
                SaveAllPlan::EnsureRecovery => self.begin_recovery(
                    NativeTerminationRecoveryIntent::EnsureDurable,
                    RecoveryContinuation::FinalFlush,
                    cx,
                ),
                SaveAllPlan::Wait => RequestPreparation::None,
                SaveAllPlan::StartSave(index) => {
                    let document = &snapshot.documents[index];
                    match self.start_save(document, cx) {
                        Ok(()) => RequestPreparation::None,
                        Err(error) => self.begin_recovery(
                            NativeTerminationRecoveryIntent::EnsureDurable,
                            RecoveryContinuation::Deny {
                                diagnostic: error,
                                conflict: None,
                            },
                            cx,
                        ),
                    }
                }
                SaveAllPlan::Deny { index, reason } => {
                    let document = snapshot.documents[index].clone();
                    let conflict =
                        (reason == BlockingDocumentState::Conflict).then_some(document.clone());
                    self.begin_recovery(
                        NativeTerminationRecoveryIntent::EnsureDurable,
                        RecoveryContinuation::Deny {
                            diagnostic: format!(
                                "Termination was cancelled because {} is {}.",
                                document.title,
                                blocking_state_description(reason)
                            ),
                            conflict,
                        },
                        cx,
                    )
                }
            },
            CoordinatorPhase::Discarding => {
                if plan_dont_save(&snapshot.documents) {
                    RequestPreparation::None
                } else {
                    self.begin_recovery(
                        NativeTerminationRecoveryIntent::Discard,
                        RecoveryContinuation::FinalFlush,
                        cx,
                    )
                }
            }
            phase => self.fail_closed(format!(
                "A persistence reconciliation ran in unexpected phase {phase:?}."
            )),
        }
    }

    fn authoritative_snapshot(&self, cx: &Context<Self>) -> Result<TerminationSnapshot, String> {
        if !self.ever_attached {
            return Ok(TerminationSnapshot {
                documents: Vec::new(),
                loading_session_count: 0,
                failed_session_count: 0,
                local_close_interaction_active: false,
            });
        }
        let root = self
            .root
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .ok_or_else(|| {
                String::from(
                    "The Umark shell was released before termination state could be re-read.",
                )
            })?;
        root.read_with(cx, |root, cx| root.termination_snapshot(cx))
            .map_err(|error| format!("The termination snapshot was invalid: {error}"))
    }

    fn start_save(
        &self,
        document: &TerminationDocumentSummary,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let root = self
            .root
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .ok_or_else(|| {
                String::from("The shell was released before Save All could continue.")
            })?;
        let window = self.window.ok_or_else(|| {
            String::from("The Umark window was unavailable before Save All could continue.")
        })?;
        window
            .update(cx, |_, window, cx| {
                root.update(cx, |root, cx| {
                    root.start_native_termination_save(document.id, window, cx)
                })
            })
            .map_err(|error| format!("The Umark window rejected Save All: {error}"))?
            .map_err(|error| format!("Save All could not start for {}: {error}", document.title))
    }

    fn discard_unstarted_saves(&self, cx: &mut Context<Self>) -> Result<(), String> {
        let root = self
            .root
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .ok_or_else(|| {
                String::from("The shell was released before Don't Save could cancel queued writes.")
            })?;
        let discarded = root
            .update(cx, |root, cx| root.prepare_native_termination_dont_save(cx))
            .map_err(|error| {
                format!("Don't Save could not cancel unstarted save candidates: {error}")
            })?;
        eprintln!(
            "Umark termination: Don't Save confirmed with {discarded} unstarted save candidate(s) discarded"
        );
        Ok(())
    }

    fn begin_recovery(
        &mut self,
        intent: NativeTerminationRecoveryIntent,
        continuation: RecoveryContinuation,
        cx: &mut Context<Self>,
    ) -> RequestPreparation {
        if let Err(error) = self.ensure_automatic_phase_deadline(cx) {
            return self.fail_closed(error);
        }
        let Some(request_epoch) = self.active_request_epoch else {
            return self.fail_closed(
                "Final Recovery coordination was started without an active termination request.",
            );
        };
        let root = match self.root.as_ref().and_then(WeakEntity::upgrade) {
            Some(root) => root,
            None => {
                return self.fail_closed(
                    "The Umark shell was released before final Recovery coordination could start.",
                );
            }
        };
        let Some(window) = self.window else {
            return self.fail_closed(
                "The Umark window was unavailable before final Recovery coordination could start.",
            );
        };
        let recovery = match window.update(cx, |_, window, cx| {
            root.update(cx, |root, cx| {
                root.prepare_recovery_for_native_termination(intent, window, cx)
            })
        }) {
            Ok(Ok(task)) => task,
            Ok(Err(error)) => {
                return self.fail_closed(format!(
                    "Final Recovery coordination could not be prepared: {error}"
                ));
            }
            Err(error) => {
                return self.fail_closed(format!(
                    "Final Recovery coordination could not reach the Umark window: {error}"
                ));
            }
        };

        self.transition(CoordinatorPhase::EnsuringRecovery);
        cx.spawn(async move |this, cx| {
            let result = recovery.await;
            let preparation = match this.update(cx, |coordinator, cx| {
                if !coordinator.request_epoch_is_current(request_epoch)
                    || coordinator.phase != CoordinatorPhase::EnsuringRecovery
                {
                    eprintln!(
                        "Umark termination: ignored final Recovery completion for stale request epoch {request_epoch}"
                    );
                    return RequestPreparation::None;
                }
                match result {
                    Ok(outcome) if outcome.intent == intent => {
                        eprintln!(
                            "Umark termination: final Recovery {:?} completed (processed={}, retained={})",
                            outcome.intent, outcome.processed, outcome.retained
                        );
                        match continuation {
                            RecoveryContinuation::FinalFlush => coordinator.begin_final_flush(cx),
                            RecoveryContinuation::Deny {
                                diagnostic,
                                conflict,
                            } => coordinator.fail_closed_with_conflict(diagnostic, conflict),
                        }
                    }
                    Ok(outcome) => coordinator.fail_closed(format!(
                        "Final Recovery returned {:?} for an expected {:?} request.",
                        outcome.intent, intent
                    )),
                    Err(error) => coordinator.fail_closed(format!(
                        "Application termination was cancelled because final Recovery coordination failed: {error}"
                    )),
                }
            }) {
                Ok(preparation) => preparation,
                Err(error) => RequestPreparation::NativeEffect(NativeEffect::Deny {
                    diagnostic: Some(format!(
                        "The termination coordinator was released during final Recovery coordination: {error}"
                    )),
                    conflict: None,
                }),
            };
            execute_request_preparation_weak(&this, preparation, cx);
        })
        .detach();
        RequestPreparation::None
    }

    fn begin_final_flush(&mut self, cx: &mut Context<Self>) -> RequestPreparation {
        self.begin_final_flush_stage(FinalFlushStage::BeforeFileWatcher, cx)
    }

    fn begin_final_flush_stage(
        &mut self,
        stage: FinalFlushStage,
        cx: &mut Context<Self>,
    ) -> RequestPreparation {
        if let Err(error) = self.ensure_automatic_phase_deadline(cx) {
            return self.fail_closed(error);
        }
        let Some(request_epoch) = self.active_request_epoch else {
            return self.fail_closed(
                "Final application-state flush was started without an active termination request.",
            );
        };
        let persistence = match flush_availability(self.ever_attached, self.persistence.is_some()) {
            FlushAvailability::StartupWithoutShell => {
                self.transition(CoordinatorPhase::ReplyingAllow);
                return RequestPreparation::NativeEffect(NativeEffect::Allow);
            }
            FlushAvailability::Ready => {
                let Some(persistence) = self.persistence.clone() else {
                    return self.fail_closed(
                        "Final-flush availability changed before the persistence runtime could be used.",
                    );
                };
                persistence
            }
            FlushAvailability::AttachedWithoutPersistence => {
                return self.fail_closed(
                    "Application-state persistence was unavailable during final termination flush.",
                );
            }
        };
        let flush = match persistence.update(cx, |persistence, cx| {
            persistence.prepare_termination_flush(cx)
        }) {
            Ok(task) => task,
            Err(error) => return self.fail_flush(error),
        };

        self.transition(stage.phase());
        let persistence_for_acceptance = persistence.clone();
        cx.spawn(async move |this, cx| {
            let result = flush.await;
            let flush_outcome_is_current = match &result {
                Ok(outcome) => persistence_for_acceptance.read_with(cx, |persistence, _| {
                    persistence.termination_flush_is_current(outcome)
                }),
                Err(_) => true,
            };
            let preparation = match this.update(cx, |coordinator, cx| {
                if !coordinator.request_epoch_is_current(request_epoch)
                    || coordinator.phase != stage.phase()
                {
                    eprintln!(
                        "Umark termination: ignored {stage:?} final-flush completion for stale request epoch {request_epoch}"
                    );
                    return RequestPreparation::None;
                }
                match coordinator
                    .handle_final_flush_completion(stage, result, flush_outcome_is_current)
                {
                    FinalFlushCompletion::RetryLatest(reason) => {
                        match reason {
                            FinalFlushRetryReason::WorkerRejectedStale {
                                generation,
                                latest,
                            } => eprintln!(
                                "Umark termination: final application-state generation {} was superseded by generation {}; recapturing and retrying the latest snapshot",
                                generation.get(),
                                latest.get()
                            ),
                            FinalFlushRetryReason::AcceptedOutcomeSuperseded => eprintln!(
                                "Umark termination: the final application-state outcome was superseded by newer state or restore progress; recapturing and retrying the latest snapshot"
                            ),
                        }
                        coordinator.begin_final_flush_stage(stage, cx)
                    }
                    FinalFlushCompletion::BeginFileWatchShutdown => {
                        coordinator.begin_file_watch_shutdown(cx)
                    }
                    FinalFlushCompletion::Allow => {
                        coordinator.transition(CoordinatorPhase::ReplyingAllow);
                        RequestPreparation::NativeEffect(NativeEffect::Allow)
                    }
                    FinalFlushCompletion::Prepared(preparation) => preparation,
                }
            }) {
                Ok(preparation) => preparation,
                Err(error) => RequestPreparation::NativeEffect(NativeEffect::Deny {
                    diagnostic: Some(format!(
                        "The termination coordinator was released during final state flush: {error}"
                    )),
                    conflict: None,
                }),
            };
            execute_request_preparation_weak(&this, preparation, cx);
        })
        .detach();
        RequestPreparation::None
    }

    fn handle_final_flush_completion(
        &mut self,
        stage: FinalFlushStage,
        result: Result<FinalFlushOutcome, FinalFlushError>,
        flush_outcome_is_current: bool,
    ) -> FinalFlushCompletion {
        match result {
            Err(FinalFlushError::Stale { generation, latest }) => {
                FinalFlushCompletion::RetryLatest(FinalFlushRetryReason::WorkerRejectedStale {
                    generation,
                    latest,
                })
            }
            Ok(_) if !flush_outcome_is_current => {
                FinalFlushCompletion::RetryLatest(FinalFlushRetryReason::AcceptedOutcomeSuperseded)
            }
            Ok(outcome) => {
                match classify_accepted_final_flush(&outcome) {
                    AcceptedFinalFlush::Committed => {
                        eprintln!("Umark termination: final application state committed");
                    }
                    AcceptedFinalFlush::PreservedExisting(reason) => eprintln!(
                        "Umark termination: final flush safely preserved the existing application state ({reason:?})"
                    ),
                }
                match stage {
                    FinalFlushStage::BeforeFileWatcher => {
                        FinalFlushCompletion::BeginFileWatchShutdown
                    }
                    FinalFlushStage::AfterFileWatcher
                        if self.file_watch_shutdown_lifecycle
                            == FileWatchShutdownLifecycle::Completed =>
                    {
                        FinalFlushCompletion::Allow
                    }
                    FinalFlushStage::AfterFileWatcher => {
                        FinalFlushCompletion::Prepared(self.fail_closed(
                            "The post-watcher final state flush completed without a verified watcher shutdown barrier.",
                        ))
                    }
                }
            }
            Err(error) => FinalFlushCompletion::Prepared(self.fail_flush(error)),
        }
    }

    fn begin_file_watch_shutdown(&mut self, cx: &mut Context<Self>) -> RequestPreparation {
        if let Err(error) = self.ensure_automatic_phase_deadline(cx) {
            return self.fail_closed(error);
        }
        let Some(request_epoch) = self.active_request_epoch else {
            return self.fail_closed(
                "Native file-watcher shutdown was started without an active termination request.",
            );
        };
        match &self.file_watch_shutdown_lifecycle {
            FileWatchShutdownLifecycle::NotStarted => {}
            FileWatchShutdownLifecycle::Completed => {
                eprintln!(
                    "Umark termination: native file watcher was already stopped; recapturing final state before allowing termination"
                );
                return self.begin_final_flush_stage(FinalFlushStage::AfterFileWatcher, cx);
            }
            FileWatchShutdownLifecycle::InFlight { .. } => {
                return self.fail_closed(
                    "Native file-watcher shutdown is already in flight; termination remains fail-closed.",
                );
            }
            FileWatchShutdownLifecycle::Failed { diagnostic, .. } => {
                let diagnostic = diagnostic.clone();
                return self.fail_closed(format!(
                    "Native file-watcher shutdown previously failed; termination remains fail-closed: {diagnostic}"
                ));
            }
        }
        self.transition(CoordinatorPhase::StoppingFileWatcher);
        let upgraded_root = self.root.as_ref().and_then(WeakEntity::upgrade);
        let root = match file_watch_shutdown_root_availability(upgraded_root.is_some()) {
            FileWatchShutdownRootAvailability::Reachable => {
                let Some(root) = upgraded_root else {
                    return self.fail_closed(
                        "Native file-watcher shutdown root availability changed unexpectedly.",
                    );
                };
                root
            }
            FileWatchShutdownRootAvailability::AlreadyReleased => {
                eprintln!(
                    "Umark termination: the shell was already released, so no reachable native file watcher remains to stop"
                );
                self.file_watch_shutdown_lifecycle = FileWatchShutdownLifecycle::Completed;
                return self.begin_final_flush_stage(FinalFlushStage::AfterFileWatcher, cx);
            }
        };
        // This is the only call site that commits the one-way watcher handoff.
        // It is reached only after the accepted first final-state flush, so
        // Cancel and every earlier denial leave the watcher running.
        let shutdown_job = root.update(cx, |root, _| root.take_file_watch_shutdown_job());
        let Some(shutdown_job) = shutdown_job else {
            eprintln!(
                "Umark termination: no active native file watcher required background shutdown"
            );
            self.file_watch_shutdown_lifecycle = FileWatchShutdownLifecycle::Completed;
            return self.begin_final_flush_stage(FinalFlushStage::AfterFileWatcher, cx);
        };

        self.file_watch_shutdown_lifecycle = FileWatchShutdownLifecycle::InFlight { request_epoch };

        eprintln!(
            "Umark termination: stopping and joining the native file watcher on the background executor"
        );
        let shutdown_task = cx.background_executor().spawn(async move {
            catch_unwind(AssertUnwindSafe(|| shutdown_job.run())).unwrap_or_else(|_| {
                Err(String::from(
                    "the native file-watcher shutdown worker panicked",
                ))
            })
        });
        cx.spawn(async move |this, cx| {
            let result = shutdown_task.await;
            let preparation = match this.update(cx, |coordinator, cx| {
                match coordinator.record_file_watch_shutdown_completion(request_epoch, result) {
                    FileWatchShutdownCompletion::CurrentSucceeded => coordinator
                        .begin_final_flush_stage(FinalFlushStage::AfterFileWatcher, cx),
                    FileWatchShutdownCompletion::CurrentFailed(error) => {
                        coordinator.file_watch_shutdown_failed = true;
                        coordinator.fail_closed(format!(
                            "Application termination was cancelled because the native file watcher could not stop cleanly: {error}"
                        ))
                    }
                    FileWatchShutdownCompletion::StaleObserved => {
                        eprintln!(
                            "Umark termination: recorded a stale native file-watcher shutdown completion for request epoch {request_epoch} without issuing another native reply"
                        );
                        RequestPreparation::None
                    }
                    FileWatchShutdownCompletion::Ignored => {
                        eprintln!(
                            "Umark termination: ignored a duplicate or foreign native file-watcher shutdown completion for request epoch {request_epoch}"
                        );
                        RequestPreparation::None
                    }
                }
            }) {
                Ok(preparation) => preparation,
                Err(error) => RequestPreparation::NativeEffect(NativeEffect::Deny {
                    diagnostic: Some(format!(
                        "The termination coordinator was released during native file-watcher shutdown: {error}"
                    )),
                    conflict: None,
                }),
            };
            execute_request_preparation_weak(&this, preparation, cx);
        })
        .detach();
        RequestPreparation::None
    }

    fn record_file_watch_shutdown_completion(
        &mut self,
        request_epoch: u64,
        result: Result<(), String>,
    ) -> FileWatchShutdownCompletion {
        let current = self.request_epoch_is_current(request_epoch)
            && self.phase == CoordinatorPhase::StoppingFileWatcher;
        match self.file_watch_shutdown_lifecycle.clone() {
            FileWatchShutdownLifecycle::InFlight {
                request_epoch: expected,
            } if expected == request_epoch => match result {
                Ok(()) => {
                    self.file_watch_shutdown_lifecycle = FileWatchShutdownLifecycle::Completed;
                    eprintln!("Umark termination: native file watcher completed stop/join");
                    if current {
                        FileWatchShutdownCompletion::CurrentSucceeded
                    } else {
                        FileWatchShutdownCompletion::StaleObserved
                    }
                }
                Err(error) => {
                    let diagnostic = format!("native file-watcher stop/join failed: {error}");
                    self.file_watch_shutdown_lifecycle = FileWatchShutdownLifecycle::Failed {
                        request_epoch,
                        diagnostic: diagnostic.clone(),
                        late_completion: Some(Err(error.clone())),
                    };
                    if current {
                        FileWatchShutdownCompletion::CurrentFailed(error)
                    } else {
                        FileWatchShutdownCompletion::StaleObserved
                    }
                }
            },
            FileWatchShutdownLifecycle::Failed {
                request_epoch: expected,
                diagnostic,
                late_completion: None,
            } if expected == request_epoch => {
                self.file_watch_shutdown_lifecycle = FileWatchShutdownLifecycle::Failed {
                    request_epoch,
                    diagnostic,
                    late_completion: Some(result),
                };
                FileWatchShutdownCompletion::StaleObserved
            }
            FileWatchShutdownLifecycle::NotStarted
            | FileWatchShutdownLifecycle::InFlight { .. }
            | FileWatchShutdownLifecycle::Completed
            | FileWatchShutdownLifecycle::Failed { .. } => FileWatchShutdownCompletion::Ignored,
        }
    }

    fn fail_flush(&mut self, error: FinalFlushError) -> RequestPreparation {
        self.fail_closed(format!(
            "Application termination was cancelled because final state flush failed: {error}"
        ))
    }

    fn fail_closed(&mut self, diagnostic: impl Into<String>) -> RequestPreparation {
        self.fail_closed_with_conflict(diagnostic, None)
    }

    fn fail_closed_with_conflict(
        &mut self,
        diagnostic: impl Into<String>,
        conflict: Option<TerminationDocumentSummary>,
    ) -> RequestPreparation {
        let diagnostic = diagnostic.into();
        self.poison_file_watch_shutdown_after_handoff(&diagnostic);
        self.transition(CoordinatorPhase::ReplyingCancel);
        RequestPreparation::NativeEffect(NativeEffect::Deny {
            diagnostic: Some(diagnostic),
            conflict,
        })
    }

    fn poison_file_watch_shutdown_after_handoff(&mut self, diagnostic: &str) {
        let replacement = match self.file_watch_shutdown_lifecycle.clone() {
            FileWatchShutdownLifecycle::NotStarted => None,
            FileWatchShutdownLifecycle::InFlight { request_epoch } => {
                Some(FileWatchShutdownLifecycle::Failed {
                    request_epoch,
                    diagnostic: diagnostic.to_owned(),
                    late_completion: None,
                })
            }
            FileWatchShutdownLifecycle::Completed => Some(FileWatchShutdownLifecycle::Failed {
                request_epoch: self.active_request_epoch.unwrap_or(self.last_request_epoch),
                diagnostic: diagnostic.to_owned(),
                late_completion: Some(Ok(())),
            }),
            FileWatchShutdownLifecycle::Failed { .. } => None,
        };
        if let Some(replacement) = replacement {
            self.file_watch_shutdown_lifecycle = replacement;
        }
        if !matches!(
            self.file_watch_shutdown_lifecycle,
            FileWatchShutdownLifecycle::NotStarted
        ) {
            // A watcher owner has already crossed the one-way shell handoff.
            // If AppKit keeps the process alive, real-file editing must remain
            // disabled because native external-change protection cannot be
            // reconstructed safely.
            self.file_watch_shutdown_failed = true;
        }
    }

    fn on_shell_event(&mut self, event: UmarkShellEvent, cx: &mut Context<Self>) {
        if !matches!(event, UmarkShellEvent::DocumentPersistenceChanged { .. })
            || !matches!(
                self.phase,
                CoordinatorPhase::SettlingBeforeChoice
                    | CoordinatorPhase::SavingAll
                    | CoordinatorPhase::Discarding
            )
            || self.reconcile_scheduled
        {
            return;
        }

        self.reconcile_scheduled = true;
        let Some(request_epoch) = self.active_request_epoch else {
            self.reconcile_scheduled = false;
            eprintln!(
                "Umark termination: ignored persistence wake-up without an active request epoch"
            );
            return;
        };
        cx.spawn(async move |this, cx| {
            let preparation = match this.update(cx, |coordinator, cx| {
                if !coordinator.request_epoch_is_current(request_epoch) {
                    eprintln!(
                        "Umark termination: ignored reconciliation for stale request epoch {request_epoch}"
                    );
                    return RequestPreparation::None;
                }
                coordinator.reconcile(cx)
            }) {
                Ok(preparation) => preparation,
                Err(error) => RequestPreparation::NativeEffect(NativeEffect::Deny {
                    diagnostic: Some(format!(
                        "The termination coordinator was released while awaiting save state: {error}"
                    )),
                    conflict: None,
                }),
            };
            execute_request_preparation_weak(&this, preparation, cx);
        })
        .detach();
    }

    fn finish_denied(
        &mut self,
        diagnostic: Option<String>,
        conflict: Option<TerminationDocumentSummary>,
        cx: &mut Context<Self>,
    ) {
        self.reconcile_scheduled = false;
        self.active_request_epoch = None;
        let root = self.root.as_ref().and_then(WeakEntity::upgrade);
        if let Some(root) = root {
            let diagnostic_for_resume = if self.file_watch_shutdown_failed {
                self.file_watch_shutdown_failed = false;
                root.update(cx, |root, cx| {
                    root.disable_safe_termination_editing(
                        diagnostic.clone().unwrap_or_else(|| {
                            String::from(
                                "Editing was disabled because the native file watcher did not stop cleanly during a cancelled application termination.",
                            )
                        }),
                        cx,
                    );
                });
                None
            } else {
                diagnostic.clone()
            };
            self.resume_after_native_cancellation(
                &root,
                diagnostic_for_resume,
                "termination denial",
                cx,
            );
            if let Some(conflict) = conflict
                && let Some(window) = self.window
            {
                let result = window.update(cx, |_, window, cx| {
                    root.update(cx, |root, cx| {
                        root.present_deferred_conflict(conflict.id, window, cx)
                    })
                });
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => {
                        eprintln!("Umark termination: deferred conflict UI was rejected: {error}")
                    }
                    Err(error) => eprintln!(
                        "Umark termination: deferred conflict UI could not reach its window: {error}"
                    ),
                }
            }
            if let Some(window) = self.window {
                let result = window.update(cx, |_, window, cx| {
                    root.update(cx, |root, cx| {
                        root.present_next_deferred_conflict(window, cx)
                    })
                });
                match result {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => eprintln!(
                        "Umark termination: deferred conflict queue was rejected: {error}"
                    ),
                    Err(error) => eprintln!(
                        "Umark termination: deferred conflict queue could not reach its window: {error}"
                    ),
                }
            }
        } else if let Some(message) = diagnostic {
            eprintln!("Umark termination: {message}");
        }
        self.transition(CoordinatorPhase::Idle);
    }

    fn resume_after_native_cancellation(
        &self,
        root: &Entity<UmarkRoot>,
        diagnostic: Option<String>,
        operation: &'static str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(window) = self.window else {
            let window_error = format!(
                "Native {operation} could not restore the document runtime because the Umark window handle is unavailable. Editing, Autosave, and Recovery remain suspended."
            );
            eprintln!("Umark termination: {window_error}");
            root.update(cx, |root, cx| {
                if let Some(message) = diagnostic {
                    root.report_application_diagnostic(message, cx);
                }
                root.report_application_diagnostic(window_error, cx);
            });
            return false;
        };

        let root_for_window = root.clone();
        let diagnostic_for_window = diagnostic.clone();
        let result = window.update(cx, move |_, window, cx| {
            root_for_window.update(cx, |root, cx| {
                root.cancel_native_termination_review(window, cx);
                if let Some(message) = diagnostic_for_window {
                    root.report_application_diagnostic(message, cx);
                }
            });
        });
        match result {
            Ok(()) => true,
            Err(error) => {
                let window_error = format!(
                    "Native {operation} could not restore the document runtime because the Umark window rejected its update: {error}. Editing, Autosave, and Recovery remain suspended."
                );
                eprintln!("Umark termination: {window_error}");
                root.update(cx, |root, cx| {
                    if let Some(message) = diagnostic {
                        root.report_application_diagnostic(message, cx);
                    }
                    root.report_application_diagnostic(window_error, cx);
                });
                false
            }
        }
    }

    fn abort_after_handler_panic(&mut self, diagnostic: String, cx: &mut Context<Self>) {
        let should_report_diagnostic = self.reset_after_handler_panic();

        if let Some(root) = self.root.as_ref().and_then(WeakEntity::upgrade) {
            self.resume_after_native_cancellation(
                &root,
                should_report_diagnostic.then_some(diagnostic),
                "termination-handler panic recovery",
                cx,
            );
        } else if should_report_diagnostic {
            eprintln!("Umark termination: {diagnostic}");
        }
    }

    fn reset_after_handler_panic(&mut self) -> bool {
        let should_report_diagnostic = !self.handler_panic_recovery_reported;
        self.handler_panic_recovery_reported = true;
        self.reconcile_scheduled = false;
        self.active_request_epoch = None;
        self.transition(CoordinatorPhase::Idle);
        should_report_diagnostic
    }
}

fn application_handler_panicked(handler: impl FnOnce()) -> bool {
    catch_unwind(AssertUnwindSafe(handler)).is_err()
}

fn recover_after_application_handler_panic(
    coordinator: &Entity<ApplicationTerminationCoordinator>,
    cx: &mut gpui::AsyncApp,
) {
    let recovery = catch_unwind(AssertUnwindSafe(|| {
        recover_after_application_handler_panic_body(coordinator, cx)
    }));
    match recovery {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            eprintln!("Umark termination: application-handler panic recovery failed: {error}");
            // Delegate the unresolved native request to the final macOS-layer
            // panic barrier. It will make one last fail-closed cancellation
            // attempt without allowing an unwind across Objective-C.
            std::panic::resume_unwind(Box::new(error));
        }
        Err(payload) => {
            // The macOS adapter remains the final ABI barrier and will make
            // the one fail-closed native reply if recovery itself panics.
            std::panic::resume_unwind(payload);
        }
    }
}

fn recover_after_application_handler_panic_body(
    coordinator: &Entity<ApplicationTerminationCoordinator>,
    cx: &mut gpui::AsyncApp,
) -> Result<(), String> {
    let state = termination_bridge_state()
        .map_err(|error| format!("could not read native termination state: {error}"))?;
    let cancellation_confirmed = match state {
        NativeTerminationState::RequestQueued | NativeTerminationState::Reviewing => {
            reply_to_application_should_terminate(false)
                .map_err(|error| format!("native fail-closed reply was rejected: {error}"))?;
            true
        }
        NativeTerminationState::Idle => true,
        NativeTerminationState::ReplyingCancel => {
            eprintln!(
                "Umark termination: handler panicked while native cancellation was already in progress; no duplicate reply was sent"
            );
            false
        }
        NativeTerminationState::ReplyingAllow | NativeTerminationState::Terminating => {
            eprintln!(
                "Umark termination: handler panicked after native termination had begun; editing remains frozen"
            );
            false
        }
    };

    if cancellation_confirmed {
        coordinator.update(cx, |coordinator, cx| {
            coordinator.abort_after_handler_panic(
                String::from(
                    "Application termination was cancelled because its coordinator panicked. No document content was discarded; quitting can be retried.",
                ),
                cx,
            );
        });
    }
    Ok(())
}

fn execute_request_preparation(
    coordinator: &Entity<ApplicationTerminationCoordinator>,
    preparation: RequestPreparation,
    cx: &mut gpui::AsyncApp,
) {
    match preparation {
        RequestPreparation::None => {}
        RequestPreparation::ShowAlert(request) => {
            // The entity update that prepared this request has returned, so no
            // GPUI mutable entity borrow is held across AppKit's modal loop.
            let next = match present_native_termination_alert(&request) {
                Ok(choice) => coordinator.update(cx, |coordinator, cx| {
                    coordinator.accept_native_choice(choice, cx)
                }),
                Err(error) => coordinator.update(cx, |coordinator, _| {
                    coordinator.fail_closed(format!(
                        "The native termination confirmation could not be presented: {error}"
                    ))
                }),
            };
            execute_request_preparation(coordinator, next, cx);
        }
        RequestPreparation::NativeEffect(effect) => {
            execute_native_effect(&coordinator.downgrade(), effect, cx);
        }
    }
}

fn execute_request_preparation_weak(
    coordinator: &WeakEntity<ApplicationTerminationCoordinator>,
    preparation: RequestPreparation,
    cx: &mut gpui::AsyncApp,
) {
    if let Some(coordinator) = coordinator.upgrade() {
        execute_request_preparation(&coordinator, preparation, cx);
    } else if !matches!(preparation, RequestPreparation::None)
        && let Err(error) = reply_to_application_should_terminate(false)
    {
        eprintln!(
            "Umark termination: coordinator vanished and fail-closed native reply failed: {error}"
        );
    }
}

fn execute_native_effect(
    coordinator: &WeakEntity<ApplicationTerminationCoordinator>,
    effect: NativeEffect,
    cx: &mut gpui::AsyncApp,
) {
    match effect {
        NativeEffect::Allow => {
            if let Err(error) = reply_to_application_should_terminate(true) {
                eprintln!("Umark termination: native allow reply failed: {error}");
                // The bridge rejected the allow reply, so no second native
                // reply is guessed. Editors remain frozen fail-closed.
            }
        }
        NativeEffect::Deny {
            diagnostic,
            conflict,
        } => match reply_to_application_should_terminate(false) {
            Ok(()) => {
                if let Err(error) = coordinator.update(cx, |coordinator, cx| {
                    coordinator.finish_denied(diagnostic, conflict, cx);
                }) {
                    eprintln!(
                        "Umark termination: cancellation succeeded but UI restoration failed: {error}"
                    );
                }
            }
            Err(error) => {
                eprintln!("Umark termination: native cancellation reply failed: {error}");
                // Do not restore editing while AppKit may still hold an
                // unresolved Later request.
            }
        },
    }
}

fn native_alert_request(snapshot: &TerminationSnapshot) -> NativeTerminationAlertRequest {
    let dirty_document_count = snapshot
        .documents
        .iter()
        .filter(|document| document.state != TerminationDocumentState::Clean)
        .count();
    NativeTerminationAlertRequest {
        dirty_document_count,
        document_names: snapshot
            .documents
            .iter()
            .filter(|document| document.state != TerminationDocumentState::Clean)
            .take(MAX_NATIVE_ALERT_DOCUMENT_NAMES)
            .map(|document| document.title.clone())
            .collect(),
    }
}

fn plan_initial_review(documents: &[TerminationDocumentSummary]) -> InitialReviewPlan {
    if documents
        .iter()
        .any(|document| document.state == TerminationDocumentState::Saving)
    {
        InitialReviewPlan::WaitForSaves
    } else if documents
        .iter()
        .all(|document| document.state == TerminationDocumentState::Clean)
    {
        InitialReviewPlan::EnsureRecovery
    } else {
        InitialReviewPlan::ShowAlert
    }
}

fn plan_save_all(documents: &[TerminationDocumentSummary]) -> SaveAllPlan {
    for (index, document) in documents.iter().enumerate() {
        let reason = match document.state {
            TerminationDocumentState::SaveFailed => Some(BlockingDocumentState::SaveFailed),
            TerminationDocumentState::Conflict => Some(BlockingDocumentState::Conflict),
            TerminationDocumentState::DurabilityUncertain => {
                Some(BlockingDocumentState::DurabilityUncertain)
            }
            TerminationDocumentState::Clean
            | TerminationDocumentState::Dirty
            | TerminationDocumentState::Saving => None,
        };
        if let Some(reason) = reason {
            return SaveAllPlan::Deny { index, reason };
        }
    }
    if documents
        .iter()
        .any(|document| document.state == TerminationDocumentState::Saving)
    {
        return SaveAllPlan::Wait;
    }
    if let Some(index) = documents.iter().position(|document| {
        document.state == TerminationDocumentState::Dirty
            && matches!(&document.backing, TerminationDocumentBacking::File { .. })
    }) {
        return SaveAllPlan::StartSave(index);
    }
    SaveAllPlan::EnsureRecovery
}

fn plan_dont_save(documents: &[TerminationDocumentSummary]) -> bool {
    states_wait_for_inflight(documents.iter().map(|document| document.state))
}

fn states_wait_for_inflight(states: impl IntoIterator<Item = TerminationDocumentState>) -> bool {
    states
        .into_iter()
        .any(|state| state == TerminationDocumentState::Saving)
}

fn request_is_duplicate(phase: CoordinatorPhase) -> bool {
    phase != CoordinatorPhase::Idle
}

fn file_watch_shutdown_retry_diagnostic(lifecycle: &FileWatchShutdownLifecycle) -> Option<String> {
    match lifecycle {
        FileWatchShutdownLifecycle::InFlight { .. } => Some(String::from(
            "Application termination remains fail-closed because the previous native file-watcher shutdown has not completed.",
        )),
        FileWatchShutdownLifecycle::Failed { diagnostic, .. } => Some(format!(
            "Application termination remains fail-closed after a previous native file-watcher shutdown failure: {diagnostic}"
        )),
        FileWatchShutdownLifecycle::NotStarted | FileWatchShutdownLifecycle::Completed => None,
    }
}

const fn phase_uses_automatic_deadline(phase: CoordinatorPhase) -> bool {
    matches!(
        phase,
        CoordinatorPhase::SettlingBeforeChoice
            | CoordinatorPhase::SavingAll
            | CoordinatorPhase::Discarding
            | CoordinatorPhase::EnsuringRecovery
            | CoordinatorPhase::Flushing
            | CoordinatorPhase::StoppingFileWatcher
            | CoordinatorPhase::FlushingAfterFileWatcher
    )
}

const fn root_availability(ever_attached: bool, root_available: bool) -> RootAvailability {
    match (ever_attached, root_available) {
        (true, true) => RootAvailability::Ready,
        (false, _) => RootAvailability::StartupWithoutShell,
        (true, false) => RootAvailability::LostAfterAttachment,
    }
}

const fn file_watch_shutdown_root_availability(
    root_available: bool,
) -> FileWatchShutdownRootAvailability {
    if root_available {
        FileWatchShutdownRootAvailability::Reachable
    } else {
        FileWatchShutdownRootAvailability::AlreadyReleased
    }
}

const fn flush_availability(ever_attached: bool, has_persistence: bool) -> FlushAvailability {
    match (ever_attached, has_persistence) {
        (false, _) => FlushAvailability::StartupWithoutShell,
        (true, true) => FlushAvailability::Ready,
        (true, false) => FlushAvailability::AttachedWithoutPersistence,
    }
}

const fn classify_accepted_final_flush(outcome: &FinalFlushOutcome) -> AcceptedFinalFlush {
    match outcome {
        FinalFlushOutcome::Committed { .. } => AcceptedFinalFlush::Committed,
        FinalFlushOutcome::PreservedExisting { reason } => {
            AcceptedFinalFlush::PreservedExisting(*reason)
        }
    }
}

const fn blocking_state_description(state: BlockingDocumentState) -> &'static str {
    match state {
        BlockingDocumentState::SaveFailed => "still in a failed save state",
        BlockingDocumentState::Conflict => "in conflict with the file on disk",
        BlockingDocumentState::DurabilityUncertain => {
            "visible on disk but not confirmed durably synchronized"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AcceptedFinalFlush, ApplicationTerminationCoordinator, AutomaticPhaseDeadlineTicket,
        BlockingDocumentState, CoordinatorPhase, FileWatchShutdownCompletion,
        FileWatchShutdownLifecycle, FileWatchShutdownRootAvailability, FinalFlushCompletion,
        FinalFlushRetryReason, FinalFlushStage, FlushAvailability, InitialReviewPlan, NativeEffect,
        RequestPreparation, RootAvailability, SaveAllPlan, application_handler_panicked,
        blocking_state_description, classify_accepted_final_flush,
        file_watch_shutdown_retry_diagnostic, file_watch_shutdown_root_availability,
        flush_availability, phase_uses_automatic_deadline, plan_dont_save, plan_initial_review,
        plan_save_all, request_is_duplicate, root_availability,
    };
    use crate::app_model::ApplicationStateWriteCoordinator;
    use crate::persistence::{FinalFlushError, FinalFlushOutcome, FinalFlushPreservationReason};
    use std::path::PathBuf;
    use umark_ui::DocumentSessionId;
    use umark_ui::shell::{
        TerminationDocumentBacking, TerminationDocumentState, TerminationDocumentSummary,
        TerminationSnapshot,
    };

    fn document(index: u64, state: TerminationDocumentState) -> TerminationDocumentSummary {
        let id = DocumentSessionId::try_new(index)
            .unwrap_or_else(|error| panic!("test session identity must be valid: {error}"));
        TerminationDocumentSummary {
            id,
            title: format!("file-{index}.md"),
            backing: TerminationDocumentBacking::File {
                path: PathBuf::from(format!("/tmp/file-{index}.md")),
            },
            state,
        }
    }

    fn untitled_document(
        index: u64,
        state: TerminationDocumentState,
    ) -> TerminationDocumentSummary {
        let id = DocumentSessionId::try_new(index)
            .unwrap_or_else(|error| panic!("test session identity must be valid: {error}"));
        TerminationDocumentSummary {
            id,
            title: format!("Untitled {index}"),
            backing: TerminationDocumentBacking::Untitled,
            state,
        }
    }

    fn documents(states: &[TerminationDocumentState]) -> Vec<TerminationDocumentSummary> {
        states
            .iter()
            .copied()
            .enumerate()
            .map(|(index, state)| document(index as u64 + 1, state))
            .collect()
    }

    #[test]
    fn clean_request_proceeds_to_recovery_durability_check() {
        assert_eq!(
            plan_save_all(&documents(&[
                TerminationDocumentState::Clean,
                TerminationDocumentState::Clean,
            ])),
            SaveAllPlan::EnsureRecovery
        );
    }

    #[test]
    fn one_dirty_document_starts_exactly_that_save() {
        assert_eq!(
            plan_save_all(&documents(&[
                TerminationDocumentState::Clean,
                TerminationDocumentState::Dirty,
            ])),
            SaveAllPlan::StartSave(1)
        );
    }

    #[test]
    fn multiple_dirty_documents_are_saved_in_tab_order() {
        assert_eq!(
            plan_save_all(&documents(&[
                TerminationDocumentState::Dirty,
                TerminationDocumentState::Dirty,
            ])),
            SaveAllPlan::StartSave(0)
        );
    }

    #[test]
    fn dirty_untitled_document_proceeds_to_recovery_without_a_fake_file_save() {
        assert_eq!(
            plan_save_all(&[untitled_document(1, TerminationDocumentState::Dirty)]),
            SaveAllPlan::EnsureRecovery
        );
    }

    #[test]
    fn save_all_skips_untitled_and_starts_the_next_path_backed_save() {
        assert_eq!(
            plan_save_all(&[
                untitled_document(1, TerminationDocumentState::Dirty),
                document(2, TerminationDocumentState::Dirty),
            ]),
            SaveAllPlan::StartSave(1)
        );
    }

    #[test]
    fn inflight_save_waits_for_an_authoritative_event() {
        assert_eq!(
            plan_save_all(&documents(&[
                TerminationDocumentState::Dirty,
                TerminationDocumentState::Saving,
            ])),
            SaveAllPlan::Wait
        );
    }

    #[test]
    fn failed_save_denies_without_skipping_the_document() {
        assert_eq!(
            plan_save_all(&documents(&[
                TerminationDocumentState::Clean,
                TerminationDocumentState::SaveFailed,
                TerminationDocumentState::Dirty,
            ])),
            SaveAllPlan::Deny {
                index: 1,
                reason: BlockingDocumentState::SaveFailed,
            }
        );
    }

    #[test]
    fn conflict_denies_before_a_later_save_can_start() {
        assert_eq!(
            plan_save_all(&documents(&[
                TerminationDocumentState::Conflict,
                TerminationDocumentState::Dirty,
            ])),
            SaveAllPlan::Deny {
                index: 0,
                reason: BlockingDocumentState::Conflict,
            }
        );
    }

    #[test]
    fn durability_uncertain_is_not_silently_treated_as_clean() {
        assert_eq!(
            plan_save_all(&documents(&[TerminationDocumentState::DurabilityUncertain])),
            SaveAllPlan::Deny {
                index: 0,
                reason: BlockingDocumentState::DurabilityUncertain,
            }
        );
    }

    #[test]
    fn newer_dirty_state_after_a_save_starts_another_exact_save() {
        assert_eq!(
            plan_save_all(&documents(&[TerminationDocumentState::Dirty])),
            SaveAllPlan::StartSave(0)
        );
    }

    #[test]
    fn dont_save_waits_for_inflight_work_but_not_failed_or_dirty_state() {
        assert!(!plan_dont_save(&documents(&[
            TerminationDocumentState::Dirty,
            TerminationDocumentState::SaveFailed,
            TerminationDocumentState::Conflict,
        ])));
        assert!(plan_dont_save(&documents(&[
            TerminationDocumentState::Dirty,
            TerminationDocumentState::Saving,
        ])));
    }

    #[test]
    fn preexisting_saves_settle_before_the_native_choice_is_shown() {
        assert_eq!(
            plan_initial_review(&documents(&[
                TerminationDocumentState::Dirty,
                TerminationDocumentState::Saving,
            ])),
            InitialReviewPlan::WaitForSaves
        );
        assert_eq!(
            plan_initial_review(&documents(&[
                TerminationDocumentState::Dirty,
                TerminationDocumentState::Clean,
            ])),
            InitialReviewPlan::ShowAlert
        );
        assert_eq!(
            plan_initial_review(&documents(&[TerminationDocumentState::Clean])),
            InitialReviewPlan::EnsureRecovery
        );
    }

    #[test]
    fn cancel_returns_the_coordinator_to_idle_for_a_later_request() {
        assert!(!request_is_duplicate(CoordinatorPhase::Idle));
    }

    #[test]
    fn handler_panic_after_review_restores_idle_and_rejects_old_async_epoch() {
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = 1;
        coordinator.active_request_epoch = Some(1);
        coordinator.phase = CoordinatorPhase::AwaitingChoice;
        coordinator.reconcile_scheduled = true;
        assert!(application_handler_panicked(|| {
            panic!("intentional panic after the editor freeze")
        }));
        assert!(coordinator.reset_after_handler_panic());
        assert_eq!(coordinator.phase, CoordinatorPhase::Idle);
        assert_eq!(coordinator.active_request_epoch, None);
        assert!(!coordinator.reconcile_scheduled);
        assert!(!coordinator.request_epoch_is_current(1));
        assert!(!coordinator.reset_after_handler_panic());

        let next_epoch = coordinator
            .start_request_epoch()
            .unwrap_or_else(|| panic!("subsequent request epoch should be available"));
        assert_eq!(next_epoch, 2);
        assert!(coordinator.request_epoch_is_current(2));
        assert!(!coordinator.request_epoch_is_current(1));
    }

    #[test]
    fn request_epoch_exhaustion_never_wraps_or_reuses_an_old_identity() {
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = u64::MAX;

        assert_eq!(coordinator.start_request_epoch(), None);
        assert_eq!(coordinator.last_request_epoch, u64::MAX);
        assert_eq!(coordinator.active_request_epoch, None);
    }

    #[test]
    fn repeated_request_does_not_change_an_active_phase() {
        for phase in [
            CoordinatorPhase::AwaitingChoice,
            CoordinatorPhase::SettlingBeforeChoice,
            CoordinatorPhase::SavingAll,
            CoordinatorPhase::Discarding,
            CoordinatorPhase::EnsuringRecovery,
            CoordinatorPhase::Flushing,
            CoordinatorPhase::StoppingFileWatcher,
            CoordinatorPhase::FlushingAfterFileWatcher,
            CoordinatorPhase::ReplyingAllow,
            CoordinatorPhase::ReplyingCancel,
        ] {
            assert!(request_is_duplicate(phase));
        }
    }

    #[test]
    fn automatic_deadline_covers_every_noninteractive_wait_phase() {
        for phase in [
            CoordinatorPhase::SettlingBeforeChoice,
            CoordinatorPhase::SavingAll,
            CoordinatorPhase::Discarding,
            CoordinatorPhase::EnsuringRecovery,
            CoordinatorPhase::Flushing,
            CoordinatorPhase::StoppingFileWatcher,
            CoordinatorPhase::FlushingAfterFileWatcher,
        ] {
            assert!(phase_uses_automatic_deadline(phase));
        }
        for phase in [
            CoordinatorPhase::Idle,
            CoordinatorPhase::AwaitingChoice,
            CoordinatorPhase::ReplyingAllow,
            CoordinatorPhase::ReplyingCancel,
        ] {
            assert!(!phase_uses_automatic_deadline(phase));
        }
    }

    #[test]
    fn current_automatic_deadline_denies_exactly_once() {
        let ticket = AutomaticPhaseDeadlineTicket {
            request_epoch: 7,
            generation: 3,
        };
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = ticket.request_epoch;
        coordinator.active_request_epoch = Some(ticket.request_epoch);
        coordinator.last_deadline_generation = ticket.generation;
        coordinator.active_automatic_phase_deadline = Some(ticket);
        coordinator.phase = CoordinatorPhase::EnsuringRecovery;
        coordinator.reconcile_scheduled = true;

        let first = coordinator.handle_automatic_phase_timeout(ticket);

        assert_eq!(coordinator.phase, CoordinatorPhase::ReplyingCancel);
        assert!(!coordinator.file_watch_shutdown_failed);
        assert_eq!(coordinator.active_automatic_phase_deadline, None);
        assert!(!coordinator.reconcile_scheduled);
        assert!(matches!(
            first,
            RequestPreparation::NativeEffect(NativeEffect::Deny {
                diagnostic: Some(_),
                conflict: None,
            })
        ));

        let duplicate = coordinator.handle_automatic_phase_timeout(ticket);
        assert!(matches!(duplicate, RequestPreparation::None));
        assert_eq!(coordinator.phase, CoordinatorPhase::ReplyingCancel);
    }

    #[test]
    fn watcher_shutdown_timeout_cancels_and_keeps_real_file_editing_fail_closed() {
        let ticket = AutomaticPhaseDeadlineTicket {
            request_epoch: 8,
            generation: 4,
        };
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = ticket.request_epoch;
        coordinator.active_request_epoch = Some(ticket.request_epoch);
        coordinator.last_deadline_generation = ticket.generation;
        coordinator.active_automatic_phase_deadline = Some(ticket);
        coordinator.phase = CoordinatorPhase::StoppingFileWatcher;

        let preparation = coordinator.handle_automatic_phase_timeout(ticket);

        assert_eq!(coordinator.phase, CoordinatorPhase::ReplyingCancel);
        assert!(coordinator.file_watch_shutdown_failed);
        assert!(matches!(
            preparation,
            RequestPreparation::NativeEffect(NativeEffect::Deny {
                diagnostic: Some(message),
                conflict: None,
            }) if message.contains("StoppingFileWatcher")
        ));
    }

    #[test]
    fn stale_timeout_cannot_cancel_a_newer_native_request() {
        let stale = AutomaticPhaseDeadlineTicket {
            request_epoch: 1,
            generation: 1,
        };
        let current = AutomaticPhaseDeadlineTicket {
            request_epoch: 2,
            generation: 2,
        };
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = current.request_epoch;
        coordinator.active_request_epoch = Some(current.request_epoch);
        coordinator.last_deadline_generation = current.generation;
        coordinator.active_automatic_phase_deadline = Some(current);
        coordinator.phase = CoordinatorPhase::SavingAll;

        let preparation = coordinator.handle_automatic_phase_timeout(stale);

        assert!(matches!(preparation, RequestPreparation::None));
        assert_eq!(coordinator.phase, CoordinatorPhase::SavingAll);
        assert_eq!(
            coordinator.active_request_epoch,
            Some(current.request_epoch)
        );
        assert_eq!(coordinator.active_automatic_phase_deadline, Some(current));
    }

    #[test]
    fn stale_prechoice_timeout_cannot_cancel_the_postchoice_segment() {
        let prechoice = AutomaticPhaseDeadlineTicket {
            request_epoch: 9,
            generation: 4,
        };
        let postchoice = AutomaticPhaseDeadlineTicket {
            request_epoch: 9,
            generation: 5,
        };
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = prechoice.request_epoch;
        coordinator.active_request_epoch = Some(prechoice.request_epoch);
        coordinator.last_deadline_generation = prechoice.generation;
        coordinator.active_automatic_phase_deadline = Some(prechoice);
        coordinator.phase = CoordinatorPhase::SettlingBeforeChoice;

        coordinator.transition(CoordinatorPhase::AwaitingChoice);

        assert_eq!(coordinator.active_automatic_phase_deadline, None);
        coordinator.last_deadline_generation = postchoice.generation;
        coordinator.active_automatic_phase_deadline = Some(postchoice);
        coordinator.transition(CoordinatorPhase::SavingAll);
        assert!(matches!(
            coordinator.handle_automatic_phase_timeout(prechoice),
            RequestPreparation::None
        ));
        assert_eq!(coordinator.phase, CoordinatorPhase::SavingAll);
        assert_eq!(
            coordinator.active_automatic_phase_deadline,
            Some(postchoice)
        );
    }

    #[test]
    fn root_loss_is_classified_as_fail_closed() {
        assert_eq!(
            root_availability(true, false),
            RootAvailability::LostAfterAttachment
        );
    }

    #[test]
    fn startup_without_a_shell_is_the_only_known_clean_rootless_case() {
        assert_eq!(
            root_availability(false, false),
            RootAvailability::StartupWithoutShell
        );
        assert_eq!(root_availability(true, true), RootAvailability::Ready);
    }

    #[test]
    fn released_shell_has_no_reachable_watcher_to_join_during_final_shutdown() {
        assert_eq!(
            file_watch_shutdown_root_availability(false),
            FileWatchShutdownRootAvailability::AlreadyReleased
        );
        assert_eq!(
            file_watch_shutdown_root_availability(true),
            FileWatchShutdownRootAvailability::Reachable
        );
    }

    #[test]
    fn attached_shell_without_persistence_fails_closed() {
        assert_eq!(
            flush_availability(true, false),
            FlushAvailability::AttachedWithoutPersistence
        );
        assert_eq!(flush_availability(true, true), FlushAvailability::Ready);
        assert_eq!(
            flush_availability(false, false),
            FlushAvailability::StartupWithoutShell
        );
    }

    #[test]
    fn preservation_outcome_is_an_explicit_safe_final_flush_policy() {
        let outcome = FinalFlushOutcome::PreservedExisting {
            reason: FinalFlushPreservationReason::RestoreReadInProgress,
        };

        assert_eq!(
            classify_accepted_final_flush(&outcome),
            AcceptedFinalFlush::PreservedExisting(
                FinalFlushPreservationReason::RestoreReadInProgress
            )
        );
    }

    #[test]
    fn final_flush_failure_produces_a_deny_effect() {
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.phase = CoordinatorPhase::Flushing;
        let preparation = coordinator.fail_flush(FinalFlushError::SnapshotSerialization(
            anyhow::anyhow!("intentional test failure"),
        ));

        assert_eq!(coordinator.phase, CoordinatorPhase::ReplyingCancel);
        assert!(matches!(
            preparation,
            RequestPreparation::NativeEffect(NativeEffect::Deny {
                diagnostic: Some(_),
                conflict: None,
            })
        ));
    }

    #[test]
    fn stale_final_flush_retries_latest_generation_then_starts_watcher_shutdown() {
        let path = PathBuf::from("state.json");
        let mut writer = ApplicationStateWriteCoordinator::new(path.clone());
        let stale = writer
            .prepare(b"stale snapshot".to_vec())
            .unwrap_or_else(|error| panic!("stale test generation should prepare: {error}"));
        let latest = writer
            .prepare(b"latest snapshot".to_vec())
            .unwrap_or_else(|error| panic!("latest test generation should prepare: {error}"));
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.phase = CoordinatorPhase::Flushing;

        let first = coordinator.handle_final_flush_completion(
            FinalFlushStage::BeforeFileWatcher,
            Err(FinalFlushError::Stale {
                generation: stale.generation(),
                latest: latest.generation(),
            }),
            true,
        );

        assert!(matches!(
            first,
            FinalFlushCompletion::RetryLatest(
                FinalFlushRetryReason::WorkerRejectedStale { generation, latest: newest }
            ) if generation == stale.generation() && newest == latest.generation()
        ));
        assert_eq!(coordinator.phase, CoordinatorPhase::Flushing);

        let second = coordinator.handle_final_flush_completion(
            FinalFlushStage::BeforeFileWatcher,
            Ok(FinalFlushOutcome::Committed {
                generation: latest.generation(),
                path,
            }),
            true,
        );

        assert!(matches!(
            second,
            FinalFlushCompletion::BeginFileWatchShutdown
        ));
        assert_eq!(coordinator.phase, CoordinatorPhase::Flushing);
    }

    #[test]
    fn superseded_committed_generation_cannot_allow_until_latest_snapshot_finishes() {
        let path = PathBuf::from("state.json");
        let mut writer = ApplicationStateWriteCoordinator::new(path.clone());
        let old = writer
            .prepare(b"old snapshot".to_vec())
            .unwrap_or_else(|error| panic!("old test generation should prepare: {error}"));
        let latest = writer
            .prepare(b"latest snapshot".to_vec())
            .unwrap_or_else(|error| panic!("latest test generation should prepare: {error}"));
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.phase = CoordinatorPhase::Flushing;

        for _ in 0..2 {
            let completion = coordinator.handle_final_flush_completion(
                FinalFlushStage::BeforeFileWatcher,
                Ok(FinalFlushOutcome::Committed {
                    generation: old.generation(),
                    path: path.clone(),
                }),
                false,
            );
            assert!(matches!(
                completion,
                FinalFlushCompletion::RetryLatest(FinalFlushRetryReason::AcceptedOutcomeSuperseded)
            ));
            assert_eq!(coordinator.phase, CoordinatorPhase::Flushing);
        }

        let completion = coordinator.handle_final_flush_completion(
            FinalFlushStage::BeforeFileWatcher,
            Ok(FinalFlushOutcome::Committed {
                generation: latest.generation(),
                path,
            }),
            true,
        );
        assert!(matches!(
            completion,
            FinalFlushCompletion::BeginFileWatchShutdown
        ));
        assert_eq!(coordinator.phase, CoordinatorPhase::Flushing);
    }

    #[test]
    fn watcher_shutdown_success_requires_a_second_current_flush_before_native_allow() {
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = 7;
        coordinator.active_request_epoch = Some(7);
        coordinator.phase = CoordinatorPhase::StoppingFileWatcher;
        coordinator.file_watch_shutdown_lifecycle =
            FileWatchShutdownLifecycle::InFlight { request_epoch: 7 };

        let completion = coordinator.record_file_watch_shutdown_completion(7, Ok(()));

        assert_eq!(completion, FileWatchShutdownCompletion::CurrentSucceeded);
        assert_eq!(coordinator.phase, CoordinatorPhase::StoppingFileWatcher);
        assert_eq!(
            coordinator.file_watch_shutdown_lifecycle,
            FileWatchShutdownLifecycle::Completed
        );
        assert!(!coordinator.file_watch_shutdown_failed);

        let path = PathBuf::from("state.json");
        let mut writer = ApplicationStateWriteCoordinator::new(path.clone());
        let latest = writer
            .prepare(b"post-watcher snapshot".to_vec())
            .unwrap_or_else(|error| panic!("post-watcher generation should prepare: {error}"));
        let flush = coordinator.handle_final_flush_completion(
            FinalFlushStage::AfterFileWatcher,
            Ok(FinalFlushOutcome::Committed {
                generation: latest.generation(),
                path,
            }),
            true,
        );
        assert!(matches!(flush, FinalFlushCompletion::Allow));
    }

    #[test]
    fn watcher_shutdown_failure_is_terminal_and_blocks_later_quit() {
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = 11;
        coordinator.active_request_epoch = Some(11);
        coordinator.phase = CoordinatorPhase::StoppingFileWatcher;
        coordinator.file_watch_shutdown_lifecycle =
            FileWatchShutdownLifecycle::InFlight { request_epoch: 11 };

        let completion = coordinator.record_file_watch_shutdown_completion(
            11,
            Err(String::from("intentional stop failure")),
        );

        assert!(matches!(
            completion,
            FileWatchShutdownCompletion::CurrentFailed(message)
                if message.contains("intentional stop failure")
        ));
        assert!(matches!(
            coordinator.file_watch_shutdown_lifecycle,
            FileWatchShutdownLifecycle::Failed { .. }
        ));
        assert!(
            file_watch_shutdown_retry_diagnostic(&coordinator.file_watch_shutdown_lifecycle)
                .is_some_and(|message| message.contains("intentional stop failure"))
        );
    }

    #[test]
    fn watcher_shutdown_timeout_stays_failed_after_a_late_success_without_second_reply() {
        let ticket = AutomaticPhaseDeadlineTicket {
            request_epoch: 19,
            generation: 5,
        };
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = ticket.request_epoch;
        coordinator.active_request_epoch = Some(ticket.request_epoch);
        coordinator.last_deadline_generation = ticket.generation;
        coordinator.active_automatic_phase_deadline = Some(ticket);
        coordinator.phase = CoordinatorPhase::StoppingFileWatcher;
        coordinator.file_watch_shutdown_lifecycle = FileWatchShutdownLifecycle::InFlight {
            request_epoch: ticket.request_epoch,
        };

        let timeout = coordinator.handle_automatic_phase_timeout(ticket);
        assert!(matches!(
            timeout,
            RequestPreparation::NativeEffect(NativeEffect::Deny { .. })
        ));
        assert!(matches!(
            coordinator.file_watch_shutdown_lifecycle,
            FileWatchShutdownLifecycle::Failed {
                request_epoch: 19,
                late_completion: None,
                ..
            }
        ));

        coordinator.active_request_epoch = None;
        coordinator.phase = CoordinatorPhase::Idle;
        assert_eq!(
            coordinator.record_file_watch_shutdown_completion(19, Ok(())),
            FileWatchShutdownCompletion::StaleObserved
        );
        assert!(matches!(
            coordinator.file_watch_shutdown_lifecycle,
            FileWatchShutdownLifecycle::Failed {
                request_epoch: 19,
                late_completion: Some(Ok(())),
                ..
            }
        ));
        assert!(
            file_watch_shutdown_retry_diagnostic(&coordinator.file_watch_shutdown_lifecycle)
                .is_some()
        );
    }

    #[test]
    fn failure_before_watcher_handoff_does_not_poison_a_cancelled_request() {
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = 23;
        coordinator.active_request_epoch = Some(23);
        coordinator.phase = CoordinatorPhase::Flushing;

        let preparation = coordinator.fail_flush(FinalFlushError::SnapshotSerialization(
            anyhow::anyhow!("intentional pre-handoff failure"),
        ));

        assert!(matches!(
            preparation,
            RequestPreparation::NativeEffect(NativeEffect::Deny { .. })
        ));
        assert_eq!(
            coordinator.file_watch_shutdown_lifecycle,
            FileWatchShutdownLifecycle::NotStarted
        );
        assert!(!coordinator.file_watch_shutdown_failed);
    }

    #[test]
    fn post_watcher_flush_cannot_allow_without_completed_barrier() {
        let path = PathBuf::from("state.json");
        let mut writer = ApplicationStateWriteCoordinator::new(path.clone());
        let latest = writer
            .prepare(b"post-watcher snapshot".to_vec())
            .unwrap_or_else(|error| panic!("post-watcher generation should prepare: {error}"));
        let mut coordinator = ApplicationTerminationCoordinator::new();
        coordinator.last_request_epoch = 29;
        coordinator.active_request_epoch = Some(29);
        coordinator.phase = CoordinatorPhase::FlushingAfterFileWatcher;

        let completion = coordinator.handle_final_flush_completion(
            FinalFlushStage::AfterFileWatcher,
            Ok(FinalFlushOutcome::Committed {
                generation: latest.generation(),
                path,
            }),
            true,
        );

        assert!(matches!(
            completion,
            FinalFlushCompletion::Prepared(RequestPreparation::NativeEffect(
                NativeEffect::Deny { .. }
            ))
        ));
        assert_eq!(coordinator.phase, CoordinatorPhase::ReplyingCancel);
    }

    #[test]
    fn native_alert_counts_every_non_clean_document() {
        let snapshot = TerminationSnapshot {
            documents: documents(&[
                TerminationDocumentState::Clean,
                TerminationDocumentState::Dirty,
                TerminationDocumentState::Conflict,
            ]),
            loading_session_count: 0,
            failed_session_count: 0,
            local_close_interaction_active: false,
        };
        let request = super::native_alert_request(&snapshot);
        assert_eq!(request.dirty_document_count, 2);
        assert_eq!(request.document_names, ["file-2.md", "file-3.md"]);
    }

    #[test]
    fn conflict_reason_is_user_visible_and_specific() {
        assert_eq!(
            blocking_state_description(BlockingDocumentState::Conflict),
            "in conflict with the file on disk"
        );
    }
}
