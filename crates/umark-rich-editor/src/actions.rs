//! Rich Editor actions and key bindings.
//!
//! Every mutating action is routed through [`crate::RichEditor`] and the
//! document transaction APIs. This module owns no text and registers no
//! process-global document state.

use gpui::{App, KeyBinding, actions};

actions!(
    umark_rich_editor,
    [
        /// Undo one shared document history unit.
        RichUndo,
        /// Redo one shared document history unit.
        RichRedo,
        /// Move left by one grapheme.
        RichMoveLeft,
        /// Extend left by one grapheme.
        RichMoveLeftExtend,
        /// Move right by one grapheme.
        RichMoveRight,
        /// Extend right by one grapheme.
        RichMoveRightExtend,
        /// Move to the nearest visual caret position on the previous line.
        RichMoveUp,
        /// Extend the selection to the previous visual line.
        RichMoveUpExtend,
        /// Move to the nearest visual caret position on the next line.
        RichMoveDown,
        /// Extend the selection to the next visual line.
        RichMoveDownExtend,
        /// Delete the previous grapheme or selection.
        RichBackspace,
        /// Delete the next grapheme or selection.
        RichDeleteForward,
        /// Insert a context-sensitive line ending.
        RichInsertNewline,
        /// Indent the current exact list item or insert code indentation.
        RichIndent,
        /// Outdent the current exact list item.
        RichOutdent,
        /// Toggle the parser-proven task checkbox at the current item.
        RichToggleTask,
        /// Select the complete source document.
        RichSelectAll,
        /// Copy the visually selected plain text.
        RichCopy,
        /// Cut the visually selected editable text.
        RichCut,
        /// Paste plain text into the editable selection.
        RichPaste,
        /// Toggle strong emphasis or arm it at a collapsed caret.
        RichToggleBold,
        /// Toggle emphasis or arm it at a collapsed caret.
        RichToggleItalic,
        /// Toggle strikethrough or arm it at a collapsed caret.
        RichToggleStrikethrough,
        /// Toggle inline code or arm it at a collapsed caret.
        RichToggleInlineCode,
        /// Request creation or editing of an inline link.
        RichEditLink,
        /// Cancel active composition or pending inline formatting.
        RichCancel,
        /// Ask the shell to reveal unsupported syntax in Split mode.
        RichEditInSplit,
    ]
);

/// Key context installed by the formal Rich Editor.
pub const KEY_CONTEXT: &str = "UmarkRichEditor";

/// Registers the Rich Editor key bindings during application setup.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-z", RichUndo, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-shift-z", RichRedo, Some(KEY_CONTEXT)),
        KeyBinding::new("left", RichMoveLeft, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-left", RichMoveLeftExtend, Some(KEY_CONTEXT)),
        KeyBinding::new("right", RichMoveRight, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-right", RichMoveRightExtend, Some(KEY_CONTEXT)),
        KeyBinding::new("up", RichMoveUp, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-up", RichMoveUpExtend, Some(KEY_CONTEXT)),
        KeyBinding::new("down", RichMoveDown, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-down", RichMoveDownExtend, Some(KEY_CONTEXT)),
        KeyBinding::new("backspace", RichBackspace, Some(KEY_CONTEXT)),
        KeyBinding::new("delete", RichDeleteForward, Some(KEY_CONTEXT)),
        KeyBinding::new("enter", RichInsertNewline, Some(KEY_CONTEXT)),
        KeyBinding::new("tab", RichIndent, Some(KEY_CONTEXT)),
        KeyBinding::new("shift-tab", RichOutdent, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-a", RichSelectAll, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-c", RichCopy, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-x", RichCut, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-v", RichPaste, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-b", RichToggleBold, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-i", RichToggleItalic, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-k", RichEditLink, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", RichCancel, Some(KEY_CONTEXT)),
        KeyBinding::new("cmd-alt-enter", RichEditInSplit, Some(KEY_CONTEXT)),
    ]);
}
