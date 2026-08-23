//! Blocking, renderer-neutral application-state storage.
//!
//! JSON schemas belong to the UI/application model boundary. This module only
//! owns bounded bytes, generation ordering, crash-conscious replacement, and
//! corrupt-payload quarantine. Every filesystem function here blocks and must
//! run on a background worker.

use std::error::Error;
use std::ffi::OsString;
use std::fmt::{self, Display, Formatter};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum serialized application-state size accepted by the storage layer.
///
/// Application state contains paths and UI preferences, never document text.
/// Four MiB leaves ample room for bounded restore models while making corrupt
/// or hostile files incapable of requesting unbounded memory.
pub const MAX_APPLICATION_STATE_BYTES: usize = 4 * 1024 * 1024;

const TEMPORARY_FILE_ATTEMPTS: u64 = 128;
const CORRUPT_BACKUP_ATTEMPTS: u64 = 128;
static TEMPORARY_FILE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static CORRUPT_BACKUP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Monotonic identity assigned to one requested application-state write.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ApplicationStateGeneration(u64);

impl ApplicationStateGeneration {
    /// Returns the coordinator-local generation number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Result of executing a prepared application-state write.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ApplicationStateWriteOutcome {
    /// This generation durably replaced the state file.
    Committed {
        /// Generation that reached disk.
        generation: ApplicationStateGeneration,
        /// Final state-file path.
        path: PathBuf,
    },
    /// A newer request existed before this generation could commit.
    Stale {
        /// Rejected generation.
        generation: ApplicationStateGeneration,
        /// Latest generation known to the coordinator.
        latest: ApplicationStateGeneration,
    },
}

/// Observable failures from application-state storage.
#[derive(Debug)]
pub enum ApplicationStateStoreError {
    /// A destination does not have a usable file name or parent directory.
    InvalidStatePath {
        /// Rejected path.
        path: PathBuf,
    },
    /// Serialized or on-disk state exceeded the fixed safety bound.
    StateTooLarge {
        /// Affected state path.
        path: PathBuf,
        /// Actual byte count observed.
        actual_bytes: u64,
        /// Maximum accepted byte count.
        max_bytes: usize,
    },
    /// The monotonic write generation cannot advance without wrapping.
    GenerationExhausted {
        /// Last representable generation.
        current: ApplicationStateGeneration,
    },
    /// A symbolic-link state path was rejected.
    SymbolicLinkState {
        /// Rejected path.
        path: PathBuf,
    },
    /// An existing path was not a regular file.
    NonRegularState {
        /// Rejected path.
        path: PathBuf,
    },
    /// The state file changed while a bounded read was in progress.
    ChangedDuringRead {
        /// Unstable state path.
        path: PathBuf,
    },
    /// Every collision-resistant temporary name was occupied.
    TemporaryNameExhausted {
        /// Intended final state path.
        path: PathBuf,
        /// Number of create-new attempts.
        attempts: u64,
    },
    /// Every collision-resistant corrupt-backup name was occupied.
    CorruptBackupNameExhausted {
        /// Original corrupt state path.
        path: PathBuf,
        /// Number of create-new attempts.
        attempts: u64,
    },
    /// System time could not produce a stable backup timestamp.
    ClockBeforeUnixEpoch,
    /// A previous writer panic poisoned the single-writer lock.
    WriterLockPoisoned,
    /// A filesystem operation failed before a rename committed.
    Io {
        /// Stable operation description.
        operation: &'static str,
        /// Path involved in the operation.
        path: PathBuf,
        /// Operating-system error.
        source: io::Error,
    },
    /// A pre-rename failure was preserved and temporary cleanup also failed.
    CleanupAfterFailure {
        /// Intended final target.
        target: PathBuf,
        /// Temporary path that remained.
        temporary: PathBuf,
        /// Original operation failure.
        operation: Box<ApplicationStateStoreError>,
        /// Cleanup failure.
        cleanup: io::Error,
    },
    /// State bytes were renamed, but syncing their parent directory failed.
    CommittedButDirectorySyncFailed {
        /// State path that was already replaced.
        path: PathBuf,
        /// Generation whose bytes were committed.
        generation: ApplicationStateGeneration,
        /// Directory sync failure.
        source: io::Error,
    },
    /// A corrupt payload was moved, but syncing its parent directory failed.
    BackupCommittedButDirectorySyncFailed {
        /// Original state-file location.
        original: PathBuf,
        /// Backup that now contains the corrupt bytes.
        backup: PathBuf,
        /// Directory sync failure.
        source: io::Error,
    },
}

impl Display for ApplicationStateStoreError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidStatePath { path } => {
                write!(
                    formatter,
                    "application-state path is invalid: {}",
                    path.display()
                )
            }
            Self::StateTooLarge {
                path,
                actual_bytes,
                max_bytes,
            } => write!(
                formatter,
                "application state {} has {actual_bytes} bytes and exceeds the {max_bytes}-byte limit",
                path.display()
            ),
            Self::GenerationExhausted { current } => write!(
                formatter,
                "application-state write generation {} is exhausted",
                current.get()
            ),
            Self::SymbolicLinkState { path } => write!(
                formatter,
                "symbolic-link application-state paths are not accepted: {}",
                path.display()
            ),
            Self::NonRegularState { path } => write!(
                formatter,
                "application-state path is not a regular file: {}",
                path.display()
            ),
            Self::ChangedDuringRead { path } => write!(
                formatter,
                "application state changed while it was being read: {}",
                path.display()
            ),
            Self::TemporaryNameExhausted { path, attempts } => write!(
                formatter,
                "could not reserve a temporary state file for {} after {attempts} attempts",
                path.display()
            ),
            Self::CorruptBackupNameExhausted { path, attempts } => write!(
                formatter,
                "could not reserve a corrupt-state backup for {} after {attempts} attempts",
                path.display()
            ),
            Self::ClockBeforeUnixEpoch => {
                formatter.write_str("system clock is earlier than the Unix epoch")
            }
            Self::WriterLockPoisoned => {
                formatter.write_str("the application-state single-writer lock is poisoned")
            }
            Self::Io {
                operation,
                path,
                source,
            } => write!(
                formatter,
                "failed to {operation} at {}: {source}",
                path.display()
            ),
            Self::CleanupAfterFailure {
                target,
                temporary,
                operation,
                cleanup,
            } => write!(
                formatter,
                "application-state operation for {} failed ({operation}); cleanup of {} also failed: {cleanup}",
                target.display(),
                temporary.display()
            ),
            Self::CommittedButDirectorySyncFailed {
                path,
                generation,
                source,
            } => write!(
                formatter,
                "application-state generation {} committed to {}, but syncing its parent directory failed: {source}",
                generation.get(),
                path.display()
            ),
            Self::BackupCommittedButDirectorySyncFailed {
                original,
                backup,
                source,
            } => write!(
                formatter,
                "corrupt application state moved from {} to {}, but syncing its parent directory failed: {source}",
                original.display(),
                backup.display()
            ),
        }
    }
}

impl Error for ApplicationStateStoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. }
            | Self::CommittedButDirectorySyncFailed { source, .. }
            | Self::BackupCommittedButDirectorySyncFailed { source, .. } => Some(source),
            Self::CleanupAfterFailure { operation, .. } => Some(operation.as_ref()),
            _ => None,
        }
    }
}

#[derive(Debug)]
struct StateWriterShared {
    latest_requested: AtomicU64,
    single_writer: Mutex<()>,
}

/// Main-thread coordinator for generation-ordered background writes.
///
/// Preparing a job is non-blocking and performs no filesystem work. Jobs may
/// be sent to any blocking executor. A process-local single-writer lock plus a
/// final generation check ensure a late older job can never replace bytes
/// committed by a newer request.
#[derive(Debug)]
pub struct ApplicationStateWriteCoordinator {
    path: PathBuf,
    last_generation: u64,
    shared: Arc<StateWriterShared>,
}

impl ApplicationStateWriteCoordinator {
    /// Creates a coordinator for one stable application-state path.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            last_generation: 0,
            shared: Arc::new(StateWriterShared {
                latest_requested: AtomicU64::new(0),
                single_writer: Mutex::new(()),
            }),
        }
    }

    /// Returns the latest prepared generation, if any.
    #[must_use]
    pub fn latest_generation(&self) -> Option<ApplicationStateGeneration> {
        (self.last_generation != 0).then_some(ApplicationStateGeneration(self.last_generation))
    }

    /// Prepares bounded bytes for a background atomic write.
    pub fn prepare(
        &mut self,
        bytes: Vec<u8>,
    ) -> Result<ApplicationStateWriteJob, ApplicationStateStoreError> {
        if bytes.len() > MAX_APPLICATION_STATE_BYTES {
            return Err(ApplicationStateStoreError::StateTooLarge {
                path: self.path.clone(),
                actual_bytes: bytes.len() as u64,
                max_bytes: MAX_APPLICATION_STATE_BYTES,
            });
        }

        let generation = self.advance_generation()?;

        Ok(ApplicationStateWriteJob {
            path: self.path.clone(),
            bytes,
            generation,
            shared: Arc::clone(&self.shared),
        })
    }

    /// Invalidates every previously prepared job without scheduling stale
    /// bytes for disk.
    ///
    /// This is used when a newer structural state exists but cannot be
    /// serialized. Advancing the generation prevents an older debounce job
    /// from silently committing as if it represented that newer state.
    pub fn invalidate_pending(
        &mut self,
    ) -> Result<ApplicationStateGeneration, ApplicationStateStoreError> {
        self.advance_generation()
    }

    fn advance_generation(
        &mut self,
    ) -> Result<ApplicationStateGeneration, ApplicationStateStoreError> {
        let generation = self.last_generation.checked_add(1).ok_or(
            ApplicationStateStoreError::GenerationExhausted {
                current: ApplicationStateGeneration(self.last_generation),
            },
        )?;
        self.last_generation = generation;
        self.shared
            .latest_requested
            .store(generation, Ordering::Release);
        Ok(ApplicationStateGeneration(generation))
    }
}

/// Owned, sendable blocking write prepared by a coordinator.
#[derive(Debug)]
pub struct ApplicationStateWriteJob {
    path: PathBuf,
    bytes: Vec<u8>,
    generation: ApplicationStateGeneration,
    shared: Arc<StateWriterShared>,
}

impl ApplicationStateWriteJob {
    /// Returns this job's generation.
    #[must_use]
    pub const fn generation(&self) -> ApplicationStateGeneration {
        self.generation
    }

    /// Runs the atomic write on the caller's blocking thread.
    pub fn run(self) -> Result<ApplicationStateWriteOutcome, ApplicationStateStoreError> {
        let _writer_guard = self
            .shared
            .single_writer
            .lock()
            .map_err(|_| ApplicationStateStoreError::WriterLockPoisoned)?;

        if let Some(stale) = self.stale_outcome() {
            return Ok(stale);
        }

        write_state_job_locked(&self)
    }

    fn stale_outcome(&self) -> Option<ApplicationStateWriteOutcome> {
        let latest =
            ApplicationStateGeneration(self.shared.latest_requested.load(Ordering::Acquire));
        (latest != self.generation).then_some(ApplicationStateWriteOutcome::Stale {
            generation: self.generation,
            latest,
        })
    }
}

/// Reads a missing or regular application-state file into bounded bytes.
///
/// This function rejects symlinks and non-regular files. `Ok(None)` means the
/// state file does not exist and is the normal first-launch outcome.
pub fn read_application_state_bytes_blocking(
    path: &Path,
) -> Result<Option<Vec<u8>>, ApplicationStateStoreError> {
    let initial = match inspect_regular_state(path)? {
        Some(metadata) => metadata,
        None => return Ok(None),
    };
    ensure_bounded_metadata(path, &initial)?;

    let mut file =
        File::open(path).map_err(|source| io_failure("open application state", path, source))?;
    let opened = file
        .metadata()
        .map_err(|source| io_failure("inspect opened application state", path, source))?;
    if !opened.is_file() {
        return Err(ApplicationStateStoreError::NonRegularState {
            path: path.to_path_buf(),
        });
    }
    ensure_bounded_metadata(path, &opened)?;

    let initial_capacity = usize::try_from(opened.len()).map_err(|source| {
        io_failure(
            "reserve application-state bytes",
            path,
            io::Error::other(source),
        )
    })?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(initial_capacity)
        .map_err(|source| {
            io_failure(
                "reserve application-state bytes",
                path,
                io::Error::other(source),
            )
        })?;
    let read_limit = u64::try_from(MAX_APPLICATION_STATE_BYTES)
        .map_err(|source| io_failure("compute state read limit", path, io::Error::other(source)))?
        .saturating_add(1);
    (&mut file)
        .take(read_limit)
        .read_to_end(&mut bytes)
        .map_err(|source| io_failure("read application state", path, source))?;
    if bytes.len() > MAX_APPLICATION_STATE_BYTES {
        return Err(ApplicationStateStoreError::StateTooLarge {
            path: path.to_path_buf(),
            actual_bytes: bytes.len() as u64,
            max_bytes: MAX_APPLICATION_STATE_BYTES,
        });
    }

    let final_metadata = inspect_regular_state(path)?.ok_or_else(|| {
        ApplicationStateStoreError::ChangedDuringRead {
            path: path.to_path_buf(),
        }
    })?;
    let bytes_len = u64::try_from(bytes.len()).map_err(|source| {
        io_failure(
            "represent application-state byte length",
            path,
            io::Error::other(source),
        )
    })?;
    if initial.len() != opened.len()
        || opened.len() != final_metadata.len()
        || final_metadata.len() != bytes_len
    {
        return Err(ApplicationStateStoreError::ChangedDuringRead {
            path: path.to_path_buf(),
        });
    }

    Ok(Some(bytes))
}

/// Moves a corrupt or unsupported state payload aside for diagnosis.
///
/// The caller decides that bytes are corrupt (including an unknown schema
/// version) after parsing. This function preserves them beside `state.json`
/// under a collision-resistant `state.corrupt-<timestamp>-<pid>-<counter>.json`
/// name. A missing source returns `Ok(None)`.
pub fn backup_corrupt_application_state_blocking(
    path: &Path,
) -> Result<Option<PathBuf>, ApplicationStateStoreError> {
    if inspect_regular_state(path)?.is_none() {
        return Ok(None);
    }
    let parent = state_parent(path)?;
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ApplicationStateStoreError::ClockBeforeUnixEpoch)?;
    let timestamp = elapsed.as_millis();

    for _ in 0..CORRUPT_BACKUP_ATTEMPTS {
        let sequence = CORRUPT_BACKUP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let backup = corrupt_backup_path(path, parent, timestamp, sequence)?;
        let reservation = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&backup)
        {
            Ok(file) => file,
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(io_failure("reserve corrupt-state backup", &backup, source));
            }
        };
        drop(reservation);

        if let Err(operation) = inspect_regular_state(path).and_then(|metadata| {
            metadata
                .ok_or_else(|| ApplicationStateStoreError::ChangedDuringRead {
                    path: path.to_path_buf(),
                })
                .map(|_| ())
        }) {
            return cleanup_after_failure(path, &backup, operation);
        }

        if let Err(source) = fs::rename(path, &backup) {
            let operation = io_failure("move corrupt application state", path, source);
            return cleanup_after_failure(path, &backup, operation);
        }
        if let Err(source) = sync_directory(parent) {
            return Err(
                ApplicationStateStoreError::BackupCommittedButDirectorySyncFailed {
                    original: path.to_path_buf(),
                    backup,
                    source,
                },
            );
        }
        return Ok(Some(backup));
    }

    Err(ApplicationStateStoreError::CorruptBackupNameExhausted {
        path: path.to_path_buf(),
        attempts: CORRUPT_BACKUP_ATTEMPTS,
    })
}

fn write_state_job_locked(
    job: &ApplicationStateWriteJob,
) -> Result<ApplicationStateWriteOutcome, ApplicationStateStoreError> {
    let parent = state_parent(&job.path)?;
    fs::create_dir_all(parent)
        .map_err(|source| io_failure("create application-state directory", parent, source))?;
    inspect_regular_state(&job.path)?;

    let (temporary, mut file) = create_temporary_file(&job.path, parent)?;
    if let Err(source) = file.write_all(&job.bytes) {
        let operation = io_failure("write temporary application state", &temporary, source);
        return cleanup_after_failure(&job.path, &temporary, operation);
    }
    if let Err(source) = file.flush() {
        let operation = io_failure("flush temporary application state", &temporary, source);
        return cleanup_after_failure(&job.path, &temporary, operation);
    }
    if let Err(source) = file.sync_all() {
        let operation = io_failure("sync temporary application state", &temporary, source);
        return cleanup_after_failure(&job.path, &temporary, operation);
    }
    drop(file);

    if let Some(stale) = job.stale_outcome() {
        remove_temporary(&temporary)?;
        return Ok(stale);
    }
    if let Err(operation) = inspect_regular_state(&job.path).map(|_| ()) {
        return cleanup_after_failure(&job.path, &temporary, operation);
    }
    if let Some(stale) = job.stale_outcome() {
        remove_temporary(&temporary)?;
        return Ok(stale);
    }

    if let Err(source) = fs::rename(&temporary, &job.path) {
        let operation = io_failure("atomically replace application state", &job.path, source);
        return cleanup_after_failure(&job.path, &temporary, operation);
    }
    if let Err(source) = sync_directory(parent) {
        return Err(
            ApplicationStateStoreError::CommittedButDirectorySyncFailed {
                path: job.path.clone(),
                generation: job.generation,
                source,
            },
        );
    }

    Ok(ApplicationStateWriteOutcome::Committed {
        generation: job.generation,
        path: job.path.clone(),
    })
}

fn inspect_regular_state(path: &Path) -> Result<Option<Metadata>, ApplicationStateStoreError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(io_failure("inspect application state", path, source)),
    };
    if metadata.file_type().is_symlink() {
        Err(ApplicationStateStoreError::SymbolicLinkState {
            path: path.to_path_buf(),
        })
    } else if metadata.is_file() {
        Ok(Some(metadata))
    } else {
        Err(ApplicationStateStoreError::NonRegularState {
            path: path.to_path_buf(),
        })
    }
}

fn ensure_bounded_metadata(
    path: &Path,
    metadata: &Metadata,
) -> Result<(), ApplicationStateStoreError> {
    if metadata.len() > MAX_APPLICATION_STATE_BYTES as u64 {
        Err(ApplicationStateStoreError::StateTooLarge {
            path: path.to_path_buf(),
            actual_bytes: metadata.len(),
            max_bytes: MAX_APPLICATION_STATE_BYTES,
        })
    } else {
        Ok(())
    }
}

fn create_temporary_file(
    target: &Path,
    parent: &Path,
) -> Result<(PathBuf, File), ApplicationStateStoreError> {
    for _ in 0..TEMPORARY_FILE_ATTEMPTS {
        let sequence = TEMPORARY_FILE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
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
                    "create same-directory temporary state file",
                    &temporary,
                    source,
                ));
            }
        }
    }

    Err(ApplicationStateStoreError::TemporaryNameExhausted {
        path: target.to_path_buf(),
        attempts: TEMPORARY_FILE_ATTEMPTS,
    })
}

fn temporary_path(
    target: &Path,
    parent: &Path,
    sequence: u64,
) -> Result<PathBuf, ApplicationStateStoreError> {
    let file_name =
        target
            .file_name()
            .ok_or_else(|| ApplicationStateStoreError::InvalidStatePath {
                path: target.to_path_buf(),
            })?;
    let mut temporary_name = OsString::from(".");
    temporary_name.push(file_name);
    temporary_name.push(format!(
        ".umark-state-tmp-{}-{sequence}",
        std::process::id()
    ));
    Ok(parent.join(temporary_name))
}

fn corrupt_backup_path(
    target: &Path,
    parent: &Path,
    timestamp: u128,
    sequence: u64,
) -> Result<PathBuf, ApplicationStateStoreError> {
    let stem = target
        .file_stem()
        .ok_or_else(|| ApplicationStateStoreError::InvalidStatePath {
            path: target.to_path_buf(),
        })?;
    let mut backup_name = OsString::from(stem);
    backup_name.push(format!(
        ".corrupt-{timestamp}-{}-{sequence}",
        std::process::id()
    ));
    if let Some(extension) = target.extension() {
        backup_name.push(".");
        backup_name.push(extension);
    }
    Ok(parent.join(backup_name))
}

fn state_parent(path: &Path) -> Result<&Path, ApplicationStateStoreError> {
    if path.file_name().is_none() {
        return Err(ApplicationStateStoreError::InvalidStatePath {
            path: path.to_path_buf(),
        });
    }
    match path.parent() {
        Some(parent) if parent.as_os_str().is_empty() => Ok(Path::new(".")),
        Some(parent) => Ok(parent),
        None => Ok(Path::new(".")),
    }
}

fn remove_temporary(path: &Path) -> Result<(), ApplicationStateStoreError> {
    fs::remove_file(path)
        .map_err(|source| io_failure("remove stale temporary state file", path, source))
}

fn cleanup_after_failure<T>(
    target: &Path,
    temporary: &Path,
    operation: ApplicationStateStoreError,
) -> Result<T, ApplicationStateStoreError> {
    match fs::remove_file(temporary) {
        Ok(()) => Err(operation),
        Err(cleanup) if cleanup.kind() == io::ErrorKind::NotFound => Err(operation),
        Err(cleanup) => Err(ApplicationStateStoreError::CleanupAfterFailure {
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

fn io_failure(
    operation: &'static str,
    path: &Path,
    source: io::Error,
) -> ApplicationStateStoreError {
    ApplicationStateStoreError::Io {
        operation,
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        ApplicationStateStoreError, ApplicationStateWriteCoordinator, ApplicationStateWriteOutcome,
        MAX_APPLICATION_STATE_BYTES, backup_corrupt_application_state_blocking,
        read_application_state_bytes_blocking,
    };

    static TEST_DIRECTORY_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory {
        path: PathBuf,
    }

    impl TestDirectory {
        fn new(label: &str) -> std::io::Result<Self> {
            let sequence = TEST_DIRECTORY_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "umark-app-state-{label}-{}-{sequence}",
                std::process::id()
            ));
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            if let Err(error) = fs::remove_dir_all(&self.path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!(
                    "failed to remove application-state test directory {}: {error}",
                    self.path.display()
                );
            }
        }
    }

    #[test]
    fn atomic_bytes_roundtrip_and_leave_no_temporary_file() -> Result<(), Box<dyn std::error::Error>>
    {
        let directory = TestDirectory::new("roundtrip")?;
        let path = directory.path().join("nested").join("state.json");
        let bytes = br#"{"version":1,"shell":{"theme":"system"}}"#.to_vec();
        let mut coordinator = ApplicationStateWriteCoordinator::new(path.clone());

        let outcome = coordinator.prepare(bytes.clone())?.run()?;

        assert_eq!(
            outcome,
            ApplicationStateWriteOutcome::Committed {
                generation: coordinator
                    .latest_generation()
                    .ok_or("missing generation")?,
                path: path.clone(),
            }
        );
        assert_eq!(read_application_state_bytes_blocking(&path)?, Some(bytes));
        let entries = fs::read_dir(path.parent().ok_or("state parent missing")?)?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file_name(), std::ffi::OsStr::new("state.json"));
        Ok(())
    }

    #[test]
    fn late_old_generation_cannot_overwrite_new_bytes() -> Result<(), Box<dyn std::error::Error>> {
        let directory = TestDirectory::new("stale")?;
        let path = directory.path().join("state.json");
        let mut coordinator = ApplicationStateWriteCoordinator::new(path.clone());
        let old = coordinator.prepare(b"old".to_vec())?;
        let new = coordinator.prepare(b"new".to_vec())?;
        let old_generation = old.generation();
        let new_generation = new.generation();

        assert!(matches!(
            new.run()?,
            ApplicationStateWriteOutcome::Committed { generation, .. }
                if generation == new_generation
        ));
        assert_eq!(
            old.run()?,
            ApplicationStateWriteOutcome::Stale {
                generation: old_generation,
                latest: new_generation,
            }
        );
        assert_eq!(
            read_application_state_bytes_blocking(&path)?,
            Some(b"new".to_vec())
        );
        Ok(())
    }

    #[test]
    fn serialization_failure_invalidation_rejects_older_pending_bytes()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = TestDirectory::new("invalidate")?;
        let path = directory.path().join("state.json");
        let mut coordinator = ApplicationStateWriteCoordinator::new(path.clone());
        let pending = coordinator.prepare(b"older-valid-snapshot".to_vec())?;
        let pending_generation = pending.generation();
        let invalidation_generation = coordinator.invalidate_pending()?;

        assert_eq!(
            pending.run()?,
            ApplicationStateWriteOutcome::Stale {
                generation: pending_generation,
                latest: invalidation_generation,
            }
        );
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn corrupt_payload_is_preserved_beside_state_file() -> Result<(), Box<dyn std::error::Error>> {
        let directory = TestDirectory::new("corrupt")?;
        let path = directory.path().join("state.json");
        let corrupt_bytes = b"{not-json";
        fs::write(&path, corrupt_bytes)?;

        let backup = backup_corrupt_application_state_blocking(&path)?
            .ok_or("corrupt source unexpectedly missing")?;

        assert!(!path.exists());
        assert_eq!(fs::read(&backup)?, corrupt_bytes);
        let backup_name = backup
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .ok_or("backup name is not UTF-8")?;
        assert!(backup_name.starts_with("state.corrupt-"));
        assert!(backup_name.ends_with(".json"));
        Ok(())
    }

    #[test]
    fn missing_state_and_missing_corrupt_source_are_normal()
    -> Result<(), Box<dyn std::error::Error>> {
        let directory = TestDirectory::new("missing")?;
        let path = directory.path().join("state.json");

        assert_eq!(read_application_state_bytes_blocking(&path)?, None);
        assert_eq!(backup_corrupt_application_state_blocking(&path)?, None);
        Ok(())
    }

    #[test]
    fn serialized_and_on_disk_bytes_are_bounded() -> Result<(), Box<dyn std::error::Error>> {
        let directory = TestDirectory::new("bounded")?;
        let path = directory.path().join("state.json");
        let oversized = vec![b'x'; MAX_APPLICATION_STATE_BYTES + 1];
        let mut coordinator = ApplicationStateWriteCoordinator::new(path.clone());

        assert!(matches!(
            coordinator.prepare(oversized.clone()),
            Err(ApplicationStateStoreError::StateTooLarge {
                actual_bytes,
                max_bytes: MAX_APPLICATION_STATE_BYTES,
                ..
            }) if actual_bytes == (MAX_APPLICATION_STATE_BYTES + 1) as u64
        ));
        fs::write(&path, oversized)?;
        assert!(matches!(
            read_application_state_bytes_blocking(&path),
            Err(ApplicationStateStoreError::StateTooLarge {
                actual_bytes,
                max_bytes: MAX_APPLICATION_STATE_BYTES,
                ..
            }) if actual_bytes == (MAX_APPLICATION_STATE_BYTES + 1) as u64
        ));
        Ok(())
    }

    fn assert_send_static<T: Send + 'static>() {}

    #[test]
    fn prepared_write_job_is_send_and_static() {
        assert_send_static::<super::ApplicationStateWriteJob>();
    }
}
