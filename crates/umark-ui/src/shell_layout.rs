//! Pure responsive-layout policy for the formal application shell.
//!
//! The resolver borrows user state and returns effective visibility. It never
//! writes automatic narrow-window decisions back into [`SidebarState`], which
//! keeps manual collapse and temporary responsive collapse distinct.

use crate::shell_state::{
    LEFT_SIDEBAR_DEFAULT_WIDTH, RIGHT_SIDEBAR_DEFAULT_WIDTH, SIDEBAR_MAX_WIDTH, SIDEBAR_MIN_WIDTH,
    SidebarState,
};

/// Minimum useful width reserved for the central document surface.
pub const MIN_DOCUMENT_WIDTH: f32 = 480.0;
/// Width of each visible sidebar divider.
pub const SIDEBAR_DIVIDER_WIDTH: f32 = 1.0;
/// Horizontal title-bar space reserved for native macOS traffic lights.
pub const TRAFFIC_LIGHT_SAFE_AREA: f32 = 80.0;

/// Effective geometry after applying manual visibility and responsive collapse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellLayout {
    /// Safe, non-negative window width used by the calculation.
    pub window_width: f32,
    /// Whether the incoming width was finite.
    ///
    /// A false value is observable evidence that the renderer supplied an
    /// invalid measurement; geometry then safely resolves against zero.
    pub input_width_was_finite: bool,
    /// Effective file-sidebar visibility.
    pub left_visible: bool,
    /// Effective file-sidebar width, or zero while hidden.
    pub left_width: f32,
    /// Validated expanded file-sidebar width, including while hidden.
    pub left_expanded_width: f32,
    /// Whether the file sidebar was temporarily hidden by responsive layout.
    pub left_auto_collapsed: bool,
    /// Effective outline-sidebar visibility.
    pub right_visible: bool,
    /// Effective outline-sidebar width, or zero while hidden.
    pub right_width: f32,
    /// Validated expanded outline-sidebar width, including while hidden.
    pub right_expanded_width: f32,
    /// Whether the outline was temporarily hidden by responsive layout.
    pub right_auto_collapsed: bool,
    /// Non-negative width left for the document surface.
    pub center_width: f32,
    /// Non-negative width available to the central tab bar.
    pub tab_bar_width: f32,
    /// Non-negative draggable title-bar width after the traffic-light reserve.
    pub titlebar_content_width: f32,
    /// Fixed safe area kept clear for native macOS traffic lights.
    pub traffic_light_safe_area: f32,
}

impl ShellLayout {
    /// Resolves responsive geometry without mutating either sidebar state.
    ///
    /// When both requested sidebars cannot coexist with
    /// [`MIN_DOCUMENT_WIDTH`], the right outline collapses first. The left file
    /// sidebar collapses only if the center is still too narrow. Widths below
    /// zero are clamped to zero; non-finite widths are surfaced through
    /// [`Self::input_width_was_finite`] and safely resolve as zero.
    #[must_use]
    pub fn resolve(requested_window_width: f32, left: &SidebarState, right: &SidebarState) -> Self {
        let input_width_was_finite = requested_window_width.is_finite();
        let window_width = if input_width_was_finite {
            requested_window_width.max(0.0)
        } else {
            0.0
        };
        let requested_left_width = effective_sidebar_width(left, LEFT_SIDEBAR_DEFAULT_WIDTH);
        let requested_right_width = effective_sidebar_width(right, RIGHT_SIDEBAR_DEFAULT_WIDTH);

        let mut left_visible = left.visible;
        let mut right_visible = right.visible;
        let mut left_auto_collapsed = false;
        let mut right_auto_collapsed = false;

        if available_center_width(
            window_width,
            left_visible,
            requested_left_width,
            right_visible,
            requested_right_width,
        ) < MIN_DOCUMENT_WIDTH
            && right_visible
        {
            right_visible = false;
            right_auto_collapsed = true;
        }

        if available_center_width(
            window_width,
            left_visible,
            requested_left_width,
            right_visible,
            requested_right_width,
        ) < MIN_DOCUMENT_WIDTH
            && left_visible
        {
            left_visible = false;
            left_auto_collapsed = true;
        }

        let center_width = available_center_width(
            window_width,
            left_visible,
            requested_left_width,
            right_visible,
            requested_right_width,
        );
        let left_width = if left_visible {
            requested_left_width
        } else {
            0.0
        };
        let right_width = if right_visible {
            requested_right_width
        } else {
            0.0
        };

        Self {
            window_width,
            input_width_was_finite,
            left_visible,
            left_width,
            left_expanded_width: requested_left_width,
            left_auto_collapsed,
            right_visible,
            right_width,
            right_expanded_width: requested_right_width,
            right_auto_collapsed,
            center_width,
            tab_bar_width: center_width,
            titlebar_content_width: (window_width - TRAFFIC_LIGHT_SAFE_AREA).max(0.0),
            traffic_light_safe_area: TRAFFIC_LIGHT_SAFE_AREA.min(window_width),
        }
    }
}

fn effective_sidebar_width(state: &SidebarState, default_width: f32) -> f32 {
    if state.width.is_finite() {
        state.width.clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
    } else if state.previous_expanded_width.is_finite() {
        state
            .previous_expanded_width
            .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
    } else {
        default_width
    }
}

fn available_center_width(
    window_width: f32,
    left_visible: bool,
    left_width: f32,
    right_visible: bool,
    right_width: f32,
) -> f32 {
    let sidebars =
        if left_visible { left_width } else { 0.0 } + if right_visible { right_width } else { 0.0 };
    let divider_count = u8::from(left_visible) + u8::from(right_visible);
    let dividers = f32::from(divider_count) * SIDEBAR_DIVIDER_WIDTH;
    (window_width - sidebars - dividers).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expanded_right_sidebar() -> SidebarState {
        let mut right = SidebarState::right();
        right.show();
        right
    }

    #[test]
    fn standard_window_keeps_three_aligned_columns() {
        let layout = ShellLayout::resolve(1120.0, &SidebarState::left(), &expanded_right_sidebar());
        assert!(layout.left_visible);
        assert!(layout.right_visible);
        assert!(!layout.left_auto_collapsed);
        assert!(!layout.right_auto_collapsed);
        assert_eq!(layout.left_width, LEFT_SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(layout.right_width, RIGHT_SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(layout.center_width, 662.0);
    }

    #[test]
    fn minimum_window_collapses_outline_before_file_sidebar() {
        let layout = ShellLayout::resolve(840.0, &SidebarState::left(), &expanded_right_sidebar());
        assert!(layout.left_visible);
        assert!(!layout.right_visible);
        assert!(!layout.left_auto_collapsed);
        assert!(layout.right_auto_collapsed);
        assert_eq!(layout.center_width, 603.0);
    }

    #[test]
    fn very_narrow_window_then_collapses_file_sidebar() {
        let layout = ShellLayout::resolve(640.0, &SidebarState::left(), &expanded_right_sidebar());
        assert!(!layout.left_visible);
        assert!(!layout.right_visible);
        assert!(layout.left_auto_collapsed);
        assert!(layout.right_auto_collapsed);
        assert_eq!(layout.center_width, 640.0);
    }

    #[test]
    fn automatic_collapse_never_mutates_manual_state() {
        let left = SidebarState::left();
        let right = expanded_right_sidebar();
        let left_before = left;
        let right_before = right;

        let narrow = ShellLayout::resolve(640.0, &left, &right);
        assert!(narrow.left_auto_collapsed);
        assert!(narrow.right_auto_collapsed);
        assert_eq!(left, left_before);
        assert_eq!(right, right_before);

        let wide = ShellLayout::resolve(1120.0, &left, &right);
        assert!(wide.left_visible);
        assert!(wide.right_visible);
    }

    #[test]
    fn manually_hidden_sidebar_is_not_reported_as_auto_collapsed() {
        let mut right = SidebarState::right();
        right.show();
        right.hide();
        let layout = ShellLayout::resolve(840.0, &SidebarState::left(), &right);
        assert!(layout.left_visible);
        assert!(!layout.right_visible);
        assert!(!layout.right_auto_collapsed);
    }

    #[test]
    fn dragged_width_participates_in_layout() {
        let mut left = SidebarState::left();
        assert_eq!(left.resize(320.0), Ok(320.0));
        let mut right = SidebarState::right();
        right.hide();

        let layout = ShellLayout::resolve(900.0, &left, &right);
        assert_eq!(layout.left_width, 320.0);
        assert_eq!(layout.center_width, 579.0);
    }

    #[test]
    fn public_state_widths_are_defensively_clamped() {
        let mut left = SidebarState::left();
        left.width = 1.0;
        let mut right = SidebarState::right();
        right.show();
        right.width = 900.0;
        let layout = ShellLayout::resolve(1400.0, &left, &right);
        assert_eq!(layout.left_width, SIDEBAR_MIN_WIDTH);
        assert_eq!(layout.right_width, SIDEBAR_MAX_WIDTH);
    }

    #[test]
    fn negative_and_non_finite_inputs_never_produce_negative_geometry() {
        let right = expanded_right_sidebar();
        let negative = ShellLayout::resolve(-50.0, &SidebarState::left(), &right);
        assert!(negative.input_width_was_finite);
        assert_eq!(negative.window_width, 0.0);
        assert_eq!(negative.center_width, 0.0);
        assert_eq!(negative.tab_bar_width, 0.0);
        assert_eq!(negative.titlebar_content_width, 0.0);

        let non_finite = ShellLayout::resolve(f32::NAN, &SidebarState::left(), &right);
        assert!(!non_finite.input_width_was_finite);
        assert_eq!(non_finite.window_width, 0.0);
        assert_eq!(non_finite.center_width, 0.0);
    }

    #[test]
    fn traffic_light_safe_area_never_overflows_window() {
        let right = expanded_right_sidebar();
        let wide = ShellLayout::resolve(1120.0, &SidebarState::left(), &right);
        assert_eq!(wide.traffic_light_safe_area, TRAFFIC_LIGHT_SAFE_AREA);
        assert_eq!(wide.titlebar_content_width, 1040.0);

        let narrow = ShellLayout::resolve(60.0, &SidebarState::left(), &right);
        assert_eq!(narrow.traffic_light_safe_area, 60.0);
        assert_eq!(narrow.titlebar_content_width, 0.0);
    }

    #[test]
    fn central_and_tab_widths_are_identical_and_non_negative() {
        let right = expanded_right_sidebar();
        for width in [0.0, 200.0, 640.0, 840.0, 1120.0, 1600.0] {
            let layout = ShellLayout::resolve(width, &SidebarState::left(), &right);
            assert!(layout.center_width >= 0.0);
            assert_eq!(layout.tab_bar_width, layout.center_width);
        }
    }

    #[test]
    fn default_layout_keeps_outline_collapsed_but_retains_expand_width() {
        let layout = ShellLayout::resolve(1120.0, &SidebarState::left(), &SidebarState::right());
        assert!(layout.left_visible);
        assert!(!layout.right_visible);
        assert!(!layout.right_auto_collapsed);
        assert_eq!(layout.right_width, 0.0);
        assert_eq!(layout.right_expanded_width, RIGHT_SIDEBAR_DEFAULT_WIDTH);
        assert_eq!(layout.center_width, 883.0);
    }
}
