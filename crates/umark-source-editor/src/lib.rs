//! The formal Umark Source Editor.
//!
//! One shared [`umark_document::DocumentBuffer`] is the only text truth. The
//! editor holds the injected `Entity<DocumentBuffer>` plus interactive state
//! (selection, focus, viewport, layout cache) and routes every mutation
//! through the document's transaction and composition APIs into the unified
//! undo/redo history.
//!
//! Historical technical-validation code (`ime_spike`, `input_handler_proof`,
//! and `low_level_input_spike`) remains compiled for its tests and explicit
//! dev access; it is not part of the formal editor path.

#![forbid(unsafe_code)]

pub mod actions;
pub mod buffer_bridge;
pub mod clipboard;
pub mod editing;
pub mod editor;
pub mod editor_state;
pub mod element;
pub mod events;
pub mod grapheme;
pub mod highlighting;
pub mod ime_spike;
pub mod input_handler;
pub mod input_handler_proof;
pub mod layout;
pub mod low_level_input_spike;
pub mod navigation;
pub mod search;
pub mod selection_geometry;
pub mod theme;
pub mod viewport;
pub mod viewport_geometry;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub use actions::{KEY_CONTEXT, SourceEditorRedo, SourceEditorUndo, init};
pub use buffer_bridge::BridgeError;
pub use editor::SourceEditor;
pub use editor_state::SourceEditorState;
pub use events::SourceEditorEvent;
