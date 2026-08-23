//! Central shell surfaces that do not fabricate workspace data.

use std::path::PathBuf;

use gpui::{
    AnyElement, App, ClickEvent, IntoElement as _, ParentElement as _, Styled as _,
    StyledImage as _, Window, div, img, px,
};
use gpui_component::{
    StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};

use crate::theme_adapter::ShellPalette;

/// Stable multilingual content for the formal Source Editor development page.
pub const SOURCE_EDITOR_DEMO_TEXT: &str = r#"# Umark Source Editor

A native Markdown editor built with Rust and GPUI.

- Grapheme-safe editing
- Native Chinese IME
- Markdown highlighting
"#;

/// Renders the default honest Welcome surface.
#[must_use]
pub fn render_welcome_surface(
    palette: &ShellPalette,
    on_open_editor: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_open_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let icon_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../resources/icons/umark/umark-app-icon-1024.png");
    let fallback = palette.accent;
    let fallback_foreground = palette.content_background;

    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .px_8()
        .bg(palette.content_background)
        .text_color(palette.text_primary)
        .child(
            img(icon_path)
                .size(px(64.0))
                .rounded_lg()
                .with_fallback(move || {
                    div()
                        .size(px(64.0))
                        .rounded_lg()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(fallback)
                        .text_color(fallback_foreground)
                        .text_2xl()
                        .font_bold()
                        .child("U")
                        .into_any_element()
                }),
        )
        .child(div().text_2xl().font_semibold().child("Umark"))
        .child(
            div()
                .text_sm()
                .text_color(palette.text_secondary)
                .child("A native Markdown workspace for macOS"),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .pt_3()
                .child(
                    Button::new("welcome-open-source-editor")
                        .primary()
                        .label("Open Source Editor Demo")
                        .tooltip("Open the development-only formal Source Editor surface")
                        .on_click(on_open_editor),
                )
                .child(
                    Button::new("welcome-open-settings")
                        .label("Open Settings")
                        .tooltip("Choose the application appearance")
                        .on_click(on_open_settings),
                ),
        )
        .child(
            div()
                .pt_3()
                .text_xs()
                .text_color(palette.text_muted)
                .child("Workspace and file opening arrive in Step 8"),
        )
        .into_any_element()
}
