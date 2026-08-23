//! Static shell-surface tab chrome for Step 7.

use std::rc::Rc;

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

use crate::theme_adapter::ShellPalette;

/// Height of the shell surface tab strip.
pub const TAB_BAR_HEIGHT: f32 = 36.0;

/// Renderer-only status shown in one real document tab.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentTabVisualState {
    /// Background file load is still running.
    Loading,
    /// The document is loaded and intentionally read-only.
    ReadOnly,
    /// The file failed to load.
    Failed,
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
    active: bool,
    visual_state: DocumentTabVisualState,
    palette: &ShellPalette,
    handlers: DocumentTabHandlers,
) -> AnyElement {
    let close_id: SharedString = format!("{}-close", element_id.as_ref()).into();
    let activate = handlers.activate.clone();
    let close = handlers.close.clone();
    let close_aux = handlers.close.clone();
    let close_menu = handlers.close_from_menu.clone();
    let close_others = handlers.close_others.clone();
    let close_right = handlers.close_right.clone();
    let tooltip_path = full_path.clone();
    let status = match visual_state {
        DocumentTabVisualState::Loading => "Loading…",
        DocumentTabVisualState::ReadOnly => "Read-only",
        DocumentTabVisualState::Failed => "Error",
    };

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
        .bg(if active {
            palette.content_background
        } else {
            palette.titlebar_background
        })
        .text_color(if active {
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
            menu.item(PopupMenuItem::new("Close").on_click(move |_, window, cx| {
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
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(match visual_state {
                    DocumentTabVisualState::Failed => palette.destructive,
                    DocumentTabVisualState::Loading => palette.text_muted,
                    DocumentTabVisualState::ReadOnly => palette.text_disabled,
                })
                .child(status),
        )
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
