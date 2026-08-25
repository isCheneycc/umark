//! Staged attachment import job and transaction-aware cleanup.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest as _, Sha256};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;

use crate::link::{lexical_normalize_absolute, markdown_image, markdown_path, relative_path};
use crate::naming::AttachmentNameParts;
use crate::orphan::{CreatedAttachmentIdentity, OrphanDiagnostic, OrphanStage};
use crate::{AttachmentError, AttachmentMode, AttachmentPolicy, LinkStyle, NameStrategy, io_error};

static NEXT_STAGING_ID: AtomicU64 = AtomicU64::new(1);

/// One renderer-neutral import request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttachmentImportRequest {
    source: AttachmentImportSource,
    document_path: PathBuf,
    alt_text: Option<String>,
}

/// Local input accepted by the import core.
#[derive(Clone, Eq, PartialEq)]
pub enum AttachmentImportSource {
    /// Existing local ordinary file.
    File(PathBuf),
    /// Already-encoded image bytes supplied by a trusted local input boundary.
    EncodedBytes {
        /// Suggested single-component file name including format extension.
        suggested_file_name: String,
        /// Encoded bytes; never included in Debug output outside this crate.
        bytes: Vec<u8>,
    },
}

impl fmt::Debug for AttachmentImportSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => formatter.debug_tuple("File").field(path).finish(),
            Self::EncodedBytes {
                suggested_file_name,
                bytes,
            } => formatter
                .debug_struct("EncodedBytes")
                .field("suggested_file_name", suggested_file_name)
                .field("byte_len", &bytes.len())
                .finish_non_exhaustive(),
        }
    }
}

impl AttachmentImportRequest {
    /// Creates a request. Filesystem validation is deferred to the blocking job.
    #[must_use]
    pub fn new(source_path: PathBuf, document_path: PathBuf) -> Self {
        Self {
            source: AttachmentImportSource::File(source_path),
            document_path,
            alt_text: None,
        }
    }

    /// Creates a request from public clipboard image bytes.
    #[must_use]
    pub fn from_encoded_bytes(
        bytes: Vec<u8>,
        suggested_file_name: impl Into<String>,
        document_path: PathBuf,
    ) -> Self {
        Self {
            source: AttachmentImportSource::EncodedBytes {
                suggested_file_name: suggested_file_name.into(),
                bytes,
            },
            document_path,
            alt_text: None,
        }
    }

    /// Overrides the Unicode-preserving source-stem alt text.
    #[must_use]
    pub fn with_alt_text(mut self, alt_text: impl Into<String>) -> Self {
        self.alt_text = Some(alt_text.into());
        self
    }

    /// Requested source path.
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        match &self.source {
            AttachmentImportSource::File(path) => Some(path),
            AttachmentImportSource::EncodedBytes { .. } => None,
        }
    }

    /// Local input identity without exposing encoded bytes through Debug.
    #[must_use]
    pub const fn source(&self) -> &AttachmentImportSource {
        &self.source
    }

    /// Optional caller-supplied alternative text.
    #[must_use]
    pub fn alt_text(&self) -> Option<&str> {
        self.alt_text.as_deref()
    }

    /// Saved Markdown document path used for destination and link resolution.
    #[must_use]
    pub fn document_path(&self) -> &Path {
        &self.document_path
    }
}

/// Validated lexical plan with no filesystem side effects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttachmentImportPlan {
    source: AttachmentImportSource,
    source_name_path: PathBuf,
    document_path: PathBuf,
    document_directory: PathBuf,
    destination_directory: PathBuf,
    alt_text: String,
    policy: AttachmentPolicy,
}

impl AttachmentImportPlan {
    /// Validates absolute identities, template containment, and Unicode naming.
    pub fn try_new(
        request: AttachmentImportRequest,
        policy: AttachmentPolicy,
    ) -> Result<Self, AttachmentError> {
        if !request.document_path.is_absolute() {
            return Err(AttachmentError::PathMustBeAbsolute {
                field: "document",
                path: request.document_path,
            });
        }
        let (source, source_name_path) = match request.source {
            AttachmentImportSource::File(path) => {
                if !path.is_absolute() {
                    return Err(AttachmentError::PathMustBeAbsolute {
                        field: "source",
                        path,
                    });
                }
                let path = lexical_normalize_absolute(&path)?;
                (AttachmentImportSource::File(path.clone()), path)
            }
            AttachmentImportSource::EncodedBytes {
                suggested_file_name,
                bytes,
            } => {
                let path = PathBuf::from(&suggested_file_name);
                if path.components().count() != 1
                    || !matches!(path.components().next(), Some(Component::Normal(_)))
                {
                    return Err(AttachmentError::InvalidDocumentPath {
                        part: "single-component encoded-byte file name",
                        path,
                    });
                }
                (
                    AttachmentImportSource::EncodedBytes {
                        suggested_file_name,
                        bytes,
                    },
                    path,
                )
            }
        };
        let document_path = lexical_normalize_absolute(&request.document_path)?;
        let document_directory = document_path
            .parent()
            .ok_or_else(|| AttachmentError::InvalidDocumentPath {
                part: "parent directory",
                path: document_path.clone(),
            })?
            .to_path_buf();
        let relative_directory = policy.expanded_directory(&document_path)?;
        let destination_directory =
            lexical_normalize_absolute(&document_directory.join(relative_directory))?;
        if !destination_directory.starts_with(&document_directory) {
            return Err(AttachmentError::DirectoryTraversal {
                template: policy.directory_template.clone(),
            });
        }
        let names = AttachmentNameParts::from_source(&source_name_path)?;
        let alt_text = request
            .alt_text
            .unwrap_or_else(|| names.original_stem().to_owned());
        Ok(Self {
            source,
            source_name_path,
            document_path,
            document_directory,
            destination_directory,
            alt_text,
            policy,
        })
    }

    /// Normalized source path.
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        match &self.source {
            AttachmentImportSource::File(path) => Some(path),
            AttachmentImportSource::EncodedBytes { .. } => None,
        }
    }

    /// Normalized target directory.
    #[must_use]
    pub fn destination_directory(&self) -> &Path {
        &self.destination_directory
    }

    /// Effective policy.
    #[must_use]
    pub fn policy(&self) -> &AttachmentPolicy {
        &self.policy
    }
}

/// Explicit filesystem state of an import job/outcome.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AttachmentImportState {
    /// No filesystem side effect has occurred.
    Planned,
    /// A complete hidden staging file exists; Markdown must not reference it.
    Staged,
    /// A complete final target was atomically published.
    Published,
    /// Reference mode validated a source and produced no new file.
    Referenced,
    /// The exact published file was removed after transaction rejection.
    RolledBack,
    /// Markdown commit succeeded; Move source finalization has been attempted.
    Committed,
}

/// Executor-neutral blocking job. Callers choose where `run_blocking` executes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttachmentImportJob {
    plan: AttachmentImportPlan,
}

impl AttachmentImportJob {
    /// Wraps a validated plan without performing I/O.
    #[must_use]
    pub fn new(plan: AttachmentImportPlan) -> Self {
        Self { plan }
    }

    /// Runs source validation, bounded staging, and atomic publication.
    ///
    /// Reference mode performs validation only. Copy and Move stage a complete
    /// file under a hidden `create_new` name, `sync_all`, then publish with a
    /// no-overwrite hard link. Move intentionally retains its source until the
    /// caller confirms the Markdown transaction.
    pub fn run_blocking(self) -> Result<AttachmentImportOutcome, AttachmentError> {
        let AttachmentImportPlan {
            source,
            source_name_path,
            document_path,
            document_directory,
            destination_directory,
            alt_text,
            policy,
        } = self.plan;
        let mut source = ValidatedSource::open(source, &source_name_path, policy.max_asset_bytes)?;
        let names = AttachmentNameParts::from_source(&source_name_path)?;
        let timestamp_millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| AttachmentError::InvalidState {
                operation: "read system timestamp",
                state: "before Unix epoch",
            })?
            .as_millis();

        if policy.mode == AttachmentMode::Reference {
            let source_path = source
                .file_path
                .clone()
                .ok_or(AttachmentError::InvalidState {
                    operation: "Reference encoded clipboard bytes",
                    state: "encoded bytes have no persistent source path",
                })?;
            source.verify_bounded(&source_name_path, policy.max_asset_bytes)?;
            let target_path = source_path.clone();
            let destination =
                link_destination(policy.link_style, &document_directory, &target_path)?;
            let markdown = markdown_image(&alt_text, &destination);
            return Ok(AttachmentImportOutcome {
                mode: AttachmentMode::Reference,
                state: AttachmentImportState::Referenced,
                source_path: Some(source_path),
                document_path,
                target_path,
                markdown_destination: destination,
                markdown,
                created: None,
                move_source: None,
                orphan_diagnostics: Vec::new(),
            });
        }

        let destination_directory =
            prepare_destination_directory(&document_directory, &destination_directory)?;
        let (staging_path, mut staging) = create_staging_file(&destination_directory)?;
        let staged = match copy_bounded(
            source.reader,
            &mut staging,
            &source_name_path,
            &staging_path,
            policy.max_asset_bytes,
        ) {
            Ok(value) => value,
            Err(error) => {
                return Err(clean_staging_after_error(&staging_path, error));
            }
        };
        if let Err(error) = staging.sync_all() {
            return Err(clean_staging_after_error(
                &staging_path,
                io_error("sync staging file", staging_path.clone(), &error),
            ));
        }
        drop(staging);

        let content_hash = format!("{:x}", staged.digest);
        let (target_path, metadata) = match publish_without_overwrite(
            &staging_path,
            &destination_directory,
            &names,
            policy.name_strategy,
            timestamp_millis,
            &content_hash,
        ) {
            Ok(value) => value,
            Err(error) => return Err(clean_staging_after_error(&staging_path, error)),
        };
        if let Err(error) = fs::remove_file(&staging_path) {
            let primary = io_error("remove published staging link", staging_path, &error);
            return match fs::remove_file(&target_path) {
                Ok(()) => Err(primary),
                Err(cleanup_error) => Err(AttachmentError::CleanupFailed {
                    primary: Box::new(primary),
                    diagnostic: OrphanDiagnostic {
                        stage: OrphanStage::PublishedFile,
                        path: target_path,
                        kind: cleanup_error.kind(),
                        message: "published target could not be removed after staging-link cleanup failed"
                            .to_owned(),
                    },
                }),
            };
        }
        sync_directory(&destination_directory)?;
        let destination = link_destination(policy.link_style, &document_directory, &target_path)?;
        let markdown = markdown_image(&alt_text, &destination);
        let created = CreatedAttachmentIdentity::from_metadata(target_path.clone(), &metadata);
        let move_source = if policy.mode == AttachmentMode::Move {
            source.identity
        } else {
            None
        };
        Ok(AttachmentImportOutcome {
            mode: policy.mode,
            state: AttachmentImportState::Published,
            source_path: source.file_path,
            document_path,
            target_path,
            markdown_destination: destination,
            markdown,
            created: Some(created),
            move_source,
            orphan_diagnostics: Vec::new(),
        })
    }
}

/// Result after complete publication/reference validation but before Markdown commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AttachmentImportOutcome {
    mode: AttachmentMode,
    state: AttachmentImportState,
    source_path: Option<PathBuf>,
    document_path: PathBuf,
    target_path: PathBuf,
    markdown_destination: String,
    markdown: String,
    created: Option<CreatedAttachmentIdentity>,
    move_source: Option<SourceIdentity>,
    orphan_diagnostics: Vec<OrphanDiagnostic>,
}

impl AttachmentImportOutcome {
    /// Current staged/published/transaction state.
    #[must_use]
    pub const fn state(&self) -> AttachmentImportState {
        self.state
    }

    /// Physical mode.
    #[must_use]
    pub const fn mode(&self) -> AttachmentMode {
        self.mode
    }

    /// Exact published or referenced target path.
    #[must_use]
    pub fn target_path(&self) -> &Path {
        &self.target_path
    }

    /// Markdown destination without image syntax.
    #[must_use]
    pub fn markdown_destination(&self) -> &str {
        &self.markdown_destination
    }

    /// Complete `![alt](destination)` fragment.
    #[must_use]
    pub fn markdown(&self) -> &str {
        &self.markdown
    }

    /// Exact file identity created by Copy/Move.
    #[must_use]
    pub fn created_identity(&self) -> Option<&CreatedAttachmentIdentity> {
        self.created.as_ref()
    }

    /// Recorded cleanup diagnostics; image bytes are never included.
    #[must_use]
    pub fn orphan_diagnostics(&self) -> &[OrphanDiagnostic] {
        &self.orphan_diagnostics
    }

    /// Cleans only the exact file created by this outcome after transaction failure.
    ///
    /// Reference has no physical side effect. An identity mismatch is not
    /// deleted and becomes an observable orphan diagnostic.
    pub fn cleanup_after_transaction_failure_blocking(&mut self) -> AttachmentCleanupOutcome {
        let Some(identity) = self.created.as_ref() else {
            self.state = AttachmentImportState::RolledBack;
            return AttachmentCleanupOutcome::NothingCreated;
        };
        let metadata = match fs::symlink_metadata(identity.path()) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.state = AttachmentImportState::RolledBack;
                return AttachmentCleanupOutcome::AlreadyAbsent;
            }
            Err(error) => {
                return self.record_orphan(OrphanDiagnostic {
                    stage: OrphanStage::PublishedFile,
                    path: identity.path().to_path_buf(),
                    kind: error.kind(),
                    message: "metadata could not be read; no file was removed".to_owned(),
                });
            }
        };
        if metadata.file_type().is_symlink() || !identity.matches(&metadata) {
            return self.record_orphan(OrphanDiagnostic {
                stage: OrphanStage::PublishedFile,
                path: identity.path().to_path_buf(),
                kind: io::ErrorKind::Other,
                message: "published path no longer has the exact created identity; replacement was preserved"
                    .to_owned(),
            });
        }
        match fs::remove_file(identity.path()) {
            Ok(()) => {
                self.state = AttachmentImportState::RolledBack;
                AttachmentCleanupOutcome::Cleaned
            }
            Err(error) => self.record_orphan(OrphanDiagnostic {
                stage: OrphanStage::PublishedFile,
                path: identity.path().to_path_buf(),
                kind: error.kind(),
                message: "exact published file could not be removed".to_owned(),
            }),
        }
    }

    /// Finalizes a successful Markdown transaction.
    ///
    /// Copy/Reference only advance state. Move deletes the exact source
    /// identity after publication and transaction commit; a changed source is
    /// retained and reported instead of deleting an unrelated replacement.
    pub fn finalize_after_markdown_commit_blocking(
        &mut self,
    ) -> Result<AttachmentMoveOutcome, AttachmentError> {
        if !matches!(
            self.state,
            AttachmentImportState::Published | AttachmentImportState::Referenced
        ) {
            return Err(AttachmentError::InvalidState {
                operation: "finalize Markdown commit",
                state: state_name(self.state),
            });
        }
        let Some(source) = self.move_source.as_ref() else {
            self.state = AttachmentImportState::Committed;
            return Ok(AttachmentMoveOutcome::NotMove);
        };
        let source_path = self
            .source_path
            .as_ref()
            .ok_or(AttachmentError::InvalidState {
                operation: "finalize Move source",
                state: "generated attachment has no source path",
            })?;
        let metadata = fs::symlink_metadata(source_path)
            .map_err(|error| io_error("validate Move source", source_path.clone(), &error))?;
        if metadata.file_type().is_symlink() || !source.matches(&metadata) {
            return Err(AttachmentError::SourceChanged {
                path: source_path.clone(),
            });
        }
        fs::remove_file(source_path)
            .map_err(|error| io_error("remove Move source", source_path.clone(), &error))?;
        self.state = AttachmentImportState::Committed;
        Ok(AttachmentMoveOutcome::SourceRemoved)
    }

    fn record_orphan(&mut self, diagnostic: OrphanDiagnostic) -> AttachmentCleanupOutcome {
        self.orphan_diagnostics.push(diagnostic.clone());
        AttachmentCleanupOutcome::Orphan(diagnostic)
    }
}

/// Physical cleanup result following Markdown transaction failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AttachmentCleanupOutcome {
    /// Exact created file was removed.
    Cleaned,
    /// Reference mode created no file.
    NothingCreated,
    /// Another actor had already removed it.
    AlreadyAbsent,
    /// Cleanup was unsafe or failed and was recorded.
    Orphan(OrphanDiagnostic),
}

/// Result of finalizing Move semantics after Markdown commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttachmentMoveOutcome {
    /// Copy or Reference has no Move source.
    NotMove,
    /// The exact original source was removed.
    SourceRemoved,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SourceIdentity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    length: u64,
    modified: Option<SystemTime>,
}

impl SourceIdentity {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        Self {
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            length: metadata.len(),
            modified: metadata.modified().ok(),
        }
    }

    fn matches(&self, metadata: &fs::Metadata) -> bool {
        if !metadata.is_file()
            || metadata.len() != self.length
            || metadata.modified().ok() != self.modified
        {
            return false;
        }
        #[cfg(unix)]
        {
            self.device == metadata.dev() && self.inode == metadata.ino()
        }
        #[cfg(not(unix))]
        {
            true
        }
    }
}

enum SourceReader {
    File(File),
    Bytes(Cursor<Vec<u8>>),
}

impl io::Read for SourceReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::File(file) => file.read(buffer),
            Self::Bytes(cursor) => cursor.read(buffer),
        }
    }
}

struct ValidatedSource {
    reader: SourceReader,
    identity: Option<SourceIdentity>,
    file_path: Option<PathBuf>,
}

impl ValidatedSource {
    fn open(
        source: AttachmentImportSource,
        display_path: &Path,
        max_bytes: u64,
    ) -> Result<Self, AttachmentError> {
        match source {
            AttachmentImportSource::File(path) => Self::open_file(path, max_bytes),
            AttachmentImportSource::EncodedBytes { bytes, .. } => {
                if bytes.len() as u64 > max_bytes {
                    return Err(AttachmentError::TooLarge {
                        actual_bytes: bytes.len() as u64,
                        max_bytes,
                    });
                }
                if display_path.as_os_str().is_empty() {
                    return Err(AttachmentError::NonUtf8FileName {
                        path: display_path.to_path_buf(),
                    });
                }
                Ok(Self {
                    reader: SourceReader::Bytes(Cursor::new(bytes)),
                    identity: None,
                    file_path: None,
                })
            }
        }
    }

    fn open_file(path: PathBuf, max_bytes: u64) -> Result<Self, AttachmentError> {
        let lexical_metadata = fs::symlink_metadata(&path)
            .map_err(|error| io_error("read source metadata", path.clone(), &error))?;
        if lexical_metadata.file_type().is_symlink() {
            return Err(AttachmentError::SymbolicLink {
                role: "source",
                path,
            });
        }
        if !lexical_metadata.is_file() {
            return Err(AttachmentError::NotRegularFile { path });
        }
        if lexical_metadata.len() > max_bytes {
            return Err(AttachmentError::TooLarge {
                actual_bytes: lexical_metadata.len(),
                max_bytes,
            });
        }
        let file =
            File::open(&path).map_err(|error| io_error("open source", path.clone(), &error))?;
        let opened_metadata = file
            .metadata()
            .map_err(|error| io_error("read opened source metadata", path.clone(), &error))?;
        let identity = SourceIdentity::from_metadata(&lexical_metadata);
        if !identity.matches(&opened_metadata) {
            return Err(AttachmentError::SourceChanged { path });
        }
        Ok(Self {
            reader: SourceReader::File(file),
            identity: Some(identity),
            file_path: Some(path),
        })
    }

    fn verify_bounded(&mut self, path: &Path, max_bytes: u64) -> Result<(), AttachmentError> {
        let mut total = 0_u64;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let read = self
                .reader
                .read(&mut buffer)
                .map_err(|error| io_error("read Reference source", path.to_path_buf(), &error))?;
            if read == 0 {
                return Ok(());
            }
            total = total
                .checked_add(read as u64)
                .ok_or(AttachmentError::TooLarge {
                    actual_bytes: u64::MAX,
                    max_bytes,
                })?;
            if total > max_bytes {
                return Err(AttachmentError::TooLarge {
                    actual_bytes: total,
                    max_bytes,
                });
            }
        }
    }
}

struct StagedCopy {
    digest: sha2::digest::Output<Sha256>,
}

fn copy_bounded(
    mut source: SourceReader,
    destination: &mut File,
    source_path: &Path,
    destination_path: &Path,
    max_bytes: u64,
) -> Result<StagedCopy, AttachmentError> {
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut total = 0_u64;
    loop {
        let read = source
            .read(&mut buffer)
            .map_err(|error| io_error("read source", source_path.to_path_buf(), &error))?;
        if read == 0 {
            break;
        }
        total = total
            .checked_add(read as u64)
            .ok_or(AttachmentError::TooLarge {
                actual_bytes: u64::MAX,
                max_bytes,
            })?;
        if total > max_bytes {
            return Err(AttachmentError::TooLarge {
                actual_bytes: total,
                max_bytes,
            });
        }
        destination.write_all(&buffer[..read]).map_err(|error| {
            io_error("write staging file", destination_path.to_path_buf(), &error)
        })?;
        digest.update(&buffer[..read]);
    }
    Ok(StagedCopy {
        digest: digest.finalize(),
    })
}

fn prepare_destination_directory(
    document_directory: &Path,
    destination_directory: &Path,
) -> Result<PathBuf, AttachmentError> {
    let canonical_document = fs::canonicalize(document_directory).map_err(|error| {
        io_error(
            "canonicalize document directory",
            document_directory.to_path_buf(),
            &error,
        )
    })?;
    let relative = destination_directory
        .strip_prefix(document_directory)
        .map_err(|_| AttachmentError::DirectoryTraversal {
            template: destination_directory.to_string_lossy().into_owned(),
        })?;
    let mut current = canonical_document.clone();
    for component in relative.components() {
        let Component::Normal(segment) = component else {
            if component == Component::CurDir {
                continue;
            }
            return Err(AttachmentError::DirectoryTraversal {
                template: destination_directory.to_string_lossy().into_owned(),
            });
        };
        current.push(segment);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(AttachmentError::SymbolicLink {
                        role: "destination directory",
                        path: current,
                    });
                }
                if !metadata.is_dir() {
                    return Err(AttachmentError::Io {
                        stage: "validate destination directory",
                        path: current,
                        kind: io::ErrorKind::NotADirectory,
                    });
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|create_error| {
                    io_error(
                        "create destination directory",
                        current.clone(),
                        &create_error,
                    )
                })?;
            }
            Err(error) => {
                return Err(io_error(
                    "read destination directory metadata",
                    current,
                    &error,
                ));
            }
        }
    }
    let canonical_destination = fs::canonicalize(&current).map_err(|error| {
        io_error(
            "canonicalize destination directory",
            current.clone(),
            &error,
        )
    })?;
    if !canonical_destination.starts_with(&canonical_document) {
        return Err(AttachmentError::DirectoryTraversal {
            template: destination_directory.to_string_lossy().into_owned(),
        });
    }
    Ok(canonical_destination)
}

fn create_staging_file(directory: &Path) -> Result<(PathBuf, File), AttachmentError> {
    loop {
        let id = NEXT_STAGING_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| AttachmentError::CollisionExhausted {
                path: directory.to_path_buf(),
            })?;
        let path = directory.join(format!(".umark-import-{id}.staged"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_error("create staging file", path, &error)),
        }
    }
}

fn publish_without_overwrite(
    staging_path: &Path,
    destination_directory: &Path,
    names: &AttachmentNameParts,
    strategy: NameStrategy,
    timestamp_millis: u128,
    content_hash: &str,
) -> Result<(PathBuf, fs::Metadata), AttachmentError> {
    let mut collision_index = 1_u64;
    loop {
        let candidate_name =
            names.candidate(strategy, timestamp_millis, content_hash, collision_index)?;
        let target = destination_directory.join(candidate_name);
        match fs::hard_link(staging_path, &target) {
            Ok(()) => {
                let metadata = fs::symlink_metadata(&target).map_err(|error| {
                    io_error("inspect published target", target.clone(), &error)
                })?;
                return Ok((target, metadata));
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                collision_index = collision_index.checked_add(1).ok_or_else(|| {
                    AttachmentError::CollisionExhausted {
                        path: target.clone(),
                    }
                })?;
            }
            Err(error) => return Err(io_error("publish attachment", target, &error)),
        }
    }
}

fn link_destination(
    link_style: LinkStyle,
    document_directory: &Path,
    target_path: &Path,
) -> Result<String, AttachmentError> {
    let canonical_target = fs::canonicalize(target_path)
        .map_err(|error| io_error("canonicalize attachment target", target_path, &error))?;
    match link_style {
        LinkStyle::Relative => {
            let canonical_document_directory =
                fs::canonicalize(document_directory).map_err(|error| {
                    io_error(
                        "canonicalize document directory for attachment link",
                        document_directory.to_path_buf(),
                        &error,
                    )
                })?;
            let relative = relative_path(&canonical_document_directory, &canonical_target);
            markdown_path(&relative, true)
        }
        LinkStyle::Absolute => markdown_path(&canonical_target, false),
    }
}

fn clean_staging_after_error(path: &Path, primary: AttachmentError) -> AttachmentError {
    match fs::remove_file(path) {
        Ok(()) => primary,
        Err(error) if error.kind() == io::ErrorKind::NotFound => primary,
        Err(error) => AttachmentError::CleanupFailed {
            primary: Box::new(primary),
            diagnostic: OrphanDiagnostic {
                stage: OrphanStage::StagedFile,
                path: path.to_path_buf(),
                kind: error.kind(),
                message: "hidden staging file could not be removed after import failure".to_owned(),
            },
        },
    }
}

fn sync_directory(path: &Path) -> Result<(), AttachmentError> {
    let directory = File::open(path).map_err(|error| {
        io_error(
            "open destination directory for sync",
            path.to_path_buf(),
            &error,
        )
    })?;
    directory
        .sync_all()
        .map_err(|error| io_error("sync destination directory", path.to_path_buf(), &error))
}

const fn state_name(state: AttachmentImportState) -> &'static str {
    match state {
        AttachmentImportState::Planned => "planned",
        AttachmentImportState::Staged => "staged",
        AttachmentImportState::Published => "published",
        AttachmentImportState::Referenced => "referenced",
        AttachmentImportState::RolledBack => "rolled back",
        AttachmentImportState::Committed => "committed",
    }
}
