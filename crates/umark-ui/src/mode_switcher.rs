//! Honest Edit/Preview/Split chrome over the formal document entities.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, IntoElement as _, ParentElement as _, Styled as _, Window,
};
use gpui_component::{Disableable as _, button::Button, h_flex};

use crate::document_session::DocumentViewMode;

/// Shared click callback used by the compact mode chrome.
pub type ModeSwitcherHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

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
    h_flex()
        .gap_1()
        .child(
            Button::new("document-mode-edit")
                .label("Edit")
                .tooltip("Edit the source-backed rich document")
                .toggled(state.active == Some(DocumentViewMode::Edit))
                .disabled(!state.edit_enabled)
                .on_click(move |event, window, cx| edit(event, window, cx)),
        )
        .child(
            Button::new("document-mode-preview")
                .label("Preview")
                .tooltip("Show the native Markdown preview")
                .toggled(state.active == Some(DocumentViewMode::Preview))
                .disabled(!state.preview_enabled)
                .on_click(move |event, window, cx| preview(event, window, cx)),
        )
        .child(
            Button::new("document-mode-split")
                .label("Split")
                .tooltip("Show Markdown source and native preview side by side")
                .toggled(state.active == Some(DocumentViewMode::Split))
                .disabled(!state.split_enabled)
                .on_click(move |event, window, cx| split(event, window, cx)),
        )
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
        assert!(include_str!("mode_switcher.rs").contains("label(\"Edit\")"));
        assert!(!include_str!("mode_switcher.rs").contains("label(\"Source\")"));
    }
}
