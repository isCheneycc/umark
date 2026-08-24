//! Filesystem-only resolution for relative Markdown document links.
//!
//! Classification and resolution never fetch network resources and never
//! rewrite Markdown. Existing targets are canonicalized on a caller-provided
//! blocking executor; targets outside the active workspace remain valid loose
//! files and are explicitly classified as such.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use thiserror::Error;

use crate::WorkspaceRoot;

/// Whether an existing relative Markdown target belongs to the active workspace.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RelativeMarkdownTargetLocation {
    /// The canonical target is contained by the active workspace root.
    Workspace,
    /// The canonical target is outside the root and should open as a loose file.
    LooseFile,
}

/// A parsed relative Markdown destination that has not performed filesystem I/O.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelativeMarkdownLink {
    destination: String,
    relative_path: PathBuf,
    fragment: Option<String>,
}

impl RelativeMarkdownLink {
    /// Parses a local relative destination and rejects every URI scheme.
    ///
    /// A fragment-only destination such as `#overview` refers to the current
    /// document. Query strings are rejected because Umark assigns them no local
    /// file-navigation semantics.
    pub fn try_new(destination: impl Into<String>) -> Result<Self, RelativeMarkdownLinkError> {
        let destination = destination.into();
        if destination.is_empty() {
            return Err(RelativeMarkdownLinkError::EmptyDestination);
        }
        if destination.trim() != destination {
            return Err(RelativeMarkdownLinkError::SurroundingWhitespace { destination });
        }
        if destination.chars().any(char::is_control) {
            return Err(RelativeMarkdownLinkError::ControlCharacter { destination });
        }
        if destination.starts_with("//") || destination.starts_with('\\') {
            return Err(RelativeMarkdownLinkError::AbsoluteOrNetworkPath { destination });
        }
        if let Some(scheme) = uri_scheme(&destination) {
            return Err(RelativeMarkdownLinkError::SchemeNotAllowed {
                scheme: scheme.to_owned(),
            });
        }

        let (path_part, fragment) = match destination.split_once('#') {
            Some((path, fragment)) => {
                let fragment = (!fragment.is_empty()).then(|| fragment.to_owned());
                (path, fragment)
            }
            None => (destination.as_str(), None),
        };
        if path_part.contains('?') {
            return Err(RelativeMarkdownLinkError::QueryNotSupported { destination });
        }
        let relative_path = PathBuf::from(path_part);
        if relative_path.is_absolute()
            || relative_path
                .components()
                .any(|component| matches!(component, Component::Prefix(_) | Component::RootDir))
        {
            return Err(RelativeMarkdownLinkError::AbsoluteOrNetworkPath { destination });
        }
        Ok(Self {
            destination,
            relative_path,
            fragment,
        })
    }

    /// Returns the destination exactly as parsed from Markdown.
    #[must_use]
    pub fn destination(&self) -> &str {
        &self.destination
    }

    /// Returns the raw heading fragment without a leading `#`.
    #[must_use]
    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    /// Resolves and canonicalizes an existing Markdown target.
    ///
    /// This is blocking filesystem work and must not run on the GPUI main
    /// thread. A target outside `root` succeeds as [`RelativeMarkdownTargetLocation::LooseFile`].
    pub fn resolve_blocking(
        &self,
        root: &WorkspaceRoot,
        current_document: &Path,
    ) -> Result<ResolvedRelativeMarkdownLink, RelativeMarkdownLinkError> {
        let current = fs::canonicalize(current_document).map_err(|error| {
            RelativeMarkdownLinkError::CurrentDocumentUnavailable {
                path: current_document.to_path_buf(),
                kind: error.kind(),
            }
        })?;
        let current_metadata = fs::metadata(&current).map_err(|error| {
            RelativeMarkdownLinkError::CurrentDocumentUnavailable {
                path: current.clone(),
                kind: error.kind(),
            }
        })?;
        if !current_metadata.is_file() {
            return Err(RelativeMarkdownLinkError::CurrentDocumentNotFile { path: current });
        }
        let parent = current.parent().ok_or_else(|| {
            RelativeMarkdownLinkError::CurrentDocumentHasNoParent {
                path: current.clone(),
            }
        })?;
        let lexical_target = if self.relative_path.as_os_str().is_empty() {
            current.clone()
        } else {
            lexical_normalize_absolute(&parent.join(&self.relative_path)).ok_or_else(|| {
                RelativeMarkdownLinkError::InvalidLexicalPath {
                    path: parent.join(&self.relative_path),
                }
            })?
        };
        let canonical_path = fs::canonicalize(&lexical_target).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                RelativeMarkdownLinkError::TargetNotFound {
                    path: lexical_target.clone(),
                }
            } else {
                RelativeMarkdownLinkError::CanonicalizeTarget {
                    path: lexical_target.clone(),
                    kind: error.kind(),
                }
            }
        })?;
        let metadata = fs::metadata(&canonical_path).map_err(|error| {
            RelativeMarkdownLinkError::CanonicalizeTarget {
                path: canonical_path.clone(),
                kind: error.kind(),
            }
        })?;
        if !metadata.is_file() {
            return Err(RelativeMarkdownLinkError::TargetNotFile {
                path: canonical_path,
            });
        }
        if !canonical_path
            .extension()
            .is_some_and(is_markdown_extension)
        {
            return Err(RelativeMarkdownLinkError::TargetNotMarkdown {
                path: canonical_path,
            });
        }
        let location = if root.contains(&canonical_path) {
            RelativeMarkdownTargetLocation::Workspace
        } else {
            RelativeMarkdownTargetLocation::LooseFile
        };
        Ok(ResolvedRelativeMarkdownLink {
            canonical_path,
            fragment: self.fragment.clone(),
            location,
        })
    }
}

/// Existing canonical target returned by relative Markdown resolution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedRelativeMarkdownLink {
    canonical_path: PathBuf,
    fragment: Option<String>,
    location: RelativeMarkdownTargetLocation,
}

impl ResolvedRelativeMarkdownLink {
    /// Returns the existing canonical file identity used for tab deduplication.
    #[must_use]
    pub fn canonical_path(&self) -> &Path {
        &self.canonical_path
    }

    /// Returns the raw heading fragment without a leading `#`.
    #[must_use]
    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    /// Returns whether this is a workspace document or a loose file.
    #[must_use]
    pub const fn location(&self) -> RelativeMarkdownTargetLocation {
        self.location
    }
}

/// Typed relative-document resolution failures.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum RelativeMarkdownLinkError {
    /// No path or fragment was supplied.
    #[error("relative Markdown destination is empty")]
    EmptyDestination,
    /// Leading or trailing whitespace is rejected instead of being hidden.
    #[error("relative Markdown destination contains surrounding whitespace: {destination:?}")]
    SurroundingWhitespace {
        /// Rejected destination.
        destination: String,
    },
    /// Control characters are not valid local navigation input.
    #[error("relative Markdown destination contains a control character: {destination:?}")]
    ControlCharacter {
        /// Rejected destination.
        destination: String,
    },
    /// Absolute and scheme-relative local/network paths are not accepted here.
    #[error("relative Markdown destination is absolute or scheme-relative: {destination:?}")]
    AbsoluteOrNetworkPath {
        /// Rejected destination.
        destination: String,
    },
    /// No URI scheme, including otherwise safe external schemes, is opened by this resolver.
    #[error("URI scheme is not allowed for relative Markdown navigation: {scheme}")]
    SchemeNotAllowed {
        /// Normalized only for display; no handler is invoked.
        scheme: String,
    },
    /// Query strings have no local document-navigation semantics in Umark.
    #[error("query strings are not supported for relative Markdown navigation: {destination:?}")]
    QueryNotSupported {
        /// Rejected destination.
        destination: String,
    },
    /// Lexical `.`/`..` processing attempted to traverse above the filesystem root.
    #[error("relative Markdown target could not be lexically normalized: {path:?}")]
    InvalidLexicalPath {
        /// Rejected joined path.
        path: PathBuf,
    },
    /// The current document cannot be used as a resolution base.
    #[error("current document is unavailable for relative navigation: {path:?}: {kind:?}")]
    CurrentDocumentUnavailable {
        /// Current document path.
        path: PathBuf,
        /// Stable I/O category.
        kind: io::ErrorKind,
    },
    /// The current document path does not identify a regular file.
    #[error("current document is not a file: {path:?}")]
    CurrentDocumentNotFile {
        /// Rejected current document path.
        path: PathBuf,
    },
    /// The canonical current document has no parent directory.
    #[error("current document has no parent directory: {path:?}")]
    CurrentDocumentHasNoParent {
        /// Rejected current document path.
        path: PathBuf,
    },
    /// The lexically resolved target does not exist.
    #[error("relative Markdown target does not exist: {path:?}")]
    TargetNotFound {
        /// Missing lexical target.
        path: PathBuf,
    },
    /// Canonical target resolution failed for another I/O reason.
    #[error("failed to canonicalize relative Markdown target {path:?}: {kind:?}")]
    CanonicalizeTarget {
        /// Failing target.
        path: PathBuf,
        /// Stable I/O category.
        kind: io::ErrorKind,
    },
    /// The target exists but is not a regular file.
    #[error("relative Markdown target is not a file: {path:?}")]
    TargetNotFile {
        /// Existing canonical target.
        path: PathBuf,
    },
    /// The target file does not use a supported Markdown extension.
    #[error("relative document target is not Markdown: {path:?}")]
    TargetNotMarkdown {
        /// Existing canonical target.
        path: PathBuf,
    },
}

fn uri_scheme(destination: &str) -> Option<&str> {
    let colon = destination.find(':')?;
    let delimiter = destination
        .find(['/', '#', '?'])
        .unwrap_or(destination.len());
    if colon > delimiter {
        return None;
    }
    let scheme = &destination[..colon];
    let mut characters = scheme.chars();
    let first = characters.next()?;
    if !first.is_ascii_alphabetic()
        || !characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
    {
        return None;
    }
    Some(scheme)
}

fn lexical_normalize_absolute(path: &Path) -> Option<PathBuf> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return None;
                }
            }
            Component::Normal(component) => normalized.push(component),
        }
    }
    normalized.is_absolute().then_some(normalized)
}

fn is_markdown_extension(extension: &std::ffi::OsStr) -> bool {
    ["md", "markdown", "mdown", "mkd", "mkdn"]
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct ScratchTree {
        base: PathBuf,
        workspace: PathBuf,
        loose: PathBuf,
    }

    impl ScratchTree {
        fn create(label: &str) -> Result<Self, Box<dyn Error>> {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos());
            let base = std::env::temp_dir().join(format!(
                "umark-relative-link-{}-{label}-{nanos}",
                std::process::id()
            ));
            let workspace = base.join("workspace");
            let loose = base.join("loose");
            fs::create_dir_all(workspace.join("notes"))?;
            fs::create_dir_all(&loose)?;
            Ok(Self {
                base,
                workspace,
                loose,
            })
        }

        fn root(&self) -> Result<WorkspaceRoot, crate::WorkspaceError> {
            WorkspaceRoot::from_path_blocking(&self.workspace)
        }
    }

    impl Drop for ScratchTree {
        fn drop(&mut self) {
            let _result = fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn resolves_same_parent_parent_directory_and_fragment() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchTree::create("workspace")?;
        let current = scratch.workspace.join("notes/current.md");
        let sibling = scratch.workspace.join("notes/中文 😀.md");
        let guide = scratch.workspace.join("guide.markdown");
        fs::write(&current, "current")?;
        fs::write(&sibling, "sibling")?;
        fs::write(&guide, "guide")?;

        let sibling_link = RelativeMarkdownLink::try_new("./中文 😀.md#标题")?;
        let sibling_target = sibling_link.resolve_blocking(&scratch.root()?, &current)?;
        assert_eq!(sibling_target.canonical_path(), fs::canonicalize(sibling)?);
        assert_eq!(sibling_target.fragment(), Some("标题"));
        assert_eq!(
            sibling_target.location(),
            RelativeMarkdownTargetLocation::Workspace
        );

        let parent_link = RelativeMarkdownLink::try_new("../guide.markdown")?;
        assert_eq!(
            parent_link
                .resolve_blocking(&scratch.root()?, &current)?
                .canonical_path(),
            fs::canonicalize(guide)?
        );
        Ok(())
    }

    #[test]
    fn fragment_only_target_resolves_to_current_document() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchTree::create("fragment-only")?;
        let current = scratch.workspace.join("notes/current.md");
        fs::write(&current, "# Heading")?;
        let target = RelativeMarkdownLink::try_new("#heading")?
            .resolve_blocking(&scratch.root()?, &current)?;
        assert_eq!(target.canonical_path(), fs::canonicalize(current)?);
        assert_eq!(target.fragment(), Some("heading"));
        Ok(())
    }

    #[test]
    fn outside_target_is_explicitly_classified_as_loose_file() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchTree::create("loose")?;
        let current = scratch.workspace.join("current.md");
        let target = scratch.loose.join("outside.md");
        fs::write(&current, "current")?;
        fs::write(&target, "outside")?;
        let link = RelativeMarkdownLink::try_new("../loose/./outside.md")?;
        let resolved = link.resolve_blocking(&scratch.root()?, &current)?;
        assert_eq!(resolved.canonical_path(), fs::canonicalize(target)?);
        assert_eq!(
            resolved.location(),
            RelativeMarkdownTargetLocation::LooseFile
        );
        Ok(())
    }

    #[test]
    fn missing_non_file_and_non_markdown_targets_are_typed() -> Result<(), Box<dyn Error>> {
        let scratch = ScratchTree::create("failures")?;
        let current = scratch.workspace.join("current.md");
        fs::write(&current, "current")?;
        assert!(matches!(
            RelativeMarkdownLink::try_new("missing.md")?
                .resolve_blocking(&scratch.root()?, &current),
            Err(RelativeMarkdownLinkError::TargetNotFound { .. })
        ));
        fs::create_dir(scratch.workspace.join("directory.md"))?;
        assert!(matches!(
            RelativeMarkdownLink::try_new("directory.md")?
                .resolve_blocking(&scratch.root()?, &current),
            Err(RelativeMarkdownLinkError::TargetNotFile { .. })
        ));
        fs::write(scratch.workspace.join("plain.txt"), "plain")?;
        assert!(matches!(
            RelativeMarkdownLink::try_new("plain.txt")?
                .resolve_blocking(&scratch.root()?, &current),
            Err(RelativeMarkdownLinkError::TargetNotMarkdown { .. })
        ));
        Ok(())
    }

    #[test]
    fn rejects_every_scheme_absolute_network_query_and_hidden_whitespace() {
        for destination in [
            "https://example.com/note.md",
            "mailto:hello@example.com",
            "javascript:alert(1)",
            "data:text/plain,hi",
            "file:///tmp/note.md",
            "custom:note.md",
        ] {
            assert!(matches!(
                RelativeMarkdownLink::try_new(destination),
                Err(RelativeMarkdownLinkError::SchemeNotAllowed { .. })
            ));
        }
        for destination in ["/tmp/a.md", "//host/a.md", "\\\\host\\a.md"] {
            assert!(matches!(
                RelativeMarkdownLink::try_new(destination),
                Err(RelativeMarkdownLinkError::AbsoluteOrNetworkPath { .. })
            ));
        }
        assert!(matches!(
            RelativeMarkdownLink::try_new("other.md?download=1"),
            Err(RelativeMarkdownLinkError::QueryNotSupported { .. })
        ));
        assert!(matches!(
            RelativeMarkdownLink::try_new("  javascript:alert(1)"),
            Err(RelativeMarkdownLinkError::SurroundingWhitespace { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_parent_identity_lexically_normalizes_without_string_conversion() {
        use std::os::unix::ffi::OsStringExt;

        let directory = PathBuf::from("/tmp").join(OsString::from_vec(vec![b'd', 0x80]));
        let expected = directory.join("other.md");
        assert_eq!(
            lexical_normalize_absolute(&directory.join("./child/../other.md")),
            Some(expected)
        );
    }

    #[test]
    fn parsing_and_resolution_payloads_are_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RelativeMarkdownLink>();
        assert_send_sync::<ResolvedRelativeMarkdownLink>();
    }

    #[test]
    fn lexical_normalization_rejects_traversal_above_root() {
        assert!(lexical_normalize_absolute(Path::new("/../../note.md")).is_none());
        assert_eq!(
            lexical_normalize_absolute(Path::new("/a/./b/../c")),
            Some(PathBuf::from("/a/c"))
        );
    }
}
