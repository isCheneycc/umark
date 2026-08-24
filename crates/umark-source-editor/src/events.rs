//! Events emitted by the formal Source Editor.
//!
//! Events carry identity and geometry-free facts only — never document text.

use umark_document::{DocumentRevision, Selection};

/// Observable Source Editor state changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceEditorEvent {
    /// The document revision changed because of an edit routed through this
    /// editor. External edits are observed on the shared
    /// `Entity<DocumentBuffer>` directly.
    DocumentChanged {
        /// Revision after the change.
        revision: DocumentRevision,
    },
    /// The interactive selection changed.
    SelectionChanged {
        /// The new selection.
        selection: Selection,
    },
    /// Focus entered or left the editor.
    FocusChanged {
        /// `true` when the editor gained focus.
        focused: bool,
    },
    /// Input-method composition began, updated, committed, cancelled, or was
    /// reported ambiguous.
    CompositionChanged,
    /// The selection moved outside the viewport; the container should scroll
    /// it into view.
    RequestRevealSelection,
    /// The vertical scroll position changed.
    ///
    /// The event deliberately carries no renderer geometry. Consumers that
    /// persist presentation state can read the current finite pixel value
    /// through `SourceEditor::vertical_scroll_offset`.
    ScrollPositionChanged,
}
