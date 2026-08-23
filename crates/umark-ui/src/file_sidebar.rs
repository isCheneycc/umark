//! File-sidebar chrome without workspace or filesystem data.

use gpui::{
    AnyElement, App, ClickEvent, IntoElement as _, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_component::{StyledExt as _, button::Button, h_flex, v_flex};

use crate::{empty_state::render_panel_empty_state, theme_adapter::ShellPalette};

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
