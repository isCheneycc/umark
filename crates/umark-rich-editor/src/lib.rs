#![forbid(unsafe_code)]
#![doc = "Source-driven rich Markdown editing over one shared document entity."]

/// Rich Editor actions and key bindings.
pub mod actions;
pub(crate) mod block_context;
pub mod block_view;
pub mod blockquote;
pub mod clipboard;
pub mod code_block;
pub mod cursor;
pub mod editor;
pub mod editor_state;
/// Typed editor events emitted to the integration layer.
pub mod events;
/// State, patch metadata, and unit resolution for focused syntax editing.
pub mod focused_syntax;
pub mod formatting;
pub mod heading;
pub mod hit_test;
/// Bounded renderer-owned image resource state without filesystem access.
pub mod image_resource;
pub mod ime;
pub mod inline_code;
pub mod input;
/// GPUI platform-text input bridge.
pub mod input_handler;
pub mod input_rules;
pub mod keymap;
pub mod link;
pub mod list;
pub mod paragraph;
pub mod pending_format;
/// Renderer-neutral structured-block paint planning.
pub mod presentation;
/// Window-space geometry for structured presentation plans.
pub mod presentation_geometry;
/// Source-aware visual projection.
pub mod projection;
/// Exact mappings between visual and source positions.
pub mod projection_map;
pub mod raw_block;
/// Accepted-parse and optimistic projection reconciliation.
pub mod reconciliation;
/// Deterministic Code/Table versus document scroll-axis arbitration.
pub mod scrolling;
pub mod selection;
/// Caret and selection geometry over shaped visual blocks.
pub mod selection_geometry;
/// Typed, bounded semantic regions for structured Markdown presentation.
pub mod semantic_projection;
pub mod task_list;
pub mod thematic_break;
/// GPUI theme adapter for semantic Rich Editor tokens.
pub mod theme;
/// Source-anchored viewport preservation and explicit reveal policies.
pub mod viewport_reveal;
pub mod virtualization;
/// Typed prefix index for the platform-visible document.
pub mod visual_text_index;

pub use editor::{RichEditor, RichEditorError, RichScrollPosition};
pub use events::RichEditorEvent;
pub use focused_syntax::{
    FocusedSyntaxActivation, FocusedSyntaxError, FocusedSyntaxHitTarget, FocusedSyntaxPatch,
    FocusedSyntaxRegion, FocusedSyntaxSegment, FocusedSyntaxUnit, FocusedSyntaxUnitKind,
    RichBlockDisplayMode, SyntaxMarkerSegment, focused_syntax_activation_at_head,
    focused_syntax_activation_at_source, focused_syntax_unit_at_head,
    focused_syntax_unit_at_source,
};
pub use formatting::{
    FormattingCommand, FormattingDecision, FormattingPlan, FormattingPlanner,
    InlineProjectionPatch, PendingCompositionPreparation, PendingCompositionTemplate,
    PendingFormatInputKind, apply_inline_projection_patch,
};
pub use image_resource::{
    ImageCompletionDisposition, ImageHandleLookupError, ImagePruneReport, ImageRequestPreparation,
    ImageResourceError, ImageResourceLimits, ImageResourceTicket, ImageResourceUsage,
    RichImageResourceStore,
};
pub use input_rules::{BlockEditDecision, BlockEditPlan, BlockPlanIssue};
pub use link::LinkEditDescriptor;
pub use pending_format::{
    PendingInlineFormat, PendingInlineFormatKind, PendingInlineFormatPhase, PendingInlineFormatSet,
};
pub use presentation::{
    CodeBlockPresentation, CodeLanguageBadgePresentation, ImagePresentation,
    ImagePresentationRequest, ImagePresentationResult, ImagePresentationState,
    ImageResourceGeneration, LoadedImageMetadata, PresentationError, PresentationRect,
    PresentationScalar, PresentationTextRole, QuoteBarPresentation, RawCardPresentation,
    RichPaletteToken, RichPresentationMetrics, RichPresentationPrimitive,
    RichStructuredPresentationPlan, TableCellPresentation, TablePresentation,
    TaskControlPresentation, ThematicBreakPresentation, plan_structured_presentation,
};
pub use projection::{RichBlockKind, RichBlockProjection, RichProjection};
pub use projection_map::{VisualSegment, VisualSegmentKind, VisualSourceMap};
pub use scrolling::{
    RICH_SCROLL_AXIS_DOMINANCE_RATIO, RichScrollAxis, RichScrollDiagnostic, RichScrollError,
    RichScrollInput, RichScrollIntent, RichScrollPlan, RichScrollTargetKind,
    classify_scroll_intent, plan_scroll_event,
};
pub use semantic_projection::{
    BoundedText, CodeSemanticDescriptor, ImageResourceKind, ImageSemanticDescriptor,
    RawSemanticDescriptor, RichSemanticRegion, RichSemanticRegionKind, TableCellSemanticDescriptor,
};
pub use viewport_reveal::{RichRevealPolicy, RichViewportRevealDiagnostic, minimal_scroll_delta};
pub use visual_text_index::{
    VisualDocumentIndex, VisualRange, VisualUtf8Offset, VisualUtf16Offset,
};

#[cfg(test)]
mod projection_tests;

#[cfg(test)]
mod input_tests;

#[cfg(test)]
mod formatting_tests;

#[cfg(test)]
mod block_tests;

#[cfg(test)]
mod presentation_tests;

#[cfg(test)]
mod image_resource_tests;

#[cfg(test)]
mod presentation_geometry_tests;

#[cfg(test)]
mod focused_syntax_tests;

#[cfg(test)]
mod scrolling_tests;
