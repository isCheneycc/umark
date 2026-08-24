//! Blocking UTF-8 file loading and crash-conscious atomic persistence.
//!
//! Every function in this module performs filesystem I/O and must run on a
//! background worker rather than the UI thread.

use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::buffer::{DocumentBuffer, DocumentRevision, DocumentSnapshot};
use crate::encoding::{DocumentMetadata, TextEncoding, Utf8Bom};
use crate::line_ending::LineEnding;

const UTF8_BOM: &[u8; 3] = b"\xef\xbb\xbf";
const HASH_LENGTH: usize = 32;
const COPY_BUFFER_LENGTH: usize = 64 * 1024;
const TEMP_FILE_ATTEMPTS: u64 = 128;
static TEMP_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Maximum physical byte length accepted by the first UTF-8 file loader.
///
/// The explicit 64 MiB bound keeps the blocking read plus Rope construction
/// from turning a malformed or unexpectedly large file into unbounded memory
/// pressure. It leaves substantial headroom above Umark's 10 MiB v0.1
/// correctness fixture. A future large-file mode must use a separately
/// designed streaming/import boundary rather than silently removing this cap.
pub const MAX_UTF8_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// A SHA-256 digest of the exact bytes stored on disk.
///
/// The digest includes a leading UTF-8 BOM when one is present. The concrete
/// hashing crate remains an implementation detail; the stable public value is
/// always exactly 32 bytes.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct FileContentHash([u8; HASH_LENGTH]);

impl FileContentHash {
    /// Constructs a hash from its stable 32-byte representation.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; HASH_LENGTH]) -> Self {
        Self(bytes)
    }

    /// Borrows the stable 32-byte representation.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; HASH_LENGTH] {
        &self.0
    }

    /// Returns a lowercase hexadecimal representation.
    #[must_use]
    pub fn to_hex(self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";

        let mut encoded = String::with_capacity(HASH_LENGTH * 2);
        for byte in self.0 {
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        encoded
    }
}

impl From<[u8; HASH_LENGTH]> for FileContentHash {
    fn from(bytes: [u8; HASH_LENGTH]) -> Self {
        Self::from_bytes(bytes)
    }
}

/// The exact byte identity observed for a regular file.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FileRevision {
    content_hash: FileContentHash,
    byte_len: u64,
}

impl FileRevision {
    /// Constructs a revision from an exact byte hash and byte length.
    #[must_use]
    pub const fn new(content_hash: FileContentHash, byte_len: u64) -> Self {
        Self {
            content_hash,
            byte_len,
        }
    }

    /// Returns the SHA-256 hash of the exact disk bytes.
    #[must_use]
    pub const fn content_hash(self) -> FileContentHash {
        self.content_hash
    }

    /// Returns the exact disk byte length, including a UTF-8 BOM.
    #[must_use]
    pub const fn byte_len(self) -> u64 {
        self.byte_len
    }
}

/// A UTF-8 document loaded from a regular file and its source byte identity.
pub struct LoadedDocument {
    document: DocumentBuffer,
    file_revision: FileRevision,
}

impl LoadedDocument {
    pub(crate) const fn from_parts(document: DocumentBuffer, file_revision: FileRevision) -> Self {
        Self {
            document,
            file_revision,
        }
    }

    /// Borrows the decoded document.
    #[must_use]
    pub const fn document(&self) -> &DocumentBuffer {
        &self.document
    }

    /// Returns the exact source byte identity.
    #[must_use]
    pub const fn file_revision(&self) -> FileRevision {
        self.file_revision
    }

    /// Splits the load result into its document and source byte identity.
    #[must_use]
    pub fn into_parts(self) -> (DocumentBuffer, FileRevision) {
        (self.document, self.file_revision)
    }
}

/// The expected destination state immediately before an atomic replace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SavePrecondition {
    /// Accept either a missing or existing regular destination.
    Any,
    /// Require the destination not to exist.
    Missing,
    /// Require exact byte identity with a previously observed file.
    Unmodified(FileRevision),
}

/// Evidence returned after a fully durable atomic save.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AtomicSaveOutcome {
    file_revision: FileRevision,
    replaced_existing: bool,
}

impl AtomicSaveOutcome {
    /// Returns the exact identity of the bytes that were saved.
    #[must_use]
    pub const fn file_revision(self) -> FileRevision {
        self.file_revision
    }

    /// Reports whether a regular file existed at the final validation point.
    #[must_use]
    pub const fn replaced_existing(self) -> bool {
        self.replaced_existing
    }
}

/// Observable failures from blocking document file operations.
#[derive(Debug, Error)]
pub enum FileIoError {
    /// The path does not identify a file name with a usable parent directory.
    #[error("file path has no usable file name or parent: {path}")]
    InvalidTargetPath {
        /// The rejected path.
        path: PathBuf,
    },

    /// A target is a symbolic link, which this layer deliberately refuses.
    #[error("symbolic-link file targets are not accepted: {path}")]
    SymbolicLinkTarget {
        /// The rejected path.
        path: PathBuf,
    },

    /// A target exists but is not a regular file.
    #[error("file target is not a regular file: {path}")]
    NonRegularTarget {
        /// The rejected path.
        path: PathBuf,
    },

    /// A file changed identity or metadata while it was being read.
    #[error("file changed while it was being read: {path}")]
    ChangedDuringRead {
        /// The unstable path.
        path: PathBuf,
    },

    /// A bounded read exceeded its caller-supplied limit.
    #[error("file {path} has {actual_bytes} bytes and exceeds the {max_bytes}-byte limit")]
    FileTooLarge {
        /// The rejected path.
        path: PathBuf,
        /// Physical bytes observed or requested.
        actual_bytes: u64,
        /// Maximum accepted byte count.
        max_bytes: u64,
    },

    /// A platform text length could not be represented as a disk byte count.
    #[error("file length overflow while preparing a save to {path}")]
    FileLengthOverflow {
        /// The affected destination.
        path: PathBuf,
    },

    /// Input is not valid UTF-8 after an optional leading UTF-8 BOM.
    #[error(
        "file {path} is not valid UTF-8 at absolute byte {valid_up_to} (error length: {error_len:?}); support for selecting another encoding is reserved for a future encoding extension"
    )]
    InvalidUtf8 {
        /// The source path.
        path: PathBuf,
        /// Absolute byte offset in the original disk byte stream.
        valid_up_to: usize,
        /// Invalid sequence length, or `None` for an incomplete final sequence.
        error_len: Option<usize>,
    },

    /// A future metadata encoding reached the UTF-8-only persistence layer.
    #[error("encoding {encoding:?} is not supported for file persistence at {path}")]
    UnsupportedEncoding {
        /// The destination path.
        path: PathBuf,
        /// The unsupported encoding value.
        encoding: TextEncoding,
    },

    /// The snapshot includes transient input-method marked text.
    #[error(
        "snapshot revision {revision:?} contains transient input-method text and cannot be persisted"
    )]
    TransientSnapshot {
        /// The rejected snapshot revision.
        revision: DocumentRevision,
    },

    /// The destination no longer satisfies the requested save precondition.
    #[error("save precondition failed for {path}: expected {expected:?}, observed {actual:?}")]
    PreconditionFailed {
        /// The destination path.
        path: PathBuf,
        /// The required state.
        expected: SavePrecondition,
        /// The actual regular-file revision, or `None` when missing.
        actual: Option<FileRevision>,
    },

    /// All collision-resistant temporary names were already occupied.
    #[error(
        "could not reserve a same-directory temporary file for {path} after {attempts} attempts"
    )]
    TemporaryNameExhausted {
        /// The final destination path.
        path: PathBuf,
        /// The number of `create_new` attempts.
        attempts: u64,
    },

    /// A filesystem operation failed before the final rename.
    #[error("failed to {operation} at {path}: {source}")]
    Io {
        /// A stable operation description.
        operation: &'static str,
        /// The path involved in the operation.
        path: PathBuf,
        /// The operating-system error.
        #[source]
        source: io::Error,
    },

    /// The original failure was preserved and temporary cleanup also failed.
    #[error(
        "atomic operation for {target} failed ({operation}); cleanup of temporary file {temporary} also failed: {cleanup}"
    )]
    CleanupAfterFailure {
        /// The intended final destination.
        target: PathBuf,
        /// The temporary path that could not be removed.
        temporary: PathBuf,
        /// The original operation failure.
        #[source]
        operation: Box<FileIoError>,
        /// The cleanup failure.
        cleanup: io::Error,
    },

    /// Rename committed the new bytes, but parent-directory durability is not
    /// known because syncing the directory failed.
    #[error(
        "atomic replace committed {path} as {file_revision:?}, but syncing its parent directory failed; durability is uncertain: {source}"
    )]
    CommittedButDirectorySyncFailed {
        /// The committed destination.
        path: PathBuf,
        /// Identity of the committed bytes.
        file_revision: FileRevision,
        /// The directory sync error.
        #[source]
        source: io::Error,
    },

    /// Removal happened, but parent-directory durability is not known.
    #[error(
        "removed {path}, but syncing its parent directory failed; durability is uncertain: {source}"
    )]
    RemovedButDirectorySyncFailed {
        /// The removed path.
        path: PathBuf,
        /// The directory sync error.
        #[source]
        source: io::Error,
    },
}

/// Loads a regular file as UTF-8 without normalizing any document bytes.
///
/// A leading UTF-8 BOM is removed from document text and retained as metadata.
/// CR, LF, CRLF, trailing line endings, and spaces remain exact. The preferred
/// line ending is the most frequent delimiter; ties are resolved by whichever
/// delimiter appears first, with LF used when the file has no delimiter.
/// Physical input larger than [`MAX_UTF8_FILE_BYTES`] is rejected before the
/// payload buffer is reserved.
///
/// This function blocks on disk I/O and must not run on the UI thread.
pub fn load_utf8_file_blocking(path: &Path) -> Result<LoadedDocument, FileIoError> {
    let (bytes, file_revision) = read_regular_file_bytes_blocking(path, MAX_UTF8_FILE_BYTES)?;
    let (bom, payload, payload_offset) = if bytes.starts_with(UTF8_BOM) {
        (Utf8Bom::Present, &bytes[UTF8_BOM.len()..], UTF8_BOM.len())
    } else {
        (Utf8Bom::Absent, bytes.as_slice(), 0)
    };
    let text = std::str::from_utf8(payload).map_err(|error| FileIoError::InvalidUtf8 {
        path: path.to_path_buf(),
        valid_up_to: payload_offset + error.valid_up_to(),
        error_len: error.error_len(),
    })?;
    let metadata = DocumentMetadata::new(
        TextEncoding::Utf8,
        bom,
        detect_preferred_line_ending(payload),
    );

    Ok(LoadedDocument::from_parts(
        DocumentBuffer::from_text_with_metadata(text, metadata),
        file_revision,
    ))
}

/// Reads the exact byte identity of a regular file.
///
/// The hash includes every byte, including a UTF-8 BOM. This function blocks
/// on disk I/O and must not run on the UI thread.
pub fn read_file_revision_blocking(path: &Path) -> Result<FileRevision, FileIoError> {
    read_file_revision_capped_blocking(path, u64::MAX)
}

/// Reads the exact byte identity of a regular file with an enforced byte cap.
///
/// The size bound is checked both against metadata from the opened handle and
/// after every read from that same handle. A file that grows or is atomically
/// replaced around path inspection therefore cannot bypass the cap and cause
/// an unbounded hash operation. This function blocks on disk I/O and must not
/// run on the UI thread.
pub fn read_file_revision_capped_blocking(
    path: &Path,
    max_bytes: u64,
) -> Result<FileRevision, FileIoError> {
    let opened = open_regular_file_blocking(path)?;
    read_opened_file_revision_capped_blocking(opened, path, max_bytes)
}

fn read_opened_file_revision_capped_blocking(
    mut opened: OpenedRegularFile,
    path: &Path,
    max_bytes: u64,
) -> Result<FileRevision, FileIoError> {
    if opened.initial_metadata.len() > max_bytes {
        return Err(FileIoError::FileTooLarge {
            path: path.to_path_buf(),
            actual_bytes: opened.initial_metadata.len(),
            max_bytes,
        });
    }
    let mut hasher = Sha256::new();
    let mut byte_len = 0u64;
    let mut buffer = [0u8; COPY_BUFFER_LENGTH];

    loop {
        let count = opened
            .file
            .read(&mut buffer)
            .map_err(|source| io_failure("read regular file", path, source))?;
        if count == 0 {
            break;
        }
        byte_len = byte_len
            .checked_add(count as u64)
            .ok_or_else(|| io_failure("count regular-file bytes", path, file_too_large_io()))?;
        if byte_len > max_bytes {
            return Err(FileIoError::FileTooLarge {
                path: path.to_path_buf(),
                actual_bytes: byte_len,
                max_bytes,
            });
        }
        hasher.update(&buffer[..count]);
    }
    opened.verify_stable(path)?;

    Ok(FileRevision::new(finalize_hash(hasher), byte_len))
}

/// Atomically persists an immutable UTF-8 snapshot.
///
/// Snapshot chunks are streamed to a `create_new` temporary file in the same
/// directory; this function never materializes the full document. It restores
/// the metadata BOM, flushes and syncs the temporary file, validates the save
/// precondition immediately before commit, atomically renames the file, and
/// syncs the parent directory. Existing regular-file permissions are copied to
/// the temporary file when possible. All pre-rename failures attempt explicit
/// temporary cleanup without modifying the destination.
///
/// The checked physical size includes a leading BOM. Snapshots exceeding
/// [`MAX_UTF8_FILE_BYTES`] are rejected before any filesystem action.
///
/// A mutable document should supply the snapshot returned by
/// [`DocumentBuffer::snapshot_for_save`] and acknowledge that paired save point
/// only after this function succeeds. That boundary excludes transient input
/// composition and keeps edits made during background I/O dirty.
///
/// This function blocks on disk I/O and must not run on the UI thread.
pub fn save_snapshot_atomic_blocking(
    path: &Path,
    snapshot: &DocumentSnapshot,
    precondition: SavePrecondition,
) -> Result<AtomicSaveOutcome, FileIoError> {
    if !snapshot.contains_only_committed_text() {
        return Err(FileIoError::TransientSnapshot {
            revision: snapshot.revision(),
        });
    }

    let metadata = snapshot.metadata();
    if metadata.encoding() != TextEncoding::Utf8 {
        return Err(FileIoError::UnsupportedEncoding {
            path: path.to_path_buf(),
            encoding: metadata.encoding(),
        });
    }
    validate_snapshot_physical_length(path, snapshot.len_bytes(), metadata.bom())?;

    write_file_atomic_blocking(path, precondition, |writer| {
        if metadata.bom().is_present() {
            writer.write_all(UTF8_BOM)?;
        }
        for chunk in snapshot.chunks() {
            writer.write_all(chunk.as_bytes())?;
        }
        Ok(())
    })
}

/// Reads a regular file into bounded raw bytes for crate-internal formats.
///
/// Symbolic links and non-regular files are rejected. The open file and path
/// identities are checked before and after the read. This function blocks and
/// must not run on the UI thread.
pub(crate) fn read_regular_file_bytes_blocking(
    path: &Path,
    max_bytes: u64,
) -> Result<(Vec<u8>, FileRevision), FileIoError> {
    let mut opened = open_regular_file_blocking(path)?;
    if opened.initial_metadata.len() > max_bytes {
        return Err(FileIoError::FileTooLarge {
            path: path.to_path_buf(),
            actual_bytes: opened.initial_metadata.len(),
            max_bytes,
        });
    }

    let initial_capacity = usize::try_from(opened.initial_metadata.len()).map_err(|source| {
        io_failure(
            "reserve memory for regular file",
            path,
            io::Error::other(source),
        )
    })?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(initial_capacity)
        .map_err(|source| {
            io_failure(
                "reserve memory for regular file",
                path,
                io::Error::other(source),
            )
        })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; COPY_BUFFER_LENGTH];
    let mut byte_len = 0u64;

    loop {
        let count = opened
            .file
            .read(&mut buffer)
            .map_err(|source| io_failure("read regular file", path, source))?;
        if count == 0 {
            break;
        }
        byte_len = byte_len
            .checked_add(count as u64)
            .ok_or_else(|| io_failure("count regular-file bytes", path, file_too_large_io()))?;
        if byte_len > max_bytes {
            return Err(FileIoError::FileTooLarge {
                path: path.to_path_buf(),
                actual_bytes: byte_len,
                max_bytes,
            });
        }
        bytes.try_reserve(count).map_err(|source| {
            io_failure("grow regular-file buffer", path, io::Error::other(source))
        })?;
        bytes.extend_from_slice(&buffer[..count]);
        hasher.update(&buffer[..count]);
    }
    opened.verify_stable(path)?;

    Ok((bytes, FileRevision::new(finalize_hash(hasher), byte_len)))
}

fn validate_snapshot_physical_length(
    path: &Path,
    text_bytes: usize,
    bom: Utf8Bom,
) -> Result<u64, FileIoError> {
    let text_bytes = u64::try_from(text_bytes).map_err(|_| FileIoError::FileLengthOverflow {
        path: path.to_path_buf(),
    })?;
    let bom_bytes = if bom.is_present() {
        u64::try_from(UTF8_BOM.len()).map_err(|_| FileIoError::FileLengthOverflow {
            path: path.to_path_buf(),
        })?
    } else {
        0
    };
    let actual_bytes =
        text_bytes
            .checked_add(bom_bytes)
            .ok_or_else(|| FileIoError::FileLengthOverflow {
                path: path.to_path_buf(),
            })?;
    if actual_bytes > MAX_UTF8_FILE_BYTES {
        return Err(FileIoError::FileTooLarge {
            path: path.to_path_buf(),
            actual_bytes,
            max_bytes: MAX_UTF8_FILE_BYTES,
        });
    }
    Ok(actual_bytes)
}

/// Writes caller-provided bytes through the shared atomic persistence path.
///
/// Recovery uses this helper with an explicit unconditional or
/// revision-checked precondition so document saves and recovery snapshots have
/// identical temp-file, sync, rename, and cleanup behavior. The parent
/// directory must already exist. This function blocks and must not run on the
/// UI thread.
pub(crate) fn write_file_atomic_blocking<F>(
    target: &Path,
    precondition: SavePrecondition,
    writer: F,
) -> Result<AtomicSaveOutcome, FileIoError>
where
    F: FnOnce(&mut dyn Write) -> io::Result<()>,
{
    let parent = target_parent(target)?;
    verify_save_precondition(target, precondition)?;
    let (temporary, file) = create_temporary_file(target, parent)?;

    let prepared = prepare_temporary_file(target, &temporary, file, precondition, writer);
    let prepared = match prepared {
        Ok(prepared) => prepared,
        Err(operation) => return cleanup_after_failure(target, &temporary, operation),
    };

    if let Err(source) = fs::rename(&temporary, target) {
        let operation = io_failure("atomically rename temporary file", target, source);
        return cleanup_after_failure(target, &temporary, operation);
    }

    if let Err(source) = sync_directory(parent) {
        return Err(FileIoError::CommittedButDirectorySyncFailed {
            path: target.to_path_buf(),
            file_revision: prepared.file_revision,
            source,
        });
    }

    Ok(AtomicSaveOutcome {
        file_revision: prepared.file_revision,
        replaced_existing: prepared.replaced_existing,
    })
}

/// Removes a regular file and syncs its parent directory.
///
/// Missing paths return `Ok(false)`. Symbolic links and non-regular targets are
/// rejected. This function blocks and must not run on the UI thread.
#[allow(dead_code, reason = "the recovery module owns this cleanup boundary")]
pub(crate) fn remove_regular_file_and_sync_parent_blocking(
    path: &Path,
) -> Result<bool, FileIoError> {
    let parent = target_parent(path)?;
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(source) => return Err(io_failure("inspect file before removal", path, source)),
    };
    validate_regular_metadata(path, &metadata)?;
    fs::remove_file(path).map_err(|source| io_failure("remove regular file", path, source))?;
    if let Err(source) = sync_directory(parent) {
        return Err(FileIoError::RemovedButDirectorySyncFailed {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(true)
}

struct OpenedRegularFile {
    file: File,
    initial_metadata: Metadata,
}

impl OpenedRegularFile {
    fn verify_stable(&self, path: &Path) -> Result<(), FileIoError> {
        let opened_after = self
            .file
            .metadata()
            .map_err(|source| io_failure("inspect open file after read", path, source))?;
        let path_after = fs::symlink_metadata(path)
            .map_err(|source| io_failure("inspect file path after read", path, source))?;
        validate_regular_metadata(path, &path_after)?;
        let opened_final = self
            .file
            .metadata()
            .map_err(|source| io_failure("reinspect open file after path check", path, source))?;
        if metadata_changed(&self.initial_metadata, &opened_after)
            || metadata_changed(&opened_after, &path_after)
            || metadata_changed(&path_after, &opened_final)
            || !same_file_identity(&opened_after, &path_after)
            || !same_file_identity(&path_after, &opened_final)
        {
            return Err(FileIoError::ChangedDuringRead {
                path: path.to_path_buf(),
            });
        }
        Ok(())
    }
}

struct ExistingTarget {
    permissions: Permissions,
}

struct PreparedTemporary {
    file_revision: FileRevision,
    replaced_existing: bool,
}

struct HashingWriter {
    file: File,
    hasher: Sha256,
    byte_len: u64,
}

impl HashingWriter {
    fn new(file: File) -> Self {
        Self {
            file,
            hasher: Sha256::new(),
            byte_len: 0,
        }
    }

    fn finish(self) -> (File, FileRevision) {
        (
            self.file,
            FileRevision::new(finalize_hash(self.hasher), self.byte_len),
        )
    }
}

impl Write for HashingWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let count = self.file.write(buffer)?;
        self.byte_len = self
            .byte_len
            .checked_add(count as u64)
            .ok_or_else(file_too_large_io)?;
        self.hasher.update(&buffer[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

fn open_regular_file_blocking(path: &Path) -> Result<OpenedRegularFile, FileIoError> {
    let path_metadata = fs::symlink_metadata(path)
        .map_err(|source| io_failure("inspect regular file", path, source))?;
    validate_regular_metadata(path, &path_metadata)?;
    let file = File::open(path).map_err(|source| io_failure("open regular file", path, source))?;
    let opened_metadata = file
        .metadata()
        .map_err(|source| io_failure("inspect open regular file", path, source))?;
    if !opened_metadata.is_file() {
        return Err(FileIoError::NonRegularTarget {
            path: path.to_path_buf(),
        });
    }
    if !same_file_identity(&path_metadata, &opened_metadata) {
        return Err(FileIoError::ChangedDuringRead {
            path: path.to_path_buf(),
        });
    }
    Ok(OpenedRegularFile {
        file,
        initial_metadata: opened_metadata,
    })
}

fn prepare_temporary_file<F>(
    target: &Path,
    temporary: &Path,
    file: File,
    precondition: SavePrecondition,
    writer: F,
) -> Result<PreparedTemporary, FileIoError>
where
    F: FnOnce(&mut dyn Write) -> io::Result<()>,
{
    let mut hashing_writer = HashingWriter::new(file);
    writer(&mut hashing_writer)
        .map_err(|source| io_failure("write temporary file", temporary, source))?;
    hashing_writer
        .flush()
        .map_err(|source| io_failure("flush temporary file", temporary, source))?;
    let (file, file_revision) = hashing_writer.finish();

    let target_state = verify_save_precondition(target, precondition)?;
    if let Some(existing) = &target_state {
        file.set_permissions(existing.permissions.clone())
            .map_err(|source| io_failure("copy destination permissions", temporary, source))?;
    }
    file.sync_all()
        .map_err(|source| io_failure("sync temporary file", temporary, source))?;

    // Permission copying and temp-file syncing can take time. Validate again
    // at the last safe point before rename instead of relying on the earlier
    // observation.
    let final_state = verify_save_precondition(target, precondition)?;

    Ok(PreparedTemporary {
        file_revision,
        replaced_existing: final_state.is_some(),
    })
}

fn verify_save_precondition(
    path: &Path,
    precondition: SavePrecondition,
) -> Result<Option<ExistingTarget>, FileIoError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == io::ErrorKind::NotFound => {
            return match precondition {
                SavePrecondition::Any | SavePrecondition::Missing => Ok(None),
                SavePrecondition::Unmodified(_) => Err(FileIoError::PreconditionFailed {
                    path: path.to_path_buf(),
                    expected: precondition,
                    actual: None,
                }),
            };
        }
        Err(source) => return Err(io_failure("inspect save destination", path, source)),
    };
    validate_regular_metadata(path, &metadata)?;

    let revision = if matches!(precondition, SavePrecondition::Any) {
        None
    } else {
        Some(read_file_revision_blocking(path)?)
    };
    if matches!(precondition, SavePrecondition::Missing)
        || matches!(precondition, SavePrecondition::Unmodified(expected) if revision != Some(expected))
    {
        return Err(FileIoError::PreconditionFailed {
            path: path.to_path_buf(),
            expected: precondition,
            actual: revision,
        });
    }

    Ok(Some(ExistingTarget {
        permissions: metadata.permissions(),
    }))
}

fn create_temporary_file(target: &Path, parent: &Path) -> Result<(PathBuf, File), FileIoError> {
    for _ in 0..TEMP_FILE_ATTEMPTS {
        let sequence = TEMP_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = temporary_path(target, parent, sequence)?;
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => return Ok((temporary, file)),
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {}
            Err(source) => {
                return Err(io_failure(
                    "create same-directory temporary file",
                    &temporary,
                    source,
                ));
            }
        }
    }

    Err(FileIoError::TemporaryNameExhausted {
        path: target.to_path_buf(),
        attempts: TEMP_FILE_ATTEMPTS,
    })
}

fn temporary_path(target: &Path, parent: &Path, sequence: u64) -> Result<PathBuf, FileIoError> {
    let file_name = target
        .file_name()
        .ok_or_else(|| FileIoError::InvalidTargetPath {
            path: target.to_path_buf(),
        })?;
    let mut temporary_name = OsString::from(".");
    temporary_name.push(file_name);
    temporary_name.push(format!(".umark-tmp-{}-{sequence}", std::process::id()));
    Ok(parent.join(temporary_name))
}

fn target_parent(path: &Path) -> Result<&Path, FileIoError> {
    if path.file_name().is_none() {
        return Err(FileIoError::InvalidTargetPath {
            path: path.to_path_buf(),
        });
    }
    match path.parent() {
        Some(parent) if parent.as_os_str().is_empty() => Ok(Path::new(".")),
        Some(parent) => Ok(parent),
        None => Ok(Path::new(".")),
    }
}

fn cleanup_after_failure<T>(
    target: &Path,
    temporary: &Path,
    operation: FileIoError,
) -> Result<T, FileIoError> {
    match fs::remove_file(temporary) {
        Ok(()) => Err(operation),
        Err(cleanup) if cleanup.kind() == io::ErrorKind::NotFound => Err(operation),
        Err(cleanup) => Err(FileIoError::CleanupAfterFailure {
            target: target.to_path_buf(),
            temporary: temporary.to_path_buf(),
            operation: Box::new(operation),
            cleanup,
        }),
    }
}

fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn validate_regular_metadata(path: &Path, metadata: &Metadata) -> Result<(), FileIoError> {
    if metadata.file_type().is_symlink() {
        Err(FileIoError::SymbolicLinkTarget {
            path: path.to_path_buf(),
        })
    } else if metadata.is_file() {
        Ok(())
    } else {
        Err(FileIoError::NonRegularTarget {
            path: path.to_path_buf(),
        })
    }
}

fn detect_preferred_line_ending(bytes: &[u8]) -> LineEnding {
    #[derive(Clone, Copy)]
    struct Candidate {
        ending: LineEnding,
        count: usize,
        first: usize,
    }

    let mut lf = Candidate {
        ending: LineEnding::Lf,
        count: 0,
        first: usize::MAX,
    };
    let mut crlf = Candidate {
        ending: LineEnding::CrLf,
        count: 0,
        first: usize::MAX,
    };
    let mut cr = Candidate {
        ending: LineEnding::Cr,
        count: 0,
        first: usize::MAX,
    };
    let mut index = 0;

    while index < bytes.len() {
        match bytes[index] {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                crlf.count += 1;
                crlf.first = crlf.first.min(index);
                index += 2;
            }
            b'\r' => {
                cr.count += 1;
                cr.first = cr.first.min(index);
                index += 1;
            }
            b'\n' => {
                lf.count += 1;
                lf.first = lf.first.min(index);
                index += 1;
            }
            _ => index += 1,
        }
    }

    let mut best = Candidate {
        ending: LineEnding::Lf,
        count: 0,
        first: usize::MAX,
    };
    for candidate in [lf, crlf, cr] {
        if candidate.count > best.count
            || (candidate.count == best.count && candidate.first < best.first)
        {
            best = candidate;
        }
    }
    best.ending
}

fn finalize_hash(hasher: Sha256) -> FileContentHash {
    FileContentHash::from_bytes(hasher.finalize().into())
}

fn io_failure(operation: &'static str, path: &Path, source: io::Error) -> FileIoError {
    FileIoError::Io {
        operation,
        path: path.to_path_buf(),
        source,
    }
}

fn file_too_large_io() -> io::Error {
    io::Error::new(io::ErrorKind::FileTooLarge, "file byte length exceeded u64")
}

#[cfg(unix)]
fn same_file_identity(left: &Metadata, right: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    left.dev() == right.dev() && left.ino() == right.ino()
}

#[cfg(not(unix))]
fn same_file_identity(left: &Metadata, right: &Metadata) -> bool {
    left.len() == right.len()
}

#[cfg(unix)]
fn metadata_changed(before: &Metadata, after: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    !same_file_identity(before, after)
        || before.len() != after.len()
        || before.mtime() != after.mtime()
        || before.mtime_nsec() != after.mtime_nsec()
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
}

#[cfg(not(unix))]
fn metadata_changed(before: &Metadata, after: &Metadata) -> bool {
    before.len() != after.len()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{self, Write as _};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::buffer::DocumentBuffer;
    use crate::encoding::{DocumentMetadata, TextEncoding, Utf8Bom};
    use crate::line_ending::LineEnding;
    use crate::{Selection, SourceSpan, TextAnchor, TextEdit, TransientEdit, Utf8Offset};

    use super::{
        FileContentHash, FileIoError, MAX_UTF8_FILE_BYTES, SavePrecondition,
        detect_preferred_line_ending, load_utf8_file_blocking, open_regular_file_blocking,
        read_file_revision_blocking, read_file_revision_capped_blocking,
        read_opened_file_revision_capped_blocking, save_snapshot_atomic_blocking,
        validate_snapshot_physical_length, write_file_atomic_blocking,
    };

    static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory {
        path: PathBuf,
    }

    impl TestDirectory {
        fn create(label: &str) -> Self {
            let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "umark-file-io-{label}-{}-{sequence}",
                std::process::id()
            ));
            must_ok(fs::create_dir(&path));
            Self { path }
        }

        fn file(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.path)
                && error.kind() != io::ErrorKind::NotFound
            {
                eprintln!(
                    "failed to clean test directory {}: {error}",
                    self.path.display()
                );
            }
        }
    }

    fn must_ok<T, E: std::fmt::Debug>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("expected Ok, got {error:?}"),
        }
    }

    fn read(path: &Path) -> Vec<u8> {
        must_ok(fs::read(path))
    }

    fn assert_no_temporary_files(directory: &Path) {
        let entries = must_ok(fs::read_dir(directory));
        for entry in entries {
            let entry = must_ok(entry);
            let name = entry.file_name();
            assert!(
                !name.to_string_lossy().contains(".umark-tmp-"),
                "temporary file remained: {}",
                entry.path().display()
            );
        }
    }

    #[test]
    fn unchanged_save_is_byte_identical_with_bom_crlf_trailing_and_spaces() {
        let directory = TestDirectory::create("roundtrip");
        let path = directory.file("document.md");
        let original = b"\xef\xbb\xbf  first\r\nsecond  \r\n";
        must_ok(fs::write(&path, original));

        let loaded = must_ok(load_utf8_file_blocking(&path));
        assert_eq!(
            loaded.document().materialize_text(),
            "  first\r\nsecond  \r\n"
        );
        assert_eq!(loaded.document().metadata().bom(), Utf8Bom::Present);
        assert_eq!(loaded.document().preferred_line_ending(), LineEnding::CrLf);
        let snapshot = loaded.document().snapshot();
        let outcome = must_ok(save_snapshot_atomic_blocking(
            &path,
            &snapshot,
            SavePrecondition::Unmodified(loaded.file_revision()),
        ));

        assert!(outcome.replaced_existing());
        assert_eq!(outcome.file_revision(), loaded.file_revision());
        assert_eq!(read(&path), original);
        assert_no_temporary_files(&directory.path);
    }

    #[test]
    fn load_preserves_lf_cr_and_in_text_bom_without_normalization() {
        let directory = TestDirectory::create("preserve");
        let path = directory.file("mixed.md");
        let original = "a\n b\rc\u{feff}  ".as_bytes();
        must_ok(fs::write(&path, original));

        let loaded = must_ok(load_utf8_file_blocking(&path));

        assert_eq!(loaded.document().materialize_text().as_bytes(), original);
        assert_eq!(loaded.document().metadata().bom(), Utf8Bom::Absent);
        assert_eq!(loaded.document().preferred_line_ending(), LineEnding::Lf);
    }

    #[test]
    fn invalid_utf8_reports_absolute_disk_offset_and_future_extension() {
        let directory = TestDirectory::create("invalid-utf8");
        let path = directory.file("invalid.md");
        must_ok(fs::write(&path, [0xef, 0xbb, 0xbf, b'a', 0xff]));

        let error = match load_utf8_file_blocking(&path) {
            Ok(_) => panic!("invalid UTF-8 unexpectedly loaded"),
            Err(error) => error,
        };
        match &error {
            FileIoError::InvalidUtf8 {
                valid_up_to,
                error_len,
                ..
            } => {
                assert_eq!(*valid_up_to, 4);
                assert_eq!(*error_len, Some(1));
            }
            other => panic!("unexpected error: {other:?}"),
        }
        assert!(error.to_string().contains("future encoding extension"));
    }

    #[test]
    fn oversized_sparse_file_is_rejected_before_reading_or_allocating_payload() {
        let directory = TestDirectory::create("oversized");
        let path = directory.file("oversized.md");
        let file = must_ok(fs::File::create(&path));
        must_ok(file.set_len(MAX_UTF8_FILE_BYTES + 1));
        drop(file);

        assert!(matches!(
            load_utf8_file_blocking(&path),
            Err(FileIoError::FileTooLarge { max_bytes, .. })
                if max_bytes == MAX_UTF8_FILE_BYTES
        ));
    }

    #[test]
    fn save_limit_counts_bom_and_rejects_before_disk_mutation() {
        let path = Path::new("/tmp/limit-check.md");
        let maximum = must_ok(usize::try_from(MAX_UTF8_FILE_BYTES));
        assert_eq!(
            must_ok(validate_snapshot_physical_length(
                path,
                maximum,
                Utf8Bom::Absent,
            )),
            MAX_UTF8_FILE_BYTES
        );
        assert_eq!(
            must_ok(validate_snapshot_physical_length(
                path,
                maximum - 3,
                Utf8Bom::Present,
            )),
            MAX_UTF8_FILE_BYTES
        );
        assert!(matches!(
            validate_snapshot_physical_length(path, maximum + 1, Utf8Bom::Absent),
            Err(FileIoError::FileTooLarge { actual_bytes, .. })
                if actual_bytes == MAX_UTF8_FILE_BYTES + 1
        ));

        let directory = TestDirectory::create("oversized-save");
        let target = directory.file("document.md");
        must_ok(fs::write(&target, b"original"));
        let metadata = DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Present, LineEnding::Lf);
        let text = "x".repeat(maximum - 2);
        let snapshot = DocumentBuffer::from_text_with_metadata(&text, metadata).snapshot();

        assert!(matches!(
            save_snapshot_atomic_blocking(&target, &snapshot, SavePrecondition::Any),
            Err(FileIoError::FileTooLarge { actual_bytes, .. })
                if actual_bytes == MAX_UTF8_FILE_BYTES + 1
        ));
        assert_eq!(read(&target), b"original");
        assert_no_temporary_files(&directory.path);
    }

    #[test]
    fn file_revision_hashes_exact_bytes() {
        let directory = TestDirectory::create("revision");
        let plain = directory.file("plain.md");
        let bom = directory.file("bom.md");
        must_ok(fs::write(&plain, b"abc"));
        must_ok(fs::write(&bom, b"\xef\xbb\xbfabc"));

        let plain_revision = must_ok(read_file_revision_blocking(&plain));
        let bom_revision = must_ok(read_file_revision_blocking(&bom));

        assert_eq!(plain_revision.byte_len(), 3);
        assert_eq!(bom_revision.byte_len(), 6);
        assert_ne!(plain_revision.content_hash(), bom_revision.content_hash());
        assert_eq!(
            plain_revision.content_hash().to_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(plain_revision.content_hash().as_bytes().len(), 32);
        assert_eq!(
            FileContentHash::from_bytes(*plain_revision.content_hash().as_bytes()),
            plain_revision.content_hash()
        );
    }

    #[test]
    fn capped_revision_hash_rejects_growth_on_the_same_open_handle() {
        let directory = TestDirectory::create("revision-cap-open-handle");
        let path = directory.file("growing.md");
        must_ok(fs::write(&path, b"tiny"));
        let opened = must_ok(open_regular_file_blocking(&path));
        let mut writer = must_ok(fs::OpenOptions::new().append(true).open(&path));
        must_ok(writer.write_all(b"-grew-beyond-cap"));
        must_ok(writer.flush());
        drop(writer);

        assert!(matches!(
            read_opened_file_revision_capped_blocking(opened, &path, 4),
            Err(FileIoError::FileTooLarge {
                actual_bytes,
                max_bytes: 4,
                ..
            }) if actual_bytes > 4
        ));
    }

    #[test]
    fn public_capped_revision_hash_rejects_oversized_sparse_file() {
        let directory = TestDirectory::create("revision-cap-sparse");
        let path = directory.file("oversized.md");
        let file = must_ok(fs::File::create(&path));
        must_ok(file.set_len(9));
        drop(file);

        assert!(matches!(
            read_file_revision_capped_blocking(&path, 8),
            Err(FileIoError::FileTooLarge {
                actual_bytes: 9,
                max_bytes: 8,
                ..
            })
        ));
    }

    #[test]
    fn precondition_conflict_after_write_preserves_external_content_and_cleans_temp() {
        let directory = TestDirectory::create("conflict");
        let path = directory.file("document.md");
        must_ok(fs::write(&path, b"original"));
        let revision = must_ok(read_file_revision_blocking(&path));
        let external_path = path.clone();

        let result = write_file_atomic_blocking(
            &path,
            SavePrecondition::Unmodified(revision),
            move |writer| {
                writer.write_all(b"ours")?;
                fs::write(&external_path, b"external")
            },
        );

        match result {
            Err(FileIoError::PreconditionFailed {
                expected: SavePrecondition::Unmodified(expected),
                actual: Some(actual),
                ..
            }) => {
                assert_eq!(expected, revision);
                assert_eq!(actual.byte_len(), 8);
                assert_ne!(actual, expected);
            }
            other => panic!("unexpected result: {other:?}"),
        }
        assert_eq!(read(&path), b"external");
        assert_no_temporary_files(&directory.path);
    }

    #[test]
    fn writer_failure_preserves_original_and_cleans_temp() {
        let directory = TestDirectory::create("write-failure");
        let path = directory.file("document.md");
        must_ok(fs::write(&path, b"original"));

        let result = write_file_atomic_blocking(&path, SavePrecondition::Any, |writer| {
            writer.write_all(b"partial")?;
            Err(io::Error::other("injected writer failure"))
        });

        assert!(matches!(result, Err(FileIoError::Io { .. })));
        assert_eq!(read(&path), b"original");
        assert_no_temporary_files(&directory.path);
    }

    #[cfg(unix)]
    #[test]
    fn atomic_save_preserves_existing_unix_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TestDirectory::create("permissions");
        let path = directory.file("document.md");
        must_ok(fs::write(&path, b"old"));
        must_ok(fs::set_permissions(
            &path,
            fs::Permissions::from_mode(0o640),
        ));
        let buffer = DocumentBuffer::from_text("new");

        must_ok(save_snapshot_atomic_blocking(
            &path,
            &buffer.snapshot(),
            SavePrecondition::Any,
        ));

        let mode = must_ok(fs::metadata(&path)).permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_link_targets_are_rejected() {
        use std::os::unix::fs::symlink;

        let directory = TestDirectory::create("symlink");
        let real = directory.file("real.md");
        let link = directory.file("link.md");
        must_ok(fs::write(&real, b"real"));
        must_ok(symlink(&real, &link));

        assert!(matches!(
            load_utf8_file_blocking(&link),
            Err(FileIoError::SymbolicLinkTarget { .. })
        ));
        assert!(matches!(
            save_snapshot_atomic_blocking(
                &link,
                &DocumentBuffer::from_text("new").snapshot(),
                SavePrecondition::Any,
            ),
            Err(FileIoError::SymbolicLinkTarget { .. })
        ));
        assert_eq!(read(&real), b"real");
    }

    #[test]
    fn transient_composition_snapshot_is_rejected_before_disk_mutation() {
        let directory = TestDirectory::create("transient-snapshot");
        let path = directory.file("document.md");
        must_ok(fs::write(&path, b"original"));
        let mut buffer = DocumentBuffer::from_text("abc");
        let caret = Selection::collapsed(TextAnchor::after(Utf8Offset::new(1)));
        let update = TransientEdit::new(
            TextEdit::new(SourceSpan::empty_at(Utf8Offset::new(1)), "中"),
            Selection::collapsed(TextAnchor::after(Utf8Offset::new(4))),
            buffer.revision(),
        );
        must_ok(buffer.begin_composition(update, caret));
        let snapshot = buffer.snapshot();

        assert!(matches!(
            save_snapshot_atomic_blocking(&path, &snapshot, SavePrecondition::Any),
            Err(FileIoError::TransientSnapshot { revision })
                if revision == snapshot.revision()
        ));
        assert_eq!(read(&path), b"original");
        assert_no_temporary_files(&directory.path);
    }

    #[test]
    fn line_ending_detection_uses_majority_then_first_occurrence() {
        assert_eq!(detect_preferred_line_ending(b"no endings"), LineEnding::Lf);
        assert_eq!(
            detect_preferred_line_ending(b"a\r\nb\r\nc\n"),
            LineEnding::CrLf
        );
        assert_eq!(detect_preferred_line_ending(b"a\rb\nc"), LineEnding::Cr);
        assert_eq!(detect_preferred_line_ending(b"a\nb\rc"), LineEnding::Lf);
        assert_eq!(detect_preferred_line_ending(b"a\r\nb\nc"), LineEnding::CrLf);
    }

    #[test]
    fn missing_precondition_does_not_overwrite_existing_file() {
        let directory = TestDirectory::create("missing-precondition");
        let path = directory.file("document.md");
        must_ok(fs::write(&path, b"existing"));

        let result = save_snapshot_atomic_blocking(
            &path,
            &DocumentBuffer::from_text("replacement").snapshot(),
            SavePrecondition::Missing,
        );

        match result {
            Err(FileIoError::PreconditionFailed {
                expected: SavePrecondition::Missing,
                actual: Some(actual),
                ..
            }) => assert_eq!(actual.byte_len(), 8),
            other => panic!("unexpected result: {other:?}"),
        }
        assert_eq!(read(&path), b"existing");
        assert_no_temporary_files(&directory.path);
    }

    #[test]
    fn ten_megabyte_snapshot_saves_loads_and_hashes_exact_bytes() {
        const TEN_MIB: usize = 10 * 1024 * 1024;

        let directory = TestDirectory::create("ten-mib");
        let path = directory.file("large.md");
        let mut text = "x".repeat(TEN_MIB - 2);
        text.push_str("\r\n");
        let document = DocumentBuffer::from_text(&text);

        let saved = must_ok(save_snapshot_atomic_blocking(
            &path,
            &document.snapshot(),
            SavePrecondition::Missing,
        ));
        let loaded = must_ok(load_utf8_file_blocking(&path));

        assert_eq!(saved.file_revision(), loaded.file_revision());
        assert_eq!(loaded.file_revision().byte_len(), TEN_MIB as u64);
        assert_eq!(loaded.document().len_bytes(), TEN_MIB);
        assert_eq!(loaded.document().preferred_line_ending(), LineEnding::CrLf);
        assert_eq!(loaded.document().materialize_text(), text);
        assert_no_temporary_files(&directory.path);
    }

    #[test]
    fn directory_targets_are_rejected_as_non_regular() {
        let directory = TestDirectory::create("non-regular");
        let target = directory.file("folder.md");
        must_ok(fs::create_dir(&target));

        assert!(matches!(
            load_utf8_file_blocking(&target),
            Err(FileIoError::NonRegularTarget { .. })
        ));
        assert!(matches!(
            save_snapshot_atomic_blocking(
                &target,
                &DocumentBuffer::from_text("replacement").snapshot(),
                SavePrecondition::Any,
            ),
            Err(FileIoError::NonRegularTarget { .. })
        ));
    }
}
