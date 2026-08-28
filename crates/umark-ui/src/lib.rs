//! GPUI adapter and formal application shell for Umark.
//!
//! This crate owns renderer-specific chrome and transient shell state. It does
//! not load workspace files, persist settings, or create product document
//! sessions; those boundaries remain with later application layers.

#![forbid(unsafe_code)]

pub mod actions;
pub mod application_state;
pub mod autosave_recovery;
pub mod context_menus;
pub mod dialogs;
pub mod document_session;
pub mod document_surface;
pub mod empty_state;
pub mod file_sidebar;
pub mod icons;
pub mod image_import;
pub mod ime_spike_page;
pub mod mode_switcher;
pub mod outline_sidebar;
#[cfg(any(debug_assertions, feature = "performance-diagnostics"))]
pub mod performance_diagnostics;
#[cfg(any(debug_assertions, feature = "performance-diagnostics"))]
pub mod performance_lab;
pub mod preview_integration;
pub mod read_only_document_surface;
#[cfg(debug_assertions)]
pub mod rich_editor_demo;
pub mod settings;
pub mod shell;
pub mod shell_layout;
pub mod shell_state;
pub mod source_editor_demo;
pub mod spike_page;
pub mod split_layout;
pub mod tab_bar;
pub mod theme_adapter;
pub mod title_bar;
pub mod update_dialog;
pub mod workspace_ui;

/// Process-local identity used by public shell/session coordination types.
pub use umark_workspace::DocumentSessionId;

/// Registers UI-layer actions and the Source/Rich editor key bindings.
pub fn init(cx: &mut gpui::App) {
    actions::init(cx);
    umark_rich_editor::actions::init(cx);
    umark_source_editor::actions::init(cx);
    umark_source_editor::low_level_input_spike::init(cx);
}
