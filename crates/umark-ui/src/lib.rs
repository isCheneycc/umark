//! GPUI adapter and formal application shell for Umark.
//!
//! This crate owns renderer-specific chrome and transient shell state. It does
//! not load workspace files, persist settings, or create product document
//! sessions; those boundaries remain with later application layers.

#![forbid(unsafe_code)]

pub mod actions;
pub mod context_menus;
pub mod dialogs;
pub mod document_surface;
pub mod empty_state;
pub mod file_sidebar;
pub mod ime_spike_page;
pub mod mode_switcher;
pub mod outline_sidebar;
pub mod settings;
pub mod shell;
pub mod shell_layout;
pub mod shell_state;
pub mod source_editor_demo;
pub mod spike_page;
pub mod tab_bar;
pub mod theme_adapter;
pub mod title_bar;

/// Registers UI-layer actions and historical development-spike key bindings.
pub fn init(cx: &mut gpui::App) {
    actions::init(cx);
    umark_source_editor::actions::init(cx);
    umark_source_editor::low_level_input_spike::init(cx);
}
