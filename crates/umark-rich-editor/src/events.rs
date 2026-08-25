//! Typed Rich Editor events.
//!
//! Events contain identities, revisions, and source geometry only. They
//! deliberately never contain document text or renderer objects.

use umark_document::{DocumentRevision, Selection, SourceSpan};

/// Observable changes emitted by the Rich Editor integration boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichEditorEvent {
    /// Committed source bytes changed through the editor.
    DocumentChanged {
        /// Revision after the committed transaction.
        revision: DocumentRevision,
    },
    /// The canonical source selection changed.
    SelectionChanged {
        /// Directional source selection, including anchor bias.
        selection: Selection,
    },
    /// Focus entered or left the editor.
    FocusChanged {
        /// Whether the editor is focused.
        focused: bool,
    },
    /// Input-method composition changed without publishing transient text to
    /// parsing or autosave.
    CompositionChanged {
        /// Current transient document revision.
        revision: DocumentRevision,
        /// Whether marked text remains active.
        active: bool,
    },
    /// A newly accepted immutable parse rebuilt the projection.
    ProjectionChanged {
        /// Revision represented by the accepted projection.
        revision: DocumentRevision,
    },
    /// A committed edit requires a background parse before structure-sensitive
    /// editing resumes.
    RequestReparse {
        /// Committed document revision to parse.
        revision: DocumentRevision,
    },
    /// Unsupported syntax should be edited in the product's Split mode.
    RequestEditInSplit {
        /// Exact source span to reveal after switching modes.
        source_span: SourceSpan,
    },
    /// The container should scroll the selection into view.
    RequestRevealSelection,
}
