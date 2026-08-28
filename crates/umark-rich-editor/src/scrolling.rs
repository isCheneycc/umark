//! Deterministic axis arbitration for Rich Editor wheel and trackpad input.

use core::fmt;

/// Horizontal motion must exceed vertical motion by this ratio before it can
/// claim a non-Shift gesture.
pub const RICH_SCROLL_AXIS_DOMINANCE_RATIO: f32 = 1.25;

/// Axis intent before boundary and movement checks are applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RichScrollIntent {
    /// Scroll the complete Rich document vertically.
    Vertical,
    /// Scroll the hovered Code/Table block horizontally.
    Horizontal { delta: f32 },
    /// The gesture has no applicable axis.
    None,
}

/// Axis that actually consumed, or was selected to consume, one event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichScrollAxis {
    Vertical,
    Horizontal,
    None,
}

/// Semantic block under the pointer for bounded diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichScrollTargetKind {
    FencedCode,
    Table,
    Other,
    None,
}

/// Pure result of applying axis arbitration and both clamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichScrollPlan {
    pub chosen_axis: RichScrollAxis,
    pub horizontal_requested: f32,
    pub vertical_requested: f32,
}

/// Complete geometry required to resolve one event without editor state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichScrollInput {
    pub delta_x: f32,
    pub delta_y: f32,
    pub shift: bool,
    pub horizontal_current: f32,
    pub horizontal_maximum: f32,
    pub vertical_current: f32,
    pub vertical_maximum: f32,
}

/// Last bounded event trace retained by one Rich Editor.
///
/// This contains geometry and input deltas only, never Markdown text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichScrollDiagnostic {
    pub delta_x: f32,
    pub delta_y: f32,
    pub shift: bool,
    pub block_kind: RichScrollTargetKind,
    pub horizontal_maximum: f32,
    pub horizontal_current: f32,
    pub horizontal_requested: f32,
    pub chosen_axis: RichScrollAxis,
    pub vertical_before: f32,
    pub vertical_after: f32,
}

/// Invalid scroll geometry that must not enter state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RichScrollError {
    NonFiniteInput,
    NegativeBound,
    OffsetOutsideBound,
}

impl fmt::Display for RichScrollError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteInput => formatter.write_str("scroll input or geometry is non-finite"),
            Self::NegativeBound => formatter.write_str("scroll maximum is negative"),
            Self::OffsetOutsideBound => {
                formatter.write_str("scroll offset is outside its declared bound")
            }
        }
    }
}

impl std::error::Error for RichScrollError {}

/// Classifies wheel/trackpad input without reading editor state.
pub fn classify_scroll_intent(
    delta_x: f32,
    delta_y: f32,
    shift: bool,
    horizontal_scroll_available: bool,
) -> Result<RichScrollIntent, RichScrollError> {
    if !delta_x.is_finite() || !delta_y.is_finite() {
        return Err(RichScrollError::NonFiniteInput);
    }
    if shift {
        return Ok(if delta_y == 0.0 {
            RichScrollIntent::None
        } else {
            RichScrollIntent::Horizontal { delta: delta_y }
        });
    }
    if delta_x == 0.0 && delta_y == 0.0 {
        return Ok(RichScrollIntent::None);
    }
    if horizontal_scroll_available
        && delta_x != 0.0
        && delta_x.abs() >= delta_y.abs() * RICH_SCROLL_AXIS_DOMINANCE_RATIO
    {
        return Ok(RichScrollIntent::Horizontal { delta: delta_x });
    }
    Ok(if delta_y == 0.0 {
        RichScrollIntent::None
    } else {
        RichScrollIntent::Vertical
    })
}

/// Plans exactly one axis. A horizontal intent that cannot move falls through
/// to vertical only when the original event contains a vertical component.
pub fn plan_scroll_event(input: RichScrollInput) -> Result<RichScrollPlan, RichScrollError> {
    let RichScrollInput {
        delta_x,
        delta_y,
        shift,
        horizontal_current,
        horizontal_maximum,
        vertical_current,
        vertical_maximum,
    } = input;
    for value in [
        delta_x,
        delta_y,
        horizontal_current,
        horizontal_maximum,
        vertical_current,
        vertical_maximum,
    ] {
        if !value.is_finite() {
            return Err(RichScrollError::NonFiniteInput);
        }
    }
    if horizontal_maximum < 0.0 || vertical_maximum < 0.0 {
        return Err(RichScrollError::NegativeBound);
    }
    if !(0.0..=horizontal_maximum).contains(&horizontal_current)
        || !(0.0..=vertical_maximum).contains(&vertical_current)
    {
        return Err(RichScrollError::OffsetOutsideBound);
    }

    let intent = classify_scroll_intent(delta_x, delta_y, shift, horizontal_maximum > 0.0)?;
    let horizontal_requested = match intent {
        RichScrollIntent::Horizontal { delta } => {
            (horizontal_current - delta).clamp(0.0, horizontal_maximum)
        }
        RichScrollIntent::Vertical | RichScrollIntent::None => horizontal_current,
    };
    if matches!(intent, RichScrollIntent::Horizontal { .. })
        && horizontal_requested != horizontal_current
    {
        return Ok(RichScrollPlan {
            chosen_axis: RichScrollAxis::Horizontal,
            horizontal_requested,
            vertical_requested: vertical_current,
        });
    }

    let vertical_fallback = matches!(intent, RichScrollIntent::Vertical)
        || (matches!(intent, RichScrollIntent::Horizontal { .. }) && delta_y != 0.0);
    if vertical_fallback {
        return Ok(RichScrollPlan {
            chosen_axis: RichScrollAxis::Vertical,
            horizontal_requested: horizontal_current,
            vertical_requested: (vertical_current - delta_y).clamp(0.0, vertical_maximum),
        });
    }
    Ok(RichScrollPlan {
        chosen_axis: RichScrollAxis::None,
        horizontal_requested: horizontal_current,
        vertical_requested: vertical_current,
    })
}
