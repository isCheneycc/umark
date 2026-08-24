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
use umark_document::{
    DocumentBuffer, DocumentReloadOutcome, DocumentRevision, FileIoError, LoadedDocument,
    RecoveryId, Selection, Utf8Offset,
};
use umark_preview::NativePreview;
use umark_source_editor::SourceEditor;
use umark_workspace::{
    DocumentAnalysisSession, DocumentOutlineEntry, DocumentPersistenceSession, DocumentSaveError,
    DocumentSessionId, PreviewRevealRequest, TabDescriptor,
};

use crate::split_layout::SplitRatio;

/// Per-tab product presentation over the same Source and Preview entities.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum DocumentViewMode {
    /// Formal Source Editor surface.
    #[default]
    Source,
    /// Native GPUI Markdown Preview surface.
    Preview,
    /// The existing Source and Preview entities side by side.
    Split,
}

/// Monotonic accepted-document generation attached to Preview events.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PreviewDocumentGeneration(u64);

impl PreviewDocumentGeneration {
    /// Initial generation before a successful parse is projected.
    pub const INITIAL: Self = Self(0);

    /// Returns the process-local generation number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Returns the next generation without wrapping.
    pub fn checked_next(self) -> Result<Self, DocumentSessionError> {
        self.0
            .checked_add(1)
            .map(Self)
            .ok_or(DocumentSessionError::IdentityExhausted {
                identity: "preview-document-generation",
            })
    }
}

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
    /// The selected item was explicitly moved to the macOS Trash before its
    /// document bytes became Ready.
    MovedToTrash,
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

    /// Returns whether retrying the same disk path can be offered safely.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        !matches!(self.kind, DocumentOpenErrorKind::MovedToTrash)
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
            DocumentOpenErrorKind::MovedToTrash => {
                "The file was moved to Trash before it finished opening."
            }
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
#[derive(Debug)]
pub struct ReadyDocumentSession {
    document: Entity<DocumentBuffer>,
    source_editor: Entity<SourceEditor>,
    preview: Entity<NativePreview>,
    persistence: DocumentPersistenceSession,
    recovery_id: RecoveryId,
    editing_mode: RealFileEditingMode,
}

/// Renderer-independent backing state bound atomically to a Ready file view.
pub(crate) struct ReadyFileBinding {
    pub(crate) persistence: DocumentPersistenceSession,
    pub(crate) recovery_id: RecoveryId,
    pub(crate) editing_mode: RealFileEditingMode,
}

impl ReadyFileBinding {
    pub(crate) const fn new(
        persistence: DocumentPersistenceSession,
        recovery_id: RecoveryId,
        editing_mode: RealFileEditingMode,
    ) -> Self {
        Self {
            persistence,
            recovery_id,
            editing_mode,
        }
    }
}

/// Why a real-file editor is currently editable or read-only.
///
/// This is renderer state only. The application supplies the authoritative
/// availability of its native cancellable-termination boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RealFileEditingMode {
    /// Safe native termination is available and ordinary editing is enabled.
    Editable,
    /// Editing is fail-closed because safe native termination is unavailable.
    ReadOnlySafeTerminationUnavailable,
    /// Editing is fail-closed because the file is not covered by a verified
    /// native watcher configuration after registration failure.
    ReadOnlyFileWatchingUnavailable,
    /// Editing is frozen while an application termination request is reviewed.
    SuspendedForTerminationReview,
}

impl RealFileEditingMode {
    /// Returns whether the formal Source Editor must reject mutations.
    #[must_use]
    pub const fn is_read_only(self) -> bool {
        !matches!(self, Self::Editable)
    }
}

impl ReadyDocumentSession {
    /// Test-only fixture constructor for an explicitly editable session.
    ///
    /// # Errors
    ///
    /// Returns a typed invariant error without constructing state when the
    /// descriptor, persistence session, document entity, or editor mode do not
    /// describe one coherent loaded document.
    #[cfg(test)]
    fn try_new<C: AppContext>(
        descriptor: &TabDescriptor,
        document: Entity<DocumentBuffer>,
        source_editor: Entity<SourceEditor>,
        preview: Entity<NativePreview>,
        persistence: DocumentPersistenceSession,
        cx: &C,
    ) -> Result<Self, DocumentSessionError> {
        Self::try_new_with_editing_mode(
            descriptor,
            document,
            source_editor,
            preview,
            ReadyFileBinding::new(
                persistence,
                RecoveryId::from_stable_key(
                    format!("umark-ui-test-session:{}", descriptor.id.get()).as_bytes(),
                ),
                RealFileEditingMode::Editable,
            ),
            cx,
        )
    }

    /// Binds renderer entities in an explicit fail-closed editing mode.
    ///
    /// # Errors
    ///
    /// Returns a typed invariant error if the editor's actual read-only state
    /// disagrees with `editing_mode`, or if any entity/session identity differs.
    pub(crate) fn try_new_with_editing_mode<C: AppContext>(
        descriptor: &TabDescriptor,
        document: Entity<DocumentBuffer>,
        source_editor: Entity<SourceEditor>,
        preview: Entity<NativePreview>,
        binding: ReadyFileBinding,
        cx: &C,
    ) -> Result<Self, DocumentSessionError> {
        let ReadyFileBinding {
            mut persistence,
            recovery_id,
            editing_mode,
        } = binding;
        let (editor_document_id, read_only) = source_editor.read_with(cx, |editor, _| {
            (editor.document().entity_id(), editor.is_read_only())
        });
        if editor_document_id != document.entity_id() {
            return Err(DocumentSessionError::MismatchedDocumentEntity);
        }
        if read_only != editing_mode.is_read_only() {
            return Err(DocumentSessionError::SourceEditorEditingModeMismatch {
                expected: editing_mode,
                actual_read_only: read_only,
            });
        }
        if persistence.session_id() != descriptor.id {
            return Err(DocumentSessionError::PersistenceSessionMismatch {
                expected: descriptor.id,
                actual: persistence.session_id(),
            });
        }
        let canonical_path =
            descriptor
                .canonical_path()
                .ok_or(DocumentSessionError::BackingMismatch {
                    session_id: descriptor.id,
                    detail: "file persistence requires a file-backed tab",
                })?;
        if persistence.target() != Some(canonical_path) {
            return Err(DocumentSessionError::PersistencePathMismatch {
                expected: canonical_path.to_path_buf(),
                actual: persistence.target().map(Path::to_path_buf),
            });
        }
        persistence.set_document_dirty(document.read_with(cx, |document, _| document.is_dirty()));
        Ok(Self {
            document,
            source_editor,
            preview,
            persistence,
            recovery_id,
            editing_mode,
        })
    }

    /// Binds a first-class pathless document to one editor and Preview entity.
    ///
    /// A pathless persistence coordinator tracks dirty/save state without a
    /// placeholder target. Cmd+S must first choose a real target through Save
    /// As, which promotes this same coordinator after the write succeeds.
    pub(crate) fn try_new_untitled<C: AppContext>(
        descriptor: &TabDescriptor,
        document: Entity<DocumentBuffer>,
        source_editor: Entity<SourceEditor>,
        preview: Entity<NativePreview>,
        mut persistence: DocumentPersistenceSession,
        editing_mode: RealFileEditingMode,
        cx: &C,
    ) -> Result<Self, DocumentSessionError> {
        let recovery_id =
            descriptor
                .recovery_id()
                .ok_or(DocumentSessionError::BackingMismatch {
                    session_id: descriptor.id,
                    detail: "pathless Ready session requires an Untitled tab",
                })?;
        let (editor_document_id, read_only) = source_editor.read_with(cx, |editor, _| {
            (editor.document().entity_id(), editor.is_read_only())
        });
        if editor_document_id != document.entity_id() {
            return Err(DocumentSessionError::MismatchedDocumentEntity);
        }
        if read_only != editing_mode.is_read_only() {
            return Err(DocumentSessionError::SourceEditorEditingModeMismatch {
                expected: editing_mode,
                actual_read_only: read_only,
            });
        }
        if persistence.session_id() != descriptor.id {
            return Err(DocumentSessionError::PersistenceSessionMismatch {
                expected: descriptor.id,
                actual: persistence.session_id(),
            });
        }
        if persistence.target().is_some() {
            return Err(DocumentSessionError::BackingMismatch {
                session_id: descriptor.id,
                detail: "Untitled persistence unexpectedly has a file target",
            });
        }
        persistence.set_document_dirty(document.read_with(cx, |document, _| document.is_dirty()));
        Ok(Self {
            document,
            source_editor,
            preview,
            persistence,
            recovery_id,
            editing_mode,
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

    /// Returns the persistent native Preview entity for this session.
    #[must_use]
    pub const fn preview(&self) -> &Entity<NativePreview> {
        &self.preview
    }

    /// Returns the renderer-neutral persistence coordinator.
    #[must_use]
    pub const fn persistence(&self) -> &DocumentPersistenceSession {
        &self.persistence
    }

    /// Returns mutable persistence access for shell orchestration.
    pub const fn persistence_mut(&mut self) -> &mut DocumentPersistenceSession {
        &mut self.persistence
    }

    /// Returns the stable Recovery slot for either backing kind.
    #[must_use]
    pub const fn recovery_id(&self) -> RecoveryId {
        self.recovery_id
    }

    /// Reports whether the session has no file target yet.
    #[must_use]
    pub const fn is_untitled(&self) -> bool {
        self.persistence.is_untitled()
    }

    /// Returns the current explicit real-file editing mode.
    #[must_use]
    pub const fn editing_mode(&self) -> RealFileEditingMode {
        self.editing_mode
    }

    /// Applies one explicit real-file editing mode to the formal Source Editor.
    pub(crate) fn set_editing_mode<C: AppContext>(
        &mut self,
        editing_mode: RealFileEditingMode,
        cx: &mut C,
    ) {
        self.source_editor.update(cx, |editor, cx| {
            editor.set_read_only(editing_mode.is_read_only(), cx);
        });
        self.editing_mode = editing_mode;
    }

    /// Returns the authoritative dirty state from the shared document.
    #[must_use]
    pub fn is_dirty<C: AppContext>(&self, cx: &C) -> bool {
        self.document
            .read_with(cx, |document, _| document.is_dirty())
    }

    /// Synchronizes presentation state from the document's authoritative
    /// dirty state and returns the observed value.
    pub fn synchronize_document_dirty<C: AppContext>(&mut self, cx: &C) -> bool {
        let dirty = self.is_dirty(cx);
        self.persistence.set_document_dirty(dirty);
        dirty
    }

    /// Atomically adopts freshly loaded bytes without replacing UI entities.
    ///
    /// Every fallible persistence invariant is checked before the document
    /// mutation. The document reload itself is atomic; after it succeeds, the
    /// persistence commit and editor cache reset are infallible. This keeps
    /// the document, Source Editor, Preview, and Recovery identities stable.
    pub(crate) fn reload_in_place<C: AppContext>(
        &mut self,
        loaded: LoadedDocument,
        selection_before: Selection,
        cx: &mut C,
    ) -> Result<DocumentReloadOutcome, Box<DocumentSaveError>> {
        let persistence = &mut self.persistence;
        let outcome = self.document.update(cx, |document, _| {
            persistence
                .reload_external_document(document, loaded, selection_before)
                .map_err(Box::new)
        })?;
        self.source_editor.update(cx, |editor, cx| {
            editor.sync_after_document_reload(outcome.selection_suggestion(), cx);
        });
        Ok(outcome)
    }
}

/// Current loading state for a UI document session.
#[derive(Debug)]
pub enum DocumentLoadState {
    /// A background load owns this generation.
    Loading(DocumentLoadTicket),
    /// The document and its one editor entity are ready.
    Ready {
        /// Generation whose bytes were accepted.
        generation: DocumentLoadGeneration,
        /// Renderer entities and persistence coordination.
        session: Box<ReadyDocumentSession>,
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
#[derive(Debug)]
pub struct UiDocumentSession {
    /// Renderer-neutral tab identity and canonical path.
    pub descriptor: TabDescriptor,
    /// Loading, ready, or failed renderer state.
    pub load_state: DocumentLoadState,
    analysis: DocumentAnalysisSession,
    view_mode: DocumentViewMode,
    split_ratio: SplitRatio,
    source_focused: bool,
    projected_revision: Option<DocumentRevision>,
    preview_generation: PreviewDocumentGeneration,
    outline_rows: Vec<DocumentOutlineEntry>,
    source_heading: Option<PreviewRevealRequest>,
    preview_heading: Option<PreviewRevealRequest>,
}

impl UiDocumentSession {
    /// Creates a loading session after verifying ticket identity and path.
    pub fn loading(
        descriptor: TabDescriptor,
        ticket: DocumentLoadTicket,
    ) -> Result<Self, DocumentSessionError> {
        validate_ticket(&descriptor, &ticket)?;
        Ok(Self {
            analysis: DocumentAnalysisSession::new(descriptor.id),
            descriptor,
            load_state: DocumentLoadState::Loading(ticket),
            view_mode: DocumentViewMode::Source,
            split_ratio: SplitRatio::default(),
            source_focused: true,
            projected_revision: None,
            preview_generation: PreviewDocumentGeneration::INITIAL,
            outline_rows: Vec::new(),
            source_heading: None,
            preview_heading: None,
        })
    }

    /// Creates a Ready pathless session without passing through file loading.
    ///
    /// The supplied Ready session must already be bound to the same Untitled
    /// descriptor and sole document entity.
    pub fn ready_untitled(
        descriptor: TabDescriptor,
        session: ReadyDocumentSession,
    ) -> Result<Self, DocumentSessionError> {
        if descriptor.recovery_id() != Some(session.recovery_id()) || !session.is_untitled() {
            return Err(DocumentSessionError::BackingMismatch {
                session_id: descriptor.id,
                detail: "Untitled descriptor and Ready Recovery identity differ",
            });
        }
        Ok(Self {
            analysis: DocumentAnalysisSession::new(descriptor.id),
            descriptor,
            load_state: DocumentLoadState::Ready {
                generation: DocumentLoadGeneration(0),
                session: Box::new(session),
            },
            view_mode: DocumentViewMode::Source,
            split_ratio: SplitRatio::default(),
            source_focused: true,
            projected_revision: None,
            preview_generation: PreviewDocumentGeneration::INITIAL,
            outline_rows: Vec::new(),
            source_heading: None,
            preview_heading: None,
        })
    }

    /// Creates a Ready file-associated session from validated Recovery bytes.
    ///
    /// This bypasses a new disk load but retains the Recovery record's exact
    /// source revision as the future conflict-checking save precondition.
    pub fn ready_recovered_file(
        descriptor: TabDescriptor,
        session: ReadyDocumentSession,
    ) -> Result<Self, DocumentSessionError> {
        let canonical_path =
            descriptor
                .canonical_path()
                .ok_or(DocumentSessionError::BackingMismatch {
                    session_id: descriptor.id,
                    detail: "recovered file session requires a file-backed tab",
                })?;
        if session.persistence().target() != Some(canonical_path) || session.is_untitled() {
            return Err(DocumentSessionError::BackingMismatch {
                session_id: descriptor.id,
                detail: "recovered file descriptor and persistence target differ",
            });
        }
        Ok(Self {
            analysis: DocumentAnalysisSession::new(descriptor.id),
            descriptor,
            load_state: DocumentLoadState::Ready {
                generation: DocumentLoadGeneration(0),
                session: Box::new(session),
            },
            view_mode: DocumentViewMode::Source,
            split_ratio: SplitRatio::default(),
            source_focused: true,
            projected_revision: None,
            preview_generation: PreviewDocumentGeneration::INITIAL,
            outline_rows: Vec::new(),
            source_heading: None,
            preview_heading: None,
        })
    }

    /// Starts a newer loading attempt without replacing the descriptor.
    pub fn begin_retry(&mut self, ticket: DocumentLoadTicket) -> Result<(), DocumentSessionError> {
        validate_ticket(&self.descriptor, &ticket)?;
        if let DocumentLoadState::Ready { session, .. } = &mut self.load_state {
            session.persistence_mut().close();
        }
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
            session: Box::new(session),
        };
        SessionTransition::Applied
    }

    /// Historical test-only replacement path retained to prove that stale
    /// persistence completions are isolated. Product reloads must use
    /// [`ReadyDocumentSession::reload_in_place`] and preserve every entity.
    #[cfg(test)]
    fn replace_ready_after_confirmed_reload(
        &mut self,
        session: ReadyDocumentSession,
    ) -> Result<(), DocumentSessionError> {
        let generation = match &mut self.load_state {
            DocumentLoadState::Ready {
                generation,
                session: current,
            } => {
                current.persistence_mut().close();
                *generation
            }
            DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                return Err(DocumentSessionError::ReloadRequiresReady);
            }
        };
        self.load_state = DocumentLoadState::Ready {
            generation,
            session: Box::new(session),
        };
        Ok(())
    }

    /// Invalidates analysis projections after an in-place document reload.
    ///
    /// The Ready renderer entities are deliberately retained. Only derived
    /// parse/outline state is reset so a fresh snapshot can repopulate it.
    pub(crate) fn reset_analysis_after_in_place_reload(&mut self) {
        self.analysis = DocumentAnalysisSession::new(self.descriptor.id);
        self.projected_revision = None;
        self.outline_rows.clear();
        self.source_heading = None;
        self.preview_heading = None;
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

    /// Converts an unaccepted loading/error surface into a terminal Trash
    /// presentation while retaining its tab descriptor.
    ///
    /// Returns `false` for a Ready document, whose persistence layer must
    /// instead record `DeletedOnDisk` while preserving accepted bytes.
    pub(crate) fn fail_unready_after_trash(&mut self) -> bool {
        let generation = match &self.load_state {
            DocumentLoadState::Loading(ticket) => ticket.generation(),
            DocumentLoadState::Failed { generation, .. } => *generation,
            DocumentLoadState::Ready { .. } => return false,
        };
        self.load_state = DocumentLoadState::Failed {
            generation,
            error: DocumentOpenErrorView::new(
                DocumentOpenErrorKind::MovedToTrash,
                self.descriptor.path().map(Path::to_path_buf),
            ),
        };
        true
    }

    fn is_loading_generation(&self, generation: DocumentLoadGeneration) -> bool {
        matches!(
            &self.load_state,
            DocumentLoadState::Loading(ticket) if ticket.generation == generation
        )
    }

    /// Returns the renderer-neutral analysis coordinator for this tab.
    #[must_use]
    pub const fn analysis(&self) -> &DocumentAnalysisSession {
        &self.analysis
    }

    /// Returns mutable access for the shell's executor integration only.
    pub fn analysis_mut(&mut self) -> &mut DocumentAnalysisSession {
        &mut self.analysis
    }

    /// Returns this tab's in-memory source/preview choice.
    #[must_use]
    pub const fn view_mode(&self) -> DocumentViewMode {
        self.view_mode
    }

    /// Switches presentation without replacing Source, Preview, or document entities.
    pub fn set_view_mode(&mut self, mode: DocumentViewMode) -> bool {
        if self.view_mode == mode {
            return false;
        }
        self.view_mode = mode;
        true
    }

    /// Returns this tab's persisted Source share for Split mode.
    #[must_use]
    pub const fn split_ratio(&self) -> SplitRatio {
        self.split_ratio
    }

    /// Changes this tab's persisted Source share after product-range clamping.
    pub fn set_split_ratio(&mut self, ratio: f32) -> bool {
        let ratio = SplitRatio::new(ratio);
        if self.split_ratio == ratio {
            return false;
        }
        self.split_ratio = ratio;
        true
    }

    /// Records whether this tab's Source editor owns keyboard focus.
    pub fn set_source_focused(&mut self, focused: bool) -> bool {
        if self.source_focused == focused {
            return false;
        }
        self.source_focused = focused;
        true
    }

    /// Returns whether Source currently owns keyboard focus.
    #[must_use]
    pub const fn source_focused(&self) -> bool {
        self.source_focused
    }

    /// Refreshes cached Outline rows after one newly accepted successful parse.
    ///
    /// Returns the new generation when a different revision was projected.
    pub fn refresh_analysis_projection(
        &mut self,
    ) -> Result<Option<PreviewDocumentGeneration>, DocumentSessionError> {
        let revision = self.analysis.current_revision();
        if revision.is_none() || revision == self.projected_revision {
            return Ok(None);
        }
        self.preview_generation = self.preview_generation.checked_next()?;
        self.projected_revision = revision;
        self.outline_rows = self.analysis.flattened_outline();
        self.source_heading = None;
        self.preview_heading = None;
        Ok(Some(self.preview_generation))
    }

    /// Current accepted Preview generation used to reject delayed events.
    #[must_use]
    pub const fn preview_generation(&self) -> PreviewDocumentGeneration {
        self.preview_generation
    }

    /// Cached source-ordered rows for the virtual Outline list.
    #[must_use]
    pub fn outline_rows(&self) -> &[DocumentOutlineEntry] {
        &self.outline_rows
    }

    /// Updates Source-mode current-heading state from a checked caret offset.
    pub fn update_source_heading(&mut self, revision: DocumentRevision, offset: Utf8Offset) {
        self.source_heading = if self.analysis.current_revision() == Some(revision) {
            self.analysis.reveal_for_source_offset(offset)
        } else {
            None
        };
    }

    /// Applies a Preview visible-heading event only for the projected document
    /// generation that emitted it.
    pub fn update_preview_heading(
        &mut self,
        generation: PreviewDocumentGeneration,
        heading: Option<PreviewRevealRequest>,
    ) -> bool {
        if generation != self.preview_generation {
            return false;
        }
        self.preview_heading = heading;
        true
    }

    /// Returns current heading according to the tab's visible surface.
    #[must_use]
    pub fn current_heading(&self) -> Option<PreviewRevealRequest> {
        match self.view_mode {
            DocumentViewMode::Source => self.source_heading,
            DocumentViewMode::Preview => self.preview_heading,
            DocumentViewMode::Split if self.source_focused => {
                self.source_heading.or(self.preview_heading)
            }
            DocumentViewMode::Split => self.preview_heading.or(self.source_heading),
        }
    }

    /// Permanently closes analysis and invalidates late parse completions.
    pub fn close(&mut self) {
        let _ = self.analysis.close();
        if let DocumentLoadState::Ready { session, .. } = &mut self.load_state {
            session.persistence_mut().close();
        }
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
    let canonical_path =
        descriptor
            .canonical_path()
            .ok_or(DocumentSessionError::BackingMismatch {
                session_id: descriptor.id,
                detail: "document load ticket cannot target an Untitled tab",
            })?;
    if canonical_path != ticket.canonical_path {
        return Err(DocumentSessionError::SessionPathChanged {
            session_id: descriptor.id,
            expected: canonical_path.to_path_buf(),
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
    /// Persistence was initialized for another process-local document session.
    PersistenceSessionMismatch {
        /// Descriptor identity expected by the renderer session.
        expected: DocumentSessionId,
        /// Persistence identity supplied by the caller.
        actual: DocumentSessionId,
    },
    /// Persistence was initialized for a different canonical target.
    PersistencePathMismatch {
        /// Descriptor target expected by the renderer session.
        expected: PathBuf,
        /// Persistence target supplied by the caller.
        actual: Option<PathBuf>,
    },
    /// Tab backing and renderer persistence kind disagree.
    BackingMismatch {
        /// Affected renderer session.
        session_id: DocumentSessionId,
        /// Stable invariant description without document content.
        detail: &'static str,
    },
    /// A real-file Source Editor's actual read-only state disagreed with its
    /// explicit fail-closed editing mode.
    SourceEditorEditingModeMismatch {
        /// Mode required by the application safety boundary.
        expected: RealFileEditingMode,
        /// Actual state observed on the Source Editor entity.
        actual_read_only: bool,
    },
    /// A test-only replacement candidate targeted a non-Ready state.
    #[cfg(test)]
    ReloadRequiresReady,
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
            Self::PersistenceSessionMismatch { expected, actual } => write!(
                formatter,
                "document persistence belongs to session {}, expected {}",
                actual.get(),
                expected.get()
            ),
            Self::PersistencePathMismatch { expected, actual } => write!(
                formatter,
                "document persistence target {actual:?} does not match {expected:?}"
            ),
            Self::BackingMismatch { session_id, detail } => write!(
                formatter,
                "document session {} backing invariant failed: {detail}",
                session_id.get()
            ),
            Self::SourceEditorEditingModeMismatch {
                expected,
                actual_read_only,
            } => write!(
                formatter,
                "real-file source editor mode {expected:?} disagrees with read_only={actual_read_only}"
            ),
            #[cfg(test)]
            Self::ReloadRequiresReady => {
                formatter.write_str("confirmed disk reload requires an existing Ready session")
            }
        }
    }
}

impl std::error::Error for DocumentSessionError {}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::sync::Arc;

    use gpui::{AppContext, Context, IntoElement, Render, TestAppContext, Window, div};
    use umark_document::{FileContentHash, FileRevision, Selection};
    use umark_preview::PreviewScrollPosition;
    use umark_theme::{catppuccin_macchiato, umark_light};
    use umark_workspace::{DocumentPersistenceState, SaveAcceptance, TabLocation};

    use super::*;

    struct ReadySessionHarness {
        session: UiDocumentSession,
    }

    struct EmptyHarness;

    impl Render for ReadySessionHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    impl Render for EmptyHarness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[derive(Debug, Eq, PartialEq)]
    struct ReadyObservation {
        generation: DocumentLoadGeneration,
        document_entity: gpui::EntityId,
        source_editor_entity: gpui::EntityId,
        preview_entity: gpui::EntityId,
        revision: DocumentRevision,
        selection: Selection,
        file_revision: Option<FileRevision>,
    }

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
            location: TabLocation::File {
                path: PathBuf::from(format!("/display/{name}")),
                canonical_path: PathBuf::from(format!("/canonical/{name}")),
            },
            title: OsString::from(name),
        }
    }

    fn canonical(descriptor: &TabDescriptor) -> PathBuf {
        descriptor
            .canonical_path()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| panic!("test descriptor must be file-backed"))
    }

    fn observe_ready<C: AppContext>(
        session: &UiDocumentSession,
        cx: &C,
    ) -> Result<ReadyObservation, io::Error> {
        let DocumentLoadState::Ready {
            generation,
            session,
        } = &session.load_state
        else {
            return Err(io::Error::other("expected a ready document session"));
        };
        Ok(ReadyObservation {
            generation: *generation,
            document_entity: session.document().entity_id(),
            source_editor_entity: session.source_editor().entity_id(),
            preview_entity: session.preview().entity_id(),
            revision: session
                .document()
                .read_with(cx, |document, _| document.revision()),
            selection: session
                .source_editor()
                .read_with(cx, |editor, _| editor.selection()),
            file_revision: session.persistence().file_revision(),
        })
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
        let ticket = spawned(coordinator.prepare(id, canonical(&descriptor))?)?;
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
    fn view_mode_is_independent_per_tab_and_preserves_loading_state()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut coordinator = DocumentLoadCoordinator::new()?;
        let first_id = session(1)?;
        let second_id = session(2)?;
        let first_descriptor = descriptor(first_id, "first.md");
        let second_descriptor = descriptor(second_id, "second.md");
        let first_ticket = spawned(coordinator.prepare(first_id, canonical(&first_descriptor))?)?;
        let second_ticket =
            spawned(coordinator.prepare(second_id, canonical(&second_descriptor))?)?;
        let mut first = UiDocumentSession::loading(first_descriptor, first_ticket.clone())?;
        let second = UiDocumentSession::loading(second_descriptor, second_ticket.clone())?;

        assert_eq!(first.view_mode(), DocumentViewMode::Source);
        assert_eq!(second.view_mode(), DocumentViewMode::Source);
        assert!(first.set_view_mode(DocumentViewMode::Preview));
        assert!(!first.set_view_mode(DocumentViewMode::Preview));
        assert!(first.set_view_mode(DocumentViewMode::Split));
        assert!(first.set_split_ratio(0.7));
        assert!(!first.set_split_ratio(0.7));
        assert!(first.set_view_mode(DocumentViewMode::Preview));

        assert_eq!(first.view_mode(), DocumentViewMode::Preview);
        assert_eq!(second.view_mode(), DocumentViewMode::Source);
        assert_eq!(first.split_ratio().get(), 0.7);
        assert_eq!(second.split_ratio().get(), 0.5);
        assert!(matches!(
            &first.load_state,
            DocumentLoadState::Loading(ticket) if ticket == &first_ticket
        ));
        assert!(matches!(
            &second.load_state,
            DocumentLoadState::Loading(ticket) if ticket == &second_ticket
        ));
        assert_eq!(first.analysis().current_revision(), None);
        assert_eq!(second.analysis().current_revision(), None);
        assert_eq!(first.projected_revision, None);
        assert_eq!(second.projected_revision, None);
        assert!(first.outline_rows().is_empty());
        assert!(second.outline_rows().is_empty());
        assert_eq!(
            first.preview_generation(),
            PreviewDocumentGeneration::INITIAL
        );
        assert_eq!(
            second.preview_generation(),
            PreviewDocumentGeneration::INITIAL
        );
        Ok(())
    }

    #[test]
    fn preview_heading_generation_guard_is_session_local_and_checked()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut coordinator = DocumentLoadCoordinator::new()?;
        let id = session(1)?;
        let descriptor = descriptor(id, "heading.md");
        let ticket = spawned(coordinator.prepare(id, canonical(&descriptor))?)?;
        let mut ui_session = UiDocumentSession::loading(descriptor, ticket)?;
        let future = PreviewDocumentGeneration::INITIAL.checked_next()?;

        assert!(!ui_session.update_preview_heading(future, None));
        assert!(ui_session.update_preview_heading(PreviewDocumentGeneration::INITIAL, None));
        assert_eq!(ui_session.current_heading(), None);
        assert!(matches!(
            PreviewDocumentGeneration(u64::MAX).checked_next(),
            Err(DocumentSessionError::IdentityExhausted {
                identity: "preview-document-generation"
            })
        ));
        Ok(())
    }

    #[test]
    fn accepted_analysis_drives_mode_specific_heading_without_mutating_document_revision()
    -> Result<(), Box<dyn std::error::Error>> {
        let text = "# First\nbody\n\n## Second\nmore\n";
        let document = DocumentBuffer::from_text(text);
        let original_revision = document.revision();
        let mut coordinator = DocumentLoadCoordinator::new()?;
        let id = session(1)?;
        let descriptor = descriptor(id, "analysis.md");
        let ticket = spawned(coordinator.prepare(id, canonical(&descriptor))?)?;
        let mut ui_session = UiDocumentSession::loading(descriptor, ticket)?;

        let preparation = ui_session
            .analysis_mut()
            .prepare_default(document.committed_snapshot()?)?;
        let job = preparation
            .into_job()
            .ok_or_else(|| io::Error::other("initial analysis unexpectedly coalesced"))?;
        assert_eq!(
            ui_session.analysis_mut().accept_classified(job.run()),
            umark_workspace::AnalysisCompletionAcceptance::Accepted
        );
        let generation = ui_session
            .refresh_analysis_projection()?
            .ok_or_else(|| io::Error::other("accepted analysis was not projected"))?;
        let rows = ui_session.outline_rows().to_vec();
        assert_eq!(rows.len(), 2);

        let second_body = text
            .find("more")
            .ok_or_else(|| io::Error::other("test body marker missing"))?;
        ui_session.update_source_heading(original_revision, Utf8Offset::new(second_body));
        assert_eq!(ui_session.current_heading(), Some(rows[1].reveal));

        assert!(
            !ui_session
                .update_preview_heading(PreviewDocumentGeneration::INITIAL, Some(rows[0].reveal),)
        );
        assert!(ui_session.update_preview_heading(generation, Some(rows[0].reveal)));
        assert_eq!(ui_session.current_heading(), Some(rows[1].reveal));
        assert!(ui_session.set_view_mode(DocumentViewMode::Preview));
        assert_eq!(ui_session.current_heading(), Some(rows[0].reveal));
        assert!(ui_session.set_view_mode(DocumentViewMode::Split));
        assert_eq!(ui_session.current_heading(), Some(rows[1].reveal));
        assert!(!ui_session.set_source_focused(true));
        assert!(ui_session.set_source_focused(false));
        assert_eq!(ui_session.current_heading(), Some(rows[0].reveal));
        assert_eq!(document.revision(), original_revision);
        Ok(())
    }

    #[gpui::test]
    fn view_mode_switch_preserves_ready_entities_revision_selection_and_load_generation(
        cx: &mut TestAppContext,
    ) {
        run_ready_entity_identity_test(cx)
            .unwrap_or_else(|error| panic!("ready entity identity test failed: {error}"));
    }

    #[gpui::test]
    fn ten_mib_split_keeps_one_document_editor_and_preview_entity(cx: &mut TestAppContext) {
        let paragraph = format!("# 大文档 😀\n{}\n", "正文 content ".repeat(512));
        let text = paragraph.repeat((10 * 1024 * 1024) / paragraph.len() + 1);
        let (_harness, _cx) = cx.add_window_view(move |window, cx| {
            let id = session(39).unwrap_or_else(|error| panic!("invalid test session: {error}"));
            let descriptor = descriptor(id, "ten-mib.md");
            let mut coordinator = DocumentLoadCoordinator::new()
                .unwrap_or_else(|error| panic!("load coordinator failed: {error}"));
            let ticket = spawned(
                coordinator
                    .prepare(id, canonical(&descriptor))
                    .unwrap_or_else(|error| panic!("load preparation failed: {error}")),
            )
            .unwrap_or_else(|error| panic!("load ticket failed: {error}"));
            let generation = ticket.generation();
            let document = cx.new(|_| DocumentBuffer::from_text(&text));
            let document_id = document.entity_id();
            let editor_document = document.clone();
            let editor = cx.new(|editor_cx| {
                SourceEditor::new(editor_document, umark_light(), window, editor_cx)
            });
            let editor_id = editor.entity_id();
            let preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let preview_id = preview.entity_id();
            let file_revision = FileRevision::new(
                FileContentHash::from_bytes([5; 32]),
                u64::try_from(text.len())
                    .unwrap_or_else(|error| panic!("fixture length conversion failed: {error}")),
            );
            let persistence = DocumentPersistenceSession::for_loaded_file(
                id,
                canonical(&descriptor),
                file_revision,
            )
            .unwrap_or_else(|error| panic!("persistence fixture failed: {error}"));
            let ready = ReadyDocumentSession::try_new(
                &descriptor,
                document,
                editor,
                preview,
                persistence,
                cx,
            )
            .unwrap_or_else(|error| panic!("ready fixture failed: {error}"));
            let mut session = UiDocumentSession::loading(descriptor, ticket)
                .unwrap_or_else(|error| panic!("loading fixture failed: {error}"));
            assert_eq!(
                session.apply_ready(generation, ready),
                SessionTransition::Applied
            );
            assert!(session.set_view_mode(DocumentViewMode::Split));
            let observation = observe_ready(&session, cx)
                .unwrap_or_else(|error| panic!("ready observation failed: {error}"));
            assert_eq!(observation.document_entity, document_id);
            assert_eq!(observation.source_editor_entity, editor_id);
            assert_eq!(observation.preview_entity, preview_id);
            assert!(matches!(
                &session.load_state,
                DocumentLoadState::Ready { session, .. }
                    if session.document().read(cx).len_bytes() >= 10 * 1024 * 1024
            ));
            ReadySessionHarness { session }
        });
    }

    #[gpui::test]
    fn ready_binding_requires_explicit_editor_mode_and_matching_persistence(
        cx: &mut TestAppContext,
    ) {
        let (_harness, _cx) = cx.add_window_view(|window, cx| {
            let id = session(41).unwrap_or_else(|error| panic!("invalid test session: {error}"));
            let descriptor = descriptor(id, "binding.md");
            let revision = FileRevision::new(FileContentHash::from_bytes([9; 32]), 17);

            let read_only_document = cx.new(|_| DocumentBuffer::from_text("read only"));
            let read_only_editor_document = read_only_document.clone();
            let read_only_editor = cx.new(|editor_cx| {
                let mut editor =
                    SourceEditor::new(read_only_editor_document, umark_light(), window, editor_cx);
                assert!(editor.set_read_only(true, editor_cx));
                editor
            });
            let read_only_preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let read_only_persistence =
                DocumentPersistenceSession::for_loaded_file(id, canonical(&descriptor), revision)
                    .unwrap_or_else(|error| panic!("failed to initialize persistence: {error}"));
            assert!(matches!(
                ReadyDocumentSession::try_new(
                    &descriptor,
                    read_only_document,
                    read_only_editor,
                    read_only_preview,
                    read_only_persistence,
                    cx,
                ),
                Err(DocumentSessionError::SourceEditorEditingModeMismatch {
                    expected: RealFileEditingMode::Editable,
                    actual_read_only: true,
                })
            ));

            let gated_document = cx.new(|_| DocumentBuffer::from_text("gated"));
            let gated_editor_document = gated_document.clone();
            let gated_editor = cx.new(|editor_cx| {
                let mut editor =
                    SourceEditor::new(gated_editor_document, umark_light(), window, editor_cx);
                assert!(editor.set_read_only(true, editor_cx));
                editor
            });
            let gated_preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let gated_persistence =
                DocumentPersistenceSession::for_loaded_file(id, canonical(&descriptor), revision)
                    .unwrap_or_else(|error| panic!("failed to initialize persistence: {error}"));
            let mut gated = ReadyDocumentSession::try_new_with_editing_mode(
                &descriptor,
                gated_document,
                gated_editor,
                gated_preview,
                ReadyFileBinding::new(
                    gated_persistence,
                    RecoveryId::from_stable_key(b"gated-test-session"),
                    RealFileEditingMode::ReadOnlySafeTerminationUnavailable,
                ),
                cx,
            )
            .unwrap_or_else(|error| panic!("failed to bind gated Ready session: {error}"));
            assert_eq!(
                gated.editing_mode(),
                RealFileEditingMode::ReadOnlySafeTerminationUnavailable
            );
            assert!(gated.source_editor().read(cx).is_read_only());
            gated.set_editing_mode(RealFileEditingMode::SuspendedForTerminationReview, cx);
            assert!(gated.source_editor().read(cx).is_read_only());
            gated.set_editing_mode(RealFileEditingMode::Editable, cx);
            assert!(!gated.source_editor().read(cx).is_read_only());

            let document = cx.new(|_| DocumentBuffer::from_text("editable"));
            let different_document = cx.new(|_| DocumentBuffer::from_text("different"));
            let editor = cx.new(|editor_cx| {
                SourceEditor::new(different_document, umark_light(), window, editor_cx)
            });
            let preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let persistence =
                DocumentPersistenceSession::for_loaded_file(id, canonical(&descriptor), revision)
                    .unwrap_or_else(|error| panic!("failed to initialize persistence: {error}"));
            assert!(matches!(
                ReadyDocumentSession::try_new(
                    &descriptor,
                    document,
                    editor,
                    preview,
                    persistence,
                    cx,
                ),
                Err(DocumentSessionError::MismatchedDocumentEntity)
            ));

            let document = cx.new(|_| DocumentBuffer::from_text("editable"));
            let editor_document = document.clone();
            let editor = cx.new(|editor_cx| {
                SourceEditor::new(editor_document, umark_light(), window, editor_cx)
            });
            let preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let wrong_id = session(42)
                .unwrap_or_else(|error| panic!("invalid alternate test session: {error}"));
            let persistence = DocumentPersistenceSession::for_loaded_file(
                wrong_id,
                canonical(&descriptor),
                revision,
            )
            .unwrap_or_else(|error| panic!("failed to initialize persistence: {error}"));
            assert!(matches!(
                ReadyDocumentSession::try_new(
                    &descriptor,
                    document,
                    editor,
                    preview,
                    persistence,
                    cx,
                ),
                Err(DocumentSessionError::PersistenceSessionMismatch { .. })
            ));

            EmptyHarness
        });
    }

    #[gpui::test]
    fn confirmed_reload_is_atomic_replaces_entities_and_isolates_old_persistence(
        cx: &mut TestAppContext,
    ) {
        let (_harness, _cx) = cx.add_window_view(|window, cx| {
            let id = session(51).unwrap_or_else(|error| panic!("invalid test session: {error}"));
            let target = std::env::temp_dir()
                .join(format!("umark-confirmed-reload-{}.md", std::process::id()));
            let descriptor = TabDescriptor {
                id,
                location: TabLocation::File {
                    path: target.clone(),
                    canonical_path: target,
                },
                title: OsString::from("reload.md"),
            };
            let mut load_coordinator = DocumentLoadCoordinator::new()
                .unwrap_or_else(|error| panic!("failed to create load coordinator: {error}"));
            let ticket = spawned(
                load_coordinator
                    .prepare(id, canonical(&descriptor))
                    .unwrap_or_else(|error| panic!("failed to prepare load: {error}")),
            )
            .unwrap_or_else(|error| panic!("load did not spawn: {error}"));
            let generation = ticket.generation();

            let old_document = cx.new(|_| DocumentBuffer::from_text("old disk text"));
            let old_editor_document = old_document.clone();
            let old_editor = cx.new(|editor_cx| {
                SourceEditor::new(old_editor_document, umark_light(), window, editor_cx)
            });
            let old_preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let old_file_revision = FileRevision::new(FileContentHash::from_bytes([1; 32]), 13);
            let old_persistence = DocumentPersistenceSession::for_loaded_file(
                id,
                canonical(&descriptor),
                old_file_revision,
            )
            .unwrap_or_else(|error| panic!("failed to initialize old persistence: {error}"));
            let old_ready = ReadyDocumentSession::try_new(
                &descriptor,
                old_document.clone(),
                old_editor,
                old_preview,
                old_persistence,
                cx,
            )
            .unwrap_or_else(|error| panic!("failed to create old Ready state: {error}"));
            let mut ui_session = UiDocumentSession::loading(descriptor.clone(), ticket)
                .unwrap_or_else(|error| panic!("failed to create loading session: {error}"));
            assert_eq!(
                ui_session.apply_ready(generation, old_ready),
                SessionTransition::Applied
            );
            let before = observe_ready(&ui_session, cx)
                .unwrap_or_else(|error| panic!("failed to observe old Ready state: {error}"));

            let rejected_document = cx.new(|_| DocumentBuffer::from_text("failed reload text"));
            let rejected_editor_document = rejected_document.clone();
            let rejected_editor = cx.new(|editor_cx| {
                let mut editor =
                    SourceEditor::new(rejected_editor_document, umark_light(), window, editor_cx);
                assert!(editor.set_read_only(true, editor_cx));
                editor
            });
            let rejected_preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let rejected_persistence = DocumentPersistenceSession::for_loaded_file(
                id,
                canonical(&descriptor),
                FileRevision::new(FileContentHash::from_bytes([2; 32]), 18),
            )
            .unwrap_or_else(|error| panic!("failed to initialize rejected persistence: {error}"));
            assert!(matches!(
                ReadyDocumentSession::try_new(
                    &descriptor,
                    rejected_document,
                    rejected_editor,
                    rejected_preview,
                    rejected_persistence,
                    cx,
                ),
                Err(DocumentSessionError::SourceEditorEditingModeMismatch {
                    expected: RealFileEditingMode::Editable,
                    actual_read_only: true,
                })
            ));
            let after_failed_candidate = observe_ready(&ui_session, cx).unwrap_or_else(|error| {
                panic!("failed to observe Ready state after rejected reload: {error}")
            });
            assert_eq!(after_failed_candidate, before);

            let (snapshot, save_point) = old_document
                .update(cx, |document, _| document.snapshot_for_save())
                .unwrap_or_else(|error| panic!("failed to capture old save candidate: {error}"));
            let old_save_job = match &mut ui_session.load_state {
                DocumentLoadState::Ready { session, .. } => session
                    .persistence_mut()
                    .prepare_save(snapshot, save_point)
                    .unwrap_or_else(|error| panic!("failed to prepare old save: {error}"))
                    .into_job()
                    .unwrap_or_else(|| panic!("old save unexpectedly became pending")),
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                    panic!("old session stopped being Ready before replacement")
                }
            };
            let late_old_completion = old_save_job.run();

            let new_document = cx.new(|_| DocumentBuffer::from_text("new disk text"));
            let new_editor_document = new_document.clone();
            let new_editor = cx.new(|editor_cx| {
                SourceEditor::new(new_editor_document, umark_light(), window, editor_cx)
            });
            let new_preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let new_file_revision = FileRevision::new(FileContentHash::from_bytes([3; 32]), 13);
            let new_persistence = DocumentPersistenceSession::for_loaded_file(
                id,
                canonical(&descriptor),
                new_file_revision,
            )
            .unwrap_or_else(|error| panic!("failed to initialize new persistence: {error}"));
            let new_ready = ReadyDocumentSession::try_new(
                &descriptor,
                new_document.clone(),
                new_editor,
                new_preview,
                new_persistence,
                cx,
            )
            .unwrap_or_else(|error| panic!("failed to create replacement Ready state: {error}"));
            ui_session
                .replace_ready_after_confirmed_reload(new_ready)
                .unwrap_or_else(|error| panic!("confirmed reload was rejected: {error}"));

            let after = observe_ready(&ui_session, cx)
                .unwrap_or_else(|error| panic!("failed to observe replacement state: {error}"));
            assert_eq!(after.generation, before.generation);
            assert_ne!(after.document_entity, before.document_entity);
            assert_ne!(after.source_editor_entity, before.source_editor_entity);
            assert_ne!(after.preview_entity, before.preview_entity);
            assert_eq!(after.file_revision, Some(new_file_revision));
            assert_eq!(new_document.read(cx).materialize_text(), "new disk text");

            let late_acceptance = match &mut ui_session.load_state {
                DocumentLoadState::Ready { session, .. } => {
                    let acceptance = session.persistence_mut().accept(late_old_completion);
                    assert!(matches!(
                        session.persistence().state(),
                        DocumentPersistenceState::Clean
                    ));
                    acceptance
                }
                DocumentLoadState::Loading(_) | DocumentLoadState::Failed { .. } => {
                    panic!("replacement session stopped being Ready")
                }
            };
            assert!(matches!(
                late_acceptance,
                SaveAcceptance::ForeignCoordinator
            ));

            let non_ready_id =
                session(52).unwrap_or_else(|error| panic!("invalid non-Ready session: {error}"));
            let non_ready_descriptor = TabDescriptor {
                id: non_ready_id,
                location: TabLocation::File {
                    path: PathBuf::from("/display/non-ready.md"),
                    canonical_path: PathBuf::from("/canonical/non-ready.md"),
                },
                title: OsString::from("non-ready.md"),
            };
            let mut non_ready_coordinator = DocumentLoadCoordinator::new()
                .unwrap_or_else(|error| panic!("failed to create non-Ready coordinator: {error}"));
            let non_ready_ticket = spawned(
                non_ready_coordinator
                    .prepare(non_ready_id, canonical(&non_ready_descriptor))
                    .unwrap_or_else(|error| panic!("failed to prepare non-Ready load: {error}")),
            )
            .unwrap_or_else(|error| panic!("non-Ready load did not spawn: {error}"));
            let mut non_ready_session =
                UiDocumentSession::loading(non_ready_descriptor.clone(), non_ready_ticket)
                    .unwrap_or_else(|error| {
                        panic!("failed to create non-Ready UI session: {error}")
                    });
            let candidate_document = cx.new(|_| DocumentBuffer::from_text("candidate"));
            let candidate_editor_document = candidate_document.clone();
            let candidate_editor = cx.new(|editor_cx| {
                SourceEditor::new(candidate_editor_document, umark_light(), window, editor_cx)
            });
            let candidate_preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let candidate_persistence = DocumentPersistenceSession::for_loaded_file(
                non_ready_id,
                canonical(&non_ready_descriptor),
                FileRevision::new(FileContentHash::from_bytes([4; 32]), 9),
            )
            .unwrap_or_else(|error| panic!("failed to initialize non-Ready persistence: {error}"));
            let candidate = ReadyDocumentSession::try_new(
                &non_ready_descriptor,
                candidate_document,
                candidate_editor,
                candidate_preview,
                candidate_persistence,
                cx,
            )
            .unwrap_or_else(|error| panic!("failed to create non-Ready candidate: {error}"));
            assert!(matches!(
                non_ready_session.replace_ready_after_confirmed_reload(candidate),
                Err(DocumentSessionError::ReloadRequiresReady)
            ));

            EmptyHarness
        });
    }

    fn run_ready_entity_identity_test(
        cx: &mut TestAppContext,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut coordinator = DocumentLoadCoordinator::new()?;
        let id = session(1)?;
        let descriptor = descriptor(id, "ready.md");
        let ticket = spawned(coordinator.prepare(id, canonical(&descriptor))?)?;
        let generation = ticket.generation();
        let (harness, cx) = cx.add_window_view(move |window, cx| {
            let document = cx.new(|_| DocumentBuffer::from_text("# Ready\n\n中文 😀\n"));
            let editor_document = document.clone();
            let source_editor = cx.new(|editor_cx| {
                SourceEditor::new(editor_document, umark_light(), window, editor_cx)
            });
            let preview = cx.new(|preview_cx| {
                NativePreview::new(Arc::new(Default::default()), umark_light(), preview_cx)
            });
            let file_revision = FileRevision::new(FileContentHash::from_bytes([7; 32]), 21);
            let persistence = DocumentPersistenceSession::for_loaded_file(
                descriptor.id,
                canonical(&descriptor),
                file_revision,
            )
            .unwrap_or_else(|error| panic!("failed to initialize persistence: {error}"));
            let ready = ReadyDocumentSession::try_new(
                &descriptor,
                document,
                source_editor,
                preview,
                persistence,
                cx,
            )
            .unwrap_or_else(|error| panic!("failed to construct ready test session: {error}"));
            let mut session =
                UiDocumentSession::loading(descriptor, ticket).unwrap_or_else(|error| {
                    panic!("failed to construct loading test session: {error}")
                });
            assert_eq!(
                session.apply_ready(generation, ready),
                SessionTransition::Applied
            );
            ReadySessionHarness { session }
        });

        let before = harness.read_with(cx, |harness, app| observe_ready(&harness.session, app))?;
        let (source_editor, preview) = harness.read_with(cx, |harness, _| {
            let DocumentLoadState::Ready { session, .. } = &harness.session.load_state else {
                panic!("identity harness must remain ready");
            };
            (session.source_editor().clone(), session.preview().clone())
        });
        let preview_before = preview.read_with(cx, |preview, _| preview.capture_scroll_position());
        source_editor.update(cx, |editor, cx| {
            editor.restore_vertical_scroll_offset(24.0, cx);
        });
        let source_after_scroll =
            source_editor.read_with(cx, |editor, _| editor.vertical_scroll_offset());
        assert_eq!(
            preview.read_with(cx, |preview, _| preview.capture_scroll_position()),
            preview_before
        );
        preview.update(cx, |preview, cx| {
            preview.restore_scroll_position(PreviewScrollPosition::new(3, 12.0), cx);
        });
        assert_eq!(
            source_editor.read_with(cx, |editor, _| editor.vertical_scroll_offset()),
            source_after_scroll
        );

        let macchiato = catppuccin_macchiato();
        source_editor.update(cx, |editor, cx| {
            editor.set_theme(macchiato.clone(), cx);
        });
        preview.update(cx, |preview, cx| {
            preview.set_theme(macchiato.clone(), cx);
        });
        assert_eq!(
            source_editor.read_with(cx, |editor, _| editor.resolved_theme_id().clone()),
            macchiato.id.clone()
        );
        assert_eq!(
            preview.read_with(cx, |preview, _| preview.resolved_theme_id().clone()),
            macchiato.id.clone()
        );
        harness.update(cx, |harness, _| {
            assert!(harness.session.set_view_mode(DocumentViewMode::Split));
        });
        let after_split =
            harness.read_with(cx, |harness, app| observe_ready(&harness.session, app))?;
        harness.update(cx, |harness, _| {
            assert!(harness.session.set_view_mode(DocumentViewMode::Preview));
        });
        let after_preview =
            harness.read_with(cx, |harness, app| observe_ready(&harness.session, app))?;
        harness.update(cx, |harness, _| {
            assert!(harness.session.set_view_mode(DocumentViewMode::Split));
            assert!(harness.session.set_split_ratio(0.68));
            assert!(harness.session.set_view_mode(DocumentViewMode::Source));
        });
        let after_source = harness.read_with(cx, |harness, app| {
            assert_eq!(harness.session.split_ratio().get(), 0.68);
            observe_ready(&harness.session, app)
        })?;

        assert_eq!(before, after_split);
        assert_eq!(before, after_preview);
        assert_eq!(before, after_source);
        assert_eq!(
            harness.read_with(cx, |harness, _| harness.session.view_mode()),
            DocumentViewMode::Source
        );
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
