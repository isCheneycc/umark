//! Exact task-checkbox source planning.

use umark_document::{SourceSpan, Utf8Offset};

use crate::input_rules::{BlockEditDecision, apply_single_edit, requires_split};

/// Parser-proven task checkbox state and source spelling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskCheckboxState {
    /// Exact `[ ]` source.
    Unchecked,
    /// Exact `[x]` source.
    CheckedLowercase,
    /// Exact `[X]` source.
    CheckedUppercase,
}

impl TaskCheckboxState {
    /// Parses only the three supported exact source spellings.
    #[must_use]
    pub const fn from_source(source: &str) -> Option<Self> {
        match source.as_bytes() {
            b"[ ]" => Some(Self::Unchecked),
            b"[x]" => Some(Self::CheckedLowercase),
            b"[X]" => Some(Self::CheckedUppercase),
            _ => None,
        }
    }

    /// Returns whether this marker represents a checked task.
    #[must_use]
    pub const fn is_checked(self) -> bool {
        !matches!(self, Self::Unchecked)
    }
}

/// Plans one task checkbox click from the exact `TaskCheckbox` marker span.
///
/// Only the middle ASCII byte is replaced. An unchecked task becomes lowercase
/// `x`; either checked spelling becomes a space, without normalizing untouched
/// `[X]` source.
#[must_use]
pub fn plan_task_checkbox_toggle(
    marker_span: SourceSpan,
    marker_source: &str,
    read_only: bool,
    caret_after: Utf8Offset,
) -> BlockEditDecision {
    if read_only {
        return BlockEditDecision::NoOp;
    }
    let Some(state) = TaskCheckboxState::from_source(marker_source) else {
        return requires_split(
            "task checkbox toggle",
            "marker is not exact [ ], [x], or [X] source",
            Some(marker_span),
        );
    };
    if marker_span.len_bytes() != 3 {
        return requires_split(
            "task checkbox toggle",
            "TaskCheckbox marker span must cover exactly three ASCII bytes",
            Some(marker_span),
        );
    }
    if caret_after < marker_span.end() {
        return requires_split(
            "task checkbox toggle",
            "post-toggle caret must remain outside the atomic checkbox marker",
            Some(marker_span),
        );
    }
    let Some(middle) = marker_span.start().get().checked_add(1) else {
        return requires_split(
            "task checkbox toggle",
            "checkbox source coordinate overflowed",
            Some(marker_span),
        );
    };
    let Some(middle_end) = middle.checked_add(1) else {
        return requires_split(
            "task checkbox toggle",
            "checkbox source coordinate overflowed",
            Some(marker_span),
        );
    };
    let Ok(middle_span) = SourceSpan::try_new(Utf8Offset::new(middle), Utf8Offset::new(middle_end))
    else {
        return requires_split(
            "task checkbox toggle",
            "checkbox middle-byte span is invalid",
            Some(marker_span),
        );
    };
    let replacement = if state.is_checked() { " " } else { "x" };
    apply_single_edit(middle_span, replacement, caret_after)
}
