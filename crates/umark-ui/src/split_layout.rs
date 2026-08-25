//! Pure Edit/Preview/Split layout planning.
//!
//! The planner owns no GPUI entity and never rewrites a tab's requested mode.
//! A narrow window may temporarily present Source while retaining Split as the
//! requested mode, so widening the window restores the original ratio.

use crate::document_session::DocumentViewMode;

/// Default Source share for a new Split tab.
pub const DEFAULT_SPLIT_RATIO: f32 = 0.5;
/// Smallest persisted Source share.
pub const MIN_SPLIT_RATIO: f32 = 0.25;
/// Largest persisted Source share.
pub const MAX_SPLIT_RATIO: f32 = 0.75;
/// Minimum logical width retained for either Split pane.
pub const MIN_SPLIT_PANE_WIDTH: f32 = 240.0;
/// Width of the draggable separator between Source and Preview.
pub const SPLIT_DIVIDER_WIDTH: f32 = 1.0;

/// A finite, clamped Source share for Split layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitRatio(f32);

impl Default for SplitRatio {
    fn default() -> Self {
        Self(DEFAULT_SPLIT_RATIO)
    }
}

impl SplitRatio {
    /// Creates a ratio, replacing non-finite input with the default and
    /// clamping finite input into the product range.
    #[must_use]
    pub fn new(value: f32) -> Self {
        let value = if value.is_finite() {
            value
        } else {
            DEFAULT_SPLIT_RATIO
        };
        Self(value.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO))
    }

    /// Returns the normalized Source share.
    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }
}

/// Effective central presentation for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EffectiveDocumentLayout {
    /// Render only the existing Rich Edit entity.
    Edit,
    /// Render only the existing Source entity as a narrow Split fallback.
    Source,
    /// Render only the existing Preview entity.
    Preview,
    /// Render both existing entities using this frame-local Source share.
    Split {
        /// Source share after persisted and dynamic pane-minimum clamps.
        source_ratio: SplitRatio,
    },
}

/// Resolves a requested mode against the current center width.
///
/// Split falls back to the last focused pane when both panes cannot retain
/// their minimum width. The requested mode and persisted ratio are never
/// changed.
#[must_use]
pub fn resolve_document_layout(
    requested: DocumentViewMode,
    ratio: SplitRatio,
    center_width: f32,
    source_focused: bool,
) -> EffectiveDocumentLayout {
    match requested {
        DocumentViewMode::Edit => EffectiveDocumentLayout::Edit,
        DocumentViewMode::Preview => EffectiveDocumentLayout::Preview,
        DocumentViewMode::Split => {
            let center_width = if center_width.is_finite() {
                center_width.max(0.0)
            } else {
                0.0
            };
            let available = (center_width - SPLIT_DIVIDER_WIDTH).max(0.0);
            if available < MIN_SPLIT_PANE_WIDTH * 2.0 {
                return if source_focused {
                    EffectiveDocumentLayout::Source
                } else {
                    EffectiveDocumentLayout::Preview
                };
            }
            let dynamic_min = (MIN_SPLIT_PANE_WIDTH / available).max(MIN_SPLIT_RATIO);
            let dynamic_max = (1.0 - dynamic_min).min(MAX_SPLIT_RATIO);
            EffectiveDocumentLayout::Split {
                source_ratio: SplitRatio::new(ratio.get().clamp(dynamic_min, dynamic_max)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_defaults_and_clamps_finite_and_non_finite_input() {
        assert_eq!(SplitRatio::default().get(), 0.5);
        assert_eq!(SplitRatio::new(0.1).get(), 0.25);
        assert_eq!(SplitRatio::new(0.9).get(), 0.75);
        assert_eq!(SplitRatio::new(f32::NAN).get(), 0.5);
    }

    #[test]
    fn narrow_fallback_does_not_change_requested_split_or_ratio() {
        let ratio = SplitRatio::new(0.7);
        assert_eq!(
            resolve_document_layout(DocumentViewMode::Split, ratio, 420.0, true),
            EffectiveDocumentLayout::Source
        );
        assert_eq!(
            resolve_document_layout(DocumentViewMode::Split, ratio, 420.0, false),
            EffectiveDocumentLayout::Preview
        );
        assert_eq!(ratio.get(), 0.7);
        assert!(matches!(
            resolve_document_layout(DocumentViewMode::Split, ratio, 900.0, false),
            EffectiveDocumentLayout::Split { source_ratio }
                if source_ratio == ratio
        ));
    }

    #[test]
    fn dynamic_minimum_keeps_both_panes_usable() {
        let layout =
            resolve_document_layout(DocumentViewMode::Split, SplitRatio::new(0.25), 601.0, true);
        assert!(matches!(
            layout,
            EffectiveDocumentLayout::Split { source_ratio }
                if (source_ratio.get() - 0.4).abs() < f32::EPSILON
        ));
    }

    #[test]
    fn single_surface_modes_ignore_split_geometry() {
        assert_eq!(
            resolve_document_layout(
                DocumentViewMode::Edit,
                SplitRatio::default(),
                f32::NAN,
                false,
            ),
            EffectiveDocumentLayout::Edit
        );
        assert_eq!(
            resolve_document_layout(DocumentViewMode::Preview, SplitRatio::default(), 0.0, true,),
            EffectiveDocumentLayout::Preview
        );
    }
}
