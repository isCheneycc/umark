//! Stable identities and non-network URI spelling for temporary attachments.

use std::path::{Path, PathBuf};

use crate::AttachmentError;

/// Umark-owned local URI scheme. It is never handed to a network loader.
pub const TEMPORARY_ATTACHMENT_SCHEME: &str = "umark-temp-asset";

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
