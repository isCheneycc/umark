pub mod context_menus;
pub mod dialogs;
pub mod document_surface;
pub mod empty_state;
pub mod file_sidebar;
pub mod mode_switcher;
pub mod outline_sidebar;
pub mod settings;
pub mod shell;
pub mod source_editor_demo;
pub mod spike_page;
pub mod tab_bar;
pub mod title_bar;

pub fn init(cx: &mut gpui::App) {
    umark_source_editor::actions::init(cx);
    umark_source_editor::low_level_input_spike::init(cx);
}
