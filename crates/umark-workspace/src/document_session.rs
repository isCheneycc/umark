//! Renderer-neutral coordination for one document's parsed analysis.
//!
//! A session owns request identity and immutable accepted results, but never a
//! mutable document, materialized Markdown source, executor, timer, or UI
//! entity. Callers schedule [`umark_markdown::ParseJob`] values on their chosen
//! background executor and return completions through [`DocumentAnalysisSession::accept`].

use std::fmt;
use std::sync::Arc;

use thiserror::Error;
use umark_document::{DocumentRevision, DocumentSnapshot, SourceSpan, Utf8Offset};
use umark_markdown::{
    MarkdownDiagnostic, MarkdownError, MarkdownOptions, Outline, OutlineItem, ParseAcceptance,
    ParseCompletion, ParseCoordinator, ParseCoordinatorError, ParseGeneration, ParseInvalidation,
    ParsePreparation, ParseTicket, ParsedDocument,
};
use umark_render_model::{RenderDocument, RenderNodeId};

use crate::DocumentSessionId;
use crate::workspace::DEVELOPMENT_DEMO_DOCUMENT_SESSION_ID;

/// Fatal failure while coordinating a document-analysis request.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum DocumentAnalysisError {
    /// The UI document session has been closed and cannot schedule more work.
    #[error("document analysis session {session_id:?} is closed")]
    Closed {
        /// Closed process-local session identity.
        session_id: DocumentSessionId,
    },
    /// The session-local debounce sequence cannot advance without wrapping.
    #[error("document analysis request sequence is exhausted for session {session_id:?}")]
    RequestSequenceExhausted {
        /// Session whose checked counter was exhausted.
        session_id: DocumentSessionId,
    },
    /// The underlying revision-aware parse coordinator rejected preparation.
    #[error(transparent)]
    ParseCoordinator(#[from] ParseCoordinatorError),
    /// The coordinator's own latest ticket failed its retry invalidation
    /// invariant instead of becoming invalid or already invalid.
    #[error("document analysis retry could not invalidate the latest ticket: {classification:?}")]
    RetryInvalidationInvariant {
        /// Unexpected classification returned for the coordinator-owned ticket.
        classification: ParseInvalidation,
    },
}

/// Opaque intent emitted when a caller wants to debounce a parse request.
///
/// The token carries no snapshot or source text. A timer must return it to
/// [`DocumentAnalysisSession::prepare_debounced`] together with the document's
/// then-current snapshot; stale sequence, revision, and composition state are
/// checked before a parse job can be created.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AnalysisRequestToken {
    session_id: DocumentSessionId,
    sequence: u64,
    revision: DocumentRevision,
}

impl AnalysisRequestToken {
    /// Returns the document session that issued the intent.
    #[must_use]
    pub const fn session_id(self) -> DocumentSessionId {
        self.session_id
    }

    /// Returns the session-local monotonically increasing sequence.
    #[must_use]
    pub const fn sequence(self) -> u64 {
        self.sequence
    }

    /// Returns the committed revision expected when the timer fires.
    #[must_use]
    pub const fn revision(self) -> DocumentRevision {
        self.revision
    }
}

/// Explicit reason a debounce intent did not start parser work.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AnalysisRequestRejection {
    /// The originating UI session was closed.
    ClosedSession,
    /// The token belongs to another process-local document session.
    ForeignSession,
    /// A newer debounce sequence has superseded this timer.
    StaleSequence,
    /// The current snapshot has advanced or does not match the token.
    StaleRevision,
    /// The snapshot includes transient input-method composition text.
    CompositionInProgress,
}

/// Result of validating a debounce intent and attempting parse preparation.
#[must_use]
#[derive(Debug)]
pub enum AnalysisDebounceOutcome {
    /// The token remained current and reached the parse coordinator.
    Prepared(ParsePreparation),
    /// Validation rejected the timer before any parse job was created.
    Rejected(AnalysisRequestRejection),
}

/// Stable renderer-neutral acceptance used by UI integration without exposing
/// the Markdown coordinator's internal classification type.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AnalysisCompletionAcceptance {
    /// The newest completion changed observable analysis state.
    Accepted,
    /// A newer committed document revision superseded this completion.
    StaleRevision,
    /// A newer parser generation superseded this completion.
    StaleGeneration,
    /// The completion belongs to another analysis coordinator.
    ForeignCoordinator,
    /// The exact completion was already delivered.
    Duplicate,
}

impl AnalysisDebounceOutcome {
    /// Returns the scheduled or coalesced preparation when one was produced.
    #[must_use]
    pub const fn preparation(&self) -> Option<&ParsePreparation> {
        match self {
            Self::Prepared(preparation) => Some(preparation),
            Self::Rejected(_) => None,
        }
    }

    /// Returns the rejection classification when no preparation was produced.
    #[must_use]
    pub const fn rejection(&self) -> Option<AnalysisRequestRejection> {
        match self {
            Self::Prepared(_) => None,
            Self::Rejected(rejection) => Some(*rejection),
        }
    }

    /// Consumes the outcome and returns a newly scheduled job when present.
    #[must_use]
    pub fn into_job(self) -> Option<umark_markdown::ParseJob> {
        match self {
            Self::Prepared(preparation) => preparation.into_job(),
            Self::Rejected(_) => None,
        }
    }
}

/// Latest observable parse state for one document session.
#[derive(Clone)]
pub enum DocumentAnalysisState {
    /// No parse has been requested or accepted.
    Unparsed,
    /// The latest distinct request is awaiting a completion.
    Pending {
        /// Opaque ticket issued by the underlying parse coordinator.
        ticket: ParseTicket,
    },
    /// The latest accepted result is a complete parsed document.
    Ready {
        /// Shared immutable parse result used by Preview and Outline.
        parsed: Arc<ParsedDocument>,
    },
    /// The latest accepted result failed while an older good result remains usable.
    Failed {
        /// Shared fatal parser error for presentation and diagnostics.
        error: Arc<MarkdownError>,
        /// Most recent successfully accepted parse, if one exists.
        last_good: Option<Arc<ParsedDocument>>,
    },
}

impl fmt::Debug for DocumentAnalysisState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unparsed => formatter.write_str("Unparsed"),
            Self::Pending { ticket } => formatter
                .debug_struct("Pending")
                .field("generation", &ticket.generation())
                .field("revision", &ticket.revision())
                .finish(),
            Self::Ready { parsed } => formatter
                .debug_struct("Ready")
                .field("revision", &parsed.revision)
                .field("diagnostic_count", &parsed.diagnostics.len())
                .finish(),
            Self::Failed { error, last_good } => formatter
                .debug_struct("Failed")
                .field("error_kind", &markdown_error_kind(error))
                .field(
                    "last_good_revision",
                    &last_good.as_ref().map(|parsed| parsed.revision),
                )
                .finish(),
        }
    }
}

/// Compact, source-redacted observability snapshot for analysis coordination.
#[derive(Clone, Eq, PartialEq)]
pub struct DocumentAnalysisDiagnostics {
    /// Generation currently awaiting a completion, if any.
    pub pending_generation: Option<ParseGeneration>,
    /// Revision currently awaiting a completion, if any.
    pub pending_revision: Option<DocumentRevision>,
    /// Revision of the newest accepted success or fatal error.
    pub accepted_revision: Option<DocumentRevision>,
    /// Latest accepted fatal error, shared without copying source state.
    pub last_error: Option<Arc<MarkdownError>>,
    /// Revision of the most recent successfully accepted parse.
    pub last_good_revision: Option<DocumentRevision>,
    /// Recoverable Markdown diagnostic count on the last good parse.
    pub diagnostic_count: usize,
    /// Whether the owning UI document session has been permanently closed.
    pub closed: bool,
}

impl fmt::Debug for DocumentAnalysisDiagnostics {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DocumentAnalysisDiagnostics")
            .field("pending_generation", &self.pending_generation)
            .field("pending_revision", &self.pending_revision)
            .field("accepted_revision", &self.accepted_revision)
            .field(
                "last_error_kind",
                &self.last_error.as_deref().map(markdown_error_kind),
            )
            .field("last_good_revision", &self.last_good_revision)
            .field("diagnostic_count", &self.diagnostic_count)
            .field("closed", &self.closed)
            .finish()
    }
}

/// Renderer-neutral request that can reveal one heading in either surface.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PreviewRevealRequest {
    /// Snapshot-local heading identity used by Native Preview.
    pub heading_id: RenderNodeId,
    /// Typed source extent used by the Source editor.
    pub source_span: SourceSpan,
}

/// One source-ordered heading row projected for renderer integration.
///
/// The projection keeps only semantic title/level/anchor data and the shared
/// cross-surface reveal identity. It does not expose the Markdown parser's
/// hierarchical representation or retain document source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentOutlineEntry {
    /// Plain semantic heading title.
    pub title: String,
    /// Numeric heading level in the inclusive range 1 through 6.
    pub level: u8,
    /// Unique accepted-document anchor without a leading `#`.
    pub anchor: String,
    /// Shared render/source identity for clicking the row.
    pub reveal: PreviewRevealRequest,
}

/// Per-document parser and Outline coordination without executor or UI policy.
pub struct DocumentAnalysisSession {
    session_id: DocumentSessionId,
    coordinator: ParseCoordinator,
    state: DocumentAnalysisState,
    last_error: Option<Arc<MarkdownError>>,
    next_request_sequence: u64,
    latest_request: Option<AnalysisRequestToken>,
    closed: bool,
}

impl DocumentAnalysisSession {
    /// Creates an unparsed analysis session for one UI document identity.
    #[must_use]
    pub fn new(session_id: DocumentSessionId) -> Self {
        Self {
            session_id,
            coordinator: ParseCoordinator::new(),
            state: DocumentAnalysisState::Unparsed,
            last_error: None,
            next_request_sequence: 0,
            latest_request: None,
            closed: false,
        }
    }

    /// Creates the isolated analysis lifecycle for Umark's development-only
    /// editable demo. The reserved identity is never persisted or inserted
    /// into the product tab model.
    #[must_use]
    pub fn new_development_demo() -> Self {
        Self::new(DEVELOPMENT_DEMO_DOCUMENT_SESSION_ID)
    }

    /// Returns the process-local document session identity.
    #[must_use]
    pub const fn session_id(&self) -> DocumentSessionId {
        self.session_id
    }

    /// Returns the latest observable analysis state.
    #[must_use]
    pub const fn state(&self) -> &DocumentAnalysisState {
        &self.state
    }

    /// Reports whether this session permanently stopped accepting work.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        self.closed
    }

    /// Prepares an immediate committed-snapshot parse request.
    ///
    /// This delegates all generation, document-identity, revision, option, and
    /// coalescing rules to [`ParseCoordinator`]. A coalesced already-accepted
    /// result does not regress `Ready` or `Failed` state back to `Pending`.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentAnalysisError::Closed`] after close, or wraps the
    /// precise [`ParseCoordinatorError`] raised for an invalid snapshot.
    pub fn prepare(
        &mut self,
        snapshot: DocumentSnapshot,
        options: MarkdownOptions,
    ) -> Result<ParsePreparation, DocumentAnalysisError> {
        if self.closed {
            return Err(DocumentAnalysisError::Closed {
                session_id: self.session_id,
            });
        }
        let preparation = self.prepare_internal(snapshot, options)?;
        self.latest_request = None;
        Ok(preparation)
    }

    /// Prepares an immediate request with Umark's locked Markdown policy.
    ///
    /// This is the normal application integration boundary. Callers that need
    /// a different policy must opt into [`Self::prepare`] explicitly.
    pub fn prepare_default(
        &mut self,
        snapshot: DocumentSnapshot,
    ) -> Result<ParsePreparation, DocumentAnalysisError> {
        self.prepare(snapshot, MarkdownOptions::default())
    }

    /// Forces a fresh parse generation for a user-requested retry.
    ///
    /// The latest coordinator ticket is invalidated before preparing the same
    /// committed revision, so a previously accepted failure cannot be
    /// mistaken for an in-flight request and silently coalesced.
    pub fn retry(
        &mut self,
        snapshot: DocumentSnapshot,
        options: MarkdownOptions,
    ) -> Result<ParsePreparation, DocumentAnalysisError> {
        if self.closed {
            return Err(DocumentAnalysisError::Closed {
                session_id: self.session_id,
            });
        }
        if let Some(ticket) = self.coordinator.latest_ticket().cloned() {
            match self.coordinator.invalidate_latest(&ticket) {
                ParseInvalidation::Invalidated | ParseInvalidation::AlreadyInvalid => {}
                classification => {
                    return Err(DocumentAnalysisError::RetryInvalidationInvariant {
                        classification,
                    });
                }
            }
        }
        self.latest_request = None;
        self.prepare_internal(snapshot, options)
    }

    /// Forces a fresh parse with Umark's locked Markdown policy.
    pub fn retry_default(
        &mut self,
        snapshot: DocumentSnapshot,
    ) -> Result<ParsePreparation, DocumentAnalysisError> {
        self.retry(snapshot, MarkdownOptions::default())
    }

    /// Issues a source-free debounce intent for a committed revision.
    ///
    /// Issuing a newer token makes every older timer stale. The checked
    /// sequence never wraps.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentAnalysisError::Closed`] after close or
    /// [`DocumentAnalysisError::RequestSequenceExhausted`] at `u64::MAX`.
    pub fn issue_request_token(
        &mut self,
        revision: DocumentRevision,
    ) -> Result<AnalysisRequestToken, DocumentAnalysisError> {
        if self.closed {
            return Err(DocumentAnalysisError::Closed {
                session_id: self.session_id,
            });
        }
        let sequence = self.next_request_sequence.checked_add(1).ok_or(
            DocumentAnalysisError::RequestSequenceExhausted {
                session_id: self.session_id,
            },
        )?;
        let token = AnalysisRequestToken {
            session_id: self.session_id,
            sequence,
            revision,
        };
        self.next_request_sequence = sequence;
        self.latest_request = Some(token);
        Ok(token)
    }

    /// Validates a fired debounce timer before creating parser work.
    ///
    /// The snapshot is not parsed or materialized unless session identity,
    /// sequence, revision, and committed-text provenance all remain current.
    ///
    /// # Errors
    ///
    /// Returns a coordinator error only after token validation succeeds and
    /// the request reaches [`ParseCoordinator::prepare`]. Ordinary stale timer
    /// conditions are explicit [`AnalysisRequestRejection`] values.
    pub fn prepare_debounced(
        &mut self,
        token: AnalysisRequestToken,
        snapshot: DocumentSnapshot,
        options: MarkdownOptions,
    ) -> Result<AnalysisDebounceOutcome, DocumentAnalysisError> {
        if let Some(rejection) = self.validate_request_token(token, &snapshot) {
            return Ok(AnalysisDebounceOutcome::Rejected(rejection));
        }
        self.prepare_internal(snapshot, options)
            .map(AnalysisDebounceOutcome::Prepared)
    }

    /// Validates a debounce intent and uses Umark's locked Markdown policy.
    pub fn prepare_debounced_default(
        &mut self,
        token: AnalysisRequestToken,
        snapshot: DocumentSnapshot,
    ) -> Result<AnalysisDebounceOutcome, DocumentAnalysisError> {
        self.prepare_debounced(token, snapshot, MarkdownOptions::default())
    }

    /// Checks whether a debounce token can schedule the supplied snapshot.
    ///
    /// Returns `None` only when every guard passes. This method has no side
    /// effects and never materializes document text.
    #[must_use]
    pub fn validate_request_token(
        &self,
        token: AnalysisRequestToken,
        snapshot: &DocumentSnapshot,
    ) -> Option<AnalysisRequestRejection> {
        if self.closed {
            return Some(AnalysisRequestRejection::ClosedSession);
        }
        if token.session_id != self.session_id {
            return Some(AnalysisRequestRejection::ForeignSession);
        }
        if self.latest_request != Some(token) {
            return Some(AnalysisRequestRejection::StaleSequence);
        }
        if token.revision != snapshot.revision() {
            return Some(AnalysisRequestRejection::StaleRevision);
        }
        if !snapshot.contains_only_committed_text() {
            return Some(AnalysisRequestRejection::CompositionInProgress);
        }
        None
    }

    /// Cancels the current debounce intent without touching accepted results.
    pub fn invalidate_debounced_request(&mut self) {
        self.latest_request = None;
    }

    /// Invalidates currently scheduled parser work without discarding the
    /// last accepted result.
    ///
    /// The UI calls this when an input-method composition begins. A cancel can
    /// leave the committed revision unchanged, so merely dropping the
    /// completion would otherwise make the next request coalesce with a job
    /// that no longer has a delivery path.
    pub fn invalidate_pending_parse(&mut self) -> Option<ParseInvalidation> {
        let ticket = self.coordinator.latest_ticket().cloned()?;
        let invalidation = self.coordinator.invalidate_latest(&ticket);
        if invalidation == ParseInvalidation::Invalidated {
            self.restore_settled_state();
        }
        Some(invalidation)
    }

    /// Accepts a parse completion only when it is current for this session.
    ///
    /// Stale, foreign, duplicate, or post-close completions cannot change the
    /// state. A fatal error remains observable while the last good shared parse
    /// stays available to Preview and Outline.
    pub fn accept(&mut self, completion: ParseCompletion) -> ParseAcceptance {
        if self.closed {
            return match self.coordinator.classify(&completion) {
                ParseAcceptance::ForeignCoordinator => ParseAcceptance::ForeignCoordinator,
                _ => ParseAcceptance::StaleGeneration,
            };
        }

        // Preserve coordinator identity as the first classification boundary.
        // A foreign completion must never be relabelled as a stale revision
        // merely because this session also has a newer debounce intent.
        if self.coordinator.classify(&completion) == ParseAcceptance::ForeignCoordinator {
            return ParseAcceptance::ForeignCoordinator;
        }

        // Issuing a debounce intent is itself a committed user intent. During
        // the timer window the parse coordinator still considers the previous
        // ticket current, so accepting it here would briefly roll Preview and
        // Outline back to an obsolete revision. Reject before asking the
        // coordinator; the last-good result remains available until the new
        // timer prepares its job.
        if self
            .latest_request
            .is_some_and(|request| request.revision != completion.revision())
        {
            return ParseAcceptance::StaleRevision;
        }

        let shared_result = completion.clone().into_shared_result();
        let acceptance = self.coordinator.accept(completion);
        if acceptance != ParseAcceptance::Accepted {
            return acceptance;
        }

        match shared_result {
            Ok(parsed) => {
                self.last_error = None;
                self.state = DocumentAnalysisState::Ready { parsed };
            }
            Err(error) => {
                self.last_error = Some(Arc::clone(&error));
                self.state = DocumentAnalysisState::Failed {
                    error,
                    last_good: self.coordinator.last_successful_document_shared(),
                };
            }
        }
        acceptance
    }

    /// Accepts a completion and maps the Markdown coordinator result to the
    /// stable Workspace integration vocabulary.
    pub fn accept_classified(
        &mut self,
        completion: ParseCompletion,
    ) -> AnalysisCompletionAcceptance {
        match self.accept(completion) {
            ParseAcceptance::Accepted => AnalysisCompletionAcceptance::Accepted,
            ParseAcceptance::StaleRevision => AnalysisCompletionAcceptance::StaleRevision,
            ParseAcceptance::StaleGeneration => AnalysisCompletionAcceptance::StaleGeneration,
            ParseAcceptance::ForeignCoordinator => AnalysisCompletionAcceptance::ForeignCoordinator,
            ParseAcceptance::Duplicate => AnalysisCompletionAcceptance::Duplicate,
        }
    }

    /// Invalidates one coordinator ticket without discarding accepted results.
    pub fn invalidate(&mut self, ticket: &ParseTicket) -> ParseInvalidation {
        let result = self.coordinator.invalidate_latest(ticket);
        if result == ParseInvalidation::Invalidated {
            self.restore_settled_state();
        }
        result
    }

    /// Permanently closes this session and invalidates any latest parse work.
    ///
    /// Calling this method repeatedly is harmless. Its returned classification
    /// describes invalidation of the latest ticket when one existed.
    pub fn close(&mut self) -> Option<ParseInvalidation> {
        if self.closed {
            return None;
        }
        self.closed = true;
        self.latest_request = None;
        let ticket = self.coordinator.latest_ticket().cloned();
        let invalidation = ticket
            .as_ref()
            .map(|ticket| self.coordinator.invalidate_latest(ticket));
        self.restore_settled_state();
        invalidation
    }

    /// Returns shared ownership of the most recent successful parse.
    ///
    /// During `Pending` or `Failed`, this intentionally returns the last good
    /// document so Preview and Outline do not flicker or disappear.
    #[must_use]
    pub fn current_parsed(&self) -> Option<Arc<ParsedDocument>> {
        self.coordinator.last_successful_document_shared()
    }

    /// Returns the current shared renderer-neutral document without deep copy.
    #[must_use]
    pub fn current_render_document(&self) -> Option<Arc<RenderDocument>> {
        self.coordinator
            .last_successful_document()
            .map(|parsed| Arc::clone(&parsed.render_document))
    }

    /// Returns the last good Outline already produced by Markdown Core.
    #[must_use]
    pub fn current_outline(&self) -> Option<&Outline> {
        self.coordinator
            .last_successful_document()
            .map(|parsed| &parsed.outline)
    }

    /// Alias for [`Self::current_outline`] used by Outline consumers.
    #[must_use]
    pub fn outline(&self) -> Option<&Outline> {
        self.current_outline()
    }

    /// Returns the revision represented by the current last-good parse.
    #[must_use]
    pub fn current_revision(&self) -> Option<DocumentRevision> {
        self.coordinator
            .last_successful_document()
            .map(|parsed| parsed.revision)
    }

    /// Returns the latest accepted fatal parser error, if any.
    #[must_use]
    pub fn last_error(&self) -> Option<&MarkdownError> {
        self.last_error.as_deref()
    }

    /// Returns shared ownership of the latest accepted fatal parser error.
    #[must_use]
    pub fn last_error_shared(&self) -> Option<Arc<MarkdownError>> {
        self.last_error.as_ref().map(Arc::clone)
    }

    /// Returns recoverable Markdown diagnostics from the last good parse.
    #[must_use]
    pub fn diagnostics(&self) -> &[MarkdownDiagnostic] {
        self.coordinator
            .last_successful_document()
            .map_or(&[], |parsed| parsed.diagnostics.as_slice())
    }

    /// Returns compact operational diagnostics without Markdown source text.
    #[must_use]
    pub fn analysis_diagnostics(&self) -> DocumentAnalysisDiagnostics {
        let last_good = self.coordinator.last_successful_document();
        DocumentAnalysisDiagnostics {
            pending_generation: match &self.state {
                DocumentAnalysisState::Pending { ticket } => Some(ticket.generation()),
                _ => None,
            },
            pending_revision: match &self.state {
                DocumentAnalysisState::Pending { ticket } => Some(ticket.revision()),
                _ => None,
            },
            accepted_revision: self.coordinator.last_accepted_revision(),
            last_error: self.last_error_shared(),
            last_good_revision: last_good.map(|parsed| parsed.revision),
            diagnostic_count: last_good.map_or(0, |parsed| parsed.diagnostics.len()),
            closed: self.closed,
        }
    }

    /// Finds one heading by its shared render/source-map node identity.
    #[must_use]
    pub fn outline_item_for_node(&self, id: RenderNodeId) -> Option<&OutlineItem> {
        find_outline_item(self.current_outline()?.items.as_slice(), id)
    }

    /// Resolves a caret to its containing or nearest preceding heading.
    ///
    /// The query uses only Outline spans from the accepted parse. A caret in a
    /// heading resolves to that heading; subsequent body text resolves to the
    /// latest heading in source order; text before the first heading returns
    /// `None`.
    #[must_use]
    pub fn heading_for_source_offset(&self, offset: Utf8Offset) -> Option<&OutlineItem> {
        let outline = self.current_outline()?;
        let mut containing = None;
        let mut preceding = None;
        visit_outline(&outline.items, &mut |item| {
            if item.span.contains_inclusive_end(offset) {
                containing = Some(item);
            } else if item.span.start().get() <= offset.get() {
                preceding = Some(item);
            }
        });
        containing.or(preceding)
    }

    /// Returns the latest heading whose start precedes `offset`.
    #[must_use]
    pub fn previous_heading(&self, offset: Utf8Offset) -> Option<&OutlineItem> {
        let outline = self.current_outline()?;
        let mut previous = None;
        visit_outline(&outline.items, &mut |item| {
            if item.span.start().get() < offset.get() {
                previous = Some(item);
            }
        });
        previous
    }

    /// Returns the first heading whose start follows `offset`.
    #[must_use]
    pub fn next_heading(&self, offset: Utf8Offset) -> Option<&OutlineItem> {
        let outline = self.current_outline()?;
        let mut next = None;
        visit_outline(&outline.items, &mut |item| {
            if next.is_none() && item.span.start().get() > offset.get() {
                next = Some(item);
            }
        });
        next
    }

    /// Builds a cross-surface reveal request for an accepted Outline heading.
    #[must_use]
    pub fn preview_reveal_request(&self, heading_id: RenderNodeId) -> Option<PreviewRevealRequest> {
        let item = self.outline_item_for_node(heading_id)?;
        Some(PreviewRevealRequest {
            heading_id,
            source_span: item.span,
        })
    }

    /// Resolves the current source position directly to a cross-surface reveal
    /// value without exposing Markdown's Outline representation to UI code.
    #[must_use]
    pub fn reveal_for_source_offset(&self, offset: Utf8Offset) -> Option<PreviewRevealRequest> {
        let item = self.heading_for_source_offset(offset)?;
        Some(PreviewRevealRequest {
            heading_id: item.heading_id,
            source_span: item.span,
        })
    }

    /// Resolves a parsed heading anchor to its shared render/source identity.
    #[must_use]
    pub fn reveal_for_anchor(&self, anchor: &str) -> Option<PreviewRevealRequest> {
        let outline = self.current_outline()?;
        let mut found = None;
        visit_outline(&outline.items, &mut |item| {
            if found.is_none() && item.anchor == anchor {
                found = Some(PreviewRevealRequest {
                    heading_id: item.heading_id,
                    source_span: item.span,
                });
            }
        });
        found
    }

    /// Returns a source-ordered, renderer-neutral projection for a virtual
    /// Outline list. Text is cloned once per accepted parse projection; no
    /// Markdown source or parser tree is retained.
    #[must_use]
    pub fn flattened_outline(&self) -> Vec<DocumentOutlineEntry> {
        let Some(outline) = self.current_outline() else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        visit_outline(&outline.items, &mut |item| {
            entries.push(DocumentOutlineEntry {
                title: item.title.clone(),
                level: item.level.number(),
                anchor: item.anchor.clone(),
                reveal: PreviewRevealRequest {
                    heading_id: item.heading_id,
                    source_span: item.span,
                },
            });
        });
        entries
    }

    fn prepare_internal(
        &mut self,
        snapshot: DocumentSnapshot,
        options: MarkdownOptions,
    ) -> Result<ParsePreparation, DocumentAnalysisError> {
        let preparation = self.coordinator.prepare(snapshot, options)?;
        if let ParsePreparation::Scheduled(job) = &preparation {
            self.state = DocumentAnalysisState::Pending {
                ticket: job.ticket().clone(),
            };
        }
        Ok(preparation)
    }

    fn restore_settled_state(&mut self) {
        let last_good = self.coordinator.last_successful_document_shared();
        if let Some(error) = self.last_error.as_ref().map(Arc::clone) {
            self.state = DocumentAnalysisState::Failed { error, last_good };
        } else if let Some(parsed) = last_good {
            self.state = DocumentAnalysisState::Ready { parsed };
        } else {
            self.state = DocumentAnalysisState::Unparsed;
        }
    }
}

impl fmt::Debug for DocumentAnalysisSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DocumentAnalysisSession")
            .field("session_id", &self.session_id)
            .field("state", &self.state)
            .field("next_request_sequence", &self.next_request_sequence)
            .field("has_latest_request", &self.latest_request.is_some())
            .field("closed", &self.closed)
            .finish()
    }
}

fn markdown_error_kind(error: &MarkdownError) -> &'static str {
    match error {
        MarkdownError::UnsupportedOption { .. } => "unsupported-option",
        MarkdownError::NodeIdExhausted => "node-id-exhausted",
        MarkdownError::InvalidSourcePosition { .. } => "invalid-source-position",
        MarkdownError::DocumentBoundary(_) => "document-boundary",
        MarkdownError::RenderModel(_) => "render-model",
        MarkdownError::SourceMapInvariant { .. } => "source-map-invariant",
        MarkdownError::MarkerMapInvariant { .. } => "marker-map-invariant",
        MarkdownError::AnchorInvariant { .. } => "anchor-invariant",
        MarkdownError::InternalInvariant { .. } => "internal-invariant",
    }
}

fn find_outline_item(items: &[OutlineItem], id: RenderNodeId) -> Option<&OutlineItem> {
    for item in items {
        if item.heading_id == id {
            return Some(item);
        }
        if let Some(found) = find_outline_item(&item.children, id) {
            return Some(found);
        }
    }
    None
}

fn visit_outline<'a>(items: &'a [OutlineItem], visitor: &mut impl FnMut(&'a OutlineItem)) {
    for item in items {
        visitor(item);
        visit_outline(&item.children, visitor);
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Debug;
    use std::sync::Arc;

    use umark_document::{
        AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection, SourceSpan, TextEdit,
        TransactionError, TransientEdit, Utf8Offset,
    };
    use umark_markdown::{
        MarkdownOptions, ParseAcceptance, ParseCoordinatorError, ParseInvalidation, ParseJob,
        ParsePreparation,
    };

    use super::{
        AnalysisDebounceOutcome, AnalysisRequestRejection, DocumentAnalysisError,
        DocumentAnalysisSession, DocumentAnalysisState,
    };
    use crate::DocumentSessionId;

    fn must_ok<T, E: Debug>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("test setup failed: {error:?}"),
        }
    }

    fn session_id(value: u64) -> DocumentSessionId {
        must_ok(DocumentSessionId::try_new(value))
    }

    fn session(value: u64) -> DocumentAnalysisSession {
        DocumentAnalysisSession::new(session_id(value))
    }

    fn scheduled(preparation: ParsePreparation) -> ParseJob {
        match preparation {
            ParsePreparation::Scheduled(job) => job,
            ParsePreparation::Coalesced(ticket) => {
                panic!("expected scheduled job, got coalesced ticket {ticket:?}")
            }
        }
    }

    fn prepare(analysis: &mut DocumentAnalysisSession, document: &DocumentBuffer) -> ParseJob {
        scheduled(must_ok(
            analysis.prepare(document.snapshot(), MarkdownOptions::default()),
        ))
    }

    fn accept_initial(
        analysis: &mut DocumentAnalysisSession,
        document: &DocumentBuffer,
    ) -> Arc<umark_markdown::ParsedDocument> {
        let completion = prepare(analysis, document).run();
        assert_eq!(analysis.accept(completion), ParseAcceptance::Accepted);
        match analysis.current_parsed() {
            Some(parsed) => parsed,
            None => panic!("accepted parse must be current"),
        }
    }

    fn append(document: &mut DocumentBuffer, text: &str) -> Result<(), TransactionError> {
        let start = Utf8Offset::new(document.len_bytes());
        let end = Utf8Offset::new(document.len_bytes().saturating_add(text.len()));
        let before = Selection::collapsed_at(start, AnchorBias::After);
        let after = Selection::collapsed_at(end, AnchorBias::After);
        let transaction = EditTransaction::try_new(
            [TextEdit::new(SourceSpan::empty_at(start), text)],
            before,
            after,
            EditKind::Source,
            document.revision(),
        )?;
        document.apply_transaction(transaction).map(|_| ())
    }

    #[test]
    fn initial_state_is_unparsed_and_source_free() {
        let analysis = session(1);
        assert!(matches!(analysis.state(), DocumentAnalysisState::Unparsed));
        assert_eq!(analysis.current_parsed(), None);
        assert_eq!(analysis.current_outline(), None);
        assert_eq!(analysis.current_revision(), None);
        assert_eq!(analysis.analysis_diagnostics().diagnostic_count, 0);
    }

    #[test]
    fn prepare_becomes_pending_and_accept_reuses_shared_ready_result() {
        let document = DocumentBuffer::from_text("# 你好 😀\n");
        let mut analysis = session(1);
        let job = prepare(&mut analysis, &document);
        assert!(matches!(
            analysis.state(),
            DocumentAnalysisState::Pending { ticket }
                if ticket.generation() == job.generation()
                    && ticket.revision() == document.revision()
        ));

        assert_eq!(analysis.accept(job.run()), ParseAcceptance::Accepted);
        let current = match analysis.current_parsed() {
            Some(parsed) => parsed,
            None => panic!("ready state must retain parsed result"),
        };
        match analysis.state() {
            DocumentAnalysisState::Ready { parsed } => assert!(Arc::ptr_eq(parsed, &current)),
            state => panic!("expected ready state, got {state:?}"),
        }
        let current_render = analysis
            .current_render_document()
            .unwrap_or_else(|| panic!("ready state must expose its shared render document"));
        assert!(Arc::ptr_eq(&current.render_document, &current_render));
    }

    #[test]
    fn same_revision_and_options_coalesce_without_regressing_state() {
        let document = DocumentBuffer::from_text("# coalesce\n");
        let mut analysis = session(1);
        let job = prepare(&mut analysis, &document);
        let generation = job.generation();
        let second = must_ok(analysis.prepare(document.snapshot(), MarkdownOptions::default()));
        assert!(second.is_coalesced());
        assert_eq!(second.ticket().generation(), generation);
        assert!(matches!(
            analysis.state(),
            DocumentAnalysisState::Pending { .. }
        ));

        assert_eq!(analysis.accept(job.run()), ParseAcceptance::Accepted);
        let third = must_ok(analysis.prepare(document.snapshot(), MarkdownOptions::default()));
        assert!(third.is_coalesced());
        assert!(matches!(
            analysis.state(),
            DocumentAnalysisState::Ready { .. }
        ));
    }

    #[test]
    fn stale_foreign_and_duplicate_completions_never_replace_current_state() {
        let mut document = DocumentBuffer::from_text("# first\n");
        let mut analysis = session(1);
        let old = prepare(&mut analysis, &document);
        must_ok(append(&mut document, "\nnew"));
        let current = prepare(&mut analysis, &document);
        assert_eq!(analysis.accept(old.run()), ParseAcceptance::StaleRevision);

        let mut foreign = session(2);
        let foreign_completion = prepare(&mut foreign, &document).run();
        assert_eq!(
            analysis.accept(foreign_completion),
            ParseAcceptance::ForeignCoordinator
        );

        let completion = current.run();
        assert_eq!(
            analysis.accept(completion.clone()),
            ParseAcceptance::Accepted
        );
        let revision = analysis.current_revision();
        assert_eq!(analysis.accept(completion), ParseAcceptance::Duplicate);
        assert_eq!(analysis.current_revision(), revision);
    }

    #[test]
    #[ignore = "run through scripts/run-stability-soak.sh"]
    fn parse_generation_soak_accepts_only_latest_and_rejects_after_close() {
        let seed = std::env::var("UMARK_SOAK_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x554d_4152_4b14_0003);
        let mut document = DocumentBuffer::from_text("# soak\n");
        let mut analysis = session(70_000);
        let mut jobs = Vec::with_capacity(500);
        for index in 0..500 {
            jobs.push(prepare(&mut analysis, &document));
            must_ok(append(
                &mut document,
                &format!("\n- seed {seed} generation {index} 中文 😀"),
            ));
        }
        let latest = jobs.pop().unwrap_or_else(|| panic!("soak jobs missing"));
        for obsolete in jobs.into_iter().rev() {
            assert!(matches!(
                analysis.accept_classified(obsolete.run()),
                super::AnalysisCompletionAcceptance::StaleGeneration
                    | super::AnalysisCompletionAcceptance::StaleRevision
            ));
        }
        let current_revision = latest.revision();
        let completion = latest.run();
        assert_eq!(
            analysis.accept_classified(completion.clone()),
            super::AnalysisCompletionAcceptance::Accepted
        );
        assert_eq!(analysis.current_revision(), Some(current_revision));
        assert_eq!(
            analysis.accept_classified(completion),
            super::AnalysisCompletionAcceptance::Duplicate
        );

        let pending = prepare(&mut analysis, &document);
        let _ = analysis.close();
        assert_eq!(
            analysis.accept_classified(pending.run()),
            super::AnalysisCompletionAcceptance::StaleGeneration
        );
        eprintln!("ParseSoakF1 seed={seed} generations=501 latest=only closed=rejected");
    }

    #[test]
    fn newer_debounce_intent_rejects_old_completion_before_timer_fires() {
        let mut document = DocumentBuffer::from_text("# old\n");
        let mut analysis = session(1);
        let last_good = accept_initial(&mut analysis, &document);

        must_ok(append(&mut document, "\nintermediate revision"));
        let old = prepare(&mut analysis, &document);
        must_ok(append(&mut document, "\nnew committed revision"));
        let token = must_ok(analysis.issue_request_token(document.revision()));

        let foreign_document = DocumentBuffer::from_text("# foreign\n");
        let mut foreign = session(2);
        let foreign_completion = prepare(&mut foreign, &foreign_document).run();
        assert_eq!(
            analysis.accept_classified(foreign_completion),
            super::AnalysisCompletionAcceptance::ForeignCoordinator
        );

        assert_eq!(
            analysis.accept_classified(old.run()),
            super::AnalysisCompletionAcceptance::StaleRevision
        );
        assert_eq!(analysis.current_revision(), Some(last_good.revision));
        assert!(Arc::ptr_eq(
            &analysis
                .current_parsed()
                .unwrap_or_else(|| panic!("stale completion must retain the last good parse")),
            &last_good
        ));

        let snapshot = match document.committed_snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => panic!("committed test snapshot required: {error}"),
        };
        let prepared = must_ok(analysis.prepare_debounced_default(token, snapshot));
        let job = match prepared {
            AnalysisDebounceOutcome::Prepared(preparation) => scheduled(preparation),
            AnalysisDebounceOutcome::Rejected(reason) => {
                panic!("current debounce request was rejected: {reason:?}")
            }
        };
        assert_eq!(
            analysis.accept_classified(job.run()),
            super::AnalysisCompletionAcceptance::Accepted
        );
        assert_eq!(analysis.current_revision(), Some(document.revision()));
    }

    #[test]
    fn latest_error_preserves_last_good_and_later_success_clears_error() {
        let document = DocumentBuffer::from_text("# retained\n");
        let mut analysis = session(1);
        let good = accept_initial(&mut analysis, &document);

        let invalid_options = MarkdownOptions {
            sourcepos_chars: true,
            ..MarkdownOptions::default()
        };
        let failing = scheduled(must_ok(
            analysis.prepare(document.snapshot(), invalid_options),
        ));
        assert_eq!(analysis.accept(failing.run()), ParseAcceptance::Accepted);
        match analysis.state() {
            DocumentAnalysisState::Failed { last_good, .. } => {
                let retained = last_good
                    .as_ref()
                    .unwrap_or_else(|| panic!("failed state must preserve last good result"));
                assert!(Arc::ptr_eq(retained, &good));
            }
            state => panic!("expected failed state, got {state:?}"),
        }
        assert!(analysis.last_error().is_some());
        assert!(Arc::ptr_eq(
            &analysis
                .current_parsed()
                .unwrap_or_else(|| panic!("last good missing")),
            &good
        ));

        let recovered = prepare(&mut analysis, &document);
        assert_eq!(analysis.accept(recovered.run()), ParseAcceptance::Accepted);
        assert!(analysis.last_error().is_none());
        assert!(matches!(
            analysis.state(),
            DocumentAnalysisState::Ready { .. }
        ));
    }

    #[test]
    fn explicit_retry_schedules_a_new_generation_for_the_same_failed_revision() {
        let document = DocumentBuffer::from_text("# retry\n");
        let mut analysis = session(1);
        let invalid_options = MarkdownOptions {
            sourcepos_chars: true,
            ..MarkdownOptions::default()
        };
        let first = scheduled(must_ok(
            analysis.prepare(document.snapshot(), invalid_options.clone()),
        ));
        let first_generation = first.generation();
        assert_eq!(analysis.accept(first.run()), ParseAcceptance::Accepted);
        assert!(matches!(
            analysis.state(),
            DocumentAnalysisState::Failed { .. }
        ));

        let retry = scheduled(must_ok(
            analysis.retry(document.snapshot(), invalid_options),
        ));
        assert!(retry.generation() > first_generation);
        assert!(matches!(
            analysis.state(),
            DocumentAnalysisState::Pending { .. }
        ));
    }

    #[test]
    fn composition_snapshots_are_rejected_before_background_work() {
        let mut document = DocumentBuffer::from_text("abc");
        let before = Selection::collapsed_at(Utf8Offset::new(1), AnchorBias::After);
        let after = Selection::collapsed_at(Utf8Offset::new(4), AnchorBias::After);
        let edit = TransientEdit::new(
            TextEdit::new(SourceSpan::empty_at(Utf8Offset::new(1)), "中"),
            after,
            document.revision(),
        );
        must_ok(document.begin_composition(edit, before));

        let mut direct = session(1);
        let retained_token = must_ok(direct.issue_request_token(document.revision()));
        assert!(matches!(
            direct.prepare(document.snapshot(), MarkdownOptions::default()),
            Err(DocumentAnalysisError::ParseCoordinator(
                ParseCoordinatorError::TransientSnapshot { .. }
            ))
        ));
        assert_eq!(
            direct.validate_request_token(retained_token, &document.snapshot()),
            Some(AnalysisRequestRejection::CompositionInProgress),
            "failed immediate preparation must not partially clear debounce intent"
        );

        let mut debounced = session(2);
        let token = must_ok(debounced.issue_request_token(document.revision()));
        let outcome = must_ok(debounced.prepare_debounced(
            token,
            document.snapshot(),
            MarkdownOptions::default(),
        ));
        assert_eq!(
            outcome.rejection(),
            Some(AnalysisRequestRejection::CompositionInProgress)
        );
    }

    #[test]
    fn composition_cancel_after_in_flight_parse_schedules_fresh_same_revision_work() {
        let document = DocumentBuffer::from_text("before");
        let mut analysis = session(1);
        let abandoned = prepare(&mut analysis, &document);
        let abandoned_generation = abandoned.generation();

        assert_eq!(
            analysis.invalidate_pending_parse(),
            Some(ParseInvalidation::Invalidated)
        );
        assert!(matches!(analysis.state(), DocumentAnalysisState::Unparsed));

        let fresh = prepare(&mut analysis, &document);
        assert!(fresh.generation() > abandoned_generation);
        assert_eq!(
            analysis.accept(abandoned.run()),
            ParseAcceptance::StaleGeneration
        );
        assert_eq!(analysis.accept(fresh.run()), ParseAcceptance::Accepted);
        assert_eq!(analysis.current_revision(), Some(document.revision()));
    }

    #[test]
    fn close_invalidates_pending_work_and_rejects_late_completion() {
        let document = DocumentBuffer::from_text("# closing\n");
        let mut analysis = session(1);
        let job = prepare(&mut analysis, &document);
        assert_eq!(analysis.close(), Some(ParseInvalidation::Invalidated));
        assert!(analysis.is_closed());
        assert_eq!(analysis.accept(job.run()), ParseAcceptance::StaleGeneration);
        assert!(matches!(
            analysis.prepare(document.snapshot(), MarkdownOptions::default()),
            Err(DocumentAnalysisError::Closed { .. })
        ));
    }

    #[test]
    fn debounce_rejects_stale_foreign_revision_and_cancelled_tokens() {
        let mut document = DocumentBuffer::from_text("# debounce\n");
        let mut analysis = session(1);
        let first = must_ok(analysis.issue_request_token(document.revision()));
        let second = must_ok(analysis.issue_request_token(document.revision()));
        assert_eq!(
            must_ok(analysis.prepare_debounced(
                first,
                document.snapshot(),
                MarkdownOptions::default()
            ))
            .rejection(),
            Some(AnalysisRequestRejection::StaleSequence)
        );

        let mut other = session(2);
        let foreign = must_ok(other.issue_request_token(document.revision()));
        assert_eq!(
            analysis.validate_request_token(foreign, &document.snapshot()),
            Some(AnalysisRequestRejection::ForeignSession)
        );

        must_ok(append(&mut document, "x"));
        assert_eq!(
            analysis.validate_request_token(second, &document.snapshot()),
            Some(AnalysisRequestRejection::StaleRevision)
        );

        let current = must_ok(analysis.issue_request_token(document.revision()));
        analysis.invalidate_debounced_request();
        assert_eq!(
            analysis.validate_request_token(current, &document.snapshot()),
            Some(AnalysisRequestRejection::StaleSequence)
        );
    }

    #[test]
    fn valid_debounce_prepares_and_coalesces_through_the_same_coordinator() {
        let document = DocumentBuffer::from_text("# ready\n");
        let mut analysis = session(1);
        let token = must_ok(analysis.issue_request_token(document.revision()));
        let first = must_ok(analysis.prepare_debounced(
            token,
            document.snapshot(),
            MarkdownOptions::default(),
        ));
        let job = match first {
            AnalysisDebounceOutcome::Prepared(preparation) => scheduled(preparation),
            AnalysisDebounceOutcome::Rejected(reason) => {
                panic!("valid debounce was rejected: {reason:?}")
            }
        };
        let second = must_ok(analysis.prepare_debounced(
            token,
            document.snapshot(),
            MarkdownOptions::default(),
        ));
        assert!(matches!(
            second.preparation(),
            Some(ParsePreparation::Coalesced(_))
        ));
        assert_eq!(analysis.accept(job.run()), ParseAcceptance::Accepted);
    }

    #[test]
    fn twenty_rapid_edits_accept_only_the_latest_generation() {
        let mut document = DocumentBuffer::from_text("# rapid\n");
        let mut analysis = session(1);
        let mut jobs = Vec::new();
        for _ in 0..20 {
            must_ok(append(&mut document, "x"));
            jobs.push(prepare(&mut analysis, &document));
        }
        let final_revision = document.revision();
        let last = match jobs.pop() {
            Some(job) => job,
            None => panic!("rapid edit test must schedule jobs"),
        };
        for obsolete in jobs {
            assert_ne!(analysis.accept(obsolete.run()), ParseAcceptance::Accepted);
        }
        assert_eq!(analysis.accept(last.run()), ParseAcceptance::Accepted);
        assert_eq!(analysis.current_revision(), Some(final_revision));
    }

    #[test]
    fn ten_mib_parse_is_accepted_without_source_in_session_debug() {
        let secret = "source-secret-that-must-not-appear-in-session-debug";
        let mut source = String::from("# Large\n\n");
        source.push_str(secret);
        source.push_str(&"a".repeat(10 * 1024 * 1024));
        let document = DocumentBuffer::from_text(&source);
        let mut analysis = session(1);
        let job = prepare(&mut analysis, &document);
        assert_eq!(analysis.accept(job.run()), ParseAcceptance::Accepted);
        assert_eq!(analysis.current_revision(), Some(document.revision()));
        let debug = format!("{analysis:?}");
        assert!(!debug.contains(secret));
        assert!(!debug.contains(&"a".repeat(1024)));
    }

    #[test]
    fn obsolete_ten_mib_completion_is_rejected() {
        let source = "b".repeat(10 * 1024 * 1024);
        let mut document = DocumentBuffer::from_text(&source);
        let mut analysis = session(1);
        let obsolete = prepare(&mut analysis, &document);
        must_ok(append(&mut document, "\nnew revision"));
        let current = prepare(&mut analysis, &document);
        assert_eq!(
            analysis.accept(obsolete.run()),
            ParseAcceptance::StaleRevision
        );
        assert_eq!(analysis.accept(current.run()), ParseAcceptance::Accepted);
        assert_eq!(analysis.current_revision(), Some(document.revision()));
    }

    #[test]
    fn outline_queries_follow_source_order_and_preserve_jump_levels() {
        let source = "intro\n\n# One\n\nbody\n\n### Three\n\ntext\n\n## Two\n\nend\n";
        let document = DocumentBuffer::from_text(source);
        let mut analysis = session(1);
        accept_initial(&mut analysis, &document);
        let outline = analysis
            .outline()
            .unwrap_or_else(|| panic!("outline missing"));
        assert_eq!(outline.items.len(), 1);
        assert_eq!(outline.items[0].children.len(), 2);
        assert_eq!(outline.items[0].children[0].title, "Three");
        assert_eq!(outline.items[0].children[1].title, "Two");

        let one = &outline.items[0];
        let three = &one.children[0];
        let two = &one.children[1];
        assert_eq!(
            analysis
                .heading_for_source_offset(Utf8Offset::new(0))
                .map(|item| item.title.as_str()),
            None
        );
        assert_eq!(
            analysis
                .heading_for_source_offset(three.span.start())
                .map(|item| item.heading_id),
            Some(three.heading_id)
        );

        let flattened = analysis.flattened_outline();
        assert_eq!(
            flattened
                .iter()
                .map(|entry| (entry.title.as_str(), entry.level))
                .collect::<Vec<_>>(),
            vec![("One", 1), ("Three", 3), ("Two", 2)]
        );
        assert_eq!(
            analysis.reveal_for_anchor("three"),
            flattened.get(1).map(|entry| entry.reveal)
        );
        assert_eq!(
            analysis.reveal_for_source_offset(three.span.start()),
            flattened.get(1).map(|entry| entry.reveal)
        );
        assert_eq!(
            analysis
                .heading_for_source_offset(Utf8Offset::new(source.len()))
                .map(|item| item.heading_id),
            Some(two.heading_id)
        );
        assert_eq!(
            analysis
                .previous_heading(three.span.start())
                .map(|item| item.heading_id),
            Some(one.heading_id)
        );
        assert_eq!(
            analysis
                .next_heading(one.span.start())
                .map(|item| item.heading_id),
            Some(three.heading_id)
        );
        assert_eq!(
            analysis
                .outline_item_for_node(two.heading_id)
                .map(|item| item.title.as_str()),
            Some("Two")
        );
    }

    #[test]
    fn no_headings_has_empty_queries() {
        let document = DocumentBuffer::from_text("plain body only");
        let mut analysis = session(1);
        accept_initial(&mut analysis, &document);
        assert!(
            analysis
                .current_outline()
                .is_some_and(|outline| outline.items.is_empty())
        );
        assert_eq!(analysis.heading_for_source_offset(Utf8Offset::new(4)), None);
        assert_eq!(analysis.previous_heading(Utf8Offset::new(4)), None);
        assert_eq!(analysis.next_heading(Utf8Offset::new(4)), None);
    }

    #[test]
    fn duplicate_headings_keep_distinct_nodes_anchors_and_reveal_requests() {
        let document = DocumentBuffer::from_text("# Same\n\n# Same\n");
        let mut analysis = session(1);
        accept_initial(&mut analysis, &document);
        let outline = analysis
            .current_outline()
            .unwrap_or_else(|| panic!("outline missing"));
        assert_eq!(outline.items.len(), 2);
        let first = &outline.items[0];
        let second = &outline.items[1];
        assert_ne!(first.heading_id, second.heading_id);
        assert_ne!(first.anchor, second.anchor);
        let reveal = analysis
            .preview_reveal_request(second.heading_id)
            .unwrap_or_else(|| panic!("reveal request missing"));
        assert_eq!(reveal.heading_id, second.heading_id);
        assert_eq!(reveal.source_span, second.span);
    }

    #[test]
    fn invalidating_pending_work_restores_last_good_state() {
        let mut document = DocumentBuffer::from_text("# good\n");
        let mut analysis = session(1);
        let good = accept_initial(&mut analysis, &document);
        must_ok(append(&mut document, "changed"));
        let pending = prepare(&mut analysis, &document);
        assert_eq!(
            analysis.invalidate(pending.ticket()),
            ParseInvalidation::Invalidated
        );
        match analysis.state() {
            DocumentAnalysisState::Ready { parsed } => assert!(Arc::ptr_eq(parsed, &good)),
            state => panic!("expected restored ready state, got {state:?}"),
        }
        assert_eq!(
            analysis.accept(pending.run()),
            ParseAcceptance::StaleGeneration
        );
    }

    #[test]
    fn diagnostics_report_pending_accepted_error_and_last_good_state() {
        let document = DocumentBuffer::from_text("# diagnostic\n");
        let mut analysis = session(1);
        let pending = prepare(&mut analysis, &document);
        let pending_diagnostics = analysis.analysis_diagnostics();
        assert_eq!(
            pending_diagnostics.pending_generation,
            Some(pending.generation())
        );
        assert_eq!(
            pending_diagnostics.pending_revision,
            Some(pending.revision())
        );
        assert_eq!(pending_diagnostics.accepted_revision, None);
        assert!(!pending_diagnostics.closed);
        assert_eq!(analysis.accept(pending.run()), ParseAcceptance::Accepted);

        let invalid_options = MarkdownOptions {
            sourcepos_chars: true,
            ..MarkdownOptions::default()
        };
        let failing = scheduled(must_ok(
            analysis.prepare(document.snapshot(), invalid_options),
        ));
        assert_eq!(analysis.accept(failing.run()), ParseAcceptance::Accepted);
        let diagnostics = analysis.analysis_diagnostics();
        assert_eq!(diagnostics.accepted_revision, Some(document.revision()));
        assert_eq!(diagnostics.last_good_revision, Some(document.revision()));
        assert!(diagnostics.last_error.is_some());
        assert!(!format!("{diagnostics:?}").contains("sourcepos_chars=true"));
    }

    #[test]
    fn request_sequence_exhaustion_is_explicit_and_non_wrapping() {
        let mut analysis = session(1);
        analysis.next_request_sequence = u64::MAX;
        assert_eq!(
            analysis.issue_request_token(umark_document::DocumentRevision::INITIAL),
            Err(DocumentAnalysisError::RequestSequenceExhausted {
                session_id: session_id(1)
            })
        );
    }

    #[test]
    fn analysis_session_and_public_results_cross_thread_boundaries() {
        fn assert_send_sync<T: Send + Sync + 'static>() {}
        assert_send_sync::<DocumentAnalysisSession>();
        assert_send_sync::<super::AnalysisRequestToken>();
        assert_send_sync::<super::PreviewRevealRequest>();
        assert_send_sync::<super::DocumentAnalysisDiagnostics>();
    }
}
