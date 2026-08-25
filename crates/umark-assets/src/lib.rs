//! Renderer-neutral and executor-neutral attachment import primitives.
//!
//! Every function that ends in `_blocking` may perform filesystem I/O and
//! must be scheduled by the caller on a blocking/background executor. The
//! crate does not know about GPUI, AppKit, editors, Workspace entities, or
//! Markdown document mutation.

pub mod importer;
pub mod link;
pub mod naming;
pub mod orphan;
pub mod policy;
pub mod temporary;

#[cfg(test)]
mod tests;

pub use importer::{
    AttachmentCleanupOutcome, AttachmentImportJob, AttachmentImportOutcome, AttachmentImportPlan,
    AttachmentImportRequest, AttachmentImportSource, AttachmentImportState, AttachmentMoveOutcome,
};
pub use link::{alt_text_from_path, markdown_image, percent_decode_path, percent_encode_path};
pub use orphan::{CreatedAttachmentIdentity, OrphanDiagnostic, OrphanStage};
pub use policy::{
    AttachmentMode, AttachmentPolicy, DEFAULT_MAX_ASSET_BYTES, LinkStyle, NameStrategy,
};
pub use temporary::{
    TEMPORARY_ATTACHMENT_SCHEME, TEMPORARY_ATTACHMENT_URI_PREFIX, TemporaryAttachment,
    TemporaryAttachmentId, TemporaryAttachmentImportJob, TemporaryAttachmentImportOutcome,
    TemporaryAttachmentMigrationError, TemporaryAttachmentMigrationJob,
    TemporaryAttachmentMigrationOutcome, TemporaryAttachmentSessionDirectory,
    TemporaryAttachmentSessionId, TemporaryLinkReplacement, parse_temporary_uri,
    resolve_temporary_uri_blocking,
};

use std::io;
use std::path::PathBuf;

use thiserror::Error;

/// Typed attachment failure without image contents or other unbounded data.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum AttachmentError {
    /// A request path was relative where an absolute identity is required.
    #[error("attachment {field} path must be absolute: {path:?}")]
    PathMustBeAbsolute {
        /// Request field being validated.
        field: &'static str,
        /// Rejected path.
        path: PathBuf,
    },
    /// Lexical normalization would traverse above the filesystem root.
    #[error("attachment path cannot be lexically normalized: {path:?}")]
    InvalidLexicalPath {
        /// Rejected path.
        path: PathBuf,
    },
    /// A directory template attempted to escape the document directory.
    #[error("attachment directory template may not traverse or be absolute: {template:?}")]
    DirectoryTraversal {
        /// Rejected template after placeholder expansion.
        template: String,
    },
    /// The directory template contains an unsupported placeholder.
    #[error("attachment directory template contains an unsupported placeholder: {placeholder}")]
    UnsupportedTemplatePlaceholder {
        /// Rejected placeholder including `${` and `}`.
        placeholder: String,
    },
    /// The document path has no usable UTF-8 stem or parent.
    #[error("attachment document path has no usable {part}: {path:?}")]
    InvalidDocumentPath {
        /// Missing path part.
        part: &'static str,
        /// Rejected document path.
        path: PathBuf,
    },
    /// The imported file name cannot be represented safely in Markdown.
    #[error("attachment file name is not valid UTF-8: {path:?}")]
    NonUtf8FileName {
        /// Source path.
        path: PathBuf,
    },
    /// The source or a destination component is a symbolic link.
    #[error("symbolic links are not accepted for attachment {role}: {path:?}")]
    SymbolicLink {
        /// Validation role.
        role: &'static str,
        /// Rejected path.
        path: PathBuf,
    },
    /// The import source is not an ordinary file.
    #[error("attachment source is not an ordinary file: {path:?}")]
    NotRegularFile {
        /// Rejected source.
        path: PathBuf,
    },
    /// The source exceeds the policy byte budget.
    #[error("attachment has {actual_bytes} bytes and exceeds the {max_bytes}-byte limit")]
    TooLarge {
        /// Observed bytes or lower bound.
        actual_bytes: u64,
        /// Configured limit.
        max_bytes: u64,
    },
    /// The source identity changed between validation and reading.
    #[error("attachment source changed while it was being imported: {path:?}")]
    SourceChanged {
        /// Source path.
        path: PathBuf,
    },
    /// A filesystem operation failed.
    #[error("attachment {stage} failed for {path:?} ({kind:?})")]
    Io {
        /// Bounded operation name.
        stage: &'static str,
        /// Affected path.
        path: PathBuf,
        /// Stable I/O category.
        kind: io::ErrorKind,
    },
    /// Collision suffix arithmetic exhausted instead of overwriting a file.
    #[error("attachment collision suffix exhausted for {path:?}")]
    CollisionExhausted {
        /// Candidate path at exhaustion.
        path: PathBuf,
    },
    /// An operation is incompatible with the attachment mode/state.
    #[error("attachment operation {operation} is invalid while import is {state}")]
    InvalidState {
        /// Requested operation.
        operation: &'static str,
        /// Current state name.
        state: &'static str,
    },
    /// A temporary identity or URI is malformed.
    #[error("temporary attachment {field} is invalid: {value:?}")]
    InvalidTemporaryIdentity {
        /// Rejected field.
        field: &'static str,
        /// Rejected bounded value.
        value: String,
    },
    /// Percent-encoded Markdown path input is malformed.
    #[error("attachment Markdown destination has invalid percent encoding: {destination:?}")]
    InvalidPercentEncoding {
        /// Rejected destination.
        destination: String,
    },
    /// Cleanup after a primary failure also failed; neither error is hidden.
    #[error("{primary}; additionally, {diagnostic}")]
    CleanupFailed {
        /// Original import failure.
        primary: Box<AttachmentError>,
        /// Exact orphan evidence.
        diagnostic: OrphanDiagnostic,
    },
}

pub(crate) fn io_error(
    stage: &'static str,
    path: impl Into<PathBuf>,
    error: &io::Error,
) -> AttachmentError {
    AttachmentError::Io {
        stage,
        path: path.into(),
        kind: error.kind(),
    }
}
