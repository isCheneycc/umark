//! Static shell-surface tab chrome for Step 7.

use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _, div, px};
use gpui_component::StyledExt as _;

use crate::theme_adapter::ShellPalette;

/// Height of the shell surface tab strip.
pub const TAB_BAR_HEIGHT: f32 = 36.0;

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
