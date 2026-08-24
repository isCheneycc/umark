//! Versioned, checksummed recovery records for committed document snapshots.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use sha2::{Digest, Sha256};

use crate::buffer::{DocumentBuffer, DocumentRevision, DocumentSnapshot};
use crate::encoding::{DocumentMetadata, TextEncoding, Utf8Bom};
use crate::file_io::{
    FileContentHash, FileIoError, FileRevision, SavePrecondition, read_regular_file_bytes_blocking,
    remove_regular_file_and_sync_parent_blocking, write_file_atomic_blocking,
};
use crate::line_ending::LineEnding;
use crate::transaction::TransactionError;

const RECOVERY_MAGIC: &[u8; 8] = b"UMARKREC";
const RECOVERY_VERSION: u16 = 1;
const RECOVERY_SUFFIX: &str = ".umark-recovery";
const CHECKSUM_BYTES: usize = 32;
const FLAG_SOURCE_PATH: u8 = 1 << 0;
const FLAG_SOURCE_REVISION: u8 = 1 << 1;
const KNOWN_FLAGS: u8 = FLAG_SOURCE_PATH | FLAG_SOURCE_REVISION;
const MAX_SOURCE_PATH_BYTES: usize = 1_048_576;
/// Maximum UTF-8 payload accepted by Recovery version 1.
///
/// The 64 MiB limit bounds the complete-record read and Rope construction
/// while retaining substantial headroom over Umark's 10 MiB v0.1 fixture.
pub const MAX_RECOVERY_PAYLOAD_BYTES: u64 = 64 * 1024 * 1024;
const MAX_RECORD_BYTES: u64 = MAX_RECOVERY_PAYLOAD_BYTES + MAX_SOURCE_PATH_BYTES as u64 + 256;
const RECOVERY_PROBE_ATTEMPTS: u64 = 64;
const RECOVERY_PROBE_PAYLOAD: &[u8] = b"umark-recovery-storage-probe-v1\n";
static RECOVERY_PROBE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
const VERSION_OFFSET: usize = RECOVERY_MAGIC.len();
#[cfg(test)]
const IDENTIFIER_OFFSET: usize = VERSION_OFFSET + size_of::<u16>();
#[cfg(test)]
const FLAGS_OFFSET: usize = IDENTIFIER_OFFSET + 32;
#[cfg(test)]
const ENCODING_OFFSET: usize = FLAGS_OFFSET + 1;
#[cfg(test)]
const BOM_OFFSET: usize = ENCODING_OFFSET + 1;
#[cfg(test)]
const LINE_ENDING_OFFSET: usize = BOM_OFFSET + 1;
#[cfg(test)]
const FIXED_HEADER_BYTES: usize = LINE_ENDING_OFFSET + 1 + size_of::<u64>();

/// A stable, path-safe identifier for one recovery slot.
///
/// The identifier is a SHA-256 digest rendered as exactly 64 lowercase hex
/// characters. Recovery filenames are derived solely from this digest, never
/// from caller text or a source path, so keys containing separators cannot
/// traverse outside a [`RecoveryStore`].
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RecoveryId([u8; 32]);

impl RecoveryId {
    /// Derives an identifier from an application-owned stable key.
    ///
    /// The key is domain-separated before hashing. It may contain arbitrary
    /// bytes; none of those bytes are copied into a filename.
    #[must_use]
    pub fn from_stable_key(key: &[u8]) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"umark-recovery-id-v1\0key\0");
        hasher.update(key);
        Self(hasher.finalize().into())
    }

    /// Derives an identifier from the exact macOS/Unix bytes of an absolute
    /// source path.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::InvalidSourcePath`] for an empty, relative,
    /// parent-traversing, current-directory, or NUL-containing path.
    pub fn from_source_path(path: &Path) -> Result<Self, RecoveryError> {
        let bytes = validated_source_path_bytes(path)?;
        let mut hasher = Sha256::new();
        hasher.update(b"umark-recovery-id-v1\0source-path\0");
        hasher.update(bytes.as_ref());
        Ok(Self(hasher.finalize().into()))
    }

    /// Parses the canonical 64-character lowercase hexadecimal form.
    ///
    /// # Errors
    ///
    /// Returns [`RecoveryError::InvalidRecoveryId`] when the value has the
    /// wrong length or contains a non-lowercase-hex character.
    pub fn from_hex(value: &str) -> Result<Self, RecoveryError> {
        if value.len() != 64 {
            return Err(RecoveryError::InvalidRecoveryId {
                value: value.to_owned(),
                reason: "identifier must contain exactly 64 hexadecimal characters",
            });
        }

        let mut bytes = [0u8; 32];
        for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
            let high =
                decode_lower_hex(pair[0]).ok_or_else(|| RecoveryError::InvalidRecoveryId {
                    value: value.to_owned(),
                    reason: "identifier must use lowercase hexadecimal",
                })?;
            let low =
                decode_lower_hex(pair[1]).ok_or_else(|| RecoveryError::InvalidRecoveryId {
                    value: value.to_owned(),
                    reason: "identifier must use lowercase hexadecimal",
                })?;
            bytes[index] = (high << 4) | low;
        }
        Ok(Self(bytes))
    }

    /// Returns the raw SHA-256 identifier bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Returns the canonical lowercase hexadecimal identifier.
    #[must_use]
    pub fn to_hex(self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";

        let mut hex = String::with_capacity(64);
        for byte in self.0 {
            hex.push(char::from(HEX[usize::from(byte >> 4)]));
            hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        hex
    }

    fn filename(self) -> String {
        let mut filename = self.to_hex();
        filename.push_str(RECOVERY_SUFFIX);
        filename
    }
}

impl fmt::Display for RecoveryId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

/// Exact physical identity of one atomically written Recovery record.
///
/// Callers retain this candidate and supply it when cleaning a slot after a
/// successful normal save. A newer Recovery write produces a different value
/// and therefore cannot be removed by an older save completion.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct RecoveryRevision(FileRevision);

impl RecoveryRevision {
    const fn new(file_revision: FileRevision) -> Self {
        Self(file_revision)
    }

    /// Returns the exact record-file revision.
    #[must_use]
    pub const fn file_revision(self) -> FileRevision {
        self.0
    }
}

/// Expected state of one Recovery slot before an atomic replacement.
///
/// UI/session coordinators use this stricter contract so a newly launched
/// session cannot overwrite an unreviewed crash record that happens to occupy
/// the same identifier. The unconditional [`RecoveryStore::write_blocking`]
/// primitive remains available to format tooling and deliberate migrations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryWritePrecondition {
    /// Require the Recovery slot not to exist.
    Missing,
    /// Require the slot to contain the exact previously accepted record.
    Unmodified(RecoveryRevision),
}

impl RecoveryWritePrecondition {
    const fn as_save_precondition(self) -> SavePrecondition {
        match self {
            Self::Missing => SavePrecondition::Missing,
            Self::Unmodified(revision) => SavePrecondition::Unmodified(revision.file_revision()),
        }
    }
}

/// Result of a revision-guarded Recovery cleanup request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryRemovalOutcome {
    /// No record existed for the slot.
    Missing,
    /// The exact expected record was removed and the directory synchronized.
    Removed,
    /// A newer or otherwise different record occupies the slot and was kept.
    Superseded {
        /// The current record identity that prevented removal.
        current: RecoveryRevision,
    },
}

/// Canonical Recovery identifiers plus per-entry diagnostics from a tolerant
/// directory scan.
///
/// A failure to open or validate the store root remains a top-level error. A
/// malformed recovery-like child is retained as a diagnostic so one damaged
/// item cannot hide valid siblings during launch recovery.
#[derive(Debug)]
pub struct RecoveryListing {
    ids: Vec<RecoveryId>,
    diagnostics: Vec<RecoveryError>,
}

impl RecoveryListing {
    /// Returns canonical identifiers in deterministic order.
    #[must_use]
    pub fn ids(&self) -> &[RecoveryId] {
        &self.ids
    }

    /// Returns entry-local validation and I/O failures.
    #[must_use]
    pub fn diagnostics(&self) -> &[RecoveryError] {
        &self.diagnostics
    }

    /// Splits the listing into owned identifiers and diagnostics.
    #[must_use]
    pub fn into_parts(self) -> (Vec<RecoveryId>, Vec<RecoveryError>) {
        (self.ids, self.diagnostics)
    }
}

/// A decoded recovery record that has not been applied to a live document.
///
/// Reading recovery never overwrites the original source file, deletes the
/// record, acknowledges a file revision, changes a save point, or mutates
/// Undo/Redo. The caller must inspect this value and explicitly choose how to
/// present or save recovered content.
pub struct RecoveredDocument {
    id: RecoveryId,
    record_revision: RecoveryRevision,
    captured_revision: DocumentRevision,
    source_revision: Option<FileRevision>,
    source_path: Option<PathBuf>,
    document: DocumentBuffer,
    text_cache: OnceLock<String>,
}

impl fmt::Debug for RecoveredDocument {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RecoveredDocument")
            .field("id", &self.id)
            .field("record_revision", &self.record_revision)
            .field("metadata", &self.document.metadata())
            .field("captured_revision", &self.captured_revision)
            .field("source_revision", &self.source_revision)
            .field("source_path", &self.source_path)
            .field("text_len_bytes", &self.document.len_bytes())
            .finish_non_exhaustive()
    }
}

impl RecoveredDocument {
    /// Returns the recovery slot identifier.
    #[must_use]
    pub const fn id(&self) -> RecoveryId {
        self.id
    }

    /// Returns the exact physical identity of the decoded Recovery record.
    #[must_use]
    pub const fn record_revision(&self) -> RecoveryRevision {
        self.record_revision
    }

    /// Returns metadata captured with the committed snapshot.
    #[must_use]
    pub const fn metadata(&self) -> DocumentMetadata {
        self.document.metadata()
    }

    /// Returns the `DocumentRevision` captured by the record.
    ///
    /// This is diagnostic provenance. A newly materialized live buffer begins
    /// its own revision sequence rather than impersonating an older process's
    /// revision.
    #[must_use]
    pub const fn captured_revision(&self) -> DocumentRevision {
        self.captured_revision
    }

    /// Returns the source file revision observed when recovery was written.
    #[must_use]
    pub const fn source_revision(&self) -> Option<FileRevision> {
        self.source_revision
    }

    /// Returns the original absolute macOS/Unix path, when recorded.
    ///
    /// The path is informational and is never opened automatically.
    #[must_use]
    pub fn source_path(&self) -> Option<&Path> {
        self.source_path.as_deref()
    }

    /// Returns the recovered UTF-8 byte length without materializing text.
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.document.len_bytes()
    }

    /// Iterates over recovered text chunks without materializing the document.
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.document.chunks()
    }

    /// Borrows a contiguous recovered UTF-8 string without a BOM prefix.
    ///
    /// The first call is O(n) and allocates a complete `String`; subsequent
    /// calls reuse that cache. Large-candidate UI should prefer [`Self::chunks`]
    /// or [`Self::len_bytes`] and materialize only on a background worker.
    #[must_use]
    pub fn text(&self) -> &str {
        self.text_cache
            .get_or_init(|| self.document.materialize_text())
    }

    /// Moves the already decoded, Rope-backed candidate into a live document.
    ///
    /// This operation does not overwrite the source path, remove the recovery
    /// record, mark a save point, acknowledge a source revision, or add Undo
    /// entries. The new document starts at revision zero with no Undo entries,
    /// but receives a fresh unsaved content identity so `is_dirty()` is true.
    /// Callers must keep recovery provenance and route any later save through
    /// the normal conflict-checked file lifecycle.
    ///
    /// Recovery decoding already performed the O(n) Rope construction on the
    /// blocking read path. This conversion drops any optional contiguous text
    /// cache and moves the same buffer without copying the full document.
    #[must_use]
    pub fn into_document(self) -> DocumentBuffer {
        let Self {
            document,
            text_cache,
            ..
        } = self;
        drop(text_cache);
        document
    }
}

/// A directory containing versioned Umark recovery records.
///
/// All methods are synchronous and blocking. Applications must execute them
/// on a background I/O worker and never on the GPUI/UI thread.
#[derive(Clone, Debug)]
pub struct RecoveryStore {
    root: PathBuf,
    operation_lock: Arc<Mutex<()>>,
}

impl PartialEq for RecoveryStore {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root
    }
}

impl Eq for RecoveryStore {}

impl RecoveryStore {
    /// Creates a store handle without touching the filesystem.
    ///
    /// Workspace should create one handle per root and distribute clones. Its
    /// clones share the lock that serializes write and conditional-cleanup
    /// operations. Independently constructed handles and other processes do
    /// not share that lock.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            operation_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Returns the configured store directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the fixed path for `id` beneath this store.
    #[must_use]
    pub fn path_for(&self, id: RecoveryId) -> PathBuf {
        self.root.join(id.filename())
    }

    /// Verifies that the store can provide the durability guarantees required
    /// before real-file editing is enabled.
    ///
    /// The probe creates or validates the real (non-symlink) directory, then
    /// performs a same-directory atomic write, file flush and sync, rename,
    /// removal, and directory sync. Its reserved filename is not a Recovery
    /// record and is removed before success is reported. Callers must execute
    /// this blocking operation on a background worker.
    ///
    /// # Errors
    ///
    /// Returns an explicit validation, write, durability, or cleanup error. A
    /// failed probe must never be treated as evidence that Recovery is usable.
    pub fn probe_writable_blocking(&self) -> Result<(), RecoveryError> {
        let _operation = self.lock_operations()?;
        self.ensure_root_for_write()?;

        for _ in 0..RECOVERY_PROBE_ATTEMPTS {
            let sequence = next_recovery_probe_sequence()?;
            let target = self.root.join(format!(
                ".umark-recovery-probe-{}-{sequence}",
                std::process::id()
            ));
            let write_result =
                write_file_atomic_blocking(&target, SavePrecondition::Missing, |writer| {
                    writer.write_all(RECOVERY_PROBE_PAYLOAD)
                });

            match write_result {
                Ok(_) => return finish_recovery_probe(&target, None),
                Err(error @ FileIoError::CommittedButDirectorySyncFailed { .. }) => {
                    return finish_recovery_probe(&target, Some(error));
                }
                Err(FileIoError::PreconditionFailed {
                    expected: SavePrecondition::Missing,
                    actual: Some(_),
                    ..
                }) => {
                    // A stale probe from an abruptly terminated older process
                    // is not ours to delete. Use another collision-resistant
                    // name and leave the foreign entry observable on disk.
                }
                Err(error) => return Err(RecoveryError::FileIo(error)),
            }
        }

        Err(RecoveryError::ProbeNameExhausted {
            root: self.root.clone(),
            attempts: RECOVERY_PROBE_ATTEMPTS,
        })
    }

    /// Atomically writes a version-1 recovery record from an immutable
    /// committed document snapshot.
    ///
    /// The caller should obtain `snapshot` from
    /// [`DocumentBuffer::committed_snapshot`](crate::buffer::DocumentBuffer::committed_snapshot),
    /// and this boundary also rejects any general snapshot that carries
    /// transient marked-text provenance. Writing recovery does not mark the
    /// document saved, acknowledge the optional source revision, or touch
    /// Undo/Redo.
    ///
    /// The record is written to a same-directory temporary file, flushed,
    /// synced, renamed to `<64-lowercase-hex>.umark-recovery`, and followed by
    /// a parent-directory sync through the shared file-I/O primitive.
    /// Payloads larger than [`MAX_RECOVERY_PAYLOAD_BYTES`] are rejected before
    /// store creation or any other filesystem action.
    ///
    /// This method blocks and must run off the UI thread.
    ///
    /// # Errors
    ///
    /// Returns a validation, size, filesystem, atomic-write, or durability
    /// error. No error is silently treated as success.
    pub fn write_blocking(
        &self,
        id: RecoveryId,
        snapshot: &DocumentSnapshot,
        source_path: Option<&Path>,
        source_revision: Option<FileRevision>,
    ) -> Result<RecoveryRevision, RecoveryError> {
        self.write_with_precondition_blocking(
            id,
            snapshot,
            source_path,
            source_revision,
            SavePrecondition::Any,
        )
    }

    /// Atomically writes only when the Recovery slot is missing or unchanged.
    ///
    /// This is the normal coordinator-facing write boundary. A session with no
    /// accepted record must use [`RecoveryWritePrecondition::Missing`]; a
    /// session replacing its own accepted record must supply that exact
    /// [`RecoveryRevision`]. An unreviewed crash record or a write from another
    /// process observed by the final precondition check therefore fails before
    /// rename instead of being overwritten. Cross-process compare-and-rename
    /// is not atomic; callers must not treat this as a multi-process lock.
    ///
    /// This method blocks and must run off the UI thread.
    ///
    /// # Errors
    ///
    /// Returns the same validation and durability errors as
    /// [`Self::write_blocking`], including an explicit file-I/O precondition
    /// failure when the slot is occupied by different bytes.
    pub fn write_if_current_blocking(
        &self,
        id: RecoveryId,
        snapshot: &DocumentSnapshot,
        source_path: Option<&Path>,
        source_revision: Option<FileRevision>,
        precondition: RecoveryWritePrecondition,
    ) -> Result<RecoveryRevision, RecoveryError> {
        self.write_with_precondition_blocking(
            id,
            snapshot,
            source_path,
            source_revision,
            precondition.as_save_precondition(),
        )
    }

    fn write_with_precondition_blocking(
        &self,
        id: RecoveryId,
        snapshot: &DocumentSnapshot,
        source_path: Option<&Path>,
        source_revision: Option<FileRevision>,
        precondition: SavePrecondition,
    ) -> Result<RecoveryRevision, RecoveryError> {
        if !snapshot.contains_only_committed_text() {
            return Err(RecoveryError::TransientSnapshot {
                revision: snapshot.revision(),
            });
        }

        let source_path_bytes = source_path.map(validated_source_path_bytes).transpose()?;
        validate_record_lengths(snapshot.len_bytes(), source_path_bytes.as_deref())?;
        let _operation = self.lock_operations()?;
        self.ensure_root_for_write()?;
        let target = self.path_for(id);

        match write_file_atomic_blocking(&target, precondition, |writer| {
            write_record(
                writer,
                id,
                snapshot,
                source_path_bytes.as_deref(),
                source_revision,
            )
        }) {
            Ok(outcome) => Ok(RecoveryRevision::new(outcome.file_revision())),
            Err(FileIoError::CommittedButDirectorySyncFailed {
                path,
                file_revision,
                source,
            }) => Err(RecoveryError::CommittedButDirectorySyncFailed {
                path,
                revision: RecoveryRevision::new(file_revision),
                source,
            }),
            Err(error) => Err(RecoveryError::FileIo(error)),
        }
    }

    /// Reads and fully validates one recovery record without applying it.
    ///
    /// This method blocks and must run off the UI thread. It never overwrites
    /// a source file or removes the recovery record.
    ///
    /// # Errors
    ///
    /// Rejects missing/non-regular records, bad magic or version, unknown
    /// flags/enums, unreasonable lengths, truncation, trailing bytes, checksum
    /// mismatch, invalid UTF-8, invalid source paths, and I/O races.
    pub fn read_blocking(&self, id: RecoveryId) -> Result<RecoveredDocument, RecoveryError> {
        let _operation = self.lock_operations()?;
        if !self.root_exists()? {
            return Err(RecoveryError::NotFound { id });
        }
        let path = self.path_for(id);
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Err(RecoveryError::NotFound { id });
            }
            Err(source) => {
                return Err(RecoveryError::Io {
                    operation: "inspect recovery record",
                    path,
                    source,
                });
            }
        }

        let (bytes, file_revision) = read_regular_file_bytes_blocking(&path, MAX_RECORD_BYTES)?;
        decode_record_with_revision(id, &bytes, RecoveryRevision::new(file_revision))
    }

    /// Removes one unchanged recovery record and synchronizes its directory.
    ///
    /// The `expected` revision must be the value returned by the Recovery write
    /// associated with the completed normal save. Missing records are
    /// idempotent; a different current revision is retained and reported as
    /// superseded. This prevents an older background save from deleting newer
    /// unsaved Recovery content when operations share this store or a clone.
    /// Independently constructed handles and other processes are outside the
    /// in-process compare/unlink lock. This method blocks and must run off the
    /// UI thread.
    ///
    /// # Errors
    ///
    /// Rejects symlinks and non-regular entries. A deletion whose parent sync
    /// fails is reported as a durability error rather than hidden.
    pub fn remove_if_current_blocking(
        &self,
        id: RecoveryId,
        expected: RecoveryRevision,
    ) -> Result<RecoveryRemovalOutcome, RecoveryError> {
        let _operation = self.lock_operations()?;
        if !self.root_exists()? {
            return Ok(RecoveryRemovalOutcome::Missing);
        }
        let path = self.path_for(id);
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(source) if source.kind() == io::ErrorKind::NotFound => {
                return Ok(RecoveryRemovalOutcome::Missing);
            }
            Err(source) => {
                return Err(RecoveryError::Io {
                    operation: "inspect recovery record before cleanup",
                    path,
                    source,
                });
            }
        }
        let current = RecoveryRevision::new(crate::file_io::read_file_revision_blocking(&path)?);
        if current != expected {
            return Ok(RecoveryRemovalOutcome::Superseded { current });
        }
        if remove_regular_file_and_sync_parent_blocking(&path)? {
            Ok(RecoveryRemovalOutcome::Removed)
        } else {
            Ok(RecoveryRemovalOutcome::Missing)
        }
    }

    /// Lists canonical recovery identifiers in deterministic order.
    ///
    /// Unrelated files are ignored. An entry ending in `.umark-recovery` must
    /// have the exact canonical filename and be a regular file; malformed or
    /// unsafe recovery-like entries are returned as errors. This method blocks
    /// and must run off the UI thread.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid store root, malformed recovery
    /// filename, non-regular recovery entry, or directory I/O failure.
    pub fn list_blocking(&self) -> Result<Vec<RecoveryId>, RecoveryError> {
        let listing = self.list_tolerant_blocking()?;
        let (ids, diagnostics) = listing.into_parts();
        match diagnostics.into_iter().next() {
            Some(error) => Err(error),
            None => Ok(ids),
        }
    }

    /// Lists valid Recovery identifiers while retaining damaged siblings as
    /// diagnostics.
    ///
    /// Unrelated files are ignored. Malformed recovery-like names, non-regular
    /// entries, and child inspection failures are returned in the listing and
    /// do not prevent other canonical identifiers from being discovered. A
    /// missing store yields an empty listing without creating it.
    ///
    /// This method blocks and must run off the UI thread.
    ///
    /// # Errors
    ///
    /// Returns an error only when the store root itself cannot be validated or
    /// opened.
    pub fn list_tolerant_blocking(&self) -> Result<RecoveryListing, RecoveryError> {
        let _operation = self.lock_operations()?;
        if !self.root_exists()? {
            return Ok(RecoveryListing {
                ids: Vec::new(),
                diagnostics: Vec::new(),
            });
        }

        let entries = fs::read_dir(&self.root).map_err(|source| RecoveryError::Io {
            operation: "list recovery store",
            path: self.root.clone(),
            source,
        })?;
        let mut ids = Vec::new();
        let mut diagnostics = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(source) => {
                    diagnostics.push(RecoveryError::Io {
                        operation: "read recovery directory entry",
                        path: self.root.clone(),
                        source,
                    });
                    continue;
                }
            };
            let name = entry.file_name();
            let raw_name = os_str_bytes(&name);
            if !raw_name.as_ref().ends_with(RECOVERY_SUFFIX.as_bytes()) {
                continue;
            }
            let Some(prefix_length) = raw_name.len().checked_sub(RECOVERY_SUFFIX.len()) else {
                diagnostics.push(RecoveryError::LengthOverflow {
                    field: "recovery filename",
                });
                continue;
            };
            let prefix = match std::str::from_utf8(&raw_name[..prefix_length]) {
                Ok(prefix) => prefix,
                Err(_) => {
                    diagnostics.push(RecoveryError::InvalidRecoveryFilename { name });
                    continue;
                }
            };
            let id = match RecoveryId::from_hex(prefix) {
                Ok(id) => id,
                Err(_) => {
                    diagnostics.push(RecoveryError::InvalidRecoveryFilename { name });
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(source) => {
                    diagnostics.push(RecoveryError::Io {
                        operation: "inspect recovery directory entry",
                        path: entry.path(),
                        source,
                    });
                    continue;
                }
            };
            if !file_type.is_file() || file_type.is_symlink() {
                diagnostics.push(RecoveryError::NonRegularEntry { path: entry.path() });
                continue;
            }
            ids.push(id);
        }
        ids.sort_unstable();
        Ok(RecoveryListing { ids, diagnostics })
    }

    fn ensure_root_for_write(&self) -> Result<(), RecoveryError> {
        if self.root.as_os_str().is_empty() {
            return Err(RecoveryError::InvalidStoreRoot {
                path: self.root.clone(),
                reason: "store root must not be empty",
            });
        }
        fs::create_dir_all(&self.root).map_err(|source| RecoveryError::Io {
            operation: "create recovery store",
            path: self.root.clone(),
            source,
        })?;
        self.validate_existing_root()
    }

    fn root_exists(&self) -> Result<bool, RecoveryError> {
        if self.root.as_os_str().is_empty() {
            return Err(RecoveryError::InvalidStoreRoot {
                path: self.root.clone(),
                reason: "store root must not be empty",
            });
        }
        match fs::symlink_metadata(&self.root) {
            Ok(_) => {
                self.validate_existing_root()?;
                Ok(true)
            }
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(source) => Err(RecoveryError::Io {
                operation: "inspect recovery store",
                path: self.root.clone(),
                source,
            }),
        }
    }

    fn validate_existing_root(&self) -> Result<(), RecoveryError> {
        let metadata = fs::symlink_metadata(&self.root).map_err(|source| RecoveryError::Io {
            operation: "inspect recovery store",
            path: self.root.clone(),
            source,
        })?;
        let file_type = metadata.file_type();
        if file_type.is_symlink() || !file_type.is_dir() {
            return Err(RecoveryError::InvalidStoreRoot {
                path: self.root.clone(),
                reason: "store root must be a real directory, not a symlink or file",
            });
        }
        Ok(())
    }

    fn lock_operations(&self) -> Result<MutexGuard<'_, ()>, RecoveryError> {
        self.operation_lock
            .lock()
            .map_err(|_| RecoveryError::OperationLockPoisoned {
                root: self.root.clone(),
            })
    }
}

fn next_recovery_probe_sequence() -> Result<u64, RecoveryError> {
    RECOVERY_PROBE_SEQUENCE
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .map_err(|_| RecoveryError::ProbeSequenceExhausted)
}

fn finish_recovery_probe(
    target: &Path,
    operation_error: Option<FileIoError>,
) -> Result<(), RecoveryError> {
    let cleanup_result = remove_regular_file_and_sync_parent_blocking(target);
    match (operation_error, cleanup_result) {
        (None, Ok(true)) => Ok(()),
        (None, Ok(false)) => Err(RecoveryError::Io {
            operation: "remove recovery storage probe",
            path: target.to_path_buf(),
            source: io::Error::new(
                io::ErrorKind::NotFound,
                "atomic recovery storage probe disappeared before guarded cleanup",
            ),
        }),
        (None, Err(cleanup)) => Err(RecoveryError::FileIo(cleanup)),
        (Some(operation), Ok(_)) => Err(RecoveryError::FileIo(operation)),
        (Some(operation), Err(cleanup)) => Err(RecoveryError::ProbeOperationAndCleanupFailed {
            path: target.to_path_buf(),
            operation: Box::new(operation),
            cleanup: Box::new(cleanup),
        }),
    }
}

/// A validation, corruption, I/O, or durability failure in recovery storage.
#[derive(Debug, thiserror::Error)]
pub enum RecoveryError {
    /// The snapshot includes transient input-method marked text.
    #[error(
        "snapshot revision {revision:?} contains transient input-method text and cannot be written to recovery"
    )]
    TransientSnapshot {
        /// The rejected snapshot revision.
        revision: DocumentRevision,
    },

    /// A panic poisoned the in-process store operation lock.
    #[error("recovery store operation lock is poisoned for {root:?}")]
    OperationLockPoisoned {
        /// The affected store root.
        root: PathBuf,
    },

    /// The checked sequence used for unique probe names was exhausted.
    #[error("recovery storage probe sequence is exhausted")]
    ProbeSequenceExhausted,

    /// Every reserved probe filename collided with an existing entry.
    #[error(
        "could not reserve a recovery storage probe beneath {root:?} after {attempts} attempts"
    )]
    ProbeNameExhausted {
        /// Configured Recovery store root.
        root: PathBuf,
        /// Number of unique names attempted.
        attempts: u64,
    },

    /// The durability probe failed and its committed probe file could not be
    /// cleaned up safely.
    #[error(
        "recovery storage probe at {path:?} failed ({operation}); cleanup also failed ({cleanup})"
    )]
    ProbeOperationAndCleanupFailed {
        /// Probe path that may still be present.
        path: PathBuf,
        /// Original atomic-write or durability failure.
        operation: Box<FileIoError>,
        /// Guarded cleanup failure.
        cleanup: Box<FileIoError>,
    },

    /// The configured store root is empty, a symlink, or not a directory.
    #[error("invalid recovery store root {path:?}: {reason}")]
    InvalidStoreRoot {
        /// The rejected root.
        path: PathBuf,
        /// The invariant that failed.
        reason: &'static str,
    },

    /// A source path cannot be safely retained as recovery metadata.
    #[error("invalid recovery source path {path:?}: {reason}")]
    InvalidSourcePath {
        /// The rejected source path.
        path: PathBuf,
        /// The invariant that failed.
        reason: &'static str,
    },

    /// A hexadecimal recovery identifier is not canonical.
    #[error("invalid recovery identifier {value:?}: {reason}")]
    InvalidRecoveryId {
        /// The rejected text.
        value: String,
        /// The invariant that failed.
        reason: &'static str,
    },

    /// The record belongs to a different fixed recovery filename.
    #[error("recovery record identifier {found} does not match requested identifier {expected}")]
    IdentifierMismatch {
        /// The identifier derived from the requested filename.
        expected: RecoveryId,
        /// The identifier authenticated inside the record.
        found: RecoveryId,
    },

    /// A recovery-like directory entry does not have the fixed filename form.
    #[error("invalid recovery filename {name:?}")]
    InvalidRecoveryFilename {
        /// The malformed filename.
        name: OsString,
    },

    /// A recovery-like entry is a symlink, directory, or another special file.
    #[error("recovery entry is not a regular file: {path:?}")]
    NonRegularEntry {
        /// The rejected entry.
        path: PathBuf,
    },

    /// No record exists for the requested identifier.
    #[error("recovery record {id} was not found")]
    NotFound {
        /// The missing identifier.
        id: RecoveryId,
    },

    /// A source path exceeds the explicit recovery format limit.
    #[error("recovery source path has {actual} bytes; maximum is {maximum}")]
    SourcePathTooLong {
        /// The supplied raw path length.
        actual: usize,
        /// The accepted maximum.
        maximum: usize,
    },

    /// A payload exceeds the explicit recovery format limit.
    #[error("recovery payload has {actual} bytes; maximum is {maximum}")]
    PayloadTooLarge {
        /// The supplied payload length.
        actual: u64,
        /// The accepted maximum.
        maximum: u64,
    },

    /// Checked size arithmetic overflowed.
    #[error("recovery {field} length overflowed")]
    LengthOverflow {
        /// The field whose size could not be represented.
        field: &'static str,
    },

    /// The record does not begin with the Umark recovery magic.
    #[error("recovery record has invalid magic")]
    BadMagic,

    /// The record version is not supported by this reader.
    #[error("unsupported recovery version {found}; supported version is {supported}")]
    UnsupportedVersion {
        /// The record's version.
        found: u16,
        /// The current supported version.
        supported: u16,
    },

    /// Unknown feature bits would make the remaining record ambiguous.
    #[error("recovery record contains unknown flags 0x{found:02x}")]
    InvalidFlags {
        /// The full flag byte.
        found: u8,
    },

    /// A metadata discriminant is not defined by version 1.
    #[error("recovery {field} has unknown enum value {found}")]
    InvalidEnum {
        /// The metadata field.
        field: &'static str,
        /// The unknown wire value.
        found: u8,
    },

    /// The byte stream ended before a declared field was complete.
    #[error(
        "recovery record is truncated in {field}: needed {needed} bytes, only {remaining} remain"
    )]
    Truncated {
        /// The field being decoded.
        field: &'static str,
        /// Bytes required for that field.
        needed: usize,
        /// Bytes still available.
        remaining: usize,
    },

    /// Bytes remain after the checksum, so the record is not canonical.
    #[error("recovery record contains {count} trailing bytes")]
    TrailingData {
        /// The unexpected byte count.
        count: usize,
    },

    /// The SHA-256 digest does not authenticate the encoded record.
    #[error("recovery record checksum does not match its contents")]
    ChecksumMismatch,

    /// The payload is not valid UTF-8.
    #[error("recovery payload is not valid UTF-8: {source}")]
    InvalidUtf8 {
        /// The UTF-8 decoder error.
        #[source]
        source: std::str::Utf8Error,
    },

    /// A decoded candidate could not establish its unsaved document identity.
    #[error("failed to construct recovered document state: {source}")]
    DocumentState {
        /// The document-state failure.
        #[source]
        source: TransactionError,
    },

    /// The Recovery record was atomically renamed into place, but syncing its
    /// parent directory failed. The exact committed identity is retained so a
    /// later guarded cleanup cannot target an obsolete record.
    #[error(
        "recovery record committed at {path:?} as {revision:?}, but syncing its parent directory failed; durability is uncertain: {source}"
    )]
    CommittedButDirectorySyncFailed {
        /// Recovery path whose new bytes are already visible.
        path: PathBuf,
        /// Exact physical identity of the visible record.
        revision: RecoveryRevision,
        /// Parent-directory sync failure.
        #[source]
        source: io::Error,
    },

    /// A direct store-directory operation failed.
    #[error("failed to {operation} at {path:?}: {source}")]
    Io {
        /// The operation being attempted.
        operation: &'static str,
        /// The affected path.
        path: PathBuf,
        /// The operating-system error.
        #[source]
        source: io::Error,
    },

    /// The shared safe file-I/O layer rejected an operation.
    #[error(transparent)]
    FileIo(#[from] FileIoError),
}

fn write_record(
    writer: &mut dyn Write,
    id: RecoveryId,
    snapshot: &DocumentSnapshot,
    source_path: Option<&[u8]>,
    source_revision: Option<FileRevision>,
) -> io::Result<()> {
    let mut hasher = Sha256::new();
    let flags = (u8::from(source_path.is_some()) * FLAG_SOURCE_PATH)
        | (u8::from(source_revision.is_some()) * FLAG_SOURCE_REVISION);
    write_hashed(writer, &mut hasher, RECOVERY_MAGIC)?;
    write_hashed(writer, &mut hasher, &RECOVERY_VERSION.to_le_bytes())?;
    write_hashed(writer, &mut hasher, id.as_bytes())?;
    write_hashed(writer, &mut hasher, &[flags])?;

    let metadata = snapshot.metadata();
    let encoding = match metadata.encoding() {
        TextEncoding::Utf8 => 0,
    };
    let bom = match metadata.bom() {
        Utf8Bom::Absent => 0,
        Utf8Bom::Present => 1,
    };
    let line_ending = match metadata.preferred_line_ending() {
        LineEnding::Lf => 0,
        LineEnding::CrLf => 1,
        LineEnding::Cr => 2,
    };
    write_hashed(writer, &mut hasher, &[encoding, bom, line_ending])?;
    write_hashed(
        writer,
        &mut hasher,
        &snapshot.revision().get().to_le_bytes(),
    )?;

    if let Some(revision) = source_revision {
        write_hashed(writer, &mut hasher, revision.content_hash().as_bytes())?;
        write_hashed(writer, &mut hasher, &revision.byte_len().to_le_bytes())?;
    }
    if let Some(path) = source_path {
        let length = u32::try_from(path.len()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "recovery source path is too long",
            )
        })?;
        write_hashed(writer, &mut hasher, &length.to_le_bytes())?;
        write_hashed(writer, &mut hasher, path)?;
    }

    let payload_length = u64::try_from(snapshot.len_bytes()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "recovery payload length overflow",
        )
    })?;
    write_hashed(writer, &mut hasher, &payload_length.to_le_bytes())?;
    for chunk in snapshot.chunks() {
        write_hashed(writer, &mut hasher, chunk.as_bytes())?;
    }
    let checksum = hasher.finalize();
    writer.write_all(&checksum)
}

fn write_hashed(writer: &mut dyn Write, hasher: &mut Sha256, bytes: &[u8]) -> io::Result<()> {
    writer.write_all(bytes)?;
    hasher.update(bytes);
    Ok(())
}

fn validate_record_lengths(
    payload_length: usize,
    source_path: Option<&[u8]>,
) -> Result<(), RecoveryError> {
    let payload_length = u64::try_from(payload_length)
        .map_err(|_| RecoveryError::LengthOverflow { field: "payload" })?;
    if payload_length > MAX_RECOVERY_PAYLOAD_BYTES {
        return Err(RecoveryError::PayloadTooLarge {
            actual: payload_length,
            maximum: MAX_RECOVERY_PAYLOAD_BYTES,
        });
    }
    if let Some(path) = source_path
        && path.len() > MAX_SOURCE_PATH_BYTES
    {
        return Err(RecoveryError::SourcePathTooLong {
            actual: path.len(),
            maximum: MAX_SOURCE_PATH_BYTES,
        });
    }
    Ok(())
}

#[cfg(test)]
fn decode_record(id: RecoveryId, bytes: &[u8]) -> Result<RecoveredDocument, RecoveryError> {
    let byte_len = u64::try_from(bytes.len())
        .map_err(|_| RecoveryError::LengthOverflow { field: "record" })?;
    let file_revision = FileRevision::new(
        FileContentHash::from_bytes(Sha256::digest(bytes).into()),
        byte_len,
    );
    decode_record_with_revision(id, bytes, RecoveryRevision::new(file_revision))
}

fn decode_record_with_revision(
    id: RecoveryId,
    bytes: &[u8],
    record_revision: RecoveryRevision,
) -> Result<RecoveredDocument, RecoveryError> {
    let mut decoder = Decoder::new(bytes);
    if decoder.take(RECOVERY_MAGIC.len(), "magic")? != RECOVERY_MAGIC {
        return Err(RecoveryError::BadMagic);
    }
    let version = decoder.read_u16("version")?;
    if version != RECOVERY_VERSION {
        return Err(RecoveryError::UnsupportedVersion {
            found: version,
            supported: RECOVERY_VERSION,
        });
    }
    let encoded_id = decoder.take(32, "recovery identifier")?;
    let mut encoded_id_bytes = [0u8; 32];
    encoded_id_bytes.copy_from_slice(encoded_id);
    let encoded_id = RecoveryId(encoded_id_bytes);
    if encoded_id != id {
        return Err(RecoveryError::IdentifierMismatch {
            expected: id,
            found: encoded_id,
        });
    }
    let flags = decoder.read_u8("flags")?;
    if flags & !KNOWN_FLAGS != 0 {
        return Err(RecoveryError::InvalidFlags { found: flags });
    }
    let encoding = match decoder.read_u8("encoding")? {
        0 => TextEncoding::Utf8,
        found => {
            return Err(RecoveryError::InvalidEnum {
                field: "encoding",
                found,
            });
        }
    };
    let bom = match decoder.read_u8("BOM")? {
        0 => Utf8Bom::Absent,
        1 => Utf8Bom::Present,
        found => {
            return Err(RecoveryError::InvalidEnum {
                field: "BOM",
                found,
            });
        }
    };
    let line_ending = match decoder.read_u8("line ending")? {
        0 => LineEnding::Lf,
        1 => LineEnding::CrLf,
        2 => LineEnding::Cr,
        found => {
            return Err(RecoveryError::InvalidEnum {
                field: "line ending",
                found,
            });
        }
    };
    let captured_revision = DocumentRevision::from_raw(decoder.read_u64("document revision")?);

    let source_revision = if flags & FLAG_SOURCE_REVISION != 0 {
        let hash = decoder.take(32, "source content hash")?;
        let mut hash_bytes = [0u8; 32];
        hash_bytes.copy_from_slice(hash);
        let byte_len = decoder.read_u64("source byte length")?;
        Some(FileRevision::new(
            FileContentHash::from_bytes(hash_bytes),
            byte_len,
        ))
    } else {
        None
    };

    let source_path = if flags & FLAG_SOURCE_PATH != 0 {
        let path_length = decoder.read_u32("source path length")?;
        let path_length =
            usize::try_from(path_length).map_err(|_| RecoveryError::LengthOverflow {
                field: "source path",
            })?;
        if path_length > MAX_SOURCE_PATH_BYTES {
            return Err(RecoveryError::SourcePathTooLong {
                actual: path_length,
                maximum: MAX_SOURCE_PATH_BYTES,
            });
        }
        let path_bytes = decoder.take(path_length, "source path")?;
        Some(path_from_bytes(path_bytes)?)
    } else {
        None
    };

    let payload_length = decoder.read_u64("payload length")?;
    if payload_length > MAX_RECOVERY_PAYLOAD_BYTES {
        return Err(RecoveryError::PayloadTooLarge {
            actual: payload_length,
            maximum: MAX_RECOVERY_PAYLOAD_BYTES,
        });
    }
    let payload_length = usize::try_from(payload_length)
        .map_err(|_| RecoveryError::LengthOverflow { field: "payload" })?;
    let payload = decoder.take(payload_length, "payload")?;
    let checksum_start = decoder.position();
    let expected_checksum = decoder.take(CHECKSUM_BYTES, "checksum")?;
    if decoder.remaining() != 0 {
        return Err(RecoveryError::TrailingData {
            count: decoder.remaining(),
        });
    }
    let actual_checksum = Sha256::digest(&bytes[..checksum_start]);
    if actual_checksum.as_slice() != expected_checksum {
        return Err(RecoveryError::ChecksumMismatch);
    }

    let text =
        std::str::from_utf8(payload).map_err(|source| RecoveryError::InvalidUtf8 { source })?;
    let metadata = DocumentMetadata::new(encoding, bom, line_ending);
    let document = DocumentBuffer::from_recovered_text_with_metadata(text, metadata)
        .map_err(|source| RecoveryError::DocumentState { source })?;
    Ok(RecoveredDocument {
        id,
        record_revision,
        captured_revision,
        source_revision,
        source_path,
        document,
        text_cache: OnceLock::new(),
    })
}

struct Decoder<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Decoder<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    const fn position(&self) -> usize {
        self.position
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.position)
    }

    fn take(&mut self, length: usize, field: &'static str) -> Result<&'a [u8], RecoveryError> {
        let remaining = self.remaining();
        if length > remaining {
            return Err(RecoveryError::Truncated {
                field,
                needed: length,
                remaining,
            });
        }
        let end = self
            .position
            .checked_add(length)
            .ok_or(RecoveryError::LengthOverflow { field })?;
        let value = &self.bytes[self.position..end];
        self.position = end;
        Ok(value)
    }

    fn read_u8(&mut self, field: &'static str) -> Result<u8, RecoveryError> {
        Ok(self.take(1, field)?[0])
    }

    fn read_u16(&mut self, field: &'static str) -> Result<u16, RecoveryError> {
        let mut bytes = [0u8; 2];
        let encoded = self.take(2, field)?;
        bytes.copy_from_slice(encoded);
        Ok(u16::from_le_bytes(bytes))
    }

    fn read_u32(&mut self, field: &'static str) -> Result<u32, RecoveryError> {
        let mut bytes = [0u8; 4];
        let encoded = self.take(4, field)?;
        bytes.copy_from_slice(encoded);
        Ok(u32::from_le_bytes(bytes))
    }

    fn read_u64(&mut self, field: &'static str) -> Result<u64, RecoveryError> {
        let mut bytes = [0u8; 8];
        let encoded = self.take(8, field)?;
        bytes.copy_from_slice(encoded);
        Ok(u64::from_le_bytes(bytes))
    }
}

fn decode_lower_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn validated_source_path_bytes(path: &Path) -> Result<Cow<'_, [u8]>, RecoveryError> {
    let bytes = os_str_bytes(path.as_os_str());
    validate_source_path(path, bytes.as_ref())?;
    Ok(bytes)
}

fn validate_source_path(path: &Path, bytes: &[u8]) -> Result<(), RecoveryError> {
    if bytes.is_empty() {
        return Err(RecoveryError::InvalidSourcePath {
            path: path.to_path_buf(),
            reason: "source path must not be empty",
        });
    }
    if bytes.contains(&0) {
        return Err(RecoveryError::InvalidSourcePath {
            path: path.to_path_buf(),
            reason: "source path must not contain NUL",
        });
    }
    if !path.is_absolute() {
        return Err(RecoveryError::InvalidSourcePath {
            path: path.to_path_buf(),
            reason: "source path must be absolute",
        });
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err(RecoveryError::InvalidSourcePath {
            path: path.to_path_buf(),
            reason: "source path must not contain parent or current-directory components",
        });
    }
    if bytes.len() > MAX_SOURCE_PATH_BYTES {
        return Err(RecoveryError::SourcePathTooLong {
            actual: bytes.len(),
            maximum: MAX_SOURCE_PATH_BYTES,
        });
    }
    Ok(())
}

#[cfg(unix)]
fn os_str_bytes(value: &OsStr) -> Cow<'_, [u8]> {
    use std::os::unix::ffi::OsStrExt as _;
    Cow::Borrowed(value.as_bytes())
}

#[cfg(not(unix))]
fn os_str_bytes(value: &OsStr) -> Cow<'_, [u8]> {
    Cow::Owned(value.to_string_lossy().into_owned().into_bytes())
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> Result<PathBuf, RecoveryError> {
    use std::os::unix::ffi::OsStringExt as _;
    let path = PathBuf::from(OsString::from_vec(bytes.to_vec()));
    validate_source_path(&path, bytes)?;
    Ok(path)
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> Result<PathBuf, RecoveryError> {
    let text =
        std::str::from_utf8(bytes).map_err(|source| RecoveryError::InvalidUtf8 { source })?;
    let path = PathBuf::from(text);
    validate_source_path(&path, bytes)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::buffer::DocumentBuffer;
    use crate::encoding::{DocumentMetadata, TextEncoding, Utf8Bom};
    use crate::file_io::{FileContentHash, FileRevision};
    use crate::line_ending::LineEnding;

    use super::*;

    static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn must_ok<T, E: fmt::Debug>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("expected success, got {error:?}"),
        }
    }

    fn test_store(name: &str) -> RecoveryStore {
        let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "umark-recovery-test-{}-{sequence}-{name}",
            std::process::id()
        ));
        if root.exists() {
            must_ok(fs::remove_dir_all(&root));
        }
        RecoveryStore::new(root)
    }

    fn cleanup(store: &RecoveryStore) {
        if store.root().exists() {
            must_ok(fs::remove_dir_all(store.root()));
        }
    }

    fn record_bytes(
        text: &str,
        metadata: DocumentMetadata,
        source_path: Option<&Path>,
        source_revision: Option<FileRevision>,
    ) -> Vec<u8> {
        let snapshot = DocumentBuffer::from_text_with_metadata(text, metadata).snapshot();
        let path_bytes = source_path.map(validated_source_path_bytes).transpose();
        let path_bytes = must_ok(path_bytes);
        let mut bytes = Vec::new();
        must_ok(write_record(
            &mut bytes,
            RecoveryId::from_stable_key(b"record-bytes"),
            &snapshot,
            path_bytes.as_deref(),
            source_revision,
        ));
        bytes
    }

    fn refresh_checksum(bytes: &mut [u8]) {
        let checksum_start = bytes.len() - CHECKSUM_BYTES;
        let checksum = Sha256::digest(&bytes[..checksum_start]);
        bytes[checksum_start..].copy_from_slice(&checksum);
    }

    #[test]
    fn recovery_roundtrip_preserves_metadata_text_revision_source_and_raw_path() {
        let store = test_store("roundtrip");
        let id = must_ok(RecoveryId::from_source_path(Path::new(
            "/tmp/Umark 文档.md",
        )));
        let metadata =
            DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Present, LineEnding::CrLf);
        let mut document =
            DocumentBuffer::from_text_with_metadata("first\r\n中文 😀\0tail", metadata);
        let selection = crate::Selection::collapsed(crate::TextAnchor::after(
            crate::Utf8Offset::new(document.len_bytes()),
        ));
        let edit = crate::EditTransaction::try_new(
            [crate::TextEdit::new(
                crate::SourceSpan::empty_at(crate::Utf8Offset::new(document.len_bytes())),
                "!",
            )],
            selection,
            crate::Selection::collapsed(crate::TextAnchor::after(crate::Utf8Offset::new(
                document.len_bytes() + 1,
            ))),
            crate::EditKind::Insert,
            document.revision(),
        );
        must_ok(document.apply_transaction(must_ok(edit)));
        let captured_revision = document.revision().get();
        let snapshot = must_ok(document.committed_snapshot());
        let source_revision = FileRevision::new(FileContentHash::from_bytes([7; 32]), 9_001);
        let source_path = Path::new("/tmp/Umark 文档.md");

        let written =
            must_ok(store.write_blocking(id, &snapshot, Some(source_path), Some(source_revision)));
        let recovered = must_ok(store.read_blocking(id));
        assert_eq!(recovered.id(), id);
        assert_eq!(recovered.record_revision(), written);
        assert_eq!(recovered.metadata(), metadata);
        assert_eq!(recovered.captured_revision().get(), captured_revision);
        assert_eq!(recovered.source_revision(), Some(source_revision));
        assert_eq!(recovered.source_path(), Some(source_path));
        assert_eq!(recovered.text(), "first\r\n中文 😀\0tail!");

        let restored = recovered.into_document();
        assert_eq!(restored.materialize_text(), "first\r\n中文 😀\0tail!");
        assert_eq!(restored.metadata(), metadata);
        assert_eq!(restored.revision(), crate::DocumentRevision::INITIAL);
        assert!(restored.is_dirty());
        assert!(!restored.can_undo());
        cleanup(&store);
    }

    #[test]
    fn transient_composition_snapshot_is_rejected_before_store_creation() {
        let store = test_store("transient-snapshot");
        let id = RecoveryId::from_stable_key(b"transient-snapshot");
        let mut document = DocumentBuffer::from_text("abc");
        let caret =
            crate::Selection::collapsed(crate::TextAnchor::after(crate::Utf8Offset::new(1)));
        let update = crate::TransientEdit::new(
            crate::TextEdit::new(crate::SourceSpan::empty_at(crate::Utf8Offset::new(1)), "中"),
            crate::Selection::collapsed(crate::TextAnchor::after(crate::Utf8Offset::new(4))),
            document.revision(),
        );
        must_ok(document.begin_composition(update, caret));
        let snapshot = document.snapshot();

        assert!(matches!(
            store.write_blocking(id, &snapshot, None, None),
            Err(RecoveryError::TransientSnapshot { revision })
                if revision == snapshot.revision()
        ));
        assert!(!store.root().exists());
    }

    #[test]
    fn decoder_rejects_magic_version_flags_enums_truncation_and_trailing_bytes() {
        let metadata = DocumentMetadata::default();
        let id = RecoveryId::from_stable_key(b"record-bytes");
        let original = record_bytes("abc", metadata, None, None);

        let renamed_id = RecoveryId::from_stable_key(b"renamed-slot");
        assert!(matches!(
            decode_record(renamed_id, &original),
            Err(RecoveryError::IdentifierMismatch {
                expected,
                found
            }) if expected == renamed_id && found == id
        ));

        let mut bad_magic = original.clone();
        bad_magic[0] ^= 0xff;
        assert!(matches!(
            decode_record(id, &bad_magic),
            Err(RecoveryError::BadMagic)
        ));

        let mut bad_version = original.clone();
        bad_version[VERSION_OFFSET..IDENTIFIER_OFFSET].copy_from_slice(&2u16.to_le_bytes());
        assert!(matches!(
            decode_record(id, &bad_version),
            Err(RecoveryError::UnsupportedVersion { found: 2, .. })
        ));

        let mut bad_flags = original.clone();
        bad_flags[FLAGS_OFFSET] = 0x80;
        assert!(matches!(
            decode_record(id, &bad_flags),
            Err(RecoveryError::InvalidFlags { found: 0x80 })
        ));

        for field_index in [ENCODING_OFFSET, BOM_OFFSET, LINE_ENDING_OFFSET] {
            let mut bad_enum = original.clone();
            bad_enum[field_index] = 0xff;
            assert!(matches!(
                decode_record(id, &bad_enum),
                Err(RecoveryError::InvalidEnum { found: 0xff, .. })
            ));
        }

        let truncated = &original[..original.len() - 1];
        assert!(matches!(
            decode_record(id, truncated),
            Err(RecoveryError::Truncated { .. })
        ));

        let mut trailing = original;
        trailing.push(0);
        assert!(matches!(
            decode_record(id, &trailing),
            Err(RecoveryError::TrailingData { count: 1 })
        ));
    }

    #[test]
    fn decoder_rejects_checksum_invalid_utf8_and_invalid_source_path() {
        let id = RecoveryId::from_stable_key(b"record-bytes");
        let mut checksum = record_bytes("payload", DocumentMetadata::default(), None, None);
        let payload_byte = checksum.len() - CHECKSUM_BYTES - 1;
        checksum[payload_byte] ^= 1;
        assert!(matches!(
            decode_record(id, &checksum),
            Err(RecoveryError::ChecksumMismatch)
        ));

        let mut invalid_utf8 = record_bytes("x", DocumentMetadata::default(), None, None);
        const NO_OPTIONAL_PAYLOAD_START: usize = FIXED_HEADER_BYTES + size_of::<u64>();
        invalid_utf8[NO_OPTIONAL_PAYLOAD_START] = 0xff;
        refresh_checksum(&mut invalid_utf8);
        assert!(matches!(
            decode_record(id, &invalid_utf8),
            Err(RecoveryError::InvalidUtf8 { .. })
        ));

        let mut invalid_path = record_bytes(
            "x",
            DocumentMetadata::default(),
            Some(Path::new("/tmp/source.md")),
            None,
        );
        const PATH_WITHOUT_REVISION_START: usize = FIXED_HEADER_BYTES + size_of::<u32>();
        invalid_path[PATH_WITHOUT_REVISION_START] = 0;
        refresh_checksum(&mut invalid_path);
        assert!(matches!(
            decode_record(id, &invalid_path),
            Err(RecoveryError::InvalidSourcePath { .. })
        ));
    }

    #[test]
    fn payload_and_source_path_limits_fail_before_large_allocation() {
        let maximum_payload = must_ok(usize::try_from(MAX_RECOVERY_PAYLOAD_BYTES));
        assert!(validate_record_lengths(maximum_payload, None).is_ok());
        assert!(matches!(
            validate_record_lengths(maximum_payload + 1, None),
            Err(RecoveryError::PayloadTooLarge { actual, maximum })
                if actual == MAX_RECOVERY_PAYLOAD_BYTES + 1
                    && maximum == MAX_RECOVERY_PAYLOAD_BYTES
        ));

        let oversized_path = vec![b'x'; MAX_SOURCE_PATH_BYTES + 1];
        assert!(matches!(
            validate_record_lengths(0, Some(&oversized_path)),
            Err(RecoveryError::SourcePathTooLong { actual, maximum })
                if actual == MAX_SOURCE_PATH_BYTES + 1 && maximum == MAX_SOURCE_PATH_BYTES
        ));

        let id = RecoveryId::from_stable_key(b"declared-over-limit");
        let mut record = record_bytes("x", DocumentMetadata::default(), None, None);
        let length_end = FIXED_HEADER_BYTES + size_of::<u64>();
        record[FIXED_HEADER_BYTES..length_end]
            .copy_from_slice(&(MAX_RECOVERY_PAYLOAD_BYTES + 1).to_le_bytes());
        assert!(matches!(
            decode_record(id, &record),
            Err(RecoveryError::IdentifierMismatch { .. })
        ));

        let matching_id = RecoveryId::from_stable_key(b"record-bytes");
        assert!(matches!(
            decode_record(matching_id, &record),
            Err(RecoveryError::PayloadTooLarge { actual, .. })
                if actual == MAX_RECOVERY_PAYLOAD_BYTES + 1
        ));
    }

    #[test]
    fn recovered_text_cache_is_lazy_and_reused() {
        let store = test_store("lazy-text");
        let id = RecoveryId::from_stable_key(b"lazy-text");
        let snapshot = DocumentBuffer::from_text("中文 😀").snapshot();
        let _ = must_ok(store.write_blocking(id, &snapshot, None, None));
        let recovered = must_ok(store.read_blocking(id));

        assert!(recovered.text_cache.get().is_none());
        assert_eq!(recovered.text(), "中文 😀");
        let first = recovered.text().as_ptr();
        let second = recovered.text().as_ptr();
        assert_eq!(first, second);
        assert!(recovered.text_cache.get().is_some());
        cleanup(&store);
    }

    #[test]
    fn ten_megabyte_recovery_roundtrip_moves_prebuilt_document_without_text_cache() {
        const TEN_MIB: usize = 10 * 1024 * 1024;

        let store = test_store("ten-mib");
        let id = RecoveryId::from_stable_key(b"ten-mib");
        let mut text = "x".repeat(TEN_MIB - 2);
        text.push_str("\r\n");
        let metadata =
            DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Present, LineEnding::CrLf);
        let snapshot = DocumentBuffer::from_text_with_metadata(&text, metadata).snapshot();

        let written = must_ok(store.write_blocking(id, &snapshot, None, None));
        let recovered = must_ok(store.read_blocking(id));
        assert_eq!(recovered.record_revision(), written);
        assert_eq!(recovered.len_bytes(), TEN_MIB);
        assert_eq!(recovered.chunks().map(str::len).sum::<usize>(), TEN_MIB);
        assert!(recovered.text_cache.get().is_none());

        let restored = recovered.into_document();
        assert_eq!(restored.materialize_text(), text);
        assert_eq!(restored.metadata(), metadata);
        assert_eq!(restored.revision(), DocumentRevision::INITIAL);
        assert!(restored.is_dirty());
        assert!(!restored.can_undo());
        assert!(!restored.can_redo());
        cleanup(&store);
    }

    #[test]
    fn recovery_ids_and_fixed_paths_prevent_traversal() {
        let store = RecoveryStore::new("/tmp/umark-recovery-id-test");
        let id = RecoveryId::from_stable_key(b"../../escape/../document");
        let hex = id.to_hex();
        assert_eq!(hex.len(), 64);
        assert!(
            hex.bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        );
        assert_eq!(must_ok(RecoveryId::from_hex(&hex)), id);
        let path = store.path_for(id);
        assert_eq!(path.parent(), Some(store.root()));
        assert_eq!(
            path.file_name().and_then(OsStr::to_str),
            Some(format!("{hex}{RECOVERY_SUFFIX}").as_str())
        );
        assert!(RecoveryId::from_hex("../../escape").is_err());
        assert!(RecoveryId::from_hex(&"A".repeat(64)).is_err());
        assert!(RecoveryId::from_source_path(Path::new("relative.md")).is_err());
        assert!(RecoveryId::from_source_path(Path::new("/tmp/../escape.md")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn source_paths_preserve_non_utf8_unix_bytes_and_reject_nul() {
        use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};

        let path = PathBuf::from(OsString::from_vec(b"/tmp/non-utf8-\xff.md".to_vec()));
        let bytes = must_ok(validated_source_path_bytes(&path));
        assert_eq!(bytes.as_ref(), path.as_os_str().as_bytes());
        let decoded = must_ok(path_from_bytes(bytes.as_ref()));
        assert_eq!(decoded, path);

        let nul = PathBuf::from(OsString::from_vec(b"/tmp/nul\0name.md".to_vec()));
        assert!(matches!(
            validated_source_path_bytes(&nul),
            Err(RecoveryError::InvalidSourcePath { .. })
        ));
    }

    #[test]
    fn list_is_sorted_and_rejects_malformed_recovery_like_entries() {
        let store = test_store("list");
        let snapshot = DocumentBuffer::from_text("x").snapshot();
        let first = RecoveryId::from_stable_key(b"first");
        let second = RecoveryId::from_stable_key(b"second");
        let _ = must_ok(store.write_blocking(second, &snapshot, None, None));
        let _ = must_ok(store.write_blocking(first, &snapshot, None, None));
        must_ok(fs::write(store.root().join("unrelated.txt"), b"ignored"));

        let mut expected = vec![first, second];
        expected.sort_unstable();
        assert_eq!(must_ok(store.list_blocking()), expected);

        must_ok(fs::write(
            store.root().join("invalid.umark-recovery"),
            b"invalid",
        ));
        assert!(matches!(
            store.list_blocking(),
            Err(RecoveryError::InvalidRecoveryFilename { .. })
        ));
        let tolerant = must_ok(store.list_tolerant_blocking());
        assert_eq!(tolerant.ids(), expected);
        assert_eq!(tolerant.diagnostics().len(), 1);
        assert!(matches!(
            tolerant.diagnostics().first(),
            Some(RecoveryError::InvalidRecoveryFilename { .. })
        ));
        cleanup(&store);
    }

    #[test]
    fn writable_probe_creates_a_real_store_and_leaves_no_probe_file() {
        let store = test_store("writable-probe");
        assert!(!store.root().exists());

        must_ok(store.probe_writable_blocking());

        let metadata = must_ok(fs::symlink_metadata(store.root()));
        assert!(metadata.is_dir());
        assert!(!metadata.file_type().is_symlink());
        let entries = must_ok(fs::read_dir(store.root()));
        let entries = must_ok(entries.collect::<Result<Vec<_>, _>>());
        assert!(entries.is_empty());
        cleanup(&store);
    }

    #[test]
    fn writable_probe_rejects_a_regular_file_as_the_store_root() {
        let store = test_store("probe-file-root");
        must_ok(fs::write(store.root(), b"not a directory"));

        assert!(matches!(
            store.probe_writable_blocking(),
            Err(RecoveryError::Io { .. }) | Err(RecoveryError::InvalidStoreRoot { .. })
        ));

        must_ok(fs::remove_file(store.root()));
    }

    #[cfg(unix)]
    #[test]
    fn writable_probe_rejects_a_symlink_store_root() {
        use std::os::unix::fs::symlink;

        let store = test_store("probe-symlink-root");
        let actual = store.root().with_extension("actual");
        must_ok(fs::create_dir_all(&actual));
        must_ok(symlink(&actual, store.root()));

        assert!(matches!(
            store.probe_writable_blocking(),
            Err(RecoveryError::InvalidStoreRoot { .. })
        ));

        must_ok(fs::remove_file(store.root()));
        must_ok(fs::remove_dir_all(actual));
    }

    #[test]
    fn guarded_remove_preserves_superseding_recovery_and_is_idempotent() {
        let store = test_store("remove-and-temp");
        let id = RecoveryId::from_stable_key(b"one-slot");
        let first = DocumentBuffer::from_text("first").snapshot();
        let second = DocumentBuffer::from_text("second").snapshot();
        let first_revision = must_ok(store.write_blocking(id, &first, None, None));
        let second_revision = must_ok(store.write_blocking(id, &second, None, None));

        let entries = fs::read_dir(store.root());
        let entries = must_ok(entries).collect::<Result<Vec<_>, _>>();
        let entries = must_ok(entries);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file_name(), OsString::from(id.filename()));
        let current = must_ok(store.read_blocking(id));
        assert_eq!(current.text(), "second");
        assert_eq!(current.record_revision(), second_revision);

        assert_eq!(
            must_ok(store.remove_if_current_blocking(id, first_revision)),
            RecoveryRemovalOutcome::Superseded {
                current: second_revision
            }
        );
        assert_eq!(must_ok(store.read_blocking(id)).text(), "second");
        assert_eq!(
            must_ok(store.remove_if_current_blocking(id, second_revision)),
            RecoveryRemovalOutcome::Removed
        );
        assert_eq!(
            must_ok(store.remove_if_current_blocking(id, second_revision)),
            RecoveryRemovalOutcome::Missing
        );
        assert!(must_ok(store.list_blocking()).is_empty());
        cleanup(&store);
    }

    #[test]
    fn conditional_write_never_overwrites_an_unowned_recovery_record() {
        let store = test_store("conditional-write");
        let id = RecoveryId::from_stable_key(b"conditional-write");
        let crash_snapshot = DocumentBuffer::from_text("older crash bytes").snapshot();
        let live_snapshot = DocumentBuffer::from_text("new live bytes").snapshot();
        let crash_revision = must_ok(store.write_if_current_blocking(
            id,
            &crash_snapshot,
            None,
            None,
            RecoveryWritePrecondition::Missing,
        ));

        assert!(matches!(
            store.write_if_current_blocking(
                id,
                &live_snapshot,
                None,
                None,
                RecoveryWritePrecondition::Missing,
            ),
            Err(RecoveryError::FileIo(FileIoError::PreconditionFailed {
                expected: SavePrecondition::Missing,
                actual: Some(actual),
                ..
            })) if actual == crash_revision.file_revision()
        ));
        assert_eq!(must_ok(store.read_blocking(id)).text(), "older crash bytes");

        let live_revision = must_ok(store.write_if_current_blocking(
            id,
            &live_snapshot,
            None,
            None,
            RecoveryWritePrecondition::Unmodified(crash_revision),
        ));
        assert_ne!(live_revision, crash_revision);
        assert_eq!(must_ok(store.read_blocking(id)).text(), "new live bytes");
        cleanup(&store);
    }

    #[test]
    fn missing_store_list_and_remove_are_non_mutating_and_empty() {
        let store = test_store("missing");
        let id = RecoveryId::from_stable_key(b"missing");
        let expected =
            RecoveryRevision::new(FileRevision::new(FileContentHash::from_bytes([0; 32]), 0));
        assert!(must_ok(store.list_blocking()).is_empty());
        assert_eq!(
            must_ok(store.remove_if_current_blocking(id, expected)),
            RecoveryRemovalOutcome::Missing
        );
        assert!(!store.root().exists());
        assert!(matches!(
            store.read_blocking(id),
            Err(RecoveryError::NotFound { .. })
        ));
    }
}
