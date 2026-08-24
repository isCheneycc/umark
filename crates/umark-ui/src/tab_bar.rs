//! Shell-surface and real document-session tab chrome.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{
    StyledExt as _,
    button::Button,
    h_flex,
    menu::{ContextMenuExt as _, PopupMenuItem},
    tooltip::Tooltip,
};
use umark_workspace::{DocumentPersistenceState, ExternalFileState};

use crate::theme_adapter::ShellPalette;

/// Height of the shell surface tab strip.
pub const TAB_BAR_HEIGHT: f32 = 36.0;

/// Renderer-only status shown in one real document tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentTabVisualState {
    /// Background file load is still running.
    Loading,
    /// The in-memory revision matches the last acknowledged disk revision.
    Clean,
    /// The document has committed edits that are not acknowledged on disk.
    Dirty,
    /// One exact immutable candidate is being saved in the background.
    Saving,
    /// The latest save attempt failed before replacing the destination.
    SaveFailed,
    /// Disk and memory both changed and require explicit user resolution.
    Conflict,
    /// A clean document has newer bytes on disk and is being reconciled.
    ChangedOnDisk,
    /// The backing path disappeared while the tab remains open.
    DeletedOnDisk,
    /// The backing path cannot currently be inspected safely.
    Inaccessible,
    /// File replacement succeeded but directory durability could not be proven.
    DurabilityUncertain,
    /// The file failed to load.
    LoadFailed,
}

/// Renderer-neutral copy and glyph for one tab persistence state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentTabStatusPresentation {
    /// Compact indicator placed beside the title; empty for a clean tab.
    pub indicator: &'static str,
    /// Accessible tooltip explaining the state without relying on color.
    pub tooltip: &'static str,
}

impl DocumentTabVisualState {
    /// Maps persistence-core state to tab chrome.
    ///
    /// A closed session has no tab representation and therefore returns
    /// `None`. A committed-but-not-durably-synchronized save failure is kept
    /// distinct from an ordinary pre-commit failure.
    #[must_use]
    pub fn from_persistence(state: &DocumentPersistenceState) -> Option<Self> {
        match state {
            DocumentPersistenceState::Clean => Some(Self::Clean),
            DocumentPersistenceState::Dirty => Some(Self::Dirty),
            DocumentPersistenceState::Saving { .. } => Some(Self::Saving),
            DocumentPersistenceState::SaveFailed { .. } => Some(Self::SaveFailed),
            DocumentPersistenceState::DurabilityUncertain { .. } => Some(Self::DurabilityUncertain),
            DocumentPersistenceState::Conflict { .. } => Some(Self::Conflict),
            DocumentPersistenceState::Closed => None,
        }
    }

    /// Maps persistence and watcher state to one honest tab indicator.
    ///
    /// Active save failures and dirty conflicts retain their stronger
    /// persistence presentation. A clean session can still show a watched-file
    /// change without pretending it has unsaved local edits.
    #[must_use]
    pub fn from_persistence_and_external(
        persistence: &DocumentPersistenceState,
        external: ExternalFileState,
    ) -> Option<Self> {
        let base = Self::from_persistence(persistence)?;
        if base != Self::Clean {
            return Some(base);
        }
        Some(match external {
            ExternalFileState::InSync => Self::Clean,
            ExternalFileState::ChangedOnDisk { .. } => Self::ChangedOnDisk,
            ExternalFileState::DeletedOnDisk => Self::DeletedOnDisk,
            ExternalFileState::Inaccessible => Self::Inaccessible,
        })
    }

    /// Returns stable, non-title status presentation for this state.
    ///
    /// Dirty state deliberately does not modify the filename with `*`; the
    /// dedicated indicator remains independently discoverable by tooltip.
    #[must_use]
    pub const fn presentation(self) -> DocumentTabStatusPresentation {
        match self {
            Self::Loading => DocumentTabStatusPresentation {
                indicator: "…",
                tooltip: "Loading from disk",
            },
            Self::Clean => DocumentTabStatusPresentation {
                indicator: "",
                tooltip: "Saved",
            },
            Self::Dirty => DocumentTabStatusPresentation {
                indicator: "●",
                tooltip: "Unsaved changes",
            },
            Self::Saving => DocumentTabStatusPresentation {
                indicator: "…",
                tooltip: "Saving",
            },
            Self::SaveFailed => DocumentTabStatusPresentation {
                indicator: "!",
                tooltip: "Save failed; in-memory changes are preserved",
            },
            Self::Conflict => DocumentTabStatusPresentation {
                indicator: "!",
                tooltip: "The file also changed on disk; resolve the conflict before saving",
            },
            Self::ChangedOnDisk => DocumentTabStatusPresentation {
                indicator: "↻",
                tooltip: "The file changed on disk and is being reconciled",
            },
            Self::DeletedOnDisk => DocumentTabStatusPresentation {
                indicator: "!",
                tooltip: "The file was deleted on disk",
            },
            Self::Inaccessible => DocumentTabStatusPresentation {
                indicator: "!",
                tooltip: "The file cannot currently be inspected",
            },
            Self::DurabilityUncertain => DocumentTabStatusPresentation {
                indicator: "?",
                tooltip: "The file was replaced, but durable directory sync was not confirmed",
            },
            Self::LoadFailed => DocumentTabStatusPresentation {
                indicator: "!",
                tooltip: "The file could not be loaded",
            },
        }
    }
}

/// Click callback used by one real document tab.
pub type TabClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
/// Context-menu callback used by one real document tab.
pub type TabMenuHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Interaction callbacks bound to one document-session tab.
#[derive(Clone)]
pub struct DocumentTabHandlers {
    /// Activates this tab.
    pub activate: TabClickHandler,
    /// Closes this tab, including a middle click.
    pub close: TabClickHandler,
    /// Closes this tab from its context menu.
    pub close_from_menu: TabMenuHandler,
    /// Closes every other tab.
    pub close_others: TabMenuHandler,
    /// Closes tabs to this tab's right.
    pub close_right: TabMenuHandler,
    /// Saves this tab through the normal exact-revision lane.
    pub save: TabMenuHandler,
    /// Opens Save As for this tab.
    pub save_as: TabMenuHandler,
    /// Reveals this tab's backing path in Finder.
    pub reveal: TabMenuHandler,
    /// Requests a confirmed move of this tab's backing file to Trash.
    pub trash: TabMenuHandler,
}

/// One tab's visual and file-operation availability state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentTabState {
    /// Whether this tab owns the visible document surface.
    pub active: bool,
    /// Honest persistence/load indicator.
    pub visual: DocumentTabVisualState,
    /// Whether the document is Ready and can accept save operations.
    pub operations_enabled: bool,
    /// Whether the tab has a real filesystem path.
    pub file_backed: bool,
}

/// Renders the single non-file tab representing the active shell surface.
///
/// This tab never claims to be a document session and therefore has no fake
/// path, dirty marker, or close affordance.
#[must_use]
pub fn render_surface_tab(label: &'static str, palette: &ShellPalette) -> AnyElement {
    div()
        .h(px(TAB_BAR_HEIGHT))
        .w_full()
        .flex()
        .items_end()
        .bg(palette.titlebar_background)
        .border_b_1()
        .border_color(palette.border_subtle)
        .child(
            div()
                .h_full()
                .min_w(px(132.0))
                .max_w(px(220.0))
                .px_4()
                .flex()
                .items_center()
                .border_r_1()
                .border_color(palette.border_subtle)
                .bg(palette.content_background)
                .text_sm()
                .font_medium()
                .text_color(palette.text_primary)
                .child(label),
        )
        .into_any_element()
}

/// Renders one real file-backed document tab.
#[must_use]
pub fn render_document_tab(
    element_id: SharedString,
    title: SharedString,
    full_path: SharedString,
    state: DocumentTabState,
    palette: &ShellPalette,
    handlers: DocumentTabHandlers,
) -> AnyElement {
    let close_id: SharedString = format!("{}-close", element_id.as_ref()).into();
    let status_id: SharedString = format!("{}-status", element_id.as_ref()).into();
    let activate = handlers.activate.clone();
    let close = handlers.close.clone();
    let close_aux = handlers.close.clone();
    let close_menu = handlers.close_from_menu.clone();
    let close_others = handlers.close_others.clone();
    let close_right = handlers.close_right.clone();
    let save = handlers.save.clone();
    let save_as = handlers.save_as.clone();
    let reveal = handlers.reveal.clone();
    let trash = handlers.trash.clone();
    let tooltip_path = full_path.clone();
    let status = state.visual.presentation();

    h_flex()
        .id(element_id)
        .h_full()
        .min_w(px(148.0))
        .max_w(px(260.0))
        .flex_none()
        .items_center()
        .gap_2()
        .px_3()
        .border_r_1()
        .border_color(palette.border_subtle)
        .bg(if state.active {
            palette.content_background
        } else {
            palette.titlebar_background
        })
        .text_color(if state.active {
            palette.text_primary
        } else {
            palette.text_secondary
        })
        .hover(|style| style.bg(palette.hover))
        .tooltip(move |window, cx| Tooltip::new(tooltip_path.clone()).build(window, cx))
        .on_click(move |event, window, cx| activate(event, window, cx))
        .on_aux_click(move |event, window, cx| {
            if event.is_middle_click() {
                close_aux(event, window, cx);
            }
        })
        .context_menu(move |menu, _, _| {
            let close_menu = close_menu.clone();
            let close_others = close_others.clone();
            let close_right = close_right.clone();
            let save = save.clone();
            let save_as = save_as.clone();
            let reveal = reveal.clone();
            let trash = trash.clone();
            menu.item(
                PopupMenuItem::new("Save")
                    .disabled(!state.operations_enabled)
                    .on_click(move |_, window, cx| save(window, cx)),
            )
            .item(
                PopupMenuItem::new("Save As…")
                    .disabled(!state.operations_enabled)
                    .on_click(move |_, window, cx| save_as(window, cx)),
            )
            .item(PopupMenuItem::separator())
            .item(
                PopupMenuItem::new("Reveal in Finder")
                    .disabled(!state.operations_enabled || !state.file_backed)
                    .on_click(move |_, window, cx| reveal(window, cx)),
            )
            .item(
                PopupMenuItem::new("Move to Trash…")
                    .disabled(!state.operations_enabled || !state.file_backed)
                    .on_click(move |_, window, cx| trash(window, cx)),
            )
            .item(PopupMenuItem::separator())
            .item(PopupMenuItem::new("Close").on_click(move |_, window, cx| {
                close_menu(window, cx);
            }))
            .item(
                PopupMenuItem::new("Close Others").on_click(move |_, window, cx| {
                    close_others(window, cx);
                }),
            )
            .item(
                PopupMenuItem::new("Close Tabs to Right").on_click(move |_, window, cx| {
                    close_right(window, cx);
                }),
            )
        })
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .text_ellipsis()
                .text_sm()
                .font_medium()
                .child(title),
        )
        .when(!status.indicator.is_empty(), |tab| {
            tab.child(
                div()
                    .id(status_id)
                    .flex_none()
                    .text_xs()
                    .text_color(match state.visual {
                        DocumentTabVisualState::Dirty => palette.accent,
                        DocumentTabVisualState::SaveFailed
                        | DocumentTabVisualState::Conflict
                        | DocumentTabVisualState::DeletedOnDisk
                        | DocumentTabVisualState::Inaccessible
                        | DocumentTabVisualState::LoadFailed => palette.destructive,
                        DocumentTabVisualState::ChangedOnDisk => palette.warning,
                        DocumentTabVisualState::DurabilityUncertain => palette.warning,
                        DocumentTabVisualState::Loading
                        | DocumentTabVisualState::Saving
                        | DocumentTabVisualState::Clean => palette.text_muted,
                    })
                    .tooltip(move |window, cx| Tooltip::new(status.tooltip).build(window, cx))
                    .child(status.indicator),
            )
        })
        .child(
            Button::new(close_id)
                .label("×")
                .tooltip("Close Tab")
                .on_click(move |event, window, cx| close(event, window, cx)),
        )
        .into_any_element()
}

/// Wraps real tabs in the shared top document strip.
#[must_use]
pub fn render_document_tab_bar(
    tabs: Vec<AnyElement>,
    palette: &ShellPalette,
    scroll_handle: &ScrollHandle,
) -> AnyElement {
    h_flex()
        .id("document-tab-scroll")
        .h(px(TAB_BAR_HEIGHT))
        .w_full()
        .flex_none()
        .items_stretch()
        .overflow_x_scroll()
        .track_scroll(scroll_handle)
        .bg(palette.titlebar_background)
        .border_b_1()
        .border_color(palette.border_subtle)
        .children(tabs)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use umark_document::{FileContentHash, FileIoError, FileRevision};
    use umark_workspace::{DocumentPersistenceState, DocumentSaveError, ExternalFileState};

    use super::{DocumentTabStatusPresentation, DocumentTabVisualState};

    #[test]
    fn persistence_states_have_explicit_non_title_presentations() {
        let cases = [
            (
                DocumentTabVisualState::Loading,
                DocumentTabStatusPresentation {
                    indicator: "…",
                    tooltip: "Loading from disk",
                },
            ),
            (
                DocumentTabVisualState::Clean,
                DocumentTabStatusPresentation {
                    indicator: "",
                    tooltip: "Saved",
                },
            ),
            (
                DocumentTabVisualState::Dirty,
                DocumentTabStatusPresentation {
                    indicator: "●",
                    tooltip: "Unsaved changes",
                },
            ),
            (
                DocumentTabVisualState::Saving,
                DocumentTabStatusPresentation {
                    indicator: "…",
                    tooltip: "Saving",
                },
            ),
            (
                DocumentTabVisualState::SaveFailed,
                DocumentTabStatusPresentation {
                    indicator: "!",
                    tooltip: "Save failed; in-memory changes are preserved",
                },
            ),
            (
                DocumentTabVisualState::Conflict,
                DocumentTabStatusPresentation {
                    indicator: "!",
                    tooltip: "The file also changed on disk; resolve the conflict before saving",
                },
            ),
            (
                DocumentTabVisualState::ChangedOnDisk,
                DocumentTabStatusPresentation {
                    indicator: "↻",
                    tooltip: "The file changed on disk and is being reconciled",
                },
            ),
            (
                DocumentTabVisualState::DeletedOnDisk,
                DocumentTabStatusPresentation {
                    indicator: "!",
                    tooltip: "The file was deleted on disk",
                },
            ),
            (
                DocumentTabVisualState::Inaccessible,
                DocumentTabStatusPresentation {
                    indicator: "!",
                    tooltip: "The file cannot currently be inspected",
                },
            ),
            (
                DocumentTabVisualState::DurabilityUncertain,
                DocumentTabStatusPresentation {
                    indicator: "?",
                    tooltip: "The file was replaced, but durable directory sync was not confirmed",
                },
            ),
            (
                DocumentTabVisualState::LoadFailed,
                DocumentTabStatusPresentation {
                    indicator: "!",
                    tooltip: "The file could not be loaded",
                },
            ),
        ];

        for (state, expected) in cases {
            assert_eq!(state.presentation(), expected);
        }
    }

    #[test]
    fn dirty_state_does_not_encode_state_in_the_filename() {
        let presentation = DocumentTabVisualState::Dirty.presentation();
        assert_eq!(presentation.indicator, "●");
        assert!(!presentation.tooltip.contains('*'));
    }

    #[test]
    fn persistence_state_mapping_keeps_failure_categories_distinct() {
        assert_eq!(
            DocumentTabVisualState::from_persistence(&DocumentPersistenceState::Clean),
            Some(DocumentTabVisualState::Clean)
        );
        assert_eq!(
            DocumentTabVisualState::from_persistence(&DocumentPersistenceState::Dirty),
            Some(DocumentTabVisualState::Dirty)
        );
        assert_eq!(
            DocumentTabVisualState::from_persistence(&DocumentPersistenceState::Conflict {
                disk_revision: None,
            }),
            Some(DocumentTabVisualState::Conflict)
        );
        assert_eq!(
            DocumentTabVisualState::from_persistence(&DocumentPersistenceState::SaveFailed {
                error: Arc::new(DocumentSaveError::FileOperation(
                    FileIoError::InvalidTargetPath {
                        path: PathBuf::from("invalid.md"),
                    },
                )),
            }),
            Some(DocumentTabVisualState::SaveFailed)
        );
        let committed_revision = FileRevision::new(FileContentHash::from_bytes([3; 32]), 17);
        assert_eq!(
            DocumentTabVisualState::from_persistence(
                &DocumentPersistenceState::DurabilityUncertain {
                    committed_revision,
                    error: Arc::new(DocumentSaveError::CommittedButDirectorySyncFailed {
                        path: PathBuf::from("note.md"),
                        committed_revision,
                        source: std::io::Error::other("directory sync failed"),
                    }),
                }
            ),
            Some(DocumentTabVisualState::DurabilityUncertain)
        );
        assert_eq!(
            DocumentTabVisualState::from_persistence(&DocumentPersistenceState::Closed),
            None
        );
    }

    #[test]
    fn clean_external_states_are_visible_without_claiming_local_dirty_content() {
        let clean = DocumentPersistenceState::Clean;
        assert_eq!(
            DocumentTabVisualState::from_persistence_and_external(
                &clean,
                ExternalFileState::ChangedOnDisk {
                    revision: FileRevision::new(FileContentHash::from_bytes([7; 32]), 9),
                },
            ),
            Some(DocumentTabVisualState::ChangedOnDisk)
        );
        assert_eq!(
            DocumentTabVisualState::from_persistence_and_external(
                &clean,
                ExternalFileState::DeletedOnDisk,
            ),
            Some(DocumentTabVisualState::DeletedOnDisk)
        );
        assert_eq!(
            DocumentTabVisualState::from_persistence_and_external(
                &clean,
                ExternalFileState::Inaccessible,
            ),
            Some(DocumentTabVisualState::Inaccessible)
        );
        assert_eq!(
            DocumentTabVisualState::from_persistence_and_external(
                &DocumentPersistenceState::Conflict {
                    disk_revision: None,
                },
                ExternalFileState::DeletedOnDisk,
            ),
            Some(DocumentTabVisualState::Conflict),
            "dirty conflict presentation must remain stronger than clean disk status"
        );
    }
}
