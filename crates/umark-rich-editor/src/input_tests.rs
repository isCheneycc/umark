use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AppContext as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext};
use umark_document::{
    AnchorBias, DocumentBuffer, DocumentMetadata, EditKind, EditTransaction, HistoryDirection,
    LineEnding, Selection, SourceSpan, TextAnchor, TextEdit, TextEncoding, Utf8Bom, Utf8Offset,
};
use umark_markdown::{MarkdownOptions, ParsedDocument, parse_snapshot};

use crate::formatting::{
    FormattingCommand, FormattingDecision, FormattingPlanner, PendingCompositionPreparation,
    PendingFormatInputKind, apply_inline_projection_patch,
};
use crate::input::{RichInputError, RichInputOutcome};
use crate::pending_format::{
    PendingInlineFormat, PendingInlineFormatKind, PendingInlineFormatPhase,
};
use crate::projection::{RichBlockKind, RichProjection};
use crate::reconciliation::{
    OptimisticProjectionOutcome, apply_heading_trigger, apply_optimistic_edit,
    apply_optimistic_edit_with_evidence,
};

fn layout_block(
    block_index: usize,
    origin_y: f32,
    height: f32,
) -> crate::editor_state::LaidOutRichBlock {
    crate::editor_state::LaidOutRichBlock {
        block_index,
        source_span: SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(0))
            .unwrap_or_else(|error| panic!("test source span: {error}")),
        visual_utf8_start: crate::visual_text_index::VisualUtf8Offset::new(0),
        visual_utf16_start: crate::visual_text_index::VisualUtf16Offset::new(0),
        visual_utf16_end: crate::visual_text_index::VisualUtf16Offset::new(0),
        origin: gpui::point(gpui::px(0.0), gpui::px(origin_y)),
        height: gpui::px(height),
        lines: Vec::new(),
    }
}

#[test]
fn rich_editor_uses_the_exact_16_pixel_default_body_font() {
    let theme = umark_theme::umark_light();
    assert_eq!(
        crate::editor::rich_font_size(&theme.typography.markdown.paragraph),
        gpui::px(16.0)
    );
    assert_eq!(
        crate::editor::metrics_for_block(&theme, RichBlockKind::Paragraph).size_points,
        16.0
    );
}

#[test]
fn focused_multiline_measurement_reflows_following_blocks_without_overlap() {
    let mut viewport = crate::virtualization::BlockViewportIndex::with_estimate(3, 30.0)
        .unwrap_or_else(|error| panic!("test viewport: {error}"));
    let mut layouts = vec![
        layout_block(0, 0.0, 30.0),
        layout_block(1, 30.0, 100.0),
        layout_block(2, 60.0, 30.0),
    ];
    assert!(!crate::editor::mounted_layouts_do_not_overlap(&layouts));
    assert_eq!(
        viewport.set_measured_heights(&[(0, 30.0), (1, 100.0), (2, 30.0)]),
        Ok(true)
    );
    crate::editor::align_layouts_to_measured_prefix(
        &mut layouts,
        &viewport,
        gpui::Bounds::new(
            gpui::point(gpui::px(0.0), gpui::px(0.0)),
            gpui::size(gpui::px(800.0), gpui::px(600.0)),
        ),
        gpui::Pixels::ZERO,
    );
    assert_eq!(layouts[1].origin.y + layouts[1].height, layouts[2].origin.y);
    assert!(crate::editor::mounted_layouts_do_not_overlap(&layouts));
}

#[test]
fn focused_hit_geometry_prefers_the_deepest_exact_row_and_rejects_gaps() {
    let outer = crate::focused_syntax::FocusedSyntaxHitTarget {
        owner_block_index: 0,
        source_span: SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(20))
            .unwrap_or_else(|error| panic!("outer hit span: {error}")),
        unit_kind: crate::focused_syntax::FocusedSyntaxUnitKind::ListItem,
        depth: 1,
        bounds: gpui::Bounds::new(
            gpui::point(gpui::px(20.0), gpui::px(20.0)),
            gpui::size(gpui::px(400.0), gpui::px(24.0)),
        ),
    };
    let inner = crate::focused_syntax::FocusedSyntaxHitTarget {
        owner_block_index: 0,
        source_span: SourceSpan::try_new(Utf8Offset::new(4), Utf8Offset::new(12))
            .unwrap_or_else(|error| panic!("inner hit span: {error}")),
        unit_kind: crate::focused_syntax::FocusedSyntaxUnitKind::ListItem,
        depth: 2,
        bounds: outer.bounds,
    };
    let targets = [outer, inner];
    assert_eq!(
        crate::editor::focused_syntax_hit_target_for_point(
            &targets,
            gpui::point(gpui::px(390.0), gpui::px(32.0)),
        )
        .map(|target| target.source_span),
        Some(inner.source_span)
    );
    assert!(
        crate::editor::focused_syntax_hit_target_for_point(
            &targets,
            gpui::point(gpui::px(390.0), gpui::px(45.0)),
        )
        .is_none()
    );
}

fn parse(document: &DocumentBuffer) -> ParsedDocument {
    match parse_snapshot(&document.snapshot(), &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("test markdown must parse: {error}"),
    }
}

fn project(document: &DocumentBuffer) -> RichProjection {
    match RichProjection::build(document, &parse(document)) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection must build: {error}"),
    }
}

fn collapsed(offset: usize) -> Selection {
    Selection::collapsed_at(Utf8Offset::new(offset), AnchorBias::After)
}

fn transaction_parts(
    outcome: RichInputOutcome,
) -> (
    umark_document::SourceSpan,
    umark_document::TransactionOutcome,
) {
    match outcome {
        RichInputOutcome::Transaction {
            edited_before,
            outcome,
            ..
        } => (edited_before, *outcome),
        other => panic!("expected transaction outcome, got {other:?}"),
    }
}

fn apply_platform_outcome(
    projection: &RichProjection,
    document: &DocumentBuffer,
    outcome: RichInputOutcome,
) -> OptimisticProjectionOutcome {
    match outcome {
        RichInputOutcome::Transaction {
            evidence, outcome, ..
        } => match apply_optimistic_edit_with_evidence(projection, document, evidence, &outcome) {
            Ok(value) => value,
            Err(error) => panic!("optimistic input outcome: {error}"),
        },
        other => panic!("expected transaction outcome, got {other:?}"),
    }
}

fn formatting_plan(decision: FormattingDecision) -> crate::formatting::FormattingPlan {
    match decision {
        FormattingDecision::Applicable(plan) => plan,
        other => panic!("expected applicable formatting plan, got {other:?}"),
    }
}

fn apply_rich_input_outcome(
    projection: &RichProjection,
    document: &DocumentBuffer,
    outcome: RichInputOutcome,
) -> (RichProjection, Selection, Option<PendingInlineFormat>) {
    let RichInputOutcome::Transaction {
        evidence,
        inline_patch,
        pending_after,
        outcome,
        ..
    } = outcome
    else {
        panic!("expected rich transaction outcome")
    };
    let selection = outcome.selection_after();
    let optimistic = match inline_patch {
        Some(patch) => apply_inline_projection_patch(projection, document, &patch, &outcome),
        None => apply_optimistic_edit_with_evidence(projection, document, evidence, &outcome),
    };
    let projection = match optimistic {
        Ok(value) => value.into_projection(),
        Err(error) => panic!("rich optimistic outcome: {error}"),
    };
    (projection, selection, pending_after)
}

fn projected_text(projection: &RichProjection, document: &DocumentBuffer) -> String {
    let range = match crate::visual_text_index::VisualRange::try_new(
        crate::visual_text_index::VisualUtf16Offset::new(0),
        projection.visual_index().len_utf16(),
    ) {
        Ok(range) => range,
        Err(error) => panic!("test visual range: {error}"),
    };
    match projection.text_for_visual_utf16_range(document, range) {
        Ok(text) => text,
        Err(error) => panic!("test projected text: {error}"),
    }
}

fn projected_block_text(
    projection: &RichProjection,
    document: &DocumentBuffer,
    block_index: usize,
) -> String {
    let block = projection
        .block(block_index)
        .unwrap_or_else(|| panic!("test block {block_index}"));
    let end = block
        .visual_map
        .len_utf8()
        .get()
        .saturating_sub(usize::from(block.visual_map.has_block_separator()));
    let range = crate::visual_text_index::VisualRange::try_new(
        crate::visual_text_index::VisualUtf8Offset::new(0),
        crate::visual_text_index::VisualUtf8Offset::new(end),
    )
    .unwrap_or_else(|error| panic!("test block visual range: {error}"));
    block
        .visual_map
        .text_for_utf8_range(document, range)
        .unwrap_or_else(|error| panic!("test block text: {error}"))
}

fn source_line_for_offset(source: &str, offset: Utf8Offset) -> usize {
    source.as_bytes()[..offset.get()]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count()
}

#[gpui::test]
fn vertical_navigation_crosses_fenced_code_chrome_in_both_directions(cx: &mut TestAppContext) {
    for line_ending in ["\n", "\r\n"] {
        let source = format!(
            "above{0}{0}```rust{0}first line{0}second line{0}```{0}{0}below",
            line_ending
        );
        let first = source
            .find("first line")
            .unwrap_or_else(|| panic!("first code line"));
        let second = source
            .find("second line")
            .unwrap_or_else(|| panic!("second code line"));
        let below = source.find("below").unwrap_or_else(|| panic!("below code"));
        let above_end = "above".len();
        let (editor, window_cx) = cx.add_window_view(|window, cx| {
            let document = cx.new(|_| DocumentBuffer::from_text(source.as_str()));
            let parsed = Arc::new(parse(document.read(cx)));
            crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
                .unwrap_or_else(|error| panic!("vertical code editor: {error}"))
        });
        window_cx.update(|window, cx| window.draw(cx).clear(cx));
        window_cx.update(|window, cx| window.draw(cx).clear(cx));

        editor.update_in(window_cx, |editor, window, cx| {
            editor
                .set_selection(collapsed(above_end), cx)
                .unwrap_or_else(|error| panic!("set paragraph selection: {error}"));
            editor.move_vertical(true, false, window, cx);
        });
        let down = editor.read_with(window_cx, |editor, _| editor.selection().head.offset);
        assert_eq!(
            source_line_for_offset(&source, down),
            source_line_for_offset(&source, Utf8Offset::new(first)),
            "ArrowDown must enter the first code content row for {line_ending:?}"
        );
        editor.read_with(window_cx, |editor, cx| {
            let focused = editor
                .focused_syntax_region()
                .unwrap_or_else(|| panic!("ArrowDown must reveal fenced-code source"));
            assert_eq!(
                focused.unit_kind,
                crate::focused_syntax::FocusedSyntaxUnitKind::FencedCode
            );
            assert!(
                projected_block_text(
                    editor.projection().unwrap_or_else(|| panic!("projection")),
                    editor.document().read(cx),
                    focused.block_index(),
                )
                .starts_with("```rust")
            );
        });

        editor.update_in(window_cx, |editor, window, cx| {
            editor
                .set_selection(collapsed(below), cx)
                .unwrap_or_else(|error| panic!("set following paragraph selection: {error}"));
            editor.move_vertical(false, false, window, cx);
        });
        let up = editor.read_with(window_cx, |editor, _| editor.selection().head.offset);
        assert_eq!(
            source_line_for_offset(&source, up),
            source_line_for_offset(&source, Utf8Offset::new(second)),
            "ArrowUp must enter the final code content row for {line_ending:?}"
        );
        assert!(editor.read_with(window_cx, |editor, _| {
            editor.focused_syntax_region().is_some_and(|focused| {
                focused.unit_kind == crate::focused_syntax::FocusedSyntaxUnitKind::FencedCode
            })
        }));
    }
}

#[gpui::test]
fn vertical_navigation_into_a_heading_reveals_its_source(cx: &mut TestAppContext) {
    let source = "paragraph\n\n## Heading\n";
    let heading = source
        .find("Heading")
        .unwrap_or_else(|| panic!("heading needle"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("heading keyboard editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed("paragraph".len()), cx)
            .unwrap_or_else(|error| panic!("set paragraph selection: {error}"));
        assert!(editor.focused_syntax_region().is_none());
        editor.move_vertical(true, false, window, cx);
    });

    editor.read_with(window_cx, |editor, cx| {
        assert_eq!(
            source_line_for_offset(source, editor.selection().head.offset),
            source_line_for_offset(source, Utf8Offset::new(heading)),
            "ArrowDown must enter the heading line"
        );
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("ArrowDown into a heading must reveal source"));
        assert_eq!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::Heading
        );
        assert!(
            projected_block_text(
                editor.projection().unwrap_or_else(|| panic!("projection")),
                editor.document().read(cx),
                focused.block_index(),
            )
            .starts_with("##")
        );
    });
}

#[gpui::test]
fn vertical_navigation_into_a_thematic_break_reveals_its_source(cx: &mut TestAppContext) {
    let source = "above\n\n---\n\nbelow";
    let marker = source
        .find("---")
        .unwrap_or_else(|| panic!("thematic marker"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("thematic keyboard editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed("above".len()), cx)
            .unwrap_or_else(|error| panic!("set paragraph selection: {error}"));
        editor.move_vertical(true, false, window, cx);
    });

    editor.read_with(window_cx, |editor, cx| {
        assert_eq!(
            source_line_for_offset(source, editor.selection().head.offset),
            source_line_for_offset(source, Utf8Offset::new(marker)),
            "ArrowDown must enter the thematic-break line"
        );
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("ArrowDown onto a divider must reveal ---"));
        assert_eq!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak
        );
        assert_eq!(
            projected_block_text(
                editor.projection().unwrap_or_else(|| panic!("projection")),
                editor.document().read(cx),
                focused.block_index(),
            ),
            "---"
        );
    });
}

#[gpui::test]
fn horizontal_navigation_into_a_thematic_break_reveals_its_source(cx: &mut TestAppContext) {
    let source = "above\n\n---\n\nbelow";
    let marker = source
        .find("---")
        .unwrap_or_else(|| panic!("thematic marker"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("thematic horizontal editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.update(window_cx, |editor, cx| {
        editor
            .set_selection(collapsed("above".len()), cx)
            .unwrap_or_else(|error| panic!("set paragraph selection: {error}"));
        editor.move_horizontal(true, false, cx);
    });

    editor.read_with(window_cx, |editor, cx| {
        assert_eq!(
            editor.selection().head.offset,
            Utf8Offset::new(marker),
            "ArrowRight must land on the thematic-break marker"
        );
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("ArrowRight onto a divider must reveal ---"));
        assert_eq!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak
        );
        assert_eq!(
            projected_block_text(
                editor.projection().unwrap_or_else(|| panic!("projection")),
                editor.document().read(cx),
                focused.block_index(),
            ),
            "---"
        );
    });
}

#[gpui::test]
fn clicking_a_thematic_break_reveals_its_source_instead_of_selecting_the_divider(
    cx: &mut TestAppContext,
) {
    let source = "above\n\n---\n\nbelow";
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("thematic click editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    let point = editor.read_with(window_cx, |editor, _| {
        let projection = editor
            .projection()
            .unwrap_or_else(|| panic!("thematic click projection"));
        let block_index = projection
            .blocks()
            .iter()
            .position(|block| matches!(block.kind, RichBlockKind::ThematicBreak))
            .unwrap_or_else(|| panic!("thematic-break block"));
        let layout = editor
            .state_ref()
            .layouts
            .iter()
            .find(|layout| layout.block_index == block_index)
            .unwrap_or_else(|| panic!("mounted thematic-break layout"));
        let viewport = editor
            .viewport_bounds()
            .unwrap_or_else(|| panic!("mounted thematic-break viewport"));
        gpui::point(
            viewport.origin.x + viewport.size.width / 2.0,
            layout.origin.y + layout.height / 2.0,
        )
    });
    window_cx.simulate_click(point, Modifiers::default());

    editor.read_with(window_cx, |editor, cx| {
        let marker = source
            .find("---")
            .unwrap_or_else(|| panic!("thematic marker"));
        let focused = editor.focused_syntax_region().unwrap_or_else(|| {
            panic!(
                "clicking a divider must reveal ---; last_error={:?}",
                editor.last_error()
            )
        });
        assert_eq!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak
        );
        assert_eq!(
            editor.selection().head.offset,
            Utf8Offset::new(marker),
            "clicking a divider must place the caret on ---"
        );
        assert_eq!(
            projected_block_text(
                editor.projection().unwrap_or_else(|| panic!("projection")),
                editor.document().read(cx),
                focused.block_index(),
            ),
            "---"
        );
        assert!(
            editor.selection().is_collapsed(),
            "clicking a divider must not leave a whole-span selection overlay"
        );
    });
}

#[gpui::test]
fn arrow_down_from_the_blank_line_above_a_divider_enters_the_marker(cx: &mut TestAppContext) {
    let source = "above\n\n---\n\n## Heading\n";
    let marker = source
        .find("---")
        .unwrap_or_else(|| panic!("thematic marker"));
    let blank_above = marker
        .checked_sub(1)
        .unwrap_or_else(|| panic!("blank line above divider"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("blank-above thematic editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed(blank_above), cx)
            .unwrap_or_else(|error| panic!("set blank-line selection: {error}"));
        assert!(
            editor.focused_syntax_region().is_none(),
            "a caret above the divider must not reveal ---"
        );
        editor.move_vertical(true, false, window, cx);
    });

    editor.read_with(window_cx, |editor, cx| {
        assert_eq!(
            editor.selection().head.offset,
            Utf8Offset::new(marker),
            "ArrowDown from the blank line must land on ---"
        );
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("ArrowDown from the blank line must reveal ---"));
        assert_eq!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak
        );
        assert_eq!(
            projected_block_text(
                editor.projection().unwrap_or_else(|| panic!("projection")),
                editor.document().read(cx),
                focused.block_index(),
            ),
            "---"
        );
    });
}

#[gpui::test]
fn horizontal_navigation_into_rendered_inline_image_reveals_its_source(cx: &mut TestAppContext) {
    let source = "before ![alt](image.png) after";
    let image_start = source
        .find("![alt]")
        .unwrap_or_else(|| panic!("image start"));
    let image_end = source
        .find(") after")
        .map(|offset| offset + 1)
        .unwrap_or_else(|| panic!("image end"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("inline image editor: {error}"))
    });
    let (revision, undo_len) = editor.read_with(window_cx, |editor, cx| {
        (
            editor.document().read(cx).revision(),
            editor.document().read(cx).undo_history().undo_len(),
        )
    });

    editor.update(window_cx, |editor, cx| {
        editor
            .set_selection(collapsed(image_start), cx)
            .unwrap_or_else(|error| panic!("set image-edge selection: {error}"));
        assert!(editor.focused_syntax_region().is_none());
        editor.move_horizontal(true, false, cx);
    });

    editor.read_with(window_cx, |editor, cx| {
        assert_eq!(editor.selection().head.offset, Utf8Offset::new(image_end));
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("moving onto the rendered image must reveal source"));
        assert_eq!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::Paragraph
        );
        assert_eq!(
            projected_block_text(
                editor.projection().unwrap_or_else(|| panic!("projection")),
                editor.document().read(cx),
                focused.block_index(),
            ),
            source
        );
        assert_eq!(editor.document().read(cx).revision(), revision);
        assert_eq!(
            editor.document().read(cx).undo_history().undo_len(),
            undo_len
        );
    });
}

#[gpui::test]
fn vertical_navigation_crosses_empty_fenced_code_and_preserves_selection_anchor(
    cx: &mut TestAppContext,
) {
    let source = "above\n\n```text\n```\n\nbelow";
    let code_content = source
        .find("```text\n")
        .map(|start| start + "```text\n".len())
        .unwrap_or_else(|| panic!("empty code content"));
    let below = source.find("below").unwrap_or_else(|| panic!("below code"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("empty code editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed("above".len()), cx)
            .unwrap_or_else(|error| panic!("set selection above empty code: {error}"));
        editor.move_vertical(true, true, window, cx);
    });
    let extended = editor.read_with(window_cx, |editor, _| editor.selection());
    assert_eq!(extended.anchor.offset, Utf8Offset::new("above".len()));
    assert_eq!(extended.head.offset, Utf8Offset::new(code_content));

    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed(below), cx)
            .unwrap_or_else(|error| panic!("set selection below empty code: {error}"));
        editor.move_vertical(false, false, window, cx);
    });
    assert_eq!(
        editor.read_with(window_cx, |editor, _| editor.selection().head.offset),
        Utf8Offset::new(code_content)
    );
}

#[gpui::test]
fn vertical_navigation_stops_at_document_boundaries(cx: &mut TestAppContext) {
    let source = "first\n\n```\nbody\n```\n\nlast";
    let last = source
        .find("last")
        .unwrap_or_else(|| panic!("last paragraph"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("boundary navigation editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed(0), cx)
            .unwrap_or_else(|error| panic!("set first selection: {error}"));
        editor.move_vertical(false, false, window, cx);
    });
    assert_eq!(
        editor.read_with(window_cx, |editor, _| editor.selection().head.offset),
        Utf8Offset::new(0)
    );

    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed(last + "last".len()), cx)
            .unwrap_or_else(|error| panic!("set last selection: {error}"));
        editor.move_vertical(true, false, window, cx);
    });
    assert_eq!(
        editor.read_with(window_cx, |editor, _| editor.selection().head.offset),
        Utf8Offset::new(source.len())
    );
}

#[gpui::test]
fn vertical_navigation_uses_revealed_fence_rows_without_skipping_code_content(
    cx: &mut TestAppContext,
) {
    let source = "```rust\nfirst\nsecond\n```";
    let first = source.find("first").unwrap_or_else(|| panic!("first line"));
    let second = source
        .find("second")
        .unwrap_or_else(|| panic!("second line"));
    let closing = source
        .rfind("```")
        .unwrap_or_else(|| panic!("closing fence"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("revealed code editor: {error}"))
    });
    editor.update(window_cx, |editor, cx| {
        assert!(matches!(
            editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(first)), cx),
            Ok(true)
        ));
        editor
            .set_selection(collapsed(0), cx)
            .unwrap_or_else(|error| panic!("set opening fence selection: {error}"));
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.update_in(window_cx, |editor, window, cx| {
        editor.move_vertical(true, false, window, cx);
    });
    let down = editor.read_with(window_cx, |editor, _| editor.selection().head.offset);
    assert_eq!(
        source_line_for_offset(source, down),
        source_line_for_offset(source, Utf8Offset::new(first))
    );

    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed(closing), cx)
            .unwrap_or_else(|error| panic!("set closing fence selection: {error}"));
        editor.move_vertical(false, false, window, cx);
    });
    let up = editor.read_with(window_cx, |editor, _| editor.selection().head.offset);
    assert_eq!(
        source_line_for_offset(source, up),
        source_line_for_offset(source, Utf8Offset::new(second))
    );
}

#[gpui::test]
fn focused_caret_blinks_on_a_native_half_second_cadence(cx: &mut TestAppContext) {
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text("alpha"));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("caret editor: {error}"))
    });
    editor.update(cx, |editor, cx| {
        editor.start_caret_blinking_for_test(cx);
    });
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.caret_blink_state_for_test()),
        (true, true)
    );

    cx.background_executor
        .advance_clock(Duration::from_millis(499));
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.caret_blink_state_for_test()),
        (true, true)
    );

    cx.background_executor
        .advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.caret_blink_state_for_test()),
        (true, false)
    );

    cx.background_executor
        .advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.caret_blink_state_for_test()),
        (true, true)
    );
}

#[gpui::test]
fn focused_syntax_reveals_exact_markdown_and_restores_rich_without_history(
    cx: &mut TestAppContext,
) {
    let source = "## 标题 😀\n\nThis is **bold** and [link](dest).\n";
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("focused source editor: {error}"))
    });
    let (revision, undo_len) = editor.read_with(cx, |editor, cx| {
        (
            editor.document().read(cx).revision(),
            editor.document().read(cx).undo_history().undo_len(),
        )
    });
    let anchors = [
        source.find("标题").unwrap_or_else(|| panic!("heading")),
        source.find("This").unwrap_or_else(|| panic!("paragraph")),
    ];

    for (position, anchor) in anchors.into_iter().enumerate() {
        editor.update(cx, |editor, cx| {
            let classification = editor.projection().and_then(|projection| {
                let index = projection.block_for_source(Utf8Offset::new(anchor))?;
                let block = projection.block(index)?;
                Some((index, block.kind, block.editability))
            });
            let focused_result =
                editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(anchor)), cx);
            assert!(
                matches!(focused_result, Ok(true)),
                "focus result for block {position} {classification:?}: {focused_result:?}"
            );
            let focused = editor
                .focused_syntax_region()
                .unwrap_or_else(|| panic!("focused block {position}"));
            assert_eq!(focused.revision, revision);
            let projection = editor
                .projection()
                .unwrap_or_else(|| panic!("focused projection"));
            assert_eq!(
                projected_block_text(
                    projection,
                    editor.document().read(cx),
                    focused.block_index()
                ),
                editor
                    .document()
                    .read(cx)
                    .slice_to_string(focused.source_span)
                    .unwrap_or_else(|error| panic!("focused source slice: {error}"))
            );
        });
    }

    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.clear_focused_syntax(cx), Ok(true)));
        assert!(editor.focused_syntax_region().is_none());
        let heading = editor
            .projection()
            .map(|projection| projected_block_text(projection, editor.document().read(cx), 0))
            .unwrap_or_else(|| panic!("restored projection"));
        assert_eq!(heading, "标题 😀");
    });
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.document().read(cx).revision(), revision);
        assert_eq!(
            editor.document().read(cx).undo_history().undo_len(),
            undo_len
        );
    });
}

#[gpui::test]
fn focused_syntax_reveals_lossless_list_quote_and_code_markers(cx: &mut TestAppContext) {
    for (source, anchor_text) in [
        ("- item\n", "item"),
        ("> quote\n", "quote"),
        ("```rust\nlet x = 1;\n```\n", "let x"),
    ] {
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let document = cx.new(|_| DocumentBuffer::from_text(source));
            let parsed = Arc::new(parse(document.read(cx)));
            crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
                .unwrap_or_else(|error| panic!("focused marker editor: {error}"))
        });
        editor.update(cx, |editor, cx| {
            let anchor = source
                .find(anchor_text)
                .unwrap_or_else(|| panic!("marker source anchor"));
            assert!(matches!(
                editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(anchor)), cx),
                Ok(true)
            ));
            let focused = editor
                .focused_syntax_region()
                .unwrap_or_else(|| panic!("focused marker block"));
            let block = editor
                .projection()
                .and_then(|projection| projection.block(focused.block_index()))
                .unwrap_or_else(|| panic!("focused marker projection"));
            assert_eq!(
                projected_block_text(
                    editor.projection().unwrap_or_else(|| panic!("projection")),
                    editor.document().read(cx),
                    focused.block_index(),
                ),
                source.trim_end_matches('\n')
            );
            assert!(
                block
                    .style_runs
                    .iter()
                    .any(|run| run.kind == crate::projection::RichStyleKind::SyntaxMarker)
            );
        });
    }
}

#[gpui::test]
fn focused_syntax_switches_between_items_in_one_list_without_history(cx: &mut TestAppContext) {
    let source = "- first\n- second\n";
    let first = source.find("first").unwrap_or_else(|| panic!("first item"));
    let second = source
        .find("second")
        .unwrap_or_else(|| panic!("second item"));
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("focused list switch editor: {error}"))
    });
    let (revision, undo_len) = editor.read_with(cx, |editor, cx| {
        (
            editor.document().read(cx).revision(),
            editor.document().read(cx).undo_history().undo_len(),
        )
    });

    editor.update(cx, |editor, cx| {
        assert!(matches!(
            editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(first)), cx),
            Ok(true)
        ));
        let active = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("first focused item"));
        assert!(
            active
                .source_span
                .contains_inclusive_end(Utf8Offset::new(first))
        );
        assert!(
            !active
                .source_span
                .contains_inclusive_end(Utf8Offset::new(second))
        );

        assert!(matches!(
            editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(second)), cx),
            Ok(true)
        ));
        let active = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("second focused item"));
        assert_eq!(active.unit_kind, crate::FocusedSyntaxUnitKind::ListItem);
        assert!(
            active
                .source_span
                .contains_inclusive_end(Utf8Offset::new(second))
        );
        assert!(
            !active
                .source_span
                .contains_inclusive_end(Utf8Offset::new(first))
        );
        let text = projected_block_text(
            editor
                .projection()
                .unwrap_or_else(|| panic!("list projection")),
            editor.document().read(cx),
            active.block_index(),
        );
        assert!(text.contains("• first"));
        assert!(text.contains("- second"));
    });
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.document().read(cx).revision(), revision);
        assert_eq!(
            editor.document().read(cx).undo_history().undo_len(),
            undo_len
        );
    });
}

#[gpui::test]
fn caret_leaving_a_list_item_restores_its_native_bullet(cx: &mut TestAppContext) {
    let source = "Hero requirements:\n\n- first\n- second\n";
    let first = source.find("first").unwrap_or_else(|| panic!("first item"));
    let list_start = source
        .find("- first")
        .unwrap_or_else(|| panic!("first marker"));
    let paragraph_end = source.find('\n').unwrap_or_else(|| panic!("paragraph end"));
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("blank separator editor: {error}"))
    });
    editor.update(cx, |editor, cx| {
        assert!(matches!(
            editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(first)), cx),
            Ok(true)
        ));
        assert!(editor.focused_syntax_region().is_some_and(|focused| {
            focused.unit_kind == crate::FocusedSyntaxUnitKind::ListItem
        }));
        let changed = editor.set_selection(
            Selection::collapsed(TextAnchor::after(Utf8Offset::new(paragraph_end))),
            cx,
        );
        assert!(matches!(changed, Ok(true)), "caret move: {changed:?}");
        assert!(editor.focused_syntax_region().is_none());
        let list_block = editor
            .projection()
            .and_then(|projection| projection.block_for_source(Utf8Offset::new(list_start)))
            .unwrap_or_else(|| panic!("restored list block"));
        let text = projected_block_text(
            editor
                .projection()
                .unwrap_or_else(|| panic!("restored projection")),
            editor.document().read(cx),
            list_block,
        );
        assert!(text.contains("• first"));
        assert!(!text.contains("- first"));
    });
}

#[gpui::test]
fn focused_syntax_marker_edit_reconciles_and_undo_restores_one_transaction(
    cx: &mut TestAppContext,
) {
    let source = "This is **bold** and [link](dest).";
    let bold_start = source.find("bold").unwrap_or_else(|| panic!("bold"));
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("focused edit editor: {error}"))
    });
    let events = Rc::new(RefCell::new(Vec::new()));
    editor.update(cx, {
        let events = Rc::clone(&events);
        move |_, cx| {
            cx.subscribe(
                &cx.entity(),
                move |_, _, event: &crate::RichEditorEvent, _| {
                    events.borrow_mut().push(event.clone());
                },
            )
            .detach();
        }
    });

    editor.update(cx, |editor, cx| {
        assert!(matches!(
            editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(bold_start)), cx),
            Ok(true)
        ));
        let selection = crate::selection::from_ordered_span(
            SourceSpan::try_new(
                Utf8Offset::new(bold_start),
                Utf8Offset::new(bold_start + "bold".len()),
            )
            .unwrap_or_else(|error| panic!("bold span: {error}")),
            false,
            AnchorBias::Before,
            AnchorBias::After,
        );
        let visual = editor
            .projection()
            .unwrap_or_else(|| panic!("focused edit projection"))
            .source_selection_to_visual_utf16(editor.document().read(cx), selection)
            .unwrap_or_else(|error| panic!("focused edit visual: {error}"));
        editor.replace_committed(Some(visual.start().get()..visual.end().get()), "中文", cx);
    });
    editor.read_with(cx, |editor, cx| {
        assert_eq!(
            editor.document().read(cx).materialize_text(),
            "This is **中文** and [link](dest)."
        );
        assert_eq!(editor.document().read(cx).undo_history().undo_len(), 1);
        assert!(editor.focused_syntax_region().is_some());
    });
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, crate::RichEditorEvent::RequestReparse { .. }))
    );

    let parsed = editor.read_with(cx, |editor, cx| Arc::new(parse(editor.document().read(cx))));
    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.set_parsed_document(parsed, cx), Ok(true)));
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("focused block after parse"));
        assert_eq!(
            projected_block_text(
                editor.projection().unwrap_or_else(|| panic!("projection")),
                editor.document().read(cx),
                focused.block_index(),
            ),
            "This is **中文** and [link](dest)."
        );
        editor.undo(cx);
    });
    let parsed = editor.read_with(cx, |editor, cx| Arc::new(parse(editor.document().read(cx))));
    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.set_parsed_document(parsed, cx), Ok(true)));
    });
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.document().read(cx).materialize_text(), source);
        assert!(editor.focused_syntax_region().is_some());
    });
}

#[gpui::test]
fn focused_syntax_ime_cancel_and_commit_keep_exact_candidate_geometry(cx: &mut TestAppContext) {
    let source = "段落";
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("focused IME editor: {error}"))
    });
    editor.update(cx, |editor, cx| {
        assert!(matches!(
            editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(source.len())), cx),
            Ok(true)
        ));
        let visual = editor
            .projection()
            .unwrap_or_else(|| panic!("focused IME projection"))
            .source_anchor_to_visual_utf16(
                editor.document().read(cx),
                TextAnchor::after(Utf8Offset::new(source.len())),
            )
            .unwrap_or_else(|error| panic!("focused IME caret: {error}"));
        editor.replace_marked(Some(visual.get()..visual.get()), "中文", Some(2..2), cx);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let candidate = editor.update_in(cx, |editor, window, cx| {
        let visual = editor
            .projection()
            .and_then(|projection| {
                projection
                    .source_anchor_to_visual_utf16(
                        editor.document().read(cx),
                        editor.selection().head,
                    )
                    .ok()
            })
            .unwrap_or_else(|| panic!("focused IME marked caret"));
        editor.candidate_bounds(
            visual,
            gpui::Bounds::new(
                gpui::point(gpui::px(0.0), gpui::px(0.0)),
                gpui::size(gpui::px(400.0), gpui::px(240.0)),
            ),
            window,
            cx,
        )
    });
    assert!(candidate.is_some());
    editor.update(cx, |editor, cx| editor.replace_marked(None, "", None, cx));
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.document().read(cx).materialize_text(), source);
        assert!(editor.document().read(cx).composition().is_none());
        assert_eq!(editor.document().read(cx).undo_history().undo_len(), 0);
    });
    editor.update(cx, |editor, cx| {
        let visual = editor
            .projection()
            .unwrap_or_else(|| panic!("focused IME commit projection"))
            .source_anchor_to_visual_utf16(
                editor.document().read(cx),
                TextAnchor::after(Utf8Offset::new(source.len())),
            )
            .unwrap_or_else(|error| panic!("focused IME commit caret: {error}"));
        editor.replace_marked(Some(visual.get()..visual.get()), "中", Some(1..1), cx);
        editor.commit_composition(None, "中文", cx);
    });
    editor.read_with(cx, |editor, cx| {
        assert_eq!(
            editor.document().read(cx).materialize_text(),
            format!("{source}中文")
        );
        assert!(editor.document().read(cx).composition().is_none());
        assert_eq!(editor.document().read(cx).undo_history().undo_len(), 1);
    });
    let parsed = editor.read_with(cx, |editor, cx| Arc::new(parse(editor.document().read(cx))));
    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.set_parsed_document(parsed, cx), Ok(true)));
        editor.undo(cx);
    });
    let parsed = editor.read_with(cx, |editor, cx| Arc::new(parse(editor.document().read(cx))));
    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.set_parsed_document(parsed, cx), Ok(true)));
    });
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.document().read(cx).materialize_text(), source);
        assert!(editor.focused_syntax_region().is_some());
    });
    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.clear_focused_syntax(cx), Ok(true)));
    });
}

#[gpui::test]
fn focused_syntax_rejects_stale_parse_and_exits_when_the_block_becomes_raw(
    cx: &mut TestAppContext,
) {
    let source = "plain paragraph";
    let stale = {
        let document = DocumentBuffer::from_text(source);
        Arc::new(parse(&document))
    };
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        crate::editor::RichEditor::new(
            document,
            Arc::clone(&stale),
            umark_theme::umark_light(),
            window,
            cx,
        )
        .unwrap_or_else(|error| panic!("focused stale editor: {error}"))
    });
    editor.update(cx, |editor, cx| {
        assert!(matches!(
            editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(1)), cx),
            Ok(true)
        ));
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("focused stale block"));
        let visual = editor
            .projection()
            .unwrap_or_else(|| panic!("focused stale projection"))
            .source_selection_to_visual_utf16(
                editor.document().read(cx),
                crate::selection::from_ordered_span(
                    focused.source_span,
                    false,
                    AnchorBias::Before,
                    AnchorBias::After,
                ),
            )
            .unwrap_or_else(|error| panic!("focused raw replacement range: {error}"));
        editor.replace_committed(
            Some(visual.start().get()..visual.end().get()),
            "<div>raw</div>",
            cx,
        );
        assert!(matches!(
            editor.set_parsed_document(Arc::clone(&stale), cx),
            Err(crate::RichEditorError::Projection(
                crate::projection::ProjectionError::RevisionMismatch { .. }
            ))
        ));
        assert!(editor.focused_syntax_region().is_some());
    });
    let accepted = editor.read_with(cx, |editor, cx| Arc::new(parse(editor.document().read(cx))));
    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.set_parsed_document(accepted, cx), Ok(true)));
        assert!(editor.focused_syntax_region().is_none());
        assert!(matches!(
            editor
                .projection()
                .and_then(|projection| projection.block(0))
                .map(|block| block.kind),
            Some(RichBlockKind::Raw(_))
        ));
    });
}

#[gpui::test]
fn focused_syntax_rejects_table_and_raw_blocks_without_implicit_split_requests(
    cx: &mut TestAppContext,
) {
    for source in [
        "| A |\n|---|\n| B |",
        "<div>raw</div>",
        "---\ntitle: x\n---",
        "```mermaid\ngraph TD\n```",
        "```plantuml\nAlice -> Bob\n```",
        "> first\nlazy continuation\n",
        "Heading\n---\n",
    ] {
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let document = cx.new(|_| DocumentBuffer::from_text(source));
            let parsed = Arc::new(parse(document.read(cx)));
            crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
                .unwrap_or_else(|error| panic!("unsupported focused source editor: {error}"))
        });
        let split_requests = Rc::new(Cell::new(0_usize));
        editor.update(cx, {
            let split_requests = Rc::clone(&split_requests);
            move |_, cx| {
                cx.subscribe(
                    &cx.entity(),
                    move |_, _, event: &crate::RichEditorEvent, _| {
                        if matches!(event, crate::RichEditorEvent::RequestEditInSplit { .. }) {
                            split_requests.set(split_requests.get() + 1);
                        }
                    },
                )
                .detach();
            }
        });
        editor.update(cx, |editor, cx| {
            let result = editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(0)), cx);
            assert!(
                matches!(
                    result,
                    Err(crate::RichEditorError::UnsupportedStructure { .. })
                ),
                "unsupported focused source fixture {source:?}: {result:?}"
            );
            assert!(editor.focused_syntax_region().is_none());
        });
        assert_eq!(split_requests.get(), 0);
        editor.update(cx, |editor, cx| editor.request_edit_in_split(cx));
        assert_eq!(split_requests.get(), 1);
    }
}

#[gpui::test]
fn focused_syntax_rejects_a_giant_block_without_mounting_a_second_editor(cx: &mut TestAppContext) {
    let source = "x".repeat(crate::virtualization::MAX_INTERACTIVE_BLOCK_BYTES + 1);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(&source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("giant focused source editor: {error}"))
    });
    let split_requests = Rc::new(Cell::new(0_usize));
    editor.update(cx, {
        let split_requests = Rc::clone(&split_requests);
        move |_, cx| {
            cx.subscribe(
                &cx.entity(),
                move |_, _, event: &crate::RichEditorEvent, _| {
                    if matches!(event, crate::RichEditorEvent::RequestEditInSplit { .. }) {
                        split_requests.set(split_requests.get() + 1);
                    }
                },
            )
            .detach();
        }
    });
    editor.update(cx, |editor, cx| {
        assert!(matches!(
            editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(0)), cx),
            Err(crate::RichEditorError::UnsupportedStructure { .. })
        ));
        assert!(editor.focused_syntax_region().is_none());
    });
    assert_eq!(split_requests.get(), 0);
}

#[gpui::test]
fn fifty_single_clicks_on_list_rows_and_empty_space_never_request_split(cx: &mut TestAppContext) {
    let source = "- first item\n- second item\n";
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("list pointer editor: {error}"))
    });
    let split_requests = Rc::new(Cell::new(0_usize));
    editor.update(cx, {
        let split_requests = Rc::clone(&split_requests);
        move |_, cx| {
            cx.subscribe(
                &cx.entity(),
                move |_, _, event: &crate::RichEditorEvent, _| {
                    if matches!(event, crate::RichEditorEvent::RequestEditInSplit { .. }) {
                        split_requests.set(split_requests.get() + 1);
                    }
                },
            )
            .detach();
        }
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let (row_point, empty_point, revision, undo_len) = editor.read_with(cx, |editor, cx| {
        let row = editor
            .state_ref()
            .focused_syntax_hit_targets
            .first()
            .unwrap_or_else(|| panic!("mounted list-row hit target"));
        let viewport = editor
            .viewport_bounds()
            .unwrap_or_else(|| panic!("mounted list viewport"));
        (
            gpui::point(
                row.bounds.origin.x + row.bounds.size.width - gpui::px(4.0),
                row.bounds.origin.y + row.bounds.size.height / 2.0,
            ),
            gpui::point(
                viewport.origin.x + viewport.size.width / 2.0,
                viewport.origin.y + viewport.size.height - gpui::px(8.0),
            ),
            editor.document().read(cx).revision(),
            editor.document().read(cx).undo_history().undo_len(),
        )
    });

    for index in 0..50 {
        cx.simulate_click(
            if index % 2 == 0 {
                row_point
            } else {
                empty_point
            },
            Modifiers::default(),
        );
    }

    assert_eq!(split_requests.get(), 0);
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.document().read(cx).revision(), revision);
        assert_eq!(
            editor.document().read(cx).undo_history().undo_len(),
            undo_len
        );
    });
}

#[gpui::test]
fn list_row_end_click_activates_only_the_row_containing_the_selection_head(
    cx: &mut TestAppContext,
) {
    let source = "- first item\n- second item\n";
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("list boundary editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    let (first_point, first_span) = editor.read_with(window_cx, |editor, _| {
        let mut rows = editor
            .state_ref()
            .focused_syntax_hit_targets
            .iter()
            .filter(|target| target.unit_kind == crate::FocusedSyntaxUnitKind::ListItem)
            .collect::<Vec<_>>();
        rows.sort_by_key(|target| target.source_span.start());
        let first = rows
            .first()
            .unwrap_or_else(|| panic!("first mounted list row"));
        (
            gpui::point(
                first.bounds.origin.x + first.bounds.size.width - gpui::px(2.0),
                first.bounds.origin.y + first.bounds.size.height / 2.0,
            ),
            first.source_span,
        )
    });
    window_cx.simulate_click(first_point, Modifiers::default());
    editor.read_with(window_cx, |editor, _| {
        assert_eq!(
            editor
                .focused_syntax_region()
                .map(|focused| focused.source_span),
            Some(first_span),
            "a caret at the first row end must not reveal the next marker"
        );
    });

    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    let (second_point, second_span) = editor.read_with(window_cx, |editor, _| {
        let mut rows = editor
            .state_ref()
            .focused_syntax_hit_targets
            .iter()
            .filter(|target| target.unit_kind == crate::FocusedSyntaxUnitKind::ListItem)
            .collect::<Vec<_>>();
        rows.sort_by_key(|target| target.source_span.start());
        let second = rows
            .get(1)
            .unwrap_or_else(|| panic!("second mounted list row"));
        (
            gpui::point(
                second.bounds.origin.x + second.bounds.size.width - gpui::px(2.0),
                second.bounds.origin.y + second.bounds.size.height / 2.0,
            ),
            second.source_span,
        )
    });
    window_cx.simulate_click(second_point, Modifiers::default());
    editor.read_with(window_cx, |editor, _| {
        assert_eq!(
            editor
                .focused_syntax_region()
                .map(|focused| focused.source_span),
            Some(second_span)
        );
    });
}

#[gpui::test]
fn structured_single_clicks_select_and_only_double_click_requests_split(cx: &mut TestAppContext) {
    for source in [
        "| A |\n|---|\n| B |\n",
        "<div>raw</div>\n",
        "```mermaid\ngraph TD\n```\n",
    ] {
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let document = cx.new(|_| DocumentBuffer::from_text(source));
            let parsed = Arc::new(parse(document.read(cx)));
            crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
                .unwrap_or_else(|error| panic!("structured pointer editor: {error}"))
        });
        let split_requests = Rc::new(Cell::new(0_usize));
        editor.update(cx, {
            let split_requests = Rc::clone(&split_requests);
            move |_, cx| {
                cx.subscribe(
                    &cx.entity(),
                    move |_, _, event: &crate::RichEditorEvent, _| {
                        if matches!(event, crate::RichEditorEvent::RequestEditInSplit { .. }) {
                            split_requests.set(split_requests.get() + 1);
                        }
                    },
                )
                .detach();
            }
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let (point, revision, undo_len) = editor.read_with(cx, |editor, cx| {
            let layout = editor
                .state_ref()
                .layouts
                .first()
                .unwrap_or_else(|| panic!("mounted structured layout for {source:?}"));
            let viewport = editor
                .viewport_bounds()
                .unwrap_or_else(|| panic!("mounted structured viewport"));
            let point = editor
                .state_ref()
                .structured_hit_targets
                .iter()
                .find(|target| target.kind == crate::editor_state::StructuredHitTargetKind::Table)
                .map_or_else(
                    || {
                        gpui::point(
                            viewport.origin.x + viewport.size.width / 2.0,
                            layout.origin.y + layout.height / 2.0,
                        )
                    },
                    |target| {
                        gpui::point(
                            target.bounds.origin.x + target.bounds.size.width / 2.0,
                            target.bounds.origin.y + target.bounds.size.height / 2.0,
                        )
                    },
                );
            (
                point,
                editor.document().read(cx).revision(),
                editor.document().read(cx).undo_history().undo_len(),
            )
        });

        cx.simulate_click(point, Modifiers::default());
        assert_eq!(
            split_requests.get(),
            0,
            "single click switched mode for {source:?}"
        );
        cx.simulate_event(MouseDownEvent {
            position: point,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: point,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
        });
        assert_eq!(
            split_requests.get(),
            1,
            "double click did not request Split for {source:?}"
        );
        editor.read_with(cx, |editor, cx| {
            assert_eq!(editor.document().read(cx).revision(), revision);
            assert_eq!(
                editor.document().read(cx).undo_history().undo_len(),
                undo_len
            );
        });
    }
}

#[gpui::test]
fn rich_editor_root_assigns_a_nonzero_custom_element_viewport(cx: &mut TestAppContext) {
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text("# Visible rich block\n"));
        let parsed = Arc::new(parse(document.read(cx)));
        match crate::editor::RichEditor::new(
            document,
            parsed,
            umark_theme::umark_light(),
            window,
            cx,
        ) {
            Ok(editor) => editor,
            Err(error) => panic!("test rich editor: {error}"),
        }
    });

    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let (viewport, projection_installed, revision, mounted_blocks) =
        editor.read_with(cx, |editor, cx| {
            (
                editor.viewport_bounds(),
                editor.projection().is_some(),
                editor.document().read(cx).revision(),
                editor.mounted_block_count(),
            )
        });
    eprintln!(
        "rich editor layout: viewport={viewport:?}; projection={projection_installed}; revision={revision:?}; mounted_blocks={mounted_blocks}"
    );
    let Some(viewport) = viewport else {
        panic!("Rich custom element must be laid out");
    };
    assert!(projection_installed);
    assert!(viewport.size.width > gpui::Pixels::ZERO);
    assert!(viewport.size.height > gpui::Pixels::ZERO);
    assert!(mounted_blocks > 0);
}

#[gpui::test]
fn focused_multiline_list_reflows_in_its_first_visible_frame(cx: &mut TestAppContext) {
    let source = "- item one\n- item two\n- item three\n## Following heading\n";
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("focused reflow editor: {error}"))
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let before_height = editor.read_with(cx, |editor, _| {
        editor.state_ref().block_viewport.block_height(0)
    });

    editor.update(cx, |editor, cx| {
        let classification = editor
            .projection()
            .and_then(|projection| projection.block(0))
            .map(|block| (block.kind, block.editability));
        let focus = editor.focus_syntax_at(TextAnchor::after(Utf8Offset::new(2)), cx);
        assert!(
            matches!(focus, Ok(true)),
            "focused list activation {classification:?}: {focus:?}"
        );
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.read_with(cx, |editor, _| {
        let state = editor.state_ref();
        let focused = state
            .layouts
            .iter()
            .find(|layout| layout.block_index == 0)
            .unwrap_or_else(|| panic!("focused list layout"));
        let following = state
            .layouts
            .iter()
            .find(|layout| layout.block_index == 1)
            .unwrap_or_else(|| panic!("following heading layout"));
        let recorded_height = state.block_viewport.block_height(0);
        let next_top = state.block_viewport.block_top(1);
        eprintln!(
            "focused list first-frame reflow: before_height={before_height:?} shaped_height={:?} recorded_height={recorded_height:?} focused_bottom={:?} next_top={next_top:?}",
            focused.height,
            focused.origin.y + focused.height,
        );
        assert_eq!(recorded_height, Some(f32::from(focused.height)));
        assert_eq!(next_top, recorded_height);
        assert!(focused.origin.y + focused.height <= following.origin.y);
        assert!(crate::editor::mounted_layouts_do_not_overlap(&state.layouts));
    });
}

fn anchor_window_y(editor: &crate::editor::RichEditor, anchor: TextAnchor, cx: &gpui::App) -> f32 {
    let visual = editor
        .projection()
        .unwrap_or_else(|| panic!("viewport test projection"))
        .source_anchor_to_visual_utf16(editor.document().read(cx), anchor)
        .unwrap_or_else(|error| panic!("viewport test anchor mapping: {error}"));
    crate::selection_geometry::caret_bounds(&editor.state_ref().layouts, visual)
        .map(|bounds| f32::from(bounds.origin.y))
        .unwrap_or_else(|| panic!("viewport test anchor must be mounted"))
}

fn focused_viewport_fixture() -> (String, usize, usize, usize) {
    let mut source = String::new();
    let mut navigation = 0;
    let mut first = 0;
    let mut second = 0;
    for index in 0..48 {
        if index == 4 {
            navigation = source.len();
        }
        if index == 11 {
            first = source.len();
            source.push_str(
                "First target line\nfirst continuation with enough words for source layout\nfirst final line\n\n",
            );
        } else if index == 12 {
            second = source.len();
            source.push_str(
                "Second target line\nsecond continuation with enough words for source layout\nsecond final line\n\n",
            );
        } else {
            source.push_str(&format!("Paragraph {index} stays rich.\n\n"));
        }
    }
    (source, navigation, first, second)
}

#[gpui::test]
fn visible_focused_syntax_activation_and_escape_preserve_anchor_y(cx: &mut TestAppContext) {
    let (source, navigation, first, _) = focused_viewport_fixture();
    let first_anchor = TextAnchor::after(Utf8Offset::new(first));
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(&source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("viewport preservation editor: {error}"))
    });
    let reveal_requests = Rc::new(Cell::new(0_usize));
    editor.update(cx, {
        let reveal_requests = Rc::clone(&reveal_requests);
        move |_, cx| {
            cx.subscribe(
                &cx.entity(),
                move |_, _, event: &crate::RichEditorEvent, _| {
                    if matches!(event, crate::RichEditorEvent::RequestRevealSelection { .. }) {
                        reveal_requests.set(reveal_requests.get() + 1);
                    }
                },
            )
            .detach();
        }
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    editor.update(cx, |editor, cx| {
        assert!(
            editor.align_source_span_to_top(SourceSpan::empty_at(Utf8Offset::new(navigation)), cx,)
        );
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let (before_y, before_scroll, before_maximum, revision, undo_len) =
        editor.read_with(cx, |editor, cx| {
            (
                anchor_window_y(editor, first_anchor, cx),
                f32::from(editor.state_ref().scroll_y),
                editor.state_ref().block_viewport.total_height()
                    - editor
                        .viewport_bounds()
                        .map_or(0.0, |bounds| f32::from(bounds.size.height)),
                editor.document().read(cx).revision(),
                editor.document().read(cx).undo_history().undo_len(),
            )
        });
    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.focus_syntax_at(first_anchor, cx), Ok(true)));
    });
    assert_eq!(
        reveal_requests.get(),
        0,
        "focused activation must not emit an integration reveal request"
    );
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let (focused_y, focused_scroll, focused_maximum) = editor.read_with(cx, |editor, cx| {
        (
            anchor_window_y(editor, first_anchor, cx),
            f32::from(editor.state_ref().scroll_y),
            editor.state_ref().block_viewport.total_height()
                - editor
                    .viewport_bounds()
                    .map_or(0.0, |bounds| f32::from(bounds.size.height)),
        )
    });
    eprintln!(
        "focused viewport evidence: before_y={before_y} before_scroll={before_scroll} before_maximum={before_maximum} focused_y={focused_y} focused_scroll={focused_scroll} focused_maximum={focused_maximum}"
    );
    assert!(
        (focused_y - before_y).abs() <= 1.0,
        "focused anchor moved from {before_y} to {focused_y}"
    );
    editor.read_with(cx, |editor, cx| {
        let block = editor
            .projection()
            .and_then(|projection| projection.block_for_source(first_anchor.offset))
            .unwrap_or_else(|| panic!("focused block index"));
        let block_top = editor
            .state_ref()
            .block_viewport
            .block_top(block)
            .unwrap_or_else(|| panic!("focused block top"));
        assert_ne!(f32::from(editor.state_ref().scroll_y), block_top);
        assert_eq!(editor.document().read(cx).revision(), revision);
        assert_eq!(
            editor.document().read(cx).undo_history().undo_len(),
            undo_len
        );
    });

    editor.update(cx, |editor, cx| {
        assert!(matches!(editor.clear_focused_syntax(cx), Ok(true)));
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let restored_y = editor.read_with(cx, |editor, cx| anchor_window_y(editor, first_anchor, cx));
    assert!(
        (restored_y - focused_y).abs() <= 1.0,
        "restored anchor moved from {focused_y} to {restored_y}"
    );
}

#[gpui::test]
fn visible_pointer_activation_of_fenced_code_does_not_reposition_viewport(cx: &mut TestAppContext) {
    let mut source = String::new();
    let mut navigation = 0;
    let mut code_source = 0;
    for index in 0..40 {
        if index == 4 {
            navigation = source.len();
        }
        if index == 10 {
            code_source = source.len();
            source.push_str("```text\nRepository: isCheneyCC/umark\nZed GPUI:\ne0931d5a\n```\n\n");
        } else {
            source.push_str(&format!("Paragraph {index} stays rich.\n\n"));
        }
    }
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(&source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("pointer viewport editor: {error}"))
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    editor.update(cx, |editor, cx| {
        assert!(
            editor.align_source_span_to_top(SourceSpan::empty_at(Utf8Offset::new(navigation)), cx,)
        );
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let (point, scroll_before) = editor.read_with(cx, |editor, _| {
        let block_index = editor
            .projection()
            .and_then(|projection| projection.block_for_source(Utf8Offset::new(code_source)))
            .unwrap_or_else(|| panic!("fenced-code block index"));
        let layout = editor
            .state_ref()
            .layouts
            .iter()
            .find(|layout| layout.block_index == block_index)
            .unwrap_or_else(|| panic!("fenced-code layout must be mounted"));
        let line = layout
            .lines
            .iter()
            .find(|line| line.horizontal_scroll_owner.is_some())
            .unwrap_or_else(|| panic!("fenced-code text line"));
        let point = gpui::point(
            line.origin.x + line.text_inset_x + gpui::px(24.0),
            line.origin.y + line.height / 2.0,
        );
        let viewport = editor
            .viewport_bounds()
            .unwrap_or_else(|| panic!("pointer viewport bounds"));
        assert!(point.y > viewport.origin.y);
        assert!(point.y < viewport.origin.y + viewport.size.height);
        (point, f32::from(editor.state_ref().scroll_y))
    });

    cx.simulate_click(point, Modifiers::default());
    cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.read_with(cx, |editor, _| {
        let scroll_after = f32::from(editor.state_ref().scroll_y);
        assert_eq!(scroll_after, scroll_before);
        assert!(editor.focused_syntax_region().is_some_and(|focused| {
            focused.unit_kind == crate::FocusedSyntaxUnitKind::FencedCode
        }));
        let diagnostic = editor
            .last_viewport_reveal_diagnostic()
            .unwrap_or_else(|| panic!("pointer viewport reveal diagnostic"));
        assert!(matches!(
            diagnostic.policy,
            crate::RichRevealPolicy::EnsureVisible { .. }
        ));
        assert_eq!(diagnostic.delta, 0.0);
        assert!(!diagnostic.changed);
    });
}

#[gpui::test]
fn fifty_focused_block_switches_do_not_drift_or_overlap(cx: &mut TestAppContext) {
    let (source, navigation, first, second) = focused_viewport_fixture();
    let anchors = [
        TextAnchor::after(Utf8Offset::new(first)),
        TextAnchor::after(Utf8Offset::new(second)),
    ];
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(&source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("alternating viewport editor: {error}"))
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    editor.update(cx, |editor, cx| {
        editor.align_source_span_to_top(SourceSpan::empty_at(Utf8Offset::new(navigation)), cx);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let mut cumulative_anchor_error = 0.0_f32;

    for index in 0..50 {
        let anchor = anchors[index % anchors.len()];
        let before = editor.read_with(cx, |editor, cx| anchor_window_y(editor, anchor, cx));
        editor.update(cx, |editor, cx| {
            let result = editor.focus_syntax_at(anchor, cx);
            assert!(matches!(result, Ok(true)), "switch {index}: {result:?}");
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        editor.read_with(cx, |editor, cx| {
            let after = anchor_window_y(editor, anchor, cx);
            cumulative_anchor_error += after - before;
            assert!(
                (after - before).abs() <= 1.0,
                "switch {index} moved anchor from {before} to {after}"
            );
            let maximum = (editor.state_ref().block_viewport.total_height()
                - editor
                    .viewport_bounds()
                    .map_or(0.0, |bounds| f32::from(bounds.size.height)))
            .max(0.0);
            assert!(f32::from(editor.state_ref().scroll_y) <= maximum);
            assert!(crate::editor::mounted_layouts_do_not_overlap(
                &editor.state_ref().layouts
            ));
        });
    }
    assert!(
        cumulative_anchor_error.abs() <= 1.0,
        "alternating activation accumulated {cumulative_anchor_error}px of correction error"
    );
}

#[gpui::test]
fn reveal_policies_keep_ordinary_selection_minimal_and_navigation_explicit(
    cx: &mut TestAppContext,
) {
    let (source, navigation, first, _) = focused_viewport_fixture();
    let first_anchor = TextAnchor::after(Utf8Offset::new(first));
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(&source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("reveal policy editor: {error}"))
    });
    let reveal_events = Rc::new(RefCell::new(Vec::new()));
    editor.update(cx, {
        let reveal_events = Rc::clone(&reveal_events);
        move |_, cx| {
            cx.subscribe(
                &cx.entity(),
                move |_, _, event: &crate::RichEditorEvent, _| {
                    if let crate::RichEditorEvent::RequestRevealSelection { policy } = event {
                        reveal_events.borrow_mut().push(*policy);
                    }
                },
            )
            .detach();
        }
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    editor.update(cx, |editor, cx| {
        editor.align_source_span_to_top(SourceSpan::empty_at(Utf8Offset::new(navigation)), cx);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let before = editor.read_with(cx, |editor, _| f32::from(editor.state_ref().scroll_y));
    editor.update(cx, |editor, cx| {
        assert!(matches!(
            editor.set_selection(Selection::collapsed(first_anchor), cx),
            Ok(true)
        ));
        editor.request_selection_reveal(crate::RichRevealPolicy::ensure_visible(), cx);
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let after_ensure = editor.read_with(cx, |editor, _| f32::from(editor.state_ref().scroll_y));
    assert_eq!(after_ensure, before, "visible selection must not scroll");
    assert!(
        reveal_events
            .borrow()
            .iter()
            .any(|policy| matches!(policy, crate::RichRevealPolicy::EnsureVisible { .. }))
    );
    assert!(
        !reveal_events
            .borrow()
            .iter()
            .any(|policy| matches!(policy, crate::RichRevealPolicy::AlignTop))
    );

    editor.update(cx, |editor, cx| {
        editor
            .set_selection_without_reveal(Selection::collapsed(first_anchor), cx)
            .unwrap_or_else(|error| panic!("explicit navigation selection: {error}"));
        assert!(editor.align_source_span_to_top(SourceSpan::empty_at(first_anchor.offset), cx,));
    });
    editor.read_with(cx, |editor, _| {
        let block = editor
            .projection()
            .and_then(|projection| projection.block_for_source(first_anchor.offset))
            .unwrap_or_else(|| panic!("explicit reveal block"));
        assert_eq!(
            f32::from(editor.state_ref().scroll_y),
            editor
                .state_ref()
                .block_viewport
                .block_top(block)
                .unwrap_or_else(|| panic!("explicit reveal top"))
        );
    });
}

#[test]
fn horizontal_navigation_stops_at_each_cross_segment_grapheme_edge() {
    let document = DocumentBuffer::from_text("a\nb");
    let projection = project(&document);

    assert!(
        crate::editor::RichEditor::horizontal_destination_in_projection(
            &document,
            &projection,
            Utf8Offset::new(1),
            true,
        )
        .is_ok_and(|offset| offset == Utf8Offset::new(2))
    );
    assert!(
        crate::editor::RichEditor::horizontal_destination_in_projection(
            &document,
            &projection,
            Utf8Offset::new(2),
            false,
        )
        .is_ok_and(|offset| offset == Utf8Offset::new(1))
    );
}

#[test]
fn block_input_candidate_origin_rejects_selection_or_line_mismatch() {
    let document = DocumentBuffer::from_text("- \nnext");
    let revision = document.revision();
    assert!(
        crate::editor::RichEditor::block_input_origin_matches_selection(
            &document,
            Utf8Offset::new(0),
            revision,
            collapsed(2),
        )
    );
    assert!(
        !crate::editor::RichEditor::block_input_origin_matches_selection(
            &document,
            Utf8Offset::new(0),
            revision,
            Selection::new(
                TextAnchor::before(Utf8Offset::new(0)),
                TextAnchor::after(Utf8Offset::new(2)),
            ),
        )
    );
    assert!(
        !crate::editor::RichEditor::block_input_origin_matches_selection(
            &document,
            Utf8Offset::new(0),
            revision,
            collapsed(3),
        )
    );
}

fn assert_safe_thematic_sequence(
    initial: &'static str,
    caret: usize,
    marker: &'static str,
    cx: &mut TestAppContext,
) {
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(initial));
        let parsed = Arc::new(parse(document.read(cx)));
        match crate::editor::RichEditor::new(
            document,
            parsed,
            umark_theme::umark_light(),
            window,
            cx,
        ) {
            Ok(editor) => editor,
            Err(error) => panic!("test rich editor: {error}"),
        }
    });
    if caret != 0 {
        editor.update(cx, |editor, cx| {
            assert!(editor.set_selection(collapsed(caret), cx).is_ok());
        });
    }

    for (index, character) in marker.chars().enumerate() {
        let mut encoded = [0; 4];
        let replacement = character.encode_utf8(&mut encoded);
        editor.update(cx, |editor, cx| {
            let visual_end = editor
                .projection()
                .map_or(0, |projection| projection.visual_index().len_utf16().get());
            editor.replace_committed(Some(visual_end..visual_end), replacement, cx);
        });
        let parsed = editor.read_with(cx, |editor, cx| Arc::new(parse(editor.document().read(cx))));
        editor.update(cx, |editor, cx| {
            assert!(editor.set_parsed_document(parsed, cx).is_ok());
            let (has_origin, has_thematic_candidate) =
                editor.thematic_block_input_tracking_for_test();
            assert!(
                has_origin,
                "{marker} lost its origin after byte {index}; text={:?}; error={:?}",
                editor.document().read(cx).materialize_text(),
                editor.last_error(),
            );
            assert_eq!(
                has_thematic_candidate,
                index + 1 == marker.len(),
                "{marker} candidate state after byte {index}"
            );
        });
    }

    editor.update(cx, |editor, cx| editor.insert_newline(cx));
    editor.read_with(cx, |editor, cx| {
        assert_eq!(
            editor.document().read(cx).materialize_text(),
            format!("{initial}{marker}\n")
        );
        assert_eq!(
            editor.thematic_block_input_tracking_for_test(),
            (false, false)
        );
    });
}

#[gpui::test]
fn first_line_dash_thematic_fails_closed_as_front_matter_ambiguous(cx: &mut TestAppContext) {
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::new());
        let parsed = Arc::new(parse(document.read(cx)));
        match crate::editor::RichEditor::new(
            document,
            parsed,
            umark_theme::umark_light(),
            window,
            cx,
        ) {
            Ok(editor) => editor,
            Err(error) => panic!("test rich editor: {error}"),
        }
    });
    for character in "---".chars() {
        let mut encoded = [0; 4];
        let replacement = character.encode_utf8(&mut encoded);
        editor.update(cx, |editor, cx| {
            let visual_end = editor
                .projection()
                .map_or(0, |projection| projection.visual_index().len_utf16().get());
            editor.replace_committed(Some(visual_end..visual_end), replacement, cx);
        });
        let parsed = editor.read_with(cx, |editor, cx| Arc::new(parse(editor.document().read(cx))));
        editor.update(cx, |editor, cx| {
            assert!(editor.set_parsed_document(parsed, cx).is_ok());
        });
    }
    editor.update(cx, |editor, cx| {
        assert_eq!(
            editor.thematic_block_input_tracking_for_test(),
            (false, false)
        );
        editor.insert_newline(cx);
    });
    editor.read_with(cx, |editor, cx| {
        assert_eq!(editor.document().read(cx).materialize_text(), "---");
        let error = editor
            .last_error()
            .unwrap_or_else(|| panic!("ambiguous first-line dash must report a rejected Enter"));
        assert!(
            error.contains("insert newline") && error.contains("unavailable"),
            "unexpected rejection: {error}"
        );
    });
}

#[gpui::test]
fn first_line_star_thematic_survives_incremental_commits_and_enter(cx: &mut TestAppContext) {
    assert_safe_thematic_sequence("", 0, "***", cx);
}

#[gpui::test]
fn first_line_underscore_thematic_survives_incremental_commits_and_enter(cx: &mut TestAppContext) {
    assert_safe_thematic_sequence("", 0, "___", cx);
}

#[gpui::test]
fn dash_thematic_after_empty_context_survives_incremental_commits_and_enter(
    cx: &mut TestAppContext,
) {
    assert_safe_thematic_sequence("alpha\n\n", 7, "---", cx);
}

#[test]
fn quote_presentation_replaces_only_atomic_bars_and_keeps_body_text() {
    let document = DocumentBuffer::from_text("> alpha\n> beta\n");
    let projection = project(&document);
    let block = projection.block(0).unwrap_or_else(|| panic!("quote block"));
    let plan = crate::presentation::plan_structured_presentation(
        &projection,
        0,
        crate::presentation::RichPresentationMetrics::try_new(
            320.0,
            48.0,
            20.0,
            umark_theme::umark_light()
                .typography
                .markdown
                .code_block_layout,
            umark_theme::umark_light().typography.markdown.list_indent,
        )
        .unwrap_or_else(|error| panic!("metrics: {error}")),
        |text, _| text.len() as f32 * 8.0,
        |_| crate::presentation::ImagePresentationState::NotRequested,
    )
    .unwrap_or_else(|error| panic!("quote presentation: {error}"))
    .unwrap_or_else(|| panic!("quote presentation plan"));
    let hidden = crate::editor::replaced_visual_ranges_for_plan(&plan, block);
    let text = projected_text(&projection, &document);

    assert_eq!(hidden.len(), 2);
    assert!(
        hidden
            .iter()
            .all(|range| { text.get(range.start().get()..range.end().get()) == Some("│") })
    );
    assert!(text.contains("alpha"));
    assert!(text.contains("beta"));
    assert!(hidden.iter().all(|range| {
        !text[range.start().get()..range.end().get()].contains("alpha")
            && !text[range.start().get()..range.end().get()].contains("beta")
    }));
}

#[test]
fn unordered_list_presentation_replaces_each_glyph_with_a_native_circle() {
    let document = DocumentBuffer::from_text("- first\n- second\n- third\n");
    let projection = project(&document);
    let block = projection.block(0).unwrap_or_else(|| panic!("list block"));
    let plan = crate::presentation::plan_structured_presentation(
        &projection,
        0,
        crate::presentation::RichPresentationMetrics::try_new(
            320.0,
            48.0,
            20.0,
            umark_theme::umark_light()
                .typography
                .markdown
                .code_block_layout,
            umark_theme::umark_light().typography.markdown.list_indent,
        )
        .unwrap_or_else(|error| panic!("metrics: {error}")),
        |text, _| text.len() as f32 * 8.0,
        |_| crate::presentation::ImagePresentationState::NotRequested,
    )
    .unwrap_or_else(|error| panic!("list presentation: {error}"))
    .unwrap_or_else(|| panic!("list presentation plan"));
    let bullets = plan
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            crate::presentation::RichPresentationPrimitive::ListBullet(bullet) => Some(bullet),
            _ => None,
        })
        .collect::<Vec<_>>();
    let hidden = crate::editor::replaced_visual_ranges_for_plan(&plan, block);
    let text = projected_text(&projection, &document);

    assert_eq!(bullets.len(), 3);
    assert!(bullets.iter().all(|bullet| bullet.diameter.get() == 6.0));
    assert_eq!(hidden.len(), 3);
    assert!(
        hidden
            .iter()
            .all(|range| { text.get(range.start().get()..range.end().get()) == Some("• ") })
    );
}

#[test]
fn exact_structured_selection_uses_the_painted_bounds() {
    let image_span = SourceSpan::try_new(Utf8Offset::new(7), Utf8Offset::new(25))
        .unwrap_or_else(|error| panic!("image span: {error}"));
    let bounds = gpui::Bounds::new(
        gpui::point(gpui::px(20.0), gpui::px(40.0)),
        gpui::size(gpui::px(96.0), gpui::px(64.0)),
    );
    let selection = crate::selection::from_ordered_span(
        image_span,
        false,
        AnchorBias::Before,
        AnchorBias::After,
    );

    assert_eq!(
        crate::editor::structured_selection_bounds(selection, image_span, bounds),
        Some(bounds)
    );
    assert_eq!(
        crate::editor::structured_selection_bounds(collapsed(7), image_span, bounds),
        None
    );
}

#[test]
fn native_table_pointer_target_uses_exact_painted_bounds() {
    let source_span = SourceSpan::try_new(Utf8Offset::new(10), Utf8Offset::new(40))
        .unwrap_or_else(|error| panic!("table span: {error}"));
    let bounds = gpui::Bounds::new(
        gpui::point(gpui::px(24.0), gpui::px(60.0)),
        gpui::size(gpui::px(240.0), gpui::px(120.0)),
    );
    let targets = [crate::editor_state::StructuredHitTarget {
        block_index: 7,
        source_span,
        kind: crate::editor_state::StructuredHitTargetKind::Table,
        bounds,
    }];

    assert_eq!(
        crate::editor::structured_hit_target_for_point(
            &targets,
            crate::editor_state::StructuredHitTargetKind::Table,
            gpui::point(gpui::px(100.0), gpui::px(100.0)),
        ),
        Some(&targets[0])
    );
    assert_eq!(
        crate::editor::structured_hit_target_for_point(
            &targets,
            crate::editor_state::StructuredHitTargetKind::Table,
            gpui::point(gpui::px(400.0), gpui::px(100.0)),
        ),
        None
    );
}

#[gpui::test]
fn code_language_badge_overlay_keeps_ime_on_the_code_row(cx: &mut TestAppContext) {
    let source = "```rust\nx\n```";
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        match crate::editor::RichEditor::new(
            document,
            parsed,
            umark_theme::umark_light(),
            window,
            cx,
        ) {
            Ok(editor) => editor,
            Err(error) => panic!("test rich editor: {error}"),
        }
    });
    let source_caret = TextAnchor::after(Utf8Offset::new("```rust\nx".len()));
    let visual = editor.read_with(cx, |editor, cx| {
        editor
            .projection()
            .and_then(|projection| {
                projection
                    .source_anchor_to_visual_utf16(editor.document().read(cx), source_caret)
                    .ok()
            })
            .unwrap_or_else(|| panic!("code caret must map to projected text"))
    });
    let candidate = editor.update_in(cx, |editor, window, cx| {
        editor.candidate_bounds(
            visual,
            gpui::Bounds::new(
                gpui::point(gpui::px(0.0), gpui::px(0.0)),
                gpui::size(gpui::px(400.0), gpui::px(300.0)),
            ),
            window,
            cx,
        )
    });
    let candidate = candidate.unwrap_or_else(|| panic!("code candidate bounds"));

    assert!(
        candidate.origin.x >= gpui::px(36.0),
        "IME candidate must follow outer margin and inner padding: {candidate:?}"
    );
    editor.read_with(cx, |editor, _| {
        let line =
            crate::selection_geometry::line_for_visual_utf16(&editor.state_ref().layouts, visual)
                .unwrap_or_else(|| panic!("code line must remain mounted"));
        assert_eq!(candidate.origin.y, line.origin.y);
        let selection = crate::selection_geometry::selection_bounds(line, 0, 1)
            .unwrap_or_else(|| panic!("code selection must use shaped geometry"));
        let clip = line
            .text_clip_bounds
            .unwrap_or_else(|| panic!("code line must retain its inner clip"));
        assert_eq!(selection.origin.x, clip.origin.x);
        assert_eq!(f32::from(line.text_inset_x), 36.0);
    });
}

#[gpui::test]
fn source_anchored_scroll_restores_before_and_after_first_parse(cx: &mut TestAppContext) {
    let source = "first\n\nsecond 😀\n\nthird\n";
    let second = source
        .find("second")
        .unwrap_or_else(|| panic!("test second paragraph"));
    let requested =
        crate::RichScrollPosition::new(TextAnchor::after(Utf8Offset::new(second)), 11.5);
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        crate::editor::RichEditor::new_pending(document, umark_theme::umark_light(), window, cx)
    });
    let scroll_events = Rc::new(Cell::new(0_usize));
    editor.update(cx, {
        let scroll_events = Rc::clone(&scroll_events);
        |_, cx| {
            cx.subscribe(
                &cx.entity(),
                move |_, _, event: &crate::RichEditorEvent, _| {
                    if matches!(event, crate::RichEditorEvent::ScrollPositionChanged) {
                        scroll_events.set(scroll_events.get() + 1);
                    }
                },
            )
            .detach();
        }
    });

    editor.update(cx, |editor, cx| {
        assert!(editor.restore_scroll_position(requested, cx));
        assert_eq!(editor.capture_scroll_position(), requested);
        let parsed = Arc::new(parse(editor.document().read(cx)));
        assert!(matches!(editor.set_parsed_document(parsed, cx), Ok(true)));
    });
    editor.read_with(cx, |editor, _| {
        let restored = editor.capture_scroll_position();
        assert_eq!(
            restored.source_anchor().offset,
            requested.source_anchor().offset
        );
        assert_eq!(
            restored.offset_within_block(),
            requested.offset_within_block()
        );
    });
    assert!(scroll_events.get() >= 1);
}

#[gpui::test]
fn invalid_rich_scroll_restore_is_rejected_without_mutation(cx: &mut TestAppContext) {
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text("中😀"));
        let parsed = Arc::new(parse(document.read(cx)));
        match crate::editor::RichEditor::new(
            document,
            parsed,
            umark_theme::umark_light(),
            window,
            cx,
        ) {
            Ok(editor) => editor,
            Err(error) => panic!("test rich editor: {error}"),
        }
    });
    let before = editor.read_with(cx, |editor, _| editor.capture_scroll_position());
    editor.update(cx, |editor, cx| {
        assert!(!editor.restore_scroll_position(
            crate::RichScrollPosition::new(TextAnchor::after(Utf8Offset::new(1)), 4.0),
            cx,
        ));
        assert!(!editor.restore_scroll_position(
            crate::RichScrollPosition::new(TextAnchor::after(Utf8Offset::new(0)), f32::NAN),
            cx,
        ));
    });
    assert_eq!(
        editor.read_with(cx, |editor, _| editor.capture_scroll_position()),
        before
    );
}

#[gpui::test]
fn external_revision_invalidates_projection_but_rich_own_edit_keeps_optimistic_state(
    cx: &mut TestAppContext,
) {
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text("word"));
        let parsed = Arc::new(parse(document.read(cx)));
        match crate::editor::RichEditor::new(
            document,
            parsed,
            umark_theme::umark_light(),
            window,
            cx,
        ) {
            Ok(editor) => editor,
            Err(error) => panic!("test rich editor: {error}"),
        }
    });

    editor.update(cx, |editor, cx| {
        let visual_end = editor
            .projection()
            .map_or(0, |projection| projection.visual_index().len_utf16().get());
        editor.replace_committed(Some(visual_end..visual_end), "!", cx);
        let revision = editor.document().read(cx).revision();
        assert_eq!(
            editor.projection().map(crate::RichProjection::revision),
            Some(revision)
        );
    });

    let document = editor.read_with(cx, |editor, _| editor.document().clone());
    document.update(cx, |document, _| {
        let revision = document.revision();
        let end = document.len_bytes();
        let transaction = EditTransaction::try_new(
            [TextEdit::new(
                SourceSpan::empty_at(Utf8Offset::new(end)),
                "?",
            )],
            collapsed(end),
            collapsed(end + 1),
            EditKind::Source,
            revision,
        )
        .unwrap_or_else(|error| panic!("external transaction: {error}"));
        document
            .apply_transaction(transaction)
            .unwrap_or_else(|error| panic!("external mutation: {error}"));
    });
    editor.update(cx, |editor, cx| editor.sync_with_external_revision(cx));
    editor.read_with(cx, |editor, cx| {
        assert!(editor.projection().is_none());
        assert!(editor.parsed_document().is_none());
        assert_eq!(editor.document().read(cx).materialize_text(), "word!?");
    });
}

#[test]
fn platform_bridge_uses_visual_utf16_not_source_bytes() {
    let mut document = DocumentBuffer::from_text("A😀中");
    let projection = project(&document);
    let outcome = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(0),
        Some(1..3),
        "🙂",
        EditKind::Rich,
    );
    assert!(outcome.is_ok());
    assert_eq!(document.materialize_text(), "A🙂中");
}

#[test]
fn ordinary_input_rejects_inline_delimiter_boundary_changes_before_mutation() {
    for (source, range, replacement, kind) in [
        ("**bold**", span(2, 2), " ", EditKind::Rich),
        ("**bold**", span(6, 6), " ", EditKind::Paste),
        ("**bold**", span(2, 3), " ", EditKind::Rich),
        ("_bold_", span(1, 1), " ", EditKind::Rich),
        ("_bold_", span(5, 5), " ", EditKind::Paste),
        ("_😀x_", span(1, 5), "🙂", EditKind::Rich),
        ("_e\u{301}x_", span(1, 1), "\u{301}", EditKind::Paste),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let revision = document.revision();
        let selection = Selection::new(
            TextAnchor::before(range.start()),
            TextAnchor::after(range.end()),
        );
        assert!(matches!(
            crate::input::replace_committed(
                &mut document,
                &projection,
                selection,
                None,
                replacement,
                kind,
            ),
            Err(RichInputError::ReplacementWouldInvalidateStructure { .. })
        ));
        assert_eq!(document.materialize_text(), source);
        assert_eq!(document.revision(), revision);
    }

    let mut safe = DocumentBuffer::from_text("**bold**");
    let safe_projection = project(&safe);
    assert!(
        crate::input::replace_committed(
            &mut safe,
            &safe_projection,
            collapsed(4),
            None,
            "x",
            EditKind::Rich,
        )
        .is_ok()
    );
    assert_eq!(safe.materialize_text(), "**boxld**");

    let mut safe_unicode = DocumentBuffer::from_text("_a😀b_");
    let safe_unicode_projection = project(&safe_unicode);
    let safe_unicode_selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(2)),
        TextAnchor::after(Utf8Offset::new(6)),
    );
    assert!(
        crate::input::replace_committed(
            &mut safe_unicode,
            &safe_unicode_projection,
            safe_unicode_selection,
            None,
            "🙂",
            EditKind::Rich,
        )
        .is_ok()
    );
    assert_eq!(safe_unicode.materialize_text(), "_a🙂b_");
}

#[test]
fn fenced_code_shared_input_bridge_rejects_a_new_closing_fence_before_mutation() {
    let source = "````rust\nabc\n````\n";
    let content = span(9, 12);

    for kind in [EditKind::Rich, EditKind::Paste] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        assert_eq!(projection.blocks()[0].kind, RichBlockKind::FencedCode);
        assert!(crate::input::source_is_in_fenced_code(
            &projection,
            content.start()
        ));
        let revision = document.revision();
        let selection = Selection::new(
            TextAnchor::before(content.start()),
            TextAnchor::after(content.end()),
        );

        let outcome = crate::input::replace_committed(
            &mut document,
            &projection,
            selection,
            None,
            "````",
            kind,
        );

        assert!(matches!(outcome, Err(RichInputError::BlockPlanRejected(_))));
        assert_eq!(document.materialize_text(), source);
        assert_eq!(document.revision(), revision);
        assert_eq!(document.undo_history().undo_len(), 0);
    }

    let mut ime_document = DocumentBuffer::from_text(source);
    let ime_projection = project(&ime_document);
    let ime_revision = ime_document.revision();
    assert!(matches!(
        crate::input::replace_marked(
            &mut ime_document,
            &ime_projection,
            Selection::new(
                TextAnchor::before(content.start()),
                TextAnchor::after(content.end()),
            ),
            None,
            "````",
            Some(4..4),
        ),
        Err(RichInputError::BlockPlanRejected(_))
    ));
    assert_eq!(ime_document.materialize_text(), source);
    assert_eq!(ime_document.revision(), ime_revision);
    assert_eq!(ime_document.undo_history().undo_len(), 0);

    let punctuation_source = "````rust\nlet x = 1;\n````\n";
    let mut punctuation_document = DocumentBuffer::from_text(punctuation_source);
    let punctuation_projection = project(&punctuation_document);
    let insertion = punctuation_source
        .find("x =")
        .map(|offset| Utf8Offset::new(offset.saturating_add(1)))
        .unwrap_or_else(|| panic!("fixture insertion"));
    assert!(
        crate::input::replace_committed(
            &mut punctuation_document,
            &punctuation_projection,
            Selection::collapsed_at(insertion, AnchorBias::After),
            None,
            "y",
            EditKind::Rich,
        )
        .is_ok()
    );
    assert_eq!(
        punctuation_document.materialize_text(),
        "````rust\nlet xy = 1;\n````\n"
    );
}

#[test]
fn nested_list_fence_without_exact_semantic_evidence_fails_closed_in_every_input_lane() {
    let source = "- ````rust\n  abc\n  ````\n";
    let parsed_document = parse(&DocumentBuffer::from_text(source));
    let parsed_code = parsed_document
        .block_tree
        .iter_depth_first()
        .find(|block| block.kind == umark_markdown::ParsedBlockKind::CodeBlock)
        .unwrap_or_else(|| panic!("fixture must parse a nested code block"));
    assert_eq!(parsed_code.content_span, None);
    assert_eq!(
        parsed_code.editability,
        umark_markdown::Editability::ReadOnlyStructured
    );

    for lane in ["ordinary", "paste", "ime", "delete"] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let revision = document.revision();
        let start = source
            .find("abc")
            .unwrap_or_else(|| panic!("fixture content"));
        let range = span(start, start + 3);
        assert!(!projection.blocks()[0].permits_identity_editing());
        assert!(!crate::input::source_is_in_fenced_code(
            &projection,
            range.start()
        ));
        let selection = Selection::new(
            TextAnchor::before(range.start()),
            TextAnchor::after(range.end()),
        );
        let result = match lane {
            "ordinary" => crate::input::replace_committed(
                &mut document,
                &projection,
                selection,
                None,
                "````",
                EditKind::Rich,
            ),
            "paste" => crate::input::replace_committed(
                &mut document,
                &projection,
                selection,
                None,
                "````",
                EditKind::Paste,
            ),
            "ime" => crate::input::replace_marked(
                &mut document,
                &projection,
                selection,
                None,
                "````",
                Some(4..4),
            ),
            "delete" => crate::input::replace_committed(
                &mut document,
                &projection,
                selection,
                None,
                "",
                EditKind::Delete,
            ),
            _ => panic!("unknown lane fixture"),
        };
        assert!(result.is_err(), "{lane}");
        assert_eq!(document.revision(), revision, "{lane}");
        assert_eq!(document.materialize_text(), source, "{lane}");
        assert_eq!(document.undo_history().undo_len(), 0, "{lane}");
    }
}

#[test]
fn quoted_fence_without_semantic_code_projection_remains_fail_closed() {
    let source = "> ````rust\n> abc\n> ````\n";
    let mut document = DocumentBuffer::from_text(source);
    let projection = project(&document);
    let revision = document.revision();
    let start = source
        .find("abc")
        .unwrap_or_else(|| panic!("fixture content"));
    let range = span(start, start + 3);
    assert!(
        !projection.blocks()[0].permits_identity_editing()
            || !crate::input::source_is_in_fenced_code(&projection, range.start())
    );
    assert!(
        crate::input::replace_committed(
            &mut document,
            &projection,
            Selection::new(
                TextAnchor::before(range.start()),
                TextAnchor::after(range.end()),
            ),
            None,
            "````",
            EditKind::Rich,
        )
        .is_err()
    );
    assert_eq!(document.revision(), revision);
    assert_eq!(document.materialize_text(), source);
}

#[test]
fn quote_crlf_and_next_marker_junction_is_atomic_to_shared_input_bridge() {
    let source = "> alpha\r\n> beta\r\n";
    let junction = span(7, 11);

    for kind in [EditKind::Rich, EditKind::Paste] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        assert_eq!(projection.blocks()[0].kind, RichBlockKind::BlockQuote);
        let revision = document.revision();
        let selection = Selection::new(
            TextAnchor::before(junction.start()),
            TextAnchor::after(junction.end()),
        );

        let outcome =
            crate::input::replace_committed(&mut document, &projection, selection, None, "", kind);

        assert!(matches!(
            outcome,
            Err(RichInputError::SourceSpanNotEditable { span }) if span == junction
        ));
        assert_eq!(document.materialize_text(), source);
        assert_eq!(document.revision(), revision);
        assert_eq!(document.undo_history().undo_len(), 0);
    }
}

#[test]
fn optimistic_patch_requires_non_structural_empty_insertion() {
    let mut plain = DocumentBuffer::from_text("abc");
    let plain_projection = project(&plain);
    let inserted = crate::input::replace_committed(
        &mut plain,
        &plain_projection,
        collapsed(1),
        Some(1..1),
        "z",
        EditKind::Rich,
    );
    let inserted = match inserted {
        Ok(value) => value,
        Err(error) => panic!("plain insert: {error}"),
    };
    assert!(matches!(
        apply_platform_outcome(&plain_projection, &plain, inserted),
        OptimisticProjectionOutcome::Patched { .. }
    ));

    for (source, range, replacement) in [
        ("abc", 1..2, ""),
        ("abc", 1..1, "\n"),
        ("abc", 1..1, "&"),
        ("abc", 1..1, "."),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let result = crate::input::replace_committed(
            &mut document,
            &projection,
            collapsed(range.start),
            Some(range),
            replacement,
            EditKind::Rich,
        );
        let outcome = match result {
            Ok(value) => value,
            Err(error) => panic!("structure-sensitive input: {error}"),
        };
        assert!(matches!(
            apply_platform_outcome(&projection, &document, outcome),
            OptimisticProjectionOutcome::PendingReparse { .. }
        ));
    }

    let mut heading_paste = DocumentBuffer::new();
    let heading_projection = project(&heading_paste);
    let paste = match crate::input::replace_committed(
        &mut heading_paste,
        &heading_projection,
        collapsed(0),
        None,
        "# h",
        EditKind::Paste,
    ) {
        Ok(value) => value,
        Err(error) => panic!("heading paste must enter pending reparse: {error}"),
    };
    let optimistic = apply_platform_outcome(&heading_projection, &heading_paste, paste);
    assert!(matches!(
        optimistic,
        OptimisticProjectionOutcome::PendingReparse { .. }
    ));
    let fresh = project(&heading_paste);
    assert!(matches!(
        fresh.blocks()[0].kind,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H1)
    ));
}

#[test]
fn committed_autolink_completion_is_allowed_but_requires_reparse() {
    for (source, offset, replacement, kind) in [
        ("foo@bar.", 8usize, "com", EditKind::Rich),
        ("www.", 4usize, "example.com", EditKind::Paste),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let result = crate::input::replace_committed(
            &mut document,
            &projection,
            collapsed(offset),
            Some(offset..offset),
            replacement,
            kind,
        );
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => panic!("autolink completion must remain editable: {error}"),
        };
        assert!(matches!(
            apply_platform_outcome(&projection, &document, outcome),
            OptimisticProjectionOutcome::PendingReparse { .. }
        ));
        let fresh = project(&document);
        assert!(
            fresh.blocks()[0]
                .visual_map
                .segments()
                .iter()
                .any(|segment| segment.kind()
                    == crate::projection_map::VisualSegmentKind::SyntheticReadOnly)
        );
    }

    let mut ime = DocumentBuffer::from_text("foo@bar.");
    let projection = project(&ime);
    let marked = match crate::input::replace_marked(
        &mut ime,
        &projection,
        collapsed(8),
        Some(8..8),
        "co",
        Some(2..2),
    ) {
        Ok(outcome) => outcome,
        Err(error) => panic!("autolink marked text must begin: {error}"),
    };
    let projection = apply_platform_outcome(&projection, &ime, marked).into_projection();
    let committed =
        match crate::input::commit_marked(&mut ime, &projection, collapsed(10), None, "com") {
            Ok(outcome) => outcome,
            Err(error) => panic!("autolink marked text must commit: {error}"),
        };
    assert!(matches!(
        apply_platform_outcome(&projection, &ime, committed),
        OptimisticProjectionOutcome::PendingReparse { .. }
    ));
    assert_eq!(ime.materialize_text(), "foo@bar.com");

    let mut unrelated = DocumentBuffer::from_text("sentence. plain");
    let projection = project(&unrelated);
    let outcome = match crate::input::replace_committed(
        &mut unrelated,
        &projection,
        collapsed(15),
        Some(15..15),
        "x",
        EditKind::Rich,
    ) {
        Ok(outcome) => outcome,
        Err(error) => panic!("unrelated punctuation must not disable bounded patching: {error}"),
    };
    assert!(matches!(
        apply_platform_outcome(&projection, &unrelated, outcome),
        OptimisticProjectionOutcome::Patched { .. }
    ));
}

#[test]
fn ime_replacement_keeps_ambient_gfm_context_and_heading_shortcut_fail_closed() {
    for (marked_text, final_text, expected_heading) in [("a", "a ", false), ("#", "# ", true)] {
        let mut document = DocumentBuffer::from_text("xwww.example.com");
        let projection = project(&document);
        let marked = match crate::input::replace_marked(
            &mut document,
            &projection,
            collapsed(0),
            Some(0..1),
            marked_text,
            Some(marked_text.len()..marked_text.len()),
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("ambient-context marked text must begin: {error}"),
        };
        let projection = apply_platform_outcome(&projection, &document, marked).into_projection();
        let committed = match crate::input::commit_marked(
            &mut document,
            &projection,
            collapsed(marked_text.len()),
            None,
            final_text,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("ambient-context marked text must commit: {error}"),
        };
        assert!(matches!(
            apply_platform_outcome(&projection, &document, committed),
            OptimisticProjectionOutcome::PendingReparse { .. }
        ));
        let fresh = project(&document);
        if expected_heading {
            assert!(matches!(
                fresh.blocks()[0].kind,
                RichBlockKind::Heading(umark_render_model::HeadingLevel::H1)
            ));
        }
        assert!(
            fresh.blocks()[0]
                .visual_map
                .segments()
                .iter()
                .any(|segment| segment.kind()
                    == crate::projection_map::VisualSegmentKind::SyntheticReadOnly)
        );
    }
}

#[test]
fn line_start_whitespace_and_plain_structure_completion_require_reparse() {
    for (source, offset, replacement, kind) in [
        ("x", 0usize, " ", EditKind::Rich),
        ("x", 0usize, "  ", EditKind::Paste),
        ("x", 0usize, "   ", EditKind::Rich),
        ("x", 0usize, "    ", EditKind::Paste),
        ("x", 0usize, "\t", EditKind::Rich),
        ("", 0usize, "   ", EditKind::Paste),
        ("ww.example.com", 0usize, "w", EditKind::Rich),
        ("ttps://example.com", 0usize, "h", EditKind::Paste),
        (". item", 0usize, "1", EditKind::Rich),
        ("-item", 1usize, " ", EditKind::Paste),
        ("#heading", 1usize, " ", EditKind::Rich),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let context_requires_reparse = crate::clipboard::replacement_context_requires_reparse(
            &document,
            &projection,
            umark_document::SourceSpan::empty_at(Utf8Offset::new(offset)),
            replacement,
        );
        let outcome = match crate::input::replace_committed(
            &mut document,
            &projection,
            collapsed(offset),
            Some(offset..offset),
            replacement,
            kind,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("structural completion must remain editable: {error}"),
        };
        assert!(
            matches!(
                apply_platform_outcome(&projection, &document, outcome),
                OptimisticProjectionOutcome::PendingReparse { .. }
            ),
            "source {source:?}, replacement {replacement:?}, context={context_requires_reparse}"
        );
        let _ = project(&document);
    }

    for (source, source_offset, replacement) in [
        (" x", 1usize, "   "),
        ("  x", 2usize, "  "),
        ("   x", 3usize, " "),
        ("   x", 3usize, "\t"),
        ("    ", 4usize, "x"),
        ("\t", 1usize, "x"),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let outcome = match crate::input::replace_committed(
            &mut document,
            &projection,
            collapsed(source_offset),
            None,
            replacement,
            EditKind::Paste,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!(
                "leading indent completion {source:?} + {replacement:?} must remain editable: {error}"
            ),
        };
        assert!(matches!(
            apply_platform_outcome(&projection, &document, outcome),
            OptimisticProjectionOutcome::PendingReparse { .. }
        ));
        let _ = project(&document);
    }

    for replacement in [" ", "   ", "    ", "\t"] {
        let mut document = DocumentBuffer::from_text("x");
        let projection = project(&document);
        let marked = match crate::input::replace_marked(
            &mut document,
            &projection,
            collapsed(0),
            Some(0..0),
            replacement,
            Some(replacement.encode_utf16().count()..replacement.encode_utf16().count()),
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("line-start marked text must begin: {error}"),
        };
        let projection = apply_platform_outcome(&projection, &document, marked).into_projection();
        let committed = match crate::input::commit_marked(
            &mut document,
            &projection,
            collapsed(replacement.len()),
            None,
            replacement,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("line-start marked text must commit: {error}"),
        };
        assert!(
            matches!(
                apply_platform_outcome(&projection, &document, committed),
                OptimisticProjectionOutcome::PendingReparse { .. }
            ),
            "IME replacement {replacement:?}"
        );
        let _ = project(&document);
    }
}

#[test]
fn ime_heading_rule_runs_only_after_explicit_commit() {
    let mut document = DocumentBuffer::new();
    let projection = project(&document);
    let marked = crate::input::replace_marked(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..0),
        "## ",
        Some(3..3),
    );
    let marked = match marked {
        Ok(value) => value,
        Err(error) => panic!("marked heading: {error}"),
    };
    let projection = apply_platform_outcome(&projection, &document, marked).into_projection();
    assert_eq!(projection.blocks()[0].kind, RichBlockKind::Paragraph);
    assert!(document.composition().is_some());

    let committed =
        crate::input::commit_marked(&mut document, &projection, collapsed(3), None, "## ");
    let committed = match committed {
        Ok(value) => value,
        Err(error) => panic!("commit heading: {error}"),
    };
    let caret = match &committed {
        RichInputOutcome::Transaction { outcome, .. } => outcome.selection_after().head,
        other => panic!("expected commit transaction, got {other:?}"),
    };
    let projection = apply_platform_outcome(&projection, &document, committed).into_projection();
    assert_eq!(projection.blocks()[0].kind, RichBlockKind::Paragraph);
    let triggered = match apply_heading_trigger(&projection, &document, caret) {
        Ok(Some(value)) => value,
        Ok(None) => panic!("commit must activate exact heading rule"),
        Err(error) => panic!("heading projection: {error}"),
    };
    assert_eq!(
        triggered.projection.blocks()[0].kind,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H2)
    );
}

#[test]
fn candidate_ranges_reject_grapheme_and_surrogate_interiors() {
    for (source, interior) in [("e\u{301}", 1usize), ("👨‍👩‍👧‍👦", 2usize), ("😀", 1usize)]
    {
        let document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        assert!(
            crate::input_handler::validate_candidate_range(
                &document,
                &projection,
                interior..interior,
            )
            .is_err(),
            "{source:?} interior must fail closed"
        );
    }
}

#[test]
fn soft_wrap_candidates_never_split_extended_graphemes() {
    let text = "Ae\u{301}👨‍👩‍👧‍👦B";
    let slices = crate::editor::soft_wrap_slices_from_boundaries(text, &[(2, 0), (7, 0)]);
    assert!(slices.len() >= 2);
    for slice in slices {
        assert!(text.is_char_boundary(slice.start_utf8));
        assert!(text.is_char_boundary(slice.end_utf8));
        assert!(
            unicode_segmentation::UnicodeSegmentation::grapheme_indices(text, true)
                .map(|(offset, _)| offset)
                .chain(core::iter::once(text.len()))
                .any(|offset| offset == slice.start_utf8)
        );
        assert!(
            unicode_segmentation::UnicodeSegmentation::grapheme_indices(text, true)
                .map(|(offset, _)| offset)
                .chain(core::iter::once(text.len()))
                .any(|offset| offset == slice.end_utf8)
        );
    }
}

#[gpui::test]
fn styled_soft_wrapped_lines_keep_the_trailing_content_inset(cx: &mut TestAppContext) {
    let source = "你是一名兼具品牌设计能力、交互设计能力和工程能力的资深创意前端工程师。请在当前代码仓库中，**直接设计并实现一个可运行、可构建、可继续替换正式素材的国际品牌官网。**\n";
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("trailing inset editor: {error}"))
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.read_with(cx, |editor, _| {
        let viewport = editor
            .viewport_bounds()
            .unwrap_or_else(|| panic!("trailing inset viewport"));
        let safe_right = viewport.origin.x + viewport.size.width
            - crate::selection_geometry::TEXT_TRAILING_INSET_X;
        let lines = editor
            .state_ref()
            .layouts
            .iter()
            .flat_map(|layout| &layout.lines)
            .collect::<Vec<_>>();
        assert!(lines.len() >= 2, "fixture must soft-wrap");
        for line in lines {
            let painted_right = line.origin.x + line.text_inset_x + line.shaped.width();
            assert!(
                painted_right <= safe_right,
                "painted line right {painted_right:?} escaped safe right {safe_right:?}"
            );
        }
    });
}

#[test]
fn atomic_image_visual_range_cannot_mutate_source() {
    let mut document = DocumentBuffer::from_text("![alt](asset.png)");
    let projection = project(&document);
    let revision = document.revision();
    let visual_len = projection.visual_index().len_utf16().get();
    let result = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..visual_len),
        "changed",
        EditKind::Rich,
    );
    assert!(matches!(
        result,
        Err(RichInputError::SourceSpanNotEditable { .. }) | Err(RichInputError::Projection(_))
    ));
    assert_eq!(document.revision(), revision);
    assert_eq!(document.materialize_text(), "![alt](asset.png)");
}

#[test]
fn raw_and_closed_heading_fallbacks_reject_mutation() {
    for source in ["<div>raw</div>", "## title ##"] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let revision = document.revision();
        let result = crate::input::replace_committed(
            &mut document,
            &projection,
            collapsed(0),
            Some(0..projection.visual_index().len_utf16().get()),
            "x",
            EditKind::Rich,
        );
        assert!(result.is_err(), "{source} must remain read-only");
        assert_eq!(document.revision(), revision);
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn giant_identity_block_fails_closed_before_mutation() {
    let source = "x".repeat(crate::virtualization::MAX_INTERACTIVE_BLOCK_BYTES + 1);
    let mut document = DocumentBuffer::from_text(&source);
    let projection = project(&document);
    let revision = document.revision();
    let result = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..0),
        "y",
        EditKind::Rich,
    );
    assert!(matches!(
        result,
        Err(RichInputError::SourceSpanNotEditable { .. })
    ));
    assert_eq!(document.revision(), revision);
    assert_eq!(document.len_bytes(), source.len());
}

#[test]
fn marked_text_begin_update_cancel_is_transient_and_exact() {
    let mut document = DocumentBuffer::from_text("abc");
    let mut projection = project(&document);
    let before = document.revision();
    let begin = crate::input::replace_marked(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..0),
        "中",
        Some(1..1),
    );
    let (range, begin) = transaction_parts(match begin {
        Ok(value) => value,
        Err(error) => panic!("begin composition: {error}"),
    });
    assert!(!begin.should_parse());
    assert_eq!(document.materialize_text(), "中abc");
    projection = match apply_optimistic_edit(&projection, &document, range, &begin) {
        Ok(value) => value.into_projection(),
        Err(error) => panic!("optimistic marked projection: {error}"),
    };

    let update = crate::input::replace_marked(
        &mut document,
        &projection,
        begin.selection_after(),
        None,
        "中文",
        Some(2..2),
    );
    let (range, update) = transaction_parts(match update {
        Ok(value) => value,
        Err(error) => panic!("update composition: {error}"),
    });
    assert_eq!(document.materialize_text(), "中文abc");
    projection = match apply_optimistic_edit(&projection, &document, range, &update) {
        Ok(value) => value.into_projection(),
        Err(error) => panic!("optimistic marked update: {error}"),
    };

    let cancel = crate::input::replace_marked(
        &mut document,
        &projection,
        update.selection_after(),
        None,
        "",
        None,
    );
    let (_, cancel) = transaction_parts(match cancel {
        Ok(value) => value,
        Err(error) => panic!("cancel composition: {error}"),
    });
    assert!(!cancel.should_parse());
    assert!(document.composition().is_none());
    assert_eq!(document.materialize_text(), "abc");
    assert!(document.revision() > before);
    assert_eq!(document.undo_history().undo_len(), 0);
}

#[test]
fn pending_bold_wraps_once_then_active_plain_text_extends() {
    let mut document = DocumentBuffer::new();
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(value) => value,
        Err(error) => panic!("initial pending projection: {error}"),
    };
    let pending = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0));
    let plan = formatting_plan(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        collapsed(0),
        FormattingCommand::ApplyPending {
            pending,
            replacement: "中".to_owned(),
            input_kind: PendingFormatInputKind::Ordinary,
        },
    ));
    let first = match crate::input::apply_formatting_plan(&mut document, plan) {
        Ok(value) => value,
        Err(error) => panic!("pending bold input: {error}"),
    };
    let (projection, selection, active) = apply_rich_input_outcome(&projection, &document, first);
    let active = match active {
        Some(value) => value,
        None => panic!("pending bold must activate"),
    };
    assert_eq!(document.materialize_text(), "**中**");
    assert_eq!(projected_text(&projection, &document), "中");
    assert_eq!(document.undo_history().undo_len(), 1);
    assert_eq!(
        active.phase(),
        PendingInlineFormatPhase::Active {
            content_span: match umark_document::SourceSpan::try_new(
                Utf8Offset::new(2),
                Utf8Offset::new(5),
            ) {
                Ok(value) => value,
                Err(error) => panic!("active content span: {error}"),
            }
        }
    );

    let paste_plan = formatting_plan(FormattingPlanner::plan_active_pending_replacement(
        active,
        selection.ordered_span(),
        selection.ordered_span(),
        selection,
        document.revision(),
        "文",
        PendingFormatInputKind::Paste,
    ));
    let paste = match crate::input::apply_formatting_plan(&mut document, paste_plan) {
        Ok(value) => value,
        Err(error) => panic!("active pending paste: {error}"),
    };
    let (projection, selection, active) = apply_rich_input_outcome(&projection, &document, paste);
    let active = match active {
        Some(value) => value,
        None => panic!("active pending range must extend"),
    };
    assert_eq!(document.materialize_text(), "**中文**");
    assert_eq!(projected_text(&projection, &document), "中文");
    assert_eq!(document.undo_history().undo_len(), 2);
    assert!(matches!(
        active.phase(),
        PendingInlineFormatPhase::Active { content_span }
            if content_span.start() == Utf8Offset::new(2)
                && content_span.end() == Utf8Offset::new(8)
    ));
    let revision = document.revision();
    assert!(matches!(
        FormattingPlanner::plan_active_pending_replacement(
            active,
            selection.ordered_span(),
            selection.ordered_span(),
            selection,
            revision,
            "*",
            PendingFormatInputKind::Ordinary,
        ),
        FormattingDecision::RequiresSplit(_)
    ));
    assert_eq!(document.revision(), revision);
    assert_eq!(document.materialize_text(), "**中文**");

    let undo_paste = document.undo();
    assert!(matches!(undo_paste, Ok(Some(_))));
    assert_eq!(document.materialize_text(), "**中**");
    let undo_format = document.undo();
    assert!(matches!(undo_format, Ok(Some(_))));
    assert_eq!(document.materialize_text(), "");
    let redo_format = document.redo();
    assert!(matches!(redo_format, Ok(Some(_))));
    assert_eq!(document.materialize_text(), "**中**");
}

#[test]
fn pending_italic_ime_marks_plain_then_commits_one_formatted_history_unit() {
    let mut document = DocumentBuffer::new();
    let parsed = parse(&document);
    let mut projection = match RichProjection::build(&document, &parsed) {
        Ok(value) => value,
        Err(error) => panic!("initial IME projection: {error}"),
    };
    let pending = PendingInlineFormat::new(PendingInlineFormatKind::Italic, Utf8Offset::new(0));
    let template = match FormattingPlanner::begin_pending_composition(
        &document.snapshot(),
        &parsed,
        collapsed(0),
        pending,
    ) {
        PendingCompositionPreparation::Prepared(value) => value,
        other => panic!("pending IME preparation: {other:?}"),
    };

    let begin = match crate::input::replace_marked(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..0),
        "中",
        Some(1..1),
    ) {
        Ok(value) => value,
        Err(error) => panic!("pending IME begin: {error}"),
    };
    let (next, selection, _) = apply_rich_input_outcome(&projection, &document, begin);
    projection = next;
    assert_eq!(document.materialize_text(), "中");
    assert_eq!(document.undo_history().undo_len(), 0);
    assert!(document.composition().is_some());

    let update = match crate::input::replace_marked(
        &mut document,
        &projection,
        selection,
        None,
        "中文",
        Some(2..2),
    ) {
        Ok(value) => value,
        Err(error) => panic!("pending IME update: {error}"),
    };
    let (next, _, _) = apply_rich_input_outcome(&projection, &document, update);
    projection = next;
    assert_eq!(document.materialize_text(), "中文");
    assert_eq!(document.undo_history().undo_len(), 0);
    let composition = match document.composition() {
        Some(value) => value,
        None => panic!("composition must remain active before commit"),
    };
    assert_eq!(composition.original_range(), template.original_range());
    assert_eq!(composition.revision_started(), template.revision_started());
    assert_eq!(composition.selection_before(), template.selection_before());
    let plan = formatting_plan(template.finalize(
        composition.current_range(),
        composition.selection_current(),
        composition.revision_current(),
        "中文",
    ));
    let commit = match crate::input::commit_formatting_composition(&mut document, plan) {
        Ok(value) => value,
        Err(error) => panic!("pending IME commit: {error}"),
    };
    let (projection, selection, active) = apply_rich_input_outcome(&projection, &document, commit);
    assert_eq!(document.materialize_text(), "*中文*");
    assert_eq!(projected_text(&projection, &document), "中文");
    assert!(document.composition().is_none());
    assert_eq!(document.undo_history().undo_len(), 1);
    assert_eq!(selection.head.offset, Utf8Offset::new(7));
    assert!(matches!(
        active.map(PendingInlineFormat::phase),
        Some(PendingInlineFormatPhase::Active { content_span })
            if content_span.start() == Utf8Offset::new(1)
                && content_span.end() == Utf8Offset::new(7)
    ));
    let active = match active {
        Some(value) => value,
        None => panic!("pending IME format must remain active"),
    };
    let marked = match crate::input::replace_marked(
        &mut document,
        &projection,
        selection,
        Some(2..2),
        "人民",
        Some(2..2),
    ) {
        Ok(value) => value,
        Err(error) => panic!("active pending IME begin: {error}"),
    };
    let (projection, _, _) = apply_rich_input_outcome(&projection, &document, marked);
    assert_eq!(document.materialize_text(), "*中文人民*");
    assert_eq!(document.undo_history().undo_len(), 1);
    let composition = match document.composition() {
        Some(value) => value,
        None => panic!("active pending composition must exist"),
    };
    let active_plan = formatting_plan(FormattingPlanner::plan_active_pending_replacement(
        active,
        composition.original_range(),
        composition.current_range(),
        composition.selection_current(),
        composition.revision_current(),
        "人民",
        PendingFormatInputKind::CompositionCommit,
    ));
    let active_commit =
        match crate::input::commit_formatting_composition(&mut document, active_plan) {
            Ok(value) => value,
            Err(error) => panic!("active pending IME commit: {error}"),
        };
    let (projection, _, active) = apply_rich_input_outcome(&projection, &document, active_commit);
    assert_eq!(document.materialize_text(), "*中文人民*");
    assert_eq!(projected_text(&projection, &document), "中文人民");
    assert_eq!(document.undo_history().undo_len(), 2);
    assert!(matches!(
        active.map(PendingInlineFormat::phase),
        Some(PendingInlineFormatPhase::Active { content_span })
            if content_span.start() == Utf8Offset::new(1)
                && content_span.end() == Utf8Offset::new(13)
    ));
    assert!(matches!(document.undo(), Ok(Some(_))));
    assert_eq!(document.materialize_text(), "*中文*");
    assert!(matches!(document.undo(), Ok(Some(_))));
    assert_eq!(document.materialize_text(), "");
}

#[test]
fn active_pending_ime_rejects_unsafe_marked_text_before_mutation() {
    let mut document = DocumentBuffer::from_text("**中**");
    let mut projection = project(&document);
    let active = match PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0))
        .activated(Utf8Offset::new(0), span(2, 5))
    {
        Some(value) => value,
        None => panic!("test bold range must activate"),
    };
    let caret = collapsed(5);
    let revision = document.revision();
    assert!(matches!(
        FormattingPlanner::plan_active_pending_replacement(
            active,
            caret.ordered_span(),
            caret.ordered_span(),
            caret,
            revision,
            "*",
            PendingFormatInputKind::CompositionCommit,
        ),
        FormattingDecision::RequiresSplit(_)
    ));
    assert_eq!(document.materialize_text(), "**中**");
    assert_eq!(document.revision(), revision);
    assert!(document.composition().is_none());

    let safe_begin = FormattingPlanner::plan_active_pending_replacement(
        active,
        caret.ordered_span(),
        caret.ordered_span(),
        caret,
        document.revision(),
        "人",
        PendingFormatInputKind::CompositionCommit,
    );
    assert!(matches!(safe_begin, FormattingDecision::Applicable(_)));
    let marked = match crate::input::replace_marked(
        &mut document,
        &projection,
        caret,
        None,
        "人",
        Some(1..1),
    ) {
        Ok(value) => value,
        Err(error) => panic!("safe active marked begin: {error}"),
    };
    projection = apply_rich_input_outcome(&projection, &document, marked).0;
    assert_eq!(projected_text(&projection, &document), "中人");
    let composition = match document.composition() {
        Some(value) => value,
        None => panic!("safe marked begin must create composition"),
    };
    let marked_revision = document.revision();
    let marked_source = document.materialize_text();
    assert!(matches!(
        FormattingPlanner::plan_active_pending_replacement(
            active,
            composition.original_range(),
            composition.current_range(),
            composition.selection_current(),
            composition.revision_current(),
            "*",
            PendingFormatInputKind::CompositionCommit,
        ),
        FormattingDecision::RequiresSplit(_)
    ));
    assert_eq!(document.materialize_text(), marked_source);
    assert_eq!(document.revision(), marked_revision);
    assert_eq!(document.composition(), Some(composition));
}

#[test]
fn pending_format_escape_cancels_marked_text_without_markers_or_history() {
    let mut document = DocumentBuffer::new();
    let projection = project(&document);
    let begin = match crate::input::replace_marked(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..0),
        "中文",
        Some(2..2),
    ) {
        Ok(value) => value,
        Err(error) => panic!("escape test marked begin: {error}"),
    };
    let (projection, selection, _) = apply_rich_input_outcome(&projection, &document, begin);
    let cancel =
        match crate::input::replace_marked(&mut document, &projection, selection, None, "", None) {
            Ok(value) => value,
            Err(error) => panic!("escape test marked cancel: {error}"),
        };
    let _ = apply_rich_input_outcome(&projection, &document, cancel);
    assert_eq!(document.materialize_text(), "");
    assert!(document.composition().is_none());
    assert_eq!(document.undo_history().undo_len(), 0);
}

#[test]
fn heading_space_rule_is_immediate_and_undo_removes_only_space() {
    for count in 1..=6 {
        let hashes = "#".repeat(count);
        let mut document = DocumentBuffer::new();
        let mut projection = project(&document);
        let mut selection = collapsed(0);
        for _ in 0..count {
            let hash = crate::input::replace_committed(
                &mut document,
                &projection,
                selection,
                None,
                "#",
                EditKind::Rich,
            );
            let (edited, outcome) = transaction_parts(match hash {
                Ok(value) => value,
                Err(error) => panic!("optimistic hash insertion: {error}"),
            });
            selection = outcome.selection_after();
            projection = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
                Ok(value) => value.into_projection(),
                Err(error) => panic!("optimistic hash projection: {error}"),
            };
        }
        assert_eq!(document.materialize_text(), hashes);
        assert_eq!(projection.blocks()[0].kind, RichBlockKind::Paragraph);
        let result = crate::input::replace_committed(
            &mut document,
            &projection,
            selection,
            None,
            " ",
            EditKind::Rich,
        );
        let (edited, outcome) = transaction_parts(match result {
            Ok(value) => value,
            Err(error) => panic!("heading trigger insertion: {error}"),
        });
        let optimistic = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
            Ok(value) => value.into_projection(),
            Err(error) => panic!("heading optimistic projection: {error}"),
        };
        let triggered =
            match apply_heading_trigger(&optimistic, &document, outcome.selection_after().head) {
                Ok(Some(value)) => value,
                Ok(None) => panic!("valid heading trigger was ignored"),
                Err(error) => panic!("heading trigger projection: {error}"),
            };
        assert!(matches!(
            triggered.projection.blocks()[0].kind,
            RichBlockKind::Heading(_)
        ));
        let undo = document.undo();
        assert!(matches!(undo, Ok(Some(_))));
        assert_eq!(document.materialize_text(), hashes);
    }
}

#[test]
fn seven_hashes_never_trigger_heading_rule() {
    let mut document = DocumentBuffer::from_text("#######");
    let projection = project(&document);
    let result = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(7),
        Some(7..7),
        " ",
        EditKind::Rich,
    );
    let (edited, outcome) = transaction_parts(match result {
        Ok(value) => value,
        Err(error) => panic!("literal hashes insertion: {error}"),
    });
    let optimistic = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
        Ok(value) => value.into_projection(),
        Err(error) => panic!("literal hashes optimistic projection: {error}"),
    };
    assert!(matches!(
        apply_heading_trigger(&optimistic, &document, outcome.selection_after().head),
        Ok(None)
    ));
    assert_eq!(document.materialize_text(), "####### ");
}

#[test]
fn committed_history_undo_and_redo_preserve_exact_unicode() {
    let mut document = DocumentBuffer::from_text("中😀");
    let projection = project(&document);
    let end = document.len_bytes();
    let inserted = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(end),
        None,
        "🇨🇳",
        EditKind::Rich,
    );
    assert!(inserted.is_ok());
    assert_eq!(document.materialize_text(), "中😀🇨🇳");

    let undo = crate::input::history(&mut document, HistoryDirection::Undo);
    assert!(matches!(undo, Ok(RichInputOutcome::History { .. })));
    assert_eq!(document.materialize_text(), "中😀");

    let redo = crate::input::history(&mut document, HistoryDirection::Redo);
    assert!(matches!(redo, Ok(RichInputOutcome::History { .. })));
    assert_eq!(document.materialize_text(), "中😀🇨🇳");
}

struct FailingClipboard {
    writes: Cell<usize>,
}

struct RecordingClipboard {
    writes: Cell<usize>,
    text: RefCell<Option<String>>,
}

impl crate::clipboard::ClipboardWrite for RecordingClipboard {
    fn write_plain_text(&self, text: String) -> Result<(), String> {
        self.writes.set(self.writes.get().saturating_add(1));
        self.text.replace(Some(text));
        Ok(())
    }
}

impl crate::clipboard::ClipboardWrite for FailingClipboard {
    fn write_plain_text(&self, _: String) -> Result<(), String> {
        self.writes.set(self.writes.get().saturating_add(1));
        Err(String::from("test clipboard unavailable"))
    }
}

#[test]
fn clipboard_copy_is_marker_free_and_failed_cut_write_never_mutates() {
    let document = DocumentBuffer::from_text("**bold**");
    let projection = project(&document);
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(document.len_bytes())),
    );
    let copy = crate::clipboard::stage_copy(&document, &projection, selection);
    match copy {
        Ok(Some(staged)) => assert_eq!(staged.text(), "bold"),
        other => panic!("visible marker-free copy must stage: {other:?}"),
    }

    let cut_document = DocumentBuffer::from_text("plain");
    let cut_projection = project(&cut_document);
    let cut_selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(cut_document.len_bytes())),
    );
    let cut = crate::clipboard::stage_cut(&cut_document, &cut_projection, cut_selection);
    let staged = match cut {
        Ok(Some(staged)) => staged,
        other => panic!("editable cut must stage: {other:?}"),
    };
    let revision = cut_document.revision();
    let writer = FailingClipboard {
        writes: Cell::new(0),
    };
    assert!(crate::clipboard::write_staged_cut(&writer, &staged).is_err());
    assert_eq!(writer.writes.get(), 1);
    assert_eq!(cut_document.revision(), revision);
    assert_eq!(cut_document.materialize_text(), "plain");
}

#[test]
fn adjacent_plain_blocks_cut_as_one_exact_transaction_and_one_undo() {
    for source in ["alpha\n\nbeta", "# Alpha\n\n## Beta"] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        assert_eq!(projection.blocks().len(), 2, "{source:?}");
        assert!(projection.blocks().iter().all(|block| matches!(
            block.kind,
            RichBlockKind::Paragraph | RichBlockKind::Heading(_)
        )));
        let first_content = projection.blocks()[0]
            .content_span
            .unwrap_or_else(|| panic!("first content span"));
        let second_content = projection.blocks()[1]
            .content_span
            .unwrap_or_else(|| panic!("second content span"));
        let start = Utf8Offset::new(first_content.end().get().saturating_sub(2));
        let end = Utf8Offset::new(second_content.start().get().saturating_add(2));
        let selection = Selection::new(TextAnchor::before(start), TextAnchor::after(end));
        assert!(crate::clipboard::deletion_is_structure_safe(
            &document,
            &projection,
            selection.ordered_span(),
        ));
        let staged = match crate::clipboard::stage_cut(&document, &projection, selection) {
            Ok(Some(staged)) => staged,
            other => panic!("adjacent plain cut must stage: {other:?}"),
        };
        let writer = RecordingClipboard {
            writes: Cell::new(0),
            text: RefCell::new(None),
        };
        assert!(crate::clipboard::write_staged_cut(&writer, &staged).is_ok());
        assert_eq!(writer.writes.get(), 1);

        let before_revision = document.revision();
        let outcome = match crate::input::replace_committed(
            &mut document,
            &projection,
            selection,
            None,
            "",
            EditKind::Delete,
        ) {
            Ok(outcome) => outcome,
            Err(error) => panic!("adjacent plain deletion must commit: {error}"),
        };
        let (_, transaction) = transaction_parts(outcome);
        assert!(transaction.is_changed());
        assert_eq!(transaction.revision_before(), before_revision);
        assert_eq!(document.undo_history().undo_len(), 1);
        assert_eq!(document.undo_history().redo_len(), 0);
        assert!(!document.materialize_text().contains('\n'));

        let undone = match document.undo() {
            Ok(Some(outcome)) => outcome,
            other => panic!("one Undo must restore adjacent cut: {other:?}"),
        };
        assert_eq!(undone.transaction_count(), 1);
        assert_eq!(undone.changed_edit_count(), 1);
        assert_eq!(document.materialize_text(), source);
        assert_eq!(document.undo_history().undo_len(), 0);
        assert_eq!(document.undo_history().redo_len(), 1);
    }
}

#[test]
fn cross_block_delete_rejects_non_plain_or_non_adjacent_structure() {
    for source in [
        "alpha\n\n- beta",
        "alpha\n\n> beta",
        "alpha\n\n| a |\n| - |\n| b |",
        "alpha\n\n<div>beta</div>",
        "alpha\n\n**beta**",
        "alpha\n\nmid\n\nbeta",
    ] {
        let document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let first = projection
            .blocks()
            .first()
            .and_then(|block| block.content_span)
            .unwrap_or_else(|| panic!("fixture first content"));
        let last = projection
            .blocks()
            .last()
            .and_then(|block| block.content_span.or(Some(block.source_span)))
            .unwrap_or_else(|| panic!("fixture last content"));
        let range = SourceSpan::try_new(
            Utf8Offset::new(first.end().get().saturating_sub(1)),
            Utf8Offset::new(last.start().get().saturating_add(1)),
        )
        .unwrap_or_else(|error| panic!("fixture range: {error}"));
        assert!(
            !crate::clipboard::adjacent_plain_block_deletion_is_structure_safe(
                &document,
                &projection,
                range,
            ),
            "{source:?}"
        );
    }
}

#[test]
fn copy_crosses_atomic_content_but_cut_fails_closed() {
    let document = DocumentBuffer::from_text("left ![alt](asset.png) right");
    let projection = project(&document);
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(document.len_bytes())),
    );
    let copied = crate::clipboard::stage_copy(&document, &projection, selection);
    assert!(matches!(copied, Ok(Some(_))));
    let cut = crate::clipboard::stage_cut(&document, &projection, selection);
    assert!(matches!(
        cut,
        Err(crate::clipboard::RichClipboardError::CutNotIdentityEditable { .. })
    ));
    assert_eq!(document.materialize_text(), "left ![alt](asset.png) right");
}

#[test]
fn formatted_content_cut_copies_once_but_deletion_fails_closed() {
    let document = DocumentBuffer::from_text("**bold**");
    let projection = project(&document);
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(2)),
        TextAnchor::after(Utf8Offset::new(6)),
    );
    let revision = document.revision();
    let error = match crate::clipboard::stage_cut(&document, &projection, selection) {
        Err(error @ crate::clipboard::RichClipboardError::CutNotIdentityEditable { .. }) => error,
        other => panic!("formatted-label cut must fail closed: {other:?}"),
    };
    assert!(!crate::clipboard::deletion_is_structure_safe(
        &document,
        &projection,
        selection.ordered_span(),
    ));
    let fallback = match error.copy_only_fallback() {
        Some(value) => value,
        None => panic!("unsafe cut must retain its visible copy fallback"),
    };
    let writer = RecordingClipboard {
        writes: Cell::new(0),
        text: RefCell::new(None),
    };
    assert!(crate::clipboard::write_staged(&writer, fallback).is_ok());
    assert_eq!(writer.writes.get(), 1);
    assert_eq!(writer.text.borrow().as_deref(), Some("bold"));
    assert_eq!(document.revision(), revision);
    assert_eq!(document.materialize_text(), "**bold**");

    let edges = DocumentBuffer::from_text("**a b**");
    let edge_projection = project(&edges);
    assert!(!crate::clipboard::deletion_is_structure_safe(
        &edges,
        &edge_projection,
        span(2, 3),
    ));
    assert!(!crate::clipboard::deletion_is_structure_safe(
        &edges,
        &edge_projection,
        span(4, 5),
    ));
    assert!(crate::clipboard::deletion_is_structure_safe(
        &edges,
        &edge_projection,
        span(3, 4),
    ));

    let atomic_edges = DocumentBuffer::from_text("**a &amp; b**");
    let atomic_projection = project(&atomic_edges);
    let atomic_revision = atomic_edges.revision();
    for unsafe_span in [span(2, 3), span(10, 11)] {
        assert!(!crate::clipboard::deletion_is_structure_safe(
            &atomic_edges,
            &atomic_projection,
            unsafe_span,
        ));
        let selection = Selection::new(
            TextAnchor::before(unsafe_span.start()),
            TextAnchor::after(unsafe_span.end()),
        );
        assert!(matches!(
            crate::clipboard::stage_cut(&atomic_edges, &atomic_projection, selection),
            Err(crate::clipboard::RichClipboardError::CutNotIdentityEditable { .. })
        ));
        assert_eq!(atomic_edges.revision(), atomic_revision);
        assert_eq!(atomic_edges.materialize_text(), "**a &amp; b**");
    }

    let plain = DocumentBuffer::from_text("plain paragraph");
    let plain_projection = project(&plain);
    let plain_selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(1)),
        TextAnchor::after(Utf8Offset::new(5)),
    );
    assert!(crate::clipboard::deletion_is_structure_safe(
        &plain,
        &plain_projection,
        plain_selection.ordered_span(),
    ));
    assert!(matches!(
        crate::clipboard::stage_cut(&plain, &plain_projection, plain_selection),
        Ok(Some(_))
    ));

    let mut cut_success = DocumentBuffer::from_text("plain paragraph");
    let cut_projection = project(&cut_success);
    let cut_selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(1)),
        TextAnchor::after(Utf8Offset::new(5)),
    );
    let staged = match crate::clipboard::stage_cut(&cut_success, &cut_projection, cut_selection) {
        Ok(Some(staged)) => staged,
        other => panic!("safe cut must stage before mutation: {other:?}"),
    };
    let writer = RecordingClipboard {
        writes: Cell::new(0),
        text: RefCell::new(None),
    };
    assert!(crate::clipboard::write_staged_cut(&writer, &staged).is_ok());
    let deleted = match crate::input::replace_committed(
        &mut cut_success,
        &cut_projection,
        cut_selection,
        Some(1..5),
        "",
        EditKind::Delete,
    ) {
        Ok(outcome) => outcome,
        Err(error) => panic!("safe staged cut deletion failed: {error}"),
    };
    assert!(matches!(
        apply_platform_outcome(&cut_projection, &cut_success, deleted),
        OptimisticProjectionOutcome::PendingReparse { .. }
    ));
    assert_eq!(writer.writes.get(), 1);
    assert_eq!(writer.text.borrow().as_deref(), Some("lain"));
    assert_eq!(cut_success.materialize_text(), "p paragraph");
    let _ = project(&cut_success);

    let heading = DocumentBuffer::from_text("# Heading");
    let heading_projection = project(&heading);
    assert!(crate::clipboard::deletion_is_structure_safe(
        &heading,
        &heading_projection,
        span(2, 3),
    ));

    let mixed = DocumentBuffer::from_text("plain [link](url) tail");
    let mixed_projection = project(&mixed);
    assert!(crate::clipboard::deletion_is_structure_safe(
        &mixed,
        &mixed_projection,
        span(0, 1),
    ));

    for (source, unsafe_span) in [("a _b_", span(1, 2)), ("_b_ c", span(3, 4))] {
        let adjacent = DocumentBuffer::from_text(source);
        let adjacent_projection = project(&adjacent);
        assert!(!crate::clipboard::deletion_is_structure_safe(
            &adjacent,
            &adjacent_projection,
            unsafe_span,
        ));
        let selection = Selection::new(
            TextAnchor::before(unsafe_span.start()),
            TextAnchor::after(unsafe_span.end()),
        );
        assert!(matches!(
            crate::clipboard::stage_cut(&adjacent, &adjacent_projection, selection),
            Err(crate::clipboard::RichClipboardError::CutNotIdentityEditable { .. })
        ));
        assert_eq!(adjacent.materialize_text(), source);
    }

    for (source, unsafe_span) in [("a* x*a", span(2, 3)), ("a~ x~a", span(2, 3))] {
        let remote = DocumentBuffer::from_text(source);
        let remote_projection = project(&remote);
        assert!(!crate::clipboard::deletion_is_structure_safe(
            &remote,
            &remote_projection,
            unsafe_span,
        ));
        let selection = Selection::new(
            TextAnchor::before(unsafe_span.start()),
            TextAnchor::after(unsafe_span.end()),
        );
        assert!(matches!(
            crate::clipboard::stage_cut(&remote, &remote_projection, selection),
            Err(crate::clipboard::RichClipboardError::CutNotIdentityEditable { .. })
        ));
        assert_eq!(remote.materialize_text(), source);
    }

    let leading_indentation = DocumentBuffer::from_text("aaa a");
    let leading_projection = project(&leading_indentation);
    assert!(!crate::clipboard::deletion_is_structure_safe(
        &leading_indentation,
        &leading_projection,
        span(0, 3),
    ));
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(3)),
    );
    assert!(matches!(
        crate::clipboard::stage_cut(&leading_indentation, &leading_projection, selection),
        Err(crate::clipboard::RichClipboardError::CutNotIdentityEditable { .. })
    ));
    assert_eq!(leading_indentation.materialize_text(), "aaa a");

    for (source, unsafe_span) in [
        ("foo@bar. xcom", span(8, 10)),
        ("www. xexample.com", span(4, 6)),
        ("https: x//example.com", span(6, 8)),
    ] {
        let autolink_join = DocumentBuffer::from_text(source);
        let autolink_projection = project(&autolink_join);
        assert!(!crate::clipboard::deletion_is_structure_safe(
            &autolink_join,
            &autolink_projection,
            unsafe_span,
        ));
        let selection = Selection::new(
            TextAnchor::before(unsafe_span.start()),
            TextAnchor::after(unsafe_span.end()),
        );
        assert!(matches!(
            crate::clipboard::stage_cut(&autolink_join, &autolink_projection, selection),
            Err(crate::clipboard::RichClipboardError::CutNotIdentityEditable { .. })
        ));
        assert_eq!(autolink_join.materialize_text(), source);
    }

    for (source, unsafe_span) in [("_😀x_", span(1, 5)), ("_e\u{301}x_", span(1, 2))] {
        let unknown_boundary = DocumentBuffer::from_text(source);
        let unknown_projection = project(&unknown_boundary);
        assert!(!crate::clipboard::deletion_is_structure_safe(
            &unknown_boundary,
            &unknown_projection,
            unsafe_span,
        ));
        assert_eq!(unknown_boundary.materialize_text(), source);
    }
}

#[test]
fn heading_enter_and_backspace_apply_exact_source_outcomes() {
    let metadata = DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Absent, LineEnding::CrLf);
    let mut middle = DocumentBuffer::from_text_with_metadata("## Hello", metadata);
    let middle_projection = project(&middle);
    let middle_block = &middle_projection.blocks()[0];
    let middle_content = match middle_block.content_span {
        Some(span) => span,
        None => panic!("ATX heading must expose content"),
    };
    let middle_caret = Utf8Offset::new(middle_content.start().get() + 2);
    let middle_plan = crate::input_rules::plan_heading_enter(
        middle_block.source_span,
        span(
            middle_block.source_span.start().get(),
            middle_content.start().get(),
        ),
        middle_content,
        middle_caret,
        umark_render_model::HeadingLevel::H2,
        LineEnding::CrLf,
    );
    let (range, replacement) = match middle_plan {
        Some(crate::input_rules::HeadingEnterPlan::Split { caret, insertion }) => {
            (caret, insertion)
        }
        other => panic!("middle heading Enter plan: {other:?}"),
    };
    let middle_outcome = crate::input::replace_source_span(
        &mut middle,
        &middle_projection,
        0,
        collapsed(middle_caret.get()),
        range,
        replacement,
        EditKind::Rich,
    );
    assert!(middle_outcome.is_ok());
    assert_eq!(middle.materialize_text(), "## He\r\nllo");

    let mut end = DocumentBuffer::from_text("## Hello");
    let end_projection = project(&end);
    let end_block = &end_projection.blocks()[0];
    let end_content = match end_block.content_span {
        Some(span) => span,
        None => panic!("ATX heading must expose content"),
    };
    let end_plan = crate::input_rules::plan_heading_enter(
        end_block.source_span,
        span(
            end_block.source_span.start().get(),
            end_content.start().get(),
        ),
        end_content,
        end_content.end(),
        umark_render_model::HeadingLevel::H2,
        LineEnding::Lf,
    );
    let (range, replacement) = match end_plan {
        Some(crate::input_rules::HeadingEnterPlan::ParagraphAfter { caret, insertion }) => {
            (caret, insertion)
        }
        other => panic!("end heading Enter plan: {other:?}"),
    };
    let end_outcome = crate::input::replace_source_span(
        &mut end,
        &end_projection,
        0,
        collapsed(end_content.end().get()),
        range,
        replacement,
        EditKind::Rich,
    );
    assert!(end_outcome.is_ok());
    assert_eq!(end.materialize_text(), "## Hello\n");

    let mut empty = DocumentBuffer::from_text("## ");
    let empty_projection = project(&empty);
    let empty_block = &empty_projection.blocks()[0];
    assert!(empty_block.content_span.is_none());
    let empty_content = umark_document::SourceSpan::empty_at(empty_block.source_span.end());
    let empty_marker = span(
        empty_block.source_span.start().get(),
        empty_content.start().get(),
    );
    let empty_plan = crate::input_rules::plan_heading_enter(
        empty_block.source_span,
        empty_marker,
        empty_content,
        empty_content.start(),
        umark_render_model::HeadingLevel::H2,
        LineEnding::Lf,
    );
    let removal = match empty_plan {
        Some(crate::input_rules::HeadingEnterPlan::ExitEmpty { marker_span }) => marker_span,
        other => panic!("empty heading Enter plan: {other:?}"),
    };
    let empty_outcome = crate::input::replace_source_span(
        &mut empty,
        &empty_projection,
        0,
        collapsed(empty_content.start().get()),
        removal,
        "",
        EditKind::Rich,
    );
    assert!(empty_outcome.is_ok());
    assert_eq!(empty.materialize_text(), "");

    let mut backspace = DocumentBuffer::from_text("## Hello");
    let backspace_projection = project(&backspace);
    let block = &backspace_projection.blocks()[0];
    let content = match block.content_span {
        Some(span) => span,
        None => panic!("ATX heading must expose content"),
    };
    let marker = span(block.source_span.start().get(), content.start().get());
    let removal = match crate::input_rules::heading_backspace_span(marker, content, content.start())
    {
        Some(span) => span,
        None => panic!("heading-start backspace must remove marker"),
    };
    let backspace_outcome = crate::input::replace_source_span(
        &mut backspace,
        &backspace_projection,
        0,
        collapsed(content.start().get()),
        removal,
        "",
        EditKind::Rich,
    );
    assert!(backspace_outcome.is_ok());
    assert_eq!(backspace.materialize_text(), "Hello");
}

fn span(start: usize, end: usize) -> umark_document::SourceSpan {
    match umark_document::SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
        Ok(span) => span,
        Err(error) => panic!("test span: {error}"),
    }
}

#[test]
fn candidate_range_validation_rejects_malformed_utf16_without_mutation() {
    let document = DocumentBuffer::from_text("A😀中");
    let projection = project(&document);
    let revision = document.revision();
    let reversed_start = projection.visual_index().len_utf16().get();
    let reversed_end = 1;
    assert!(crate::input_handler::validate_candidate_range(&document, &projection, 1..3).is_ok());
    assert!(
        crate::input_handler::validate_candidate_range(
            &document,
            &projection,
            reversed_start..reversed_end,
        )
        .is_err()
    );
    assert!(crate::input_handler::validate_candidate_range(&document, &projection, 2..2).is_err());
    assert!(crate::input_handler::validate_candidate_range(&document, &projection, 0..99).is_err());
    assert_eq!(document.revision(), revision);
}

#[test]
fn semantic_inline_style_runs_reach_gpui_text_runs() {
    let document = DocumentBuffer::from_text("*em* **strong** ~~strike~~ [link](dest) `code`");
    let projection = project(&document);
    let block = &projection.blocks()[0];
    let theme = umark_theme::umark_light();
    let palette = crate::theme::RichPalette::new(&theme);
    let runs = crate::editor::text_runs_for_line(
        &theme,
        block,
        0,
        block.visual_map.len_utf8().get(),
        gpui::Font::default(),
        palette.body,
    );
    assert!(runs.len() > 5);
    assert!(
        runs.iter()
            .any(|run| run.font.style == gpui::FontStyle::Italic)
    );
    assert!(
        runs.iter()
            .any(|run| run.font.weight == gpui::FontWeight::BOLD)
    );
    assert!(runs.iter().any(|run| run.strikethrough.is_some()));
    let code_font = crate::theme::font_family(&theme.typography.markdown.inline_code.font);
    assert!(
        runs.iter()
            .any(|run| run.font.family == code_font && run.color == palette.inline_code_text),
        "inline code must switch to the monospace code font and color"
    );
    assert!(
        runs.iter().all(|run| run.background_color.is_none()),
        "inline code background is painted as a rounded pill, not a flat run background"
    );
    assert!(runs.iter().any(|run| run.color == palette.link));
    assert_eq!(
        runs.iter().map(|run| run.len).sum::<usize>(),
        block.visual_map.len_utf8().get()
    );
}

#[test]
fn entity_input_handler_is_implemented_for_rich_editor() {
    fn assert_handler<T: gpui::EntityInputHandler>() {}
    assert_handler::<crate::RichEditor>();
}

#[gpui::test]
fn caret_entering_a_divider_paints_on_the_marker_line_not_the_row_above(cx: &mut TestAppContext) {
    let source = "above\n\n---\n\n## Heading\n";
    let marker = source
        .find("---")
        .unwrap_or_else(|| panic!("thematic marker"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("caret geometry editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    let caret_and_marker_rows = |window_cx: &mut gpui::VisualTestContext| {
        window_cx.update(|window, cx| window.draw(cx).clear(cx));
        editor.read_with(window_cx, |editor, cx| {
            let projection = editor.projection().unwrap_or_else(|| panic!("projection"));
            let thematic = projection
                .blocks()
                .iter()
                .position(|block| matches!(block.kind, RichBlockKind::ThematicBreak))
                .unwrap_or_else(|| panic!("thematic block"));
            let layouts = &editor.state_ref().layouts;
            let marker_row = layouts
                .iter()
                .find(|layout| layout.block_index == thematic)
                .and_then(|layout| layout.lines.first())
                .map(|line| line.origin.y)
                .unwrap_or_else(|| panic!("mounted thematic line"));
            let caret_row = editor
                .caret_bounds_for_anchor(layouts, editor.selection().head, cx)
                .map(|bounds| bounds.origin.y)
                .unwrap_or_else(|| panic!("mounted caret"));
            (caret_row, marker_row)
        })
    };

    // ArrowDown from the paragraph must paint the caret on the revealed
    // marker line, not on the empty separator row above the divider.
    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed(3), cx)
            .unwrap_or_else(|error| panic!("set paragraph selection: {error}"));
        editor.move_vertical(true, false, window, cx);
    });
    editor.read_with(window_cx, |editor, _| {
        assert_eq!(editor.selection().head.offset, Utf8Offset::new(marker));
    });
    let (caret_row, marker_row) = caret_and_marker_rows(window_cx);
    assert_eq!(
        caret_row, marker_row,
        "ArrowDown into a divider must paint the caret on the --- line"
    );

    // Clicking the divider must also paint the caret on the marker line.
    editor.update_in(window_cx, |editor, _, cx| {
        editor
            .set_selection(collapsed(source.find("Heading").unwrap_or_default()), cx)
            .unwrap_or_else(|error| panic!("set heading selection: {error}"));
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    let point = editor.read_with(window_cx, |editor, _| {
        let projection = editor.projection().unwrap_or_else(|| panic!("projection"));
        let thematic = projection
            .blocks()
            .iter()
            .position(|block| matches!(block.kind, RichBlockKind::ThematicBreak))
            .unwrap_or_else(|| panic!("thematic block"));
        let layout = editor
            .state_ref()
            .layouts
            .iter()
            .find(|layout| layout.block_index == thematic)
            .unwrap_or_else(|| panic!("mounted thematic layout"));
        let viewport = editor
            .viewport_bounds()
            .unwrap_or_else(|| panic!("viewport"));
        gpui::point(
            viewport.origin.x + viewport.size.width / 2.0,
            layout.origin.y + layout.height / 2.0,
        )
    });
    window_cx.simulate_click(point, Modifiers::default());
    editor.read_with(window_cx, |editor, _| {
        assert_eq!(editor.selection().head.offset, Utf8Offset::new(marker));
    });
    let (caret_row, marker_row) = caret_and_marker_rows(window_cx);
    assert_eq!(
        caret_row, marker_row,
        "clicking a divider must paint the caret on the --- line"
    );

    // A caret resting on the blank source gap above the divider keeps the
    // separator row and must not jump down onto the marker line.
    editor.update_in(window_cx, |editor, _, cx| {
        editor
            .set_selection(collapsed(marker - 1), cx)
            .unwrap_or_else(|error| panic!("set blank-gap selection: {error}"));
    });
    let (caret_row, marker_row) = caret_and_marker_rows(window_cx);
    assert!(
        caret_row < marker_row,
        "a blank-gap caret must stay on the separator row above the divider"
    );
    editor.read_with(window_cx, |editor, _| {
        assert!(
            editor.focused_syntax_region().is_none(),
            "a blank-gap caret must not reveal ---"
        );
    });
}

#[gpui::test]
fn walking_right_through_a_revealed_divider_keeps_the_marker_visible(cx: &mut TestAppContext) {
    let source = "above\n\n---\n\nbelow";
    let marker = source
        .find("---")
        .unwrap_or_else(|| panic!("thematic marker"));
    let below = source.find("below").unwrap_or_else(|| panic!("below"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("divider walk editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    editor.update(window_cx, |editor, cx| {
        editor
            .set_selection(collapsed("above".len()), cx)
            .unwrap_or_else(|error| panic!("set paragraph selection: {error}"));
        editor.move_horizontal(true, false, cx);
    });
    let assert_revealed = |window_cx: &mut gpui::VisualTestContext,
                           expected_offset: usize,
                           expected_bias: AnchorBias,
                           step: &str| {
        editor.read_with(window_cx, |editor, _| {
            assert_eq!(
                (editor.selection().head.offset, editor.selection().head.bias),
                (Utf8Offset::new(expected_offset), expected_bias),
                "unexpected head after {step}"
            );
            let focused = editor
                .focused_syntax_region()
                .unwrap_or_else(|| panic!("divider must stay revealed after {step}"));
            assert_eq!(
                focused.unit_kind,
                crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak
            );
        });
    };
    assert_revealed(window_cx, marker, AnchorBias::After, "entering the marker");

    // Walking to the exclusive marker end must keep the reveal active and
    // bind the caret to the marker via a Before-biased head.
    for _ in 0..3 {
        editor.update(window_cx, |editor, cx| {
            editor.move_horizontal(true, false, cx);
        });
    }
    assert_revealed(
        window_cx,
        marker + 3,
        AnchorBias::Before,
        "reaching the marker end",
    );

    // One more step exits the unit and re-renders the divider.
    editor.update(window_cx, |editor, cx| {
        editor.move_horizontal(true, false, cx);
    });
    editor.read_with(window_cx, |editor, _| {
        assert_eq!(editor.selection().head.offset, Utf8Offset::new(below));
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("leaving the divider must move the reveal"));
        assert_ne!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::ThematicBreak,
            "the divider must re-render after the caret leaves it"
        );
    });

    // ArrowLeft from the following paragraph re-enters at the marker end.
    editor.update(window_cx, |editor, cx| {
        editor.move_horizontal(false, false, cx);
    });
    assert_revealed(
        window_cx,
        marker + 3,
        AnchorBias::Before,
        "re-entering from the right",
    );
    for _ in 0..3 {
        editor.update(window_cx, |editor, cx| {
            editor.move_horizontal(false, false, cx);
        });
    }
    assert_revealed(
        window_cx,
        marker,
        AnchorBias::After,
        "walking back to the marker start",
    );
}

#[gpui::test]
fn vertical_navigation_landing_inside_a_rendered_list_marker_snaps_to_its_edge(
    cx: &mut TestAppContext,
) {
    let source = "每一步:\n\n1. 阅读当前代码。\n2. 只实现本步骤范围。\n3. 添加真实测试。\n4. 执行本步骤验证命令。\n5. 更新 `docs/IMPLEMENTATION_STATUS.md`。\n6. 新增对应的 docs/STEP_*_HANDOFF.md。\n7. 建立一个独立 Git commit。\n8. 若所有验收通过,自动进入下一步。\n9. 若失败,生成 docs/BLOCKED_<STEP>.md,然后停止。\n\n不要把多个重大步骤压进一个 commit。\n";
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("marker snap editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    // Reveal an item, then park the caret inside its now-editable source
    // marker so the preferred x of the vertical move lands strictly inside
    // the *rendered* atomic marker of the neighbor item.
    let probe = |window_cx: &mut gpui::VisualTestContext,
                 marker: &str,
                 forward: bool,
                 neighbor: &str,
                 label: &str| {
        let marker_start = source
            .find(marker)
            .unwrap_or_else(|| panic!("marker {marker}"));
        let content = marker_start + marker.len();
        editor.update_in(window_cx, |editor, _, cx| {
            let projection = editor.projection().unwrap_or_else(|| panic!("projection"));
            let owner = projection
                .block_for_source(Utf8Offset::new(content))
                .unwrap_or_else(|| panic!("owner for {label}"));
            editor
                .set_navigation_selection(collapsed(content), owner, cx)
                .unwrap_or_else(|error| panic!("reveal for {label}: {error}"));
        });
        window_cx.update(|window, cx| window.draw(cx).clear(cx));
        editor.update_in(window_cx, |editor, _, cx| {
            editor
                .set_selection(collapsed(marker_start + 1), cx)
                .unwrap_or_else(|error| panic!("marker caret for {label}: {error}"));
        });
        window_cx.update(|window, cx| window.draw(cx).clear(cx));
        editor.update_in(window_cx, |editor, window, cx| {
            editor.move_vertical(forward, false, window, cx);
        });
        window_cx.update(|window, cx| window.draw(cx).clear(cx));
        editor.read_with(window_cx, |editor, _| {
            assert_eq!(
                editor.last_error(),
                None,
                "vertical move must not fail for {label}"
            );
            let head = editor.selection().head.offset.get();
            let neighbor_start = source
                .find(neighbor)
                .unwrap_or_else(|| panic!("neighbor {neighbor}"));
            let neighbor_end = source[neighbor_start..]
                .find('\n')
                .map(|at| neighbor_start + at)
                .unwrap_or(source.len());
            assert!(
                (neighbor_start..=neighbor_end).contains(&head),
                "{label}: caret must land inside the neighbor item, got {head} \
                 (expected {neighbor_start}..={neighbor_end})"
            );
        });
    };

    probe(window_cx, "5. ", false, "4. 执行", "item5 ArrowUp");
    probe(window_cx, "7. ", true, "8. 若所有", "item7 ArrowDown");
}

#[gpui::test]
fn vertical_navigation_landing_on_a_block_end_reveals_its_source(cx: &mut TestAppContext) {
    let source = "a very long paragraph line used to push preferred x far right\n\n> qu\n\nanother very long trailing paragraph used to push preferred x far right\n";
    let quote_end = source
        .find("> qu")
        .map(|start| start + "> qu".len())
        .unwrap_or_else(|| panic!("quote end"));
    let (editor, window_cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(source));
        let parsed = Arc::new(parse(document.read(cx)));
        crate::editor::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("block-end navigation editor: {error}"))
    });
    window_cx.update(|window, cx| window.draw(cx).clear(cx));
    window_cx.update(|window, cx| window.draw(cx).clear(cx));

    // ArrowDown from the end of the long first line lands past the short
    // quote line's last grapheme: exactly the block's exclusive end.
    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed(source.find('\n').unwrap_or_default()), cx)
            .unwrap_or_else(|error| panic!("set long-line selection: {error}"));
        editor.move_vertical(true, false, window, cx);
    });
    editor.read_with(window_cx, |editor, _| {
        assert_eq!(
            (editor.selection().head.offset, editor.selection().head.bias),
            (Utf8Offset::new(quote_end), AnchorBias::Before),
            "ArrowDown must land on the quote end owned by the quote"
        );
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("a caret on the quote end must reveal its source"));
        assert_eq!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::QuoteParagraph
        );
    });

    // ArrowUp from the end of the long trailing paragraph lands on the same
    // position and must reveal as well.
    editor.update_in(window_cx, |editor, window, cx| {
        editor
            .set_selection(collapsed(source.trim_end().len()), cx)
            .unwrap_or_else(|error| panic!("set trailing selection: {error}"));
        editor.move_vertical(false, false, window, cx);
    });
    editor.read_with(window_cx, |editor, _| {
        assert_eq!(
            (editor.selection().head.offset, editor.selection().head.bias),
            (Utf8Offset::new(quote_end), AnchorBias::Before),
            "ArrowUp must land on the quote end owned by the quote"
        );
        let focused = editor
            .focused_syntax_region()
            .unwrap_or_else(|| panic!("ArrowUp onto the quote end must reveal its source"));
        assert_eq!(
            focused.unit_kind,
            crate::focused_syntax::FocusedSyntaxUnitKind::QuoteParagraph
        );
    });
}

#[test]
fn inline_code_inside_an_ordered_list_projects_pill_ranges_per_line() {
    // Item 9 of the user's real plan document: a code span whose content
    // contains an HTML-looking `<STEP>` placeholder inside a long CJK list.
    let source = "每一步：\n\n1. 阅读当前代码、相关 ADR、上一份 handoff 和 `docs/IMPLEMENTATION_STATUS.md`。\n2. 只实现本步骤范围。\n9. 若失败，生成 `docs/BLOCKED_<STEP>.md`，保留最小复现，然后停止。\n\n不要把多个重大步骤压进一个 commit。\n";
    let document = DocumentBuffer::from_text(source);
    let projection = project(&document);
    let list = projection
        .blocks()
        .iter()
        .find(|block| matches!(block.kind, RichBlockKind::List { .. }))
        .unwrap_or_else(|| panic!("the ordered list must project as a rich list"));
    let list_text = {
        let index = projection
            .blocks()
            .iter()
            .position(|block| core::ptr::eq(block, list))
            .unwrap_or_else(|| panic!("list index"));
        projected_block_text(&projection, &document, index)
    };
    assert!(
        !list_text.contains('`'),
        "rendered list text must hide the backtick markers: {list_text:?}"
    );
    let code_start = list_text
        .find("docs/BLOCKED_<STEP>.md")
        .unwrap_or_else(|| panic!("code span content must stay in the rendered text"));
    let code_end = code_start + "docs/BLOCKED_<STEP>.md".len();

    // The last logical line of the list owns exactly one pill covering the
    // code span, expressed in line-local UTF-8 offsets.
    let line_start = list_text[..code_start]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let line_end = list_text[line_start..]
        .find('\n')
        .map_or(list_text.len(), |offset| line_start + offset);
    let ranges = crate::editor::inline_code_ranges_for_line(list, line_start, line_end);
    assert_eq!(
        ranges,
        vec![(code_start - line_start)..(code_end - line_start)],
        "the item-9 line must carry one pill range over its code span"
    );

    // A line without any code span carries no pill ranges.
    let plain_start = list_text
        .find("2. ")
        .unwrap_or_else(|| panic!("plain item"));
    let plain_end = plain_start
        + list_text[plain_start..]
            .find('\n')
            .unwrap_or_else(|| panic!("plain item line end"));
    assert!(
        crate::editor::inline_code_ranges_for_line(list, plain_start, plain_end).is_empty(),
        "a plain list line must not paint a pill"
    );
}

#[test]
fn word_selection_is_unicode_bounded() {
    let text = "中文 hello 👨‍👩‍👧‍👦";
    let span = match umark_document::SourceSpan::try_new(
        Utf8Offset::new(10),
        Utf8Offset::new(10 + text.len()),
    ) {
        Ok(span) => span,
        Err(error) => panic!("test span: {error}"),
    };
    let word = crate::selection::word_span_at(text, span, Utf8Offset::new(17));
    assert_eq!(
        word,
        umark_document::SourceSpan::try_new(Utf8Offset::new(17), Utf8Offset::new(22)).ok()
    );
}
