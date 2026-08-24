//! Public macOS file-operation boundaries used by Workspace UI.
//!
//! The module deliberately exposes only Rust path and result types. AppKit and
//! Foundation objects never cross into `umark-ui` or `umark-workspace`.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use objc2::MainThreadMarker;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSError, NSFileManager, NSURL};

/// No-follow kind of one exact filesystem entry.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FileSystemItemKind {
    /// A regular file.
    RegularFile,
    /// A directory.
    Directory,
    /// A symbolic link entry, not its target.
    SymbolicLink,
    /// Another filesystem entry type.
    Other,
}

/// Device/inode/kind identity used to bind a native Trash confirmation to the
/// exact item inspected before the user made that choice.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FileSystemItemIdentity {
    device: u64,
    inode: u64,
    kind: FileSystemItemKind,
}

impl FileSystemItemIdentity {
    /// Creates an exact no-follow item identity.
    #[must_use]
    pub const fn new(device: u64, inode: u64, kind: FileSystemItemKind) -> Self {
        Self {
            device,
            inode,
            kind,
        }
    }

    /// Returns the filesystem device identifier.
    #[must_use]
    pub const fn device(self) -> u64 {
        self.device
    }

    /// Returns the filesystem inode identifier.
    #[must_use]
    pub const fn inode(self) -> u64 {
        self.inode
    }

    /// Returns the exact no-follow entry kind.
    #[must_use]
    pub const fn kind(self) -> FileSystemItemKind {
        self.kind
    }
}

/// Point at which an exact Trash identity could no longer be proven.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TrashIdentityStage {
    /// Immediately before calling Foundation; no Trash call was made.
    BeforeNativeCall,
    /// Foundation reported failure and the original item was not preserved
    /// under the confirmed identity.
    FailurePreservation,
    /// Foundation reported success but its resulting item identity could not
    /// be proven.
    AfterNativeCommit,
}

/// A successful system Trash operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrashItemOutcome {
    /// Exact source path passed to Foundation, made absolute without resolving
    /// symlinks.
    pub source_path: PathBuf,
    /// Whether the exact trashed entry was a symbolic link rather than its
    /// target. Callers must not classify canonical target documents as deleted
    /// when only a selected Workspace-root link moved to Trash.
    pub source_was_symbolic_link: bool,
    /// New Trash location returned by Foundation when it can be represented as
    /// a Rust filesystem path.
    pub trashed_path: Option<PathBuf>,
}

/// A successful Finder reveal request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FinderRevealOutcome {
    /// Finder was asked to select the requested existing item.
    SelectedItem(PathBuf),
    /// The requested item was missing, so Finder was asked to reveal its
    /// existing parent instead.
    SelectedExistingParent {
        /// Original missing item.
        missing_path: PathBuf,
        /// Existing parent sent to Finder.
        parent_path: PathBuf,
    },
}

/// Typed failure from the macOS Trash or Finder boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum FinderIntegrationError {
    /// An empty path cannot identify a filesystem item.
    EmptyPath,
    /// Resolving an input relative to the process working directory failed.
    CurrentDirectoryUnavailable {
        /// Underlying I/O category.
        kind: io::ErrorKind,
        /// Human-readable operating-system diagnostic.
        message: String,
    },
    /// The item requested for Trash does not exist, including as a symlink.
    TrashSourceNotFound {
        /// Missing source path.
        path: PathBuf,
    },
    /// A path could not be inspected before a system operation.
    PathInspectionFailed {
        /// Path that could not be inspected.
        path: PathBuf,
        /// Underlying I/O category.
        kind: io::ErrorKind,
        /// Human-readable operating-system diagnostic.
        message: String,
    },
    /// A Trash request no longer identifies the item confirmed by the user.
    #[allow(clippy::large_enum_variant)]
    TrashIdentityMismatch {
        /// Validation point.
        stage: TrashIdentityStage,
        /// Path inspected at that point.
        path: PathBuf,
        /// Exact identity captured before confirmation.
        expected: FileSystemItemIdentity,
        /// Current identity, or `None` when no item/result path exists.
        observed: Option<FileSystemItemIdentity>,
    },
    /// The Rust path could not be represented as a Foundation file URL.
    InvalidFileUrl {
        /// Rejected path.
        path: PathBuf,
    },
    /// Foundation rejected a Trash operation and the source was verified to
    /// remain at its original location.
    TrashFailed {
        /// Source path retained after the failure.
        path: PathBuf,
        /// Foundation error domain.
        domain: String,
        /// Foundation error code.
        code: isize,
        /// Localized Foundation diagnostic.
        description: String,
    },
    /// Foundation reported failure but the source disappeared, violating the
    /// fail-closed contract. No delete fallback was attempted.
    TrashFailedAndSourceMissing {
        /// Original source path.
        path: PathBuf,
        /// Foundation error domain.
        domain: String,
        /// Foundation error code.
        code: isize,
        /// Localized Foundation diagnostic.
        description: String,
    },
    /// Foundation reported failure and the source-preservation check itself
    /// could not be completed.
    TrashPreservationCheckFailed {
        /// Original source path.
        path: PathBuf,
        /// Foundation error domain.
        domain: String,
        /// Foundation error code.
        code: isize,
        /// Localized Foundation diagnostic.
        description: String,
        /// I/O category from the preservation check.
        check_kind: io::ErrorKind,
        /// Preservation-check diagnostic.
        check_message: String,
    },
    /// Finder integration is AppKit UI work and must run on the macOS main
    /// thread.
    MainThreadRequired,
    /// Neither the requested item nor its immediate parent currently exists.
    RevealTargetAndParentMissing {
        /// Missing requested item.
        path: PathBuf,
        /// Missing immediate parent, when the input has one.
        parent: Option<PathBuf>,
    },
    /// The missing item's parent exists but is not a directory.
    RevealParentNotDirectory {
        /// Missing requested item.
        path: PathBuf,
        /// Existing non-directory parent.
        parent: PathBuf,
    },
}

impl Display for FinderIntegrationError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPath => {
                formatter.write_str("a filesystem operation requires a non-empty path")
            }
            Self::CurrentDirectoryUnavailable { kind, message } => write!(
                formatter,
                "the current directory is unavailable ({kind:?}): {message}"
            ),
            Self::TrashSourceNotFound { path } => {
                write!(
                    formatter,
                    "cannot move missing item to Trash: {}",
                    path.display()
                )
            }
            Self::PathInspectionFailed {
                path,
                kind,
                message,
            } => write!(
                formatter,
                "cannot inspect {} ({kind:?}): {message}",
                path.display()
            ),
            Self::TrashIdentityMismatch {
                stage,
                path,
                expected,
                observed,
            } => write!(
                formatter,
                "Trash identity validation failed during {stage:?} for {}: expected {expected:?}, observed {observed:?}",
                path.display()
            ),
            Self::InvalidFileUrl { path } => write!(
                formatter,
                "cannot represent {} as a macOS file URL",
                path.display()
            ),
            Self::TrashFailed {
                path,
                domain,
                code,
                description,
            } => write!(
                formatter,
                "macOS could not move {} to Trash ({domain} {code}): {description}",
                path.display()
            ),
            Self::TrashFailedAndSourceMissing {
                path,
                domain,
                code,
                description,
            } => write!(
                formatter,
                "macOS reported Trash failure but {} is no longer present ({domain} {code}): {description}",
                path.display()
            ),
            Self::TrashPreservationCheckFailed {
                path,
                domain,
                code,
                description,
                check_kind,
                check_message,
            } => write!(
                formatter,
                "macOS could not move {} to Trash ({domain} {code}: {description}); source preservation could not be verified ({check_kind:?}): {check_message}",
                path.display()
            ),
            Self::MainThreadRequired => {
                formatter.write_str("Finder integration must run on the macOS main thread")
            }
            Self::RevealTargetAndParentMissing { path, parent } => {
                if let Some(parent) = parent {
                    write!(
                        formatter,
                        "cannot reveal missing item {} because its parent {} is also missing",
                        path.display(),
                        parent.display()
                    )
                } else {
                    write!(
                        formatter,
                        "cannot reveal missing item {} because it has no parent",
                        path.display()
                    )
                }
            }
            Self::RevealParentNotDirectory { path, parent } => write!(
                formatter,
                "cannot reveal missing item {} because parent {} is not a directory",
                path.display(),
                parent.display()
            ),
        }
    }
}

impl Error for FinderIntegrationError {}

#[derive(Clone, Debug, Eq, PartialEq)]
struct NativeTrashFailure {
    domain: String,
    code: isize,
    description: String,
}

/// Moves one existing file, directory, or symlink to the user's system Trash.
///
/// This calls Foundation's `trashItemAtURL:resultingItemURL:error:`. It never
/// falls back to permanent deletion. The call is synchronous filesystem work,
/// so UI callers should dispatch it to a background worker. `NSFileManager`
/// does not require the AppKit main thread.
pub fn move_item_to_trash(
    path: impl AsRef<Path>,
) -> Result<TrashItemOutcome, FinderIntegrationError> {
    move_item_to_trash_inner(path.as_ref(), None)
}

/// Moves only the exact entry inspected before user confirmation to Trash.
///
/// The identity is revalidated immediately before Foundation is called and
/// again at the resulting Trash URL. A mismatch before the call performs no
/// mutation; an unverifiable post-commit result is returned as a typed error
/// rather than being reported as successful.
pub fn move_item_to_trash_if_identity(
    path: impl AsRef<Path>,
    expected: FileSystemItemIdentity,
) -> Result<TrashItemOutcome, FinderIntegrationError> {
    move_item_to_trash_inner(path.as_ref(), Some(expected))
}

/// Inspects one exact entry without following its final symbolic link.
pub fn inspect_file_system_item_identity(
    path: impl AsRef<Path>,
) -> Result<FileSystemItemIdentity, FinderIntegrationError> {
    let path = absolute_input_path(path.as_ref())?;
    inspect_existing_trash_source(&path).map(|metadata| metadata_identity(&metadata))
}

fn move_item_to_trash_inner(
    path: &Path,
    expected: Option<FileSystemItemIdentity>,
) -> Result<TrashItemOutcome, FinderIntegrationError> {
    let path = absolute_input_path(path)?;
    let metadata = inspect_existing_trash_source(&path)?;
    let observed = metadata_identity(&metadata);
    if let Some(expected) = expected
        && observed != expected
    {
        return Err(FinderIntegrationError::TrashIdentityMismatch {
            stage: TrashIdentityStage::BeforeNativeCall,
            path,
            expected,
            observed: Some(observed),
        });
    }
    let source_was_symbolic_link = metadata.file_type().is_symlink();
    let source_url = path_to_file_url(&path, metadata.is_dir())?;
    let source_url = if let Some(expected) = expected {
        let Some(reference_url) = source_url.fileReferenceURL() else {
            return Err(FinderIntegrationError::TrashIdentityMismatch {
                stage: TrashIdentityStage::BeforeNativeCall,
                path,
                expected,
                observed: None,
            });
        };
        let reference_path = reference_url
            .filePathURL()
            .and_then(|url| url.to_file_path())
            .or_else(|| reference_url.to_file_path());
        let reference_observed = reference_path
            .as_deref()
            .and_then(|path| fs::symlink_metadata(path).ok())
            .map(|metadata| metadata_identity(&metadata));
        if reference_observed != Some(expected) {
            return Err(FinderIntegrationError::TrashIdentityMismatch {
                stage: TrashIdentityStage::BeforeNativeCall,
                path: reference_path.unwrap_or_else(|| path.clone()),
                expected,
                observed: reference_observed,
            });
        }
        let current_observed = fs::symlink_metadata(&path)
            .ok()
            .map(|metadata| metadata_identity(&metadata));
        if current_observed != Some(expected) {
            return Err(FinderIntegrationError::TrashIdentityMismatch {
                stage: TrashIdentityStage::BeforeNativeCall,
                path,
                expected,
                observed: current_observed,
            });
        }
        reference_url
    } else {
        source_url
    };

    match native_move_to_trash(&source_url) {
        Ok(trashed_path) => {
            if let Some(expected) = expected {
                let observed = trashed_path
                    .as_deref()
                    .and_then(|path| fs::symlink_metadata(path).ok())
                    .map(|metadata| metadata_identity(&metadata));
                if observed != Some(expected) {
                    return Err(FinderIntegrationError::TrashIdentityMismatch {
                        stage: TrashIdentityStage::AfterNativeCommit,
                        path: trashed_path.clone().unwrap_or_else(|| path.clone()),
                        expected,
                        observed,
                    });
                }
            }
            Ok(TrashItemOutcome {
                source_path: path,
                source_was_symbolic_link,
                trashed_path,
            })
        }
        Err(failure) => Err(classify_failed_trash(path, failure, expected)),
    }
}

/// Reveals an existing item in Finder, or its immediate existing parent when
/// the requested item is missing.
///
/// Finder activation is AppKit UI work and therefore returns
/// [`FinderIntegrationError::MainThreadRequired`] off the main thread. The
/// wrapper never canonicalizes the selected path, so revealing a symlink
/// selects the symlink rather than its target.
pub fn reveal_item_in_finder(
    path: impl AsRef<Path>,
) -> Result<FinderRevealOutcome, FinderIntegrationError> {
    let _main_thread = MainThreadMarker::new().ok_or(FinderIntegrationError::MainThreadRequired)?;
    let path = absolute_input_path(path.as_ref())?;
    let (reveal_path, outcome) = resolve_reveal_target(path)?;
    let metadata = fs::symlink_metadata(&reveal_path)
        .map_err(|error| path_inspection_error(&reveal_path, error))?;
    let url = path_to_file_url(&reveal_path, metadata.is_dir())?;
    let urls = NSArray::from_retained_slice(&[url]);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
    Ok(outcome)
}

fn absolute_input_path(path: &Path) -> Result<PathBuf, FinderIntegrationError> {
    if path.as_os_str().is_empty() {
        return Err(FinderIntegrationError::EmptyPath);
    }
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }

    std::env::current_dir()
        .map(|directory| directory.join(path))
        .map_err(
            |error| FinderIntegrationError::CurrentDirectoryUnavailable {
                kind: error.kind(),
                message: error.to_string(),
            },
        )
}

fn inspect_existing_trash_source(path: &Path) -> Result<fs::Metadata, FinderIntegrationError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(FinderIntegrationError::TrashSourceNotFound {
                path: path.to_path_buf(),
            })
        }
        Err(error) => Err(path_inspection_error(path, error)),
    }
}

fn path_to_file_url(
    path: &Path,
    is_directory: bool,
) -> Result<objc2::rc::Retained<NSURL>, FinderIntegrationError> {
    let url = if is_directory {
        NSURL::from_directory_path(path)
    } else {
        NSURL::from_file_path(path)
    };
    url.ok_or_else(|| FinderIntegrationError::InvalidFileUrl {
        path: path.to_path_buf(),
    })
}

fn native_move_to_trash(url: &NSURL) -> Result<Option<PathBuf>, NativeTrashFailure> {
    let mut resulting_url = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(url, Some(&mut resulting_url))
        .map_err(|error| native_trash_failure(&error))?;
    Ok(resulting_url.and_then(|url| url.to_file_path()))
}

fn native_trash_failure(error: &NSError) -> NativeTrashFailure {
    NativeTrashFailure {
        domain: error.domain().to_string(),
        code: error.code(),
        description: error.localizedDescription().to_string(),
    }
}

fn classify_failed_trash(
    path: PathBuf,
    failure: NativeTrashFailure,
    expected: Option<FileSystemItemIdentity>,
) -> FinderIntegrationError {
    match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            let observed = metadata_identity(&metadata);
            if let Some(expected) = expected
                && observed != expected
            {
                FinderIntegrationError::TrashIdentityMismatch {
                    stage: TrashIdentityStage::FailurePreservation,
                    path,
                    expected,
                    observed: Some(observed),
                }
            } else {
                FinderIntegrationError::TrashFailed {
                    path,
                    domain: failure.domain,
                    code: failure.code,
                    description: failure.description,
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(expected) = expected {
                FinderIntegrationError::TrashIdentityMismatch {
                    stage: TrashIdentityStage::FailurePreservation,
                    path,
                    expected,
                    observed: None,
                }
            } else {
                FinderIntegrationError::TrashFailedAndSourceMissing {
                    path,
                    domain: failure.domain,
                    code: failure.code,
                    description: failure.description,
                }
            }
        }
        Err(error) => FinderIntegrationError::TrashPreservationCheckFailed {
            path,
            domain: failure.domain,
            code: failure.code,
            description: failure.description,
            check_kind: error.kind(),
            check_message: error.to_string(),
        },
    }
}

fn metadata_identity(metadata: &fs::Metadata) -> FileSystemItemIdentity {
    let file_type = metadata.file_type();
    FileSystemItemIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
        kind: if file_type.is_file() {
            FileSystemItemKind::RegularFile
        } else if file_type.is_dir() {
            FileSystemItemKind::Directory
        } else if file_type.is_symlink() {
            FileSystemItemKind::SymbolicLink
        } else {
            FileSystemItemKind::Other
        },
    }
}

fn resolve_reveal_target(
    path: PathBuf,
) -> Result<(PathBuf, FinderRevealOutcome), FinderIntegrationError> {
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            let outcome = FinderRevealOutcome::SelectedItem(path.clone());
            Ok((path, outcome))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            resolve_missing_reveal_target(path)
        }
        Err(error) => Err(path_inspection_error(&path, error)),
    }
}

fn resolve_missing_reveal_target(
    path: PathBuf,
) -> Result<(PathBuf, FinderRevealOutcome), FinderIntegrationError> {
    let parent = path.parent().map(Path::to_path_buf);
    let Some(parent) = parent else {
        return Err(FinderIntegrationError::RevealTargetAndParentMissing { path, parent: None });
    };

    match fs::metadata(&parent) {
        Ok(metadata) if metadata.is_dir() => {
            let outcome = FinderRevealOutcome::SelectedExistingParent {
                missing_path: path,
                parent_path: parent.clone(),
            };
            Ok((parent, outcome))
        }
        Ok(_) => Err(FinderIntegrationError::RevealParentNotDirectory { path, parent }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(FinderIntegrationError::RevealTargetAndParentMissing {
                path,
                parent: Some(parent),
            })
        }
        Err(error) => Err(path_inspection_error(&parent, error)),
    }
}

fn path_inspection_error(path: &Path, error: io::Error) -> FinderIntegrationError {
    FinderIntegrationError::PathInspectionFailed {
        path: path.to_path_buf(),
        kind: error.kind(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{
        FinderIntegrationError, FinderRevealOutcome, NativeTrashFailure, TrashIdentityStage,
        absolute_input_path, classify_failed_trash, inspect_file_system_item_identity,
        move_item_to_trash, move_item_to_trash_if_identity, path_to_file_url,
        resolve_reveal_target, reveal_item_in_finder,
    };

    struct ScratchDirectory {
        path: PathBuf,
    }

    impl ScratchDirectory {
        fn new(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
            let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let path = std::env::temp_dir().join(format!(
                "umark-finder-{label}-{}-{nonce}",
                std::process::id()
            ));
            fs::create_dir(&path)?;
            Ok(Self { path })
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for ScratchDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn native_failure() -> NativeTrashFailure {
        NativeTrashFailure {
            domain: String::from("test.domain"),
            code: 42,
            description: String::from("simulated Trash rejection"),
        }
    }

    #[test]
    fn empty_input_is_rejected() {
        assert_eq!(
            absolute_input_path(Path::new("")),
            Err(FinderIntegrationError::EmptyPath)
        );
    }

    #[test]
    fn trash_preflight_rejects_missing_source_without_mutation()
    -> Result<(), Box<dyn std::error::Error>> {
        let scratch = ScratchDirectory::new("trash-missing")?;
        let missing = scratch.path().join("missing.md");

        assert!(matches!(
            move_item_to_trash(&missing),
            Err(FinderIntegrationError::TrashSourceNotFound { ref path }) if path == &missing
        ));
        assert!(!missing.exists());
        assert!(scratch.path().exists());
        Ok(())
    }

    #[test]
    fn native_trash_moves_regular_file_and_directory_and_returns_recoverable_paths()
    -> Result<(), Box<dyn std::error::Error>> {
        let scratch = ScratchDirectory::new("trash-native-success")?;
        let file = scratch.path().join("文件 😀.md");
        let directory = scratch.path().join("folder");
        fs::write(&file, "temporary")?;
        fs::create_dir(&directory)?;
        fs::write(directory.join("child.md"), "temporary child")?;

        for (source, is_directory) in [(file, false), (directory, true)] {
            let identity = inspect_file_system_item_identity(&source)?;
            let outcome = move_item_to_trash_if_identity(&source, identity)?;
            assert_eq!(outcome.source_path, source);
            assert!(!outcome.source_was_symbolic_link);
            assert!(!source.exists());
            let trashed = outcome
                .trashed_path
                .ok_or("macOS Trash did not return the resulting item path")?;
            assert!(fs::symlink_metadata(&trashed).is_ok());
            fs::rename(&trashed, &source)?;
            if is_directory {
                assert_eq!(
                    fs::read_to_string(source.join("child.md"))?,
                    "temporary child"
                );
            } else {
                assert_eq!(fs::read_to_string(&source)?, "temporary");
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn native_trash_of_selected_symlink_preserves_its_target_directory()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let scratch = ScratchDirectory::new("trash-native-symlink")?;
        let target = scratch.path().join("real-workspace");
        let selected = scratch.path().join("selected-workspace");
        fs::create_dir(&target)?;
        fs::write(target.join("kept.md"), "keep target")?;
        symlink(&target, &selected)?;

        let identity = inspect_file_system_item_identity(&selected)?;
        let outcome = move_item_to_trash_if_identity(&selected, identity)?;
        assert!(outcome.source_was_symbolic_link);
        assert!(target.is_dir());
        assert_eq!(fs::read_to_string(target.join("kept.md"))?, "keep target");
        assert!(fs::symlink_metadata(&selected).is_err());
        let trashed = outcome
            .trashed_path
            .ok_or("macOS Trash did not return the resulting symlink path")?;
        assert!(fs::symlink_metadata(&trashed)?.file_type().is_symlink());
        fs::rename(trashed, selected)?;
        assert!(
            fs::symlink_metadata(scratch.path().join("selected-workspace"))?
                .file_type()
                .is_symlink()
        );
        Ok(())
    }

    #[test]
    fn native_trash_failure_is_reported_only_after_source_preservation_is_verified()
    -> Result<(), Box<dyn std::error::Error>> {
        let scratch = ScratchDirectory::new("trash-preserved")?;
        let source = scratch.path().join("保留 😀.md");
        fs::write(&source, "not deleted")?;

        let error = classify_failed_trash(source.clone(), native_failure(), None);

        assert!(matches!(
            error,
            FinderIntegrationError::TrashFailed { ref path, .. } if path == &source
        ));
        assert_eq!(fs::read_to_string(source)?, "not deleted");
        Ok(())
    }

    #[test]
    fn failed_trash_that_loses_source_is_a_distinct_invariant_error()
    -> Result<(), Box<dyn std::error::Error>> {
        let scratch = ScratchDirectory::new("trash-invariant")?;
        let source = scratch.path().join("gone.md");

        let error = classify_failed_trash(source.clone(), native_failure(), None);

        assert!(matches!(
            error,
            FinderIntegrationError::TrashFailedAndSourceMissing { ref path, .. }
                if path == &source
        ));
        Ok(())
    }

    #[test]
    fn identity_guard_rejects_a_path_replacement_before_native_trash()
    -> Result<(), Box<dyn std::error::Error>> {
        let scratch = ScratchDirectory::new("trash-identity-replacement")?;
        let source = scratch.path().join("source.md");
        let displaced = scratch.path().join("displaced.md");
        fs::write(&source, "original")?;
        let identity = inspect_file_system_item_identity(&source)?;
        fs::rename(&source, &displaced)?;
        fs::write(&source, "replacement")?;

        assert!(matches!(
            move_item_to_trash_if_identity(&source, identity),
            Err(FinderIntegrationError::TrashIdentityMismatch {
                stage: TrashIdentityStage::BeforeNativeCall,
                ..
            })
        ));
        assert_eq!(fs::read_to_string(source)?, "replacement");
        assert_eq!(fs::read_to_string(displaced)?, "original");
        Ok(())
    }

    #[test]
    fn existing_path_is_selected_without_canonicalizing_symlinks()
    -> Result<(), Box<dyn std::error::Error>> {
        let scratch = ScratchDirectory::new("reveal-existing")?;
        let file = scratch.path().join("中文 😀.md");
        fs::write(&file, "# Title")?;

        let (resolved, outcome) = resolve_reveal_target(file.clone())?;

        assert_eq!(resolved, file);
        assert_eq!(outcome, FinderRevealOutcome::SelectedItem(resolved));
        Ok(())
    }

    #[test]
    fn missing_item_reveals_existing_immediate_parent() -> Result<(), Box<dyn std::error::Error>> {
        let scratch = ScratchDirectory::new("reveal-parent")?;
        let missing = scratch.path().join("missing.md");

        let (resolved, outcome) = resolve_reveal_target(missing.clone())?;

        assert_eq!(resolved, scratch.path());
        assert_eq!(
            outcome,
            FinderRevealOutcome::SelectedExistingParent {
                missing_path: missing,
                parent_path: scratch.path().to_path_buf(),
            }
        );
        Ok(())
    }

    #[test]
    fn missing_item_with_missing_parent_returns_typed_error()
    -> Result<(), Box<dyn std::error::Error>> {
        let scratch = ScratchDirectory::new("reveal-missing")?;
        let parent = scratch.path().join("missing-parent");
        let missing = parent.join("missing.md");

        assert_eq!(
            resolve_reveal_target(missing.clone()),
            Err(FinderIntegrationError::RevealTargetAndParentMissing {
                path: missing,
                parent: Some(parent),
            })
        );
        Ok(())
    }

    #[test]
    fn finder_reveal_fails_closed_off_the_main_thread() -> Result<(), Box<dyn std::error::Error>> {
        let worker = thread::spawn(|| reveal_item_in_finder("/tmp"));
        let result = worker
            .join()
            .map_err(|_| String::from("Finder reveal worker panicked"))?;

        assert_eq!(result, Err(FinderIntegrationError::MainThreadRequired));
        Ok(())
    }

    #[test]
    fn file_url_conversion_accepts_cjk_and_emoji_paths() {
        let path = Path::new("/tmp/Umark 中文 😀.md");
        assert!(path_to_file_url(path, false).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn file_url_conversion_does_not_require_utf8_identity() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let path = Path::new(OsStr::from_bytes(b"/tmp/Umark-\xFF.md"));
        assert!(path_to_file_url(path, false).is_ok());
    }
}
