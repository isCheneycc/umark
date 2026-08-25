//! Exact created-file identity and bounded orphan diagnostics.

use std::fmt;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;

/// Identity captured immediately after publishing one complete attachment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreatedAttachmentIdentity {
    path: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    length: u64,
}

impl CreatedAttachmentIdentity {
    pub(crate) fn from_metadata(path: PathBuf, metadata: &Metadata) -> Self {
        Self {
            path,
            #[cfg(unix)]
            device: metadata.dev(),
            #[cfg(unix)]
            inode: metadata.ino(),
            length: metadata.len(),
        }
    }

    /// Exact published path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn matches(&self, metadata: &Metadata) -> bool {
        if !metadata.is_file() || metadata.len() != self.length {
            return false;
        }
        #[cfg(unix)]
        {
            self.device == metadata.dev() && self.inode == metadata.ino()
        }
        #[cfg(not(unix))]
        {
            true
        }
    }
}

/// Cleanup stage that could leave an exact Umark-created orphan.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum OrphanStage {
    /// Hidden staging file cleanup.
    StagedFile,
    /// Published target cleanup after Markdown transaction rejection.
    PublishedFile,
}

impl fmt::Display for OrphanStage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::StagedFile => "staged file",
            Self::PublishedFile => "published file",
        })
    }
}

/// Observable evidence that exact cleanup could not safely complete.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OrphanDiagnostic {
    /// Cleanup stage.
    pub stage: OrphanStage,
    /// Exact path Umark attempted to clean.
    pub path: PathBuf,
    /// Stable I/O category, or `Other` for an identity mismatch.
    pub kind: io::ErrorKind,
    /// Bounded explanation without attachment bytes.
    pub message: String,
}

impl fmt::Display for OrphanDiagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "attachment orphan at {} ({}, {:?}): {}",
            self.path.display(),
            self.stage,
            self.kind,
            self.message
        )
    }
}
