//! Renderer-side document-session state and stale-load arbitration.
//!
//! The coordinator is pure state: callers perform canonicalization and file
//! loading on a blocking executor, then submit the original ticket before
//! creating GPUI entities on the main context.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{AppContext, Entity};
use umark_document::{DocumentBuffer, FileIoError, FileRevision};
use umark_source_editor::SourceEditor;
use umark_workspace::{DocumentSessionId, TabDescriptor};

/// Monotonic identity for one document load attempt.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DocumentLoadGeneration(u64);

impl DocumentLoadGeneration {
    /// Returns the process-local generation number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Identity that must travel unchanged through a background file load.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentLoadTicket {
    coordinator_id: u64,
    request_id: u64,
    session_id: DocumentSessionId,
    generation: DocumentLoadGeneration,
    canonical_path: PathBuf,
}

impl DocumentLoadTicket {
    /// Returns the tab session that owns the result.
    #[must_use]
    pub const fn session_id(&self) -> DocumentSessionId {
        self.session_id
    }

    /// Returns the generation represented by the ticket.
    #[must_use]
    pub const fn generation(&self) -> DocumentLoadGeneration {
        self.generation
    }

    /// Returns the lossless canonical path identity.
    #[must_use]
    pub fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }
}

/// Result of scheduling a canonical document path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DocumentLoadPreparation {
    /// The caller must start one background load with this ticket.
    Spawn(DocumentLoadTicket),
    /// An identical canonical path is already loading.
    Coalesced(DocumentLoadTicket),
}

/// Classification applied when a background result returns to the UI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentLoadAcceptance {
    /// The current unique result may update this session.
    Accepted(DocumentSessionId),
    /// A retry or later request superseded this result.
    StaleGeneration,
    /// The ticket came from another coordinator instance.
    ForeignCoordinator,
    /// The exact result was already accepted.
    Duplicate,
    /// The owning tab closed while the load was running.
    Closed,
}

/// Checked coordinator for concurrent renderer-side document loads.
///
/// Canonical paths coalesce while in flight. Closing a session permanently
/// rejects its late result, and forced retry advances the generation so older
/// work cannot replace newer state.
#[derive(Debug)]
pub struct DocumentLoadCoordinator {
    coordinator_id: u64,
    generation: u64,
    request_id: u64,
    by_path: HashMap<PathBuf, DocumentLoadTicket>,
    by_session: HashMap<DocumentSessionId, DocumentLoadTicket>,
    last_accepted: HashMap<DocumentSessionId, (DocumentLoadGeneration, u64)>,
    closed: HashSet<DocumentSessionId>,
}

static NEXT_LOAD_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

impl DocumentLoadCoordinator {
    /// Creates an independent load coordinator with a checked identity.
    pub fn new() -> Result<Self, DocumentSessionError> {
        let coordinator_id = NEXT_LOAD_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .map_err(|_| DocumentSessionError::IdentityExhausted {
                identity: "document-load-coordinator",
            })?;
        Ok(Self {
            coordinator_id,
            generation: 0,
            request_id: 0,
            by_path: HashMap::new(),
            by_session: HashMap::new(),
            last_accepted: HashMap::new(),
            closed: HashSet::new(),
        })
    }

    /// Prepares or coalesces a load for one canonical path.
    pub fn prepare(
        &mut self,
        session_id: DocumentSessionId,
        canonical_path: PathBuf,
    ) -> Result<DocumentLoadPreparation, DocumentSessionError> {
        self.prepare_inner(session_id, canonical_path, false)
    }

    /// Forces a new generation for a failed or otherwise retried session.
    pub fn prepare_retry(
        &mut self,
        session_id: DocumentSessionId,
        canonical_path: PathBuf,
    ) -> Result<DocumentLoadPreparation, DocumentSessionError> {
        self.prepare_inner(session_id, canonical_path, true)
    }

    fn prepare_inner(
        &mut self,
        session_id: DocumentSessionId,
        canonical_path: PathBuf,
        force: bool,
    ) -> Result<DocumentLoadPreparation, DocumentSessionError> {
        if self.closed.contains(&session_id) {
            return Err(DocumentSessionError::SessionClosed { session_id });
        }
        if let Some(existing) = self.by_path.get(&canonical_path)
            && (!force || existing.session_id != session_id)
        {
            return Ok(DocumentLoadPreparation::Coalesced(existing.clone()));
        }
        if let Some(existing) = self.by_session.get(&session_id)
            && existing.canonical_path != canonical_path
        {
            return Err(DocumentSessionError::SessionPathChanged {
                session_id,
                expected: existing.canonical_path.clone(),
                actual: canonical_path,
            });
        }

        self.generation =
            self.generation
                .checked_add(1)
                .ok_or(DocumentSessionError::IdentityExhausted {
                    identity: "document-load-generation",
                })?;
        self.request_id =
            self.request_id
                .checked_add(1)
                .ok_or(DocumentSessionError::IdentityExhausted {
                    identity: "document-load-request",
                })?;
        let ticket = DocumentLoadTicket {
            coordinator_id: self.coordinator_id,
            request_id: self.request_id,
            session_id,
            generation: DocumentLoadGeneration(self.generation),
            canonical_path: canonical_path.clone(),
        };
        if let Some(previous) = self.by_session.insert(session_id, ticket.clone()) {
            self.by_path.remove(&previous.canonical_path);
        }
        self.by_path.insert(canonical_path, ticket.clone());
        Ok(DocumentLoadPreparation::Spawn(ticket))
    }

    /// Rejects foreign, stale, duplicate, and closed-tab results.
    #[must_use]
    pub fn accept(&mut self, ticket: &DocumentLoadTicket) -> DocumentLoadAcceptance {
        if ticket.coordinator_id != self.coordinator_id {
            return DocumentLoadAcceptance::ForeignCoordinator;
        }
        if self.closed.contains(&ticket.session_id) {
            return DocumentLoadAcceptance::Closed;
        }
        let completion_key = (ticket.generation, ticket.request_id);
        if self.last_accepted.get(&ticket.session_id) == Some(&completion_key) {
            return DocumentLoadAcceptance::Duplicate;
        }
        let is_current = self
            .by_session
            .get(&ticket.session_id)
            .is_some_and(|current| {
                current.generation == ticket.generation && current.request_id == ticket.request_id
            });
        if !is_current {
            return DocumentLoadAcceptance::StaleGeneration;
        }

        self.by_session.remove(&ticket.session_id);
        if self
            .by_path
            .get(&ticket.canonical_path)
            .is_some_and(|current| {
                current.generation == ticket.generation && current.request_id == ticket.request_id
            })
        {
            self.by_path.remove(&ticket.canonical_path);
        }
        self.last_accepted.insert(ticket.session_id, completion_key);
        DocumentLoadAcceptance::Accepted(ticket.session_id)
    }

    /// Closes a session and invalidates any result still in flight.
    pub fn close(&mut self, session_id: DocumentSessionId) {
        self.closed.insert(session_id);
        if let Some(ticket) = self.by_session.remove(&session_id)
            && self
                .by_path
                .get(&ticket.canonical_path)
                .is_some_and(|current| {
                    current.generation == ticket.generation
                        && current.request_id == ticket.request_id
                })
        {
            self.by_path.remove(&ticket.canonical_path);
        }
    }

    /// Returns the number of unique canonical paths currently loading.
    #[must_use]
    pub fn in_flight_count(&self) -> usize {
        self.by_path.len()
    }
}

/// Product-safe category shown for a failed document open.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentOpenErrorKind {
    /// The selected file disappeared before or during loading.
    NotFound,
    /// The process cannot read the selected file.
    PermissionDenied,
    /// The file is not valid UTF-8.
    InvalidUtf8 {
        /// Absolute byte offset before the invalid sequence.
        valid_up_to: usize,
        /// Invalid sequence length, if known.
        error_len: Option<usize>,
    },
    /// The regular file exceeds the bounded load size.
    FileTooLarge {
        /// Observed byte count.
        actual_bytes: u64,
        /// Accepted byte limit.
        max_bytes: u64,
    },
    /// Symbolic-link file targets are intentionally rejected.
    SymbolicLink,
    /// The path does not identify a regular file.
    NotRegularFile,
    /// The file changed while its bytes were being read.
    ChangedDuringRead,
    /// The supplied path cannot be used as a file target.
    InvalidPath,
    /// Another I/O category occurred while opening or reading.
    Io(io::ErrorKind),
    /// A save-only or otherwise impossible error reached the open boundary.
    Unexpected,
}

/// Sanitized failure data suitable for a document error surface.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentOpenErrorView {
    kind: DocumentOpenErrorKind,
    path: Option<PathBuf>,
}

impl DocumentOpenErrorView {
    /// Maps a typed document I/O failure without exposing a Rust debug dump or
    /// retaining any file contents.
    #[must_use]
    pub fn from_file_io(error: &FileIoError) -> Self {
        match error {
            FileIoError::InvalidTargetPath { path } => {
                Self::new(DocumentOpenErrorKind::InvalidPath, Some(path.clone()))
            }
            FileIoError::SymbolicLinkTarget { path } => {
                Self::new(DocumentOpenErrorKind::SymbolicLink, Some(path.clone()))
            }
            FileIoError::NonRegularTarget { path } => {
                Self::new(DocumentOpenErrorKind::NotRegularFile, Some(path.clone()))
            }
            FileIoError::ChangedDuringRead { path } => {
                Self::new(DocumentOpenErrorKind::ChangedDuringRead, Some(path.clone()))
            }
            FileIoError::FileTooLarge {
                path,
                actual_bytes,
                max_bytes,
            } => Self::new(
                DocumentOpenErrorKind::FileTooLarge {
                    actual_bytes: *actual_bytes,
                    max_bytes: *max_bytes,
                },
                Some(path.clone()),
            ),
            FileIoError::InvalidUtf8 {
                path,
                valid_up_to,
                error_len,
            } => Self::new(
                DocumentOpenErrorKind::InvalidUtf8 {
                    valid_up_to: *valid_up_to,
                    error_len: *error_len,
                },
                Some(path.clone()),
            ),
            FileIoError::Io { path, source, .. } => {
                let kind = match source.kind() {
                    io::ErrorKind::NotFound => DocumentOpenErrorKind::NotFound,
                    io::ErrorKind::PermissionDenied => DocumentOpenErrorKind::PermissionDenied,
                    other => DocumentOpenErrorKind::Io(other),
                };
                Self::new(kind, Some(path.clone()))
            }
            FileIoError::UnsupportedEncoding { path, .. }
            | FileIoError::PreconditionFailed { path, .. }
            | FileIoError::TemporaryNameExhausted { path, .. }
            | FileIoError::CommittedButDirectorySyncFailed { path, .. }
            | FileIoError::RemovedButDirectorySyncFailed { path, .. } => {
                Self::new(DocumentOpenErrorKind::Unexpected, Some(path.clone()))
            }
            FileIoError::FileLengthOverflow { path } => {
                Self::new(DocumentOpenErrorKind::Unexpected, Some(path.clone()))
            }
            FileIoError::TransientSnapshot { .. } => {
                Self::new(DocumentOpenErrorKind::Unexpected, None)
            }
            FileIoError::CleanupAfterFailure { target, .. } => {
                Self::new(DocumentOpenErrorKind::Unexpected, Some(target.clone()))
            }
        }
    }

    /// Constructs a sanitized error for boundaries with an equivalent failure.
    #[must_use]
    pub const fn new(kind: DocumentOpenErrorKind, path: Option<PathBuf>) -> Self {
        Self { kind, path }
    }

    /// Returns the stable presentation category.
    #[must_use]
    pub const fn kind(&self) -> DocumentOpenErrorKind {
        self.kind
    }

    /// Returns the affected lossless path, when known.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Returns concise user-facing copy for the error surface.
    #[must_use]
    pub const fn message(&self) -> &'static str {
        match self.kind {
            DocumentOpenErrorKind::NotFound => "The file no longer exists.",
            DocumentOpenErrorKind::PermissionDenied => {
                "Umark does not have permission to read this file."
            }
            DocumentOpenErrorKind::InvalidUtf8 { .. } => "This file is not valid UTF-8.",
            DocumentOpenErrorKind::FileTooLarge { .. } => {
                "This file exceeds Umark's 64 MiB open limit."
            }
            DocumentOpenErrorKind::SymbolicLink => {
                "Umark does not open symbolic-link file targets."
            }
            DocumentOpenErrorKind::NotRegularFile => "This path is not a regular file.",
            DocumentOpenErrorKind::ChangedDuringRead => {
                "The file changed while Umark was opening it."
            }
            DocumentOpenErrorKind::InvalidPath => "This path cannot be opened as a file.",
            DocumentOpenErrorKind::Io(_) => "Umark could not read this file.",
            DocumentOpenErrorKind::Unexpected => "Umark could not open this file.",
        }
    }
}

/// Loaded renderer state for one real document tab.
#[derive(Clone, Debug)]
pub struct ReadyDocumentSession {
    document: Entity<DocumentBuffer>,
    source_editor: Entity<SourceEditor>,
    file_revision: FileRevision,
}

impl ReadyDocumentSession {
    /// Binds a document and editor only when the editor references that exact
    /// document entity.
    ///
    /// # Errors
    ///
    /// Returns [`DocumentSessionError::MismatchedDocumentEntity`] without
    /// constructing state when a second document entity was supplied to the
    /// editor.
    pub fn try_new<C: AppContext>(
        document: Entity<DocumentBuffer>,
        source_editor: Entity<SourceEditor>,
        file_revision: FileRevision,
        cx: &C,
    ) -> Result<Self, DocumentSessionError> {
        let (editor_document_id, read_only) = source_editor.read_with(cx, |editor, _| {
            (editor.document().entity_id(), editor.is_read_only())
        });
        if editor_document_id != document.entity_id() {
            return Err(DocumentSessionError::MismatchedDocumentEntity);
        }
        if !read_only {
            return Err(DocumentSessionError::SourceEditorNotReadOnly);
        }
        Ok(Self {
            document,
            source_editor,
            file_revision,
        })
    }

    /// Returns the sole UI text entity for the session.
    #[must_use]
    pub const fn document(&self) -> &Entity<DocumentBuffer> {
        &self.document
    }

    /// Returns the editor bound to [`Self::document`].
    #[must_use]
    pub const fn source_editor(&self) -> &Entity<SourceEditor> {
        &self.source_editor
    }

    /// Returns the disk-byte identity captured during load.
    #[must_use]
    pub const fn file_revision(&self) -> FileRevision {
        self.file_revision
    }
}

/// Current loading state for a UI document session.
#[derive(Clone, Debug)]
pub enum DocumentLoadState {
    /// A background load owns this generation.
    Loading(DocumentLoadTicket),
    /// The document and its one editor entity are ready.
    Ready {
        /// Generation whose bytes were accepted.
        generation: DocumentLoadGeneration,
        /// Renderer entities and file revision.
        session: ReadyDocumentSession,
    },
    /// The accepted generation failed with safe presentation data.
    Failed {
        /// Generation whose error was accepted.
        generation: DocumentLoadGeneration,
        /// Sanitized user-facing failure.
        error: DocumentOpenErrorView,
    },
}

/// One real tab's descriptor and renderer-owned load state.
#[derive(Clone, Debug)]
pub struct UiDocumentSession {
    /// Renderer-neutral tab identity and canonical path.
    pub descriptor: TabDescriptor,
    /// Loading, ready, or failed renderer state.
    pub load_state: DocumentLoadState,
}

impl UiDocumentSession {
    /// Creates a loading session after verifying ticket identity and path.
    pub fn loading(
        descriptor: TabDescriptor,
        ticket: DocumentLoadTicket,
    ) -> Result<Self, DocumentSessionError> {
        validate_ticket(&descriptor, &ticket)?;
        Ok(Self {
            descriptor,
            load_state: DocumentLoadState::Loading(ticket),
        })
    }

    /// Starts a newer loading attempt without replacing the descriptor.
    pub fn begin_retry(&mut self, ticket: DocumentLoadTicket) -> Result<(), DocumentSessionError> {
        validate_ticket(&self.descriptor, &ticket)?;
        self.load_state = DocumentLoadState::Loading(ticket);
        Ok(())
    }

    /// Applies ready entities only to the matching loading generation.
    pub fn apply_ready(
        &mut self,
        generation: DocumentLoadGeneration,
        session: ReadyDocumentSession,
    ) -> SessionTransition {
        if !self.is_loading_generation(generation) {
            return SessionTransition::StaleGeneration;
        }
        self.load_state = DocumentLoadState::Ready {
            generation,
            session,
        };
        SessionTransition::Applied
    }

    /// Applies a safe error only to the matching loading generation.
    pub fn apply_failed(
        &mut self,
        generation: DocumentLoadGeneration,
        error: DocumentOpenErrorView,
    ) -> SessionTransition {
        if !self.is_loading_generation(generation) {
            return SessionTransition::StaleGeneration;
        }
        self.load_state = DocumentLoadState::Failed { generation, error };
        SessionTransition::Applied
    }

    fn is_loading_generation(&self, generation: DocumentLoadGeneration) -> bool {
        matches!(
            &self.load_state,
            DocumentLoadState::Loading(ticket) if ticket.generation == generation
        )
    }
}

fn validate_ticket(
    descriptor: &TabDescriptor,
    ticket: &DocumentLoadTicket,
) -> Result<(), DocumentSessionError> {
    if descriptor.id != ticket.session_id {
        return Err(DocumentSessionError::TicketSessionMismatch {
            expected: descriptor.id,
            actual: ticket.session_id,
        });
    }
    if descriptor.canonical_path != ticket.canonical_path {
        return Err(DocumentSessionError::SessionPathChanged {
            session_id: descriptor.id,
            expected: descriptor.canonical_path.clone(),
            actual: ticket.canonical_path.clone(),
        });
    }
    Ok(())
}

/// Whether a generation-specific UI state transition was applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionTransition {
    /// The session was still loading this generation.
    Applied,
    /// The session had already moved to another generation or terminal state.
    StaleGeneration,
}

/// Renderer-session invariant failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DocumentSessionError {
    /// A checked process-local counter was exhausted.
    IdentityExhausted {
        /// Counter that could not advance.
        identity: &'static str,
    },
    /// A closed process-local session ID was incorrectly reused.
    SessionClosed {
        /// Closed session.
        session_id: DocumentSessionId,
    },
    /// One session was associated with two canonical paths.
    SessionPathChanged {
        /// Affected session.
        session_id: DocumentSessionId,
        /// Original canonical path.
        expected: PathBuf,
        /// Rejected canonical path.
        actual: PathBuf,
    },
    /// A ticket belongs to another tab session.
    TicketSessionMismatch {
        /// Descriptor session.
        expected: DocumentSessionId,
        /// Ticket session.
        actual: DocumentSessionId,
    },
    /// The Source Editor was constructed over a different document entity.
    MismatchedDocumentEntity,
    /// A real-file Source Editor was not switched to read-only before binding.
    SourceEditorNotReadOnly,
}

impl fmt::Display for DocumentSessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IdentityExhausted { identity } => {
                write!(formatter, "{identity} identity space is exhausted")
            }
            Self::SessionClosed { session_id } => {
                write!(formatter, "document session {} is closed", session_id.get())
            }
            Self::SessionPathChanged {
                session_id,
                expected,
                actual,
            } => write!(
                formatter,
                "document session {} path changed from {expected:?} to {actual:?}",
                session_id.get()
            ),
            Self::TicketSessionMismatch { expected, actual } => write!(
                formatter,
                "document load ticket belongs to session {}, expected {}",
                actual.get(),
                expected.get()
            ),
            Self::MismatchedDocumentEntity => formatter.write_str(
                "source editor and document session reference different document entities",
            ),
            Self::SourceEditorNotReadOnly => {
                formatter.write_str("real-file source editor must be read-only")
            }
        }
    }
}

impl std::error::Error for DocumentSessionError {}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    fn session(value: u64) -> Result<DocumentSessionId, umark_workspace::WorkspaceError> {
        DocumentSessionId::try_new(value)
    }

    fn spawned(preparation: DocumentLoadPreparation) -> Result<DocumentLoadTicket, io::Error> {
        match preparation {
            DocumentLoadPreparation::Spawn(ticket) => Ok(ticket),
            DocumentLoadPreparation::Coalesced(_) => {
                Err(io::Error::other("expected a spawned load"))
            }
        }
    }

    fn descriptor(id: DocumentSessionId, name: &str) -> TabDescriptor {
        TabDescriptor {
            id,
            path: PathBuf::from(format!("/display/{name}")),
            canonical_path: PathBuf::from(format!("/canonical/{name}")),
            title: OsString::from(name),
        }
    }

    #[test]
    fn duplicate_canonical_path_coalesces() -> Result<(), Box<dyn std::error::Error>> {
        let mut coordinator = DocumentLoadCoordinator::new()?;
        let first = spawned(coordinator.prepare(session(1)?, PathBuf::from("/same.md"))?)?;
        let second = coordinator.prepare(session(2)?, PathBuf::from("/same.md"))?;
        assert_eq!(second, DocumentLoadPreparation::Coalesced(first.clone()));
        assert_eq!(coordinator.in_flight_count(), 1);
        Ok(())
    }

    #[test]
    fn retry_rejects_stale_result_and_accepts_latest_once() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut coordinator = DocumentLoadCoordinator::new()?;
        let id = session(1)?;
        let path = PathBuf::from("/note.md");
        let first = spawned(coordinator.prepare(id, path.clone())?)?;
        let second = spawned(coordinator.prepare_retry(id, path)?)?;
        assert_eq!(
            coordinator.accept(&first),
            DocumentLoadAcceptance::StaleGeneration
        );
        assert_eq!(
            coordinator.accept(&second),
            DocumentLoadAcceptance::Accepted(id)
        );
        assert_eq!(
            coordinator.accept(&second),
            DocumentLoadAcceptance::Duplicate
        );
        Ok(())
    }

    #[test]
    fn closed_session_rejects_late_result_and_reuse() -> Result<(), Box<dyn std::error::Error>> {
        let mut coordinator = DocumentLoadCoordinator::new()?;
        let id = session(1)?;
        let ticket = spawned(coordinator.prepare(id, PathBuf::from("/note.md"))?)?;
        coordinator.close(id);
        assert_eq!(coordinator.accept(&ticket), DocumentLoadAcceptance::Closed);
        assert!(matches!(
            coordinator.prepare(id, PathBuf::from("/note.md")),
            Err(DocumentSessionError::SessionClosed { .. })
        ));
        Ok(())
    }

    #[test]
    fn foreign_coordinator_result_is_rejected() -> Result<(), Box<dyn std::error::Error>> {
        let mut first = DocumentLoadCoordinator::new()?;
        let mut second = DocumentLoadCoordinator::new()?;
        let ticket = spawned(first.prepare(session(1)?, PathBuf::from("/note.md"))?)?;
        assert_eq!(
            second.accept(&ticket),
            DocumentLoadAcceptance::ForeignCoordinator
        );
        Ok(())
    }

    #[test]
    fn session_transitions_only_matching_generation() -> Result<(), Box<dyn std::error::Error>> {
        let mut coordinator = DocumentLoadCoordinator::new()?;
        let id = session(1)?;
        let descriptor = descriptor(id, "note.md");
        let ticket = spawned(coordinator.prepare(id, descriptor.canonical_path.clone())?)?;
        let mut ui_session = UiDocumentSession::loading(descriptor, ticket.clone())?;
        let stale = DocumentLoadGeneration(ticket.generation().get() + 1);
        let error = DocumentOpenErrorView::new(DocumentOpenErrorKind::NotFound, None);
        assert_eq!(
            ui_session.apply_failed(stale, error.clone()),
            SessionTransition::StaleGeneration
        );
        assert!(matches!(
            ui_session.load_state,
            DocumentLoadState::Loading(_)
        ));
        assert_eq!(
            ui_session.apply_failed(ticket.generation(), error),
            SessionTransition::Applied
        );
        assert!(matches!(
            ui_session.load_state,
            DocumentLoadState::Failed { .. }
        ));
        Ok(())
    }

    #[test]
    fn error_view_preserves_typed_utf8_and_size_details() {
        let utf8 = FileIoError::InvalidUtf8 {
            path: PathBuf::from("/bad.md"),
            valid_up_to: 17,
            error_len: Some(2),
        };
        let utf8_view = DocumentOpenErrorView::from_file_io(&utf8);
        assert_eq!(
            utf8_view.kind(),
            DocumentOpenErrorKind::InvalidUtf8 {
                valid_up_to: 17,
                error_len: Some(2),
            }
        );

        let large = FileIoError::FileTooLarge {
            path: PathBuf::from("/large.md"),
            actual_bytes: 65,
            max_bytes: 64,
        };
        assert_eq!(
            DocumentOpenErrorView::from_file_io(&large).kind(),
            DocumentOpenErrorKind::FileTooLarge {
                actual_bytes: 65,
                max_bytes: 64,
            }
        );
    }
}
