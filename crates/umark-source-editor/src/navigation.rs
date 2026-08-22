//! Keyboard navigation with macOS movement semantics.
//!
//! All movement operates on typed document offsets through the grapheme
//! engine and a visual-x provider. Reversed selections keep their anchor;
//! non-extending moves collapse to the corresponding edge. The caret can
//! never rest inside a grapheme cluster.

use gpui::Pixels;

use umark_document::{DocumentSnapshot, LineIndex, Selection, SourceSpan, TextAnchor, Utf8Offset};

use crate::grapheme::{BoundaryError, GraphemeEngine};

/// Where a movement action heads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MoveDirection {
    /// One grapheme left.
    Left,
    /// One grapheme right.
    Right,
    /// Start of the physical line's content.
    LineStart,
    /// End of the physical line's content.
    LineEnd,
    /// Document start.
    DocumentStart,
    /// Document end.
    DocumentEnd,
    /// One visual line up, preserving the desired x.
    Up,
    /// One visual line down, preserving the desired x.
    Down,
    /// One word left (Option+Left).
    WordLeft,
    /// One word right (Option+Right).
    WordRight,
}

/// Measures visual x positions so vertical navigation can preserve them.
///
/// The editor implements this over its painted frame; tests use synthetic
/// monospace geometry. All coordinates are window-relative pixels.
pub trait VisualXProvider {
    /// The x position of `offset` within its physical line, if laid out.
    fn x_for_offset(&self, line: LineIndex, offset: Utf8Offset) -> Option<Pixels>;
    /// The offset within `line` closest to the target x, clamped to the
    /// line's content.
    fn offset_for_x(&self, line: LineIndex, x: Pixels) -> Option<Utf8Offset>;
}

/// The result of one movement step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MovementOutcome {
    /// The selection after the move.
    pub selection: Selection,
    /// The desired visual x to remember for subsequent vertical moves.
    /// `None` clears the memory (horizontal moves).
    pub desired_x: Option<Pixels>,
}

/// Applies one movement to `selection`.
///
/// `extend` (Shift) grows the selection from the fixed anchor; otherwise the
/// selection collapses toward the movement edge first.
pub fn apply_movement(
    snapshot: &DocumentSnapshot,
    selection: Selection,
    direction: MoveDirection,
    extend: bool,
    desired_x: Option<Pixels>,
    provider: &dyn VisualXProvider,
) -> Result<MovementOutcome, BoundaryError> {
    let head = selection.head;
    let anchor = if extend { selection.anchor } else { head };

    // A non-extending horizontal move over a non-empty selection collapses to
    // the corresponding edge without crossing another cluster.
    if !extend && !selection.is_collapsed() {
        let ordered = selection.ordered_span();
        let edge = match direction {
            MoveDirection::Left | MoveDirection::WordLeft | MoveDirection::LineStart => {
                ordered.start()
            }
            MoveDirection::Right | MoveDirection::WordRight | MoveDirection::LineEnd => {
                ordered.end()
            }
            _ => ordered.end(),
        };
        return Ok(MovementOutcome {
            selection: Selection::new(TextAnchor::after(edge), TextAnchor::after(edge)),
            desired_x: None,
        });
    }

    let new_head = match direction {
        MoveDirection::Left => move_left(snapshot, head)?,
        MoveDirection::Right => move_right(snapshot, head)?,
        MoveDirection::LineStart => line_edge(snapshot, head, true)?,
        MoveDirection::LineEnd => line_edge(snapshot, head, false)?,
        MoveDirection::DocumentStart => Utf8Offset::new(0),
        MoveDirection::DocumentEnd => Utf8Offset::new(snapshot.len_bytes()),
        MoveDirection::Up | MoveDirection::Down => {
            return move_vertical(snapshot, head, direction, desired_x, provider);
        }
        MoveDirection::WordLeft => engine_of(snapshot).word_prev_boundary(head.offset)?,
        MoveDirection::WordRight => engine_of(snapshot).word_next_boundary(head.offset)?,
    };

    Ok(MovementOutcome {
        selection: Selection::new(anchor, TextAnchor::after(new_head)),
        desired_x: None,
    })
}

fn engine_of(snapshot: &DocumentSnapshot) -> GraphemeEngine<'_> {
    GraphemeEngine::new(snapshot)
}

fn move_left(snapshot: &DocumentSnapshot, head: TextAnchor) -> Result<Utf8Offset, BoundaryError> {
    let engine = engine_of(snapshot);
    let at_or_before = engine.boundary_at_or_before(head.offset)?;
    if at_or_before.get() < head.offset.get() {
        return Ok(at_or_before);
    }
    Ok(engine.prev_boundary(head.offset)?.unwrap_or(head.offset))
}

fn move_right(snapshot: &DocumentSnapshot, head: TextAnchor) -> Result<Utf8Offset, BoundaryError> {
    let engine = engine_of(snapshot);
    let at_or_after = engine.boundary_at_or_after(head.offset)?;
    if at_or_after.get() > head.offset.get() {
        return Ok(at_or_after);
    }
    Ok(engine.next_boundary(head.offset)?.unwrap_or(head.offset))
}

fn line_edge(
    snapshot: &DocumentSnapshot,
    head: TextAnchor,
    start: bool,
) -> Result<Utf8Offset, BoundaryError> {
    let line = snapshot
        .utf8_to_line(head.offset)
        .map_err(BoundaryError::from)?;
    let span = snapshot
        .line_content_span(line)
        .map_err(BoundaryError::from)?;
    if start {
        Ok(span.start())
    } else {
        Ok(span.end())
    }
}

fn move_vertical(
    snapshot: &DocumentSnapshot,
    head: TextAnchor,
    direction: MoveDirection,
    desired_x: Option<Pixels>,
    provider: &dyn VisualXProvider,
) -> Result<MovementOutcome, BoundaryError> {
    let total = snapshot.len_lines();
    let line = snapshot
        .utf8_to_line(head.offset)
        .map_err(BoundaryError::Document)?;
    let current_index = line.get();

    let target_index = match direction {
        MoveDirection::Up => current_index.checked_sub(1),
        MoveDirection::Down => {
            if current_index + 1 < total {
                Some(current_index + 1)
            } else {
                None
            }
        }
        _ => None,
    };

    let Some(target_index) = target_index else {
        // At the first/last line, clamp to the line's outer edge.
        let offset = if direction == MoveDirection::Up {
            Utf8Offset::new(0)
        } else {
            let last = LineIndex::new(total.saturating_sub(1));
            snapshot
                .line_content_span(last)
                .map(|span| span.end())
                .unwrap_or_else(|_| Utf8Offset::new(snapshot.len_bytes()))
        };
        return Ok(MovementOutcome {
            selection: Selection::new(TextAnchor::after(offset), TextAnchor::after(offset)),
            desired_x: None,
        });
    };

    // Preserve the desired x: measure it once from the current position.
    let target_line = LineIndex::new(target_index);
    let target_x = desired_x.or_else(|| provider.x_for_offset(line, head.offset));
    let new_offset = target_x.and_then(|x| provider.offset_for_x(target_line, x));
    let fallback = {
        let span: SourceSpan = snapshot
            .line_content_span(target_line)
            .map_err(BoundaryError::Document)?;
        if target_x.is_some() {
            // No measured column on the target line: clamp to its nearer edge.
            span.end()
        } else {
            span.start()
        }
    };
    let new_offset = new_offset.unwrap_or(fallback);

    Ok(MovementOutcome {
        selection: Selection::new(TextAnchor::after(new_offset), TextAnchor::after(new_offset)),
        desired_x: target_x,
    })
}
