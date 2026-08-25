//! Stable identities, storage, migration, and non-network URI spelling for
//! Untitled attachments.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(unix)]
use std::os::unix::ffi::OsStringExt as _;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;

use sha2::{Digest as _, Sha256};

use crate::{
    AttachmentCleanupOutcome, AttachmentError, AttachmentImportJob, AttachmentImportOutcome,
    AttachmentImportPlan, AttachmentImportRequest, AttachmentImportSource, AttachmentMode,
    AttachmentMoveOutcome, AttachmentPolicy, LinkStyle, OrphanDiagnostic, OrphanStage,
};

/// Umark-owned local URI scheme. It is never handed to a network loader.
pub const TEMPORARY_ATTACHMENT_SCHEME: &str = "umark-temp-asset";
pub const TEMPORARY_ATTACHMENT_URI_PREFIX: &str = "umark-temp-asset://";
const REFERENCE_METADATA_MAGIC: &[u8] = b"UMARKTEMPREF1\0";
const MAX_REFERENCE_PATH_BYTES: u64 = 1024 * 1024;
const MAX_TEMPORARY_SESSION_ENTRIES: usize = 8192;
static NEXT_TEMPORARY_METADATA_STAGE: AtomicU64 = AtomicU64::new(1);

/// Stable Untitled-session identity, persisted with Recovery rather than state.json.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TemporaryAttachmentSessionId(String);

impl TemporaryAttachmentSessionId {
    /// Creates an identity containing only lower-case hexadecimal characters.
    pub fn try_new(value: impl Into<String>) -> Result<Self, AttachmentError> {
        let value = value.into();
        validate_identity("session identity", &value)?;
        Ok(Self(value))
    }

    /// Stable serialized value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Stable identity of one attachment inside an Untitled session directory.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TemporaryAttachmentId(String);

impl TemporaryAttachmentId {
    /// Creates an identity containing only lower-case hexadecimal characters.
    pub fn try_new(value: impl Into<String>) -> Result<Self, AttachmentError> {
        let value = value.into();
        validate_identity("attachment identity", &value)?;
        Ok(Self(value))
    }

    /// Stable serialized value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn from_file_name(file_name: &std::ffi::OsStr) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"umark-temporary-attachment-id-v1\0file-name\0");
        hasher.update(file_name.as_encoded_bytes());
        Self(lower_hex(&hasher.finalize()))
    }
}

/// Exact Umark-owned directory for one Untitled Recovery identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemporaryAttachmentSessionDirectory {
    root: PathBuf,
    session_id: TemporaryAttachmentSessionId,
    path: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
}

impl TemporaryAttachmentSessionDirectory {
    /// Creates or reopens one exact non-symlink session directory.
    pub fn prepare_blocking(
        root: &Path,
        session_id: TemporaryAttachmentSessionId,
    ) -> Result<Self, AttachmentError> {
        Self::open_or_prepare_blocking(root, session_id, true)
    }

    /// Opens an existing exact non-symlink session directory without creating
    /// any missing path. Recovery and rendering use this fail-closed variant.
    pub fn open_blocking(
        root: &Path,
        session_id: TemporaryAttachmentSessionId,
    ) -> Result<Self, AttachmentError> {
        Self::open_or_prepare_blocking(root, session_id, false)
    }

    fn open_or_prepare_blocking(
        root: &Path,
        session_id: TemporaryAttachmentSessionId,
        create: bool,
    ) -> Result<Self, AttachmentError> {
        let root = crate::link::lexical_normalize_absolute(root)?;
        if create {
            prepare_directory_tree_blocking(&root)?;
        } else {
            validate_directory_tree_blocking(&root)?;
        }
        let path = root.join(session_id.as_str());
        match fs::symlink_metadata(&path) {
            Ok(metadata) => validate_directory_metadata(&path, &metadata)?,
            Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&path).map_err(|error| {
                    crate::io_error("create temporary session directory", &path, &error)
                })?
            }
            Err(error) => {
                return Err(crate::io_error(
                    "inspect temporary session directory",
                    &path,
                    &error,
                ));
            }
        }
        let canonical_root = fs::canonicalize(&root)
            .map_err(|error| crate::io_error("canonicalize temporary root", &root, &error))?;
        let canonical_path = fs::canonicalize(&path).map_err(|error| {
            crate::io_error("canonicalize temporary session directory", &path, &error)
        })?;
        if canonical_path.parent() != Some(canonical_root.as_path()) {
            return Err(AttachmentError::DirectoryTraversal {
                template: canonical_path.to_string_lossy().into_owned(),
            });
        }
        let metadata = fs::symlink_metadata(&canonical_path).map_err(|error| {
            crate::io_error(
                "inspect canonical temporary session directory",
                &canonical_path,
                &error,
            )
        })?;
        validate_directory_metadata(&canonical_path, &metadata)?;
        Ok(Self {
            root: canonical_root,
            session_id,
            path: canonical_path,
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
        })
    }

    /// Exact canonical session path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stable Recovery-derived identity.
    #[must_use]
    pub fn session_id(&self) -> &TemporaryAttachmentSessionId {
        &self.session_id
    }

    /// Removes only this exact directory after preflighting every child as an
    /// ordinary non-symlink file.
    pub fn cleanup_blocking(&self) -> Result<(), AttachmentError> {
        let metadata = fs::symlink_metadata(&self.path).map_err(|error| {
            crate::io_error(
                "inspect temporary session before cleanup",
                &self.path,
                &error,
            )
        })?;
        if !self.matches_directory(&metadata) {
            return Err(AttachmentError::InvalidState {
                operation: "clean temporary attachment session",
                state: "session directory identity changed",
            });
        }
        let mut children = Vec::new();
        for entry in fs::read_dir(&self.path).map_err(|error| {
            crate::io_error("read temporary session directory", &self.path, &error)
        })? {
            if children.len() >= MAX_TEMPORARY_SESSION_ENTRIES {
                return Err(AttachmentError::InvalidState {
                    operation: "clean temporary attachment session",
                    state: "session entry bound exceeded",
                });
            }
            let entry = entry.map_err(|error| {
                crate::io_error("read temporary session entry", &self.path, &error)
            })?;
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path).map_err(|error| {
                crate::io_error("inspect temporary session entry", &path, &error)
            })?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err(AttachmentError::InvalidState {
                    operation: "clean temporary attachment session",
                    state: "session contains a non-regular or symbolic-link entry",
                });
            }
            children.push(ExactTemporaryFile::new(path, &metadata));
        }
        for child in children {
            child.remove_blocking()?;
        }
        sync_directory_blocking(&self.path)?;
        let metadata = fs::symlink_metadata(&self.path).map_err(|error| {
            crate::io_error(
                "revalidate temporary session before removal",
                &self.path,
                &error,
            )
        })?;
        if !self.matches_directory(&metadata) {
            return Err(AttachmentError::InvalidState {
                operation: "remove temporary attachment session",
                state: "session directory identity changed after child cleanup",
            });
        }
        fs::remove_dir(&self.path).map_err(|error| {
            crate::io_error("remove temporary session directory", &self.path, &error)
        })?;
        sync_directory_blocking(&self.root)
    }

    fn matches_directory(&self, metadata: &fs::Metadata) -> bool {
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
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

/// Background job that publishes one Untitled attachment plus any Reference
/// source metadata required after Recovery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemporaryAttachmentImportJob {
    request: AttachmentImportRequest,
    root: PathBuf,
    session_id: TemporaryAttachmentSessionId,
    policy: AttachmentPolicy,
}

impl TemporaryAttachmentImportJob {
    /// Captures one executor-neutral job.
    #[must_use]
    pub fn new(
        request: AttachmentImportRequest,
        root: PathBuf,
        session_id: TemporaryAttachmentSessionId,
        policy: AttachmentPolicy,
    ) -> Self {
        Self {
            request,
            root,
            session_id,
            policy,
        }
    }

    /// Publishes into the exact Recovery-derived directory.
    pub fn run_blocking(self) -> Result<TemporaryAttachmentImportOutcome, AttachmentError> {
        if self.policy.mode == AttachmentMode::Reference
            && matches!(
                self.request.source(),
                AttachmentImportSource::EncodedBytes { .. }
            )
        {
            return Err(AttachmentError::InvalidState {
                operation: "Reference clipboard bitmap in Untitled document",
                state: "encoded bytes have no durable external source identity",
            });
        }
        let directory = TemporaryAttachmentSessionDirectory::prepare_blocking(
            &self.root,
            self.session_id.clone(),
        )?;
        let pseudo_document = directory.path.join("Untitled.md");
        let mut request = match self.request.source().clone() {
            AttachmentImportSource::File(path) => {
                AttachmentImportRequest::new(path, pseudo_document)
            }
            AttachmentImportSource::EncodedBytes {
                suggested_file_name,
                bytes,
            } => AttachmentImportRequest::from_encoded_bytes(
                bytes,
                suggested_file_name,
                pseudo_document,
            ),
        };
        if let Some(alt) = self.request.alt_text() {
            request = request.with_alt_text(alt.to_owned());
        }
        let original_source = self.request.source_path().map(Path::to_path_buf);
        let mut temporary_policy = self.policy.clone();
        temporary_policy.directory_template = String::from(".");
        temporary_policy.link_style = LinkStyle::Relative;
        if temporary_policy.mode == AttachmentMode::Reference {
            temporary_policy.mode = AttachmentMode::Copy;
        }
        let mut outcome =
            AttachmentImportJob::new(AttachmentImportPlan::try_new(request, temporary_policy)?)
                .run_blocking()?;
        let attachment = temporary_attachment_from_path(
            self.session_id,
            directory.path(),
            outcome.target_path().to_path_buf(),
        )?;
        let reference_metadata = if self.policy.mode == AttachmentMode::Reference {
            let source = original_source.ok_or(AttachmentError::InvalidState {
                operation: "persist temporary Reference metadata",
                state: "source path is unavailable",
            })?;
            match write_reference_metadata_blocking(&attachment, &source) {
                Ok(identity) => Some(identity),
                Err(primary) => {
                    return Err(match outcome.cleanup_after_transaction_failure_blocking() {
                        AttachmentCleanupOutcome::Orphan(diagnostic) => {
                            AttachmentError::CleanupFailed {
                                primary: Box::new(primary),
                                diagnostic,
                            }
                        }
                        AttachmentCleanupOutcome::Cleaned
                        | AttachmentCleanupOutcome::NothingCreated
                        | AttachmentCleanupOutcome::AlreadyAbsent => primary,
                    });
                }
            }
        } else {
            None
        };
        let markdown = outcome.markdown().replacen(
            outcome.markdown_destination(),
            &attachment.markdown_uri(),
            1,
        );
        Ok(TemporaryAttachmentImportOutcome {
            outcome,
            attachment,
            directory,
            reference_metadata,
            markdown,
        })
    }
}

/// Published Untitled attachment awaiting one Markdown transaction.
#[derive(Debug)]
pub struct TemporaryAttachmentImportOutcome {
    outcome: AttachmentImportOutcome,
    attachment: TemporaryAttachment,
    directory: TemporaryAttachmentSessionDirectory,
    reference_metadata: Option<ExactTemporaryFile>,
    markdown: String,
}

impl TemporaryAttachmentImportOutcome {
    /// Internal-URI Markdown fragment.
    #[must_use]
    pub fn markdown(&self) -> &str {
        &self.markdown
    }

    /// Resolvable temporary resource.
    #[must_use]
    pub const fn attachment(&self) -> &TemporaryAttachment {
        &self.attachment
    }

    /// Exact session directory identity.
    #[must_use]
    pub const fn directory(&self) -> &TemporaryAttachmentSessionDirectory {
        &self.directory
    }

    /// Cleans metadata and the exact published file after Markdown rejection.
    #[must_use]
    pub fn cleanup_after_transaction_failure_blocking(&mut self) -> Vec<OrphanDiagnostic> {
        let mut diagnostics = Vec::new();
        if let Some(metadata) = self.reference_metadata.take()
            && let Err(error) = metadata.remove_blocking()
        {
            diagnostics.push(orphan_from_error(metadata.path, error));
        }
        if let AttachmentCleanupOutcome::Orphan(diagnostic) =
            self.outcome.cleanup_after_transaction_failure_blocking()
        {
            diagnostics.push(diagnostic);
        }
        diagnostics
    }

    /// Applies Move source deletion only after the Markdown transaction.
    pub fn finalize_after_markdown_commit_blocking(
        &mut self,
    ) -> Result<AttachmentMoveOutcome, AttachmentError> {
        self.outcome.finalize_after_markdown_commit_blocking()
    }
}

/// One exact URI replacement prepared for first Save As.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemporaryLinkReplacement {
    /// Byte range of the complete internal URI.
    pub range: Range<usize>,
    /// Final local Markdown destination.
    pub destination: String,
}

/// Background all-or-nothing migration job.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemporaryAttachmentMigrationJob {
    root: PathBuf,
    session_id: TemporaryAttachmentSessionId,
    document_path: PathBuf,
    markdown: String,
    policy: AttachmentPolicy,
}

impl TemporaryAttachmentMigrationJob {
    /// Captures final target, exact Markdown candidate, and current policy.
    #[must_use]
    pub fn new(
        root: PathBuf,
        session_id: TemporaryAttachmentSessionId,
        document_path: PathBuf,
        markdown: String,
        policy: AttachmentPolicy,
    ) -> Self {
        Self {
            root,
            session_id,
            document_path,
            markdown,
            policy,
        }
    }

    /// Publishes every unique temporary URI target before returning edits.
    pub fn run_blocking(
        self,
    ) -> Result<TemporaryAttachmentMigrationOutcome, TemporaryAttachmentMigrationError> {
        let directory =
            TemporaryAttachmentSessionDirectory::open_blocking(&self.root, self.session_id.clone())
                .map_err(TemporaryAttachmentMigrationError::from)?;
        let occurrences = temporary_uri_occurrences(&self.markdown, &self.session_id)
            .map_err(TemporaryAttachmentMigrationError::from)?;
        if occurrences.is_empty() {
            return Err(TemporaryAttachmentMigrationError::from(
                AttachmentError::InvalidState {
                    operation: "migrate temporary attachments",
                    state: "Markdown contains no temporary attachment URI",
                },
            ));
        }
        let mut destinations = BTreeMap::new();
        let mut outcomes = Vec::new();
        for (_, attachment_id) in &occurrences {
            if destinations.contains_key(attachment_id) {
                continue;
            }
            let attachment =
                match resolve_temporary_attachment_blocking(&directory, attachment_id.clone()) {
                    Ok(attachment) => attachment,
                    Err(primary) => {
                        return Err(cleanup_migration_failure(primary, &mut outcomes));
                    }
                };
            let source = if self.policy.mode == AttachmentMode::Reference {
                match read_reference_source_blocking(&attachment) {
                    Ok(source) => source,
                    Err(primary) => {
                        return Err(cleanup_migration_failure(primary, &mut outcomes));
                    }
                }
            } else {
                attachment.path().to_path_buf()
            };
            let request = AttachmentImportRequest::new(source, self.document_path.clone());
            let outcome = match AttachmentImportPlan::try_new(request, self.policy.clone())
                .and_then(|plan| AttachmentImportJob::new(plan).run_blocking())
            {
                Ok(outcome) => outcome,
                Err(primary) => {
                    return Err(cleanup_migration_failure(primary, &mut outcomes));
                }
            };
            destinations.insert(
                attachment_id.clone(),
                outcome.markdown_destination().to_owned(),
            );
            outcomes.push(outcome);
        }
        let replacements = occurrences
            .into_iter()
            .map(|(range, attachment_id)| TemporaryLinkReplacement {
                range,
                destination: destinations
                    .get(&attachment_id)
                    .cloned()
                    .unwrap_or_else(|| unreachable!("resolved attachment must have a destination")),
            })
            .collect();
        Ok(TemporaryAttachmentMigrationOutcome {
            replacements,
            outcomes,
            directory,
        })
    }
}

/// Prepared final files and URI replacements retained through atomic save.
#[derive(Debug)]
pub struct TemporaryAttachmentMigrationOutcome {
    replacements: Vec<TemporaryLinkReplacement>,
    outcomes: Vec<AttachmentImportOutcome>,
    directory: TemporaryAttachmentSessionDirectory,
}

impl TemporaryAttachmentMigrationOutcome {
    /// Ordered source-coordinate URI replacements.
    #[must_use]
    pub fn replacements(&self) -> &[TemporaryLinkReplacement] {
        &self.replacements
    }

    /// Cleans only this migration's exact final publications after rejection
    /// or save failure. Temporary session files remain recoverable.
    #[must_use]
    pub fn cleanup_final_publications_blocking(&mut self) -> Vec<OrphanDiagnostic> {
        self.outcomes
            .iter_mut()
            .filter_map(
                |outcome| match outcome.cleanup_after_transaction_failure_blocking() {
                    AttachmentCleanupOutcome::Orphan(diagnostic) => Some(diagnostic),
                    AttachmentCleanupOutcome::Cleaned
                    | AttachmentCleanupOutcome::NothingCreated
                    | AttachmentCleanupOutcome::AlreadyAbsent => None,
                },
            )
            .collect()
    }

    /// Finalizes Move targets and removes the exact old session only after the
    /// Markdown save is acknowledged.
    pub fn finalize_after_save_blocking(
        &mut self,
    ) -> Result<(), TemporaryAttachmentMigrationError> {
        for outcome in &mut self.outcomes {
            outcome
                .finalize_after_markdown_commit_blocking()
                .map_err(TemporaryAttachmentMigrationError::from)?;
        }
        self.directory
            .cleanup_blocking()
            .map_err(TemporaryAttachmentMigrationError::from)
    }
}

/// Primary migration failure plus any exact cleanup diagnostics.
#[derive(Debug)]
pub struct TemporaryAttachmentMigrationError {
    /// Root failure.
    pub primary: AttachmentError,
    /// Final publications that could not be removed exactly.
    pub orphans: Vec<OrphanDiagnostic>,
}

impl From<AttachmentError> for TemporaryAttachmentMigrationError {
    fn from(primary: AttachmentError) -> Self {
        Self {
            primary,
            orphans: Vec::new(),
        }
    }
}

impl std::fmt::Display for TemporaryAttachmentMigrationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.primary)?;
        for orphan in &self.orphans {
            write!(formatter, "; {orphan}")?;
        }
        Ok(())
    }
}

impl std::error::Error for TemporaryAttachmentMigrationError {}

/// Resolves one internal URI only inside its exact Recovery directory.
pub fn resolve_temporary_uri_blocking(
    root: &Path,
    uri: &str,
) -> Result<TemporaryAttachment, AttachmentError> {
    let (session_id, attachment_id) = parse_temporary_uri(uri)?;
    let directory = TemporaryAttachmentSessionDirectory::open_blocking(root, session_id)?;
    resolve_temporary_attachment_blocking(&directory, attachment_id)
}

/// Parses and validates the non-network internal URI.
pub fn parse_temporary_uri(
    uri: &str,
) -> Result<(TemporaryAttachmentSessionId, TemporaryAttachmentId), AttachmentError> {
    let rest = uri
        .strip_prefix(TEMPORARY_ATTACHMENT_URI_PREFIX)
        .ok_or_else(|| AttachmentError::InvalidTemporaryIdentity {
            field: "URI scheme",
            value: uri.to_owned(),
        })?;
    let (session, attachment) =
        rest.split_once('/')
            .ok_or_else(|| AttachmentError::InvalidTemporaryIdentity {
                field: "URI path",
                value: uri.to_owned(),
            })?;
    if attachment.contains('/') {
        return Err(AttachmentError::InvalidTemporaryIdentity {
            field: "URI attachment identity",
            value: attachment.to_owned(),
        });
    }
    Ok((
        TemporaryAttachmentSessionId::try_new(session)?,
        TemporaryAttachmentId::try_new(attachment)?,
    ))
}

fn temporary_uri_occurrences(
    markdown: &str,
    expected_session: &TemporaryAttachmentSessionId,
) -> Result<Vec<(Range<usize>, TemporaryAttachmentId)>, AttachmentError> {
    let mut occurrences = Vec::new();
    let mut cursor = 0usize;
    while let Some(relative) = markdown[cursor..].find(TEMPORARY_ATTACHMENT_URI_PREFIX) {
        let start = cursor + relative;
        let identity_start = start + TEMPORARY_ATTACHMENT_URI_PREFIX.len();
        let tail = &markdown[identity_start..];
        let Some(slash) = tail.find('/') else {
            return Err(AttachmentError::InvalidTemporaryIdentity {
                field: "Markdown URI",
                value: tail.chars().take(160).collect(),
            });
        };
        let session = &tail[..slash];
        let attachment_start = identity_start + slash + 1;
        let attachment_len = markdown[attachment_start..]
            .bytes()
            .take_while(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            .count();
        let end = attachment_start + attachment_len;
        let uri = &markdown[start..end];
        let (session_id, attachment_id) = parse_temporary_uri(uri)?;
        if session_id != *expected_session || session != expected_session.as_str() {
            return Err(AttachmentError::InvalidTemporaryIdentity {
                field: "Markdown URI session",
                value: session.to_owned(),
            });
        }
        occurrences.push((start..end, attachment_id));
        cursor = end;
    }
    Ok(occurrences)
}

fn temporary_attachment_from_path(
    session_id: TemporaryAttachmentSessionId,
    session_directory: &Path,
    path: PathBuf,
) -> Result<TemporaryAttachment, AttachmentError> {
    let file_name = path
        .file_name()
        .ok_or_else(|| AttachmentError::InvalidDocumentPath {
            part: "temporary attachment file name",
            path: path.clone(),
        })?;
    TemporaryAttachment::try_new(
        session_id,
        TemporaryAttachmentId::from_file_name(file_name),
        session_directory,
        path,
    )
}

fn resolve_temporary_attachment_blocking(
    directory: &TemporaryAttachmentSessionDirectory,
    attachment_id: TemporaryAttachmentId,
) -> Result<TemporaryAttachment, AttachmentError> {
    let mut matched = None;
    let mut count = 0usize;
    for entry in fs::read_dir(directory.path()).map_err(|error| {
        crate::io_error(
            "read temporary attachment directory",
            directory.path(),
            &error,
        )
    })? {
        count += 1;
        if count > MAX_TEMPORARY_SESSION_ENTRIES {
            return Err(AttachmentError::InvalidState {
                operation: "resolve temporary attachment",
                state: "session entry bound exceeded",
            });
        }
        let entry = entry.map_err(|error| {
            crate::io_error("read temporary attachment entry", directory.path(), &error)
        })?;
        let file_name = entry.file_name();
        if file_name.as_encoded_bytes().starts_with(b".")
            || TemporaryAttachmentId::from_file_name(&file_name) != attachment_id
        {
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| crate::io_error("inspect temporary attachment", &path, &error))?;
        if metadata.file_type().is_symlink() {
            return Err(AttachmentError::SymbolicLink {
                role: "temporary attachment",
                path,
            });
        }
        if !metadata.is_file() || matched.is_some() {
            return Err(AttachmentError::InvalidState {
                operation: "resolve temporary attachment",
                state: "attachment identity is missing or ambiguous",
            });
        }
        matched = Some(path);
    }
    let path = matched.ok_or(AttachmentError::InvalidState {
        operation: "resolve temporary attachment",
        state: "attachment identity was not found",
    })?;
    TemporaryAttachment::try_new(
        directory.session_id.clone(),
        attachment_id,
        directory.path(),
        path,
    )
}

fn write_reference_metadata_blocking(
    attachment: &TemporaryAttachment,
    source_path: &Path,
) -> Result<ExactTemporaryFile, AttachmentError> {
    if !source_path.is_absolute() {
        return Err(AttachmentError::PathMustBeAbsolute {
            field: "temporary Reference source",
            path: source_path.to_path_buf(),
        });
    }
    #[cfg(unix)]
    let path_bytes = std::os::unix::ffi::OsStrExt::as_bytes(source_path.as_os_str());
    #[cfg(not(unix))]
    let path_bytes = source_path
        .to_str()
        .ok_or_else(|| AttachmentError::NonUtf8FileName {
            path: source_path.to_path_buf(),
        })?
        .as_bytes();
    if path_bytes.len() as u64 > MAX_REFERENCE_PATH_BYTES {
        return Err(AttachmentError::TooLarge {
            actual_bytes: path_bytes.len() as u64,
            max_bytes: MAX_REFERENCE_PATH_BYTES,
        });
    }
    let directory =
        attachment
            .path()
            .parent()
            .ok_or_else(|| AttachmentError::InvalidDocumentPath {
                part: "temporary attachment parent",
                path: attachment.path().to_path_buf(),
            })?;
    let final_path = directory.join(format!(
        ".{}.reference",
        attachment.attachment_id().as_str()
    ));
    let stage_id = NEXT_TEMPORARY_METADATA_STAGE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .map_err(|_| AttachmentError::CollisionExhausted {
            path: final_path.clone(),
        })?;
    let stage_path = directory.join(format!(".umark-reference-{stage_id}.staged"));
    let mut stage = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stage_path)
        .map_err(|error| crate::io_error("create Reference metadata stage", &stage_path, &error))?;
    let write_result = stage
        .write_all(REFERENCE_METADATA_MAGIC)
        .and_then(|()| stage.write_all(&(path_bytes.len() as u64).to_le_bytes()))
        .and_then(|()| stage.write_all(path_bytes))
        .and_then(|()| stage.sync_all())
        .map_err(|error| crate::io_error("write Reference metadata", &stage_path, &error));
    let stage_metadata = stage.metadata().map_err(|error| {
        let inspect_error =
            crate::io_error("inspect Reference metadata stage", &stage_path, &error);
        AttachmentError::CleanupFailed {
            primary: Box::new(match &write_result {
                Ok(()) => inspect_error.clone(),
                Err(primary) => primary.clone(),
            }),
            diagnostic: orphan_diagnostic(
                OrphanStage::StagedFile,
                stage_path.clone(),
                &inspect_error,
            ),
        }
    })?;
    drop(stage);
    let stage_identity = ExactTemporaryFile::new(stage_path.clone(), &stage_metadata);
    if let Err(primary) = write_result {
        return Err(clean_exact_temporary_file_after_error(
            &stage_identity,
            OrphanStage::StagedFile,
            primary,
        ));
    }
    if let Err(error) = fs::hard_link(&stage_path, &final_path) {
        let primary = crate::io_error("publish Reference metadata", &final_path, &error);
        return Err(clean_exact_temporary_file_after_error(
            &stage_identity,
            OrphanStage::StagedFile,
            primary,
        ));
    }
    let final_identity = ExactTemporaryFile::new(final_path.clone(), &stage_metadata);
    if let Err(error) = stage_identity.remove_blocking() {
        let primary = AttachmentError::CleanupFailed {
            primary: Box::new(error.clone()),
            diagnostic: orphan_diagnostic(OrphanStage::StagedFile, stage_path, &error),
        };
        return Err(clean_exact_temporary_file_after_error(
            &final_identity,
            OrphanStage::PublishedFile,
            primary,
        ));
    }
    if let Err(primary) = sync_directory_blocking(directory) {
        return Err(clean_exact_temporary_file_after_error(
            &final_identity,
            OrphanStage::PublishedFile,
            primary,
        ));
    }
    Ok(final_identity)
}

fn read_reference_source_blocking(
    attachment: &TemporaryAttachment,
) -> Result<PathBuf, AttachmentError> {
    let metadata_path = attachment
        .path()
        .parent()
        .ok_or_else(|| AttachmentError::InvalidDocumentPath {
            part: "temporary Reference metadata parent",
            path: attachment.path().to_path_buf(),
        })?
        .join(format!(
            ".{}.reference",
            attachment.attachment_id().as_str()
        ));
    let metadata = fs::symlink_metadata(&metadata_path).map_err(|error| {
        crate::io_error(
            "inspect temporary Reference metadata",
            &metadata_path,
            &error,
        )
    })?;
    if metadata.file_type().is_symlink() {
        return Err(AttachmentError::SymbolicLink {
            role: "temporary Reference metadata",
            path: metadata_path,
        });
    }
    if !metadata.is_file()
        || metadata.len() > MAX_REFERENCE_PATH_BYTES + REFERENCE_METADATA_MAGIC.len() as u64 + 8
    {
        return Err(AttachmentError::InvalidState {
            operation: "read temporary Reference metadata",
            state: "metadata is not a bounded ordinary file",
        });
    }
    let file = File::open(&metadata_path).map_err(|error| {
        crate::io_error("open temporary Reference metadata", &metadata_path, &error)
    })?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_REFERENCE_PATH_BYTES + REFERENCE_METADATA_MAGIC.len() as u64 + 9)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            crate::io_error("read temporary Reference metadata", &metadata_path, &error)
        })?;
    let header = REFERENCE_METADATA_MAGIC.len();
    if bytes.get(..header) != Some(REFERENCE_METADATA_MAGIC) || bytes.len() < header + 8 {
        return Err(AttachmentError::InvalidState {
            operation: "decode temporary Reference metadata",
            state: "metadata header is invalid",
        });
    }
    let mut length_bytes = [0_u8; 8];
    length_bytes.copy_from_slice(&bytes[header..header + 8]);
    let length = usize::try_from(u64::from_le_bytes(length_bytes)).map_err(|_| {
        AttachmentError::InvalidState {
            operation: "decode temporary Reference metadata",
            state: "path length cannot be represented",
        }
    })?;
    if length > MAX_REFERENCE_PATH_BYTES as usize || bytes.len() != header + 8 + length {
        return Err(AttachmentError::InvalidState {
            operation: "decode temporary Reference metadata",
            state: "path length is invalid",
        });
    }
    #[cfg(unix)]
    let path = PathBuf::from(std::ffi::OsString::from_vec(bytes[header + 8..].to_vec()));
    #[cfg(not(unix))]
    let path = PathBuf::from(
        String::from_utf8(bytes[header + 8..].to_vec()).map_err(|_| {
            AttachmentError::InvalidState {
                operation: "decode temporary Reference metadata",
                state: "path is not UTF-8 on this platform",
            }
        })?,
    );
    if !path.is_absolute() {
        return Err(AttachmentError::PathMustBeAbsolute {
            field: "temporary Reference metadata",
            path,
        });
    }
    Ok(path)
}

fn cleanup_migration_failure(
    primary: AttachmentError,
    outcomes: &mut [AttachmentImportOutcome],
) -> TemporaryAttachmentMigrationError {
    let orphans = outcomes
        .iter_mut()
        .filter_map(
            |outcome| match outcome.cleanup_after_transaction_failure_blocking() {
                AttachmentCleanupOutcome::Orphan(diagnostic) => Some(diagnostic),
                AttachmentCleanupOutcome::Cleaned
                | AttachmentCleanupOutcome::NothingCreated
                | AttachmentCleanupOutcome::AlreadyAbsent => None,
            },
        )
        .collect();
    TemporaryAttachmentMigrationError { primary, orphans }
}

fn prepare_directory_tree_blocking(path: &Path) -> Result<(), AttachmentError> {
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => current.push(prefix.as_os_str()),
            Component::RootDir => current.push(Path::new("/")),
            Component::CurDir | Component::ParentDir => {
                return Err(AttachmentError::InvalidLexicalPath {
                    path: path.to_path_buf(),
                });
            }
            Component::Normal(segment) => {
                current.push(segment);
                match fs::symlink_metadata(&current) {
                    Ok(metadata) => validate_directory_metadata(&current, &metadata)?,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        fs::create_dir(&current).map_err(|error| {
                            crate::io_error("create temporary root component", &current, &error)
                        })?;
                    }
                    Err(error) => {
                        return Err(crate::io_error(
                            "inspect temporary root component",
                            &current,
                            &error,
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn validate_directory_tree_blocking(path: &Path) -> Result<(), AttachmentError> {
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => current.push(prefix.as_os_str()),
            Component::RootDir => current.push(Path::new("/")),
            Component::CurDir | Component::ParentDir => {
                return Err(AttachmentError::InvalidLexicalPath {
                    path: path.to_path_buf(),
                });
            }
            Component::Normal(segment) => {
                current.push(segment);
                let metadata = fs::symlink_metadata(&current).map_err(|error| {
                    crate::io_error("inspect temporary root component", &current, &error)
                })?;
                validate_directory_metadata(&current, &metadata)?;
            }
        }
    }
    Ok(())
}

fn validate_directory_metadata(
    path: &Path,
    metadata: &fs::Metadata,
) -> Result<(), AttachmentError> {
    if metadata.file_type().is_symlink() {
        return Err(AttachmentError::SymbolicLink {
            role: "temporary attachment directory",
            path: path.to_path_buf(),
        });
    }
    if !metadata.is_dir() {
        return Err(AttachmentError::Io {
            stage: "validate temporary attachment directory",
            path: path.to_path_buf(),
            kind: io::ErrorKind::NotADirectory,
        });
    }
    Ok(())
}

fn sync_directory_blocking(path: &Path) -> Result<(), AttachmentError> {
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| crate::io_error("sync temporary attachment directory", path, &error))
}

#[derive(Debug)]
struct ExactTemporaryFile {
    path: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    length: u64,
}

impl ExactTemporaryFile {
    fn new(path: PathBuf, metadata: &fs::Metadata) -> Self {
        Self {
            path,
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            length: metadata.len(),
        }
    }

    fn remove_blocking(&self) -> Result<(), AttachmentError> {
        let metadata = fs::symlink_metadata(&self.path)
            .map_err(|error| crate::io_error("inspect exact temporary file", &self.path, &error))?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() != self.length
            || !self.matches_platform_identity(&metadata)
        {
            return Err(AttachmentError::InvalidState {
                operation: "remove exact temporary file",
                state: "file identity changed",
            });
        }
        fs::remove_file(&self.path)
            .map_err(|error| crate::io_error("remove exact temporary file", &self.path, &error))
    }

    fn matches_platform_identity(&self, metadata: &fs::Metadata) -> bool {
        #[cfg(unix)]
        {
            self.device == metadata.dev() && self.inode == metadata.ino()
        }
        #[cfg(not(unix))]
        {
            let _ = metadata;
            true
        }
    }
}

fn clean_exact_temporary_file_after_error(
    identity: &ExactTemporaryFile,
    stage: OrphanStage,
    primary: AttachmentError,
) -> AttachmentError {
    match identity.remove_blocking() {
        Ok(())
        | Err(AttachmentError::Io {
            kind: io::ErrorKind::NotFound,
            ..
        }) => primary,
        Err(error) => AttachmentError::CleanupFailed {
            primary: Box::new(primary),
            diagnostic: orphan_diagnostic(stage, identity.path.clone(), &error),
        },
    }
}

fn orphan_diagnostic(
    stage: OrphanStage,
    path: PathBuf,
    error: &AttachmentError,
) -> OrphanDiagnostic {
    let kind = match &error {
        AttachmentError::Io { kind, .. } => *kind,
        _ => io::ErrorKind::Other,
    };
    OrphanDiagnostic {
        stage,
        path,
        kind,
        message: error.to_string(),
    }
}

fn orphan_from_error(path: PathBuf, error: AttachmentError) -> OrphanDiagnostic {
    orphan_diagnostic(OrphanStage::PublishedFile, path, &error)
}

fn lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

/// One exact temporary resource and its Markdown-only internal URI.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TemporaryAttachment {
    session_id: TemporaryAttachmentSessionId,
    attachment_id: TemporaryAttachmentId,
    path: PathBuf,
}

impl TemporaryAttachment {
    /// Creates a temporary attachment after exact-directory containment checks.
    pub fn try_new(
        session_id: TemporaryAttachmentSessionId,
        attachment_id: TemporaryAttachmentId,
        session_directory: &Path,
        path: PathBuf,
    ) -> Result<Self, AttachmentError> {
        let session_directory = crate::link::lexical_normalize_absolute(session_directory)?;
        let path = crate::link::lexical_normalize_absolute(&path)?;
        if path.parent() != Some(session_directory.as_path()) {
            return Err(AttachmentError::DirectoryTraversal {
                template: path.to_string_lossy().into_owned(),
            });
        }
        Ok(Self {
            session_id,
            attachment_id,
            path,
        })
    }

    /// Owning Untitled session.
    #[must_use]
    pub fn session_id(&self) -> &TemporaryAttachmentSessionId {
        &self.session_id
    }

    /// Stable attachment identity.
    #[must_use]
    pub fn attachment_id(&self) -> &TemporaryAttachmentId {
        &self.attachment_id
    }

    /// Exact local path; callers must still validate its current file identity.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Internal Markdown URI, resolved only through Umark's session registry.
    #[must_use]
    pub fn markdown_uri(&self) -> String {
        format!(
            "{TEMPORARY_ATTACHMENT_SCHEME}://{}/{}",
            self.session_id.as_str(),
            self.attachment_id.as_str()
        )
    }
}

fn validate_identity(field: &'static str, value: &str) -> Result<(), AttachmentError> {
    if value.len() < 16
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(AttachmentError::InvalidTemporaryIdentity {
            field,
            value: value.to_owned(),
        });
    }
    Ok(())
}
