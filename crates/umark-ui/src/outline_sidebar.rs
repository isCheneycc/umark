//! Native virtual Outline sidebar over one accepted Markdown analysis.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, KeyDownEvent, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::v_flex;

use crate::{
    empty_state::render_panel_empty_state,
    theme_adapter::{ShellPalette, ShellTypography},
};

const OUTLINE_ROW_HEIGHT: f32 = 30.0;

/// Keyboard- and pointer-neutral activation callback for one Outline row.
pub type OutlineRowHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Honest visible state of the active document's analysis.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutlineSidebarStatus {
    /// No product document is active.
    NoDocument,
    /// No accepted parse exists yet.
    Parsing,
    /// Accepted parse contains no headings.
    NoHeadings,
    /// Current accepted Outline rows are available.
    Ready,
    /// Latest parse failed and no last-good Outline exists.
    ParseError,
    /// New work is pending while last-good rows remain visible.
    PendingWithLastGood,
    /// Latest parse failed while last-good rows remain visible.
    ErrorWithLastGood,
}

/// Renders the Outline chrome and either an honest state or a virtual list.
#[must_use]
pub fn render_workspace_outline_sidebar(
    palette: &ShellPalette,
    typography: &ShellTypography,
    status: OutlineSidebarStatus,
    content: Option<AnyElement>,
) -> AnyElement {
    let panel = v_flex()
        .size_full()
        .min_h_0()
        .bg(palette.sidebar_background)
        .font_family(typography.sidebar.font_family.clone())
        .text_size(typography.sidebar.font_size)
        .font_weight(typography.sidebar.font_weight)
        .line_height(typography.sidebar.line_height)
        .text_color(palette.text_primary);

    match (status, content) {
        (OutlineSidebarStatus::Ready, Some(content)) => panel
            .child(div().min_h_0().flex_1().child(content))
            .into_any_element(),
        (OutlineSidebarStatus::PendingWithLastGood, Some(content)) => panel
            .child(status_strip("Updating outline…", palette))
            .child(div().min_h_0().flex_1().child(content))
            .into_any_element(),
        (OutlineSidebarStatus::ErrorWithLastGood, Some(content)) => panel
            .child(status_strip(
                "Latest parse failed · showing last good",
                palette,
            ))
            .child(div().min_h_0().flex_1().child(content))
            .into_any_element(),
        (OutlineSidebarStatus::NoDocument, _) => panel
            .child(render_panel_empty_state(
                "No document",
                "Open a Markdown document to view its outline",
                palette,
            ))
            .into_any_element(),
        (OutlineSidebarStatus::Parsing, _) => panel
            .child(render_panel_empty_state(
                "Preparing outline…",
                "Markdown analysis is running in the background",
                palette,
            ))
            .into_any_element(),
        (OutlineSidebarStatus::NoHeadings, _) => panel
            .child(render_panel_empty_state(
                "No headings",
                "This Markdown document has no H1–H6 headings",
                palette,
            ))
            .into_any_element(),
        (OutlineSidebarStatus::ParseError, _) => panel
            .child(render_panel_empty_state(
                "Preview unavailable",
                "Markdown analysis failed; retry from the document surface",
                palette,
            ))
            .into_any_element(),
        // A row-bearing status without content is an invariant failure, so do
        // not silently pretend the document has no headings.
        (OutlineSidebarStatus::Ready, None)
        | (OutlineSidebarStatus::PendingWithLastGood, None)
        | (OutlineSidebarStatus::ErrorWithLastGood, None) => panel
            .child(render_panel_empty_state(
                "Outline unavailable",
                "Accepted outline rows could not be rendered",
                palette,
            ))
            .into_any_element(),
    }
}

/// Renders one fixed-height virtual row. Level controls indentation, while the
/// title remains single-line with a full-text tooltip.
#[must_use]
pub fn render_outline_row(
    id: SharedString,
    title: SharedString,
    level: u8,
    active: bool,
    palette: &ShellPalette,
    typography: &ShellTypography,
    on_activate: OutlineRowHandler,
) -> AnyElement {
    let indent = 8.0 + f32::from(level.saturating_sub(1)) * 12.0;
    let tooltip = title.clone();
    let aria_label = title.clone();
    let keyboard_activate = Rc::clone(&on_activate);
    div()
        .id(id)
        .role(gpui::accesskit::Role::TreeItem)
        .aria_label(aria_label)
        .focusable()
        .tab_stop(true)
        .h(px(OUTLINE_ROW_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .pl(px(indent))
        .pr_2()
        .cursor_pointer()
        .bg(if active {
            palette.selection
        } else {
            palette.sidebar_background
        })
        .text_color(palette.text_primary)
        .font_family(typography.sidebar.font_family.clone())
        .text_size(typography.sidebar.font_size)
        .font_weight(typography.sidebar.font_weight)
        .line_height(typography.sidebar.line_height)
        .tooltip(move |window, cx| {
            gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
        })
        .on_click(move |_, window, cx| on_activate(window, cx))
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                keyboard_activate(window, cx);
                cx.stop_propagation();
            }
        })
        .child(div().min_w_0().flex_1().truncate().child(title))
        .into_any_element()
}

fn status_strip(label: &'static str, palette: &ShellPalette) -> AnyElement {
    div()
        .w_full()
        .flex_none()
        .px_3()
        .py_1()
        .border_b_1()
        .border_color(palette.border_subtle)
        .text_xs()
        .text_color(palette.text_muted)
        .child(label)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{OUTLINE_ROW_HEIGHT, OutlineSidebarStatus};

    #[test]
    fn outline_states_distinguish_pending_and_error_last_good_content() {
        assert_ne!(
            OutlineSidebarStatus::Parsing,
            OutlineSidebarStatus::PendingWithLastGood
        );
        assert_ne!(
            OutlineSidebarStatus::ParseError,
            OutlineSidebarStatus::ErrorWithLastGood
        );
    }

    #[test]
    fn outline_content_starts_directly_below_the_shared_title_bar() {
        let source = include_str!("outline_sidebar.rs");
        assert!(!source.contains(".child(\"Outline\")"));
        assert!(!source.contains(concat!(".h(px(36", ".0))")));
        assert!(!source.contains(concat!("collapse-outline-", "sidebar")));
        assert!(!source.contains("label(\"Hide\")"));
    }

    #[test]
    fn outline_rows_fit_the_v2a_sidebar_typography() {
        let line_height = umark_theme::umark_light()
            .typography
            .chrome
            .sidebar
            .line_height;
        assert!(OUTLINE_ROW_HEIGHT >= line_height);
    }
}
