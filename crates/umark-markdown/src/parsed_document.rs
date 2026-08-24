//! Completely owned result of parsing one committed document snapshot.

use std::sync::Arc;

use umark_document::{DocumentRevision, SourceSpan};
use umark_render_model::{RenderDocument, RenderNodeId};

use crate::block_tree::BlockTree;
use crate::marker_map::MarkerMap;
use crate::outline::Outline;
use crate::source_map::SourceMap;

/// Diagnostic severity for a parse that can still return a safe owned result.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum MarkdownDiagnosticSeverity {
    /// Informational note with no loss of structure.
    Info,
    /// Recoverable loss of editability or unsupported syntax.
    Warning,
    /// A local invariant failed and the affected node was conservatively degraded.
    Error,
}

/// Stable machine-readable diagnostic category.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum MarkdownDiagnosticCode {
    /// Parser source coordinates were missing or invalid.
    InvalidSourcePosition,
    /// A source coordinate was not an exact UTF-8 boundary.
    SourceBoundaryMismatch,
    /// A child source span was not wholly inside its parent.
    ChildOutsideParent,
    /// A required structural marker could not be located exactly.
    MarkerNotFound,
    /// Multiple possible structural markers prevented a safe choice.
    AmbiguousMarker,
    /// Syntax is outside Umark's supported Markdown subset.
    UnsupportedSyntax,
    /// Source was preserved as raw fallback rather than rewritten structurally.
    RawFallback,
    /// Snapshot-local node identity allocation was exhausted.
    NodeIdExhausted,
    /// A parser adapter invariant failed.
    InternalInvariant,
}

impl MarkdownDiagnosticCode {
    /// Returns the stable lowercase diagnostic code used in logs and tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidSourcePosition => "invalid-source-position",
            Self::SourceBoundaryMismatch => "source-boundary-mismatch",
            Self::ChildOutsideParent => "child-outside-parent",
            Self::MarkerNotFound => "marker-not-found",
            Self::AmbiguousMarker => "ambiguous-marker",
            Self::UnsupportedSyntax => "unsupported-syntax",
            Self::RawFallback => "raw-fallback",
            Self::NodeIdExhausted => "node-id-exhausted",
            Self::InternalInvariant => "internal-invariant",
        }
    }
}

/// One owned, observable parser diagnostic.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MarkdownDiagnostic {
    /// Severity used by callers for presentation and telemetry.
    pub severity: MarkdownDiagnosticSeverity,
    /// Stable machine-readable category.
    pub code: MarkdownDiagnosticCode,
    /// Human-readable context without parser-internal lifetimes.
    pub message: String,
    /// Relevant exact source extent when one is known safely.
    pub span: Option<SourceSpan>,
    /// Relevant snapshot-local node when one was allocated.
    pub node_id: Option<RenderNodeId>,
}

impl MarkdownDiagnostic {
    /// Creates a diagnostic with optional typed source and node context.
    #[must_use]
    pub fn new(
        severity: MarkdownDiagnosticSeverity,
        code: MarkdownDiagnosticCode,
        message: impl Into<String>,
        span: Option<SourceSpan>,
        node_id: Option<RenderNodeId>,
    ) -> Self {
        Self {
            severity,
            code,
            message: message.into(),
            span,
            node_id,
        }
    }
}

/// Fully owned semantic and source-aware representation of one snapshot.
///
/// This type contains no Comrak arena, parser node, Ropey value, or borrowed
/// source string and is therefore safe to retain across worker-thread boundaries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedDocument {
    /// Revision of the committed snapshot supplied to the parser.
    pub revision: DocumentRevision,
    /// Shared renderer-neutral semantic document.
    ///
    /// The parser allocates this immutable tree once. Preview, workspace, and
    /// other downstream consumers clone only this `Arc`, never the full render
    /// tree.
    pub render_document: Arc<RenderDocument>,
    /// Source-aware block and inline tree.
    pub block_tree: BlockTree,
    /// Mapping from shared node identities to typed source spans.
    pub source_map: SourceMap,
    /// Exact structural marker spans.
    pub marker_map: MarkerMap,
    /// Hierarchical heading outline.
    pub outline: Outline,
    /// Recoverable degradation and unsupported-syntax diagnostics.
    pub diagnostics: Vec<MarkdownDiagnostic>,
}

#[cfg(test)]
mod tests {
    use super::{MarkdownDiagnostic, ParsedDocument};

    fn assert_send_sync_static<T: Send + Sync + 'static>() {}

    #[test]
    fn parsed_result_and_diagnostics_cross_thread_boundaries() {
        assert_send_sync_static::<ParsedDocument>();
        assert_send_sync_static::<MarkdownDiagnostic>();
    }
}
