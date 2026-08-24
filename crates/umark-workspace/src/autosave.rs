//! Executor-neutral autosave intent generation and stale-timer arbitration.

use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;
use umark_document::DocumentRevision;

use crate::DocumentSessionId;

/// Default delay between a committed edit and an autosave intent.
pub const DEFAULT_AUTOSAVE_DELAY_MS: u64 = 800;
/// Smallest supported autosave delay.
pub const MIN_AUTOSAVE_DELAY_MS: u64 = 200;
/// Largest supported autosave delay.
pub const MAX_AUTOSAVE_DELAY_MS: u64 = 5_000;

static NEXT_AUTOSAVE_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

/// Persistable autosave preferences with a checked delay.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct AutosavePreferences {
    /// Whether background autosave intents are enabled.
    pub enabled: bool,
    /// Delay after the latest committed edit, in milliseconds.
    pub delay_ms: u64,
}

impl AutosavePreferences {
    /// Creates validated autosave preferences.
    ///
    /// # Errors
    ///
    /// Returns [`AutosaveError::DelayOutOfRange`] when `delay_ms` falls outside
    /// [`MIN_AUTOSAVE_DELAY_MS`] through [`MAX_AUTOSAVE_DELAY_MS`].
    pub const fn try_new(enabled: bool, delay_ms: u64) -> Result<Self, AutosaveError> {
        if delay_ms < MIN_AUTOSAVE_DELAY_MS || delay_ms > MAX_AUTOSAVE_DELAY_MS {
            return Err(AutosaveError::DelayOutOfRange {
                actual: delay_ms,
                minimum: MIN_AUTOSAVE_DELAY_MS,
                maximum: MAX_AUTOSAVE_DELAY_MS,
            });
        }
        Ok(Self { enabled, delay_ms })
    }

    /// Validates preferences assembled through their public DTO fields.
    ///
    /// # Errors
    ///
    /// Returns [`AutosaveError::DelayOutOfRange`] for an unsupported delay.
    pub const fn validate(self) -> Result<Self, AutosaveError> {
        Self::try_new(self.enabled, self.delay_ms)
    }
}

impl Default for AutosavePreferences {
    fn default() -> Self {
        Self {
            enabled: true,
            delay_ms: DEFAULT_AUTOSAVE_DELAY_MS,
        }
    }
}

impl<'de> Deserialize<'de> for AutosavePreferences {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct RawAutosavePreferences {
            enabled: bool,
            delay_ms: u64,
        }

        let raw = RawAutosavePreferences::deserialize(deserializer)?;
        Self::try_new(raw.enabled, raw.delay_ms).map_err(de::Error::custom)
    }
}

/// Checked process-local autosave intent generation.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AutosaveGeneration(u64);

impl AutosaveGeneration {
    /// Returns the process-local generation value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Why an autosave intent should be evaluated.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AutosaveTrigger {
    /// The committed-edit debounce interval elapsed.
    DebouncedEdit,
    /// The user activated another tab.
    TabSwitch,
    /// The application window lost focus.
    WindowBlur,
}

/// Opaque identity for one autosave timer or immediate intent.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AutosaveTicket {
    coordinator_id: u64,
    session_id: DocumentSessionId,
    generation: AutosaveGeneration,
    revision: DocumentRevision,
}

impl AutosaveTicket {
    /// Returns the document session that created the intent.
    #[must_use]
    pub const fn session_id(&self) -> DocumentSessionId {
        self.session_id
    }

    /// Returns the checked intent generation.
    #[must_use]
    pub const fn generation(&self) -> AutosaveGeneration {
        self.generation
    }

    /// Returns the committed document revision captured by the intent.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }
}

/// A timer-independent autosave intent for the caller's executor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutosaveIntent {
    ticket: AutosaveTicket,
    trigger: AutosaveTrigger,
    delay_ms: u64,
}

impl AutosaveIntent {
    /// Returns the arbitration ticket to validate when the intent fires.
    #[must_use]
    pub const fn ticket(&self) -> &AutosaveTicket {
        &self.ticket
    }

    /// Returns why this intent was created.
    #[must_use]
    pub const fn trigger(&self) -> AutosaveTrigger {
        self.trigger
    }

    /// Returns the delay the caller should apply before validation.
    ///
    /// Immediate intents return zero.
    #[must_use]
    pub const fn delay_ms(&self) -> u64 {
        self.delay_ms
    }

    /// Reports whether this intent should be evaluated without a timer delay.
    #[must_use]
    pub const fn is_immediate(&self) -> bool {
        self.delay_ms == 0
    }
}

/// Result of requesting an autosave intent.
#[must_use]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AutosavePreparation {
    /// Autosave is disabled, so the caller must not install a timer.
    Disabled,
    /// The caller should schedule or immediately evaluate this intent.
    Scheduled(AutosaveIntent),
}

impl AutosavePreparation {
    /// Returns the intent when autosave is enabled.
    #[must_use]
    pub fn into_intent(self) -> Option<AutosaveIntent> {
        match self {
            Self::Disabled => None,
            Self::Scheduled(intent) => Some(intent),
        }
    }
}

/// Classification returned when an autosave timer or immediate intent fires.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutosaveAcceptance {
    /// This is the unique latest intent for the current document revision.
    Accepted {
        /// Trigger carried by the accepted intent.
        trigger: AutosaveTrigger,
        /// Exact committed revision the caller may now attempt to save.
        revision: DocumentRevision,
    },
    /// Preferences disabled autosave after the intent was created.
    Disabled,
    /// A newer autosave intent superseded this one.
    StaleGeneration,
    /// The document changed without this timer being replaced.
    StaleRevision,
    /// The ticket belongs to another session or coordinator.
    ForeignCoordinator,
    /// The exact ticket has already been accepted.
    Duplicate,
    /// The owning session has closed.
    Closed,
}

/// Checked autosave configuration or coordinator failure.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum AutosaveError {
    /// A persisted or programmatic delay is outside the supported range.
    #[error("autosave delay {actual}ms is outside the supported range {minimum}ms..={maximum}ms")]
    DelayOutOfRange {
        /// Rejected delay.
        actual: u64,
        /// Smallest supported delay.
        minimum: u64,
        /// Largest supported delay.
        maximum: u64,
    },
    /// The process-local coordinator identity counter cannot advance safely.
    #[error("autosave coordinator identity space is exhausted")]
    CoordinatorIdentityExhausted,
    /// A session-local generation cannot advance without wrapping.
    #[error("autosave generation is exhausted for document session {session_id:?} at {current}")]
    GenerationExhausted {
        /// Session whose generation was exhausted.
        session_id: DocumentSessionId,
        /// Last allocated generation.
        current: u64,
    },
    /// The coordinator has been closed permanently.
    #[error("autosave coordinator for document session {session_id:?} is closed")]
    Closed {
        /// Closed session.
        session_id: DocumentSessionId,
    },
}

/// Executor-neutral latest-intent coordinator for one document session.
///
/// The coordinator owns no timer or document. A caller schedules the returned
/// intent, then validates its ticket against the live document revision before
/// capturing a save snapshot. Creating a newer intent makes every older timer
/// stale without cancellation races.
#[derive(Debug)]
pub struct AutosaveCoordinator {
    coordinator_id: u64,
    session_id: DocumentSessionId,
    preferences: AutosavePreferences,
    generation: u64,
    latest: Option<(AutosaveTicket, AutosaveTrigger)>,
    last_accepted: Option<AutosaveTicket>,
    closed: bool,
}

impl AutosaveCoordinator {
    /// Creates a coordinator with validated preferences.
    ///
    /// # Errors
    ///
    /// Returns a delay or checked identity allocation error.
    pub fn new(
        session_id: DocumentSessionId,
        preferences: AutosavePreferences,
    ) -> Result<Self, AutosaveError> {
        let preferences = preferences.validate()?;
        let coordinator_id = NEXT_AUTOSAVE_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| AutosaveError::CoordinatorIdentityExhausted)?;
        Ok(Self {
            coordinator_id,
            session_id,
            preferences,
            generation: 0,
            latest: None,
            last_accepted: None,
            closed: false,
        })
    }

    /// Replaces preferences and invalidates any outstanding timer.
    ///
    /// # Errors
    ///
    /// Returns a delay error without changing current preferences.
    pub fn set_preferences(
        &mut self,
        preferences: AutosavePreferences,
    ) -> Result<(), AutosaveError> {
        let preferences = preferences.validate()?;
        self.preferences = preferences;
        self.latest = None;
        Ok(())
    }

    /// Returns current validated preferences.
    #[must_use]
    pub const fn preferences(&self) -> AutosavePreferences {
        self.preferences
    }

    /// Creates a delayed latest-edit intent, replacing every older timer.
    ///
    /// # Errors
    ///
    /// Returns a checked generation error after close or exhaustion.
    pub fn prepare_debounced(
        &mut self,
        revision: DocumentRevision,
    ) -> Result<AutosavePreparation, AutosaveError> {
        self.prepare(
            revision,
            AutosaveTrigger::DebouncedEdit,
            self.preferences.delay_ms,
        )
    }

    /// Creates an immediate intent for a tab switch or window blur.
    ///
    /// # Errors
    ///
    /// Returns a checked generation error after close or exhaustion.
    pub fn prepare_immediate(
        &mut self,
        revision: DocumentRevision,
        trigger: AutosaveTrigger,
    ) -> Result<AutosavePreparation, AutosaveError> {
        self.prepare(revision, trigger, 0)
    }

    /// Accepts only the latest ticket when its captured revision is still live.
    pub fn accept(
        &mut self,
        ticket: &AutosaveTicket,
        current_revision: DocumentRevision,
    ) -> AutosaveAcceptance {
        if self.closed {
            return AutosaveAcceptance::Closed;
        }
        if ticket.coordinator_id != self.coordinator_id || ticket.session_id != self.session_id {
            return AutosaveAcceptance::ForeignCoordinator;
        }
        if self
            .last_accepted
            .as_ref()
            .is_some_and(|accepted| accepted == ticket)
        {
            return AutosaveAcceptance::Duplicate;
        }
        let Some((latest, trigger)) = self.latest.as_ref() else {
            return if self.preferences.enabled {
                AutosaveAcceptance::StaleGeneration
            } else {
                AutosaveAcceptance::Disabled
            };
        };
        if latest != ticket {
            return AutosaveAcceptance::StaleGeneration;
        }
        if !self.preferences.enabled {
            self.latest = None;
            return AutosaveAcceptance::Disabled;
        }
        let trigger = *trigger;
        self.latest = None;
        self.last_accepted = Some(ticket.clone());
        if ticket.revision != current_revision {
            return AutosaveAcceptance::StaleRevision;
        }
        AutosaveAcceptance::Accepted {
            trigger,
            revision: ticket.revision,
        }
    }

    /// Permanently closes the coordinator and invalidates outstanding timers.
    pub fn close(&mut self) {
        self.closed = true;
        self.latest = None;
    }

    /// Reports whether one timer or immediate intent remains current.
    #[must_use]
    pub const fn has_pending_intent(&self) -> bool {
        self.latest.is_some()
    }

    /// Reports whether this coordinator rejects future work.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    fn prepare(
        &mut self,
        revision: DocumentRevision,
        trigger: AutosaveTrigger,
        delay_ms: u64,
    ) -> Result<AutosavePreparation, AutosaveError> {
        if self.closed {
            return Err(AutosaveError::Closed {
                session_id: self.session_id,
            });
        }
        if !self.preferences.enabled {
            self.latest = None;
            return Ok(AutosavePreparation::Disabled);
        }
        let generation = self.next_generation()?;
        let ticket = AutosaveTicket {
            coordinator_id: self.coordinator_id,
            session_id: self.session_id,
            generation,
            revision,
        };
        self.latest = Some((ticket.clone(), trigger));
        Ok(AutosavePreparation::Scheduled(AutosaveIntent {
            ticket,
            trigger,
            delay_ms,
        }))
    }

    fn next_generation(&mut self) -> Result<AutosaveGeneration, AutosaveError> {
        let next = self
            .generation
            .checked_add(1)
            .ok_or(AutosaveError::GenerationExhausted {
                session_id: self.session_id,
                current: self.generation,
            })?;
        self.generation = next;
        Ok(AutosaveGeneration(next))
    }
}

#[cfg(test)]
mod tests {
    use umark_document::{
        EditKind, EditTransaction, Selection, SourceSpan, TextAnchor, TextEdit, Utf8Offset,
    };

    use super::*;

    fn session(value: u64) -> DocumentSessionId {
        match DocumentSessionId::try_new(value) {
            Ok(id) => id,
            Err(error) => panic!("valid test session expected: {error}"),
        }
    }

    fn scheduled(preparation: AutosavePreparation) -> AutosaveIntent {
        match preparation {
            AutosavePreparation::Scheduled(intent) => intent,
            AutosavePreparation::Disabled => panic!("autosave unexpectedly disabled"),
        }
    }

    #[test]
    fn preferences_default_and_bounds_are_checked_during_json_decode() {
        assert_eq!(
            AutosavePreferences::default(),
            AutosavePreferences {
                enabled: true,
                delay_ms: 800
            }
        );
        assert!(AutosavePreferences::try_new(true, 200).is_ok());
        assert!(AutosavePreferences::try_new(true, 5_000).is_ok());
        assert!(AutosavePreferences::try_new(true, 199).is_err());
        assert!(AutosavePreferences::try_new(true, 5_001).is_err());
        assert!(
            serde_json::from_str::<AutosavePreferences>(r#"{"enabled":true,"delay_ms":199}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<AutosavePreferences>(
                r#"{"enabled":true,"delay_ms":800,"dealy_ms":800}"#,
            )
            .is_err()
        );
    }

    #[test]
    fn latest_debounce_rejects_old_timer_and_accepts_once() {
        let mut coordinator =
            match AutosaveCoordinator::new(session(1), AutosavePreferences::default()) {
                Ok(value) => value,
                Err(error) => panic!("coordinator expected: {error}"),
            };
        let first = scheduled(
            match coordinator.prepare_debounced(DocumentRevision::INITIAL) {
                Ok(value) => value,
                Err(error) => panic!("intent expected: {error}"),
            },
        );
        let second_revision = DocumentRevision::INITIAL;
        let second = scheduled(match coordinator.prepare_debounced(second_revision) {
            Ok(value) => value,
            Err(error) => panic!("intent expected: {error}"),
        });
        assert_eq!(first.delay_ms(), 800);
        assert_eq!(
            coordinator.accept(first.ticket(), second_revision),
            AutosaveAcceptance::StaleGeneration
        );
        assert_eq!(
            coordinator.accept(second.ticket(), second_revision),
            AutosaveAcceptance::Accepted {
                trigger: AutosaveTrigger::DebouncedEdit,
                revision: second_revision
            }
        );
        assert_eq!(
            coordinator.accept(second.ticket(), second_revision),
            AutosaveAcceptance::Duplicate
        );
    }

    #[test]
    fn immediate_intent_invalidates_timer_and_revision_mismatch_is_stale() {
        let mut coordinator =
            match AutosaveCoordinator::new(session(2), AutosavePreferences::default()) {
                Ok(value) => value,
                Err(error) => panic!("coordinator expected: {error}"),
            };
        let timer = scheduled(
            match coordinator.prepare_debounced(DocumentRevision::INITIAL) {
                Ok(value) => value,
                Err(error) => panic!("intent expected: {error}"),
            },
        );
        let immediate = scheduled(
            match coordinator
                .prepare_immediate(DocumentRevision::INITIAL, AutosaveTrigger::TabSwitch)
            {
                Ok(value) => value,
                Err(error) => panic!("intent expected: {error}"),
            },
        );
        assert!(immediate.is_immediate());
        assert_eq!(
            coordinator.accept(timer.ticket(), DocumentRevision::INITIAL),
            AutosaveAcceptance::StaleGeneration
        );

        let mut document = umark_document::DocumentBuffer::new();
        let transaction = match EditTransaction::try_new(
            [TextEdit::new(SourceSpan::empty_at(Utf8Offset::new(0)), "x")],
            Selection::collapsed(TextAnchor::before(Utf8Offset::new(0))),
            Selection::collapsed(TextAnchor::after(Utf8Offset::new(1))),
            EditKind::Insert,
            document.revision(),
        ) {
            Ok(value) => value,
            Err(error) => panic!("transaction expected: {error}"),
        };
        if let Err(error) = document.apply_transaction(transaction) {
            panic!("edit expected: {error}");
        }
        let later_revision = document.revision();
        assert_eq!(
            coordinator.accept(immediate.ticket(), later_revision),
            AutosaveAcceptance::StaleRevision
        );
    }

    #[test]
    fn disabled_foreign_and_closed_are_fail_closed() {
        let disabled = AutosavePreferences {
            enabled: false,
            delay_ms: 800,
        };
        let mut coordinator = match AutosaveCoordinator::new(session(3), disabled) {
            Ok(value) => value,
            Err(error) => panic!("coordinator expected: {error}"),
        };
        assert_eq!(
            coordinator.prepare_debounced(DocumentRevision::INITIAL),
            Ok(AutosavePreparation::Disabled)
        );

        let mut foreign = match AutosaveCoordinator::new(session(4), AutosavePreferences::default())
        {
            Ok(value) => value,
            Err(error) => panic!("coordinator expected: {error}"),
        };
        let intent = scheduled(match foreign.prepare_debounced(DocumentRevision::INITIAL) {
            Ok(value) => value,
            Err(error) => panic!("intent expected: {error}"),
        });
        assert_eq!(
            coordinator.accept(intent.ticket(), DocumentRevision::INITIAL),
            AutosaveAcceptance::ForeignCoordinator
        );
        coordinator.close();
        assert!(matches!(
            coordinator.prepare_debounced(DocumentRevision::INITIAL),
            Err(AutosaveError::Closed { .. })
        ));
    }
}
