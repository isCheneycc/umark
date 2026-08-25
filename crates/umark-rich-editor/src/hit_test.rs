//! Exact pointer hit testing through shaped visual geometry and projection.

use gpui::{Pixels, Point};
use umark_document::{AnchorBias, DocumentBuffer, TextAnchor};

use crate::editor_state::LaidOutRichBlock;
use crate::projection::{ProjectionError, RichProjection};

/// Hit-test failure. Missing mounted geometry is distinct from an invalid
/// visual/source mapping so callers can request layout without hiding errors.
#[derive(Debug)]
pub enum HitTestError {
    /// No mounted shaped block covered the point.
    GeometryUnavailable,
    /// Projection rejected an atomic/hidden or stale position.
    Projection(ProjectionError),
}

impl core::fmt::Display for HitTestError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::GeometryUnavailable => {
                formatter.write_str("rich-editor hit-test geometry unavailable")
            }
            Self::Projection(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for HitTestError {}

impl From<ProjectionError> for HitTestError {
    fn from(error: ProjectionError) -> Self {
        Self::Projection(error)
    }
}

/// Resolves a window-space point into a canonical source anchor.
pub fn source_anchor_for_point(
    document: &DocumentBuffer,
    projection: &RichProjection,
    layouts: &[LaidOutRichBlock],
    point: Point<Pixels>,
    bias: AnchorBias,
) -> Result<TextAnchor, HitTestError> {
    let visual = crate::selection_geometry::visual_utf16_for_point(layouts, point)
        .ok_or(HitTestError::GeometryUnavailable)?;
    Ok(projection.visual_utf16_to_source_anchor(document, visual, bias)?)
}
