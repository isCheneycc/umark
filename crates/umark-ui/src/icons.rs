//! Umark-owned icon identities resolved by the application asset source.

use gpui::{SharedString, px};
use gpui_component::{Icon, IconNamed, Sizable as _};

/// Semantic visual canvases for Umark-owned product glyphs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UmarkIconMetrics {
    /// Window title-bar controls.
    pub title_bar: f32,
    /// Primary document toolbar controls.
    pub toolbar: f32,
    /// Sidebar-local actions.
    pub sidebar: f32,
    /// Compact status and diagnostic glyphs.
    pub inline_status: f32,
}

/// Shared default icon scale for every Umark product surface.
pub const UMARK_ICON_METRICS: UmarkIconMetrics = UmarkIconMetrics {
    title_bar: 16.0,
    toolbar: 18.0,
    sidebar: 18.0,
    inline_status: 16.0,
};

/// Existing title-bar button extent and pointer target.
pub const TITLE_BAR_CONTROL_SIZE: f32 = 24.0;

/// Semantic component size that makes the locked button render a 16 px icon.
///
/// `gpui-component::Button` replaces an icon's own size with 75% of its
/// semantic button size. Callers therefore use this value for `with_size` and
/// independently refine the outer control to [`TITLE_BAR_CONTROL_SIZE`].
pub const TITLE_BAR_COMPONENT_SIZE: f32 = UMARK_ICON_METRICS.title_bar / 0.75;

/// Builds a title-bar icon with an explicit shared size instead of inheriting
/// the surrounding text size.
#[must_use]
pub fn title_bar_icon(icon: impl Into<Icon>) -> Icon {
    Icon::new(icon).with_size(px(UMARK_ICON_METRICS.title_bar))
}

/// Stable paths for Umark's custom sidebar controls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UmarkIcon {
    /// Left workspace sidebar, matching the product wireframe.
    SidebarLeft,
    /// Mirrored right Outline sidebar.
    SidebarRight,
}

impl IconNamed for UmarkIcon {
    fn path(self) -> SharedString {
        match self {
            Self::SidebarLeft => "icons/umark-sidebar-left.svg",
            Self::SidebarRight => "icons/umark-sidebar-right.svg",
        }
        .into()
    }
}

#[cfg(test)]
mod tests {
    use gpui_component::IconNamed as _;

    use super::{TITLE_BAR_COMPONENT_SIZE, TITLE_BAR_CONTROL_SIZE, UMARK_ICON_METRICS, UmarkIcon};

    #[test]
    fn sidebar_icons_have_distinct_embedded_paths() {
        assert_eq!(
            UmarkIcon::SidebarLeft.path().as_ref(),
            "icons/umark-sidebar-left.svg"
        );
        assert_eq!(
            UmarkIcon::SidebarRight.path().as_ref(),
            "icons/umark-sidebar-right.svg"
        );
    }

    #[test]
    fn title_bar_icons_use_a_16_pixel_canvas_without_shrinking_controls() {
        assert_eq!(UMARK_ICON_METRICS.title_bar, 16.0);
        assert_eq!(UMARK_ICON_METRICS.toolbar, 18.0);
        assert_eq!(UMARK_ICON_METRICS.sidebar, 18.0);
        assert_eq!(UMARK_ICON_METRICS.inline_status, 16.0);
        assert_eq!(TITLE_BAR_CONTROL_SIZE, 24.0);
        assert!(
            (TITLE_BAR_COMPONENT_SIZE * 0.75 - UMARK_ICON_METRICS.title_bar).abs() < f32::EPSILON
        );

        let source = include_str!("icons.rs");
        assert!(source.contains("px(UMARK_ICON_METRICS.title_bar)"));
    }
}
