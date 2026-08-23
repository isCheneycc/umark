use std::ffi::OsStr;
use std::fs::FileType;
use std::path::Path;

/// Coarse entry type retained by the renderer-neutral workspace tree.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum WorkspaceEntryKind {
    /// A traversable physical directory.
    Directory,
    /// A supported Markdown source file.
    MarkdownFile,
    /// A supported image asset.
    ImageFile,
    /// A symbolic link whose target is a file or is unavailable.
    SymlinkFile,
    /// A symbolic link whose target is a directory; scanners never recurse it.
    SymlinkDirectory,
    /// A visible file that is neither Markdown nor a recognized image.
    UnsupportedFile,
}

impl WorkspaceEntryKind {
    pub(crate) const fn sort_rank(self) -> u8 {
        match self {
            Self::Directory => 0,
            Self::MarkdownFile => 1,
            Self::ImageFile => 2,
            Self::SymlinkDirectory | Self::SymlinkFile | Self::UnsupportedFile => 3,
        }
    }
}

/// Classifies a workspace path without converting its identity to UTF-8.
///
/// `symlink_target_is_directory` is consulted only when `file_type` denotes a
/// symbolic link. A missing target classification safely remains a symlink
/// file and does not become traversable.
pub fn classify_workspace_entry(
    path: &Path,
    file_type: FileType,
    symlink_target_is_directory: Option<bool>,
) -> WorkspaceEntryKind {
    if file_type.is_symlink() {
        return if symlink_target_is_directory == Some(true) {
            WorkspaceEntryKind::SymlinkDirectory
        } else {
            WorkspaceEntryKind::SymlinkFile
        };
    }
    if file_type.is_dir() {
        return WorkspaceEntryKind::Directory;
    }
    classify_file_extension(path.extension())
}

fn classify_file_extension(extension: Option<&OsStr>) -> WorkspaceEntryKind {
    let Some(extension) = extension.and_then(OsStr::to_str) else {
        return WorkspaceEntryKind::UnsupportedFile;
    };
    if ["md", "markdown", "mdown", "mkd", "mkdn"]
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    {
        return WorkspaceEntryKind::MarkdownFile;
    }
    if ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "heic"]
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    {
        return WorkspaceEntryKind::ImageFile;
    }
    WorkspaceEntryKind::UnsupportedFile
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-workspace-filter-{}-{label}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn extensions_are_case_insensitive_and_explicit() -> Result<(), Box<dyn std::error::Error>> {
        let root = scratch_path("extensions");
        fs::create_dir_all(&root)?;
        for (name, expected) in [
            ("README.MD", WorkspaceEntryKind::MarkdownFile),
            ("notes.markdown", WorkspaceEntryKind::MarkdownFile),
            ("draft.mdown", WorkspaceEntryKind::MarkdownFile),
            ("old.mkd", WorkspaceEntryKind::MarkdownFile),
            ("compact.mkdn", WorkspaceEntryKind::MarkdownFile),
            ("cover.HEIC", WorkspaceEntryKind::ImageFile),
            ("archive.zip", WorkspaceEntryKind::UnsupportedFile),
        ] {
            let path = root.join(name);
            fs::write(&path, [])?;
            let kind =
                classify_workspace_entry(&path, fs::symlink_metadata(&path)?.file_type(), None);
            assert_eq!(kind, expected, "{name}");
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
