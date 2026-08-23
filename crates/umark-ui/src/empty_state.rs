//! Restrained empty-state building blocks for shell panels.

use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div};
use gpui_component::{StyledExt as _, v_flex};

use crate::theme_adapter::ShellPalette;

/// Renders a truthful panel empty state without a decorative card shell.
#[must_use]
pub fn render_panel_empty_state(
    title: &'static str,
    detail: &'static str,
    palette: &ShellPalette,
) -> AnyElement {
    v_flex()
        .w_full()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_1()
        .px_4()
        .text_center()
        .child(
            div()
                .text_sm()
                .font_medium()
                .text_color(palette.text_secondary)
                .child(title),
        )
        .child(div().text_xs().text_color(palette.text_muted).child(detail))
        .into_any_element()
}
