//! Explicit viewport-reveal semantics for Rich Editor navigation.

use umark_document::TextAnchor;

/// Default logical-pixel safety margin retained around a revealed caret.
pub const DEFAULT_REVEAL_MARGIN: f32 = 16.0;

/// Intent attached to one source-anchored viewport request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RichRevealPolicy {
    /// Retain the source anchor's current viewport-relative vertical position.
    PreserveViewport,
    /// Move only far enough to place the caret inside the safe viewport.
    EnsureVisible {
        /// Logical-pixel inset from the viewport's top and bottom edges.
        margin: f32,
    },
    /// Intentionally align the owning block to the viewport top.
    AlignTop,
}

/// Last applied viewport-reveal decision for interaction diagnostics.
///
/// The record contains geometry and a canonical anchor only. It owns no text
/// and makes an otherwise subtle pointer-triggered scroll correction directly
/// observable in tests and runtime diagnostics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichViewportRevealDiagnostic {
    /// Product intent that selected the correction rule.
    pub policy: RichRevealPolicy,
    /// Canonical source anchor evaluated after final mounted reflow.
    pub source_anchor: TextAnchor,
    /// Scroll offset before applying the correction.
    pub current_scroll: f32,
    /// Finite correction calculated from final caret geometry.
    pub delta: f32,
    /// Clamped scroll offset requested by the policy.
    pub requested_scroll: f32,
    /// Maximum valid scroll offset for the final measured document.
    pub maximum_scroll: f32,
    /// Whether the policy changed the vertical scroll offset.
    pub changed: bool,
}

impl RichRevealPolicy {
    /// Standard policy for keyboard, IME, and ordinary selection changes.
    #[must_use]
    pub const fn ensure_visible() -> Self {
        Self::EnsureVisible {
            margin: DEFAULT_REVEAL_MARGIN,
        }
    }
}

/// One bounded correction consumed after final block measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PendingViewportAnchor {
    pub(crate) source_anchor: TextAnchor,
    pub(crate) viewport_y: Option<f32>,
    pub(crate) policy: RichRevealPolicy,
}

impl PendingViewportAnchor {
    #[must_use]
    pub(crate) const fn preserve(source_anchor: TextAnchor, viewport_y: f32) -> Self {
        Self {
            source_anchor,
            viewport_y: Some(viewport_y),
            policy: RichRevealPolicy::PreserveViewport,
        }
    }

    #[must_use]
    pub(crate) const fn ensure_visible(source_anchor: TextAnchor, margin: f32) -> Self {
        Self {
            source_anchor,
            viewport_y: None,
            policy: RichRevealPolicy::EnsureVisible { margin },
        }
    }
}

/// Returns the smallest scroll delta that places a caret in the safe viewport.
///
/// Positive values scroll the document down; negative values scroll it up.
/// Invalid or inverted geometry is rejected instead of silently normalized.
pub fn minimal_scroll_delta(
    caret_top: f32,
    caret_bottom: f32,
    viewport_top: f32,
    viewport_bottom: f32,
    margin: f32,
) -> Result<f32, &'static str> {
    if ![
        caret_top,
        caret_bottom,
        viewport_top,
        viewport_bottom,
        margin,
    ]
    .into_iter()
    .all(f32::is_finite)
    {
        return Err("reveal geometry must be finite");
    }
    if caret_bottom < caret_top || viewport_bottom < viewport_top || margin.is_sign_negative() {
        return Err("reveal geometry must be ordered and margin must be non-negative");
    }
    let safe_top = viewport_top + margin;
    let safe_bottom = viewport_bottom - margin;
    if safe_bottom < safe_top {
        return Err("reveal margin exceeds the viewport's safe height");
    }
    if caret_top < safe_top {
        Ok(caret_top - safe_top)
    } else if caret_bottom > safe_bottom {
        Ok(caret_bottom - safe_bottom)
    } else {
        Ok(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::minimal_scroll_delta;

    #[test]
    fn visible_caret_requires_no_scroll() {
        assert_eq!(minimal_scroll_delta(40.0, 60.0, 0.0, 100.0, 16.0), Ok(0.0));
    }

    #[test]
    fn caret_above_safe_area_scrolls_only_the_missing_distance() {
        assert_eq!(minimal_scroll_delta(4.0, 24.0, 0.0, 100.0, 16.0), Ok(-12.0));
    }

    #[test]
    fn caret_below_safe_area_scrolls_only_the_missing_distance() {
        assert_eq!(
            minimal_scroll_delta(82.0, 102.0, 0.0, 100.0, 16.0),
            Ok(18.0)
        );
    }

    #[test]
    fn invalid_geometry_is_rejected() {
        assert!(minimal_scroll_delta(0.0, 10.0, 0.0, 20.0, f32::NAN).is_err());
        assert!(minimal_scroll_delta(10.0, 0.0, 0.0, 20.0, 4.0).is_err());
        assert!(minimal_scroll_delta(0.0, 10.0, 0.0, 20.0, 11.0).is_err());
    }
}
