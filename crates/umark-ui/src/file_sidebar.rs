//! File-sidebar chrome without workspace or filesystem data.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use gpui_component::{
    StyledExt as _,
    button::Button,
    h_flex,
    menu::{ContextMenuExt as _, PopupMenuItem},
    v_flex,
};

use crate::{empty_state::render_panel_empty_state, theme_adapter::ShellPalette};

/// Shared file-sidebar click callback.
pub type WorkspaceSidebarHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Callbacks for the formal Workspace file-sidebar chrome.
#[derive(Clone)]
pub struct WorkspaceSidebarHandlers {
    /// Open a Workspace directory chooser.
    pub open_folder: WorkspaceSidebarHandler,
    /// Refresh the current Workspace scan.
    pub refresh: WorkspaceSidebarHandler,
    /// Reveal the captured Workspace root in Finder.
    pub reveal_root: WorkspaceSidebarHandler,
    /// Move the captured Workspace root to macOS Trash.
    pub trash_root: WorkspaceSidebarHandler,
    /// Collapse the file sidebar.
    pub collapse: WorkspaceSidebarHandler,
}

/// Renders the left file-sidebar placeholder and a real collapse control.
#[must_use]
pub fn render_file_sidebar(
    palette: &ShellPalette,
    on_collapse: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    v_flex()
        .size_full()
        .bg(palette.sidebar_background)
        .text_color(palette.text_primary)
        .child(
            h_flex()
                .h(px(36.0))
                .w_full()
                .items_center()
                .justify_between()
                .px_3()
                .border_b_1()
                .border_color(palette.border_subtle)
                .child(div().text_sm().font_semibold().child("Files"))
                .child(
                    Button::new("collapse-file-sidebar")
                        .label("Hide")
                        .tooltip("Collapse File Sidebar")
                        .on_click(on_collapse),
                ),
        )
        .child(
            div()
                .px_3()
                .pt_3()
                .text_xs()
                .font_semibold()
                .text_color(palette.text_muted)
                .child("WORKSPACE"),
        )
        .child(render_panel_empty_state(
            "No folder opened",
            "Open Folder will be added in Step 8",
            palette,
        ))
        .into_any_element()
}

/// Renders the real Step 8 workspace-sidebar chrome around virtualized rows.
///
/// `content` is created by the Shell from `WorkspaceTree::visible_flattened`;
/// this function never owns a second filesystem tree or materializes every
/// indexed node as a permanent View.
#[must_use]
pub fn render_workspace_file_sidebar(
    palette: &ShellPalette,
    root_name: Option<SharedString>,
    content: AnyElement,
    handlers: WorkspaceSidebarHandlers,
) -> AnyElement {
    let has_workspace = root_name.is_some();
    let root_name = root_name.unwrap_or_else(|| "NO WORKSPACE".into());
    let on_open_folder = handlers.open_folder;
    let on_refresh = handlers.refresh;
    let on_reveal_root = handlers.reveal_root;
    let on_trash_root = handlers.trash_root;
    let on_collapse = handlers.collapse;

    v_flex()
        .size_full()
        .min_h_0()
        .bg(palette.sidebar_background)
        .text_color(palette.text_primary)
        .child(
            h_flex()
                .h(px(36.0))
                .w_full()
                .flex_none()
                .items_center()
                .justify_between()
                .px_3()
                .border_b_1()
                .border_color(palette.border_subtle)
                .child(div().text_sm().font_semibold().child("Files"))
                .child(
                    h_flex()
                        .items_center()
                        .gap_1()
                        .child(
                            Button::new("workspace-open-folder")
                                .label("Open")
                                .tooltip("Open Folder…")
                                .on_click(move |event, window, cx| {
                                    on_open_folder(event, window, cx);
                                }),
                        )
                        .children(has_workspace.then(|| {
                            Button::new("workspace-refresh")
                                .label("Refresh")
                                .tooltip("Refresh Workspace")
                                .on_click(move |event, window, cx| {
                                    on_refresh(event, window, cx);
                                })
                        }))
                        .child(
                            Button::new("collapse-file-sidebar")
                                .label("Hide")
                                .tooltip("Collapse File Sidebar")
                                .on_click(move |event, window, cx| {
                                    on_collapse(event, window, cx);
                                }),
                        ),
                ),
        )
        .child(
            div()
                .id("workspace-root-header")
                .h(px(30.0))
                .w_full()
                .flex_none()
                .flex()
                .items_center()
                .px_3()
                .border_b_1()
                .border_color(palette.border_subtle)
                .text_xs()
                .font_semibold()
                .text_color(palette.text_muted)
                .overflow_hidden()
                .text_ellipsis()
                .context_menu(move |menu, _, _| {
                    let reveal = Rc::clone(&on_reveal_root);
                    let trash = Rc::clone(&on_trash_root);
                    menu.item(
                        PopupMenuItem::new("Reveal in Finder")
                            .disabled(!has_workspace)
                            .on_click(move |event, window, cx| reveal(event, window, cx)),
                    )
                    .item(
                        PopupMenuItem::new("Move Workspace to Trash…")
                            .disabled(!has_workspace)
                            .on_click(move |event, window, cx| trash(event, window, cx)),
                    )
                })
                .child(root_name),
        )
        .child(div().min_h_0().flex_1().overflow_hidden().child(content))
        .into_any_element()
}
