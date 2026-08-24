//! Versioned, renderer-neutral application-state payloads.
//!
//! This module only validates and serializes DTOs. The application boundary
//! owns the state path, background writes, corrupt-file backup, and shutdown
//! flush; `umark-ui` never performs persistence I/O.

use std::fmt;

use serde::{Deserialize, Serialize};
use umark_workspace::{
    AutosavePreferences, MAX_RESTORE_JSON_BYTES, WORKSPACE_RESTORE_VERSION, WorkspaceError,
    WorkspaceRestoreStateV1,
};

use crate::shell_state::{SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, ShellUiPreferences};

/// Current schema version for [`PersistedApplicationStateV2`].
pub const APPLICATION_STATE_VERSION: u32 = 2;
/// Historical schema version accepted for deliberate migration.
pub const APPLICATION_STATE_V1_VERSION: u32 = 1;
/// Maximum accepted combined application-state JSON size.
///
/// The application storage boundary enforces the same four-MiB ceiling. The
/// outer schema and shell fields therefore consume part of, rather than add
/// to, the workspace DTO budget.
pub const MAX_APPLICATION_STATE_JSON_BYTES: usize = MAX_RESTORE_JSON_BYTES;
/// Maximum number of tabs restored into renderer sessions on launch.
pub const MAX_APPLICATION_RESTORE_TABS: usize = 100;

/// Shell and workspace state safe to persist between application runs.
///
/// Document text, undo history, recovery payloads, clipboard contents, parse
/// trees, and search results have no fields in this schema.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedApplicationStateV1 {
    /// Must equal [`APPLICATION_STATE_V1_VERSION`].
    pub version: u32,
    /// Renderer-neutral appearance and sidebar preferences.
    pub shell: ShellUiPreferences,
    /// Path-only workspace and tab restore state.
    pub workspace: WorkspaceRestoreStateV1,
}

impl Default for PersistedApplicationStateV1 {
    fn default() -> Self {
        Self {
            version: APPLICATION_STATE_V1_VERSION,
            shell: ShellUiPreferences::default(),
            workspace: WorkspaceRestoreStateV1::default(),
        }
    }
}

impl PersistedApplicationStateV1 {
    /// Encodes a structurally validated state payload as readable JSON.
    ///
    /// # Errors
    ///
    /// Returns a typed error for unsupported versions, invalid sidebar
    /// widths, invalid workspace structure, serialization failure, or an
    /// output larger than [`MAX_APPLICATION_STATE_JSON_BYTES`].
    pub fn to_json_pretty(&self) -> Result<Vec<u8>, ApplicationStateError> {
        self.validate()?;
        let output = serde_json::to_vec_pretty(self)
            .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
        enforce_json_size(output.len())?;
        Ok(output)
    }

    /// Decodes untrusted state without probing the filesystem.
    ///
    /// Missing roots and tab files are resolved later on a blocking restore
    /// path so decoding never delays first-window presentation.
    ///
    /// # Errors
    ///
    /// Returns a typed error when the payload is oversized, malformed, uses an
    /// unsupported version, or violates shell/workspace structural rules.
    pub fn from_json(input: &[u8]) -> Result<Self, ApplicationStateError> {
        enforce_json_size(input.len())?;
        let state: Self = serde_json::from_slice(input)
            .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
        state.validate()?;
        Ok(state)
    }

    /// Validates schema versions, bounded workspace state, and sidebar widths.
    pub fn validate(&self) -> Result<(), ApplicationStateError> {
        if self.version != APPLICATION_STATE_V1_VERSION {
            return Err(ApplicationStateError::UnsupportedVersion {
                actual: self.version,
                expected: APPLICATION_STATE_V1_VERSION,
            });
        }
        validate_common(&self.shell, &self.workspace)
    }
}

/// Current application-state payload with explicit autosave preferences.
///
/// The schema remains path-only: untitled document contents and Recovery
/// payloads are deliberately stored by the separate Recovery subsystem.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedApplicationStateV2 {
    /// Must equal [`APPLICATION_STATE_VERSION`].
    pub version: u32,
    /// Renderer-neutral appearance and sidebar preferences.
    pub shell: ShellUiPreferences,
    /// Validated application autosave policy.
    pub autosave: AutosavePreferences,
    /// Path-only workspace and file-backed tab restore state.
    pub workspace: WorkspaceRestoreStateV1,
}

impl Default for PersistedApplicationStateV2 {
    fn default() -> Self {
        Self {
            version: APPLICATION_STATE_VERSION,
            shell: ShellUiPreferences::default(),
            autosave: AutosavePreferences::default(),
            workspace: WorkspaceRestoreStateV1::default(),
        }
    }
}

impl PersistedApplicationStateV2 {
    /// Encodes a validated version-2 state payload as readable JSON.
    pub fn to_json_pretty(&self) -> Result<Vec<u8>, ApplicationStateError> {
        self.validate()?;
        let output = serde_json::to_vec_pretty(self)
            .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
        enforce_json_size(output.len())?;
        Ok(output)
    }

    /// Decodes version 2 or deliberately migrates a valid version-1 payload.
    ///
    /// Version 1 receives [`AutosavePreferences::default`]. Unknown versions
    /// fail closed; malformed fields are never silently replaced.
    pub fn from_json(input: &[u8]) -> Result<Self, ApplicationStateError> {
        enforce_json_size(input.len())?;
        let envelope: ApplicationStateVersionEnvelope = serde_json::from_slice(input)
            .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
        match envelope.version {
            APPLICATION_STATE_V1_VERSION => {
                let previous: PersistedApplicationStateV1 = serde_json::from_slice(input)
                    .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
                previous.validate()?;
                Ok(Self {
                    version: APPLICATION_STATE_VERSION,
                    shell: previous.shell,
                    autosave: AutosavePreferences::default(),
                    workspace: previous.workspace,
                })
            }
            APPLICATION_STATE_VERSION => {
                let state: Self = serde_json::from_slice(input)
                    .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
                state.validate()?;
                Ok(state)
            }
            actual => Err(ApplicationStateError::UnsupportedVersion {
                actual,
                expected: APPLICATION_STATE_VERSION,
            }),
        }
    }

    /// Validates all bounded fields without probing the filesystem.
    pub fn validate(&self) -> Result<(), ApplicationStateError> {
        if self.version != APPLICATION_STATE_VERSION {
            return Err(ApplicationStateError::UnsupportedVersion {
                actual: self.version,
                expected: APPLICATION_STATE_VERSION,
            });
        }
        self.autosave.validate().map_err(|error| {
            ApplicationStateError::InvalidAutosavePreferences(error.to_string())
        })?;
        validate_common(&self.shell, &self.workspace)
    }
}

#[derive(Deserialize)]
struct ApplicationStateVersionEnvelope {
    version: u32,
}

fn validate_common(
    shell: &ShellUiPreferences,
    workspace: &WorkspaceRestoreStateV1,
) -> Result<(), ApplicationStateError> {
    if workspace.version != WORKSPACE_RESTORE_VERSION {
        return Err(ApplicationStateError::Workspace(
            WorkspaceError::UnsupportedStateVersion {
                version: workspace.version,
                expected: WORKSPACE_RESTORE_VERSION,
            },
        ));
    }
    validate_sidebar_width("left_sidebar_width", shell.left_sidebar_width)?;
    validate_sidebar_width("right_sidebar_width", shell.right_sidebar_width)?;
    if workspace.open_tabs.len() > MAX_APPLICATION_RESTORE_TABS {
        return Err(ApplicationStateError::FieldLimitExceeded {
            field: "workspace.open_tabs",
            actual: workspace.open_tabs.len(),
            limit: MAX_APPLICATION_RESTORE_TABS,
        });
    }

    // `to_json_pretty` performs Workspace Core's structural validation
    // without filesystem probing. Discarding these temporary schema bytes
    // does not materialize or serialize document contents because the DTO
    // only contains bounded paths.
    workspace
        .to_json_pretty()
        .map(|_| ())
        .map_err(ApplicationStateError::Workspace)
}

fn enforce_json_size(actual: usize) -> Result<(), ApplicationStateError> {
    if actual > MAX_APPLICATION_STATE_JSON_BYTES {
        return Err(ApplicationStateError::PayloadTooLarge {
            actual,
            limit: MAX_APPLICATION_STATE_JSON_BYTES,
        });
    }
    Ok(())
}

fn validate_sidebar_width(
    field: &'static str,
    requested: f32,
) -> Result<(), ApplicationStateError> {
    if !requested.is_finite() || !(SIDEBAR_MIN_WIDTH..=SIDEBAR_MAX_WIDTH).contains(&requested) {
        return Err(ApplicationStateError::InvalidSidebarWidth { field, requested });
    }
    Ok(())
}

/// Failure while validating or serializing application restore state.
#[derive(Clone, Debug, PartialEq)]
pub enum ApplicationStateError {
    /// The outer application-state schema version is unsupported.
    UnsupportedVersion {
        /// Version found in the payload.
        actual: u32,
        /// Version accepted by this build.
        expected: u32,
    },
    /// The JSON payload exceeded the bounded state budget.
    PayloadTooLarge {
        /// Observed byte count.
        actual: usize,
        /// Maximum accepted byte count.
        limit: usize,
    },
    /// A persisted sidebar width was non-finite or outside product bounds.
    InvalidSidebarWidth {
        /// Name of the rejected DTO field.
        field: &'static str,
        /// Rejected logical-pixel value.
        requested: f32,
    },
    /// Autosave preferences violated their bounded delay contract.
    InvalidAutosavePreferences(String),
    /// A bounded restore collection exceeded the renderer-session limit.
    FieldLimitExceeded {
        /// Name of the rejected DTO field.
        field: &'static str,
        /// Observed item count.
        actual: usize,
        /// Maximum accepted item count.
        limit: usize,
    },
    /// JSON syntax or data-model decoding failed.
    InvalidJson(String),
    /// Workspace Core rejected the embedded restore DTO.
    Workspace(WorkspaceError),
}

impl fmt::Display for ApplicationStateError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion { actual, expected } => write!(
                formatter,
                "unsupported application state version {actual}; expected {expected}"
            ),
            Self::PayloadTooLarge { actual, limit } => write!(
                formatter,
                "application state has {actual} bytes and exceeds the {limit}-byte limit"
            ),
            Self::InvalidSidebarWidth { field, requested } => write!(
                formatter,
                "application state field {field} has invalid sidebar width {requested}"
            ),
            Self::InvalidAutosavePreferences(message) => {
                write!(
                    formatter,
                    "application autosave preferences are invalid: {message}"
                )
            }
            Self::FieldLimitExceeded {
                field,
                actual,
                limit,
            } => write!(
                formatter,
                "application state field {field} has {actual} items and exceeds the {limit}-item limit"
            ),
            Self::InvalidJson(message) => {
                write!(formatter, "application state JSON is invalid: {message}")
            }
            Self::Workspace(error) => {
                write!(formatter, "workspace restore state is invalid: {error}")
            }
        }
    }
}

impl std::error::Error for ApplicationStateError {}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::shell_state::ThemePreference;

    #[test]
    fn state_roundtrip_preserves_shell_and_path_only_workspace_fields()
    -> Result<(), ApplicationStateError> {
        let state = PersistedApplicationStateV1 {
            shell: ShellUiPreferences {
                theme_preference: ThemePreference::CatppuccinMacchiato,
                left_sidebar_visible: false,
                left_sidebar_width: 260.0,
                right_sidebar_visible: true,
                right_sidebar_width: 240.0,
            },
            workspace: WorkspaceRestoreStateV1 {
                root: Some(PathBuf::from("/workspace")),
                expanded_directories: vec![PathBuf::from("/workspace/notes")],
                open_tabs: vec![PathBuf::from("/workspace/notes/one.md")],
                active_tab: Some(PathBuf::from("/workspace/notes/one.md")),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        };

        let encoded = state.to_json_pretty()?;
        let decoded = PersistedApplicationStateV1::from_json(&encoded)?;
        assert_eq!(decoded, state);
        Ok(())
    }

    #[test]
    fn version_two_roundtrip_preserves_explicit_autosave_preferences()
    -> Result<(), Box<dyn std::error::Error>> {
        let state = PersistedApplicationStateV2 {
            autosave: AutosavePreferences::try_new(false, 1_250)?,
            shell: ShellUiPreferences {
                theme_preference: ThemePreference::CatppuccinMacchiato,
                left_sidebar_visible: false,
                ..ShellUiPreferences::default()
            },
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![PathBuf::from("/workspace/note.md")],
                active_tab: Some(PathBuf::from("/workspace/note.md")),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV2::default()
        };

        let encoded = state.to_json_pretty()?;
        let decoded = PersistedApplicationStateV2::from_json(&encoded)?;
        assert_eq!(decoded, state);
        assert!(!decoded.autosave.enabled);
        assert_eq!(decoded.autosave.delay_ms, 1_250);
        Ok(())
    }

    #[test]
    fn version_one_migrates_to_version_two_with_safe_autosave_defaults()
    -> Result<(), Box<dyn std::error::Error>> {
        let previous = PersistedApplicationStateV1 {
            shell: ShellUiPreferences {
                right_sidebar_visible: false,
                ..ShellUiPreferences::default()
            },
            workspace: WorkspaceRestoreStateV1 {
                root: Some(PathBuf::from("/workspace")),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        };

        let migrated = PersistedApplicationStateV2::from_json(&previous.to_json_pretty()?)?;
        assert_eq!(migrated.version, APPLICATION_STATE_VERSION);
        assert_eq!(migrated.shell, previous.shell);
        assert_eq!(migrated.workspace, previous.workspace);
        assert_eq!(migrated.autosave, AutosavePreferences::default());
        Ok(())
    }

    #[test]
    fn invalid_or_unknown_version_two_autosave_fields_fail_closed()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut invalid_delay = serde_json::to_value(PersistedApplicationStateV2::default())?;
        invalid_delay["autosave"]["delay_ms"] = serde_json::json!(1);
        assert!(matches!(
            PersistedApplicationStateV2::from_json(&serde_json::to_vec(&invalid_delay)?),
            Err(ApplicationStateError::InvalidJson(_))
                | Err(ApplicationStateError::InvalidAutosavePreferences(_))
        ));

        let mut unknown_field = serde_json::to_value(PersistedApplicationStateV2::default())?;
        unknown_field["autosave"]["future_policy"] = serde_json::json!(true);
        assert!(matches!(
            PersistedApplicationStateV2::from_json(&serde_json::to_vec(&unknown_field)?),
            Err(ApplicationStateError::InvalidJson(_))
        ));

        let mut unknown_version = serde_json::to_value(PersistedApplicationStateV2::default())?;
        unknown_version["version"] = serde_json::json!(99);
        assert!(matches!(
            PersistedApplicationStateV2::from_json(&serde_json::to_vec(&unknown_version)?),
            Err(ApplicationStateError::UnsupportedVersion { actual: 99, .. })
        ));
        Ok(())
    }

    #[test]
    fn unsupported_outer_and_workspace_versions_are_typed_errors() {
        let outer = PersistedApplicationStateV1 {
            version: APPLICATION_STATE_VERSION + 1,
            ..PersistedApplicationStateV1::default()
        };
        assert!(matches!(
            outer.validate(),
            Err(ApplicationStateError::UnsupportedVersion { .. })
        ));

        let workspace = PersistedApplicationStateV1 {
            workspace: WorkspaceRestoreStateV1 {
                version: WORKSPACE_RESTORE_VERSION + 1,
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        };
        assert!(matches!(
            workspace.validate(),
            Err(ApplicationStateError::Workspace(
                WorkspaceError::UnsupportedStateVersion { .. }
            ))
        ));
    }

    #[test]
    fn corrupt_unknown_and_oversized_payloads_fail_closed() {
        assert!(matches!(
            PersistedApplicationStateV1::from_json(b"{not-json"),
            Err(ApplicationStateError::InvalidJson(_))
        ));
        let unknown = br#"{
            "version":1,
            "shell":{
                "theme_preference":"system",
                "left_sidebar_visible":true,
                "left_sidebar_width":236.0,
                "right_sidebar_visible":true,
                "right_sidebar_width":220.0,
                "future":true
            },
            "workspace":{
                "version":1,
                "root":null,
                "expanded_directories":[],
                "open_tabs":[],
                "active_tab":null
            }
        }"#;
        assert!(matches!(
            PersistedApplicationStateV1::from_json(unknown),
            Err(ApplicationStateError::InvalidJson(_))
        ));
        let oversized = vec![b' '; MAX_APPLICATION_STATE_JSON_BYTES + 1];
        assert!(matches!(
            PersistedApplicationStateV1::from_json(&oversized),
            Err(ApplicationStateError::PayloadTooLarge { .. })
        ));
    }

    #[test]
    fn invalid_sidebar_widths_are_not_silently_clamped() {
        let mut state = PersistedApplicationStateV1::default();
        state.shell.left_sidebar_width = SIDEBAR_MIN_WIDTH - 1.0;
        assert!(matches!(
            state.validate(),
            Err(ApplicationStateError::InvalidSidebarWidth {
                field: "left_sidebar_width",
                ..
            })
        ));
    }

    #[test]
    fn application_restore_limits_tabs_below_workspace_storage_limit() {
        let mut state = PersistedApplicationStateV1::default();
        state.workspace.open_tabs = (0..=MAX_APPLICATION_RESTORE_TABS)
            .map(|index| PathBuf::from(format!("/loose/{index}.md")))
            .collect();
        assert!(matches!(
            state.validate(),
            Err(ApplicationStateError::FieldLimitExceeded {
                field: "workspace.open_tabs",
                actual,
                limit: MAX_APPLICATION_RESTORE_TABS,
            }) if actual == MAX_APPLICATION_RESTORE_TABS + 1
        ));
    }

    #[test]
    fn schema_has_no_document_undo_or_clipboard_payload_fields() -> Result<(), serde_json::Error> {
        let value = serde_json::to_value(PersistedApplicationStateV2::default())?;
        let text = value.to_string();
        for forbidden in [
            "document_text",
            "document_content",
            "undo",
            "clipboard",
            "search_results",
            "syntax_tree",
        ] {
            assert!(
                !text.contains(forbidden),
                "serialized forbidden field {forbidden}"
            );
        }
        Ok(())
    }
}
