use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::workspace::{DocumentSessionId, IdentityAllocator, WorkspaceError};

/// Renderer-neutral descriptor for one open document tab.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabDescriptor {
    /// Process-local session identity.
    pub id: DocumentSessionId,
    /// User-facing selected path.
    pub path: PathBuf,
    /// Canonical path used for de-duplication.
    pub canonical_path: PathBuf,
    /// Lossless platform filename used as the tab title.
    pub title: OsString,
}

/// Whether `open_or_focus` created a tab or focused an existing one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabOpenStatus {
    /// A new descriptor was appended.
    Opened,
    /// An existing canonical path was activated.
    FocusedExisting,
}

/// Result of an open-or-focus request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TabOpenOutcome {
    /// Resulting document session.
    pub id: DocumentSessionId,
    /// Whether the tab was new or de-duplicated.
    pub status: TabOpenStatus,
}

/// Ordered tab and active-session state without document or UI ownership.
#[derive(Clone, Debug, Default)]
pub struct TabModel {
    tabs: Vec<TabDescriptor>,
    active: Option<DocumentSessionId>,
    allocator: IdentityAllocator,
}

impl TabModel {
    /// Creates an empty tab model.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens a canonical path exactly once, or focuses the existing tab.
    pub fn open_or_focus(
        &mut self,
        path: PathBuf,
        canonical_path: PathBuf,
    ) -> Result<TabOpenOutcome, WorkspaceError> {
        if let Some(existing) = self
            .tabs
            .iter()
            .find(|tab| tab.canonical_path == canonical_path)
        {
            self.active = Some(existing.id);
            return Ok(TabOpenOutcome {
                id: existing.id,
                status: TabOpenStatus::FocusedExisting,
            });
        }
        let id = self.allocator.allocate_document_session()?;
        let title = path
            .file_name()
            .unwrap_or_else(|| path.as_os_str())
            .to_os_string();
        self.tabs.push(TabDescriptor {
            id,
            path,
            canonical_path,
            title,
        });
        self.active = Some(id);
        Ok(TabOpenOutcome {
            id,
            status: TabOpenStatus::Opened,
        })
    }

    /// Activates an existing session.
    pub fn activate(&mut self, id: DocumentSessionId) -> Result<(), WorkspaceError> {
        if self.tabs.iter().any(|tab| tab.id == id) {
            self.active = Some(id);
            return Ok(());
        }
        Err(WorkspaceError::UnknownDocumentSession { id: id.get() })
    }

    /// Atomically retargets one tab after a successful Save As operation.
    ///
    /// The process-local session identity, tab order, and active selection are
    /// preserved. The display title is derived losslessly from the new selected
    /// path. A canonical path already owned by another tab is rejected before
    /// any descriptor field changes.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::UnknownDocumentSession`] when `id` is absent,
    /// or [`WorkspaceError::TabCanonicalPathConflict`] when another open tab
    /// already owns `canonical_path`.
    pub fn retarget_file(
        &mut self,
        id: DocumentSessionId,
        path: PathBuf,
        canonical_path: PathBuf,
    ) -> Result<(), WorkspaceError> {
        let index = self.index_of(id)?;
        if let Some(existing) = self
            .tabs
            .iter()
            .find(|tab| tab.id != id && tab.canonical_path == canonical_path)
        {
            return Err(WorkspaceError::TabCanonicalPathConflict {
                canonical_path,
                existing_session_id: existing.id.get(),
            });
        }

        let title = path
            .file_name()
            .unwrap_or_else(|| path.as_os_str())
            .to_os_string();
        let tab = self
            .tabs
            .get_mut(index)
            .ok_or(WorkspaceError::UnknownDocumentSession { id: id.get() })?;
        tab.path = path;
        tab.canonical_path = canonical_path;
        tab.title = title;
        Ok(())
    }

    /// Closes a session and chooses its right neighbor, then left neighbor.
    pub fn close(&mut self, id: DocumentSessionId) -> Result<TabDescriptor, WorkspaceError> {
        let index = self.index_of(id)?;
        let removed = self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|left| self.tabs.get(left)))
                .map(|tab| tab.id);
        }
        Ok(removed)
    }

    /// Closes every session except `id` and activates it.
    pub fn close_others(
        &mut self,
        id: DocumentSessionId,
    ) -> Result<Vec<TabDescriptor>, WorkspaceError> {
        self.index_of(id)?;
        let mut closed = Vec::new();
        self.tabs.retain(|tab| {
            if tab.id == id {
                true
            } else {
                closed.push(tab.clone());
                false
            }
        });
        self.active = Some(id);
        Ok(closed)
    }

    /// Closes sessions to the right of `id`, preserving earlier order.
    pub fn close_right(
        &mut self,
        id: DocumentSessionId,
    ) -> Result<Vec<TabDescriptor>, WorkspaceError> {
        let index = self.index_of(id)?;
        let closed = self.tabs.split_off(index.saturating_add(1));
        if closed.iter().any(|tab| Some(tab.id) == self.active) {
            self.active = Some(id);
        }
        Ok(closed)
    }

    /// Activates the next tab, wrapping at the end.
    pub fn activate_next(&mut self) -> Option<DocumentSessionId> {
        self.step(1)
    }

    /// Activates the previous tab, wrapping at the beginning.
    pub fn activate_previous(&mut self) -> Option<DocumentSessionId> {
        if self.tabs.is_empty() {
            self.active = None;
            return None;
        }
        let index = self
            .active
            .and_then(|id| self.tabs.iter().position(|tab| tab.id == id))
            .map_or(self.tabs.len().saturating_sub(1), |index| {
                if index == 0 {
                    self.tabs.len().saturating_sub(1)
                } else {
                    index - 1
                }
            });
        let id = self.tabs.get(index).map(|tab| tab.id);
        self.active = id;
        id
    }

    /// Returns ordered tab descriptors.
    pub fn tabs(&self) -> &[TabDescriptor] {
        &self.tabs
    }

    /// Returns the active session, if any.
    pub const fn active(&self) -> Option<DocumentSessionId> {
        self.active
    }

    /// Looks up a descriptor by session ID.
    pub fn descriptor(&self, id: DocumentSessionId) -> Option<&TabDescriptor> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Looks up a descriptor by canonical path identity.
    pub fn descriptor_for_canonical_path(&self, path: &Path) -> Option<&TabDescriptor> {
        self.tabs.iter().find(|tab| tab.canonical_path == path)
    }

    /// Returns the number of tabs.
    pub const fn len(&self) -> usize {
        self.tabs.len()
    }

    /// Returns whether there are no tabs.
    pub const fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    fn index_of(&self, id: DocumentSessionId) -> Result<usize, WorkspaceError> {
        self.tabs
            .iter()
            .position(|tab| tab.id == id)
            .ok_or(WorkspaceError::UnknownDocumentSession { id: id.get() })
    }

    fn step(&mut self, amount: usize) -> Option<DocumentSessionId> {
        if self.tabs.is_empty() {
            self.active = None;
            return None;
        }
        let current = self
            .active
            .and_then(|id| self.tabs.iter().position(|tab| tab.id == id));
        let index = current.map_or(0, |index| (index + amount) % self.tabs.len());
        let id = self.tabs.get(index).map(|tab| tab.id);
        self.active = id;
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(model: &mut TabModel, name: &str) -> Result<DocumentSessionId, WorkspaceError> {
        model
            .open_or_focus(
                PathBuf::from(format!("/display/{name}")),
                PathBuf::from(format!("/canonical/{name}")),
            )
            .map(|outcome| outcome.id)
    }

    #[test]
    fn open_focus_and_canonical_deduplication() -> Result<(), WorkspaceError> {
        let mut model = TabModel::new();
        let first = model.open_or_focus(
            PathBuf::from("/display/note.md"),
            PathBuf::from("/canonical/note.md"),
        )?;
        let duplicate = model.open_or_focus(
            PathBuf::from("/other/note.md"),
            PathBuf::from("/canonical/note.md"),
        )?;
        assert_eq!(first.status, TabOpenStatus::Opened);
        assert_eq!(duplicate.status, TabOpenStatus::FocusedExisting);
        assert_eq!(duplicate.id, first.id);
        assert_eq!(model.len(), 1);
        Ok(())
    }

    #[test]
    fn retarget_file_updates_path_identity_and_title_without_moving_tab()
    -> Result<(), WorkspaceError> {
        let mut model = TabModel::new();
        let first = open(&mut model, "one.md")?;
        let second = open(&mut model, "two.md")?;
        let third = open(&mut model, "three.md")?;
        model.activate(second)?;
        let order_before = model.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>();

        let new_path = PathBuf::from("/display/renamed 中文.md");
        let new_canonical = PathBuf::from("/canonical/renamed 中文.md");
        model.retarget_file(first, new_path.clone(), new_canonical.clone())?;

        let descriptor = model
            .descriptor(first)
            .ok_or(WorkspaceError::UnknownDocumentSession { id: first.get() })?;
        assert_eq!(descriptor.id, first);
        assert_eq!(descriptor.path, new_path);
        assert_eq!(descriptor.canonical_path, new_canonical);
        assert_eq!(descriptor.title, OsString::from("renamed 中文.md"));
        assert_eq!(
            model.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(),
            order_before
        );
        assert_eq!(model.active(), Some(second));
        assert_eq!(model.tabs().len(), 3);
        assert_eq!(model.tabs().get(2).map(|tab| tab.id), Some(third));
        Ok(())
    }

    #[test]
    fn retarget_conflict_is_typed_and_rolls_back_every_field() -> Result<(), WorkspaceError> {
        let mut model = TabModel::new();
        let first = open(&mut model, "one.md")?;
        let second = open(&mut model, "two.md")?;
        model.activate(first)?;
        let tabs_before = model.tabs().to_vec();
        let active_before = model.active();
        let conflicting_canonical = model
            .descriptor(second)
            .map(|tab| tab.canonical_path.clone())
            .ok_or(WorkspaceError::UnknownDocumentSession { id: second.get() })?;

        let result = model.retarget_file(
            first,
            PathBuf::from("/display/would-change-title.md"),
            conflicting_canonical.clone(),
        );

        assert_eq!(
            result,
            Err(WorkspaceError::TabCanonicalPathConflict {
                canonical_path: conflicting_canonical,
                existing_session_id: second.get(),
            })
        );
        assert_eq!(model.tabs(), tabs_before);
        assert_eq!(model.active(), active_before);
        Ok(())
    }

    #[test]
    fn close_active_chooses_right_then_left_neighbor() -> Result<(), WorkspaceError> {
        let mut model = TabModel::new();
        let first = open(&mut model, "one.md")?;
        let middle = open(&mut model, "two.md")?;
        let last = open(&mut model, "three.md")?;
        model.activate(middle)?;
        model.close(middle)?;
        assert_eq!(model.active(), Some(last));
        model.close(last)?;
        assert_eq!(model.active(), Some(first));
        model.close(first)?;
        assert_eq!(model.active(), None);
        Ok(())
    }

    #[test]
    fn close_others_and_right_preserve_order() -> Result<(), WorkspaceError> {
        let mut model = TabModel::new();
        let first = open(&mut model, "one.md")?;
        let second = open(&mut model, "two.md")?;
        let third = open(&mut model, "three.md")?;
        let fourth = open(&mut model, "four.md")?;
        let closed_right = model.close_right(second)?;
        assert_eq!(
            closed_right.iter().map(|tab| tab.id).collect::<Vec<_>>(),
            [third, fourth]
        );
        assert_eq!(
            model.tabs().iter().map(|tab| tab.id).collect::<Vec<_>>(),
            [first, second]
        );
        let closed_others = model.close_others(second)?;
        assert_eq!(
            closed_others.iter().map(|tab| tab.id).collect::<Vec<_>>(),
            [first]
        );
        assert_eq!(model.active(), Some(second));
        Ok(())
    }

    #[test]
    fn next_and_previous_wrap() -> Result<(), WorkspaceError> {
        let mut model = TabModel::new();
        let first = open(&mut model, "one.md")?;
        let second = open(&mut model, "two.md")?;
        assert_eq!(model.activate_next(), Some(first));
        assert_eq!(model.activate_next(), Some(second));
        assert_eq!(model.activate_next(), Some(first));
        assert_eq!(model.activate_previous(), Some(second));
        Ok(())
    }

    #[test]
    fn activate_unknown_session_is_typed_error() -> Result<(), WorkspaceError> {
        let mut model = TabModel::new();
        let missing = DocumentSessionId::try_new(99)?;
        assert!(matches!(
            model.activate(missing),
            Err(WorkspaceError::UnknownDocumentSession { id: 99 })
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_paths_remain_lossless_identities() -> Result<(), WorkspaceError> {
        use std::os::unix::ffi::OsStringExt;

        let mut model = TabModel::new();
        let name = OsString::from_vec(vec![b'n', b'o', 0xFF, b'.', b'm', b'd']);
        let path = PathBuf::from("/display").join(&name);
        let canonical = PathBuf::from("/canonical").join(&name);
        let opened = model.open_or_focus(path.clone(), canonical.clone())?;
        let descriptor =
            model
                .descriptor(opened.id)
                .ok_or(WorkspaceError::UnknownDocumentSession {
                    id: opened.id.get(),
                })?;
        assert_eq!(descriptor.path, path);
        assert_eq!(descriptor.canonical_path, canonical);
        assert_eq!(descriptor.title, name);
        Ok(())
    }
}
