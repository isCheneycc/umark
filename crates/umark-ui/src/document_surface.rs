//! Central shell surfaces that do not fabricate workspace data.

use std::sync::{Arc, OnceLock};

use gpui::{
    AnyElement, App, ClickEvent, Image, ImageFormat, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, StyledImage as _, Window, div, img, px,
};
use gpui_component::{
    Disableable as _, StyledExt as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};

use crate::theme_adapter::ShellPalette;

fn embedded_app_icon() -> Arc<Image> {
    static APP_ICON: OnceLock<Arc<Image>> = OnceLock::new();
    Arc::clone(APP_ICON.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../resources/icons/umark/umark-app-icon-1024.png").to_vec(),
        ))
    }))
}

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
            img(embedded_app_icon())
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

/// Renders the Step 8 Welcome surface with real open operations.
#[must_use]
pub fn render_workspace_welcome_surface(
    palette: &ShellPalette,
    on_open_folder: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_open_file: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_open_editor: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_open_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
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
            img(embedded_app_icon())
                .size(px(56.0))
                .rounded_lg()
                .with_fallback(move || {
                    div()
                        .size(px(56.0))
                        .rounded_lg()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(fallback)
                        .text_color(fallback_foreground)
                        .text_xl()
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
                    Button::new("welcome-open-folder")
                        .primary()
                        .label("Open Folder…")
                        .tooltip("Choose a Markdown workspace folder")
                        .on_click(on_open_folder),
                )
                .child(
                    Button::new("welcome-open-file")
                        .label("Open File…")
                        .tooltip("Choose one or more Markdown files")
                        .on_click(on_open_file),
                ),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("welcome-open-source-editor")
                        .label("Developer Demo")
                        .tooltip("Open the editable Source Editor development surface")
                        .on_click(on_open_editor),
                )
                .child(
                    Button::new("welcome-open-settings")
                        .label("Settings")
                        .tooltip("Choose the application appearance")
                        .on_click(on_open_settings),
                ),
        )
        .into_any_element()
}

/// Renders the honest no-document state for an open workspace.
#[must_use]
pub fn render_workspace_empty_document_surface(palette: &ShellPalette) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .bg(palette.content_background)
        .text_color(palette.text_primary)
        .child(div().text_lg().font_medium().child("No document open"))
        .child(
            div()
                .text_sm()
                .text_color(palette.text_secondary)
                .child("Double-click a Markdown file in the sidebar"),
        )
        .into_any_element()
}

/// Renders a restrained loading state for one real file.
#[must_use]
pub fn render_document_loading_surface(
    file_name: SharedString,
    palette: &ShellPalette,
) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .bg(palette.content_background)
        .text_color(palette.text_primary)
        .child(
            div()
                .text_sm()
                .font_medium()
                .child(format!("Opening {file_name}…")),
        )
        .child(
            div()
                .text_xs()
                .text_color(palette.text_muted)
                .child("Reading and validating UTF-8 off the main thread"),
        )
        .into_any_element()
}

/// Renders a user-facing file-open failure without a Rust debug dump.
#[must_use]
pub fn render_document_error_surface(
    file_name: SharedString,
    message: SharedString,
    palette: &ShellPalette,
    retry_enabled: bool,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .px_8()
        .bg(palette.content_background)
        .text_color(palette.text_primary)
        .child(div().text_lg().font_medium().child(file_name))
        .child(
            div()
                .max_w(px(520.0))
                .text_sm()
                .text_color(palette.destructive)
                .child(message),
        )
        .child(
            h_flex()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("failed-document-retry")
                        .primary()
                        .label("Retry")
                        .disabled(!retry_enabled)
                        .on_click(on_retry),
                )
                .child(
                    Button::new("failed-document-close")
                        .label("Close Tab")
                        .on_click(on_close),
                ),
        )
        .into_any_element()
}

/// Renders an explicit Markdown-analysis failure while keeping Source access
/// available through Split mode.
#[must_use]
pub fn render_markdown_analysis_error_surface(
    message: SharedString,
    palette: &ShellPalette,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_open_split: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .px_8()
        .bg(palette.content_background)
        .text_color(palette.text_primary)
        .child(
            div()
                .text_lg()
                .font_medium()
                .child("Markdown parsing failed"),
        )
        .child(
            div()
                .max_w(px(620.0))
                .text_sm()
                .text_color(palette.destructive)
                .child(message),
        )
        .child(
            div()
                .max_w(px(620.0))
                .text_xs()
                .text_color(palette.text_muted)
                .child("The source remains available and editable in Split mode."),
        )
        .child(
            h_flex()
                .gap_2()
                .pt_2()
                .child(
                    Button::new("failed-markdown-analysis-retry")
                        .label("Retry")
                        .on_click(on_retry),
                )
                .child(
                    Button::new("failed-markdown-analysis-open-split")
                        .primary()
                        .label("Open in Split")
                        .on_click(on_open_split),
                ),
        )
        .into_any_element()
}
