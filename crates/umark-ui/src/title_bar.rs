//! Public GPUI title-bar composition for the formal Umark window.

use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Styled as _, Window, WindowOptions, div, point, px,
};
use gpui_component::{
    InteractiveElementExt as _, Sizable as _, TITLE_BAR_HEIGHT as COMPONENT_TITLE_BAR_HEIGHT,
    TitleBar,
    button::{Button, ButtonVariants as _},
    h_flex,
};

use crate::{
    icons::{TITLE_BAR_COMPONENT_SIZE, TITLE_BAR_CONTROL_SIZE, UmarkIcon, title_bar_icon},
    mode_switcher::{ModeSwitcherHandlers, ModeSwitcherState, render_mode_switcher},
    shell_layout::{SIDEBAR_DIVIDER_WIDTH, TRAFFIC_LIGHT_SAFE_AREA},
    shell_state::{LEFT_SIDEBAR_DEFAULT_WIDTH, RIGHT_SIDEBAR_DEFAULT_WIDTH},
    theme_adapter::ShellPalette,
};

/// Visual height of Umark's public custom title bar.
pub const TITLE_BAR_HEIGHT: f32 = 42.0;
/// Breathing room between the right sidebar toggle and the window edge.
const TITLE_BAR_RIGHT_INSET: f32 = 12.0;

/// Returns native window options whose traffic lights share Umark's taller
/// title-bar centerline.
///
/// The locked component defaults both its 34 px bar and the macOS traffic
/// lights as a pair. Umark renders a 42 px bar, so extending only the bar would
/// leave the native controls four pixels above the application controls.
#[must_use]
pub fn umark_title_bar_window_options() -> WindowOptions {
    let mut options = TitleBar::window_options();

    #[cfg(target_os = "macos")]
    {
        let Some(titlebar) = options.titlebar.as_mut() else {
            panic!("gpui_component::TitleBar window options must include title-bar options");
        };
        let Some(native_position) = titlebar.traffic_light_position else {
            panic!("gpui_component::TitleBar must define a macOS traffic-light position");
        };
        let vertical_offset = px((TITLE_BAR_HEIGHT - COMPONENT_TITLE_BAR_HEIGHT.as_f32()) / 2.0);
        titlebar.traffic_light_position = Some(point(
            native_position.x,
            native_position.y + vertical_offset,
        ));
    }

    options
}

/// Shared title-bar click callback.
pub type TitleBarHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Callbacks for shell controls outside the Edit/Preview/Split mode group.
#[derive(Clone)]
pub struct TitleBarHandlers {
    /// Toggle the file sidebar.
    pub toggle_left: TitleBarHandler,
    /// Toggle the Outline sidebar.
    pub toggle_right: TitleBarHandler,
}

/// Complete renderer state used to place title-bar controls and sidebar chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TitleBarPresentation {
    /// Whether the file sidebar is semantically visible.
    pub left_visible: bool,
    /// Whether the outline sidebar is semantically visible.
    pub right_visible: bool,
    /// Current animated width of the file-sidebar column and divider.
    pub left_column_width: f32,
    /// Current animated width of the outline-sidebar column and divider.
    pub right_column_width: f32,
    /// Current animated opacity of the file-sidebar divider.
    pub left_divider_opacity: f32,
    /// Current animated opacity of the outline-sidebar divider.
    pub right_divider_opacity: f32,
    /// Enabled and active states for Edit, Preview, and Split.
    pub mode: ModeSwitcherState,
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
    on_toggle_left: impl Fn(&mut Window, &mut App) + 'static,
    on_toggle_right: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    render_workspace_title_bar(
        palette,
        TitleBarPresentation {
            left_visible,
            right_visible,
            left_column_width: if left_visible {
                LEFT_SIDEBAR_DEFAULT_WIDTH + SIDEBAR_DIVIDER_WIDTH
            } else {
                0.0
            },
            right_column_width: if right_visible {
                RIGHT_SIDEBAR_DEFAULT_WIDTH + SIDEBAR_DIVIDER_WIDTH
            } else {
                0.0
            },
            left_divider_opacity: if left_visible { 1.0 } else { 0.0 },
            right_divider_opacity: if right_visible { 1.0 } else { 0.0 },
            mode: ModeSwitcherState::default(),
        },
        ModeSwitcherHandlers {
            edit: std::rc::Rc::new(|_, _| {}),
            preview: std::rc::Rc::new(|_, _| {}),
            split: std::rc::Rc::new(|_, _| {}),
        },
        TitleBarHandlers {
            toggle_left: Rc::new(on_toggle_left),
            toggle_right: Rc::new(on_toggle_right),
        },
    )
}

/// Renders compact shell controls without duplicating the active tab title.
#[must_use]
pub fn render_workspace_title_bar(
    palette: &ShellPalette,
    presentation: TitleBarPresentation,
    mode_handlers: ModeSwitcherHandlers,
    handlers: TitleBarHandlers,
) -> AnyElement {
    let TitleBarPresentation {
        left_visible,
        right_visible,
        left_column_width,
        right_column_width,
        left_divider_opacity,
        right_divider_opacity,
        mode: mode_state,
    } = presentation;
    let toggle_left = handlers.toggle_left;
    let toggle_right = handlers.toggle_right;
    let left_column_width = safe_title_bar_column_width(left_column_width);
    let right_column_width = safe_title_bar_column_width(right_column_width);
    let left_divider_opacity = safe_title_bar_divider_opacity(left_divider_opacity);
    let right_divider_opacity = safe_title_bar_divider_opacity(right_divider_opacity);
    TitleBar::new()
        .h(px(TITLE_BAR_HEIGHT))
        .relative()
        .bg(palette.content_background)
        // The locked component adds a bottom border before applying Umark's
        // style refinement. Override that default so the custom title bar and
        // the application body read as one continuous surface.
        .border_0()
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                // The public component reserves 80 px of left padding for
                // native traffic lights. Absolute children are positioned
                // from that padded content box, so compensate by the same
                // public safe-area width to align with the real sidebar edge.
                .left(px(-TRAFFIC_LIGHT_SAFE_AREA))
                .w(px(left_column_width))
                .bg(palette.sidebar_background),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(right_column_width))
                .bg(palette.sidebar_background),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(left_column_width
                    - TRAFFIC_LIGHT_SAFE_AREA
                    - SIDEBAR_DIVIDER_WIDTH))
                .w(px(SIDEBAR_DIVIDER_WIDTH))
                .bg(palette.border_subtle)
                .opacity(left_divider_opacity),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .right(px(right_column_width - SIDEBAR_DIVIDER_WIDTH))
                .bottom_0()
                .w(px(SIDEBAR_DIVIDER_WIDTH))
                .bg(palette.border_subtle)
                .opacity(right_divider_opacity),
        )
        .child(
            h_flex()
                // Keep the interactive toolbar in the foreground of the
                // absolute color bands. Without a positioned foreground, an
                // expanded right band can win hit testing over the Outline
                // toggle even though it carries no visual content.
                .relative()
                .size_full()
                .items_center()
                .gap_2()
                .pr(px(TITLE_BAR_RIGHT_INSET))
                .child(title_bar_control_guard(
                    "title-file-sidebar-control-guard",
                    Button::new("title-toggle-file-sidebar")
                        .with_size(px(TITLE_BAR_COMPONENT_SIZE))
                        .size(px(TITLE_BAR_CONTROL_SIZE))
                        .ghost()
                        .icon(title_bar_icon(UmarkIcon::SidebarLeft))
                        .tooltip(if left_visible {
                            "Collapse File Sidebar"
                        } else {
                            "Expand File Sidebar"
                        })
                        .on_click(move |_, window, cx| {
                            toggle_left(window, cx);
                        }),
                ))
                .child(div().min_w_0().flex_1())
                .child(title_bar_control_guard(
                    "title-mode-switcher-control-guard",
                    render_mode_switcher(mode_state, mode_handlers),
                ))
                .child(title_bar_control_guard(
                    "title-outline-control-guard",
                    Button::new("title-toggle-outline")
                        .with_size(px(TITLE_BAR_COMPONENT_SIZE))
                        .size(px(TITLE_BAR_CONTROL_SIZE))
                        .ghost()
                        .icon(title_bar_icon(UmarkIcon::SidebarRight))
                        .tooltip(if right_visible {
                            "Collapse Outline Sidebar"
                        } else {
                            "Expand Outline Sidebar"
                        })
                        .on_click(move |_, window, cx| {
                            toggle_right(window, cx);
                        }),
                )),
        )
        .into_any_element()
}

/// Keeps title-bar controls out of the parent drag/double-click gesture while
/// leaving the surrounding empty title-bar surface available for native window
/// movement and zoom behavior.
fn title_bar_control_guard(id: &'static str, child: impl IntoElement) -> AnyElement {
    div()
        .id(id)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_double_click(|_, _, cx| cx.stop_propagation())
        .child(child)
        .into_any_element()
}

fn safe_title_bar_column_width(width: f32) -> f32 {
    if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    }
}

fn safe_title_bar_divider_opacity(opacity: f32) -> f32 {
    if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "macos")]
    use gpui::px;

    #[cfg(target_os = "macos")]
    use super::{
        safe_title_bar_column_width, safe_title_bar_divider_opacity, umark_title_bar_window_options,
    };

    use super::TITLE_BAR_HEIGHT;
    use crate::icons::UMARK_ICON_METRICS;

    fn centered_vertical_inset(container_height: f32, content_height: f32) -> f32 {
        (container_height - content_height) / 2.0
    }

    #[test]
    fn title_bar_matches_the_sidebar_and_mode_only_wireframe() {
        let source = include_str!("title_bar.rs");
        let body = source
            .split("pub fn render_workspace_title_bar")
            .nth(1)
            .and_then(|source| source.split("#[cfg(test)]").next())
            .unwrap_or_else(|| panic!("workspace title-bar renderer must exist"));
        assert!(source.contains("UmarkIcon::SidebarLeft"));
        assert!(source.contains("UmarkIcon::SidebarRight"));
        assert_eq!(body.matches(".icon(title_bar_icon(").count(), 2);
        assert!(!source.contains("label(\"Files\")"));
        assert!(!source.contains("label(\"Settings\")"));
        assert!(!source.contains(concat!("title-open-", "settings")));
        assert!(!source.contains(concat!("child(workspace_", "title)")));
        assert!(!body.contains(".left(relative(0.5))"));
        assert!(body.contains(".border_0()"));
        assert!(!body.contains(concat!(".border_b_", "1()")));
        assert!(body.contains(".bg(palette.content_background)"));
        assert_eq!(body.matches(".bg(palette.sidebar_background)").count(), 2);
        assert_eq!(body.matches(".bg(palette.border_subtle)").count(), 2);
        assert!(!body.contains(".bg(palette.titlebar_background)"));
        assert!(body.contains(".left(px(-TRAFFIC_LIGHT_SAFE_AREA))"));
        assert!(body.contains(".left(px(left_column_width"));
        assert!(body.contains("- TRAFFIC_LIGHT_SAFE_AREA"));
        assert!(body.contains("- SIDEBAR_DIVIDER_WIDTH))"));
        assert!(body.contains(".right(px(right_column_width - SIDEBAR_DIVIDER_WIDTH))"));
        assert!(body.contains("h_flex()\n                // Keep the interactive toolbar"));
        assert!(source.contains(".pr(px(TITLE_BAR_RIGHT_INSET))"));
        assert!(source.contains("const TITLE_BAR_RIGHT_INSET: f32 = 12.0"));
        assert!(source.contains(
            "Button::new(\"title-toggle-file-sidebar\")\n                        .with_size(px(TITLE_BAR_COMPONENT_SIZE))\n                        .size(px(TITLE_BAR_CONTROL_SIZE))"
        ));
        assert!(source.contains(
            "Button::new(\"title-toggle-outline\")\n                        .with_size(px(TITLE_BAR_COMPONENT_SIZE))\n                        .size(px(TITLE_BAR_CONTROL_SIZE))"
        ));
        assert!(!body.contains(".checked("));
        assert!(!body.contains(".selected("));
        assert_eq!(body.matches("title_bar_control_guard(").count(), 4);
        assert!(
            source.contains(".on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())")
        );
        assert!(source.contains(".on_double_click(|_, _, cx| cx.stop_propagation())"));

        let mode_index = body
            .find("render_mode_switcher(mode_state, mode_handlers)")
            .unwrap_or_else(|| panic!("mode switcher must be rendered"));
        let outline_index = body
            .find("Button::new(\"title-toggle-outline\")")
            .unwrap_or_else(|| panic!("Outline toggle must be rendered"));
        assert!(mode_index < outline_index);
    }

    #[test]
    fn product_icons_fit_the_existing_title_bar() {
        let vertical_inset =
            centered_vertical_inset(TITLE_BAR_HEIGHT, UMARK_ICON_METRICS.title_bar);
        assert!(vertical_inset >= 8.0);
        assert_eq!(TITLE_BAR_HEIGHT, 42.0);
    }

    #[test]
    fn title_bar_column_widths_reject_invalid_geometry() {
        assert_eq!(safe_title_bar_column_width(-12.0), 0.0);
        assert_eq!(safe_title_bar_column_width(f32::NAN), 0.0);
        assert_eq!(safe_title_bar_column_width(f32::INFINITY), 0.0);
        assert_eq!(safe_title_bar_column_width(237.0), 237.0);
    }

    #[test]
    fn title_bar_divider_opacity_rejects_invalid_animation_values() {
        assert_eq!(safe_title_bar_divider_opacity(-0.5), 0.0);
        assert_eq!(safe_title_bar_divider_opacity(f32::NAN), 0.0);
        assert_eq!(safe_title_bar_divider_opacity(f32::INFINITY), 0.0);
        assert_eq!(safe_title_bar_divider_opacity(0.5), 0.5);
        assert_eq!(safe_title_bar_divider_opacity(1.5), 1.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_traffic_lights_share_the_custom_title_bar_centerline() {
        let options = umark_title_bar_window_options();
        assert_eq!(
            options
                .titlebar
                .and_then(|titlebar| titlebar.traffic_light_position),
            Some(gpui::point(px(9.0), px(13.0)))
        );
    }
}
