//! Versioned, renderer-neutral application-state payloads.
//!
//! This module only validates and serializes DTOs. The application boundary
//! owns the state path, background writes, corrupt-file backup, and shutdown
//! flush; `umark-ui` never performs persistence I/O.

use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use umark_assets::AttachmentPolicy;
use umark_document::RecoveryId;
use umark_workspace::{
    AutosavePreferences, MAX_RESTORE_JSON_BYTES, WORKSPACE_RESTORE_VERSION, WorkspaceError,
    WorkspaceRestoreStateV1,
};

use crate::shell_state::{SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH, ShellUiPreferences};

/// Current schema version for [`PersistedApplicationStateV4`].
pub const APPLICATION_STATE_VERSION: u32 = 4;
/// Historical schema version accepted for deliberate migration.
pub const APPLICATION_STATE_V1_VERSION: u32 = 1;
/// Historical version that introduced autosave preferences.
pub const APPLICATION_STATE_V2_VERSION: u32 = 2;
/// Historical version that introduced per-document Source/Preview state.
pub const APPLICATION_STATE_V3_VERSION: u32 = 3;
/// Maximum accepted combined application-state JSON size.
///
/// The application storage boundary enforces the same four-MiB ceiling. The
/// outer schema and shell fields therefore consume part of, rather than add
/// to, the workspace DTO budget.
pub const MAX_APPLICATION_STATE_JSON_BYTES: usize = MAX_RESTORE_JSON_BYTES;
/// Maximum number of tabs restored into renderer sessions on launch.
pub const MAX_APPLICATION_RESTORE_TABS: usize = 100;
/// Maximum number of per-document view records accepted from persisted state.
pub const MAX_PERSISTED_DOCUMENT_VIEWS: usize = MAX_APPLICATION_RESTORE_TABS;
/// Smallest user-owned Source/Preview split ratio.
pub const MIN_PERSISTED_SPLIT_RATIO: f32 = 0.25;
/// Largest user-owned Source/Preview split ratio.
pub const MAX_PERSISTED_SPLIT_RATIO: f32 = 0.75;
/// Default equal Source/Preview split ratio.
pub const DEFAULT_PERSISTED_SPLIT_RATIO: f32 = 0.5;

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
    /// Must equal [`APPLICATION_STATE_V2_VERSION`].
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
            version: APPLICATION_STATE_V2_VERSION,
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
                    version: APPLICATION_STATE_V2_VERSION,
                    shell: previous.shell,
                    autosave: AutosavePreferences::default(),
                    workspace: previous.workspace,
                })
            }
            APPLICATION_STATE_V2_VERSION => {
                let state: Self = serde_json::from_slice(input)
                    .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
                state.validate()?;
                Ok(state)
            }
            actual => Err(ApplicationStateError::UnsupportedVersion {
                actual,
                expected: APPLICATION_STATE_V2_VERSION,
            }),
        }
    }

    /// Validates all bounded fields without probing the filesystem.
    pub fn validate(&self) -> Result<(), ApplicationStateError> {
        if self.version != APPLICATION_STATE_V2_VERSION {
            return Err(ApplicationStateError::UnsupportedVersion {
                actual: self.version,
                expected: APPLICATION_STATE_V2_VERSION,
            });
        }
        self.autosave.validate().map_err(|error| {
            ApplicationStateError::InvalidAutosavePreferences(error.to_string())
        })?;
        validate_common(&self.shell, &self.workspace)
    }
}

/// Persisted product surface for one Ready document tab.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistedDocumentViewMode {
    /// Source-driven Rich Editor surface.
    #[default]
    Edit,
    /// Native Markdown Preview only.
    Preview,
    /// Source Editor and Native Preview side by side.
    Split,
}

/// Last authoritative pane for Split current-heading and narrow-window policy.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistedSplitFocus {
    /// Source selection owns the current heading and narrow fallback.
    #[default]
    Source,
    /// Preview visibility owns the current heading and narrow fallback.
    Preview,
}

/// Persisted insertion affinity for one UTF-8 text anchor.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistedAnchorBias {
    /// Remain before text inserted at this position.
    Before,
    /// Remain after text inserted at this position.
    #[default]
    After,
}

/// One persisted directional-selection endpoint.
///
/// The byte offset uses `u64` so the JSON representation is independent of
/// the architecture running Umark. The shell must perform a checked `usize`
/// conversion and validate the resulting UTF-8 boundary against the loaded
/// document before applying it.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedTextAnchor {
    /// Canonical UTF-8 byte offset in the saved document view.
    pub utf8_offset: u64,
    /// Insertion affinity retained independently for each endpoint.
    pub bias: PersistedAnchorBias,
}

/// Directional persisted selection that preserves anchor/head order and bias.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedTextSelection {
    /// Fixed endpoint from which the selection was extended.
    pub anchor: PersistedTextAnchor,
    /// Active caret endpoint.
    pub head: PersistedTextAnchor,
}

/// A finite, normalized Source/Preview split ratio.
///
/// Finite inputs are clamped to [`MIN_PERSISTED_SPLIT_RATIO`] through
/// [`MAX_PERSISTED_SPLIT_RATIO`]. Non-finite inputs fail closed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct PersistedSplitRatio(f32);

impl PersistedSplitRatio {
    /// Creates a finite ratio, clamped to the supported panel range.
    ///
    /// # Errors
    ///
    /// Returns [`ApplicationStateError::InvalidNumericField`] for NaN or
    /// infinity.
    pub fn try_new(requested: f32) -> Result<Self, ApplicationStateError> {
        if !requested.is_finite() {
            return Err(ApplicationStateError::InvalidNumericField {
                field: "document_views.split_ratio",
                requested,
            });
        }
        Ok(Self(requested.clamp(
            MIN_PERSISTED_SPLIT_RATIO,
            MAX_PERSISTED_SPLIT_RATIO,
        )))
    }

    /// Returns the normalized ratio in the inclusive supported range.
    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }
}

impl Default for PersistedSplitRatio {
    fn default() -> Self {
        Self(DEFAULT_PERSISTED_SPLIT_RATIO)
    }
}

impl<'de> Deserialize<'de> for PersistedSplitRatio {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let requested = f32::deserialize(deserializer)?;
        Self::try_new(requested).map_err(serde::de::Error::custom)
    }
}

/// Persisted Source Editor no-wrap scroll position in logical pixels.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedSourceScrollPosition {
    /// Finite, non-negative horizontal distance from the line start.
    pub offset_x: f32,
    /// Finite, non-negative distance from the document top.
    pub offset_y: f32,
}

impl PersistedSourceScrollPosition {
    /// Creates a checked logical-pixel scroll position.
    ///
    /// # Errors
    ///
    /// Returns [`ApplicationStateError::InvalidNumericField`] for a negative
    /// or non-finite position.
    pub fn try_new(offset_x: f32, offset_y: f32) -> Result<Self, ApplicationStateError> {
        validate_finite_non_negative("document_views.source_scroll.offset_x", offset_x)?;
        validate_finite_non_negative("document_views.source_scroll.offset_y", offset_y)?;
        Ok(Self { offset_x, offset_y })
    }
}

/// Preview scroll position anchored to one semantic top-level render item.
///
/// The item index uses `u64`; the shell converts it to `usize` with overflow
/// checking after a current render document is available.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedPreviewScrollPosition {
    /// Zero-based top-level semantic item index.
    pub item_index: u64,
    /// Finite, non-negative logical-pixel offset within that item.
    pub offset_within_item: f32,
}

/// Source-stable scroll anchor for the Rich Editor projection.
///
/// The source anchor identifies the projected block while the block-local
/// logical-pixel offset retains its vertical position. The shell validates the
/// source boundary against the accepted projection before applying it.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedRichScrollAnchor {
    /// Stable source anchor for the projected block.
    pub source_anchor: PersistedTextAnchor,
    /// Finite, non-negative logical-pixel offset within the projected block.
    pub offset_within_block: f32,
}

impl PersistedRichScrollAnchor {
    /// Creates a checked source-stable Rich Editor scroll anchor.
    ///
    /// # Errors
    ///
    /// Returns [`ApplicationStateError::InvalidNumericField`] when the
    /// block-local logical-pixel offset is negative or non-finite.
    pub fn try_new(
        source_anchor: PersistedTextAnchor,
        offset_within_block: f32,
    ) -> Result<Self, ApplicationStateError> {
        validate_finite_non_negative(
            "document_views.rich_scroll_anchor.offset_within_block",
            offset_within_block,
        )?;
        Ok(Self {
            source_anchor,
            offset_within_block,
        })
    }
}

impl PersistedPreviewScrollPosition {
    /// Creates a checked semantic preview position.
    ///
    /// # Errors
    ///
    /// Returns [`ApplicationStateError::InvalidNumericField`] for a negative
    /// or non-finite item offset.
    pub fn try_new(
        item_index: u64,
        offset_within_item: f32,
    ) -> Result<Self, ApplicationStateError> {
        validate_finite_non_negative(
            "document_views.preview_scroll.offset_within_item",
            offset_within_item,
        )?;
        Ok(Self {
            item_index,
            offset_within_item,
        })
    }
}

/// Stable file/Recovery identity for persisted presentation state.
///
/// It contains view geometry and offsets only. Document text, parse trees,
/// search results, and undo history are deliberately absent.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PersistedDocumentViewIdentity {
    /// A file-backed tab restored through the workspace open-tab path list.
    File {
        /// Display path matched exactly against `workspace.open_tabs`.
        path: PathBuf,
    },
    /// An Untitled/Recovery tab associated with its stable Recovery slot.
    Recovery {
        /// Lowercase hexadecimal [`RecoveryId`] representation.
        recovery_id: String,
    },
}

impl PersistedDocumentViewIdentity {
    /// Creates a file-backed presentation identity.
    #[must_use]
    pub const fn file(path: PathBuf) -> Self {
        Self::File { path }
    }

    /// Creates a pathless presentation identity from its stable Recovery slot.
    #[must_use]
    pub fn recovery(recovery_id: RecoveryId) -> Self {
        Self::Recovery {
            recovery_id: recovery_id.to_hex(),
        }
    }

    /// Returns the file path for a file-backed identity.
    #[must_use]
    pub const fn file_path(&self) -> Option<&PathBuf> {
        match self {
            Self::File { path } => Some(path),
            Self::Recovery { .. } => None,
        }
    }

    /// Parses the stable Recovery slot for a pathless identity.
    pub fn parsed_recovery_id(&self) -> Result<Option<RecoveryId>, ApplicationStateError> {
        match self {
            Self::File { .. } => Ok(None),
            Self::Recovery { recovery_id } => {
                RecoveryId::from_hex(recovery_id)
                    .map(Some)
                    .map_err(|error| {
                        ApplicationStateError::InvalidDocumentViewIdentity(error.to_string())
                    })
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedDocumentViewState {
    /// Stable file or Recovery identity for the renderer session.
    pub identity: PersistedDocumentViewIdentity,
    /// User-selected Edit, Preview, or Split product surface.
    #[serde(default)]
    pub mode: PersistedDocumentViewMode,
    /// Last authoritative pane retained independently of the selected mode.
    pub split_focus: PersistedSplitFocus,
    /// Normalized Source width as a fraction of the split content width.
    pub split_ratio: PersistedSplitRatio,
    /// Source Editor scroll position.
    pub source_scroll: PersistedSourceScrollPosition,
    /// Semantic Native Preview scroll position.
    pub preview_scroll: PersistedPreviewScrollPosition,
    /// Directional Source Editor text selection.
    pub source_selection: PersistedTextSelection,
    /// Directional Rich Editor text selection, independent from Source.
    pub rich_selection: PersistedTextSelection,
    /// Source-stable Rich Editor scroll position, when one was captured.
    pub rich_scroll_anchor: Option<PersistedRichScrollAnchor>,
    /// Source UTF-8 offset of the last current Outline heading, when known.
    pub outline_heading_utf8_offset: Option<u64>,
}

impl PersistedDocumentViewState {
    /// Creates default Edit-mode presentation state for `path`.
    #[must_use]
    pub fn edit_default(path: PathBuf) -> Self {
        Self {
            identity: PersistedDocumentViewIdentity::file(path),
            mode: PersistedDocumentViewMode::Edit,
            split_focus: PersistedSplitFocus::Source,
            split_ratio: PersistedSplitRatio::default(),
            source_scroll: PersistedSourceScrollPosition::default(),
            preview_scroll: PersistedPreviewScrollPosition::default(),
            source_selection: PersistedTextSelection::default(),
            rich_selection: PersistedTextSelection::default(),
            rich_scroll_anchor: None,
            outline_heading_utf8_offset: None,
        }
    }

    /// Creates default Edit-mode presentation state for an Untitled/Recovery tab.
    #[must_use]
    pub fn edit_default_recovery(recovery_id: RecoveryId) -> Self {
        Self {
            identity: PersistedDocumentViewIdentity::recovery(recovery_id),
            mode: PersistedDocumentViewMode::Edit,
            split_focus: PersistedSplitFocus::Source,
            split_ratio: PersistedSplitRatio::default(),
            source_scroll: PersistedSourceScrollPosition::default(),
            preview_scroll: PersistedPreviewScrollPosition::default(),
            source_selection: PersistedTextSelection::default(),
            rich_selection: PersistedTextSelection::default(),
            rich_scroll_anchor: None,
            outline_heading_utf8_offset: None,
        }
    }

    fn validate(&self) -> Result<(), ApplicationStateError> {
        validate_finite_non_negative(
            "document_views.source_scroll.offset_x",
            self.source_scroll.offset_x,
        )?;
        validate_finite_non_negative(
            "document_views.source_scroll.offset_y",
            self.source_scroll.offset_y,
        )?;
        validate_finite_non_negative(
            "document_views.preview_scroll.offset_within_item",
            self.preview_scroll.offset_within_item,
        )?;
        if let Some(anchor) = self.rich_scroll_anchor {
            validate_finite_non_negative(
                "document_views.rich_scroll_anchor.offset_within_block",
                anchor.offset_within_block,
            )?;
        }
        Ok(())
    }
}

/// Version-3 product surface retained solely for exact migration.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PersistedDocumentViewModeV3 {
    /// Historical formal Source Editor surface.
    #[default]
    Source,
    /// Native Markdown Preview only.
    Preview,
    /// Source Editor and Native Preview side by side.
    Split,
}

/// Historical version-3 per-document presentation state.
///
/// This DTO intentionally stays source-compatible with bytes written before
/// the Rich Editor became the product Edit surface. New callers must use
/// [`PersistedDocumentViewState`].
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedDocumentViewStateV3 {
    /// Stable file or Recovery identity for the renderer session.
    pub identity: PersistedDocumentViewIdentity,
    /// Historical Source, Preview, or Split product surface.
    pub mode: PersistedDocumentViewModeV3,
    /// Last authoritative Source/Preview pane.
    pub split_focus: PersistedSplitFocus,
    /// Normalized Source width as a fraction of the split content width.
    pub split_ratio: PersistedSplitRatio,
    /// Source Editor scroll position.
    pub source_scroll: PersistedSourceScrollPosition,
    /// Semantic Native Preview scroll position.
    pub preview_scroll: PersistedPreviewScrollPosition,
    /// Historical Source Editor directional selection.
    pub selection: PersistedTextSelection,
    /// Source UTF-8 offset of the last current Outline heading, when known.
    pub outline_heading_utf8_offset: Option<u64>,
}

impl PersistedDocumentViewStateV3 {
    /// Creates the historical default Source presentation for a file.
    #[must_use]
    pub fn source_default(path: PathBuf) -> Self {
        Self {
            identity: PersistedDocumentViewIdentity::file(path),
            mode: PersistedDocumentViewModeV3::Source,
            split_focus: PersistedSplitFocus::Source,
            split_ratio: PersistedSplitRatio::default(),
            source_scroll: PersistedSourceScrollPosition::default(),
            preview_scroll: PersistedPreviewScrollPosition::default(),
            selection: PersistedTextSelection::default(),
            outline_heading_utf8_offset: None,
        }
    }

    /// Creates the historical default Source presentation for Recovery state.
    #[must_use]
    pub fn source_default_recovery(recovery_id: RecoveryId) -> Self {
        Self {
            identity: PersistedDocumentViewIdentity::recovery(recovery_id),
            mode: PersistedDocumentViewModeV3::Source,
            split_focus: PersistedSplitFocus::Source,
            split_ratio: PersistedSplitRatio::default(),
            source_scroll: PersistedSourceScrollPosition::default(),
            preview_scroll: PersistedPreviewScrollPosition::default(),
            selection: PersistedTextSelection::default(),
            outline_heading_utf8_offset: None,
        }
    }

    fn validate(&self) -> Result<(), ApplicationStateError> {
        validate_finite_non_negative(
            "document_views.source_scroll.offset_x",
            self.source_scroll.offset_x,
        )?;
        validate_finite_non_negative(
            "document_views.source_scroll.offset_y",
            self.source_scroll.offset_y,
        )?;
        validate_finite_non_negative(
            "document_views.preview_scroll.offset_within_item",
            self.preview_scroll.offset_within_item,
        )
    }
}

/// Historical application-state payload with Source/Preview view state.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedApplicationStateV3 {
    /// Must equal [`APPLICATION_STATE_V3_VERSION`].
    pub version: u32,
    /// Renderer-neutral appearance and sidebar preferences.
    pub shell: ShellUiPreferences,
    /// Validated application autosave policy.
    pub autosave: AutosavePreferences,
    /// Path-only workspace and file-backed tab restore state.
    pub workspace: WorkspaceRestoreStateV1,
    /// Historical per-document Source/Preview state.
    pub document_views: Vec<PersistedDocumentViewStateV3>,
}

impl Default for PersistedApplicationStateV3 {
    fn default() -> Self {
        Self {
            version: APPLICATION_STATE_V3_VERSION,
            shell: ShellUiPreferences::default(),
            autosave: AutosavePreferences::default(),
            workspace: WorkspaceRestoreStateV1::default(),
            document_views: Vec::new(),
        }
    }
}

impl PersistedApplicationStateV3 {
    /// Encodes an exact, validated version-3 payload as readable JSON.
    ///
    /// # Errors
    ///
    /// Returns a typed error for invalid state, serialization failure, or an
    /// oversized result.
    pub fn to_json_pretty(&self) -> Result<Vec<u8>, ApplicationStateError> {
        self.validate()?;
        let output = serde_json::to_vec_pretty(self)
            .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
        enforce_json_size(output.len())?;
        Ok(output)
    }

    /// Decodes version 3 or deliberately migrates valid version 1 and 2 data.
    ///
    /// # Errors
    ///
    /// Returns a typed error for malformed, oversized, unsupported, or
    /// structurally invalid input.
    pub fn from_json(input: &[u8]) -> Result<Self, ApplicationStateError> {
        enforce_json_size(input.len())?;
        let envelope: ApplicationStateVersionEnvelope = serde_json::from_slice(input)
            .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
        let state = match envelope.version {
            APPLICATION_STATE_V1_VERSION => {
                let previous: PersistedApplicationStateV1 = decode_json(input)?;
                previous.validate()?;
                Self {
                    version: APPLICATION_STATE_V3_VERSION,
                    shell: previous.shell,
                    autosave: AutosavePreferences::default(),
                    workspace: previous.workspace,
                    document_views: Vec::new(),
                }
            }
            APPLICATION_STATE_V2_VERSION => {
                let previous: PersistedApplicationStateV2 = decode_json(input)?;
                previous.validate()?;
                Self {
                    version: APPLICATION_STATE_V3_VERSION,
                    shell: previous.shell,
                    autosave: previous.autosave,
                    workspace: previous.workspace,
                    document_views: Vec::new(),
                }
            }
            APPLICATION_STATE_V3_VERSION => {
                let state: Self = decode_json(input)?;
                state.validate()?;
                state
            }
            actual => {
                return Err(ApplicationStateError::UnsupportedVersion {
                    actual,
                    expected: APPLICATION_STATE_V3_VERSION,
                });
            }
        };
        state.validate()?;
        Ok(state)
    }

    /// Validates all bounded version-3 fields without probing the filesystem.
    ///
    /// # Errors
    ///
    /// Returns a typed error for any schema, geometry, identity, or collection
    /// invariant violation.
    pub fn validate(&self) -> Result<(), ApplicationStateError> {
        if self.version != APPLICATION_STATE_V3_VERSION {
            return Err(ApplicationStateError::UnsupportedVersion {
                actual: self.version,
                expected: APPLICATION_STATE_V3_VERSION,
            });
        }
        validate_autosave(&self.autosave)?;
        validate_document_view_limit(self.document_views.len())?;
        validate_common(&self.shell, &self.workspace)?;
        validate_document_views_v3(&self.workspace, &self.document_views)
    }
}

/// Current application-state payload with Edit/Preview/Split presentation.
///
/// Version 4 remains content-free. Source and Rich selections are independent,
/// Rich scroll is source-anchored, and parse/projection state is never saved.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedApplicationStateV4 {
    /// Must equal [`APPLICATION_STATE_VERSION`].
    pub version: u32,
    /// Renderer-neutral appearance and sidebar preferences.
    pub shell: ShellUiPreferences,
    /// Validated application autosave policy.
    pub autosave: AutosavePreferences,
    /// Renderer-neutral attachment behavior. Temporary resource paths are not
    /// part of this policy or this state file.
    #[serde(default)]
    pub attachment_policy: AttachmentPolicy,
    /// Path-only workspace and file-backed tab restore state.
    pub workspace: WorkspaceRestoreStateV1,
    /// File- or Recovery-keyed Edit/Preview/Split state.
    pub document_views: Vec<PersistedDocumentViewState>,
}

impl Default for PersistedApplicationStateV4 {
    fn default() -> Self {
        Self {
            version: APPLICATION_STATE_VERSION,
            shell: ShellUiPreferences::default(),
            autosave: AutosavePreferences::default(),
            attachment_policy: AttachmentPolicy::default(),
            workspace: WorkspaceRestoreStateV1::default(),
            document_views: Vec::new(),
        }
    }
}

impl PersistedApplicationStateV4 {
    /// Encodes a validated version-4 state payload as readable JSON.
    ///
    /// # Errors
    ///
    /// Returns a typed error for invalid state, serialization failure, or an
    /// oversized result.
    pub fn to_json_pretty(&self) -> Result<Vec<u8>, ApplicationStateError> {
        self.validate()?;
        let output = serde_json::to_vec_pretty(self)
            .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
        enforce_json_size(output.len())?;
        Ok(output)
    }

    /// Decodes version 4 or deliberately migrates valid versions 1 through 3.
    ///
    /// Version-3 Source mode becomes Edit. Its sole Source selection seeds
    /// both independent version-4 selections so the upgrade preserves the
    /// user's location without coupling later Source and Rich movement.
    ///
    /// # Errors
    ///
    /// Returns a typed error for malformed, oversized, unsupported, or
    /// structurally invalid input.
    pub fn from_json(input: &[u8]) -> Result<Self, ApplicationStateError> {
        enforce_json_size(input.len())?;
        let envelope: ApplicationStateVersionEnvelope = serde_json::from_slice(input)
            .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))?;
        let state = match envelope.version {
            APPLICATION_STATE_V1_VERSION => {
                let previous: PersistedApplicationStateV1 = decode_json(input)?;
                previous.validate()?;
                Self {
                    version: APPLICATION_STATE_VERSION,
                    shell: previous.shell,
                    autosave: AutosavePreferences::default(),
                    attachment_policy: AttachmentPolicy::default(),
                    workspace: previous.workspace,
                    document_views: Vec::new(),
                }
            }
            APPLICATION_STATE_V2_VERSION => {
                let previous: PersistedApplicationStateV2 = decode_json(input)?;
                previous.validate()?;
                Self {
                    version: APPLICATION_STATE_VERSION,
                    shell: previous.shell,
                    autosave: previous.autosave,
                    attachment_policy: AttachmentPolicy::default(),
                    workspace: previous.workspace,
                    document_views: Vec::new(),
                }
            }
            APPLICATION_STATE_V3_VERSION => {
                let previous: PersistedApplicationStateV3 = decode_json(input)?;
                previous.validate()?;
                Self {
                    version: APPLICATION_STATE_VERSION,
                    shell: previous.shell,
                    autosave: previous.autosave,
                    attachment_policy: AttachmentPolicy::default(),
                    workspace: previous.workspace,
                    document_views: previous
                        .document_views
                        .into_iter()
                        .map(migrate_document_view_v3)
                        .collect(),
                }
            }
            APPLICATION_STATE_VERSION => {
                let state: Self = decode_json(input)?;
                state.validate()?;
                state
            }
            actual => {
                return Err(ApplicationStateError::UnsupportedVersion {
                    actual,
                    expected: APPLICATION_STATE_VERSION,
                });
            }
        };
        state.validate()?;
        Ok(state)
    }

    /// Validates all bounded version-4 fields without probing the filesystem.
    ///
    /// # Errors
    ///
    /// Returns a typed error for any schema, geometry, identity, or collection
    /// invariant violation.
    pub fn validate(&self) -> Result<(), ApplicationStateError> {
        if self.version != APPLICATION_STATE_VERSION {
            return Err(ApplicationStateError::UnsupportedVersion {
                actual: self.version,
                expected: APPLICATION_STATE_VERSION,
            });
        }
        validate_autosave(&self.autosave)?;
        self.attachment_policy
            .validate()
            .map_err(|error| ApplicationStateError::InvalidAttachmentPolicy(error.to_string()))?;
        validate_document_view_limit(self.document_views.len())?;
        validate_common(&self.shell, &self.workspace)?;
        validate_document_views(&self.workspace, &self.document_views)
    }
}

fn migrate_document_view_v3(previous: PersistedDocumentViewStateV3) -> PersistedDocumentViewState {
    let mode = match previous.mode {
        PersistedDocumentViewModeV3::Source => PersistedDocumentViewMode::Edit,
        PersistedDocumentViewModeV3::Preview => PersistedDocumentViewMode::Preview,
        PersistedDocumentViewModeV3::Split => PersistedDocumentViewMode::Split,
    };
    PersistedDocumentViewState {
        identity: previous.identity,
        mode,
        split_focus: previous.split_focus,
        split_ratio: previous.split_ratio,
        source_scroll: previous.source_scroll,
        preview_scroll: previous.preview_scroll,
        source_selection: previous.selection,
        rich_selection: previous.selection,
        rich_scroll_anchor: None,
        outline_heading_utf8_offset: previous.outline_heading_utf8_offset,
    }
}

fn decode_json<T>(input: &[u8]) -> Result<T, ApplicationStateError>
where
    T: for<'de> Deserialize<'de>,
{
    serde_json::from_slice(input)
        .map_err(|error| ApplicationStateError::InvalidJson(error.to_string()))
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

fn validate_document_views(
    workspace: &WorkspaceRestoreStateV1,
    document_views: &[PersistedDocumentViewState],
) -> Result<(), ApplicationStateError> {
    let open_paths = workspace.open_tabs.iter().collect::<HashSet<_>>();
    let mut view_identities = HashSet::with_capacity(document_views.len());
    for view in document_views {
        if !view_identities.insert(&view.identity) {
            return Err(ApplicationStateError::DuplicateDocumentViewIdentity(
                view.identity.clone(),
            ));
        }
        match &view.identity {
            PersistedDocumentViewIdentity::File { path } if !open_paths.contains(path) => {
                return Err(ApplicationStateError::DocumentViewPathNotOpen(path.clone()));
            }
            PersistedDocumentViewIdentity::File { .. } => {}
            PersistedDocumentViewIdentity::Recovery { .. } => {
                view.identity.parsed_recovery_id()?;
            }
        }
        view.validate()?;
    }
    Ok(())
}

fn validate_document_views_v3(
    workspace: &WorkspaceRestoreStateV1,
    document_views: &[PersistedDocumentViewStateV3],
) -> Result<(), ApplicationStateError> {
    let open_paths = workspace.open_tabs.iter().collect::<HashSet<_>>();
    let mut view_identities = HashSet::with_capacity(document_views.len());
    for view in document_views {
        if !view_identities.insert(&view.identity) {
            return Err(ApplicationStateError::DuplicateDocumentViewIdentity(
                view.identity.clone(),
            ));
        }
        match &view.identity {
            PersistedDocumentViewIdentity::File { path } if !open_paths.contains(path) => {
                return Err(ApplicationStateError::DocumentViewPathNotOpen(path.clone()));
            }
            PersistedDocumentViewIdentity::File { .. } => {}
            PersistedDocumentViewIdentity::Recovery { .. } => {
                view.identity.parsed_recovery_id()?;
            }
        }
        view.validate()?;
    }
    Ok(())
}

fn validate_document_view_limit(actual: usize) -> Result<(), ApplicationStateError> {
    if actual > MAX_PERSISTED_DOCUMENT_VIEWS {
        return Err(ApplicationStateError::FieldLimitExceeded {
            field: "document_views",
            actual,
            limit: MAX_PERSISTED_DOCUMENT_VIEWS,
        });
    }
    Ok(())
}

fn validate_autosave(autosave: &AutosavePreferences) -> Result<(), ApplicationStateError> {
    autosave
        .validate()
        .map(|_| ())
        .map_err(|error| ApplicationStateError::InvalidAutosavePreferences(error.to_string()))
}

fn validate_finite_non_negative(
    field: &'static str,
    requested: f32,
) -> Result<(), ApplicationStateError> {
    if !requested.is_finite() || requested < 0.0 {
        return Err(ApplicationStateError::InvalidNumericField { field, requested });
    }
    Ok(())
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
    /// Persisted view geometry was negative or non-finite.
    InvalidNumericField {
        /// Name of the rejected DTO field.
        field: &'static str,
        /// Rejected numeric value.
        requested: f32,
    },
    /// More than one document-view record used the same file/Recovery identity.
    DuplicateDocumentViewIdentity(PersistedDocumentViewIdentity),
    /// A document-view record referenced a path absent from the open-tab list.
    DocumentViewPathNotOpen(PathBuf),
    /// A document-view record used a malformed stable Recovery identity.
    InvalidDocumentViewIdentity(String),
    /// Autosave preferences violated their bounded delay contract.
    InvalidAutosavePreferences(String),
    /// Attachment preferences violated path or byte-budget invariants.
    InvalidAttachmentPolicy(String),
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
            Self::InvalidNumericField { field, requested } => write!(
                formatter,
                "application state field {field} has invalid numeric value {requested}"
            ),
            Self::DuplicateDocumentViewIdentity(identity) => write!(
                formatter,
                "application state has duplicate document-view identity {identity:?}"
            ),
            Self::DocumentViewPathNotOpen(path) => write!(
                formatter,
                "application state document-view path {} is not an open tab",
                path.display()
            ),
            Self::InvalidDocumentViewIdentity(message) => write!(
                formatter,
                "application state document-view identity is invalid: {message}"
            ),
            Self::InvalidAutosavePreferences(message) => {
                write!(
                    formatter,
                    "application autosave preferences are invalid: {message}"
                )
            }
            Self::InvalidAttachmentPolicy(message) => {
                write!(
                    formatter,
                    "application attachment policy is invalid: {message}"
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
    fn version_four_persists_attachment_policy_without_temporary_paths()
    -> Result<(), Box<dyn std::error::Error>> {
        let state = PersistedApplicationStateV4 {
            attachment_policy: AttachmentPolicy {
                mode: umark_assets::AttachmentMode::Reference,
                directory_template: String::from("./media/${document_stem}"),
                link_style: umark_assets::LinkStyle::Absolute,
                name_strategy: umark_assets::NameStrategy::ContentHash,
                ..AttachmentPolicy::default()
            },
            ..PersistedApplicationStateV4::default()
        };
        let json = state.to_json_pretty()?;
        let decoded = PersistedApplicationStateV4::from_json(&json)?;
        assert_eq!(decoded.attachment_policy, state.attachment_policy);
        let text = std::str::from_utf8(&json)?;
        assert!(!text.contains("TemporaryAttachments"));
        assert!(!text.contains("umark-temp-asset://"));

        let mut missing = serde_json::to_value(&state)?;
        match missing.as_object_mut() {
            Some(object) => {
                object.remove("attachment_policy");
            }
            None => panic!("serialized application state must be an object"),
        }
        let defaulted = PersistedApplicationStateV4::from_json(&serde_json::to_vec(&missing)?)?;
        assert_eq!(defaulted.attachment_policy, AttachmentPolicy::default());
        Ok(())
    }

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
        assert_eq!(migrated.version, APPLICATION_STATE_V2_VERSION);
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
        let value = serde_json::to_value(PersistedApplicationStateV4::default())?;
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

    #[test]
    fn version_three_roundtrip_preserves_directional_view_state()
    -> Result<(), Box<dyn std::error::Error>> {
        let first = PathBuf::from("/workspace/first.md");
        let second = PathBuf::from("/workspace/second.md");
        let state = PersistedApplicationStateV3 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![first.clone(), second.clone()],
                active_tab: Some(second.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![
                PersistedDocumentViewStateV3 {
                    identity: PersistedDocumentViewIdentity::file(first),
                    mode: PersistedDocumentViewModeV3::Split,
                    split_focus: PersistedSplitFocus::Preview,
                    split_ratio: PersistedSplitRatio::try_new(0.9)?,
                    source_scroll: PersistedSourceScrollPosition::try_new(18.0, 144.5)?,
                    preview_scroll: PersistedPreviewScrollPosition::try_new(28, 12.25)?,
                    selection: PersistedTextSelection {
                        anchor: PersistedTextAnchor {
                            utf8_offset: 49,
                            bias: PersistedAnchorBias::After,
                        },
                        head: PersistedTextAnchor {
                            utf8_offset: 11,
                            bias: PersistedAnchorBias::Before,
                        },
                    },
                    outline_heading_utf8_offset: Some(7),
                },
                PersistedDocumentViewStateV3 {
                    mode: PersistedDocumentViewModeV3::Preview,
                    ..PersistedDocumentViewStateV3::source_default(second)
                },
            ],
            ..PersistedApplicationStateV3::default()
        };

        assert_eq!(
            state.document_views[0].split_ratio.get(),
            MAX_PERSISTED_SPLIT_RATIO
        );
        let encoded = state.to_json_pretty()?;
        let decoded = PersistedApplicationStateV3::from_json(&encoded)?;
        assert_eq!(decoded, state);
        assert_eq!(
            decoded.document_views[0].selection.head.bias,
            PersistedAnchorBias::Before
        );
        assert_eq!(
            decoded.document_views[0].split_focus,
            PersistedSplitFocus::Preview
        );
        assert_eq!(decoded.document_views[0].selection.head.utf8_offset, 11);
        Ok(())
    }

    #[test]
    fn versions_one_and_two_migrate_to_three_without_inventing_view_state()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = PathBuf::from("/workspace/legacy.md");
        let version_one = PersistedApplicationStateV1 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path.clone()],
                active_tab: Some(path.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV1::default()
        };
        let from_one = PersistedApplicationStateV3::from_json(&version_one.to_json_pretty()?)?;
        assert_eq!(from_one.version, APPLICATION_STATE_V3_VERSION);
        assert_eq!(from_one.workspace, version_one.workspace);
        assert_eq!(from_one.autosave, AutosavePreferences::default());
        assert!(from_one.document_views.is_empty());

        let version_two = PersistedApplicationStateV2 {
            autosave: AutosavePreferences::try_new(false, 2_000)?,
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path.clone()],
                active_tab: Some(path),
                ..WorkspaceRestoreStateV1::default()
            },
            ..PersistedApplicationStateV2::default()
        };
        let from_two = PersistedApplicationStateV3::from_json(&version_two.to_json_pretty()?)?;
        assert_eq!(from_two.version, APPLICATION_STATE_V3_VERSION);
        assert_eq!(from_two.workspace, version_two.workspace);
        assert_eq!(from_two.autosave, version_two.autosave);
        assert!(from_two.document_views.is_empty());
        Ok(())
    }

    #[test]
    fn document_view_paths_are_unique_bounded_and_open() {
        let path = PathBuf::from("/workspace/open.md");
        let view = PersistedDocumentViewStateV3::source_default(path.clone());
        let duplicate = PersistedApplicationStateV3 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path.clone()],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![view.clone(), view],
            ..PersistedApplicationStateV3::default()
        };
        assert!(matches!(
            duplicate.validate(),
            Err(ApplicationStateError::DuplicateDocumentViewIdentity(
                PersistedDocumentViewIdentity::File { path: rejected }
            )) if rejected == path
        ));

        let missing = PathBuf::from("/workspace/not-open.md");
        let not_open = PersistedApplicationStateV3 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewStateV3::source_default(
                missing.clone(),
            )],
            ..PersistedApplicationStateV3::default()
        };
        assert!(matches!(
            not_open.validate(),
            Err(ApplicationStateError::DocumentViewPathNotOpen(rejected)) if rejected == missing
        ));

        let recovery_id = RecoveryId::from_stable_key(b"persisted-view-recovery");
        let recovery_view = PersistedDocumentViewStateV3::source_default_recovery(recovery_id);
        let recovery_state = PersistedApplicationStateV3 {
            document_views: vec![recovery_view.clone()],
            ..PersistedApplicationStateV3::default()
        };
        assert!(recovery_state.validate().is_ok());
        let encoded_recovery_state = recovery_state
            .to_json_pretty()
            .unwrap_or_else(|error| panic!("Recovery view state did not encode: {error}"));
        assert_eq!(
            PersistedApplicationStateV3::from_json(&encoded_recovery_state),
            Ok(recovery_state)
        );
        assert_eq!(
            recovery_view.identity.parsed_recovery_id(),
            Ok(Some(recovery_id))
        );

        let malformed_recovery = PersistedApplicationStateV3 {
            document_views: vec![PersistedDocumentViewStateV3 {
                identity: PersistedDocumentViewIdentity::Recovery {
                    recovery_id: String::from("not-a-recovery-id"),
                },
                ..PersistedDocumentViewStateV3::source_default_recovery(recovery_id)
            }],
            ..PersistedApplicationStateV3::default()
        };
        assert!(matches!(
            malformed_recovery.validate(),
            Err(ApplicationStateError::InvalidDocumentViewIdentity(_))
        ));

        let paths = (0..=MAX_PERSISTED_DOCUMENT_VIEWS)
            .map(|index| PathBuf::from(format!("/workspace/{index}.md")))
            .collect::<Vec<_>>();
        let too_many = PersistedApplicationStateV3 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: paths.clone(),
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: paths
                .into_iter()
                .map(PersistedDocumentViewStateV3::source_default)
                .collect(),
            ..PersistedApplicationStateV3::default()
        };
        assert!(matches!(
            too_many.validate(),
            Err(ApplicationStateError::FieldLimitExceeded {
                field: "document_views",
                ..
            })
        ));
    }

    #[test]
    fn view_geometry_rejects_nonfinite_or_negative_positions_and_clamps_ratio()
    -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(
            PersistedSplitRatio::try_new(0.1)?.get(),
            MIN_PERSISTED_SPLIT_RATIO
        );
        assert_eq!(
            PersistedSplitRatio::try_new(0.9)?.get(),
            MAX_PERSISTED_SPLIT_RATIO
        );
        assert!(PersistedSplitRatio::try_new(f32::NAN).is_err());
        assert!(PersistedSourceScrollPosition::try_new(-1.0, 0.0).is_err());
        assert!(PersistedSourceScrollPosition::try_new(0.0, -1.0).is_err());
        assert!(PersistedPreviewScrollPosition::try_new(0, f32::INFINITY).is_err());
        assert!(
            PersistedRichScrollAnchor::try_new(PersistedTextAnchor::default(), f32::NAN).is_err()
        );

        let rich_path = PathBuf::from("/workspace/rich-invalid.md");
        let invalid_rich = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![rich_path.clone()],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewState {
                rich_scroll_anchor: Some(PersistedRichScrollAnchor {
                    source_anchor: PersistedTextAnchor::default(),
                    offset_within_block: -1.0,
                }),
                ..PersistedDocumentViewState::edit_default(rich_path)
            }],
            ..PersistedApplicationStateV4::default()
        };
        assert!(matches!(
            invalid_rich.validate(),
            Err(ApplicationStateError::InvalidNumericField {
                field: "document_views.rich_scroll_anchor.offset_within_block",
                ..
            })
        ));

        let path = PathBuf::from("/workspace/open.md");
        let invalid = PersistedApplicationStateV3 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path.clone()],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewStateV3 {
                source_scroll: PersistedSourceScrollPosition {
                    offset_x: 0.0,
                    offset_y: -2.0,
                },
                ..PersistedDocumentViewStateV3::source_default(path)
            }],
            ..PersistedApplicationStateV3::default()
        };
        assert!(matches!(
            invalid.validate(),
            Err(ApplicationStateError::InvalidNumericField {
                field: "document_views.source_scroll.offset_y",
                ..
            })
        ));

        let mut serialized = serde_json::to_value(PersistedApplicationStateV3 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![PathBuf::from("/workspace/clamped.md")],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewStateV3::source_default(PathBuf::from(
                "/workspace/clamped.md",
            ))],
            ..PersistedApplicationStateV3::default()
        })?;
        serialized["document_views"][0]["split_ratio"] = serde_json::json!(0.01);
        let decoded = PersistedApplicationStateV3::from_json(&serde_json::to_vec(&serialized)?)?;
        assert_eq!(
            decoded.document_views[0].split_ratio.get(),
            MIN_PERSISTED_SPLIT_RATIO
        );
        Ok(())
    }

    #[test]
    fn version_three_rejects_unknown_fields_and_accepts_u64_offsets()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = PathBuf::from("/workspace/open.md");
        let state = PersistedApplicationStateV3 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path.clone()],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewStateV3 {
                selection: PersistedTextSelection {
                    anchor: PersistedTextAnchor {
                        utf8_offset: u64::MAX,
                        bias: PersistedAnchorBias::Before,
                    },
                    head: PersistedTextAnchor {
                        utf8_offset: u64::MAX,
                        bias: PersistedAnchorBias::After,
                    },
                },
                preview_scroll: PersistedPreviewScrollPosition::try_new(u64::MAX, 0.0)?,
                outline_heading_utf8_offset: Some(u64::MAX),
                ..PersistedDocumentViewStateV3::source_default(path)
            }],
            ..PersistedApplicationStateV3::default()
        };
        let mut value = serde_json::to_value(state)?;
        value["document_views"][0]["future"] = serde_json::json!(true);
        assert!(matches!(
            PersistedApplicationStateV3::from_json(&serde_json::to_vec(&value)?),
            Err(ApplicationStateError::InvalidJson(_))
        ));
        Ok(())
    }

    #[test]
    fn version_four_roundtrip_preserves_independent_editor_state()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = PathBuf::from("/workspace/rich.md");
        let source_selection = PersistedTextSelection {
            anchor: PersistedTextAnchor {
                utf8_offset: 3,
                bias: PersistedAnchorBias::Before,
            },
            head: PersistedTextAnchor {
                utf8_offset: 8,
                bias: PersistedAnchorBias::After,
            },
        };
        let rich_selection = PersistedTextSelection {
            anchor: PersistedTextAnchor {
                utf8_offset: 21,
                bias: PersistedAnchorBias::After,
            },
            head: PersistedTextAnchor {
                utf8_offset: 13,
                bias: PersistedAnchorBias::Before,
            },
        };
        let rich_scroll_anchor = PersistedRichScrollAnchor::try_new(
            PersistedTextAnchor {
                utf8_offset: 144,
                bias: PersistedAnchorBias::Before,
            },
            17.0,
        )?;
        let state = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path.clone()],
                active_tab: Some(path.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewState {
                mode: PersistedDocumentViewMode::Split,
                split_focus: PersistedSplitFocus::Preview,
                split_ratio: PersistedSplitRatio::try_new(0.625)?,
                source_scroll: PersistedSourceScrollPosition::try_new(11.0, 72.5)?,
                preview_scroll: PersistedPreviewScrollPosition::try_new(9, 3.5)?,
                source_selection,
                rich_selection,
                rich_scroll_anchor: Some(rich_scroll_anchor),
                outline_heading_utf8_offset: Some(137),
                ..PersistedDocumentViewState::edit_default(path)
            }],
            ..PersistedApplicationStateV4::default()
        };

        let encoded = state.to_json_pretty()?;
        let decoded = PersistedApplicationStateV4::from_json(&encoded)?;
        assert_eq!(decoded, state);
        assert_eq!(decoded.document_views[0].source_selection, source_selection);
        assert_eq!(decoded.document_views[0].rich_selection, rich_selection);
        assert_eq!(
            decoded.document_views[0].rich_scroll_anchor,
            Some(rich_scroll_anchor)
        );
        Ok(())
    }

    #[test]
    fn version_three_modes_migrate_explicitly_to_version_four()
    -> Result<(), Box<dyn std::error::Error>> {
        let source_path = PathBuf::from("/workspace/source.md");
        let preview_path = PathBuf::from("/workspace/preview.md");
        let split_path = PathBuf::from("/workspace/split.md");
        let legacy_selection = PersistedTextSelection {
            anchor: PersistedTextAnchor {
                utf8_offset: 42,
                bias: PersistedAnchorBias::After,
            },
            head: PersistedTextAnchor {
                utf8_offset: 7,
                bias: PersistedAnchorBias::Before,
            },
        };
        let legacy = PersistedApplicationStateV3 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![
                    source_path.clone(),
                    preview_path.clone(),
                    split_path.clone(),
                ],
                active_tab: Some(source_path.clone()),
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![
                PersistedDocumentViewStateV3 {
                    selection: legacy_selection,
                    ..PersistedDocumentViewStateV3::source_default(source_path)
                },
                PersistedDocumentViewStateV3 {
                    mode: PersistedDocumentViewModeV3::Preview,
                    ..PersistedDocumentViewStateV3::source_default(preview_path)
                },
                PersistedDocumentViewStateV3 {
                    mode: PersistedDocumentViewModeV3::Split,
                    ..PersistedDocumentViewStateV3::source_default(split_path)
                },
            ],
            ..PersistedApplicationStateV3::default()
        };

        let migrated = PersistedApplicationStateV4::from_json(&legacy.to_json_pretty()?)?;
        assert_eq!(migrated.version, APPLICATION_STATE_VERSION);
        assert_eq!(
            migrated
                .document_views
                .iter()
                .map(|view| view.mode)
                .collect::<Vec<_>>(),
            vec![
                PersistedDocumentViewMode::Edit,
                PersistedDocumentViewMode::Preview,
                PersistedDocumentViewMode::Split,
            ]
        );
        assert_eq!(
            migrated.document_views[0].source_selection,
            legacy_selection
        );
        assert_eq!(migrated.document_views[0].rich_selection, legacy_selection);
        assert_eq!(migrated.document_views[0].rich_scroll_anchor, None);
        Ok(())
    }

    #[test]
    fn missing_version_four_mode_defaults_to_edit_and_unknown_fields_fail_closed()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = PathBuf::from("/workspace/default-mode.md");
        let state = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![path.clone()],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewState::edit_default(path)],
            ..PersistedApplicationStateV4::default()
        };
        let mut without_mode = serde_json::to_value(&state)?;
        let Some(view) = without_mode["document_views"][0].as_object_mut() else {
            panic!("version-four document view was not a JSON object");
        };
        assert_eq!(view.remove("mode"), Some(serde_json::json!("edit")));
        let decoded = PersistedApplicationStateV4::from_json(&serde_json::to_vec(&without_mode)?)?;
        assert_eq!(
            decoded.document_views[0].mode,
            PersistedDocumentViewMode::Edit
        );

        let mut unknown = serde_json::to_value(state)?;
        unknown["document_views"][0]["future_projection"] = serde_json::json!(true);
        assert!(matches!(
            PersistedApplicationStateV4::from_json(&serde_json::to_vec(&unknown)?),
            Err(ApplicationStateError::InvalidJson(_))
        ));

        let mut unknown_version = serde_json::to_value(PersistedApplicationStateV4::default())?;
        unknown_version["version"] = serde_json::json!(99);
        assert!(matches!(
            PersistedApplicationStateV4::from_json(&serde_json::to_vec(&unknown_version)?),
            Err(ApplicationStateError::UnsupportedVersion {
                actual: 99,
                expected: APPLICATION_STATE_VERSION,
            })
        ));
        Ok(())
    }

    #[test]
    fn versions_one_and_two_migrate_directly_to_four_without_view_caches()
    -> Result<(), Box<dyn std::error::Error>> {
        let version_one = PersistedApplicationStateV1::default();
        let from_one = PersistedApplicationStateV4::from_json(&version_one.to_json_pretty()?)?;
        assert_eq!(from_one.version, APPLICATION_STATE_VERSION);
        assert_eq!(from_one.autosave, AutosavePreferences::default());
        assert!(from_one.document_views.is_empty());

        let version_two = PersistedApplicationStateV2 {
            autosave: AutosavePreferences::try_new(false, 1_800)?,
            ..PersistedApplicationStateV2::default()
        };
        let from_two = PersistedApplicationStateV4::from_json(&version_two.to_json_pretty()?)?;
        assert_eq!(from_two.version, APPLICATION_STATE_VERSION);
        assert_eq!(from_two.autosave, version_two.autosave);
        assert!(from_two.document_views.is_empty());
        Ok(())
    }

    #[test]
    fn version_four_rejects_duplicate_or_non_open_document_view_identity() {
        let open = PathBuf::from("/workspace/open.md");
        let view = PersistedDocumentViewState::edit_default(open.clone());
        let duplicate = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![open.clone()],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![view.clone(), view],
            ..PersistedApplicationStateV4::default()
        };
        assert!(matches!(
            duplicate.validate(),
            Err(ApplicationStateError::DuplicateDocumentViewIdentity(_))
        ));

        let missing = PathBuf::from("/workspace/missing.md");
        let not_open = PersistedApplicationStateV4 {
            workspace: WorkspaceRestoreStateV1 {
                open_tabs: vec![open],
                ..WorkspaceRestoreStateV1::default()
            },
            document_views: vec![PersistedDocumentViewState::edit_default(missing.clone())],
            ..PersistedApplicationStateV4::default()
        };
        assert!(matches!(
            not_open.validate(),
            Err(ApplicationStateError::DocumentViewPathNotOpen(path)) if path == missing
        ));
    }
}
