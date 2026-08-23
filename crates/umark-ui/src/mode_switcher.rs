//! Honest placeholder chrome for future document modes.

use gpui::{AnyElement, IntoElement as _, ParentElement as _, Styled as _};
use gpui_component::{Disableable as _, button::Button, h_flex};

/// Explanation shown for every mode that is not implemented in Step 7.
pub const COMING_LATER_TOOLTIP: &str = "Available after Rich Editor / Preview integration";

/// Static description of one future mode control.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModeChromeItem {
    /// Visible mode name.
    pub label: &'static str,
    /// Whether the mode can be activated in the current product step.
    pub enabled: bool,
}

/// The complete Step 7 mode chrome.
pub const MODE_CHROME: [ModeChromeItem; 3] = [
    ModeChromeItem {
        label: "Edit",
        enabled: false,
    },
    ModeChromeItem {
        label: "Preview",
        enabled: false,
    },
    ModeChromeItem {
        label: "Split",
        enabled: false,
    },
];

/// Renders all future modes as genuinely disabled controls.
#[must_use]
pub fn render_mode_switcher() -> AnyElement {
    h_flex()
        .gap_1()
        .children(MODE_CHROME.map(|mode| {
            Button::new(format!("future-mode-{}", mode.label))
                .label(mode.label)
                .tooltip(COMING_LATER_TOOLTIP)
                .disabled(!mode.enabled)
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn future_modes_are_real_disabled_controls() {
        assert!(MODE_CHROME.iter().all(|mode| !mode.enabled));
        assert_eq!(
            COMING_LATER_TOOLTIP,
            "Available after Rich Editor / Preview integration"
        );
    }
}
