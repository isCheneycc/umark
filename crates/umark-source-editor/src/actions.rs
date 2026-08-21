//! Formal Source Editor actions and key bindings.
//!
//! Undo/Redo are Umark actions bound in the editor's own key context; they
//! route to the shared `DocumentBuffer` history, never to any component
//! editor's private undo.

use gpui::{App, KeyBinding, actions};

actions!(
    umark_source_editor,
    [
        /// Reverts the latest unified-history stack unit.
        SourceEditorUndo,
        /// Reapplies the latest reverted stack unit.
        SourceEditorRedo,
    ]
);

/// The key context every Source Editor surface installs.
pub const KEY_CONTEXT: &str = "UmarkSourceEditor";

/// Registers the Source Editor key bindings.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-z", SourceEditorUndo, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-z", SourceEditorRedo, Some(KEY_CONTEXT)),
    ]);
}
