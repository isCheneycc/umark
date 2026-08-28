//! Umark-owned icon identities resolved by the application asset source.

use gpui::{SharedString, px};
use gpui_component::{Icon, IconNamed, Sizable as _};

/// Exact visual canvas used by every title-bar glyph.
pub const TITLE_BAR_ICON_SIZE: f32 = 16.0;

/// Builds a title-bar icon with an explicit shared size instead of inheriting
/// the surrounding text size.
#[must_use]
pub fn title_bar_icon(icon: impl Into<Icon>) -> Icon {
    Icon::new(icon).with_size(px(TITLE_BAR_ICON_SIZE))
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

    use super::{TITLE_BAR_ICON_SIZE, UmarkIcon};

    #[test]
    fn sidebar_icons_have_distinct_embedded_paths() {
        assert_eq!(TITLE_BAR_ICON_SIZE, 16.0);
        assert_eq!(
            UmarkIcon::SidebarLeft.path().as_ref(),
            "icons/umark-sidebar-left.svg"
        );
        assert_eq!(
            UmarkIcon::SidebarRight.path().as_ref(),
            "icons/umark-sidebar-right.svg"
        );
    }
}
