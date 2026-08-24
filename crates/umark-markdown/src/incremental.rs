//! Executor-neutral, revision-aware background parse job protocol.
//!
//! This module creates synchronous jobs that callers may move to any executor.
//! It contains no thread, timer, GPUI, Tokio, file-system, or document-mutation
//! policy. A coordinator belongs to exactly one document session and retains
//! request identity plus the last accepted results, never a `DocumentBuffer`,
//! `DocumentSnapshot`, or materialized Markdown source string.

use std::fmt;
use std::sync::Arc;

use thiserror::Error;
use umark_document::{DocumentIdentity, DocumentRevision, DocumentSnapshot};

use crate::options::MarkdownOptions;
use crate::parsed_document::ParsedDocument;
use crate::parser::{MarkdownError, parse_snapshot};

/// Monotonic identity for parse requests within one coordinator.
///
/// A generation identifies scheduling order. It is deliberately distinct from
/// [`DocumentRevision`]: changing parser options schedules a new generation at
/// the same document revision.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ParseGeneration(u64);

impl ParseGeneration {
    /// Initial sentinel before a coordinator has issued any job.
    pub const INITIAL: Self = Self(0);

    /// Returns the coordinator-local integer value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    fn checked_next(self) -> Result<Self, ParseCoordinatorError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or(ParseCoordinatorError::GenerationExhausted { current: self })
    }
}

#[derive(Clone)]
struct CoordinatorIdentity(Arc<()>);

impl CoordinatorIdentity {
    fn new() -> Self {
        Self(Arc::new(()))
    }

    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for CoordinatorIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("CoordinatorIdentity(..)")
    }
}

/// Opaque identity for one scheduled parse request.
///
/// Tickets cannot be constructed by callers and remain bound to the
/// coordinator that issued them, preventing results from a different document
/// session with coincidentally equal generation and revision values from being
/// accepted.
#[derive(Clone, Debug)]
pub struct ParseTicket {
    origin: CoordinatorIdentity,
    generation: ParseGeneration,
    revision: DocumentRevision,
}

impl ParseTicket {
    /// Returns the coordinator-local scheduling generation.
    #[must_use]
    pub const fn generation(&self) -> ParseGeneration {
        self.generation
    }

    /// Returns the immutable document revision scheduled for parsing.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    fn belongs_to(&self, identity: &CoordinatorIdentity) -> bool {
        self.origin.matches(identity)
    }
}

impl PartialEq for ParseTicket {
    fn eq(&self, other: &Self) -> bool {
        self.origin.matches(&other.origin)
            && self.generation == other.generation
            && self.revision == other.revision
    }
}

impl Eq for ParseTicket {}

/// A synchronous parse operation ready for an external background executor.
///
/// The job owns a cheaply cloned, committed snapshot and its parser options.
/// Construction does not materialize source text. [`Self::run`] consumes the
/// job and performs the single parser materialization boundary synchronously.
pub struct ParseJob {
    ticket: ParseTicket,
    snapshot: DocumentSnapshot,
    options: MarkdownOptions,
}

impl ParseJob {
    /// Returns the opaque request ticket.
    #[must_use]
    pub const fn ticket(&self) -> &ParseTicket {
        &self.ticket
    }

    /// Returns the scheduling generation.
    #[must_use]
    pub const fn generation(&self) -> ParseGeneration {
        self.ticket.generation
    }

    /// Returns the captured document revision.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.ticket.revision
    }

    /// Returns the owned parser policy without exposing Comrak options.
    #[must_use]
    pub const fn options(&self) -> &MarkdownOptions {
        &self.options
    }

    /// Runs the parser synchronously and returns an owned completion envelope.
    ///
    /// Callers choose whether this executes on a background thread, task pool,
    /// or another executor. Parse errors are retained exactly in the completion
    /// and are never converted into an empty document or otherwise swallowed.
    #[must_use]
    pub fn run(self) -> ParseCompletion {
        let result = match parse_snapshot(&self.snapshot, &self.options) {
            Ok(document) => SharedParseResult::Success(Arc::new(document)),
            Err(error) => SharedParseResult::Failure(Arc::new(error)),
        };
        ParseCompletion {
            ticket: self.ticket,
            result,
        }
    }
}

impl fmt::Debug for ParseJob {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ParseJob")
            .field("ticket", &self.ticket)
            .field("snapshot_len_bytes", &self.snapshot.len_bytes())
            .field("options", &self.options)
            .finish()
    }
}

#[derive(Clone, Eq, PartialEq)]
enum SharedParseResult {
    Success(Arc<ParsedDocument>),
    Failure(Arc<MarkdownError>),
}

/// Completely owned, cheaply cloned result returned by a parse executor.
///
/// Cloning an envelope shares the immutable parsed result or error through an
/// `Arc`; it never deep-clones a [`ParsedDocument`]. This makes duplicate
/// delivery safe to classify without retaining a second parse tree.
#[derive(Clone, Eq, PartialEq)]
pub struct ParseCompletion {
    ticket: ParseTicket,
    result: SharedParseResult,
}

impl fmt::Debug for ParseCompletion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = formatter.debug_struct("ParseCompletion");
        debug.field("ticket", &self.ticket);
        match &self.result {
            SharedParseResult::Success(document) => {
                debug
                    .field("result", &"success")
                    .field("parsed_revision", &document.revision);
            }
            SharedParseResult::Failure(error) => {
                debug.field("result", &"error").field("error", error);
            }
        }
        debug.finish()
    }
}

impl ParseCompletion {
    /// Returns the originating request ticket.
    #[must_use]
    pub const fn ticket(&self) -> &ParseTicket {
        &self.ticket
    }

    /// Returns the originating scheduling generation.
    #[must_use]
    pub const fn generation(&self) -> ParseGeneration {
        self.ticket.generation
    }

    /// Returns the parsed snapshot revision.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.ticket.revision
    }

    /// Borrows the successful parse or fatal parser error.
    #[must_use = "parse errors must be observed"]
    pub fn result(&self) -> Result<&ParsedDocument, &MarkdownError> {
        match &self.result {
            SharedParseResult::Success(document) => Ok(document.as_ref()),
            SharedParseResult::Failure(error) => Err(error.as_ref()),
        }
    }

    /// Consumes the envelope and returns shared owned result state.
    ///
    /// The returned `Arc` keeps extraction cheap even when the same completion
    /// was cloned for duplicate delivery.
    #[must_use = "parse errors must be observed"]
    pub fn into_shared_result(self) -> Result<Arc<ParsedDocument>, Arc<MarkdownError>> {
        match self.result {
            SharedParseResult::Success(document) => Ok(document),
            SharedParseResult::Failure(error) => Err(error),
        }
    }
}

/// Result of scheduling a committed snapshot.
#[must_use]
#[derive(Debug)]
pub enum ParsePreparation {
    /// A distinct request requiring execution.
    Scheduled(ParseJob),
    /// The same revision and options are already the valid latest request.
    Coalesced(ParseTicket),
}

impl ParsePreparation {
    /// Returns the scheduled or coalesced ticket.
    #[must_use]
    pub const fn ticket(&self) -> &ParseTicket {
        match self {
            Self::Scheduled(job) => job.ticket(),
            Self::Coalesced(ticket) => ticket,
        }
    }

    /// Reports whether no new job was created.
    #[must_use]
    pub const fn is_coalesced(&self) -> bool {
        matches!(self, Self::Coalesced(_))
    }

    /// Returns the newly scheduled job, or `None` for a coalesced request.
    #[must_use]
    pub fn into_job(self) -> Option<ParseJob> {
        match self {
            Self::Scheduled(job) => Some(job),
            Self::Coalesced(_) => None,
        }
    }
}

/// Classification applied before any completion can update current state.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ParseAcceptance {
    /// The completion is the current request and was accepted exactly once.
    Accepted,
    /// The completion belongs to a different document-session coordinator.
    ForeignCoordinator,
    /// A newer generation exists or this generation was explicitly invalidated.
    StaleGeneration,
    /// The completion revision does not match the latest requested revision.
    StaleRevision,
    /// The current completion was already accepted.
    Duplicate,
}

/// Result of a ticket-guarded request invalidation.
#[must_use]
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ParseInvalidation {
    /// The supplied ticket was the valid latest request and is now invalid.
    Invalidated,
    /// The ticket belongs to another document-session coordinator.
    ForeignCoordinator,
    /// A different document revision is now latest.
    StaleRevision,
    /// A newer request generation is now latest.
    StaleGeneration,
    /// This exact latest request had already been invalidated.
    AlreadyInvalid,
}

/// Fatal failure while preparing a parse request.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum ParseCoordinatorError {
    /// A snapshot includes transient input-method composition bytes.
    #[error("parse jobs require a committed snapshot; revision {revision:?} is transient")]
    TransientSnapshot {
        /// Revision carried by the rejected transient snapshot.
        revision: DocumentRevision,
    },
    /// A snapshot belongs to another document session.
    #[error("parse coordinator cannot accept a snapshot from another document")]
    ForeignDocument,
    /// A retained older snapshot cannot become newer parse state.
    #[error(
        "parse snapshot revision {requested:?} is older than latest requested revision {latest:?}"
    )]
    RevisionRegression {
        /// Older revision supplied to `prepare`.
        requested: DocumentRevision,
        /// Latest revision already observed by this coordinator.
        latest: DocumentRevision,
    },
    /// The coordinator-local monotonic generation cannot advance.
    #[error("parse generation {current:?} is exhausted")]
    GenerationExhausted {
        /// Last generation that could be represented.
        current: ParseGeneration,
    },
}

/// Latest accepted fatal parser error and the request that produced it.
///
/// Accepting a newer error updates this value and the coordinator's accepted
/// revision, but deliberately leaves the last successful parsed document intact.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AcceptedParseError {
    ticket: ParseTicket,
    error: Arc<MarkdownError>,
}

impl AcceptedParseError {
    /// Returns the accepted request ticket.
    #[must_use]
    pub const fn ticket(&self) -> &ParseTicket {
        &self.ticket
    }

    /// Returns the generation that failed.
    #[must_use]
    pub const fn generation(&self) -> ParseGeneration {
        self.ticket.generation
    }

    /// Returns the revision that failed.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.ticket.revision
    }

    /// Returns the fatal parser error.
    #[must_use]
    pub fn error(&self) -> &MarkdownError {
        self.error.as_ref()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LatestRequest {
    ticket: ParseTicket,
    options: MarkdownOptions,
    valid: bool,
    accepted: bool,
}

fn classify_current(latest: &LatestRequest, completion: &ParseCompletion) -> ParseAcceptance {
    if completion.revision() != latest.ticket.revision {
        return ParseAcceptance::StaleRevision;
    }
    if let Ok(document) = completion.result()
        && document.revision != completion.revision()
    {
        return ParseAcceptance::StaleRevision;
    }
    if completion.generation() != latest.ticket.generation {
        return ParseAcceptance::StaleGeneration;
    }
    if !latest.valid {
        return ParseAcceptance::StaleGeneration;
    }
    if latest.accepted {
        return ParseAcceptance::Duplicate;
    }
    ParseAcceptance::Accepted
}

/// Per-document coordinator for parse identity and stale-result rejection.
///
/// The coordinator contains no executor policy and never retains the snapshot
/// or its materialized Markdown source. It stores only the latest request's
/// ticket/options plus accepted result state.
pub struct ParseCoordinator {
    identity: CoordinatorIdentity,
    document_identity: Option<DocumentIdentity>,
    last_generation: ParseGeneration,
    latest: Option<LatestRequest>,
    last_accepted_revision: Option<DocumentRevision>,
    last_successful_document: Option<Arc<ParsedDocument>>,
    last_accepted_error: Option<AcceptedParseError>,
}

impl ParseCoordinator {
    /// Creates an empty coordinator for one document session.
    #[must_use]
    pub fn new() -> Self {
        Self {
            identity: CoordinatorIdentity::new(),
            document_identity: None,
            last_generation: ParseGeneration::INITIAL,
            latest: None,
            last_accepted_revision: None,
            last_successful_document: None,
            last_accepted_error: None,
        }
    }

    /// Schedules a committed snapshot or coalesces an identical valid request.
    ///
    /// Construction never materializes source text. A different revision,
    /// different options, or explicitly invalidated request receives a new
    /// checked generation. Rejected transient snapshots and generation
    /// exhaustion leave all coordinator state unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`ParseCoordinatorError::TransientSnapshot`] for a normal
    /// snapshot captured during input-method composition,
    /// [`ParseCoordinatorError::ForeignDocument`] for another document
    /// session, [`ParseCoordinatorError::RevisionRegression`] for a retained
    /// older snapshot, or [`ParseCoordinatorError::GenerationExhausted`]
    /// rather than wrapping.
    pub fn prepare(
        &mut self,
        snapshot: DocumentSnapshot,
        options: MarkdownOptions,
    ) -> Result<ParsePreparation, ParseCoordinatorError> {
        if !snapshot.contains_only_committed_text() {
            return Err(ParseCoordinatorError::TransientSnapshot {
                revision: snapshot.revision(),
            });
        }

        let revision = snapshot.revision();
        let snapshot_identity = snapshot.document_identity().clone();
        if let Some(document_identity) = &self.document_identity
            && document_identity != &snapshot_identity
        {
            return Err(ParseCoordinatorError::ForeignDocument);
        }
        if let Some(latest) = &self.latest
            && revision < latest.ticket.revision
        {
            return Err(ParseCoordinatorError::RevisionRegression {
                requested: revision,
                latest: latest.ticket.revision,
            });
        }
        if let Some(latest) = &self.latest
            && latest.valid
            && latest.ticket.revision == revision
            && latest.options == options
        {
            return Ok(ParsePreparation::Coalesced(latest.ticket.clone()));
        }

        let generation = self.last_generation.checked_next()?;
        let ticket = ParseTicket {
            origin: self.identity.clone(),
            generation,
            revision,
        };
        let job = ParseJob {
            ticket: ticket.clone(),
            snapshot,
            options: options.clone(),
        };

        if self.document_identity.is_none() {
            self.document_identity = Some(snapshot_identity);
        }
        self.last_generation = generation;
        self.latest = Some(LatestRequest {
            ticket,
            options,
            valid: true,
            accepted: false,
        });
        Ok(ParsePreparation::Scheduled(job))
    }

    /// Invalidates the latest request without discarding accepted results.
    ///
    /// Its eventual completion becomes [`ParseAcceptance::StaleGeneration`].
    /// Preparing the same revision and options afterward schedules a fresh
    /// checked generation instead of coalescing.
    pub fn invalidate_latest(&mut self, ticket: &ParseTicket) -> ParseInvalidation {
        if !ticket.belongs_to(&self.identity) {
            return ParseInvalidation::ForeignCoordinator;
        }
        let Some(latest) = self.latest.as_mut() else {
            return ParseInvalidation::StaleGeneration;
        };
        if ticket.revision != latest.ticket.revision {
            return ParseInvalidation::StaleRevision;
        }
        if ticket.generation != latest.ticket.generation {
            return ParseInvalidation::StaleGeneration;
        }
        if !latest.valid {
            return ParseInvalidation::AlreadyInvalid;
        }
        latest.valid = false;
        ParseInvalidation::Invalidated
    }

    /// Classifies a completion without mutating coordinator state.
    pub fn classify(&self, completion: &ParseCompletion) -> ParseAcceptance {
        if !completion.ticket.belongs_to(&self.identity) {
            return ParseAcceptance::ForeignCoordinator;
        }
        let Some(latest) = &self.latest else {
            return ParseAcceptance::StaleGeneration;
        };
        classify_current(latest, completion)
    }

    /// Accepts only the current completion and updates observable result state.
    ///
    /// A successful parse replaces the prior successful document and clears the
    /// accepted error. An accepted latest error advances the accepted revision
    /// and remains observable while preserving the prior successful document.
    /// Stale, duplicate, and foreign completions do not change any state.
    pub fn accept(&mut self, completion: ParseCompletion) -> ParseAcceptance {
        if !completion.ticket.belongs_to(&self.identity) {
            return ParseAcceptance::ForeignCoordinator;
        }
        let Some(latest) = self.latest.as_mut() else {
            return ParseAcceptance::StaleGeneration;
        };
        let acceptance = classify_current(latest, &completion);
        if acceptance != ParseAcceptance::Accepted {
            return acceptance;
        }

        latest.accepted = true;
        self.last_accepted_revision = Some(completion.revision());

        match completion.result {
            SharedParseResult::Success(document) => {
                self.last_successful_document = Some(document);
                self.last_accepted_error = None;
            }
            SharedParseResult::Failure(error) => {
                self.last_accepted_error = Some(AcceptedParseError {
                    ticket: completion.ticket,
                    error,
                });
            }
        }
        ParseAcceptance::Accepted
    }

    /// Returns the latest requested ticket, including an invalidated request.
    #[must_use]
    pub fn latest_ticket(&self) -> Option<&ParseTicket> {
        self.latest.as_ref().map(|latest| &latest.ticket)
    }

    /// Returns the latest requested generation.
    #[must_use]
    pub fn latest_requested_generation(&self) -> Option<ParseGeneration> {
        self.latest.as_ref().map(|latest| latest.ticket.generation)
    }

    /// Returns the latest requested document revision.
    #[must_use]
    pub fn latest_requested_revision(&self) -> Option<DocumentRevision> {
        self.latest.as_ref().map(|latest| latest.ticket.revision)
    }

    /// Returns the revision of the latest accepted success or error.
    #[must_use]
    pub const fn last_accepted_revision(&self) -> Option<DocumentRevision> {
        self.last_accepted_revision
    }

    /// Returns the newest successfully accepted parsed document.
    ///
    /// This can intentionally be older than [`Self::last_accepted_revision`]
    /// when the current request failed.
    #[must_use]
    pub fn last_successful_document(&self) -> Option<&ParsedDocument> {
        self.last_successful_document.as_deref()
    }

    /// Returns shared ownership of the newest successfully accepted document.
    ///
    /// This clones only the coordinator's `Arc`; the parsed document and its
    /// shared render tree are not deep-cloned. The value can intentionally be
    /// older than [`Self::last_accepted_revision`] when the latest accepted
    /// request failed.
    #[must_use]
    pub fn last_successful_document_shared(&self) -> Option<Arc<ParsedDocument>> {
        self.last_successful_document.as_ref().map(Arc::clone)
    }

    /// Returns the latest accepted fatal error, if the latest accepted result failed.
    #[must_use]
    pub const fn last_accepted_error(&self) -> Option<&AcceptedParseError> {
        self.last_accepted_error.as_ref()
    }
}

impl Default for ParseCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for ParseCoordinator {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ParseCoordinator")
            .field("identity", &self.identity)
            .field("has_document_identity", &self.document_identity.is_some())
            .field("last_generation", &self.last_generation)
            .field("latest", &self.latest)
            .field("last_accepted_revision", &self.last_accepted_revision)
            .field(
                "has_last_successful_document",
                &self.last_successful_document.is_some(),
            )
            .field(
                "last_accepted_error",
                &self
                    .last_accepted_error
                    .as_ref()
                    .map(|error| error.ticket()),
            )
            .finish()
    }
}

#[cfg(test)]
#[path = "incremental_tests.rs"]
mod tests;
