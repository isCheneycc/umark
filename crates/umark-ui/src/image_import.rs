//! Finder/clipboard image batch coordination and exact Markdown transactions.
//!
//! GPUI supplies public `ExternalPaths` and encoded `Image` clipboard entries.
//! This module converts those local inputs into renderer-neutral
//! `umark-assets` jobs, but keeps every filesystem operation in functions named
//! `_blocking`. It never decodes an image or logs its bytes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{ClipboardEntry, ClipboardItem};
use umark_assets::{
    AttachmentError, AttachmentImportJob, AttachmentImportOutcome, AttachmentImportPlan,
    AttachmentImportRequest, AttachmentPolicy, OrphanDiagnostic, TemporaryAttachmentImportJob,
    TemporaryAttachmentImportOutcome, TemporaryAttachmentSessionId,
};
use umark_document::{
    AnchorBias, DocumentIdentity, DocumentRevision, EditKind, EditTransaction, Selection, TextEdit,
    TransactionError, Utf8Offset,
};
use umark_workspace::DocumentSessionId;

static NEXT_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

/// User input lane that initiated one batch.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ImageImportOrigin {
    /// Public GPUI `ExternalPaths` from Finder drag/drop.
    FinderDrop,
    /// File-backed entries from public GPUI Clipboard.
    ClipboardFile,
    /// Encoded bitmap/PNG/TIFF entry from public GPUI Clipboard.
    ClipboardBitmap,
}

/// Editor selection authority used for the one final Markdown transaction.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ImageInsertionLane {
    /// Edit mode uses RichEditor source selection.
    Rich,
    /// Split mode uses SourceEditor selection.
    Source,
}

/// Immutable identity captured when the user starts an import.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageImportTicket {
    coordinator_id: u64,
    generation: u64,
    session_id: DocumentSessionId,
    ready_generation: u64,
    canonical_path: PathBuf,
    document_identity: DocumentIdentity,
    document_revision: DocumentRevision,
    selection: Selection,
    lane: ImageInsertionLane,
    origin: ImageImportOrigin,
    item_count: usize,
}

impl ImageImportTicket {
    /// Owning document session.
    #[must_use]
    pub const fn session_id(&self) -> DocumentSessionId {
        self.session_id
    }

    /// Saved path identity used by every import plan.
    #[must_use]
    pub fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }

    /// Captured selection to replace atomically.
    #[must_use]
    pub const fn selection(&self) -> Selection {
        self.selection
    }

    /// Input lane.
    #[must_use]
    pub const fn origin(&self) -> ImageImportOrigin {
        self.origin
    }

    /// Editor lane captured by the user action.
    #[must_use]
    pub const fn lane(&self) -> ImageInsertionLane {
        self.lane
    }

    /// Number of independently imported items.
    #[must_use]
    pub const fn item_count(&self) -> usize {
        self.item_count
    }

    /// Monotonic action generation used for progress/stale-result identity.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }
}

/// Current session evidence rechecked after background publication.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageImportObservedState {
    /// Ready entity generation.
    pub ready_generation: u64,
    /// Current saved path.
    pub canonical_path: PathBuf,
    /// Current document identity.
    pub document_identity: DocumentIdentity,
    /// Current committed revision.
    pub document_revision: DocumentRevision,
    /// Current selection in the captured lane.
    pub selection: Selection,
    /// Current insertion lane.
    pub lane: ImageInsertionLane,
    /// True only for editable, InSync, non-conflict sessions.
    pub eligible: bool,
}

/// Stale/unsafe arbitration for one completed batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageImportAcceptance {
    /// The exact completion may apply its Markdown transaction.
    Accepted,
    /// Ticket belongs to another coordinator instance.
    ForeignCoordinator,
    /// A newer import superseded this generation.
    StaleGeneration,
    /// Owning tab no longer exists.
    Closed,
    /// Save As/Rename/Move changed the session path.
    PathChanged,
    /// Ready entity or document identity/revision changed.
    DocumentChanged,
    /// Mode/lane or insertion selection changed while work was pending.
    SelectionChanged,
    /// Conflict, inaccessible, DeletedOnDisk, read-only, composition, or save
    /// state prohibits mutation.
    UnsafeDocumentState,
}

/// Monotonic per-session stale-result coordinator.
#[derive(Debug)]
pub struct ImageImportCoordinator {
    coordinator_id: u64,
    generation: u64,
    active: HashMap<DocumentSessionId, u64>,
}

impl ImageImportCoordinator {
    /// Creates a process-local coordinator identity.
    pub fn new() -> Result<Self, ImageImportCoordinatorError> {
        let coordinator_id = NEXT_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| ImageImportCoordinatorError::IdentityExhausted)?;
        Ok(Self {
            coordinator_id,
            generation: 0,
            active: HashMap::new(),
        })
    }

    /// Captures exact session/document/selection identity before background I/O.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        session_id: DocumentSessionId,
        ready_generation: u64,
        canonical_path: PathBuf,
        document_identity: DocumentIdentity,
        document_revision: DocumentRevision,
        selection: Selection,
        lane: ImageInsertionLane,
        origin: ImageImportOrigin,
        item_count: usize,
    ) -> Result<ImageImportTicket, ImageImportCoordinatorError> {
        if item_count == 0 {
            return Err(ImageImportCoordinatorError::EmptyBatch);
        }
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or(ImageImportCoordinatorError::IdentityExhausted)?;
        self.active.insert(session_id, self.generation);
        Ok(ImageImportTicket {
            coordinator_id: self.coordinator_id,
            generation: self.generation,
            session_id,
            ready_generation,
            canonical_path,
            document_identity,
            document_revision,
            selection,
            lane,
            origin,
            item_count,
        })
    }

    /// Rechecks every identity before permitting document mutation.
    #[must_use]
    pub fn accept(
        &mut self,
        ticket: &ImageImportTicket,
        observed: Option<&ImageImportObservedState>,
    ) -> ImageImportAcceptance {
        if ticket.coordinator_id != self.coordinator_id {
            return ImageImportAcceptance::ForeignCoordinator;
        }
        if self.active.get(&ticket.session_id) != Some(&ticket.generation) {
            return ImageImportAcceptance::StaleGeneration;
        }
        self.active.remove(&ticket.session_id);
        let Some(observed) = observed else {
            return ImageImportAcceptance::Closed;
        };
        if observed.canonical_path != ticket.canonical_path {
            return ImageImportAcceptance::PathChanged;
        }
        if observed.ready_generation != ticket.ready_generation
            || observed.document_identity != ticket.document_identity
            || observed.document_revision != ticket.document_revision
        {
            return ImageImportAcceptance::DocumentChanged;
        }
        if observed.selection != ticket.selection || observed.lane != ticket.lane {
            return ImageImportAcceptance::SelectionChanged;
        }
        if !observed.eligible {
            return ImageImportAcceptance::UnsafeDocumentState;
        }
        ImageImportAcceptance::Accepted
    }

    /// Makes every late completion for a closed session stale.
    pub fn close_session(&mut self, session_id: DocumentSessionId) {
        self.active.remove(&session_id);
    }
}

/// Coordinator construction/preparation failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageImportCoordinatorError {
    /// Process-local generation exhausted.
    IdentityExhausted,
    /// A no-item action must not create progress or a transaction.
    EmptyBatch,
}

/// Executor-neutral batch over independently fallible attachment jobs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageImportBatchJob {
    requests: Vec<AttachmentImportRequest>,
    policy: AttachmentPolicy,
}

/// Executor-neutral Untitled batch bound to a Recovery-derived session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemporaryImageImportBatchJob {
    requests: Vec<AttachmentImportRequest>,
    root: PathBuf,
    session_id: TemporaryAttachmentSessionId,
    policy: AttachmentPolicy,
}

impl TemporaryImageImportBatchJob {
    /// Retains user selection order while capturing the exact temporary root.
    #[must_use]
    pub fn new(
        requests: Vec<AttachmentImportRequest>,
        root: PathBuf,
        session_id: TemporaryAttachmentSessionId,
        policy: AttachmentPolicy,
    ) -> Self {
        Self {
            requests,
            root,
            session_id,
            policy,
        }
    }

    /// Runs every item independently inside the Recovery-bound directory.
    #[must_use]
    pub fn run_blocking(self) -> ImageImportBatchResult {
        let items = self
            .requests
            .into_iter()
            .map(|request| {
                TemporaryAttachmentImportJob::new(
                    request,
                    self.root.clone(),
                    self.session_id.clone(),
                    self.policy.clone(),
                )
                .run_blocking()
                .map(|outcome| ImageImportItemOutcome::Temporary(Box::new(outcome)))
            })
            .collect();
        ImageImportBatchResult { items }
    }
}

#[derive(Debug)]
enum ImageImportItemOutcome {
    Published(Box<AttachmentImportOutcome>),
    Temporary(Box<TemporaryAttachmentImportOutcome>),
}

impl ImageImportItemOutcome {
    fn markdown(&self) -> &str {
        match self {
            Self::Published(outcome) => outcome.markdown(),
            Self::Temporary(outcome) => outcome.markdown(),
        }
    }

    fn cleanup_after_rejection_blocking(&mut self) -> Vec<OrphanDiagnostic> {
        match self {
            Self::Published(outcome) => {
                match outcome.cleanup_after_transaction_failure_blocking() {
                    umark_assets::AttachmentCleanupOutcome::Orphan(diagnostic) => vec![diagnostic],
                    umark_assets::AttachmentCleanupOutcome::Cleaned
                    | umark_assets::AttachmentCleanupOutcome::NothingCreated
                    | umark_assets::AttachmentCleanupOutcome::AlreadyAbsent => Vec::new(),
                }
            }
            Self::Temporary(outcome) => outcome.cleanup_after_transaction_failure_blocking(),
        }
    }

    fn finalize_after_commit_blocking(&mut self) -> Result<(), AttachmentError> {
        match self {
            Self::Published(outcome) => outcome
                .finalize_after_markdown_commit_blocking()
                .map(|_| ()),
            Self::Temporary(outcome) => outcome
                .finalize_after_markdown_commit_blocking()
                .map(|_| ()),
        }
    }
}

impl ImageImportBatchJob {
    /// Retains user selection order.
    #[must_use]
    pub fn new(requests: Vec<AttachmentImportRequest>, policy: AttachmentPolicy) -> Self {
        Self { requests, policy }
    }

    /// Runs every item even if another item fails.
    #[must_use]
    pub fn run_blocking(self) -> ImageImportBatchResult {
        let items = self
            .requests
            .into_iter()
            .map(|request| {
                AttachmentImportPlan::try_new(request, self.policy.clone())
                    .and_then(|plan| AttachmentImportJob::new(plan).run_blocking())
                    .map(|outcome| ImageImportItemOutcome::Published(Box::new(outcome)))
            })
            .collect();
        ImageImportBatchResult { items }
    }
}

/// Ordered per-item results for one user action.
#[derive(Debug)]
pub struct ImageImportBatchResult {
    items: Vec<Result<ImageImportItemOutcome, AttachmentError>>,
}

impl ImageImportBatchResult {
    /// Number of successfully published/referenced attachments.
    #[must_use]
    pub fn success_count(&self) -> usize {
        self.items.iter().filter(|item| item.is_ok()).count()
    }

    /// Number of independently failed items.
    #[must_use]
    pub fn failure_count(&self) -> usize {
        self.items.len().saturating_sub(self.success_count())
    }

    /// Bounded user-facing failures in original selection order.
    #[must_use]
    pub fn failure_messages(&self) -> Vec<String> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                item.as_ref()
                    .err()
                    .map(|error| format!("Image {}: {error}", index + 1))
            })
            .collect()
    }

    /// Joins successful Markdown fragments in original selection order.
    #[must_use]
    pub fn markdown_replacement(&self) -> String {
        self.items
            .iter()
            .filter_map(|item| item.as_ref().ok())
            .map(ImageImportItemOutcome::markdown)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Cleans each exact Copy/Move target when no Markdown transaction commits.
    #[must_use]
    pub fn cleanup_after_rejection_blocking(&mut self) -> Vec<OrphanDiagnostic> {
        self.items
            .iter_mut()
            .filter_map(|item| item.as_mut().ok())
            .flat_map(ImageImportItemOutcome::cleanup_after_rejection_blocking)
            .collect()
    }

    /// Finalizes exact Move sources after the Markdown transaction commits.
    #[must_use]
    pub fn finalize_after_commit_blocking(&mut self) -> Vec<AttachmentError> {
        self.items
            .iter_mut()
            .filter_map(|item| item.as_mut().ok())
            .filter_map(|outcome| outcome.finalize_after_commit_blocking().err())
            .collect()
    }
}

/// Builds the sole transaction for all successful items in a user action.
pub fn image_import_transaction(
    ticket: &ImageImportTicket,
    result: &ImageImportBatchResult,
) -> Result<Option<EditTransaction>, TransactionError> {
    let replacement = result.markdown_replacement();
    if replacement.is_empty() {
        return Ok(None);
    }
    let span = ticket.selection.ordered_span();
    let caret = span.start().get().checked_add(replacement.len()).ok_or(
        TransactionError::AnchorTransform(umark_document::AnchorTransformError::OffsetOverflow {
            offset: span.start(),
            replaced: span,
            replacement_len_bytes: replacement.len(),
        }),
    )?;
    let selection_after = Selection::collapsed_at(Utf8Offset::new(caret), AnchorBias::After);
    EditTransaction::try_new(
        [TextEdit::new(span, replacement)],
        ticket.selection,
        selection_after,
        EditKind::Image,
        ticket.document_revision,
    )
    .map(Some)
}

/// Extracts public GPUI clipboard image/file entries without AppKit or private API.
#[must_use]
pub fn attachment_requests_from_clipboard(
    clipboard: ClipboardItem,
    document_path: &Path,
    naming_generation: u64,
) -> ClipboardAttachmentRequests {
    let mut requests = Vec::new();
    let mut origins = Vec::new();
    let mut raw_index = 0usize;
    for entry in clipboard.into_entries() {
        match entry {
            ClipboardEntry::Image(image) => {
                raw_index += 1;
                requests.push(AttachmentImportRequest::from_encoded_bytes(
                    image.bytes,
                    format!(
                        "pasted-image-{naming_generation}-{raw_index}.{}",
                        image.format.extension()
                    ),
                    document_path.to_path_buf(),
                ));
                origins.push(ImageImportOrigin::ClipboardBitmap);
            }
            ClipboardEntry::ExternalPaths(paths) => {
                for path in paths.0 {
                    if is_image_path(&path) {
                        requests.push(AttachmentImportRequest::new(
                            path,
                            document_path.to_path_buf(),
                        ));
                        origins.push(ImageImportOrigin::ClipboardFile);
                    }
                }
            }
            ClipboardEntry::String(_) => {}
        }
    }
    ClipboardAttachmentRequests { requests, origins }
}

/// Ordered clipboard requests and their exact source kinds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClipboardAttachmentRequests {
    /// Requests in pasteboard selection order.
    pub requests: Vec<AttachmentImportRequest>,
    /// One origin per request.
    pub origins: Vec<ImageImportOrigin>,
}

/// Reports whether public GPUI clipboard entries contain at least one image.
///
/// String entries, including remote image URLs, deliberately return `false`
/// so the normal editor paste lane preserves the text without downloading it.
#[must_use]
pub fn clipboard_contains_images(clipboard: &ClipboardItem) -> bool {
    clipboard.entries().iter().any(|entry| match entry {
        ClipboardEntry::Image(_) => true,
        ClipboardEntry::ExternalPaths(paths) => paths.0.iter().any(|path| is_image_path(path)),
        ClipboardEntry::String(_) => false,
    })
}

/// Extensions accepted as local image import candidates.
#[must_use]
pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            [
                "png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "heic", "bmp", "tif", "tiff",
                "ico", "pnm", "pbm", "ppm", "pgm",
            ]
            .iter()
            .any(|candidate| extension.eq_ignore_ascii_case(candidate))
        })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths, Image, ImageFormat};
    use umark_assets::{AttachmentImportRequest, AttachmentPolicy};
    use umark_document::{AnchorBias, DocumentBuffer, Selection, Utf8Offset};
    use umark_workspace::DocumentSessionId;

    use super::{
        ImageImportAcceptance, ImageImportBatchJob, ImageImportCoordinator,
        ImageImportObservedState, ImageImportOrigin, ImageInsertionLane,
        attachment_requests_from_clipboard, image_import_transaction,
    };

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    fn scratch(label: &str) -> PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "umark-ui-image-import-{label}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir(&path)
            .unwrap_or_else(|error| panic!("failed to create scratch directory: {error}"));
        fs::canonicalize(&path)
            .unwrap_or_else(|error| panic!("failed to canonicalize scratch directory: {error}"))
    }

    fn session_id() -> DocumentSessionId {
        DocumentSessionId::try_new(41)
            .unwrap_or_else(|error| panic!("session identity failed: {error}"))
    }

    #[test]
    fn clipboard_bitmap_and_files_preserve_entry_and_path_order_without_bytes_in_debug() {
        let root = scratch("clipboard-order");
        let document = root.join("document.md");
        let first = root.join("一.png");
        let ignored = root.join("notes.txt");
        let second = root.join("two.JPG");
        let item = ClipboardItem {
            entries: vec![
                ClipboardEntry::ExternalPaths(ExternalPaths(
                    vec![first.clone(), ignored, second.clone()].into(),
                )),
                ClipboardEntry::Image(Image::from_bytes(
                    ImageFormat::Tiff,
                    b"encoded TIFF bytes".to_vec(),
                )),
            ],
        };
        let extracted = attachment_requests_from_clipboard(item, &document, 7);
        assert_eq!(extracted.requests.len(), 3);
        assert_eq!(extracted.requests[0].source_path(), Some(first.as_path()));
        assert_eq!(extracted.requests[1].source_path(), Some(second.as_path()));
        let debug = format!("{:?}", extracted.requests[2]);
        assert!(debug.contains("byte_len"));
        assert!(!debug.contains("101, 110, 99"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn mixed_batch_commits_successes_in_one_image_transaction_and_keeps_physical_asset_on_undo() {
        let root = scratch("mixed-batch");
        let document_path = root.join("document.md");
        let valid = root.join("valid.png");
        let missing = root.join("missing.png");
        fs::write(&document_path, b"before after")
            .unwrap_or_else(|error| panic!("failed to write document: {error}"));
        fs::write(&valid, b"image")
            .unwrap_or_else(|error| panic!("failed to write image: {error}"));
        let requests = vec![
            AttachmentImportRequest::new(valid, document_path.clone()),
            AttachmentImportRequest::new(missing, document_path.clone()),
        ];
        let mut document = DocumentBuffer::from_text("before after");
        let snapshot = document.snapshot();
        let selection = Selection::collapsed_at(Utf8Offset::new(7), AnchorBias::After);
        let mut coordinator = ImageImportCoordinator::new()
            .unwrap_or_else(|error| panic!("coordinator failed: {error:?}"));
        let ticket = coordinator
            .prepare(
                session_id(),
                1,
                document_path.clone(),
                snapshot.document_identity().clone(),
                snapshot.revision(),
                selection,
                ImageInsertionLane::Rich,
                ImageImportOrigin::FinderDrop,
                2,
            )
            .unwrap_or_else(|error| panic!("prepare failed: {error:?}"));
        let mut result =
            ImageImportBatchJob::new(requests, AttachmentPolicy::default()).run_blocking();
        assert_eq!(result.success_count(), 1);
        assert_eq!(result.failure_count(), 1);
        let observed = ImageImportObservedState {
            ready_generation: 1,
            canonical_path: document_path,
            document_identity: snapshot.document_identity().clone(),
            document_revision: snapshot.revision(),
            selection,
            lane: ImageInsertionLane::Rich,
            eligible: true,
        };
        assert_eq!(
            coordinator.accept(&ticket, Some(&observed)),
            ImageImportAcceptance::Accepted
        );
        let transaction = image_import_transaction(&ticket, &result)
            .unwrap_or_else(|error| panic!("transaction construction failed: {error}"))
            .unwrap_or_else(|| panic!("one success must create a transaction"));
        let after_selection = transaction.selection_after();
        document
            .apply_transaction(transaction)
            .unwrap_or_else(|error| panic!("transaction failed: {error}"));
        let inserted = document
            .slice_to_string(
                umark_document::SourceSpan::try_new(
                    Utf8Offset::new(7),
                    after_selection.head.offset,
                )
                .unwrap_or_else(|error| panic!("span failed: {error}")),
            )
            .unwrap_or_else(|error| panic!("slice failed: {error}"));
        assert!(inserted.starts_with("![valid]("));
        let target = root.join("assets/document/valid.png");
        assert!(target.exists());
        document
            .undo()
            .unwrap_or_else(|error| panic!("undo failed: {error}"));
        assert!(target.exists(), "Undo must not delete the physical asset");
        assert!(result.finalize_after_commit_blocking().is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn closed_path_changed_and_new_edit_results_are_rejected() {
        let path = PathBuf::from("/tmp/document.md");
        let document = DocumentBuffer::from_text("text");
        let snapshot = document.snapshot();
        let selection = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);

        for expected in [
            ImageImportAcceptance::Closed,
            ImageImportAcceptance::PathChanged,
            ImageImportAcceptance::DocumentChanged,
        ] {
            let mut coordinator = ImageImportCoordinator::new()
                .unwrap_or_else(|error| panic!("coordinator failed: {error:?}"));
            let ticket = coordinator
                .prepare(
                    session_id(),
                    1,
                    path.clone(),
                    snapshot.document_identity().clone(),
                    snapshot.revision(),
                    selection,
                    ImageInsertionLane::Source,
                    ImageImportOrigin::ClipboardFile,
                    1,
                )
                .unwrap_or_else(|error| panic!("prepare failed: {error:?}"));
            let observed = match expected {
                ImageImportAcceptance::Closed => None,
                ImageImportAcceptance::PathChanged => Some(ImageImportObservedState {
                    ready_generation: 1,
                    canonical_path: PathBuf::from("/tmp/renamed.md"),
                    document_identity: snapshot.document_identity().clone(),
                    document_revision: snapshot.revision(),
                    selection,
                    lane: ImageInsertionLane::Source,
                    eligible: true,
                }),
                ImageImportAcceptance::DocumentChanged => Some(ImageImportObservedState {
                    ready_generation: 2,
                    canonical_path: path.clone(),
                    document_identity: snapshot.document_identity().clone(),
                    document_revision: snapshot.revision(),
                    selection,
                    lane: ImageInsertionLane::Source,
                    eligible: true,
                }),
                _ => unreachable!(),
            };
            assert_eq!(coordinator.accept(&ticket, observed.as_ref()), expected);
        }
    }

    #[test]
    #[ignore = "run through scripts/run-stability-soak.sh"]
    fn image_ticket_generation_soak_accepts_only_latest() {
        let seed = std::env::var("UMARK_SOAK_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x554d_4152_4b14_0003);
        let path = PathBuf::from("/tmp/umark-image-ticket-soak.md");
        let document = DocumentBuffer::from_text("text");
        let snapshot = document.snapshot();
        let selection = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
        let mut coordinator = ImageImportCoordinator::new()
            .unwrap_or_else(|error| panic!("coordinator failed: {error:?}"));
        let mut tickets = Vec::with_capacity(500);
        for index in 0..500 {
            tickets.push(
                coordinator
                    .prepare(
                        session_id(),
                        1,
                        path.clone(),
                        snapshot.document_identity().clone(),
                        snapshot.revision(),
                        selection,
                        if (seed.wrapping_add(index)) % 2 == 0 {
                            ImageInsertionLane::Rich
                        } else {
                            ImageInsertionLane::Source
                        },
                        ImageImportOrigin::ClipboardBitmap,
                        1,
                    )
                    .unwrap_or_else(|error| panic!("prepare {index}: {error:?}")),
            );
        }
        let latest = tickets.pop().unwrap_or_else(|| panic!("tickets missing"));
        for ticket in tickets.into_iter().rev() {
            assert_eq!(
                coordinator.accept(&ticket, None),
                ImageImportAcceptance::StaleGeneration
            );
        }
        let observed = ImageImportObservedState {
            ready_generation: 1,
            canonical_path: path,
            document_identity: snapshot.document_identity().clone(),
            document_revision: snapshot.revision(),
            selection,
            lane: latest.lane(),
            eligible: true,
        };
        assert_eq!(
            coordinator.accept(&latest, Some(&observed)),
            ImageImportAcceptance::Accepted
        );
        assert_eq!(
            coordinator.accept(&latest, Some(&observed)),
            ImageImportAcceptance::StaleGeneration
        );
        eprintln!("ImageTicketSoakF1 seed={seed} generations=500 latest=only");
    }

    #[test]
    fn untitled_clipboard_bitmap_and_file_share_one_recovery_bound_transaction() {
        let root = scratch("untitled-batch");
        let temporary_root = root.join("TemporaryAttachments");
        let source = root.join("文件 😀.png");
        fs::write(&source, b"file image")
            .unwrap_or_else(|error| panic!("failed to write file image: {error}"));
        let temporary_session_id = umark_assets::TemporaryAttachmentSessionId::try_new(
            "abababababababababababababababababababababababababababababababab",
        )
        .unwrap_or_else(|error| panic!("temporary identity failed: {error}"));
        let synthetic_document = temporary_root
            .join(temporary_session_id.as_str())
            .join("Untitled.md");
        let requests = vec![
            AttachmentImportRequest::new(source, synthetic_document.clone()),
            AttachmentImportRequest::from_encoded_bytes(
                b"bitmap image".to_vec(),
                "pasted-image.png",
                synthetic_document.clone(),
            ),
        ];
        let mut document = DocumentBuffer::from_text("# Untitled\n");
        let snapshot = document.snapshot();
        let selection =
            Selection::collapsed_at(Utf8Offset::new(document.len_bytes()), AnchorBias::After);
        let mut coordinator = ImageImportCoordinator::new()
            .unwrap_or_else(|error| panic!("coordinator failed: {error:?}"));
        let ticket = coordinator
            .prepare(
                session_id(),
                1,
                synthetic_document,
                snapshot.document_identity().clone(),
                snapshot.revision(),
                selection,
                ImageInsertionLane::Source,
                ImageImportOrigin::ClipboardBitmap,
                2,
            )
            .unwrap_or_else(|error| panic!("prepare failed: {error:?}"));
        let mut result = super::TemporaryImageImportBatchJob::new(
            requests,
            temporary_root.clone(),
            temporary_session_id,
            AttachmentPolicy::default(),
        )
        .run_blocking();
        assert_eq!(result.success_count(), 2);
        assert_eq!(result.failure_count(), 0);
        let transaction = image_import_transaction(&ticket, &result)
            .unwrap_or_else(|error| panic!("transaction failed: {error}"))
            .unwrap_or_else(|| panic!("two successful imports must create a transaction"));
        document
            .apply_transaction(transaction)
            .unwrap_or_else(|error| panic!("document transaction failed: {error}"));
        let markdown = document.materialize_text();
        assert_eq!(markdown.matches("umark-temp-asset://").count(), 2);
        assert!(result.finalize_after_commit_blocking().is_empty());
        let _ = fs::remove_dir_all(root);
    }
}
