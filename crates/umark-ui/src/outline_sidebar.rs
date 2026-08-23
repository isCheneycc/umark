//! Outline-sidebar chrome without fabricated heading data.

use gpui::{
    AnyElement, App, ClickEvent, IntoElement as _, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_component::{StyledExt as _, button::Button, h_flex, v_flex};

use crate::{empty_state::render_panel_empty_state, theme_adapter::ShellPalette};

/// Renders the right outline placeholder and a real collapse control.
#[must_use]
pub fn render_outline_sidebar(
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
                .child(div().text_sm().font_semibold().child("Outline"))
                .child(
                    Button::new("collapse-outline-sidebar")
                        .label("Hide")
                        .tooltip("Collapse Outline Sidebar")
                        .on_click(on_collapse),
                ),
        )
        .child(render_panel_empty_state(
            "No headings",
            "Open a Markdown document to view its outline",
            palette,
        ))
        .into_any_element()
}

/// Renders the Step 8 outline placeholder with document-aware copy.
#[must_use]
pub fn render_workspace_outline_sidebar(
    palette: &ShellPalette,
    has_document: bool,
    on_collapse: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (title, detail) = if has_document {
        (
            "No outline available yet",
            "Outline integration arrives in Step 9",
        )
    } else {
        (
            "No document open",
            "Open a Markdown document to view its future outline",
        )
    };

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
                .child(div().text_sm().font_semibold().child("Outline"))
                .child(
                    Button::new("collapse-outline-sidebar")
                        .label("Hide")
                        .tooltip("Collapse Outline Sidebar")
                        .on_click(on_collapse),
                ),
        )
        .child(render_panel_empty_state(title, detail, palette))
        .into_any_element()
}
