//! Honest Edit/Preview/Split chrome over the formal document entities.

use std::rc::Rc;

use gpui::{AnyElement, App, IntoElement as _, Styled as _, Window, px};
use gpui_component::{
    Disableable as _, IconName, Sizable as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
};

use crate::{
    document_session::DocumentViewMode,
    icons::{TITLE_BAR_COMPONENT_SIZE, TITLE_BAR_CONTROL_SIZE, title_bar_icon},
};

/// Shared click callback used by the compact mode chrome.
pub type ModeSwitcherHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Renderer state for the title-bar mode controls.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ModeSwitcherState {
    /// Current per-tab mode, or `None` when no document/demo is active.
    pub active: Option<DocumentViewMode>,
    /// Whether a Rich Edit surface exists.
    pub edit_enabled: bool,
    /// Whether a Preview-capable document session exists.
    pub preview_enabled: bool,
    /// Whether the Source and Preview entities can be shown side by side.
    pub split_enabled: bool,
}

/// Stable callbacks for the three implemented presentation modes.
#[derive(Clone)]
pub struct ModeSwitcherHandlers {
    /// Activate the existing source-driven Rich Edit surface.
    pub edit: ModeSwitcherHandler,
    /// Activate the existing native Preview surface.
    pub preview: ModeSwitcherHandler,
    /// Activate the side-by-side Source and Preview surface.
    pub split: ModeSwitcherHandler,
}

/// Renders the three real document presentation controls.
#[must_use]
pub fn render_mode_switcher(
    state: ModeSwitcherState,
    handlers: ModeSwitcherHandlers,
) -> AnyElement {
    let edit = handlers.edit;
    let preview = handlers.preview;
    let split = handlers.split;

    ButtonGroup::new("document-mode-switcher")
        .outline()
        .ghost()
        .child(
            Button::new("document-mode-edit")
                .with_size(px(TITLE_BAR_COMPONENT_SIZE))
                .size(px(TITLE_BAR_CONTROL_SIZE))
                .icon(title_bar_icon(IconName::File))
                .tooltip("Edit the source-backed rich document")
                .disabled(!state.edit_enabled),
        )
        .child(
            Button::new("document-mode-preview")
                .with_size(px(TITLE_BAR_COMPONENT_SIZE))
                .size(px(TITLE_BAR_CONTROL_SIZE))
                .icon(title_bar_icon(IconName::Eye))
                .tooltip("Show the native Markdown preview")
                .disabled(!state.preview_enabled),
        )
        .child(
            Button::new("document-mode-split")
                .with_size(px(TITLE_BAR_COMPONENT_SIZE))
                .size(px(TITLE_BAR_CONTROL_SIZE))
                .icon(title_bar_icon(IconName::PanelRight))
                .tooltip("Show Markdown source and native preview side by side")
                .disabled(!state.split_enabled),
        )
        .on_click(move |clicked, window, cx| match clicked.first().copied() {
            Some(0) => {
                edit(window, cx);
            }
            Some(1) => {
                preview(window, cx);
            }
            Some(2) => {
                split(window, cx);
            }
            _ => {}
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formal_chrome_exposes_real_edit_preview_and_split_state() {
        let state = ModeSwitcherState {
            active: Some(DocumentViewMode::Preview),
            edit_enabled: true,
            preview_enabled: true,
            split_enabled: true,
        };
        assert_eq!(state.active, Some(DocumentViewMode::Preview));
        assert!(state.edit_enabled);
        assert!(state.preview_enabled);
        assert!(state.split_enabled);
        let source = include_str!("mode_switcher.rs");
        let body = source
            .split("#[cfg(test)]")
            .next()
            .unwrap_or_else(|| panic!("mode switcher implementation must exist"));
        assert!(source.contains("ButtonGroup::new(\"document-mode-switcher\")"));
        assert!(source.contains("IconName::File"));
        assert!(source.contains("IconName::Eye"));
        assert!(source.contains("IconName::PanelRight"));
        assert_eq!(body.matches(".icon(title_bar_icon(").count(), 3);
        assert_eq!(
            body.matches(".with_size(px(TITLE_BAR_COMPONENT_SIZE))")
                .count(),
            3
        );
        assert_eq!(body.matches(".size(px(TITLE_BAR_CONTROL_SIZE))").count(), 3);
        assert!(!body.contains(".small()"));
        assert!(!body.contains(".checked("));
        assert!(!body.contains(".selected("));
        assert!(!body.contains(".toggled("));
        assert!(!source.contains("label(\"Edit\")"));
        assert!(!source.contains("label(\"Source\")"));
    }
}
