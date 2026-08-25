//! Persistable attachment policy values and directory-template validation.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::AttachmentError;

/// Default maximum accepted source size: exactly 10 MiB.
pub const DEFAULT_MAX_ASSET_BYTES: u64 = 10 * 1024 * 1024;

/// Physical treatment of an imported attachment.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentMode {
    /// Publish a new copy and retain the source.
    #[default]
    Copy,
    /// Publish a copy, then remove the exact source only after Markdown commit.
    Move,
    /// Keep the source in place and create only a Markdown reference.
    Reference,
}

/// Markdown spelling for the attachment target.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkStyle {
    /// Express the target relative to the document's containing directory.
    #[default]
    Relative,
    /// Express the target as an absolute local filesystem path.
    Absolute,
}

/// File-name strategy used before collision suffixing.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NameStrategy {
    /// Preserve the Unicode stem and add `-2`, `-3`, ... on collision.
    #[default]
    OriginalWithSuffix,
    /// Use a Unix-epoch millisecond timestamp, then collision suffixing.
    Timestamp,
    /// Use the lower-case SHA-256 content digest, then collision suffixing.
    ContentHash,
}

/// Complete renderer-neutral policy for one attachment import.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AttachmentPolicy {
    /// Physical import mode.
    pub mode: AttachmentMode,
    /// Relative destination directory template.
    pub directory_template: String,
    /// Markdown target spelling.
    pub link_style: LinkStyle,
    /// Published file-name strategy.
    pub name_strategy: NameStrategy,
    /// Maximum accepted source bytes.
    pub max_asset_bytes: u64,
}

impl Default for AttachmentPolicy {
    fn default() -> Self {
        Self {
            mode: AttachmentMode::Copy,
            directory_template: "./assets/${document_stem}".to_owned(),
            link_style: LinkStyle::Relative,
            name_strategy: NameStrategy::OriginalWithSuffix,
            max_asset_bytes: DEFAULT_MAX_ASSET_BYTES,
        }
    }
}

impl AttachmentPolicy {
    /// Validates a persistable application policy without touching the file
    /// system. Umark's product policy keeps the byte ceiling fixed at 10 MiB.
    pub fn validate(&self) -> Result<(), AttachmentError> {
        if self.max_asset_bytes != DEFAULT_MAX_ASSET_BYTES {
            return Err(AttachmentError::InvalidState {
                operation: "validate attachment policy",
                state: "maximum asset bytes must remain exactly 10 MiB",
            });
        }
        self.expanded_directory(Path::new("/tmp/Document.md"))
            .map(|_| ())
    }

    /// Expands the one supported placeholder and returns a normalized relative directory.
    pub(crate) fn expanded_directory(
        &self,
        document_path: &Path,
    ) -> Result<PathBuf, AttachmentError> {
        let document_stem = document_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .ok_or_else(|| AttachmentError::InvalidDocumentPath {
                part: "UTF-8 file stem",
                path: document_path.to_path_buf(),
            })?;
        reject_unknown_placeholders(&self.directory_template)?;
        let expanded = self
            .directory_template
            .replace("${document_stem}", document_stem);
        let path = Path::new(&expanded);
        if path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(AttachmentError::DirectoryTraversal { template: expanded });
        }
        let mut normalized = PathBuf::new();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::Normal(segment) => normalized.push(segment),
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(AttachmentError::DirectoryTraversal { template: expanded });
                }
            }
        }
        if normalized.as_os_str().is_empty() {
            normalized.push(".");
        }
        Ok(normalized)
    }
}

fn reject_unknown_placeholders(template: &str) -> Result<(), AttachmentError> {
    let mut remaining = template;
    while let Some(start) = remaining.find("${") {
        let placeholder_tail = &remaining[start..];
        let Some(end) = placeholder_tail.find('}') else {
            return Err(AttachmentError::UnsupportedTemplatePlaceholder {
                placeholder: placeholder_tail.to_owned(),
            });
        };
        let placeholder = &placeholder_tail[..=end];
        if placeholder != "${document_stem}" {
            return Err(AttachmentError::UnsupportedTemplatePlaceholder {
                placeholder: placeholder.to_owned(),
            });
        }
        remaining = &placeholder_tail[end + 1..];
    }
    Ok(())
}
