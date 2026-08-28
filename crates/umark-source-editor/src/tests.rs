//! Step 6B acceptance tests: document-backed editing, composition rules,
//! viewport planning, and production-path hygiene.

//! Step 6B acceptance tests:

/// Unwraps a result, panicking with context (test-only helper; workspace
/// lints deny `expect`/`unwrap` everywhere).
fn must<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{context}: {error}"),
    }
}

/// Unwraps an option, panicking with context.
fn some<T>(option: Option<T>, context: &str) -> T {
    match option {
        Some(value) => value,
        None => panic!("{context}"),
    }
}

use std::ops::Range;

use gpui::{point, px};

use umark_document::{
    AnchorBias, CompositionUnmarkOutcome, DocumentBuffer, DocumentRevision, DocumentSnapshot,
    Selection, SourceSpan, TextAnchor, TextEdit, TransactionError, Utf8Offset,
};

use crate::buffer_bridge::{
    self, BridgeError, MarkedFlow, apply_committed_replacement, apply_marked_update,
    commit_active_composition, redo, undo, utf16_range_to_span,
};
use crate::editing;
use crate::grapheme::GraphemeEngine;
use crate::layout::{OVERSCAN_LINES, clamp_scroll, plan_visible_lines};
use crate::navigation::{self, MoveDirection, VisualXProvider};
use crate::selection_geometry::hit_test;

// -- Step 6C helpers --------------------------------------------------------

struct FailingWriter {
    error: String,
}

impl crate::clipboard::ClipboardWrite for FailingWriter {
    fn write_plain_text(&self, _: String) -> Result<(), String> {
        Err(self.error.clone())
    }
}

struct RecordingWriter {
    written: std::cell::RefCell<Vec<String>>,
    fail_after: std::cell::Cell<Option<usize>>,
}

impl crate::clipboard::ClipboardWrite for RecordingWriter {
    fn write_plain_text(&self, text: String) -> Result<(), String> {
        if let Some(limit) = self.fail_after.get()
            && self.written.borrow().len() >= limit
        {
            return Err(String::from("simulated clipboard failure"));
        }
        self.written.borrow_mut().push(text);
        Ok(())
    }
}

struct MemoryReader {
    content: Option<String>,
}

impl crate::clipboard::ClipboardRead for MemoryReader {
    fn read_plain_text(&self) -> Option<String> {
        self.content.clone()
    }
}

/// Synthetic monospace geometry: every UTF-8 byte renders 10 px wide.
struct MonoProvider {
    snapshot_lines: Vec<(usize, usize)>,
}

impl VisualXProvider for MonoProvider {
    fn x_for_offset(
        &self,
        line: umark_document::LineIndex,
        offset: Utf8Offset,
    ) -> Option<gpui::Pixels> {
        let (start, _end) = *self.snapshot_lines.get(line.get())?;
        Some(px(10.0 * (offset.get().saturating_sub(start)) as f32))
    }

    fn offset_for_x(&self, line: umark_document::LineIndex, x: gpui::Pixels) -> Option<Utf8Offset> {
        let (start, end) = *self.snapshot_lines.get(line.get())?;
        let local = ((f32::from(x) / 10.0).round() as usize).min(end - start);
        Some(Utf8Offset::new(start + local))
    }
}

fn mono_provider(buffer: &DocumentBuffer) -> MonoProvider {
    let mut lines = Vec::new();
    for index in 0..buffer.len_lines() {
        let span = must(
            buffer.line_content_span(umark_document::LineIndex::new(index)),
            "line",
        );
        lines.push((span.start().get(), span.end().get()));
    }
    MonoProvider {
        snapshot_lines: lines,
    }
}

fn collapsed(offset: usize) -> Selection {
    Selection::collapsed_at(Utf8Offset::new(offset), AnchorBias::After)
}

#[test]
fn source_scroll_restore_is_finite_clamped_layout_safe_and_observable() {
    assert!(crate::editor::normalize_restored_vertical_scroll_offset(f32::NAN).is_none());
    assert!(crate::editor::normalize_restored_vertical_scroll_offset(f32::INFINITY).is_none());
    assert_eq!(
        crate::editor::normalize_restored_vertical_scroll_offset(-50.0),
        Some(px(0.0))
    );
    assert_eq!(
        crate::editor::normalize_restored_vertical_scroll_offset(125.5),
        Some(px(125.5))
    );
    assert!(crate::editor::normalize_restored_horizontal_scroll_offset(f32::NAN).is_none());
    assert_eq!(
        crate::editor::normalize_restored_horizontal_scroll_offset(-20.0),
        Some(px(0.0))
    );
    assert_eq!(
        crate::editor::normalize_restored_horizontal_scroll_offset(88.25),
        Some(px(88.25))
    );

    let editor = read_source("editor.rs");
    let restore = source_section(
        &editor,
        "pub fn restore_vertical_scroll_offset",
        "    /// Moves focus into the editor.",
    );
    assert!(restore.contains("normalize_restored_vertical_scroll_offset"));
    assert!(restore.contains("crate::layout::clamp_scroll"));
    assert!(restore.contains("set_vertical_scroll_offset"));
    let setter = source_section(
        &editor,
        "fn set_vertical_scroll_offset",
        "    /// Scrolls the selection into the visible viewport.",
    );
    assert!(setter.contains("SourceEditorEvent::ScrollPositionChanged"));
    let horizontal_restore = source_section(
        &editor,
        "pub fn restore_horizontal_scroll_offset",
        "    /// Moves focus into the editor.",
    );
    assert!(horizontal_restore.contains("normalize_restored_horizontal_scroll_offset"));
    assert!(horizontal_restore.contains("set_horizontal_scroll_offset"));
    let horizontal_setter = source_section(
        &editor,
        "fn set_horizontal_scroll_offset",
        "    pub(crate) fn reclamp_horizontal_scroll",
    );
    assert!(horizontal_setter.contains("SourceEditorEvent::ScrollPositionChanged"));
    let wheel = source_section(
        &editor,
        "fn scroll_horizontally_by",
        "    pub(crate) fn on_undo_action",
    );
    assert!(wheel.contains("set_horizontal_scroll_offset"));

    let element = read_source("element.rs");
    let prepaint = source_section(&element, "fn prepaint", "    fn paint(");
    assert!(prepaint.contains("reclamp_vertical_scroll_to_viewport"));
    assert!(prepaint.contains("reclamp_horizontal_scroll"));
    assert!(prepaint.contains("bounds.size.height"));
}

fn snapshot(buffer: &DocumentBuffer) -> DocumentSnapshot {
    match buffer.committed_snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => panic!("test buffer must produce a committed snapshot: {error}"),
    }
}

// ---------------------------------------------------------------------------
// Ordinary committed input
// ---------------------------------------------------------------------------

#[test]
fn ascii_insertion_goes_through_one_transaction_and_undo() {
    let mut buffer = DocumentBuffer::from_text("");
    let outcome = must(
        apply_committed_replacement(&mut buffer, collapsed(0), None, "hello"),
        "ascii insert",
    );
    assert_eq!(buffer.materialize_text(), "hello");
    assert_eq!(outcome.revision_after.get(), 1);
    assert!(outcome.committed_to_history);
    assert!(buffer.can_undo());
}

#[test]
fn chinese_insertion_preserves_utf16_lengths() {
    let mut buffer = DocumentBuffer::from_text("");
    must(
        apply_committed_replacement(&mut buffer, collapsed(0), None, "中文输入"),
        "insert",
    );
    assert_eq!(buffer.materialize_text(), "中文输入");
    assert_eq!(buffer.len_utf16(), 4);
    let range = must(utf16_range_to_span(&buffer, &(0..2)), "first two chars");
    assert_eq!(range.start().get(), 0);
    assert_eq!(range.end().get(), 6);
}

#[test]
fn emoji_insertion_keeps_supplementary_pairs_addressable() {
    let mut buffer = DocumentBuffer::from_text("a");
    must(
        apply_committed_replacement(&mut buffer, collapsed(1), None, "😀🇨🇳"),
        "insert",
    );
    assert_eq!(buffer.materialize_text(), "a😀🇨🇳");
    // a(1 byte + 1 unit), 😀(4 bytes + 2 units), flag (8 bytes + 4 units).
    assert_eq!(buffer.len_bytes(), 13);
    assert_eq!(buffer.len_utf16(), 7);
    // UTF-16 offset 3 is the boundary between the emoji and the flag.
    let span = must(utf16_range_to_span(&buffer, &(3..5)), "flag first RI");
    assert_eq!(span.start().get(), 5);
    assert_eq!(span.end().get(), 9);
}

#[test]
fn selection_replacement_collapses_caret_after_inserted_text() {
    let mut buffer = DocumentBuffer::from_text("one two three");
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(4)),
        TextAnchor::after(Utf8Offset::new(7)),
    );
    let outcome = must(
        apply_committed_replacement(&mut buffer, selection, Some(&(4..7)), "2"),
        "replace",
    );
    assert_eq!(buffer.materialize_text(), "one 2 three");
    assert_eq!(outcome.selection_after.head.offset.get(), 5);
    assert_eq!(
        outcome.selection_after.anchor.offset.get(),
        outcome.selection_after.head.offset.get()
    );
}

#[test]
fn stale_revision_from_a_second_session_fails_atomically() {
    // Two editors share one buffer. Session B edits after session A captured
    // its revision; A's transaction must fail without touching the text.
    let mut buffer = DocumentBuffer::from_text("shared");
    let session_a_revision = buffer.revision();

    must(
        // Session B (the same underlying buffer through another handle).
        apply_committed_replacement(&mut buffer, collapsed(6), None, "!"),
        "session B edit",
    );

    let range = must(
        SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(1)),
        "span",
    );
    let transaction = must(
        umark_document::EditTransaction::try_new(
            [TextEdit::new(range, "S")],
            collapsed(0),
            collapsed(1),
            umark_document::EditKind::Replace,
            session_a_revision,
        ),
        "transaction builds",
    );
    let result = buffer.apply_transaction(transaction);
    assert!(matches!(
        result,
        Err(TransactionError::StaleRevision { .. })
    ));
    assert_eq!(buffer.materialize_text(), "shared!");

    // After re-reading the current revision the same logical edit succeeds.
    let outcome = must(
        apply_committed_replacement(&mut buffer, collapsed(0), Some(&(0..0)), "S"),
        "retry",
    );
    assert_eq!(buffer.materialize_text(), "Sshared!");
    assert_eq!(outcome.revision_after, buffer.revision());
}

#[test]
fn two_sessions_observe_one_revision_stream() {
    let mut buffer = DocumentBuffer::from_text("one");
    let first_read = buffer.revision();
    must(
        apply_committed_replacement(&mut buffer, collapsed(3), None, "\ntwo"),
        "edit",
    );
    let second_read = buffer.revision();
    assert_eq!(first_read.get() + 1, second_read.get());
    // Both "sessions" read identical state from the single buffer.
    assert_eq!(snapshot(&buffer).revision(), second_read);
    assert_eq!(snapshot(&buffer).len_lines(), 2);
}

// ---------------------------------------------------------------------------
// IME composition rules
// ---------------------------------------------------------------------------

#[test]
fn ime_escape_cancel_restores_original_fragment_without_history() {
    let mut buffer = DocumentBuffer::from_text("English 中文 input test");
    // Select "中文" (UTF-8 bytes 8..14 = UTF-16 units 8..10) and compose.
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(8)),
        TextAnchor::after(Utf8Offset::new(14)),
    );
    must(
        apply_marked_update(&mut buffer, selection, Some(&(8..10)), "pin", None),
        "begin",
    );
    assert_eq!(buffer.materialize_text(), "English pin input test");
    must(
        apply_marked_update(&mut buffer, collapsed(11), None, "拼音", None),
        "update",
    );
    assert_eq!(buffer.materialize_text(), "English 拼音 input test");

    // Escape arrives as the empty marked update.
    let flow = must(
        apply_marked_update(&mut buffer, collapsed(13), None, "", None),
        "cancel",
    );
    assert!(matches!(flow, MarkedFlow::Cancelled(_)));
    assert_eq!(buffer.materialize_text(), "English 中文 input test");
    assert!(!buffer.can_undo());
    assert_eq!(buffer.composition(), None);
}

#[test]
fn ime_commit_creates_exactly_one_history_entry_across_updates() {
    let mut buffer = DocumentBuffer::from_text("");
    must(
        apply_marked_update(&mut buffer, collapsed(0), Some(&(0..0)), "n", None),
        "begin",
    );
    must(
        apply_marked_update(&mut buffer, collapsed(1), None, "ni", None),
        "update 1",
    );
    must(
        apply_marked_update(&mut buffer, collapsed(2), None, "你好", None),
        "update 2",
    );

    let undo_units_before_commit = count_history(&buffer);
    let outcome = must(
        commit_active_composition(&mut buffer, None, "你好"),
        "commit",
    );
    assert!(outcome.committed_to_history);
    assert_eq!(count_history(&buffer), undo_units_before_commit + 1);

    some(must(undo(&mut buffer), "undo"), "entry");
    assert_eq!(buffer.materialize_text(), "");
    assert!(!buffer.can_undo());
}

fn count_history(buffer: &DocumentBuffer) -> usize {
    let history = buffer.undo_history();
    history.undo_len() + history.redo_len()
}

#[test]
fn ime_space_enter_and_digit_commits_are_replace_text_callbacks() {
    // The platform delivers Space/Enter/candidate-number commits as
    // replace_text_in_range; the bridge routes them identically to commit.
    let mut buffer = DocumentBuffer::from_text("");
    must(
        apply_marked_update(&mut buffer, collapsed(0), Some(&(0..0)), "hao", None),
        "begin",
    );
    let outcome = must(commit_active_composition(&mut buffer, None, "好"), "commit");
    assert!(outcome.changed);
    assert_eq!(buffer.materialize_text(), "好");
    assert!(buffer.can_undo());
}

#[test]
fn unmark_is_ambiguous_while_active_and_inactive_when_idle() {
    let mut buffer = DocumentBuffer::from_text("");
    assert_eq!(
        must(buffer_bridge::unmark(&mut buffer), "unmark idle"),
        CompositionUnmarkOutcome::Inactive
    );
    must(
        apply_marked_update(&mut buffer, collapsed(0), Some(&(0..0)), "x", None),
        "begin",
    );
    assert_eq!(
        must(buffer_bridge::unmark(&mut buffer), "unmark active"),
        CompositionUnmarkOutcome::Ambiguous
    );
    // The ambiguous signal must not have resolved anything.
    assert!(buffer.composition().is_some());
}

#[test]
fn marked_range_reports_utf16_geometry_of_the_active_span() {
    let mut buffer = DocumentBuffer::from_text("base ");
    must(
        apply_marked_update(&mut buffer, collapsed(5), Some(&(5..5)), "😀中", None),
        "begin with emoji",
    );
    let composition = some(buffer.composition(), "active");
    let span = composition.current_range();
    assert_eq!(span.start().get(), 5);
    assert_eq!(span.end().get(), 5 + 4 + 3);
    must(
        // Cancel to leave a clean document for later assertions.
        apply_marked_update(&mut buffer, collapsed(12), None, "", None),
        "cancel",
    );
}

// ---------------------------------------------------------------------------
// Undo / Redo selections
// ---------------------------------------------------------------------------

#[test]
fn undo_redo_restore_recorded_selections_regardless_of_current_caret() {
    let mut buffer = DocumentBuffer::from_text("");
    must(
        apply_committed_replacement(&mut buffer, collapsed(0), None, "alpha beta"),
        "type",
    );
    // Move the caret somewhere unrelated, then select-and-replace "beta".
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(6)),
        TextAnchor::after(Utf8Offset::new(10)),
    );
    let replace = must(
        apply_committed_replacement(&mut buffer, selection, Some(&(6..10)), "b"),
        "replace",
    );
    assert_eq!(buffer.materialize_text(), "alpha b");
    assert_eq!(replace.selection_after.head.offset.get(), 7);

    let undone = some(must(undo(&mut buffer), "undo"), "entry");
    assert_eq!(buffer.materialize_text(), "alpha beta");
    assert_eq!(undone.selection_after.head.offset.get(), 10);

    let redone = some(must(redo(&mut buffer), "redo"), "entry");
    assert_eq!(buffer.materialize_text(), "alpha b");
    assert_eq!(redone.selection_after.head.offset.get(), 7);
}

#[test]
fn failed_bridge_requests_leave_document_and_selection_unchanged() {
    let mut buffer = DocumentBuffer::from_text("keep");
    let before = buffer.revision();
    let result = apply_committed_replacement(&mut buffer, collapsed(2), Some(&(1..99)), "x");
    assert!(matches!(
        result,
        Err(BridgeError::Document(
            umark_document::DocumentError::OffsetOutOfBounds { .. }
        ))
    ));
    assert_eq!(buffer.materialize_text(), "keep");
    assert_eq!(buffer.revision(), before);
}

#[test]
fn mid_surrogate_request_never_mutates_the_document() {
    let mut buffer = DocumentBuffer::from_text("a😀b");
    let result = utf16_range_to_span(&buffer, &Range { start: 2, end: 3 });
    assert!(result.is_err());
    let result = apply_committed_replacement(&mut buffer, collapsed(0), Some(&(2..3)), "X");
    assert!(result.is_err());
    assert_eq!(buffer.materialize_text(), "a😀b");
}

// ---------------------------------------------------------------------------
// Viewport planning and hit testing
// ---------------------------------------------------------------------------

#[test]
fn ten_mib_document_only_plans_visible_lines() {
    let line = "markdown line for the large-document planner\n";
    let repeated = line.repeat((10 * 1024 * 1024) / line.len());
    let buffer = DocumentBuffer::from_text(&repeated);
    assert!(buffer.len_bytes() >= 10 * 1024 * 1024 - line.len());

    let total_lines = buffer.len_lines();
    let planned = plan_visible_lines(px(120_000.), px(400.), px(20.), total_lines);
    // 20 visible lines plus bounded overscan — independent of 226k lines.
    assert!(planned.len() <= 20 + 2 * OVERSCAN_LINES);
    // The window sits where the scroll offset asked.
    assert_eq!(planned.first, 6_000 - OVERSCAN_LINES);
}

#[test]
fn visible_planner_handles_short_documents_and_zero_viewport() {
    let empty = plan_visible_lines(px(0.), px(200.), px(20.), 1);
    assert_eq!(empty.first, 0);
    assert_eq!(empty.end, 1);
    let degenerate = plan_visible_lines(px(0.), px(0.), px(20.), 100);
    assert!(degenerate.is_empty());
}

#[test]
fn scroll_clamping_stays_inside_content() {
    assert_eq!(clamp_scroll(px(-10.), 50, px(20.), px(300.)), px(0.));
    assert_eq!(clamp_scroll(px(10_000.), 50, px(20.), px(300.)), px(700.));
}

#[test]
fn click_hit_test_maps_positions_through_laid_out_lines() {
    use crate::editor_state::LaidOutLine;
    use crate::layout::LayoutKey;

    let laid_out_line = |index: usize, content_start: usize, content_end: usize| LaidOutLine {
        key: LayoutKey::new(DocumentRevision::INITIAL, index, 13, 0),
        line_index: index,
        content_start_utf8: content_start,
        content_end_utf8: content_end,
        origin: point(px(0.), px(index as f32 * 20.)),
        line_height: px(20.),
        shaped: gpui::ShapedLine::default(),
    };
    let layouts = vec![
        laid_out_line(0, 0, 5),
        laid_out_line(1, 6, 12),
        laid_out_line(2, 13, 13),
    ];
    let origin = point(px(0.), px(0.));

    // The default ShapedLine measures every x as zero-width, so clicks land
    // on each line's content start; the mapping path itself is what we lock.
    assert_eq!(
        some(
            hit_test(
                &layouts,
                origin,
                px(0.),
                px(20.),
                3,
                point(px(30.), px(10.))
            ),
            "line 0"
        )
        .get(),
        0
    );
    assert_eq!(
        some(
            hit_test(
                &layouts,
                origin,
                px(0.),
                px(20.),
                3,
                point(px(30.), px(25.))
            ),
            "line 1"
        )
        .get(),
        6
    );
    // Clicking blank space below the last line clamps to the nearest line.
    assert_eq!(
        some(
            hit_test(
                &layouts,
                origin,
                px(0.),
                px(20.),
                3,
                point(px(500.), px(999.))
            ),
            "nearest line"
        )
        .get(),
        13
    );
    // No laid-out lines means no hit test result.
    assert!(hit_test(&[], origin, px(0.), px(20.), 1, point(px(0.), px(0.))).is_none());
}

#[test]
fn caret_bounds_share_frame_geometry() {
    use crate::editor_state::LaidOutLine;
    use crate::layout::LayoutKey;

    let line = LaidOutLine {
        key: LayoutKey::new(DocumentRevision::INITIAL, 0, 13, 0),
        line_index: 0,
        content_start_utf8: 10,
        content_end_utf8: 20,
        origin: point(px(0.), px(40.)),
        line_height: px(20.),
        shaped: gpui::ShapedLine::default(),
    };
    let bounds = some(
        crate::selection_geometry::caret_bounds(std::slice::from_ref(&line), 15),
        "caret",
    );
    assert_eq!(bounds.origin.y, px(40.));
    assert_eq!(bounds.size.height, px(20.));
    // Past-the-end offsets clamp into the line instead of disappearing.
    let clamped = some(
        crate::selection_geometry::caret_bounds(std::slice::from_ref(&line), 999),
        "caret",
    );
    assert_eq!(clamped.origin.y, px(40.));
}

#[test]
fn source_viewport_geometry_drives_text_origin_and_horizontal_limit() {
    let geometry = crate::viewport_geometry::SourceViewportGeometry::new(
        gpui::Bounds::new(point(px(100.), px(40.)), gpui::size(px(500.), px(300.))),
        px(50.),
        px(75.),
    );
    assert_eq!(geometry.gutter_bounds.right(), px(150.));
    assert_eq!(geometry.text_bounds.left(), px(151.));
    assert_eq!(geometry.text_origin_x, px(76.));
    assert_eq!(geometry.available_text_width(), px(425.));
    assert_eq!(
        crate::viewport::clamp_horizontal(px(1_000.), px(900.), geometry.available_text_width()),
        px(475.)
    );

    let line = crate::editor_state::LaidOutLine {
        key: crate::layout::LayoutKey::new(DocumentRevision::INITIAL, 0, 13, 0),
        line_index: 0,
        content_start_utf8: 0,
        content_end_utf8: 4,
        origin: point(geometry.text_origin_x, px(60.)),
        line_height: px(20.),
        shaped: gpui::ShapedLine::default(),
    };
    let current = crate::selection_geometry::current_line_bounds(geometry.text_bounds, &line);
    assert_eq!(current.origin.x, geometry.text_bounds.left());
    assert_eq!(current.size.width, geometry.text_bounds.size.width);
    let caret = some(
        crate::selection_geometry::caret_bounds(std::slice::from_ref(&line), 0),
        "caret",
    );
    assert_eq!(
        caret.origin.x,
        geometry.text_bounds.left() + crate::selection_geometry::TEXT_INSET_X - px(75.)
    );
}

#[test]
fn source_custom_element_has_independent_text_and_gutter_masks() {
    let element = read_source("element.rs");
    assert!(element.contains("text_content_mask: ContentMask<Pixels>"));
    assert!(element.contains("gutter_content_mask: ContentMask<Pixels>"));
    assert!(element.contains("with_content_mask(Some(prepaint.text_content_mask)"));
    assert!(element.contains("with_content_mask(Some(prepaint.gutter_content_mask)"));
    assert!(!element.contains("laid.origin.x + TEXT_INSET_X - horizontal_offset"));
}

// ---------------------------------------------------------------------------
// Production-path hygiene
// ---------------------------------------------------------------------------

const PRODUCTION_MODULES: [&str; 11] = [
    "lib.rs",
    "actions.rs",
    "buffer_bridge.rs",
    "editor.rs",
    "editor_state.rs",
    "element.rs",
    "events.rs",
    "input_handler.rs",
    "layout.rs",
    "selection_geometry.rs",
    "theme.rs",
];

const SPIKE_ONLY_MODULES: [&str; 3] = [
    "ime_spike.rs",
    "input_handler_proof.rs",
    "low_level_input_spike/mod.rs",
];

fn source_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn read_source(file: &str) -> String {
    match std::fs::read_to_string(source_dir().join(file)) {
        Ok(content) => content,
        Err(error) => panic!("production module {file} must be readable: {error}"),
    }
}

/// Returns only the production portion of a source file: everything before
/// the first embedded `#[cfg(test)]` module.
fn read_production_source(file: &str) -> String {
    let source = read_source(file);
    source
        .split("#[cfg(test)]")
        .next()
        .unwrap_or(&source)
        .to_string()
}

/// Returns the source between two stable declarations.
fn source_section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let after_start = some(source.split(start).nth(1), start);
    after_start.split(end).next().unwrap_or(after_start)
}

#[test]
fn production_modules_do_not_reference_spike_or_component_editor() {
    for module in PRODUCTION_MODULES {
        let source = read_production_source(module);
        for forbidden in ["SpikeBuffer", "gpui_component::input::Editor"] {
            assert!(
                !source.contains(forbidden),
                "{module} must not reference {forbidden}"
            );
        }
        // lib.rs legitimately declares the preserved spike modules; no other
        // production module may touch them.
        if module != "lib.rs" && !SPIKE_ONLY_MODULES.contains(&module) {
            assert!(
                !source.contains("low_level_input_spike"),
                "{module} must not reference low_level_input_spike"
            );
            assert!(
                !source.contains("ime_spike"),
                "{module} must not reference ime_spike"
            );
        }
    }
}

#[test]
fn production_modules_never_materialize_or_copy_the_document() {
    for module in PRODUCTION_MODULES {
        let source = read_production_source(module);
        assert!(
            !source.contains(".materialize_text("),
            "{module} must not call materialize_text"
        );
        assert!(
            !source.contains("ropey") || module == "lib.rs",
            "{module} must not depend on ropey"
        );
        for rope_usage in ["ropey::", ": Rope", "RopeSlice", "use ropey"] {
            assert!(
                !source.contains(rope_usage),
                "{module} must not reference Rope storage via {rope_usage}"
            );
        }
    }
}

#[test]
fn editor_state_holds_no_full_text_fields() {
    let source = read_source("editor_state.rs");
    // The state struct must not declare String or Vec<String> text buffers.
    for field_marker in ["text: String", "value: String", "rope", "undo_stack"] {
        assert!(
            !source.contains(field_marker),
            "SourceEditorState must not own {field_marker}"
        );
    }
}

#[test]
fn spike_modules_remain_available_for_dev_access() {
    for module in SPIKE_ONLY_MODULES {
        let source = read_source(module);
        assert!(!source.is_empty(), "{module} must remain compiled");
    }
}

#[test]
fn theme_values_flow_through_the_adapter_palette() {
    let light = umark_theme::umark_light();
    let palette = crate::theme::EditorPalette::new(&light);
    assert!(palette.background.a == 1.0);
    assert!(palette.caret.a == 1.0);

    let dark = umark_theme::catppuccin_macchiato();
    let dark_palette = crate::theme::EditorPalette::new(&dark);
    assert!(
        format!("{:?}", dark_palette.background) != format!("{:?}", palette.background),
        "the two themes must derive distinct palettes"
    );
}

#[test]
fn source_editor_theme_transition_invalidates_layout_and_equal_values_are_a_noop() {
    use crate::editor_state::{LayoutCache, replace_theme_and_invalidate};
    use crate::layout::LayoutKey;

    let revision = DocumentRevision::INITIAL;
    let cache_key = LayoutKey::new(revision, 0, 13, 7);
    let mut current = umark_theme::umark_light();
    let mut last_layouts = Vec::new();
    let mut layout_cache = LayoutCache::default();
    let mut caret_bounds = Some(gpui::Bounds {
        origin: point(px(4.), px(8.)),
        size: gpui::size(px(1.), px(20.)),
    });
    layout_cache.insert(cache_key, gpui::ShapedLine::default());

    let changed = replace_theme_and_invalidate(
        &mut current,
        &mut last_layouts,
        &mut layout_cache,
        &mut caret_bounds,
        umark_theme::catppuccin_macchiato(),
    );
    assert!(changed);
    assert_eq!(current.id.as_str(), "catppuccin.macchiato");
    assert!(layout_cache.get(&cache_key).is_none());
    assert!(caret_bounds.is_none());

    layout_cache.insert(cache_key, gpui::ShapedLine::default());
    caret_bounds = Some(gpui::Bounds {
        origin: point(px(4.), px(8.)),
        size: gpui::size(px(1.), px(20.)),
    });
    let identical = current.clone();
    let changed = replace_theme_and_invalidate(
        &mut current,
        &mut last_layouts,
        &mut layout_cache,
        &mut caret_bounds,
        identical,
    );
    assert!(!changed);
    assert!(layout_cache.get(&cache_key).is_some());
    assert!(caret_bounds.is_some());

    // Identity alone is insufficient: changing a token under the same id
    // must still invalidate renderer geometry and paint state.
    let mut same_id_new_value = current.clone();
    same_id_new_value.typography.editor.text.size_points += 1.0;
    assert_eq!(same_id_new_value.id, current.id);
    assert!(replace_theme_and_invalidate(
        &mut current,
        &mut last_layouts,
        &mut layout_cache,
        &mut caret_bounds,
        same_id_new_value,
    ));
    assert!(layout_cache.get(&cache_key).is_none());
}

#[test]
fn source_editor_theme_setter_preserves_the_injected_document_boundary() {
    let source = read_source("editor.rs");
    let setter = some(
        source.split("pub fn set_theme").nth(1),
        "set_theme implementation",
    )
    .split("    /// Enables or disables every document mutation entry point.")
    .next()
    .unwrap_or_default();
    assert!(setter.contains("replace_theme(theme)"));
    assert!(setter.contains("cx.notify()"));
    assert!(
        !setter.contains("document"),
        "theme updates must preserve the injected document entity"
    );
    assert!(
        source.contains("cx.focus_handle().tab_stop(true)"),
        "the formal editor must participate in keyboard tab navigation"
    );
}

#[test]
fn source_editor_exposes_one_notifying_read_only_mode_api() {
    let source = read_source("editor.rs");
    let setter = source_section(
        &source,
        "pub fn set_read_only",
        "    /// Returns whether document mutation is disabled.",
    );
    assert!(setter.contains("self.state.read_only = read_only"));
    assert!(setter.contains("cx.notify()"));
    assert!(
        !setter.contains("document"),
        "changing access mode must preserve the injected document entity"
    );

    let getter = source_section(
        &source,
        "pub const fn is_read_only",
        "    /// Read access to interactive state",
    );
    assert!(getter.contains("self.state.read_only"));
}

#[test]
fn every_source_editor_mutation_is_guarded_before_document_update() {
    let source = read_source("editor.rs");
    let mutation_sections = [
        ("pub fn replace_committed", "pub fn replace_marked"),
        ("pub fn replace_marked", "pub fn commit_composition"),
        ("pub fn commit_composition", "pub fn unmark"),
        ("pub fn unmark", "pub fn perform_undo"),
        ("fn perform_history", "pub fn move_caret"),
        ("fn apply_delete", "pub fn copy"),
        ("pub fn cut", "pub fn paste"),
        ("pub fn paste", "// -- Step 6D"),
        ("pub fn replace_current_match", "pub fn reveal_offset"),
    ];

    for (start, end) in mutation_sections {
        let body = source_section(&source, start, end);
        let guard = some(
            body.find("reject_mutation_if_read_only"),
            "read-only mutation guard",
        );
        let update = some(body.find(".update(cx"), "shared document update");
        assert!(
            guard < update,
            "{start} must reject read-only access before borrowing the document mutably"
        );
        assert!(
            body[guard..update].contains("return;"),
            "{start} must return before the document update when read-only"
        );
    }
}

#[test]
fn read_only_ime_routes_fail_closed_even_for_empty_marked_text() {
    let editor = read_source("editor.rs");
    let marked = source_section(
        &editor,
        "pub fn replace_marked",
        "pub fn commit_composition",
    );
    assert!(marked.contains("reject_mutation_if_read_only"));
    assert!(
        !marked.contains("!new_text.is_empty"),
        "an empty marked-text callback can still cancel composition and must be rejected"
    );

    let input = read_source("input_handler.rs");
    for guarded_route in [
        "SourceEditor::replace_committed",
        "SourceEditor::replace_marked",
        "SourceEditor::commit_composition",
        "SourceEditor::unmark",
    ] {
        assert!(
            input.contains(guarded_route),
            "platform input must route through {guarded_route}"
        );
    }
    assert!(
        !input.contains(".update(cx"),
        "the input handler must not mutate DocumentBuffer directly"
    );
}

#[test]
fn read_only_render_omits_mutating_actions_but_keeps_read_actions() {
    let source = read_source("editor.rs");
    let render = some(
        source.split("impl Render for SourceEditor").nth(1),
        "SourceEditor render",
    );
    let guarded_start = some(render.find(".when(!read_only"), "read-only action gate");
    let guarded_end = some(
        render.find("SourceEditorMoveLeft"),
        "first non-mutating movement action",
    );

    for handler in [
        "Self::on_undo_action",
        "Self::on_redo_action",
        "Self::on_backspace_action",
        "Self::on_delete_forward_action",
        "Self::on_cut_action",
        "Self::on_paste_action",
    ] {
        let registration = some(render.find(handler), handler);
        assert!(
            registration > guarded_start && registration < guarded_end,
            "{handler} must only be registered by the editable render branch"
        );
    }

    for readable_handler in [
        "Self::on_select_all_action",
        "Self::on_copy_action",
        "SourceEditorFindOpen",
        "SourceEditorFindNext",
        "SourceEditorPageDown",
    ] {
        let registration = some(render.find(readable_handler), readable_handler);
        assert!(
            registration > guarded_end,
            "{readable_handler} must remain registered in read-only mode"
        );
    }
}

#[test]
fn copy_failures_and_find_navigation_remain_observable_and_aligned() {
    let source = read_source("editor.rs");
    let copy = source_section(&source, "pub fn copy", "pub fn cut");
    assert!(copy.contains("self.state.record_error(\"copy failed\", error)"));
    assert!(copy.contains("self.state.clear_error()"));
    assert!(!copy.contains("finish_effect"));
    assert!(!copy.contains("let _ = effect"));

    let render = some(
        source.split("impl Render for SourceEditor").nth(1),
        "SourceEditor render",
    );
    let next = source_section(render, "SourceEditorFindNext", "SourceEditorFindPrevious");
    let previous = source_section(render, "SourceEditorFindPrevious", "SourceEditorPageDown");
    for (label, action) in [("next", next), ("previous", previous)] {
        let move_match = if label == "next" {
            some(action.find("find_next(cx)"), "find next")
        } else {
            some(action.find("find_previous(cx)"), "find previous")
        };
        let selection = some(
            action.find("select_current_match(cx)"),
            "current match selection",
        );
        assert!(
            move_match < selection,
            "find {label} must move the current result before selecting it"
        );
    }
}

// ---------------------------------------------------------------------------
// Grapheme-safe deletion
// ---------------------------------------------------------------------------

#[test]
fn backspace_removes_whole_emoji_cluster() {
    let mut buffer = DocumentBuffer::from_text("a😀");
    let outcome = must(
        editing::delete_backwards(&mut buffer, collapsed(5)),
        "backspace emoji",
    );
    assert_eq!(buffer.materialize_text(), "a");
    assert_eq!(outcome.selection_after.head.offset.get(), 1);
    assert!(outcome.committed_to_history);
}

#[test]
fn backspace_removes_flag_zwj_combining_and_keycap_sequences() {
    // Flag.
    let mut buffer = DocumentBuffer::from_text("x🇨🇳");
    must(editing::delete_backwards(&mut buffer, collapsed(9)), "flag");
    assert_eq!(buffer.materialize_text(), "x");

    // ZWJ family (25 bytes).
    let mut buffer = DocumentBuffer::from_text("y👨‍👩‍👧‍👦");
    must(
        editing::delete_backwards(&mut buffer, collapsed(26)),
        "family",
    );
    assert_eq!(buffer.materialize_text(), "y");

    // e + combining acute (decomposed: 1 + 2 = 3 bytes).
    let mut buffer = DocumentBuffer::from_text("z\u{65}\u{301}");
    assert_eq!(buffer.len_bytes(), 4);
    must(
        editing::delete_backwards(&mut buffer, collapsed(4)),
        "combining",
    );
    assert_eq!(buffer.materialize_text(), "z");

    // Keycap sequence "1" + FE0F + 20E3 (1 + 1 + 3 + 3 = 8 bytes).
    let mut buffer = DocumentBuffer::from_text("k1\u{FE0F}\u{20E3}");
    assert_eq!(buffer.len_bytes(), 8);
    must(
        editing::delete_backwards(&mut buffer, collapsed(8)),
        "keycap",
    );
    assert_eq!(buffer.materialize_text(), "k");

    // Skin-tone modifier pair (1 + 4 + 4 = 9 bytes).
    let mut buffer = DocumentBuffer::from_text("s\u{1F44B}\u{1F3FD}");
    assert_eq!(buffer.len_bytes(), 9);
    must(
        editing::delete_backwards(&mut buffer, collapsed(9)),
        "skin tone",
    );
    assert_eq!(buffer.materialize_text(), "s");

    // Variation-selector pair (1 + 3 + 3 = 7 bytes).
    let mut buffer = DocumentBuffer::from_text("v\u{2700}\u{FE0E}");
    assert_eq!(buffer.len_bytes(), 7);
    must(
        editing::delete_backwards(&mut buffer, collapsed(7)),
        "variation selector",
    );
    assert_eq!(buffer.materialize_text(), "v");
}

#[test]
fn crlf_is_deleted_as_one_unit() {
    let mut buffer = DocumentBuffer::from_text("a\r\nb");
    // Caret sits after the CRLF (byte 3); one Backspace removes both bytes
    // and joins the lines.
    let outcome = must(editing::delete_backwards(&mut buffer, collapsed(3)), "crlf");
    assert_eq!(buffer.materialize_text(), "ab");
    assert_eq!(outcome.selection_after.head.offset.get(), 1);
    // Undo restores both bytes exactly.
    some(must(undo(&mut buffer), "undo"), "entry");
    assert_eq!(buffer.materialize_text(), "a\r\nb");
}

#[test]
fn delete_forward_and_selection_delete_use_one_history_unit() {
    let mut buffer = DocumentBuffer::from_text("中文x");
    must(
        editing::delete_forwards(&mut buffer, collapsed(0)),
        "forward",
    );
    assert_eq!(buffer.materialize_text(), "文x");
    // Exactly one history unit so far: one undo restores everything.
    some(must(undo(&mut buffer), "undo"), "entry");
    assert_eq!(buffer.materialize_text(), "中文x");
    assert!(!buffer.can_undo());

    // A non-empty selection deletes as a single unit too (中文 = 6 bytes).
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(6)),
    );
    must(
        editing::delete_backwards(&mut buffer, selection),
        "span delete",
    );
    assert_eq!(buffer.materialize_text(), "x");
    some(must(undo(&mut buffer), "undo"), "entry");
    assert_eq!(buffer.materialize_text(), "中文x");
}

#[test]
fn deletion_during_composition_is_refused_atomically() {
    let mut buffer = DocumentBuffer::from_text("abc");
    must(
        apply_marked_update(&mut buffer, collapsed(3), Some(&(3..3)), "pin", None),
        "begin",
    );
    let result = editing::delete_backwards(&mut buffer, collapsed(6));
    assert!(matches!(
        result,
        Err(BridgeError::Transaction(
            TransactionError::CompositionInProgress { .. }
        ))
    ));
    assert_eq!(buffer.materialize_text(), "abcpin");
    must(
        apply_marked_update(&mut buffer, collapsed(6), None, "", None),
        "cancel",
    );
}

#[test]
fn ten_mib_middle_grapheme_deletion_stays_bounded() {
    let chunk = "filler line for the large document\n";
    let repeated = chunk.repeat((10 * 1024 * 1024) / chunk.len());
    let mut buffer = DocumentBuffer::from_text(&repeated);
    let middle = buffer.len_bytes() / 2;
    // Land inside the filler word; the cluster expansion is O(1).
    let outcome = must(
        editing::delete_backwards(&mut buffer, collapsed(middle)),
        "middle delete",
    );
    assert!(outcome.changed);
    assert_eq!(buffer.len_bytes(), repeated.len() - 1);
}

// ---------------------------------------------------------------------------
// Keyboard navigation
// ---------------------------------------------------------------------------

#[test]
fn left_right_move_by_grapheme_and_collapse_selections() {
    let buffer = DocumentBuffer::from_text("a😀b");
    let provider = mono_provider(&buffer);

    // Reversed selection collapses to its start on Left.
    let reversed = Selection::new(
        TextAnchor::after(Utf8Offset::new(5)),
        TextAnchor::before(Utf8Offset::new(1)),
    );
    let moved = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            reversed,
            MoveDirection::Left,
            false,
            None,
            &provider,
        ),
        "left",
    );
    assert_eq!(moved.selection.head.offset.get(), 1);
    assert!(moved.selection.is_collapsed());

    // Right from a boundary crosses the whole emoji.
    let moved = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            collapsed(1),
            MoveDirection::Right,
            false,
            None,
            &provider,
        ),
        "right",
    );
    assert_eq!(moved.selection.head.offset.get(), 5);

    // Shift+Right extends from the anchor.
    let moved = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            collapsed(1),
            MoveDirection::Right,
            true,
            None,
            &provider,
        ),
        "shift right",
    );
    assert!(!moved.selection.is_collapsed());
    assert_eq!(moved.selection.anchor.offset.get(), 1);
    assert_eq!(moved.selection.head.offset.get(), 5);
}

#[test]
fn vertical_movement_preserves_desired_x_across_lines() {
    let buffer = DocumentBuffer::from_text("abcdef\nxy\nlonger line");
    let provider = mono_provider(&buffer);

    // From offset 4 ("d"), Down lands at column 4 of line 1 → clamped to its
    // end (2 bytes), and remembers the desired x.
    let moved = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            collapsed(4),
            MoveDirection::Down,
            false,
            None,
            &provider,
        ),
        "down",
    );
    assert_eq!(moved.selection.head.offset.get(), 9); // 7 + 2
    assert!(moved.desired_x.is_some());

    // Another Down keeps the ORIGINAL desired x: column 4 of line 2.
    let second = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            moved.selection,
            MoveDirection::Down,
            false,
            moved.desired_x,
            &provider,
        ),
        "down again",
    );
    // Line 2 starts at byte 10; column 4 lands on byte 14.
    assert_eq!(second.selection.head.offset.get(), 14);
    assert_eq!(second.desired_x, moved.desired_x);

    // Up keeps the same desired column: line 1 clamps to its end again.
    let up = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            second.selection,
            MoveDirection::Up,
            false,
            second.desired_x,
            &provider,
        ),
        "up",
    );
    assert_eq!(up.selection.head.offset.get(), 9);
}

#[test]
fn home_end_word_and_document_edges_behave_like_macos() {
    let buffer = DocumentBuffer::from_text("hello world\nsecond");
    let provider = mono_provider(&buffer);
    let doc = snapshot(&buffer);

    let end = must(
        navigation::apply_movement(
            &doc,
            collapsed(2),
            MoveDirection::LineEnd,
            false,
            None,
            &provider,
        ),
        "end",
    );
    assert_eq!(end.selection.head.offset.get(), 11);

    let start = must(
        navigation::apply_movement(
            &doc,
            collapsed(14),
            MoveDirection::LineStart,
            false,
            None,
            &provider,
        ),
        "home",
    );
    assert_eq!(start.selection.head.offset.get(), 12);

    let word = must(
        navigation::apply_movement(
            &doc,
            collapsed(8),
            MoveDirection::WordLeft,
            false,
            None,
            &provider,
        ),
        "word left",
    );
    assert_eq!(word.selection.head.offset.get(), 6);

    let doc_end = must(
        navigation::apply_movement(
            &doc,
            collapsed(0),
            MoveDirection::DocumentEnd,
            false,
            None,
            &provider,
        ),
        "doc end",
    );
    assert_eq!(doc_end.selection.head.offset.get(), 18);

    let doc_start = must(
        navigation::apply_movement(
            &doc,
            collapsed(18),
            MoveDirection::DocumentStart,
            false,
            None,
            &provider,
        ),
        "doc start",
    );
    assert_eq!(doc_start.selection.head.offset.get(), 0);
}

#[test]
fn shift_extended_reversed_selection_keeps_anchor() {
    let buffer = DocumentBuffer::from_text("abcdef");
    let provider = mono_provider(&buffer);
    let extended = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            collapsed(4),
            MoveDirection::Left,
            true,
            None,
            &provider,
        ),
        "extend left",
    );
    assert_eq!(extended.selection.anchor.offset.get(), 4);
    assert!(extended.selection.is_reversed());

    // Extending right past the anchor flips direction while keeping it.
    let flipped = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            extended.selection,
            MoveDirection::Right,
            true,
            None,
            &provider,
        ),
        "extend right twice",
    );
    let flipped_again = must(
        navigation::apply_movement(
            &snapshot(&buffer),
            flipped.selection,
            MoveDirection::Right,
            true,
            None,
            &provider,
        ),
        "extend right thrice",
    );
    assert_eq!(flipped_again.selection.anchor.offset.get(), 4);
    assert!(!flipped_again.selection.is_reversed());
}

// ---------------------------------------------------------------------------
// Clipboard
// ---------------------------------------------------------------------------

#[test]
fn copy_writes_selection_and_never_changes_revision() {
    let buffer = DocumentBuffer::from_text("copy me");
    let writer = RecordingWriter {
        written: std::cell::RefCell::new(Vec::new()),
        fail_after: std::cell::Cell::new(None),
    };
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(5)),
        TextAnchor::after(Utf8Offset::new(7)),
    );
    let copied = must(
        crate::clipboard::copy_selection(&writer, &buffer, selection),
        "copy",
    );
    assert!(copied);
    assert_eq!(writer.written.borrow().as_slice(), ["me"]);
    assert_eq!(buffer.revision().get(), 0);

    // Collapsed copy is an explicit no-op.
    let copied = must(
        crate::clipboard::copy_selection(&writer, &buffer, collapsed(0)),
        "collapsed",
    );
    assert!(!copied);
}

#[test]
fn cut_failure_leaves_document_untouched() {
    let mut buffer = DocumentBuffer::from_text("precious");
    let failing = FailingWriter {
        error: String::from("clipboard unavailable"),
    };
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(8)),
    );
    let result = crate::clipboard::cut_selection(&failing, &mut buffer, selection);
    assert!(result.is_err());
    assert_eq!(buffer.materialize_text(), "precious");
    assert!(!buffer.can_undo());

    // A successful writer deletes exactly once through history.
    let mut buffer = DocumentBuffer::from_text("precious");
    let writer = RecordingWriter {
        written: std::cell::RefCell::new(Vec::new()),
        fail_after: std::cell::Cell::new(None),
    };
    let outcome = some(
        must(
            crate::clipboard::cut_selection(&writer, &mut buffer, selection),
            "cut",
        ),
        "changed",
    );
    assert_eq!(buffer.materialize_text(), "");
    assert!(outcome.committed_to_history);
    some(must(undo(&mut buffer), "undo"), "entry");
    assert_eq!(buffer.materialize_text(), "precious");
}

#[test]
fn paste_replaces_selection_with_unicode_nul_and_newlines() {
    let mut buffer = DocumentBuffer::from_text("keep [x] end");
    let reader = MemoryReader {
        content: Some(String::from("中😀\nline2\u{0}")),
    };
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(6)),
        TextAnchor::after(Utf8Offset::new(7)),
    );
    let outcome = some(
        must(
            crate::clipboard::paste_from(&reader, &mut buffer, selection),
            "paste",
        ),
        "changed",
    );
    assert_eq!(buffer.materialize_text(), "keep [中😀\nline2\u{0}] end");
    assert_eq!(outcome.selection_after.head.offset.get(), 6 + 14);
    assert!(outcome.committed_to_history);
}

#[test]
fn paste_with_empty_clipboard_is_a_noop() {
    let mut buffer = DocumentBuffer::from_text("same");
    let reader = MemoryReader { content: None };
    let outcome = must(
        crate::clipboard::paste_from(&reader, &mut buffer, collapsed(4)),
        "paste",
    );
    assert!(outcome.is_none());
    assert_eq!(buffer.materialize_text(), "same");
}

#[test]
fn grapheme_engine_resolves_boundaries_in_a_large_document() {
    let chunk = "padding line 🌍 tail\n";
    let repeated = chunk.repeat((10 * 1024 * 1024) / chunk.len());
    let buffer = DocumentBuffer::from_text(&repeated);
    let doc = snapshot(&buffer);
    let engine = GraphemeEngine::new(&doc);
    // Each 23-byte line carries one 4-byte globe at byte offset 13..17.
    let line_len = chunk.len();
    assert_eq!(line_len, 23);
    let middle_line = buffer.len_bytes() / 2 / line_len;
    let probe = middle_line * line_len + 13;
    let cluster = must(engine.cluster_at(Utf8Offset::new(probe)), "cluster");
    assert_eq!(cluster.start().get(), probe);
    assert_eq!(cluster.end().get() - cluster.start().get(), 4);
}

// ---------------------------------------------------------------------------
// Step 6D — Search
// ---------------------------------------------------------------------------

#[test]
fn search_finds_ascii_cjk_and_emoji_matches() {
    use crate::search::{SearchCoordinator, SearchOptions, SearchQuery};
    let buffer = DocumentBuffer::from_text("alpha 中文 beta 😀 alpha");
    let doc = snapshot(&buffer);
    let mut coordinator = SearchCoordinator::new();

    let preparation = must(
        coordinator.prepare(&doc, &SearchQuery::new("alpha"), &SearchOptions::default()),
        "prepare",
    );
    let completion = match preparation {
        crate::search::SearchPreparation::Job(job) => {
            match std::thread::spawn(move || job.run()).join() {
                Ok(completion) => completion,
                Err(payload) => panic!("worker panicked: {payload:?}"),
            }
        }
        crate::search::SearchPreparation::Coalesced(_) => panic!("first request must be a job"),
    };
    assert_eq!(
        coordinator.accept(&completion),
        crate::search::SearchAcceptance::Accepted
    );
    let result = some(coordinator.result(), "result set");
    assert_eq!(result.len(), 2);
    assert_eq!(result.all()[0].start().get(), 0);
    assert_eq!(result.all()[1].start().get(), 23);

    // CJK and emoji needles.
    for (needle, expected) in [("中文", 1usize), ("😀", 1)] {
        let preparation = must(
            coordinator.prepare(&doc, &SearchQuery::new(needle), &SearchOptions::default()),
            "prepare cjk",
        );
        let completion = match preparation {
            crate::search::SearchPreparation::Job(job) => job.run(),
            crate::search::SearchPreparation::Coalesced(_) => panic!("new needle must be a job"),
        };
        coordinator.accept(&completion);
        assert_eq!(some(coordinator.result(), "result").len(), expected);
    }
}

#[test]
fn search_wraps_next_and_previous() {
    use crate::search::{SearchCoordinator, SearchOptions, SearchQuery};
    let buffer = DocumentBuffer::from_text("a b a b a");
    let doc = snapshot(&buffer);
    let mut coordinator = SearchCoordinator::new();
    let preparation = must(
        coordinator.prepare(&doc, &SearchQuery::new("a"), &SearchOptions::default()),
        "prepare",
    );
    let completion = match preparation {
        crate::search::SearchPreparation::Job(job) => job.run(),
        crate::search::SearchPreparation::Coalesced(_) => panic!("first must be job"),
    };
    coordinator.accept(&completion);
    let result = some(coordinator.result_mut(), "result");
    assert_eq!(result.current_index(), 0);
    some(result.advance(), "next");
    assert_eq!(result.current_index(), 1);
    // Wrap forward past the end.
    some(result.advance(), "wrap next 2");
    some(result.advance(), "wrap next 3");
    assert_eq!(result.current_index(), 0);
    // Wrap backward before the start.
    let wrapped = some(result.retreat(), "wrap prev");
    assert_eq!(wrapped.start().get(), 8);
}

#[test]
fn ascii_case_folding_only() {
    use crate::search::{SearchCoordinator, SearchOptions, SearchQuery};
    let buffer = DocumentBuffer::from_text("Hello HELLO hello ÜBER über");
    let doc = snapshot(&buffer);
    let mut coordinator = SearchCoordinator::new();

    let insensitive = SearchOptions {
        case_sensitive: false,
        ascii_case_insensitive: true,
    };
    let preparation = must(
        coordinator.prepare(&doc, &SearchQuery::new("hello"), &insensitive),
        "prepare",
    );
    match preparation {
        crate::search::SearchPreparation::Job(job) => {
            coordinator.accept(&job.run());
        }
        crate::search::SearchPreparation::Coalesced(_) => panic!("new options need a job"),
    }
    // Three ASCII matches only — ÜBER/über are not ASCII-foldable.
    assert_eq!(some(coordinator.result(), "result").len(), 3);

    let sensitive = SearchOptions {
        case_sensitive: true,
        ascii_case_insensitive: false,
    };
    let preparation = must(
        coordinator.prepare(&doc, &SearchQuery::new("hello"), &sensitive),
        "prepare sensitive",
    );
    match preparation {
        crate::search::SearchPreparation::Job(job) => {
            coordinator.accept(&job.run());
        }
        crate::search::SearchPreparation::Coalesced(_) => panic!("new options need a job"),
    }
    assert_eq!(some(coordinator.result(), "result").len(), 1);
}

#[test]
fn empty_query_and_close_clear_results() {
    use crate::search::{SearchCoordinator, SearchOptions, SearchQuery};
    let buffer = DocumentBuffer::from_text("text");
    let doc = snapshot(&buffer);
    let mut coordinator = SearchCoordinator::new();
    let preparation = must(
        coordinator.prepare(&doc, &SearchQuery::new(""), &SearchOptions::default()),
        "empty prepare",
    );
    match preparation {
        crate::search::SearchPreparation::Job(job) => {
            coordinator.accept(&job.run());
        }
        crate::search::SearchPreparation::Coalesced(_) => panic!("empty needs its own generation"),
    }
    let result = some(coordinator.result(), "cleared-but-present set");
    assert!(result.is_empty());
    coordinator.clear();
    assert!(coordinator.result().is_none());
}

#[test]
fn search_rejects_foreign_and_pre_clear_completions() {
    use crate::search::{
        SearchAcceptance, SearchCoordinator, SearchOptions, SearchPreparation, SearchQuery,
    };
    let buffer = DocumentBuffer::from_text("alpha beta alpha");
    let doc = snapshot(&buffer);
    let query = SearchQuery::new("alpha");
    let options = SearchOptions::default();
    let mut first = SearchCoordinator::new();
    let old = match must(first.prepare(&doc, &query, &options), "first prepare") {
        SearchPreparation::Job(job) => job.run(),
        SearchPreparation::Coalesced(_) => panic!("first request must run"),
    };

    let mut foreign = SearchCoordinator::new();
    let foreign_current = match must(foreign.prepare(&doc, &query, &options), "foreign prepare") {
        SearchPreparation::Job(job) => job.run(),
        SearchPreparation::Coalesced(_) => panic!("foreign request must run"),
    };
    assert_eq!(
        first.accept(&foreign_current),
        SearchAcceptance::ForeignCoordinator
    );

    first.clear();
    let fresh = match must(first.prepare(&doc, &query, &options), "post-clear prepare") {
        SearchPreparation::Job(job) => job.run(),
        SearchPreparation::Coalesced(_) => panic!("post-clear request must run"),
    };
    assert_ne!(old.ticket().generation, fresh.ticket().generation);
    assert_eq!(first.accept(&old), SearchAcceptance::StaleGeneration);
    assert_eq!(first.accept(&fresh), SearchAcceptance::Accepted);
}

#[test]
#[ignore = "run through scripts/run-stability-soak.sh"]
fn find_navigation_and_generation_soak() {
    use crate::search::{
        SearchAcceptance, SearchCoordinator, SearchDisposition, SearchOptions, SearchPreparation,
        SearchQuery,
    };
    let seed = std::env::var("UMARK_SOAK_SEED")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0x554d_4152_4b14_0003);
    let document = DocumentBuffer::from_text(&"needle 中文 😀 tail\n".repeat(2_000));
    let snapshot = snapshot(&document);
    let options = SearchOptions::default();
    let mut coordinator = SearchCoordinator::new();
    let mut jobs = Vec::with_capacity(500);
    for index in 0..500 {
        let query = SearchQuery::new(if (seed.wrapping_add(index)) % 2 == 0 {
            "needle"
        } else {
            "中文"
        });
        match must(
            coordinator.prepare(&snapshot, &query, &options),
            "soak prepare",
        ) {
            SearchPreparation::Job(job) => jobs.push(job),
            SearchPreparation::Coalesced(_) => panic!("alternating query must advance generation"),
        }
    }
    let latest = jobs
        .pop()
        .unwrap_or_else(|| panic!("soak must create jobs"));
    for obsolete in jobs.into_iter().rev() {
        let completion = obsolete.run();
        assert_eq!(
            completion.disposition(),
            SearchDisposition::ObsoleteBeforeRun
        );
        assert_eq!(
            coordinator.accept(&completion),
            SearchAcceptance::StaleGeneration
        );
    }
    let completion = latest.run();
    assert_eq!(completion.disposition(), SearchDisposition::Completed);
    assert_eq!(coordinator.accept(&completion), SearchAcceptance::Accepted);
    assert_eq!(coordinator.accept(&completion), SearchAcceptance::Duplicate);
    let result = some(coordinator.result_mut(), "soak results");
    for index in 0..500 {
        let match_ = if index % 2 == 0 {
            result.advance()
        } else {
            result.retreat()
        };
        assert!(match_.is_some());
    }
    eprintln!("SearchSoakF1 seed={seed} generations=500 navigation=500 latest=only");
}

#[test]
fn stale_search_results_are_rejected() {
    use crate::search::{SearchCoordinator, SearchOptions, SearchQuery};
    let mut buffer = DocumentBuffer::from_text("one two");
    let doc = snapshot(&buffer);
    let mut coordinator = SearchCoordinator::new();
    let preparation = must(
        coordinator.prepare(&doc, &SearchQuery::new("two"), &SearchOptions::default()),
        "prepare",
    );
    let old_completion = match preparation {
        crate::search::SearchPreparation::Job(job) => job.run(),
        crate::search::SearchPreparation::Coalesced(_) => panic!("first must be job"),
    };

    // Advance the document, then deliver the obsolete completion.
    must(
        apply_committed_replacement(&mut buffer, collapsed(7), None, "!"),
        "edit",
    );
    let new_doc = snapshot(&buffer);
    let preparation = must(
        coordinator.prepare(
            &new_doc,
            &SearchQuery::new("two!"),
            &SearchOptions::default(),
        ),
        "prepare 2",
    );
    let _fresh = match preparation {
        crate::search::SearchPreparation::Job(job) => job.run(),
        crate::search::SearchPreparation::Coalesced(_) => panic!("second must be job"),
    };
    assert_eq!(
        coordinator.accept(&old_completion),
        crate::search::SearchAcceptance::StaleGeneration,
        "an old-generation completion must never become live"
    );
}

#[test]
fn queued_obsolete_search_does_not_scan_the_snapshot() {
    use crate::search::{
        SearchAcceptance, SearchCoordinator, SearchDisposition, SearchOptions, SearchPreparation,
        SearchQuery,
    };
    let mut buffer = DocumentBuffer::from_text("old needle");
    let mut coordinator = SearchCoordinator::new();
    let old_job = match must(
        coordinator.prepare(
            &snapshot(&buffer),
            &SearchQuery::new("needle"),
            &SearchOptions::default(),
        ),
        "old prepare",
    ) {
        SearchPreparation::Job(job) => job,
        SearchPreparation::Coalesced(_) => panic!("first request must run"),
    };
    must(
        apply_committed_replacement(&mut buffer, collapsed(0), None, "new "),
        "edit",
    );
    let _fresh = match must(
        coordinator.prepare(
            &snapshot(&buffer),
            &SearchQuery::new("new"),
            &SearchOptions::default(),
        ),
        "fresh prepare",
    ) {
        SearchPreparation::Job(job) => job,
        SearchPreparation::Coalesced(_) => panic!("new revision must run"),
    };

    let completion = old_job.run();
    assert_eq!(
        completion.disposition(),
        SearchDisposition::ObsoleteBeforeRun
    );
    assert!(completion.matches().is_empty());
    assert_eq!(
        coordinator.accept(&completion),
        SearchAcceptance::StaleGeneration
    );
}

#[test]
fn replace_current_uses_one_transaction_and_requeries() {
    use crate::search::{SearchCoordinator, SearchOptions, SearchQuery};
    let mut buffer = DocumentBuffer::from_text("cat catalog cat");
    let doc = snapshot(&buffer);
    let mut coordinator = SearchCoordinator::new();
    let preparation = must(
        coordinator.prepare(&doc, &SearchQuery::new("cat"), &SearchOptions::default()),
        "prepare",
    );
    let completion = match preparation {
        crate::search::SearchPreparation::Job(job) => job.run(),
        crate::search::SearchPreparation::Coalesced(_) => panic!("first must be job"),
    };
    coordinator.accept(&completion);

    let first = some(
        coordinator.result().and_then(|result| result.current()),
        "current match",
    );
    let outcome = must(
        crate::search::replace_current(
            &mut buffer,
            collapsed(first.start().get()),
            first.span(),
            "dog",
        ),
        "replace",
    );
    assert_eq!(buffer.materialize_text(), "dog catalog cat");
    assert!(outcome.committed_to_history);

    // Re-query against the new revision.
    let new_doc = snapshot(&buffer);
    let preparation = must(
        coordinator.prepare(
            &new_doc,
            &SearchQuery::new("dog"),
            &SearchOptions::default(),
        ),
        "requery",
    );
    match preparation {
        crate::search::SearchPreparation::Job(job) => {
            coordinator.accept(&job.run());
        }
        crate::search::SearchPreparation::Coalesced(_) => panic!("new revision must requery"),
    }
    assert_eq!(some(coordinator.result(), "result").len(), 1);

    some(must(undo(&mut buffer), "undo"), "entry");
    assert_eq!(buffer.materialize_text(), "cat catalog cat");
}

#[test]
fn ten_mib_search_runs_on_a_worker_thread() {
    use crate::search::{SearchCoordinator, SearchOptions, SearchQuery};
    let chunk = "needle hay hay hay\n";
    let repeated = chunk.repeat((10 * 1024 * 1024) / chunk.len());
    let buffer = DocumentBuffer::from_text(&repeated);
    let doc = snapshot(&buffer);
    let mut coordinator = SearchCoordinator::new();
    let preparation = must(
        coordinator.prepare(&doc, &SearchQuery::new("needle"), &SearchOptions::default()),
        "prepare",
    );
    let completion = match preparation {
        crate::search::SearchPreparation::Job(job) => {
            match std::thread::spawn(move || job.run()).join() {
                Ok(completion) => completion,
                Err(payload) => panic!("worker panicked: {payload:?}"),
            }
        }
        crate::search::SearchPreparation::Coalesced(_) => panic!("first must be job"),
    };
    coordinator.accept(&completion);
    let count = some(coordinator.result(), "result").len();
    assert_eq!(count, repeated.matches("needle").count());
}

#[test]
fn search_jobs_are_send_and_static() {
    fn assert_send<T: Send + 'static>() {}
    assert_send::<crate::search::SearchJob>();
}
