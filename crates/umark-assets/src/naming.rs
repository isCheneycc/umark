//! Deterministic attachment file naming.

use std::path::{Path, PathBuf};

use crate::{AttachmentError, NameStrategy};

/// Source-derived file-name parts with an explicitly normalized extension.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct AttachmentNameParts {
    original_stem: String,
    normalized_extension: Option<String>,
}

impl AttachmentNameParts {
    pub(crate) fn from_source(path: &Path) -> Result<Self, AttachmentError> {
        let stem = path
            .file_stem()
            .and_then(|value| value.to_str())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| AttachmentError::NonUtf8FileName {
                path: path.to_path_buf(),
            })?;
        let normalized_extension = path
            .extension()
            .map(|value| {
                value
                    .to_str()
                    .ok_or_else(|| AttachmentError::NonUtf8FileName {
                        path: path.to_path_buf(),
                    })
                    .map(normalize_extension)
            })
            .transpose()?;
        Ok(Self {
            original_stem: stem.to_owned(),
            normalized_extension,
        })
    }

    pub(crate) fn original_stem(&self) -> &str {
        &self.original_stem
    }

    pub(crate) fn candidate(
        &self,
        strategy: NameStrategy,
        timestamp_millis: u128,
        content_hash: &str,
        collision_index: u64,
    ) -> Result<PathBuf, AttachmentError> {
        let base = match strategy {
            NameStrategy::OriginalWithSuffix => self.original_stem.clone(),
            NameStrategy::Timestamp => timestamp_millis.to_string(),
            NameStrategy::ContentHash => content_hash.to_owned(),
        };
        let stem = match collision_index {
            1 => base,
            value => format!("{base}-{value}"),
        };
        let file_name = match &self.normalized_extension {
            Some(extension) if !extension.is_empty() => format!("{stem}.{extension}"),
            _ => stem,
        };
        Ok(PathBuf::from(file_name))
    }
}

fn normalize_extension(extension: &str) -> String {
    if extension.is_ascii() {
        extension.to_ascii_lowercase()
    } else {
        extension.to_owned()
    }
}
