//! Formal Source Editor actions and key bindings.
//!
//! Undo/Redo route to the shared `DocumentBuffer` history; navigation,
//! deletion, selection, and clipboard actions route through the grapheme
//! engine and the transaction layer. Nothing binds to a component editor.

use gpui::{App, KeyBinding, actions};

actions!(
    umark_source_editor,
    [
        /// Reverts the latest unified-history stack unit.
        SourceEditorUndo,
        /// Reapplies the latest reverted stack unit.
        SourceEditorRedo,
        /// Moves one grapheme left.
        SourceEditorMoveLeft,
        /// Extends the selection one grapheme left.
        SourceEditorMoveLeftExtend,
        /// Moves one grapheme right.
        SourceEditorMoveRight,
        /// Extends the selection one grapheme right.
        SourceEditorMoveRightExtend,
        /// Moves one visual line up, preserving the desired x.
        SourceEditorMoveUp,
        /// Extends the selection one visual line up.
        SourceEditorMoveUpExtend,
        /// Moves one visual line down, preserving the desired x.
        SourceEditorMoveDown,
        /// Extends the selection one visual line down.
        SourceEditorMoveDownExtend,
        /// Moves to the start of the physical line's content.
        SourceEditorMoveToLineStart,
        /// Extends the selection to the line start.
        SourceEditorMoveToLineStartExtend,
        /// Moves to the end of the physical line's content.
        SourceEditorMoveToLineEnd,
        /// Extends the selection to the line end.
        SourceEditorMoveToLineEndExtend,
        /// Moves to the document start.
        SourceEditorMoveToDocumentStart,
        /// Moves to the document end.
        SourceEditorMoveToDocumentEnd,
        /// Moves one word left.
        SourceEditorMoveWordLeft,
        /// Extends the selection one word left.
        SourceEditorMoveWordLeftExtend,
        /// Moves one word right.
        SourceEditorMoveWordRight,
        /// Extends the selection one word right.
        SourceEditorMoveWordRightExtend,
        /// Selects the entire document.
        SourceEditorSelectAll,
        /// Deletes one grapheme before the caret (or the selection).
        SourceEditorBackspace,
        /// Deletes one grapheme after the caret (or the selection).
        SourceEditorDeleteForward,
        /// Copies the selection as plain text.
        SourceEditorCopy,
        /// Copies and deletes the selection atomically.
        SourceEditorCut,
        /// Replaces the selection with clipboard plain text.
        SourceEditorPaste,
        /// Opens the Find bar.
        SourceEditorFindOpen,
        /// Jumps to the next match.
        SourceEditorFindNext,
        /// Jumps to the previous match.
        SourceEditorFindPrevious,
        /// Closes the Find bar and restores editor focus.
        SourceEditorFindClose,
        /// Scrolls one page down.
        SourceEditorPageDown,
        /// Scrolls one page up.
        SourceEditorPageUp,
    ]
);

/// The key context every Source Editor surface installs.
pub const KEY_CONTEXT: &str = "UmarkSourceEditor";

/// Registers the Source Editor key bindings for the locked GPUI keystroke
/// grammar.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-z", SourceEditorUndo, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-z", SourceEditorRedo, Some(KEY_CONTEXT)),
        KeyBinding::new("left", SourceEditorMoveLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-left", SourceEditorMoveLeftExtend, Some(KEY_CONTEXT)),
        KeyBinding::new("right", SourceEditorMoveRight, Some(KEY_CONTEXT)),
        KeyBinding::new(
            "shift-right",
            SourceEditorMoveRightExtend,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new("up", SourceEditorMoveUp, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-up", SourceEditorMoveUpExtend, Some(KEY_CONTEXT)),
        KeyBinding::new("down", SourceEditorMoveDown, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-down", SourceEditorMoveDownExtend, Some(KEY_CONTEXT)),
        KeyBinding::new("home", SourceEditorMoveToLineStart, Some(KEY_CONTEXT)),
        KeyBinding::new(
            "shift-home",
            SourceEditorMoveToLineStartExtend,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new("end", SourceEditorMoveToLineEnd, Some(KEY_CONTEXT)),
        KeyBinding::new(
            "shift-end",
            SourceEditorMoveToLineEndExtend,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new("cmd-left", SourceEditorMoveToLineStart, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-right", SourceEditorMoveToLineEnd, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-up", SourceEditorMoveToDocumentStart, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-down", SourceEditorMoveToDocumentEnd, Some(KEY_CONTEXT)),
        KeyBinding::new("alt-left", SourceEditorMoveWordLeft, Some(KEY_CONTEXT)),
        KeyBinding::new(
            "shift-alt-left",
            SourceEditorMoveWordLeftExtend,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new("alt-right", SourceEditorMoveWordRight, Some(KEY_CONTEXT)),
        KeyBinding::new(
            "shift-alt-right",
            SourceEditorMoveWordRightExtend,
            Some(KEY_CONTEXT),
        ),
        KeyBinding::new("cmd-a", SourceEditorSelectAll, Some(KEY_CONTEXT)),
        KeyBinding::new("backspace", SourceEditorBackspace, Some(KEY_CONTEXT)),
        KeyBinding::new("delete", SourceEditorDeleteForward, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-c", SourceEditorCopy, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-x", SourceEditorCut, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-v", SourceEditorPaste, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-f", SourceEditorFindOpen, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-g", SourceEditorFindNext, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-g", SourceEditorFindPrevious, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", SourceEditorFindClose, Some(KEY_CONTEXT)),
        KeyBinding::new("pagedown", SourceEditorPageDown, Some(KEY_CONTEXT)),
        KeyBinding::new("pageup", SourceEditorPageUp, Some(KEY_CONTEXT)),
    ]);
}
