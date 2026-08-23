use std::collections::HashSet;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::WorkspaceEntryKind;
use crate::file_filter::classify_workspace_entry;
use crate::workspace::{WorkspaceError, WorkspaceStage};

/// Supported JSON schema version for [`WorkspaceRestoreStateV1`].
pub const WORKSPACE_RESTORE_VERSION: u32 = 1;
/// Maximum number of tab paths accepted from persisted state.
pub const MAX_RESTORE_TABS: usize = 200;
/// Maximum number of expanded directory paths accepted from persisted state.
pub const MAX_RESTORE_EXPANDED_DIRECTORIES: usize = 10_000;
/// Maximum accepted serialized restore payload size (4 MiB).
pub const MAX_RESTORE_JSON_BYTES: usize = 4 * 1024 * 1024;

/// Versioned renderer-neutral workspace restore state.
///
/// It intentionally contains paths only: process IDs, document text, undo,
/// recovery payloads, and editor caches are never serialized.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WorkspaceRestoreStateV1 {
    /// Must equal [`WORKSPACE_RESTORE_VERSION`].
    pub version: u32,
    /// Previously selected workspace root.
    pub root: Option<PathBuf>,
    /// Expanded physical directories, all contained by `root`.
    pub expanded_directories: Vec<PathBuf>,
    /// Ordered document paths, including loose files outside `root`.
    pub open_tabs: Vec<PathBuf>,
    /// Previously active tab path.
    pub active_tab: Option<PathBuf>,
}

impl Default for WorkspaceRestoreStateV1 {
    fn default() -> Self {
        Self {
            version: WORKSPACE_RESTORE_VERSION,
            root: None,
            expanded_directories: Vec::new(),
            open_tabs: Vec::new(),
            active_tab: None,
        }
    }
}

impl WorkspaceRestoreStateV1 {
    /// Encodes state as readable versioned JSON after structural validation.
    pub fn to_json_pretty(&self) -> Result<Vec<u8>, WorkspaceError> {
        validate_structure(self)?;
        serde_json::to_vec_pretty(self).map_err(|error| WorkspaceError::CorruptState {
            stage: WorkspaceStage::RestoreEncode,
            message: error.to_string(),
        })
    }

    /// Decodes, validates, de-duplicates, and probes persisted paths.
    ///
    /// Missing filesystem entries are recoverable diagnostics and are omitted
    /// from the normalized state. Malformed versions, limits, or containment
    /// violations remain hard errors.
    pub fn from_json(input: &[u8]) -> Result<WorkspaceRestoreLoad, WorkspaceError> {
        enforce_limit("json_bytes", input.len(), MAX_RESTORE_JSON_BYTES)?;
        let state: Self =
            serde_json::from_slice(input).map_err(|error| WorkspaceError::CorruptState {
                stage: WorkspaceStage::RestoreDecode,
                message: error.to_string(),
            })?;
        state.normalize()
    }

    /// Normalizes an in-memory restore DTO with the same rules as JSON load.
    pub fn normalize(mut self) -> Result<WorkspaceRestoreLoad, WorkspaceError> {
        validate_structure(&self)?;
        deduplicate(&mut self.expanded_directories);
        deduplicate(&mut self.open_tabs);

        let mut diagnostics = Vec::new();
        if let Some(root) = self.root.clone() {
            match std::fs::metadata(&root) {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => {
                    diagnostics.push(RestoreDiagnostic::new(
                        RestoreDiagnosticKind::RootNotDirectory,
                        root,
                    ));
                    self.root = None;
                    self.expanded_directories.clear();
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    diagnostics.push(RestoreDiagnostic::with_io(
                        RestoreDiagnosticKind::MissingRoot,
                        root,
                        error.kind(),
                    ));
                    self.root = None;
                    self.expanded_directories.clear();
                }
                Err(error) => {
                    diagnostics.push(RestoreDiagnostic::with_io(
                        root_access_diagnostic_kind(error.kind()),
                        root,
                        error.kind(),
                    ));
                }
            }
        }

        self.expanded_directories
            .retain(|path| match std::fs::metadata(path) {
                Ok(metadata) if metadata.is_dir() => true,
                Ok(_) => {
                    diagnostics.push(RestoreDiagnostic::new(
                        RestoreDiagnosticKind::ExpandedPathNotDirectory,
                        path.clone(),
                    ));
                    false
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    diagnostics.push(RestoreDiagnostic::with_io(
                        RestoreDiagnosticKind::MissingExpandedDirectory,
                        path.clone(),
                        error.kind(),
                    ));
                    false
                }
                Err(error) => {
                    diagnostics.push(RestoreDiagnostic::with_io(
                        expanded_access_diagnostic_kind(error.kind()),
                        path.clone(),
                        error.kind(),
                    ));
                    true
                }
            });

        self.open_tabs
            .retain(|path| match std::fs::symlink_metadata(path) {
                Ok(metadata)
                    if metadata.is_file()
                        && classify_workspace_entry(path, metadata.file_type(), None)
                            == WorkspaceEntryKind::MarkdownFile =>
                {
                    true
                }
                Ok(_) => {
                    diagnostics.push(RestoreDiagnostic::new(
                        RestoreDiagnosticKind::TabNotMarkdownFile,
                        path.clone(),
                    ));
                    false
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    diagnostics.push(RestoreDiagnostic::with_io(
                        RestoreDiagnosticKind::MissingTab,
                        path.clone(),
                        error.kind(),
                    ));
                    false
                }
                Err(error) => {
                    diagnostics.push(RestoreDiagnostic::with_io(
                        tab_access_diagnostic_kind(error.kind()),
                        path.clone(),
                        error.kind(),
                    ));
                    true
                }
            });

        if let Some(active) = self.active_tab.clone()
            && !self.open_tabs.contains(&active)
        {
            diagnostics.push(RestoreDiagnostic::new(
                RestoreDiagnosticKind::MissingActiveTab,
                active,
            ));
            self.active_tab = None;
        }

        Ok(WorkspaceRestoreLoad {
            state: self,
            diagnostics,
        })
    }
}

fn validate_structure(state: &WorkspaceRestoreStateV1) -> Result<(), WorkspaceError> {
    if state.version != WORKSPACE_RESTORE_VERSION {
        return Err(WorkspaceError::UnsupportedStateVersion {
            version: state.version,
            expected: WORKSPACE_RESTORE_VERSION,
        });
    }
    enforce_limit(
        "expanded_directories",
        state.expanded_directories.len(),
        MAX_RESTORE_EXPANDED_DIRECTORIES,
    )?;
    enforce_limit("open_tabs", state.open_tabs.len(), MAX_RESTORE_TABS)?;
    match (&state.root, state.expanded_directories.is_empty()) {
        (None, false) => {
            return Err(WorkspaceError::CorruptState {
                stage: WorkspaceStage::RestoreValidation,
                message: "expanded directories require a workspace root".to_owned(),
            });
        }
        (Some(root), _) => {
            for path in &state.expanded_directories {
                if !lexically_within(root, path) {
                    return Err(WorkspaceError::OutsideWorkspace {
                        root: root.clone(),
                        path: path.clone(),
                    });
                }
            }
        }
        (None, true) => {}
    }
    Ok(())
}

fn enforce_limit(field: &'static str, actual: usize, limit: usize) -> Result<(), WorkspaceError> {
    if actual > limit {
        return Err(WorkspaceError::StateLimitExceeded {
            field,
            limit,
            actual,
        });
    }
    Ok(())
}

fn deduplicate(paths: &mut Vec<PathBuf>) {
    let mut seen = HashSet::with_capacity(paths.len());
    paths.retain(|path| seen.insert(path.clone()));
}

const fn root_access_diagnostic_kind(kind: io::ErrorKind) -> RestoreDiagnosticKind {
    if matches!(kind, io::ErrorKind::PermissionDenied) {
        RestoreDiagnosticKind::RootPermissionDenied
    } else {
        RestoreDiagnosticKind::RootAccessFailed
    }
}

const fn expanded_access_diagnostic_kind(kind: io::ErrorKind) -> RestoreDiagnosticKind {
    if matches!(kind, io::ErrorKind::PermissionDenied) {
        RestoreDiagnosticKind::ExpandedDirectoryPermissionDenied
    } else {
        RestoreDiagnosticKind::ExpandedDirectoryAccessFailed
    }
}

const fn tab_access_diagnostic_kind(kind: io::ErrorKind) -> RestoreDiagnosticKind {
    if matches!(kind, io::ErrorKind::PermissionDenied) {
        RestoreDiagnosticKind::TabPermissionDenied
    } else {
        RestoreDiagnosticKind::TabAccessFailed
    }
}

pub(crate) fn lexically_within(root: &Path, candidate: &Path) -> bool {
    match (normalize_lexical(root), normalize_lexical(candidate)) {
        (Some(root), Some(candidate)) => candidate == root || candidate.starts_with(root),
        _ => false,
    }
}

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                normalized.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
        }
    }
    Some(normalized)
}

/// Non-fatal condition encountered while probing persisted paths.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RestoreDiagnosticKind {
    /// The prior workspace root no longer exists.
    MissingRoot,
    /// The prior workspace root now points to a non-directory.
    RootNotDirectory,
    /// An expanded directory no longer exists.
    MissingExpandedDirectory,
    /// An expanded path now points to a non-directory.
    ExpandedPathNotDirectory,
    /// A prior tab file no longer exists.
    MissingTab,
    /// A prior tab path is no longer a supported Markdown file.
    TabNotMarkdownFile,
    /// The active path was not present in the normalized tab list.
    MissingActiveTab,
    /// The prior root could not be inspected because access was denied.
    RootPermissionDenied,
    /// The prior root could not be inspected because of another I/O failure.
    RootAccessFailed,
    /// An expanded directory could not be inspected because access was denied.
    ExpandedDirectoryPermissionDenied,
    /// An expanded directory could not be inspected because of another I/O failure.
    ExpandedDirectoryAccessFailed,
    /// A prior tab could not be inspected because access was denied.
    TabPermissionDenied,
    /// A prior tab could not be inspected because of another I/O failure.
    TabAccessFailed,
}

/// Recoverable persisted-path diagnostic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RestoreDiagnostic {
    kind: RestoreDiagnosticKind,
    path: PathBuf,
    io_kind: Option<io::ErrorKind>,
}

impl RestoreDiagnostic {
    fn new(kind: RestoreDiagnosticKind, path: PathBuf) -> Self {
        Self {
            kind,
            path,
            io_kind: None,
        }
    }

    fn with_io(kind: RestoreDiagnosticKind, path: PathBuf, io_kind: io::ErrorKind) -> Self {
        Self {
            kind,
            path,
            io_kind: Some(io_kind),
        }
    }

    /// Returns the diagnostic category.
    pub const fn kind(&self) -> RestoreDiagnosticKind {
        self.kind
    }

    /// Returns the affected path without a lossy string conversion.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the underlying filesystem error category when probing failed.
    pub const fn io_kind(&self) -> Option<io::ErrorKind> {
        self.io_kind
    }
}

/// Normalized restore state plus recoverable path diagnostics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceRestoreLoad {
    state: WorkspaceRestoreStateV1,
    diagnostics: Vec<RestoreDiagnostic>,
}

impl WorkspaceRestoreLoad {
    /// Returns normalized, resource-bounded state.
    pub const fn state(&self) -> &WorkspaceRestoreStateV1 {
        &self.state
    }

    /// Consumes the load result and returns normalized state.
    pub fn into_state(self) -> WorkspaceRestoreStateV1 {
        self.state
    }

    /// Returns recoverable missing-path diagnostics.
    pub fn diagnostics(&self) -> &[RestoreDiagnostic] {
        &self.diagnostics
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-workspace-restore-{}-{label}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn json_roundtrip_deduplicates_paths_and_retains_active()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_path("roundtrip");
        let folder = root.join("folder");
        let tab = root.join("中文 😀.md");
        fs::create_dir_all(&folder)?;
        fs::write(&tab, "# text")?;
        let state = WorkspaceRestoreStateV1 {
            version: WORKSPACE_RESTORE_VERSION,
            root: Some(root.clone()),
            expanded_directories: vec![folder.clone(), folder.clone()],
            open_tabs: vec![tab.clone(), tab.clone()],
            active_tab: Some(tab.clone()),
        };
        let json = state.to_json_pretty()?;
        let load = WorkspaceRestoreStateV1::from_json(&json)?;
        assert_eq!(load.state().expanded_directories, [folder]);
        assert_eq!(
            load.state().open_tabs.as_slice(),
            std::slice::from_ref(&tab)
        );
        assert_eq!(load.state().active_tab.as_ref(), Some(&tab));
        assert!(!String::from_utf8_lossy(&json).contains("document_content"));
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn missing_paths_are_recoverable_diagnostics() -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_path("missing-root");
        let missing = root.join("gone.md");
        let state = WorkspaceRestoreStateV1 {
            version: WORKSPACE_RESTORE_VERSION,
            root: Some(root.clone()),
            expanded_directories: Vec::new(),
            open_tabs: vec![missing.clone()],
            active_tab: Some(missing),
        };
        let load = state.normalize()?;
        assert!(load.state().root.is_none());
        assert!(load.state().open_tabs.is_empty());
        assert!(load.diagnostics().iter().any(|diagnostic| {
            diagnostic.kind() == RestoreDiagnosticKind::MissingRoot
                && diagnostic.io_kind() == Some(io::ErrorKind::NotFound)
        }));
        assert!(
            load.diagnostics()
                .iter()
                .any(|diagnostic| { diagnostic.kind() == RestoreDiagnosticKind::MissingTab })
        );
        Ok(())
    }

    #[test]
    fn permission_and_other_io_failures_remain_distinct() {
        assert_eq!(
            root_access_diagnostic_kind(io::ErrorKind::PermissionDenied),
            RestoreDiagnosticKind::RootPermissionDenied
        );
        assert_eq!(
            expanded_access_diagnostic_kind(io::ErrorKind::PermissionDenied),
            RestoreDiagnosticKind::ExpandedDirectoryPermissionDenied
        );
        assert_eq!(
            tab_access_diagnostic_kind(io::ErrorKind::PermissionDenied),
            RestoreDiagnosticKind::TabPermissionDenied
        );
        assert_eq!(
            root_access_diagnostic_kind(io::ErrorKind::InvalidData),
            RestoreDiagnosticKind::RootAccessFailed
        );
        assert_eq!(
            expanded_access_diagnostic_kind(io::ErrorKind::InvalidData),
            RestoreDiagnosticKind::ExpandedDirectoryAccessFailed
        );
        assert_eq!(
            tab_access_diagnostic_kind(io::ErrorKind::InvalidData),
            RestoreDiagnosticKind::TabAccessFailed
        );
    }

    #[test]
    fn unknown_version_corrupt_json_and_limits_are_rejected() {
        let unknown = br#"{"version":2,"root":null,"expanded_directories":[],"open_tabs":[],"active_tab":null}"#;
        assert!(matches!(
            WorkspaceRestoreStateV1::from_json(unknown),
            Err(WorkspaceError::UnsupportedStateVersion { version: 2, .. })
        ));
        assert!(matches!(
            WorkspaceRestoreStateV1::from_json(b"not json"),
            Err(WorkspaceError::CorruptState { .. })
        ));
        let state = WorkspaceRestoreStateV1 {
            open_tabs: vec![PathBuf::from("file.md"); MAX_RESTORE_TABS + 1],
            ..WorkspaceRestoreStateV1::default()
        };
        assert!(matches!(
            state.normalize(),
            Err(WorkspaceError::StateLimitExceeded {
                field: "open_tabs",
                ..
            })
        ));
        let oversized = vec![b' '; MAX_RESTORE_JSON_BYTES + 1];
        assert!(matches!(
            WorkspaceRestoreStateV1::from_json(&oversized),
            Err(WorkspaceError::StateLimitExceeded {
                field: "json_bytes",
                ..
            })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_path_json_failure_is_explicit() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let path = PathBuf::from(OsString::from_vec(vec![b'n', b'o', 0xFF]));
        let state = WorkspaceRestoreStateV1 {
            open_tabs: vec![path],
            ..WorkspaceRestoreStateV1::default()
        };
        assert!(matches!(
            state.to_json_pretty(),
            Err(WorkspaceError::CorruptState {
                stage: WorkspaceStage::RestoreEncode,
                ..
            })
        ));
    }

    #[test]
    fn expanded_path_cannot_escape_root_lexically() {
        let state = WorkspaceRestoreStateV1 {
            root: Some(PathBuf::from("/workspace")),
            expanded_directories: vec![PathBuf::from("/workspace/../outside")],
            ..WorkspaceRestoreStateV1::default()
        };
        assert!(matches!(
            state.normalize(),
            Err(WorkspaceError::OutsideWorkspace { .. })
        ));
    }

    #[test]
    fn missing_active_path_is_cleared_without_blocking_other_tabs()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_path("active");
        fs::create_dir_all(&root)?;
        let existing = root.join("exists.md");
        fs::write(&existing, "")?;
        let state = WorkspaceRestoreStateV1 {
            root: Some(root.clone()),
            open_tabs: vec![existing.clone()],
            active_tab: Some(root.join("missing.md")),
            ..WorkspaceRestoreStateV1::default()
        };
        let load = state.normalize()?;
        assert_eq!(load.state().open_tabs, [existing]);
        assert!(load.state().active_tab.is_none());
        assert!(
            load.diagnostics()
                .iter()
                .any(|diagnostic| { diagnostic.kind() == RestoreDiagnosticKind::MissingActiveTab })
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
