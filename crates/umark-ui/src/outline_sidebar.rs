//! Native virtual Outline sidebar over one accepted Markdown analysis.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use gpui_component::{StyledExt as _, button::Button, h_flex, v_flex};

use crate::{empty_state::render_panel_empty_state, theme_adapter::ShellPalette};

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
    status: OutlineSidebarStatus,
    content: Option<AnyElement>,
    on_collapse: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let panel = v_flex()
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
                .child(div().text_sm().font_semibold().child("Outline"))
                .child(
                    Button::new("collapse-outline-sidebar")
                        .label("Hide")
                        .tooltip("Collapse Outline Sidebar")
                        .on_click(on_collapse),
                ),
        );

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
        .h(px(30.0))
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
        .child(div().min_w_0().flex_1().truncate().text_xs().child(title))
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
    use super::OutlineSidebarStatus;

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
}
