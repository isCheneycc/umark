use crate::scrolling::{
    RICH_SCROLL_AXIS_DOMINANCE_RATIO, RichScrollAxis, RichScrollInput, RichScrollIntent,
    classify_scroll_intent, plan_scroll_event,
};
use gpui::{AppContext as _, ScrollDelta, ScrollWheelEvent, TestAppContext, point, px};
use std::sync::Arc;
use umark_document::{DocumentBuffer, SourceSpan, Utf8Offset};
use umark_markdown::{MarkdownOptions, parse_snapshot};

fn plan(
    dx: f32,
    dy: f32,
    shift: bool,
    x: f32,
    x_max: f32,
    y: f32,
    y_max: f32,
) -> crate::scrolling::RichScrollPlan {
    plan_scroll_event(RichScrollInput {
        delta_x: dx,
        delta_y: dy,
        shift,
        horizontal_current: x,
        horizontal_maximum: x_max,
        vertical_current: y,
        vertical_maximum: y_max,
    })
    .unwrap_or_else(|error| panic!("scroll plan: {error}"))
}

#[test]
fn vertical_gestures_and_horizontal_noise_choose_document_scroll() {
    for horizontal_maximum in [0.0, 240.0] {
        let result = plan(0.2, -12.0, false, 0.0, horizontal_maximum, 80.0, 500.0);
        assert_eq!(result.chosen_axis, RichScrollAxis::Vertical);
        assert_eq!(result.horizontal_requested, 0.0);
        assert_eq!(result.vertical_requested, 92.0);
    }
    assert_eq!(
        classify_scroll_intent(0.0, -12.0, false, true),
        Ok(RichScrollIntent::Vertical)
    );
}

#[test]
fn no_overflow_and_horizontal_boundary_with_y_fall_through_to_vertical() {
    let unavailable = plan(-8.0, -10.0, false, 0.0, 0.0, 40.0, 500.0);
    assert_eq!(unavailable.chosen_axis, RichScrollAxis::Vertical);
    assert_eq!(unavailable.vertical_requested, 50.0);

    let at_right = plan(-20.0, -2.0, false, 100.0, 100.0, 40.0, 500.0);
    assert_eq!(at_right.chosen_axis, RichScrollAxis::Vertical);
    assert_eq!(at_right.horizontal_requested, 100.0);
    assert_eq!(at_right.vertical_requested, 42.0);
}

#[test]
fn one_hundred_vertical_events_over_overflow_remain_continuous() {
    let mut vertical = 0.0;
    for index in 0..100 {
        let result = plan(0.1, -2.0, false, 0.0, 600.0, vertical, 1_000.0);
        assert_eq!(
            result.chosen_axis,
            RichScrollAxis::Vertical,
            "event {index}"
        );
        assert_eq!(result.horizontal_requested, 0.0, "event {index}");
        vertical = result.vertical_requested;
    }
    assert_eq!(vertical, 200.0);
}

#[test]
fn horizontal_overflow_and_shift_wheel_choose_horizontal_only() {
    for (dx, dy, shift) in [(-20.0, -1.0, false), (0.0, -20.0, true)] {
        let result = plan(dx, dy, shift, 10.0, 200.0, 80.0, 500.0);
        assert_eq!(result.chosen_axis, RichScrollAxis::Horizontal);
        assert_eq!(result.horizontal_requested, 30.0);
        assert_eq!(result.vertical_requested, 80.0);
    }
}

#[test]
fn horizontal_requests_clamp_both_edges_and_pure_boundary_event_is_none() {
    let left = plan(20.0, 0.0, false, 5.0, 100.0, 80.0, 500.0);
    assert_eq!(left.chosen_axis, RichScrollAxis::Horizontal);
    assert_eq!(left.horizontal_requested, 0.0);

    let right = plan(-20.0, 0.0, false, 95.0, 100.0, 80.0, 500.0);
    assert_eq!(right.chosen_axis, RichScrollAxis::Horizontal);
    assert_eq!(right.horizontal_requested, 100.0);

    let blocked = plan(-20.0, 0.0, false, 100.0, 100.0, 80.0, 500.0);
    assert_eq!(blocked.chosen_axis, RichScrollAxis::None);
    assert_eq!(blocked.vertical_requested, 80.0);
}

#[test]
fn gestures_outside_overflow_blocks_never_change_horizontal_offset() {
    let pure_x = plan(-20.0, 0.0, false, 0.0, 0.0, 80.0, 500.0);
    assert_eq!(pure_x.chosen_axis, RichScrollAxis::None);
    assert_eq!(pure_x.horizontal_requested, 0.0);

    let mixed = plan(-20.0, -30.0, false, 0.0, 0.0, 80.0, 500.0);
    assert_eq!(mixed.chosen_axis, RichScrollAxis::Vertical);
    assert_eq!(mixed.vertical_requested, 110.0);
}

#[test]
fn dominance_ratio_and_equal_axis_policy_are_deterministic() {
    assert_eq!(RICH_SCROLL_AXIS_DOMINANCE_RATIO, 1.25);
    assert_eq!(
        classify_scroll_intent(-12.5, -10.0, false, true),
        Ok(RichScrollIntent::Horizontal { delta: -12.5 })
    );
    assert_eq!(
        classify_scroll_intent(-12.49, -10.0, false, true),
        Ok(RichScrollIntent::Vertical)
    );
    assert_eq!(
        classify_scroll_intent(-10.0, -10.0, false, true),
        Ok(RichScrollIntent::Vertical)
    );
}

#[test]
fn mixed_events_apply_exactly_one_axis_without_accumulated_drift() {
    let mut horizontal = 50.0;
    let mut vertical = 100.0;
    for index in 0..100 {
        let (dx, dy) = if index % 2 == 0 {
            (-10.0, -1.0)
        } else {
            (-1.0, -10.0)
        };
        let result = plan(dx, dy, false, horizontal, 1_000.0, vertical, 2_000.0);
        match result.chosen_axis {
            RichScrollAxis::Horizontal => {
                assert_eq!(result.vertical_requested, vertical);
                horizontal = result.horizontal_requested;
            }
            RichScrollAxis::Vertical => {
                assert_eq!(result.horizontal_requested, horizontal);
                vertical = result.vertical_requested;
            }
            RichScrollAxis::None => panic!("event {index} created a dead zone"),
        }
    }
    assert_eq!(horizontal, 550.0);
    assert_eq!(vertical, 600.0);
}

#[gpui::test]
fn actual_code_events_record_continuous_vertical_and_consumed_horizontal_evidence(
    cx: &mut TestAppContext,
) {
    let mut source = String::from("Before\n\n```text\n");
    source.push_str(&"x".repeat(500));
    source.push('\n');
    for index in 0..120 {
        source.push_str(&format!("code line {index}\n"));
    }
    source.push_str("```\n\n");
    for index in 0..100 {
        source.push_str(&format!("After paragraph {index}.\n\n"));
    }
    let code_offset = Utf8Offset::new(
        source
            .find("```text")
            .unwrap_or_else(|| panic!("code source offset")),
    );
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(&source));
        let parsed = Arc::new(
            parse_snapshot(&document.read(cx).snapshot(), &MarkdownOptions::default())
                .unwrap_or_else(|error| panic!("scroll fixture parse: {error}")),
        );
        crate::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("scroll fixture editor: {error}"))
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    editor.update(cx, |editor, cx| {
        assert!(editor.align_source_span_to_top(SourceSpan::empty_at(code_offset), cx));
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));

    let event_position = editor.read_with(cx, |editor, _| {
        let viewport = editor
            .viewport_bounds()
            .unwrap_or_else(|| panic!("scroll fixture viewport"));
        point(viewport.origin.x + px(100.0), viewport.origin.y + px(200.0))
    });
    let vertical_before = editor.read_with(cx, |editor, _| f32::from(editor.state_ref().scroll_y));
    for index in 0..100 {
        cx.simulate_event(ScrollWheelEvent {
            position: event_position,
            delta: ScrollDelta::Pixels(point(px(0.1), px(-2.0))),
            ..Default::default()
        });
        let diagnostic = editor
            .read_with(cx, |editor, _| editor.last_scroll_diagnostic())
            .unwrap_or_else(|| panic!("vertical diagnostic {index}"));
        assert_eq!(
            diagnostic.block_kind,
            crate::scrolling::RichScrollTargetKind::FencedCode,
            "event {index}"
        );
        assert_eq!(
            diagnostic.chosen_axis,
            RichScrollAxis::Vertical,
            "event {index}"
        );
        assert_eq!(
            diagnostic.horizontal_current,
            diagnostic.horizontal_requested
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    let vertical_diagnostic = editor
        .read_with(cx, |editor, _| editor.last_scroll_diagnostic())
        .unwrap_or_else(|| panic!("last vertical diagnostic"));
    assert_eq!(vertical_diagnostic.vertical_before, vertical_before + 198.0);
    assert_eq!(vertical_diagnostic.vertical_after, vertical_before + 200.0);
    assert!(vertical_diagnostic.horizontal_maximum > 0.0);

    cx.simulate_event(ScrollWheelEvent {
        position: event_position,
        delta: ScrollDelta::Pixels(point(px(-20.0), px(0.0))),
        ..Default::default()
    });
    let horizontal_diagnostic = editor
        .read_with(cx, |editor, _| editor.last_scroll_diagnostic())
        .unwrap_or_else(|| panic!("horizontal diagnostic"));
    eprintln!(
        "rich scroll evidence: vertical dx={} dy={} shift={} block={:?} horizontal_max={} horizontal_current={} horizontal_requested={} axis={:?} vertical_before={} vertical_after={}; horizontal dx={} dy={} requested={} axis={:?}",
        vertical_diagnostic.delta_x,
        vertical_diagnostic.delta_y,
        vertical_diagnostic.shift,
        vertical_diagnostic.block_kind,
        vertical_diagnostic.horizontal_maximum,
        vertical_diagnostic.horizontal_current,
        vertical_diagnostic.horizontal_requested,
        vertical_diagnostic.chosen_axis,
        vertical_diagnostic.vertical_before,
        vertical_diagnostic.vertical_after,
        horizontal_diagnostic.delta_x,
        horizontal_diagnostic.delta_y,
        horizontal_diagnostic.horizontal_requested,
        horizontal_diagnostic.chosen_axis,
    );
    assert_eq!(
        horizontal_diagnostic.chosen_axis,
        RichScrollAxis::Horizontal
    );
    assert_eq!(
        horizontal_diagnostic.vertical_before,
        horizontal_diagnostic.vertical_after
    );
    assert!(horizontal_diagnostic.horizontal_requested > 0.0);
}

#[gpui::test]
fn actual_wide_table_event_keeps_vertical_and_horizontal_routes_distinct(cx: &mut TestAppContext) {
    let mut source = String::from(
        "Before\n\n| First very wide header | Second very wide header | Third very wide header | Fourth very wide header | Fifth very wide header | Sixth very wide header |\n| --- | --- | --- | --- | --- | --- |\n",
    );
    for index in 0..80 {
        source.push_str(&format!(
            "| row {index} with deliberately wide content {} | another deliberately wide cell {} | third wide cell {} | fourth wide cell {} | fifth wide cell {} | sixth wide cell {} |\n",
            "x".repeat(40),
            "y".repeat(40),
            "z".repeat(40),
            "u".repeat(40),
            "v".repeat(40),
            "w".repeat(40),
        ));
    }
    source.push_str("\nAfter\n");
    let table_offset = Utf8Offset::new(
        source
            .find("| First")
            .unwrap_or_else(|| panic!("table source offset")),
    );
    let (editor, cx) = cx.add_window_view(|window, cx| {
        let document = cx.new(|_| DocumentBuffer::from_text(&source));
        let parsed = Arc::new(
            parse_snapshot(&document.read(cx).snapshot(), &MarkdownOptions::default())
                .unwrap_or_else(|error| panic!("table scroll fixture parse: {error}")),
        );
        crate::RichEditor::new(document, parsed, umark_theme::umark_light(), window, cx)
            .unwrap_or_else(|error| panic!("table scroll fixture editor: {error}"))
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    editor.update(cx, |editor, cx| {
        assert!(editor.align_source_span_to_top(SourceSpan::empty_at(table_offset), cx));
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let position = editor.read_with(cx, |editor, _| {
        let viewport = editor
            .viewport_bounds()
            .unwrap_or_else(|| panic!("table scroll fixture viewport"));
        point(viewport.origin.x + px(100.0), viewport.origin.y + px(200.0))
    });

    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.2), px(-10.0))),
        ..Default::default()
    });
    let vertical = editor
        .read_with(cx, |editor, _| editor.last_scroll_diagnostic())
        .unwrap_or_else(|| panic!("table vertical diagnostic"));
    assert_eq!(
        vertical.block_kind,
        crate::scrolling::RichScrollTargetKind::Table
    );
    assert_eq!(vertical.chosen_axis, RichScrollAxis::Vertical);
    assert!(vertical.horizontal_maximum > 0.0);
    cx.update(|window, cx| window.draw(cx).clear(cx));

    cx.simulate_event(ScrollWheelEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(-20.0), px(0.0))),
        ..Default::default()
    });
    let horizontal = editor
        .read_with(cx, |editor, _| editor.last_scroll_diagnostic())
        .unwrap_or_else(|| panic!("table horizontal diagnostic"));
    assert_eq!(
        horizontal.block_kind,
        crate::scrolling::RichScrollTargetKind::Table
    );
    assert_eq!(horizontal.chosen_axis, RichScrollAxis::Horizontal);
    assert!(horizontal.horizontal_requested > horizontal.horizontal_current);
    assert_eq!(horizontal.vertical_before, horizontal.vertical_after);
}
