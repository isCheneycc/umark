//! Shared horizontal geometry for the Source Editor viewport.
//!
//! Every text-bearing interaction consumes this model. Keeping the gutter,
//! divider, text clip, inset, and horizontal scroll in one calculation avoids
//! paint, hit-testing, and IME geometry drifting apart.

use gpui::{Bounds, Pixels, point, px, size};

use crate::selection_geometry::TEXT_INSET_X;

/// Width of the visual divider between the gutter and source text.
pub const GUTTER_DIVIDER_WIDTH: Pixels = px(1.0);

/// Complete Source Editor viewport geometry in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceViewportGeometry {
    /// Bounds assigned to the complete custom editor element.
    pub element_bounds: Bounds<Pixels>,
    /// Clip and paint bounds for the line-number gutter.
    pub gutter_bounds: Bounds<Pixels>,
    /// Bounds for the one-pixel gutter divider.
    pub gutter_divider_bounds: Bounds<Pixels>,
    /// Clip bounds available to source text and text decorations.
    pub text_bounds: Bounds<Pixels>,
    /// Base x used by laid-out lines, before [`TEXT_INSET_X`].
    pub text_origin_x: Pixels,
}

impl SourceViewportGeometry {
    /// Computes non-overlapping gutter, divider, and text regions.
    #[must_use]
    pub fn new(
        element_bounds: Bounds<Pixels>,
        requested_gutter_width: Pixels,
        horizontal_scroll: Pixels,
    ) -> Self {
        let element_width = finite_non_negative(element_bounds.size.width);
        let gutter_width = finite_non_negative(requested_gutter_width).min(element_width);
        let remaining_after_gutter = (element_width - gutter_width).max(Pixels::ZERO);
        let divider_width = GUTTER_DIVIDER_WIDTH.min(remaining_after_gutter);
        let text_width = (remaining_after_gutter - divider_width).max(Pixels::ZERO);
        let gutter_bounds = Bounds::new(
            element_bounds.origin,
            size(gutter_width, element_bounds.size.height),
        );
        let gutter_divider_bounds = Bounds::new(
            point(element_bounds.left() + gutter_width, element_bounds.top()),
            size(divider_width, element_bounds.size.height),
        );
        let text_bounds = Bounds::new(
            point(
                element_bounds.left() + gutter_width + divider_width,
                element_bounds.top(),
            ),
            size(text_width, element_bounds.size.height),
        );
        let horizontal_scroll = finite_non_negative(horizontal_scroll);
        Self {
            element_bounds,
            gutter_bounds,
            gutter_divider_bounds,
            text_bounds,
            text_origin_x: text_bounds.left() - horizontal_scroll,
        }
    }

    /// Width available to shaped no-wrap text after both text insets.
    #[must_use]
    pub fn available_text_width(self) -> Pixels {
        (self.text_bounds.size.width - TEXT_INSET_X * 2.0).max(Pixels::ZERO)
    }

    /// Recomputes the text origin for an already partitioned viewport.
    #[must_use]
    pub fn with_horizontal_scroll(self, horizontal_scroll: Pixels) -> Self {
        Self {
            text_origin_x: self.text_bounds.left() - finite_non_negative(horizontal_scroll),
            ..self
        }
    }
}

fn finite_non_negative(value: Pixels) -> Pixels {
    let value = f32::from(value);
    if value.is_finite() {
        px(value.max(0.0))
    } else {
        Pixels::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gutter_divider_and_text_are_disjoint() {
        let geometry = SourceViewportGeometry::new(
            Bounds::new(point(px(10.0), px(20.0)), size(px(300.0), px(200.0))),
            px(44.0),
            px(12.0),
        );
        assert_eq!(
            geometry.gutter_bounds.right(),
            geometry.gutter_divider_bounds.left()
        );
        assert_eq!(
            geometry.gutter_divider_bounds.right(),
            geometry.text_bounds.left()
        );
        assert_eq!(
            geometry.text_bounds.right(),
            geometry.element_bounds.right()
        );
        assert_eq!(
            geometry.text_origin_x,
            geometry.text_bounds.left() - px(12.0)
        );
        assert_eq!(geometry.available_text_width(), px(231.0));
    }

    #[test]
    fn narrow_viewport_fails_closed_without_negative_bounds() {
        let geometry = SourceViewportGeometry::new(
            Bounds::new(point(px(0.0), px(0.0)), size(px(20.0), px(100.0))),
            px(44.0),
            px(30.0),
        );
        assert_eq!(geometry.gutter_bounds.size.width, px(20.0));
        assert_eq!(geometry.gutter_divider_bounds.size.width, Pixels::ZERO);
        assert_eq!(geometry.text_bounds.size.width, Pixels::ZERO);
        assert_eq!(geometry.available_text_width(), Pixels::ZERO);
    }
}
