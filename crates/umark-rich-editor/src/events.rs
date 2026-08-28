//! Typed Rich Editor events.
//!
//! Events contain identities, revisions, source geometry, and only explicitly
//! bounded UI fields such as one simple-link destination. They never contain
//! a complete document, Rope, parse tree, or renderer object.

use umark_document::{DocumentRevision, Selection, SourceSpan};

/// Observable changes emitted by the Rich Editor integration boundary.
#[derive(Clone, Debug, PartialEq)]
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
    /// Collapsed-caret inline formatting was armed, activated, changed, or
    /// cleared without exposing source text.
    PendingInlineFormatChanged {
        /// Complete renderer-neutral pending state, or `None` when cleared.
        state: Option<crate::pending_format::PendingInlineFormat>,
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
    /// The shell should present a URL editor for a new or exact existing link.
    RequestLinkEdit {
        /// Canonical source selection retained while the popover is open.
        selection: Selection,
        /// Exact existing simple-link descriptor, or `None` for creation.
        existing: Option<crate::link::LinkEditDescriptor>,
    },
    /// A source-mapped image placeholder needs bytes from the integration
    /// layer's already-bounded local-resource lane.
    ImageResourceRequested {
        /// Exact revision/node/span/generation identity for the bounded job.
        ticket: crate::image_resource::ImageResourceTicket,
    },
    /// The container should apply one explicit selection reveal policy.
    RequestRevealSelection {
        /// Preserve, minimally reveal, or intentionally align the selection.
        policy: crate::viewport_reveal::RichRevealPolicy,
    },
    /// The renderer-neutral, source-anchored vertical scroll position changed.
    ///
    /// The event carries no GPUI geometry. Persistence callers capture the
    /// current value through `RichEditor::capture_scroll_position`.
    ScrollPositionChanged,
}
