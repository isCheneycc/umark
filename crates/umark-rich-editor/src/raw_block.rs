//! Inert, bounded fallback descriptors for non-editable Rich blocks.

use umark_document::SourceSpan;

use crate::input_rules::{BlockEditDecision, BlockPlanIssue, requires_split};

/// Maximum raw-source excerpt retained by a Rich fallback view.
pub const MAX_RAW_EXCERPT_BYTES: usize = 4 * 1024;

/// Structural reason that source is displayed as a non-caret fallback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichFallbackKind {
    /// GFM table rendered as a structured, read-only block.
    Table,
    /// Raw HTML displayed escaped and never executed.
    Html,
    /// Front matter hidden or collapsed as inert metadata.
    FrontMatter,
    /// Mermaid code left inert in the first Rich implementation.
    Mermaid,
    /// PlantUML code left inert in the first Rich implementation.
    PlantUml,
    /// Other unsupported extension syntax.
    UnsupportedExtension,
    /// Parser fallback whose structure cannot be represented losslessly.
    ParseFallback,
    /// Semantic image placeholder; resource loading remains outside this module.
    Image,
}

impl RichFallbackKind {
    /// Stable, user-readable fallback label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Table => "Table — edit in Split",
            Self::Html => "HTML source — inert",
            Self::FrontMatter => "Front matter",
            Self::Mermaid => "Mermaid — edit in Split",
            Self::PlantUml => "PlantUML — edit in Split",
            Self::UnsupportedExtension => "Unsupported Markdown extension",
            Self::ParseFallback => "Markdown source fallback",
            Self::Image => "Image",
        }
    }

    /// Whether the default Rich presentation is collapsed metadata.
    #[must_use]
    pub const fn collapsed_by_default(self) -> bool {
        matches!(self, Self::FrontMatter)
    }
}

/// Bounded read-only presentation retaining exact source identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RichFallbackDescriptor {
    kind: RichFallbackKind,
    source_span: SourceSpan,
    excerpt: String,
    truncated: bool,
}

impl RichFallbackDescriptor {
    /// Fallback classification.
    #[must_use]
    pub const fn kind(&self) -> RichFallbackKind {
        self.kind
    }

    /// Exact complete source extent, even when the excerpt is truncated.
    #[must_use]
    pub const fn source_span(&self) -> SourceSpan {
        self.source_span
    }

    /// Bounded UTF-8 source excerpt for an inert presentation.
    #[must_use]
    pub fn excerpt(&self) -> &str {
        &self.excerpt
    }

    /// Whether source continues beyond the retained excerpt.
    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// Fallback blocks never admit a Rich text caret.
    #[must_use]
    pub const fn allows_caret(&self) -> bool {
        false
    }
}

/// Creates an inert descriptor without retaining an unbounded source copy.
///
/// # Errors
///
/// Returns a typed issue when the exact span length does not match the source
/// supplied by the accepted projection.
pub fn describe_raw_fallback(
    kind: RichFallbackKind,
    source_span: SourceSpan,
    source: &str,
) -> Result<RichFallbackDescriptor, BlockPlanIssue> {
    if source_span.len_bytes() != source.len() {
        return Err(BlockPlanIssue {
            operation: "raw fallback",
            reason: "source span does not match accepted fallback bytes",
            source_span: Some(source_span),
        });
    }
    let excerpt_end = bounded_char_boundary(source, MAX_RAW_EXCERPT_BYTES);
    let Some(excerpt) = source.get(..excerpt_end) else {
        return Err(BlockPlanIssue {
            operation: "raw fallback",
            reason: "bounded excerpt endpoint is not a UTF-8 boundary",
            source_span: Some(source_span),
        });
    };
    Ok(RichFallbackDescriptor {
        kind,
        source_span,
        excerpt: excerpt.to_owned(),
        truncated: excerpt_end < source.len(),
    })
}

/// Routes any source mutation of a raw/table/image fallback to Split.
#[must_use]
pub fn request_raw_fallback_edit(
    kind: RichFallbackKind,
    source_span: SourceSpan,
) -> BlockEditDecision {
    let reason = match kind {
        RichFallbackKind::Table => "table cells are read-only in the first Rich block editor",
        RichFallbackKind::Image => "image source editing is available in Split",
        RichFallbackKind::Html
        | RichFallbackKind::FrontMatter
        | RichFallbackKind::Mermaid
        | RichFallbackKind::PlantUml
        | RichFallbackKind::UnsupportedExtension
        | RichFallbackKind::ParseFallback => {
            "raw and unsupported source is inert and editable only in Split"
        }
    };
    requires_split("fallback block edit", reason, Some(source_span))
}

fn bounded_char_boundary(source: &str, maximum: usize) -> usize {
    let mut end = source.len().min(maximum);
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    end
}
