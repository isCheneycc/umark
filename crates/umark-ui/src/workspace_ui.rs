//! Pure file-tree UI state over the renderer-neutral Workspace Core tree.
//!
//! The model stores IDs and lossless paths, not GPUI row views. Rendering can
//! request a clamped range from `visible_rows`, so even a 100,000-node scan
//! never requires 100,000 permanent view entities.

use std::collections::HashSet;
use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};

use umark_workspace::{
    TreeNodeId, WorkspaceEntryKind, WorkspaceRoot, WorkspaceTree, WorkspaceTreeNode,
};

/// Renderer-side selection, expansion, and virtual-row planning for one root.
#[derive(Debug, Default)]
pub struct WorkspaceUiModel {
    root: Option<WorkspaceRoot>,
    tree: Option<WorkspaceTree>,
    expanded_paths: HashSet<PathBuf>,
    expanded_ids: HashSet<TreeNodeId>,
    selected_path: Option<PathBuf>,
    selected_id: Option<TreeNodeId>,
    visible_rows: Vec<TreeNodeId>,
}

impl WorkspaceUiModel {
    /// Creates a model with no workspace open.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Selects a workspace root without performing a scan.
    ///
    /// A different canonical root clears tree-specific expansion and
    /// selection. Re-selecting the same root preserves path state so a refresh
    /// can remap it onto new process-local node IDs.
    pub fn set_root(&mut self, root: WorkspaceRoot) {
        let changed = self
            .root
            .as_ref()
            .is_none_or(|current| current.canonical_path() != root.canonical_path());
        self.root = Some(root);
        self.tree = None;
        self.expanded_ids.clear();
        self.selected_id = None;
        self.visible_rows.clear();
        if changed {
            self.expanded_paths.clear();
            self.selected_path = None;
        }
    }

    /// Closes the current workspace and releases all tree-derived state.
    pub fn close_workspace(&mut self) {
        self.root = None;
        self.tree = None;
        self.expanded_paths.clear();
        self.expanded_ids.clear();
        self.selected_path = None;
        self.selected_id = None;
        self.visible_rows.clear();
    }

    /// Applies a completed tree and remaps expanded/selected paths to its new IDs.
    ///
    /// # Errors
    ///
    /// Rejects trees from another canonical root without changing the current
    /// model. Workspace Core is the only public tree constructor and validates
    /// structure on the blocking scan path.
    pub fn apply_tree(&mut self, tree: WorkspaceTree) -> Result<(), WorkspaceUiError> {
        let root = self.root.as_ref().ok_or(WorkspaceUiError::NoWorkspace)?;
        let tree_root = &tree.root_node().path;
        if tree_root != root.canonical_path() {
            return Err(WorkspaceUiError::ForeignTree {
                expected_root: root.canonical_path().to_path_buf(),
                actual_root: tree_root.clone(),
            });
        }

        let (expanded_paths, expanded_ids) = remap_expanded(&tree, &self.expanded_paths);
        let selected = self
            .selected_path
            .as_ref()
            .and_then(|path| tree.node_for_path(path))
            .map(|node| (node.path.clone(), node.id));
        let selected_path = selected.as_ref().map(|(path, _)| path.clone());
        let selected_id = selected.map(|(_, id)| id);
        let visible_rows = tree.visible_flattened(&expanded_ids);

        self.tree = Some(tree);
        self.expanded_paths = expanded_paths;
        self.expanded_ids = expanded_ids;
        self.selected_path = selected_path;
        self.selected_id = selected_id;
        self.visible_rows = visible_rows;
        Ok(())
    }

    /// Restores path-based expansion before or after a scan.
    ///
    /// Paths outside the canonical root are rejected. Paths not present in a
    /// ready tree are omitted during remapping rather than converted to lossy
    /// strings or invented nodes.
    pub fn restore_expanded_paths<I>(&mut self, paths: I) -> Result<(), WorkspaceUiError>
    where
        I: IntoIterator<Item = PathBuf>,
    {
        let root = self.root.as_ref().ok_or(WorkspaceUiError::NoWorkspace)?;
        let mut restored = HashSet::new();
        for path in paths {
            if !root.contains(&path) {
                return Err(WorkspaceUiError::OutsideWorkspace {
                    root: root.canonical_path().to_path_buf(),
                    path,
                });
            }
            restored.insert(path);
        }
        self.expanded_paths = restored;
        self.remap_current_tree();
        Ok(())
    }

    /// Toggles one real directory node and recomputes visible row IDs.
    pub fn toggle_directory(&mut self, id: TreeNodeId) -> Result<bool, WorkspaceUiError> {
        let tree = self.tree.as_ref().ok_or(WorkspaceUiError::TreeNotReady)?;
        let node = tree.node(id).ok_or(WorkspaceUiError::UnknownNode { id })?;
        if node.kind != WorkspaceEntryKind::Directory {
            return Err(WorkspaceUiError::NotExpandable { id });
        }
        let expanded = if self.expanded_ids.remove(&id) {
            self.expanded_paths.remove(&node.path);
            false
        } else {
            self.expanded_ids.insert(id);
            self.expanded_paths.insert(node.path.clone());
            true
        };
        self.visible_rows = tree.visible_flattened(&self.expanded_ids);
        Ok(expanded)
    }

    /// Selects a real tree node while preserving its lossless path identity.
    pub fn select(&mut self, id: TreeNodeId) -> Result<(), WorkspaceUiError> {
        let tree = self.tree.as_ref().ok_or(WorkspaceUiError::TreeNotReady)?;
        let node = tree.node(id).ok_or(WorkspaceUiError::UnknownNode { id })?;
        self.selected_path = Some(node.path.clone());
        self.selected_id = Some(id);
        Ok(())
    }

    /// Selects a current tree node by its lossless path identity.
    ///
    /// This is the safe handoff for a context menu rendered before a later
    /// background tree refresh. A stale path is rejected without falling back
    /// to the mutable prior selection or a reused process-local node ID.
    pub fn select_path(&mut self, path: &Path) -> Result<TreeNodeId, WorkspaceUiError> {
        let tree = self.tree.as_ref().ok_or(WorkspaceUiError::TreeNotReady)?;
        let node = tree
            .node_for_path(path)
            .ok_or_else(|| WorkspaceUiError::UnknownPath {
                path: path.to_path_buf(),
            })?;
        let id = node.id;
        self.selected_path = Some(node.path.clone());
        self.selected_id = Some(id);
        Ok(id)
    }

    /// Clears tree selection without changing expansion.
    pub fn clear_selection(&mut self) {
        self.selected_path = None;
        self.selected_id = None;
    }

    /// Retargets path-based selection and expansion after an accepted
    /// workspace rename or move while retaining the currently rendered tree
    /// until the replacement background scan arrives.
    ///
    /// Process-local node IDs are deliberately left untouched during the
    /// short scan interval. [`Self::apply_tree`] remaps the updated path facts
    /// onto the replacement tree and discards paths that no longer exist.
    pub fn retarget_paths_after_file_operation(&mut self, source: &Path, destination: &Path) {
        self.expanded_paths = self
            .expanded_paths
            .iter()
            .map(|path| {
                retarget_path_prefix(path, source, destination).unwrap_or_else(|| path.clone())
            })
            .collect();
        if let Some(selected) = self.selected_path.as_mut()
            && let Some(retargeted) = retarget_path_prefix(selected, source, destination)
        {
            *selected = retargeted;
        }
    }

    /// Expands ancestor directories, selects `path`, and plans its virtual row.
    ///
    /// Returns `Ok(None)` when the current tree does not contain the path.
    pub fn reveal_path(&mut self, path: &Path) -> Result<Option<TreeRevealPlan>, WorkspaceUiError> {
        let tree = self.tree.as_ref().ok_or(WorkspaceUiError::TreeNotReady)?;
        let Some(target) = tree.node_for_path(path) else {
            return Ok(None);
        };
        let target_id = target.id;
        let target_path = target.path.clone();
        let mut ancestors = Vec::new();
        let mut cursor = tree.parent(target_id);
        while let Some(parent) = cursor {
            if parent.parent.is_some() && parent.kind == WorkspaceEntryKind::Directory {
                ancestors.push(parent.id);
                self.expanded_ids.insert(parent.id);
                self.expanded_paths.insert(parent.path.clone());
            }
            cursor = tree.parent(parent.id);
        }
        ancestors.reverse();
        self.selected_path = Some(target_path);
        self.selected_id = Some(target_id);
        self.visible_rows = tree.visible_flattened(&self.expanded_ids);
        let row = self.visible_rows.iter().position(|id| *id == target_id);
        Ok(Some(TreeRevealPlan {
            target: target_id,
            expanded_ancestors: ancestors,
            row,
        }))
    }

    /// Returns a bounded virtual-list range without allocating row views.
    #[must_use]
    pub fn plan_virtual_window(&self, requested: Range<usize>) -> VirtualTreeWindow {
        let total_rows = self.visible_rows.len();
        let start = requested.start.min(total_rows);
        let end = requested.end.min(total_rows).max(start);
        VirtualTreeWindow {
            total_rows,
            range: start..end,
        }
    }

    /// Borrows IDs for a previously planned range, clamped again against the
    /// latest row count in case a refresh occurred between planning/rendering.
    #[must_use]
    pub fn rows_for_window(&self, window: &VirtualTreeWindow) -> &[TreeNodeId] {
        let start = window.range.start.min(self.visible_rows.len());
        let end = window.range.end.min(self.visible_rows.len()).max(start);
        &self.visible_rows[start..end]
    }

    /// Returns the selected workspace root.
    #[must_use]
    pub const fn root(&self) -> Option<&WorkspaceRoot> {
        self.root.as_ref()
    }

    /// Returns the latest accepted tree.
    #[must_use]
    pub const fn tree(&self) -> Option<&WorkspaceTree> {
        self.tree.as_ref()
    }

    /// Returns the current selected process-local ID.
    #[must_use]
    pub const fn selected_id(&self) -> Option<TreeNodeId> {
        self.selected_id
    }

    /// Returns the selected lossless path identity.
    #[must_use]
    pub fn selected_path(&self) -> Option<&Path> {
        self.selected_path.as_deref()
    }

    /// Returns expanded process-local IDs for Workspace Core queries.
    #[must_use]
    pub const fn expanded_ids(&self) -> &HashSet<TreeNodeId> {
        &self.expanded_ids
    }

    /// Returns expanded paths suitable for persistence across scans/runs.
    #[must_use]
    pub const fn expanded_paths(&self) -> &HashSet<PathBuf> {
        &self.expanded_paths
    }

    /// Returns the current virtual-list order, excluding the root header.
    #[must_use]
    pub fn visible_rows(&self) -> &[TreeNodeId] {
        &self.visible_rows
    }

    /// Resolves a row ID without copying its path or label.
    #[must_use]
    pub fn node(&self, id: TreeNodeId) -> Option<&WorkspaceTreeNode> {
        self.tree.as_ref()?.node(id)
    }

    fn remap_current_tree(&mut self) {
        let Some(tree) = self.tree.as_ref() else {
            self.expanded_ids.clear();
            self.visible_rows.clear();
            return;
        };
        let (paths, ids) = remap_expanded(tree, &self.expanded_paths);
        self.expanded_paths = paths;
        self.expanded_ids = ids;
        self.visible_rows = tree.visible_flattened(&self.expanded_ids);
    }
}

fn remap_expanded(
    tree: &WorkspaceTree,
    paths: &HashSet<PathBuf>,
) -> (HashSet<PathBuf>, HashSet<TreeNodeId>) {
    let mut remapped_paths = HashSet::with_capacity(paths.len());
    let mut remapped_ids = HashSet::with_capacity(paths.len());
    for path in paths {
        if let Some(node) = tree.node_for_path(path)
            && node.kind == WorkspaceEntryKind::Directory
        {
            remapped_paths.insert(node.path.clone());
            remapped_ids.insert(node.id);
        }
    }
    (remapped_paths, remapped_ids)
}

fn retarget_path_prefix(path: &Path, source: &Path, destination: &Path) -> Option<PathBuf> {
    if path == source {
        return Some(destination.to_path_buf());
    }
    path.strip_prefix(source)
        .ok()
        .map(|suffix| destination.join(suffix))
}

/// Result of expanding ancestors to reveal a current file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TreeRevealPlan {
    /// Node selected by the reveal.
    pub target: TreeNodeId,
    /// Directory IDs newly or already required to expose the target.
    pub expanded_ancestors: Vec<TreeNodeId>,
    /// Visible virtual row after expansion; the root header has no row.
    pub row: Option<usize>,
}

/// Clamped slice of a potentially very large visible tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VirtualTreeWindow {
    /// Total logical row count at planning time.
    pub total_rows: usize,
    /// Half-open row range to materialize for this frame.
    pub range: Range<usize>,
}

/// Invalid renderer-side workspace-tree operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceUiError {
    /// No workspace root has been selected.
    NoWorkspace,
    /// The background scan has not produced a tree yet.
    TreeNotReady,
    /// A completed tree belongs to another canonical root.
    ForeignTree {
        /// Current canonical root.
        expected_root: PathBuf,
        /// Completed tree root.
        actual_root: PathBuf,
    },
    /// A restore path escapes the canonical root.
    OutsideWorkspace {
        /// Current canonical root.
        root: PathBuf,
        /// Rejected path.
        path: PathBuf,
    },
    /// A process-local node ID is not in the current tree.
    UnknownNode {
        /// Rejected ID.
        id: TreeNodeId,
    },
    /// A lossless path is not present in the currently accepted tree.
    UnknownPath {
        /// Rejected path.
        path: PathBuf,
    },
    /// The requested node is not a real directory.
    NotExpandable {
        /// Rejected ID.
        id: TreeNodeId,
    },
}

impl fmt::Display for WorkspaceUiError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoWorkspace => formatter.write_str("no workspace root is selected"),
            Self::TreeNotReady => formatter.write_str("workspace tree is not ready"),
            Self::ForeignTree {
                expected_root,
                actual_root,
            } => write!(
                formatter,
                "workspace tree root {actual_root:?} does not match {expected_root:?}"
            ),
            Self::OutsideWorkspace { root, path } => {
                write!(
                    formatter,
                    "path {path:?} is outside workspace root {root:?}"
                )
            }
            Self::UnknownNode { id } => {
                write!(
                    formatter,
                    "workspace tree does not contain node {}",
                    id.get()
                )
            }
            Self::UnknownPath { path } => {
                write!(formatter, "workspace tree does not contain path {path:?}")
            }
            Self::NotExpandable { id } => {
                write!(formatter, "workspace node {} is not a directory", id.get())
            }
        }
    }
}

impl std::error::Error for WorkspaceUiError {}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use umark_workspace::{ScanAcceptance, ScanOptions, ScanPreparation, WorkspaceScanCoordinator};

    use super::*;

    fn scratch_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!(
            "umark-ui-workspace-{}-{label}-{nanos}",
            std::process::id()
        ))
    }

    fn scan(root: &WorkspaceRoot) -> Result<WorkspaceTree, Box<dyn std::error::Error>> {
        let mut coordinator = WorkspaceScanCoordinator::new()?;
        let job = match coordinator.prepare(root.clone(), ScanOptions::default())? {
            ScanPreparation::Spawn(job) => job,
            ScanPreparation::Coalesced(_) => {
                return Err(io_error("unexpected coalesced first scan").into());
            }
        };
        match coordinator.accept(job.run()) {
            ScanAcceptance::Accepted(result) => Ok(result?),
            ScanAcceptance::StaleGeneration => Err(io_error("unexpected stale scan").into()),
            ScanAcceptance::ForeignCoordinator => Err(io_error("unexpected foreign scan").into()),
            ScanAcceptance::Duplicate => Err(io_error("unexpected duplicate scan").into()),
        }
    }

    fn io_error(message: &'static str) -> std::io::Error {
        std::io::Error::other(message)
    }

    #[test]
    fn expansion_selection_and_reveal_use_tree_ids() -> Result<(), Box<dyn std::error::Error>> {
        let path = scratch_path("reveal");
        let nested = path.join("notes").join("deep");
        fs::create_dir_all(&nested)?;
        let file = nested.join("one.md");
        fs::write(&file, b"# one\n")?;
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let canonical_file = root.canonical_path().join("notes/deep/one.md");
        let tree = scan(&root)?;
        let mut model = WorkspaceUiModel::new();
        model.set_root(root);
        model.apply_tree(tree)?;

        let plan = model
            .reveal_path(&canonical_file)?
            .ok_or_else(|| io_error("file should be present"))?;
        assert_eq!(model.selected_id(), Some(plan.target));
        assert_eq!(model.selected_path(), Some(canonical_file.as_path()));
        assert_eq!(plan.expanded_ancestors.len(), 2);
        assert!(plan.row.is_some());
        assert!(model.visible_rows().contains(&plan.target));
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn refresh_remaps_paths_to_new_process_local_ids() -> Result<(), Box<dyn std::error::Error>> {
        let path = scratch_path("refresh");
        let directory = path.join("notes");
        fs::create_dir_all(&directory)?;
        fs::write(directory.join("one.md"), b"one")?;
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let canonical_directory = root.canonical_path().join("notes");
        let first_tree = scan(&root)?;
        let mut model = WorkspaceUiModel::new();
        model.set_root(root.clone());
        model.apply_tree(first_tree)?;
        model.restore_expanded_paths([canonical_directory.clone()])?;
        let first_id = model
            .expanded_ids()
            .iter()
            .next()
            .copied()
            .ok_or_else(|| io_error("directory should map"))?;

        fs::write(directory.join("two.md"), b"two")?;
        let second_tree = scan(&root)?;
        model.apply_tree(second_tree)?;
        let remapped = model
            .expanded_ids()
            .iter()
            .next()
            .copied()
            .ok_or_else(|| io_error("directory should remap"))?;
        assert_eq!(model.expanded_paths().len(), 1);
        assert_eq!(model.visible_rows().len(), 3);
        // Scanner allocations are deterministic today, but path truth — not
        // equality or inequality of ephemeral IDs — is the refresh invariant.
        assert_eq!(
            model.node(remapped).map(|node| node.path.as_path()),
            Some(canonical_directory.as_path())
        );
        assert_eq!(
            model.node(first_id).map(|node| node.path.as_path()),
            Some(canonical_directory.as_path())
        );
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn rename_retargets_selected_and_expanded_paths_before_refresh()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = scratch_path("retarget");
        let old_directory = path.join("旧目录 😀");
        fs::create_dir_all(&old_directory)?;
        fs::write(old_directory.join("文档.md"), b"# heading")?;
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let old_canonical = root.canonical_path().join("旧目录 😀");
        let old_file = old_canonical.join("文档.md");
        let new_canonical = root.canonical_path().join("新目录 😀");
        let new_file = new_canonical.join("文档.md");
        let mut model = WorkspaceUiModel::new();
        model.set_root(root.clone());
        model.apply_tree(scan(&root)?)?;
        model.restore_expanded_paths([old_canonical.clone()])?;
        model
            .reveal_path(&old_file)?
            .ok_or_else(|| io_error("source file should be visible"))?;

        fs::rename(&old_canonical, &new_canonical)?;
        model.retarget_paths_after_file_operation(&old_canonical, &new_canonical);
        assert!(model.expanded_paths().contains(&new_canonical));
        assert_eq!(model.selected_path(), Some(new_file.as_path()));
        model.apply_tree(scan(&root)?)?;
        assert!(model.expanded_paths().contains(&new_canonical));
        assert_eq!(model.selected_path(), Some(new_file.as_path()));
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn outside_restore_path_fails_without_partial_mutation()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = scratch_path("containment");
        fs::create_dir_all(&path)?;
        let root = WorkspaceRoot::from_path_blocking(&path)?;
        let mut model = WorkspaceUiModel::new();
        model.set_root(root);
        assert!(matches!(
            model.restore_expanded_paths([path.join(".."), path.join("inside")]),
            Err(WorkspaceUiError::OutsideWorkspace { .. })
        ));
        assert!(model.expanded_paths().is_empty());
        fs::remove_dir_all(path)?;
        Ok(())
    }

    #[test]
    fn virtual_window_planning_stays_bounded_for_one_hundred_thousand_rows()
    -> Result<(), umark_workspace::WorkspaceError> {
        let mut model = WorkspaceUiModel::new();
        model.visible_rows = (1..=100_000)
            .map(TreeNodeId::try_new)
            .collect::<Result<Vec<_>, _>>()?;
        let plan = model.plan_virtual_window(49_995..50_035);
        assert_eq!(plan.total_rows, 100_000);
        assert_eq!(plan.range, 49_995..50_035);
        assert_eq!(model.rows_for_window(&plan).len(), 40);

        let past_end = model.plan_virtual_window(100_100..100_200);
        assert_eq!(past_end.range, 100_000..100_000);
        assert!(model.rows_for_window(&past_end).is_empty());
        Ok(())
    }
}
