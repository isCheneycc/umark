//! Public GPUI title-bar composition for the formal Umark window.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use gpui_component::{StyledExt as _, TitleBar, button::Button, h_flex};

use crate::{
    mode_switcher::{ModeSwitcherHandlers, ModeSwitcherState, render_mode_switcher},
    theme_adapter::ShellPalette,
};

/// Visual height of Umark's public custom title bar.
pub const TITLE_BAR_HEIGHT: f32 = 42.0;

/// Shared title-bar click callback.
pub type TitleBarHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Callbacks for shell controls outside the Edit/Preview/Split mode group.
#[derive(Clone)]
pub struct TitleBarHandlers {
    /// Toggle the file sidebar.
    pub toggle_left: TitleBarHandler,
    /// Open the in-memory settings overlay.
    pub open_settings: TitleBarHandler,
    /// Toggle the Outline sidebar.
    pub toggle_right: TitleBarHandler,
}

/// Renders the title bar while preserving native macOS Traffic Lights.
///
/// `TitleBar` owns only the public GPUI window-move behavior. Its left safe
/// area is reserved by the locked component implementation; Umark never draws
/// fake window controls or calls private AppKit APIs.
#[must_use]
pub fn render_title_bar(
    palette: &ShellPalette,
    left_visible: bool,
    right_visible: bool,
    on_toggle_left: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_open_settings: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_toggle_right: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    render_workspace_title_bar(
        palette,
        "No workspace".into(),
        left_visible,
        right_visible,
        ModeSwitcherState::default(),
        ModeSwitcherHandlers {
            edit: std::rc::Rc::new(|_, _, _| {}),
            preview: std::rc::Rc::new(|_, _, _| {}),
            split: std::rc::Rc::new(|_, _, _| {}),
        },
        TitleBarHandlers {
            toggle_left: Rc::new(on_toggle_left),
            open_settings: Rc::new(on_open_settings),
            toggle_right: Rc::new(on_toggle_right),
        },
    )
}

/// Renders the title bar with the current real workspace or document label.
#[must_use]
pub fn render_workspace_title_bar(
    palette: &ShellPalette,
    workspace_title: SharedString,
    left_visible: bool,
    right_visible: bool,
    mode_state: ModeSwitcherState,
    mode_handlers: ModeSwitcherHandlers,
    handlers: TitleBarHandlers,
) -> AnyElement {
    let toggle_left = handlers.toggle_left;
    let open_settings = handlers.open_settings;
    let toggle_right = handlers.toggle_right;
    TitleBar::new()
        .h(px(TITLE_BAR_HEIGHT))
        .bg(palette.titlebar_background)
        .border_b_1()
        .border_color(palette.border_subtle)
        .child(
            h_flex()
                .size_full()
                .items_center()
                .gap_2()
                .child(
                    Button::new("title-toggle-file-sidebar")
                        .label("Files")
                        .tooltip("Toggle File Sidebar")
                        .toggled(left_visible)
                        .on_click(move |event, window, cx| toggle_left(event, window, cx))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_sm()
                        .font_semibold()
                        .text_color(palette.text_primary)
                        .child("Umark"),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_center()
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(workspace_title),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(render_mode_switcher(mode_state, mode_handlers))
                        .child(
                            Button::new("title-open-settings")
                                .label("Settings")
                                .tooltip("Open Settings")
                                .on_click(move |event, window, cx| {
                                    open_settings(event, window, cx);
                                }),
                        )
                        .child(
                            Button::new("title-toggle-outline")
                                .label("Outline")
                                .tooltip("Toggle Outline Sidebar")
                                .toggled(right_visible)
                                .on_click(move |event, window, cx| {
                                    toggle_right(event, window, cx);
                                }),
                        ),
                ),
        )
        .into_any_element()
}
