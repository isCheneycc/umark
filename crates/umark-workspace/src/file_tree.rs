use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ignore::{DirEntry, WalkBuilder};

use crate::file_filter::{WorkspaceEntryKind, classify_workspace_entry};
use crate::workspace::{
    IdentityAllocator, TreeNodeId, WorkspaceError, WorkspaceRoot, WorkspaceStage,
};

/// Default maximum number of nodes retained by one scan, including the root.
pub const DEFAULT_MAX_NODES: usize = 100_000;
/// Default maximum accepted depth below the workspace root.
pub const DEFAULT_MAX_DEPTH: usize = 128;

/// Resource and visibility policy for one workspace scan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScanOptions {
    max_nodes: usize,
    max_depth: usize,
    include_hidden: bool,
}

/// Descriptive alias for [`ScanOptions`] used at workspace integration seams.
pub type WorkspaceScanOptions = ScanOptions;

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            max_nodes: DEFAULT_MAX_NODES,
            max_depth: DEFAULT_MAX_DEPTH,
            include_hidden: false,
        }
    }
}

impl ScanOptions {
    /// Constructs a checked scan policy. At least one node is required for the root.
    pub fn new(
        max_nodes: usize,
        max_depth: usize,
        include_hidden: bool,
    ) -> Result<Self, WorkspaceError> {
        if max_nodes == 0 {
            return Err(WorkspaceError::NodeLimitReached { limit: 0 });
        }
        Ok(Self {
            max_nodes,
            max_depth,
            include_hidden,
        })
    }

    /// Maximum retained nodes, including the root.
    pub const fn max_nodes(&self) -> usize {
        self.max_nodes
    }

    /// Maximum accepted depth, where the root is depth zero.
    pub const fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Whether ordinary dotfiles are shown. `.git` is always excluded.
    pub const fn include_hidden(&self) -> bool {
        self.include_hidden
    }
}

/// Recoverable issue discovered while producing a partial workspace tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceDiagnostic {
    error: WorkspaceError,
}

impl WorkspaceDiagnostic {
    /// Wraps a typed workspace error as a non-fatal scan diagnostic.
    pub const fn new(error: WorkspaceError) -> Self {
        Self { error }
    }

    /// Returns the typed diagnostic payload.
    pub const fn error(&self) -> &WorkspaceError {
        &self.error
    }
}

/// One renderer-neutral node in a scanned workspace tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceTreeNode {
    /// Process-local node identity.
    pub id: TreeNodeId,
    /// Parent identity; the root has no parent.
    pub parent: Option<TreeNodeId>,
    /// Canonical-root-relative physical path identity.
    pub path: PathBuf,
    /// Lossless platform filename used for labels.
    pub display_name: OsString,
    /// Coarse type used by tree presentation.
    pub kind: WorkspaceEntryKind,
    /// Depth below the root, whose depth is zero.
    pub depth: u32,
    /// Child identities in deterministic presentation order.
    pub children: Vec<TreeNodeId>,
}

/// Immutable result of a workspace scan.
#[derive(Clone, Debug)]
pub struct WorkspaceTree {
    root_path: PathBuf,
    root_id: TreeNodeId,
    nodes: HashMap<TreeNodeId, WorkspaceTreeNode>,
    paths: HashMap<PathBuf, TreeNodeId>,
    diagnostics: Vec<WorkspaceDiagnostic>,
}

impl WorkspaceTree {
    /// Returns the tree root. Scan construction guarantees its presence.
    pub fn root_node(&self) -> &WorkspaceTreeNode {
        // The root is inserted unconditionally and never removed.
        &self.nodes[&self.root_id]
    }

    /// Looks up a process-local node identity.
    pub fn node(&self, id: TreeNodeId) -> Option<&WorkspaceTreeNode> {
        self.nodes.get(&id)
    }

    /// Returns the node's ordered children.
    pub fn children(&self, id: TreeNodeId) -> Option<&[TreeNodeId]> {
        self.nodes.get(&id).map(|node| node.children.as_slice())
    }

    /// Returns a node's parent, or `None` for the root/unknown IDs.
    pub fn parent(&self, id: TreeNodeId) -> Option<&WorkspaceTreeNode> {
        self.nodes
            .get(&id)
            .and_then(|node| node.parent)
            .and_then(|parent| self.nodes.get(&parent))
    }

    /// Looks up a node by its lossless physical path identity.
    pub fn node_for_path(&self, path: &Path) -> Option<&WorkspaceTreeNode> {
        self.paths.get(path).and_then(|id| self.nodes.get(id))
    }

    /// Produces virtual-list row IDs without copying path strings.
    ///
    /// The root is a separate workspace header and is omitted from the result.
    /// Its direct children are always visible; descendants appear only when
    /// their directory ancestor is in `expanded_directories`. Unknown IDs are
    /// safely ignored.
    pub fn visible_flattened(&self, expanded_directories: &HashSet<TreeNodeId>) -> Vec<TreeNodeId> {
        let mut visible = Vec::new();
        let mut stack = self
            .root_node()
            .children
            .iter()
            .rev()
            .copied()
            .collect::<Vec<_>>();
        while let Some(id) = stack.pop() {
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            visible.push(id);
            if node.kind == WorkspaceEntryKind::Directory && expanded_directories.contains(&id) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        visible
    }

    /// Iterates supported Markdown file nodes in deterministic scan order.
    pub fn markdown_files(&self) -> impl Iterator<Item = &WorkspaceTreeNode> {
        self.visible_all()
            .filter(|node| node.kind == WorkspaceEntryKind::MarkdownFile)
    }

    /// Returns non-fatal scan diagnostics, including resource truncation.
    pub fn diagnostics(&self) -> &[WorkspaceDiagnostic] {
        &self.diagnostics
    }

    /// Returns the number of retained nodes, including the root.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Returns whether the tree contains no entries beyond its required root.
    pub fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    /// Verifies containment, parent/child consistency, depths, and acyclicity.
    pub fn validate(&self) -> Result<(), WorkspaceError> {
        let Some(root) = self.nodes.get(&self.root_id) else {
            return Err(invalid_tree("root ID is missing"));
        };
        if root.parent.is_some() || root.depth != 0 {
            return Err(invalid_tree("root parent/depth is invalid"));
        }
        if root.path != self.root_path {
            return Err(invalid_tree("root path does not match tree identity"));
        }
        for (id, node) in &self.nodes {
            if *id != node.id {
                return Err(invalid_tree("node map key does not match node ID"));
            }
            if !crate::persistence::lexically_within(&self.root_path, &node.path) {
                return Err(WorkspaceError::OutsideWorkspace {
                    root: self.root_path.clone(),
                    path: node.path.clone(),
                });
            }
            if let Some(parent_id) = node.parent {
                let Some(parent) = self.nodes.get(&parent_id) else {
                    return Err(invalid_tree("node references a missing parent"));
                };
                if !parent.children.contains(id) {
                    return Err(invalid_tree("parent does not reference its child"));
                }
                if node.depth != parent.depth.saturating_add(1) {
                    return Err(invalid_tree("node depth does not follow its parent"));
                }
            }
            for child_id in &node.children {
                let Some(child) = self.nodes.get(child_id) else {
                    return Err(invalid_tree("node references a missing child"));
                };
                if child.parent != Some(*id) {
                    return Err(invalid_tree("child points at a different parent"));
                }
            }
            let mut ancestors = HashSet::new();
            let mut cursor = node.parent;
            while let Some(parent_id) = cursor {
                if !ancestors.insert(parent_id) {
                    return Err(invalid_tree("parent cycle detected"));
                }
                cursor = self.nodes.get(&parent_id).and_then(|parent| parent.parent);
            }
        }
        Ok(())
    }

    fn visible_all(&self) -> impl Iterator<Item = &WorkspaceTreeNode> {
        let mut ordered = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![self.root_id];
        while let Some(id) = stack.pop() {
            if let Some(node) = self.nodes.get(&id) {
                ordered.push(node);
                stack.extend(node.children.iter().rev().copied());
            }
        }
        ordered.into_iter()
    }
}

fn invalid_tree(detail: &str) -> WorkspaceError {
    WorkspaceError::InvalidTree {
        detail: detail.to_owned(),
    }
}

#[derive(Debug)]
struct NodeDraft {
    path: PathBuf,
    display_name: OsString,
    kind: WorkspaceEntryKind,
    depth: u32,
}

#[derive(Clone, Debug)]
struct NaturalNameKey {
    original: OsString,
    folded: Vec<u8>,
}

impl NaturalNameKey {
    fn new(name: OsString) -> Self {
        let folded = name.to_str().map_or_else(
            || {
                name.as_encoded_bytes()
                    .iter()
                    .map(u8::to_ascii_lowercase)
                    .collect()
            },
            |text| {
                text.chars()
                    .flat_map(char::to_lowercase)
                    .collect::<String>()
                    .into_bytes()
            },
        );
        Self {
            original: name,
            folded,
        }
    }

    fn cmp(&self, other: &Self) -> Ordering {
        let semantic = natural_cmp_bytes(&self.folded, &other.folded);
        semantic.then_with(|| {
            self.original
                .as_encoded_bytes()
                .cmp(other.original.as_encoded_bytes())
        })
    }
}

pub(crate) fn scan_workspace(
    root: &WorkspaceRoot,
    options: &ScanOptions,
) -> Result<WorkspaceTree, WorkspaceError> {
    let mut builder = WalkBuilder::new(root.canonical_path());
    builder
        .hidden(!options.include_hidden)
        .ignore(true)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(true)
        .require_git(false)
        .follow_links(false)
        .max_depth(Some(options.max_depth.saturating_add(1)))
        .filter_entry(|entry| entry.depth() == 0 || entry.file_name() != OsStr::new(".git"));

    let mut diagnostics = Vec::new();
    let mut drafts = Vec::new();
    let mut depth_diagnostic_emitted = false;
    for entry in builder.build() {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                diagnostics.push(ignore_diagnostic(&error));
                continue;
            }
        };
        if let Some(error) = entry.error() {
            diagnostics.push(ignore_diagnostic(error));
        }
        if entry.depth() > options.max_depth {
            if !depth_diagnostic_emitted {
                diagnostics.push(WorkspaceDiagnostic::new(
                    WorkspaceError::DepthLimitReached {
                        path: entry.path().to_path_buf(),
                        limit: options.max_depth,
                    },
                ));
                depth_diagnostic_emitted = true;
            }
            continue;
        }
        if drafts.len() >= options.max_nodes {
            diagnostics.push(WorkspaceDiagnostic::new(WorkspaceError::NodeLimitReached {
                limit: options.max_nodes,
            }));
            break;
        }
        if !root.contains(entry.path()) {
            diagnostics.push(WorkspaceDiagnostic::new(WorkspaceError::OutsideWorkspace {
                root: root.canonical_path().to_path_buf(),
                path: entry.path().to_path_buf(),
            }));
            continue;
        }
        let Some(file_type) = entry.file_type() else {
            diagnostics.push(WorkspaceDiagnostic::new(WorkspaceError::ScanFailed {
                stage: WorkspaceStage::ScanWalk,
                path: Some(entry.path().to_path_buf()),
                kind: None,
                message: "walker did not provide an entry type".to_owned(),
            }));
            continue;
        };
        let symlink_target_is_directory = if file_type.is_symlink() {
            match fs::metadata(entry.path()) {
                Ok(metadata) => Some(metadata.is_dir()),
                Err(error) => {
                    diagnostics.push(io_diagnostic(entry.path(), &error));
                    None
                }
            }
        } else {
            None
        };
        let depth = match u32::try_from(entry.depth()) {
            Ok(depth) => depth,
            Err(_) => {
                diagnostics.push(WorkspaceDiagnostic::new(
                    WorkspaceError::DepthLimitReached {
                        path: entry.path().to_path_buf(),
                        limit: options.max_depth,
                    },
                ));
                continue;
            }
        };
        drafts.push(NodeDraft {
            path: entry.path().to_path_buf(),
            display_name: entry_display_name(&entry, root),
            kind: classify_workspace_entry(entry.path(), file_type, symlink_target_is_directory),
            depth,
        });
    }

    build_tree(root, drafts, diagnostics)
}

fn entry_display_name(entry: &DirEntry, root: &WorkspaceRoot) -> OsString {
    if entry.depth() == 0 {
        root.display_path()
            .file_name()
            .or_else(|| root.canonical_path().file_name())
            .unwrap_or_else(|| root.canonical_path().as_os_str())
            .to_os_string()
    } else {
        entry.file_name().to_os_string()
    }
}

fn build_tree(
    root: &WorkspaceRoot,
    drafts: Vec<NodeDraft>,
    mut diagnostics: Vec<WorkspaceDiagnostic>,
) -> Result<WorkspaceTree, WorkspaceError> {
    let mut allocator = IdentityAllocator::default();
    let mut nodes: HashMap<TreeNodeId, WorkspaceTreeNode> = HashMap::new();
    let mut paths = HashMap::new();
    for draft in drafts {
        let id = allocator.allocate_tree_node()?;
        let parent = if draft.depth == 0 {
            None
        } else {
            draft
                .path
                .parent()
                .and_then(|path| paths.get(path).copied())
        };
        if draft.depth > 0 && parent.is_none() {
            diagnostics.push(WorkspaceDiagnostic::new(WorkspaceError::ScanFailed {
                stage: WorkspaceStage::TreeValidation,
                path: Some(draft.path),
                kind: None,
                message: "entry parent was not retained".to_owned(),
            }));
            continue;
        }
        let path = draft.path;
        let node = WorkspaceTreeNode {
            id,
            parent,
            path: path.clone(),
            display_name: draft.display_name,
            kind: draft.kind,
            depth: draft.depth,
            children: Vec::new(),
        };
        paths.insert(path, id);
        nodes.insert(id, node);
        if let Some(parent_id) = parent
            && let Some(parent_node) = nodes.get_mut(&parent_id)
        {
            parent_node.children.push(id);
        }
    }
    let Some(root_id) = paths.get(root.canonical_path()).copied() else {
        return Err(invalid_tree("scanner did not retain the root"));
    };
    let snapshots = nodes
        .iter()
        .map(|(id, node)| {
            (
                *id,
                (node.kind, NaturalNameKey::new(node.display_name.clone())),
            )
        })
        .collect::<HashMap<_, _>>();
    for node in nodes.values_mut() {
        node.children.sort_by(|left, right| {
            let left_key = snapshots.get(left);
            let right_key = snapshots.get(right);
            match (left_key, right_key) {
                (Some((left_kind, left_name)), Some((right_kind, right_name))) => left_kind
                    .sort_rank()
                    .cmp(&right_kind.sort_rank())
                    .then_with(|| left_name.cmp(right_name)),
                _ => left.cmp(right),
            }
        });
    }
    let tree = WorkspaceTree {
        root_path: root.canonical_path().to_path_buf(),
        root_id,
        nodes,
        paths,
        diagnostics,
    };
    tree.validate()?;
    Ok(tree)
}

#[cfg(test)]
fn natural_cmp_os(left: &OsStr, right: &OsStr) -> Ordering {
    NaturalNameKey::new(left.to_os_string()).cmp(&NaturalNameKey::new(right.to_os_string()))
}

fn natural_cmp_bytes(left_bytes: &[u8], right_bytes: &[u8]) -> Ordering {
    let mut left_index = 0;
    let mut right_index = 0;
    while left_index < left_bytes.len() && right_index < right_bytes.len() {
        if left_bytes[left_index].is_ascii_digit() && right_bytes[right_index].is_ascii_digit() {
            let (next_left, left_digits) = digit_run(left_bytes, left_index);
            let (next_right, right_digits) = digit_run(right_bytes, right_index);
            let comparison = left_digits
                .len()
                .cmp(&right_digits.len())
                .then_with(|| left_digits.cmp(right_digits));
            if comparison != Ordering::Equal {
                return comparison;
            }
            left_index = next_left;
            right_index = next_right;
            continue;
        }
        let comparison = left_bytes[left_index].cmp(&right_bytes[right_index]);
        if comparison != Ordering::Equal {
            return comparison;
        }
        left_index += 1;
        right_index += 1;
    }
    left_bytes
        .len()
        .cmp(&right_bytes.len())
        .then_with(|| left_bytes.cmp(right_bytes))
}

fn digit_run(bytes: &[u8], start: usize) -> (usize, &[u8]) {
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    let mut significant = start;
    while significant + 1 < end && bytes[significant] == b'0' {
        significant += 1;
    }
    (end, &bytes[significant..end])
}

fn ignore_diagnostic(error: &ignore::Error) -> WorkspaceDiagnostic {
    let path = ignore_error_path(error);
    let kind = error.io_error().map(io::Error::kind);
    if kind == Some(io::ErrorKind::PermissionDenied) {
        return WorkspaceDiagnostic::new(WorkspaceError::PermissionDenied {
            stage: WorkspaceStage::ScanWalk,
            path: path.unwrap_or_default(),
            kind: io::ErrorKind::PermissionDenied,
        });
    }
    WorkspaceDiagnostic::new(WorkspaceError::ScanFailed {
        stage: WorkspaceStage::ScanWalk,
        path,
        kind,
        message: error.to_string(),
    })
}

fn ignore_error_path(error: &ignore::Error) -> Option<PathBuf> {
    match error {
        ignore::Error::WithPath { path, .. } => Some(path.clone()),
        ignore::Error::WithLineNumber { err, .. } | ignore::Error::WithDepth { err, .. } => {
            ignore_error_path(err)
        }
        ignore::Error::Partial(errors) => errors.iter().find_map(ignore_error_path),
        ignore::Error::Loop { child, .. } => Some(child.clone()),
        ignore::Error::Io(_)
        | ignore::Error::Glob { .. }
        | ignore::Error::UnrecognizedFileType(_)
        | ignore::Error::InvalidDefinition => None,
    }
}

fn io_diagnostic(path: &Path, error: &io::Error) -> WorkspaceDiagnostic {
    if error.kind() == io::ErrorKind::PermissionDenied {
        WorkspaceDiagnostic::new(WorkspaceError::PermissionDenied {
            stage: WorkspaceStage::ScanWalk,
            path: path.to_path_buf(),
            kind: error.kind(),
        })
    } else {
        WorkspaceDiagnostic::new(WorkspaceError::ScanFailed {
            stage: WorkspaceStage::ScanWalk,
            path: Some(path.to_path_buf()),
            kind: Some(error.kind()),
            message: error.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-workspace-tree-{}-{label}-{nanos}",
            std::process::id()
        ))
    }

    fn scan_fixture(
        label: &str,
        populate: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(PathBuf, WorkspaceTree), Box<dyn std::error::Error>> {
        let path = scratch_path(label);
        fs::create_dir_all(&path)?;
        populate(&path)?;
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let tree = scan_workspace(&root, &ScanOptions::default())?;
        Ok((path, tree))
    }

    #[test]
    fn scanner_respects_ignore_hidden_and_git_rules() -> Result<(), Box<dyn std::error::Error>> {
        let (path, tree) = scan_fixture("ignore", |root| {
            fs::create_dir_all(root.join(".git/info"))?;
            fs::write(root.join(".gitignore"), "ignored.md\nnested/*.md\n")?;
            fs::write(root.join(".git/info/exclude"), "excluded-local.md\n")?;
            fs::write(root.join(".ignore"), "ignored-by-dot-ignore.md\n")?;
            fs::write(root.join("visible.md"), "")?;
            fs::write(root.join("ignored.md"), "")?;
            fs::write(root.join("excluded-local.md"), "")?;
            fs::write(root.join("ignored-by-dot-ignore.md"), "")?;
            fs::write(root.join(".hidden.md"), "")?;
            fs::create_dir_all(root.join("nested"))?;
            fs::write(root.join("nested/.gitignore"), "child.md\n")?;
            fs::write(root.join("nested/ignored.md"), "")?;
            fs::write(root.join("nested/child.md"), "")?;
            Ok(())
        })?;
        let names = tree
            .markdown_files()
            .map(|node| node.display_name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["visible.md"]);
        assert!(tree.node_for_path(&path.join(".git")).is_none());
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn scanner_classifies_images_and_other_visible_files() -> Result<(), Box<dyn std::error::Error>>
    {
        let (path, tree) = scan_fixture("classification", |root| {
            fs::write(root.join("diagram.SVG"), "")?;
            fs::write(root.join("notes.txt"), "")?;
            Ok(())
        })?;
        assert_eq!(
            tree.node_for_path(&tree.root_node().path.join("diagram.SVG"))
                .map(|node| node.kind),
            Some(WorkspaceEntryKind::ImageFile)
        );
        assert_eq!(
            tree.node_for_path(&tree.root_node().path.join("notes.txt"))
                .map(|node| node.kind),
            Some(WorkspaceEntryKind::UnsupportedFile)
        );
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn tree_queries_preserve_parent_child_and_validate_acyclic_structure()
    -> Result<(), Box<dyn std::error::Error>> {
        let (path, tree) = scan_fixture("structure", |root| {
            fs::create_dir(root.join("folder"))?;
            fs::write(root.join("folder/note.md"), "")?;
            Ok(())
        })?;
        tree.validate()?;
        let folder = tree
            .node_for_path(&tree.root_node().path.join("folder"))
            .ok_or("folder missing")?;
        let note = tree
            .node_for_path(&tree.root_node().path.join("folder/note.md"))
            .ok_or("note missing")?;
        assert_eq!(
            tree.parent(note.id).map(|parent| parent.id),
            Some(folder.id)
        );
        assert_eq!(tree.children(folder.id), Some([note.id].as_slice()));
        let folder_id = folder.id;
        let mut corrupted = tree.clone();
        let corrupted_folder = corrupted
            .nodes
            .get_mut(&folder_id)
            .ok_or("corrupted fixture folder missing")?;
        corrupted_folder.parent = Some(folder_id);
        corrupted_folder.children.push(folder_id);
        assert!(matches!(
            corrupted.validate(),
            Err(WorkspaceError::InvalidTree { .. })
        ));
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn synthetic_hundred_thousand_node_virtualization_plan_is_bounded()
    -> Result<(), Box<dyn std::error::Error>> {
        let root_path = PathBuf::from("/synthetic-umark-workspace");
        let root_id = TreeNodeId::try_new(1)?;
        let mut root_children = Vec::with_capacity(DEFAULT_MAX_NODES - 1);
        let mut nodes = HashMap::with_capacity(DEFAULT_MAX_NODES);
        let mut paths = HashMap::with_capacity(DEFAULT_MAX_NODES);
        for raw in 2..=u64::try_from(DEFAULT_MAX_NODES)? {
            let id = TreeNodeId::try_new(raw)?;
            let path = root_path.join(format!("note-{raw}.md"));
            root_children.push(id);
            paths.insert(path.clone(), id);
            nodes.insert(
                id,
                WorkspaceTreeNode {
                    id,
                    parent: Some(root_id),
                    path,
                    display_name: OsString::from(format!("note-{raw}.md")),
                    kind: WorkspaceEntryKind::MarkdownFile,
                    depth: 1,
                    children: Vec::new(),
                },
            );
        }
        paths.insert(root_path.clone(), root_id);
        nodes.insert(
            root_id,
            WorkspaceTreeNode {
                id: root_id,
                parent: None,
                path: root_path.clone(),
                display_name: OsString::from("synthetic-umark-workspace"),
                kind: WorkspaceEntryKind::Directory,
                depth: 0,
                children: root_children,
            },
        );
        let tree = WorkspaceTree {
            root_path,
            root_id,
            nodes,
            paths,
            diagnostics: Vec::new(),
        };
        assert_eq!(
            tree.visible_flattened(&HashSet::new()).len(),
            DEFAULT_MAX_NODES - 1
        );
        assert_eq!(tree.len(), DEFAULT_MAX_NODES);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn scanner_retains_non_utf8_path_identity() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::ffi::OsStringExt;

        let path = scratch_path("non-utf8");
        fs::create_dir_all(&path)?;
        let name = OsString::from_vec(vec![b'n', b'o', 0xFF, b'.', b'm', b'd']);
        if let Err(error) = fs::write(path.join(&name), "") {
            #[cfg(target_os = "macos")]
            if error.raw_os_error() == Some(92) {
                fs::remove_dir_all(path)?;
                return Ok(());
            }
            return Err(error.into());
        }
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let tree = scan_workspace(&root, &ScanOptions::default())?;
        let node = tree
            .node_for_path(&root.canonical_path().join(&name))
            .ok_or("non-UTF8 node missing")?;
        assert_eq!(node.display_name, name);
        assert_eq!(node.kind, WorkspaceEntryKind::UnsupportedFile);
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn scanner_sorts_folders_then_types_and_natural_names() -> Result<(), Box<dyn std::error::Error>>
    {
        let (path, tree) = scan_fixture("sort", |root| {
            fs::create_dir(root.join("folder10"))?;
            fs::create_dir(root.join("folder2"))?;
            fs::write(root.join("note10.md"), "")?;
            fs::write(root.join("note2.md"), "")?;
            fs::write(root.join("image.png"), "")?;
            fs::write(root.join("z.txt"), "")?;
            Ok(())
        })?;
        let names = tree
            .root_node()
            .children
            .iter()
            .filter_map(|id| tree.node(*id))
            .map(|node| node.display_name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "folder2",
                "folder10",
                "note2.md",
                "note10.md",
                "image.png",
                "z.txt"
            ]
        );
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn visible_flattened_honors_expansion_without_copying_paths()
    -> Result<(), Box<dyn std::error::Error>> {
        let (path, tree) = scan_fixture("expanded", |root| {
            fs::create_dir(root.join("folder"))?;
            fs::write(root.join("folder/nested.md"), "")?;
            fs::write(root.join("top.md"), "")?;
            Ok(())
        })?;
        let collapsed = tree.visible_flattened(&HashSet::new());
        assert_eq!(collapsed.len(), 2);
        let canonical_root = tree.root_node().path.clone();
        let folder = tree
            .node_for_path(&canonical_root.join("folder"))
            .map(|node| node.id)
            .ok_or("folder missing")?;
        let expanded = tree.visible_flattened(&HashSet::from([folder]));
        assert_eq!(expanded.len(), 3);
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn resource_limits_return_partial_tree_with_diagnostics()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = scratch_path("limits");
        fs::create_dir_all(path.join("a/b"))?;
        fs::write(path.join("one.md"), "")?;
        fs::write(path.join("two.md"), "")?;
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let node_limited = scan_workspace(&root, &ScanOptions::new(2, 128, false)?)?;
        assert_eq!(node_limited.len(), 2);
        assert!(node_limited.diagnostics().iter().any(|diagnostic| matches!(
            diagnostic.error(),
            WorkspaceError::NodeLimitReached { limit: 2 }
        )));
        let depth_limited = scan_workspace(&root, &ScanOptions::new(100, 1, false)?)?;
        assert!(
            depth_limited
                .diagnostics()
                .iter()
                .any(|diagnostic| matches!(
                    diagnostic.error(),
                    WorkspaceError::DepthLimitReached { limit: 1, .. }
                ))
        );
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn scanner_does_not_follow_directory_symlinks() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let outside = scratch_path("symlink-outside");
        let root_path = scratch_path("symlink-root");
        fs::create_dir_all(&outside)?;
        fs::create_dir_all(&root_path)?;
        fs::write(outside.join("escaped.md"), "")?;
        symlink(&outside, root_path.join("linked"))?;
        let root = WorkspaceRoot::from_path_blocking(&root_path)?;
        let tree = scan_workspace(&root, &ScanOptions::default())?;
        let link = tree
            .node_for_path(&tree.root_node().path.join("linked"))
            .ok_or("link missing")?;
        assert_eq!(link.kind, WorkspaceEntryKind::SymlinkDirectory);
        assert!(link.children.is_empty());
        assert!(
            tree.node_for_path(&tree.root_node().path.join("linked/escaped.md"))
                .is_none()
        );
        fs::remove_dir_all(root_path)?;
        fs::remove_dir_all(outside)?;
        Ok(())
    }

    #[test]
    fn permission_errors_are_typed_diagnostics() {
        let error = ignore::Error::Io(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(matches!(
            ignore_diagnostic(&error).error(),
            WorkspaceError::PermissionDenied {
                stage: WorkspaceStage::ScanWalk,
                kind: io::ErrorKind::PermissionDenied,
                ..
            }
        ));
    }

    #[test]
    fn natural_sort_is_case_insensitive_with_raw_fallback() {
        assert_eq!(
            natural_cmp_os(OsStr::new("file2"), OsStr::new("file10")),
            Ordering::Less
        );
        assert_eq!(
            natural_cmp_os(OsStr::new("A"), OsStr::new("a")),
            Ordering::Less
        );
        assert_eq!(
            natural_cmp_os(OsStr::new("Ä2"), OsStr::new("ä10")),
            Ordering::Less
        );
    }
}
