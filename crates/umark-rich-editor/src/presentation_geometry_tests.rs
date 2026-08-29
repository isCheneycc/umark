use gpui::{ShapedLine, point, px, size};
use umark_document::{DocumentBuffer, Utf8Offset};
use umark_markdown::{MarkdownOptions, parse_snapshot};

use crate::editor_state::{LaidOutRichBlock, LaidOutRichLine};
use crate::focused_syntax::focused_syntax_unit_at_source;
use crate::presentation::{
    ImagePresentationState, PresentationTextRole, RichPresentationMetrics,
    RichPresentationPrimitive, plan_structured_presentation,
};
use crate::presentation_geometry::{
    GeometryError, ResolvedCodeBlock, ResolvedGridAxis, ResolvedPresentationPrimitive,
    apply_resolved_code_line_bounds, apply_structured_layout_insets,
    resolve_structured_presentation, touched_line_range,
};
use crate::projection::RichProjection;
use crate::selection_geometry::{
    TextBoundaryIndex, caret_bounds, logical_line_slices, visual_utf16_for_point,
};
use crate::visual_text_index::{VisualRange, VisualUtf8Offset, VisualUtf16Offset};

fn fixture(source: &str) -> (crate::RichStructuredPresentationPlan, LaidOutRichBlock) {
    let document = DocumentBuffer::from_text(source);
    let parsed = match parse_snapshot(&document.snapshot(), &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("geometry fixture must parse: {error}"),
    };
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("geometry fixture must project: {error}"),
    };
    fixture_from_projection(&document, &projection)
}

fn fixture_from_projection(
    document: &DocumentBuffer,
    projection: &RichProjection,
) -> (crate::RichStructuredPresentationPlan, LaidOutRichBlock) {
    let Some(block) = projection.block(0) else {
        panic!("geometry fixture needs a projected block");
    };
    let Some(prefix) = projection.visual_index().block(0) else {
        panic!("geometry fixture needs a visual prefix");
    };
    let visual_range =
        match VisualRange::try_new(VisualUtf8Offset::new(0), block.visual_map.len_utf8()) {
            Ok(range) => range,
            Err(error) => panic!("geometry fixture range must be ordered: {error}"),
        };
    let text = match block.visual_map.text_for_utf8_range(document, visual_range) {
        Ok(text) => text,
        Err(error) => panic!("geometry fixture text must resolve: {error}"),
    };
    let slices = logical_line_slices(&text);
    let mut lines = Vec::with_capacity(slices.len());
    for (index, slice) in slices.iter().enumerate() {
        let line_text = &text[slice.content_start_utf8..slice.content_end_utf8];
        lines.push(LaidOutRichLine {
            visual_utf8_start: VisualUtf8Offset::new(
                prefix.utf8_start().get() + slice.content_start_utf8,
            ),
            visual_utf16_start: VisualUtf16Offset::new(
                prefix.utf16_start().get() + slice.content_start_utf16,
            ),
            next_visual_utf16_start: VisualUtf16Offset::new(
                prefix.utf16_start().get() + slice.next_start_utf16,
            ),
            boundaries: TextBoundaryIndex::new(line_text),
            origin: point(px(100.0), px(200.0 + index as f32 * 20.0)),
            text_inset_x: crate::selection_geometry::TEXT_INSET_X,
            text_clip_bounds: None,
            interaction_bounds: None,
            horizontal_scroll_owner: None,
            shaped: ShapedLine::default().with_len(line_text.len()),
            height: px(20.0),
        });
    }
    let block_height = lines.len().max(1) as f32 * 20.0;
    let metrics = match RichPresentationMetrics::try_new(
        320.0,
        block_height,
        20.0,
        umark_theme::umark_light()
            .typography
            .markdown
            .code_block_layout,
        umark_theme::umark_light().typography.markdown.list_indent,
    ) {
        Ok(metrics) => metrics,
        Err(error) => panic!("geometry metrics must be valid: {error}"),
    };
    let plan = match plan_structured_presentation(
        projection,
        0,
        metrics,
        |text, role| {
            let unit = match role {
                PresentationTextRole::CodeLanguageBadge => 7.0,
                PresentationTextRole::TableCell { header: true } => 9.0,
                PresentationTextRole::TableCell { header: false }
                | PresentationTextRole::RawBlock
                | PresentationTextRole::ImagePlaceholder => 8.0,
            };
            text.chars().count() as f32 * unit
        },
        |_| ImagePresentationState::NotRequested,
    ) {
        Ok(Some(plan)) => plan,
        Ok(None) => panic!("structured fixture must have presentation chrome"),
        Err(error) => panic!("structured fixture must plan: {error}"),
    };
    let mut layout = LaidOutRichBlock {
        block_index: 0,
        source_span: block.source_span,
        visual_utf8_start: prefix.utf8_start(),
        visual_utf16_start: prefix.utf16_start(),
        visual_utf16_end: prefix.utf16_end(),
        origin: point(px(100.0), px(200.0)),
        height: px(block_height),
        lines,
    };
    if let Err(error) = apply_structured_layout_insets(&plan, &mut layout) {
        panic!("structured fixture insets must resolve: {error}");
    }
    (plan, layout)
}

fn focused_code_fixture(
    source: &str,
    needle: &str,
) -> (crate::RichStructuredPresentationPlan, LaidOutRichBlock) {
    let document = DocumentBuffer::from_text(source);
    let parsed = parse_snapshot(&document.snapshot(), &MarkdownOptions::default())
        .unwrap_or_else(|error| panic!("focused geometry fixture must parse: {error}"));
    let mut projection = RichProjection::build(&document, &parsed)
        .unwrap_or_else(|error| panic!("focused geometry fixture must project: {error}"));
    let source_offset = source
        .find(needle)
        .map(Utf8Offset::new)
        .unwrap_or_else(|| panic!("focused geometry fixture needs {needle:?}"));
    let unit = focused_syntax_unit_at_source(&projection, source_offset)
        .unwrap_or_else(|error| panic!("focused geometry unit must resolve: {error}"));
    projection
        .activate_focused_syntax(&document, unit)
        .unwrap_or_else(|error| panic!("focused geometry must activate: {error}"));
    fixture_from_projection(&document, &projection)
}

fn viewport() -> gpui::Bounds<gpui::Pixels> {
    gpui::Bounds::new(point(px(100.0), px(190.0)), size(px(320.0), px(240.0)))
}

fn resolved_code(
    plan: &crate::RichStructuredPresentationPlan,
    layout: &LaidOutRichBlock,
) -> (
    crate::presentation_geometry::ResolvedStructuredPresentation,
    ResolvedCodeBlock,
) {
    let resolved = resolve_structured_presentation(plan, layout, viewport(), px(0.0))
        .unwrap_or_else(|error| panic!("code geometry must resolve: {error}"));
    let code = resolved
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            ResolvedPresentationPrimitive::CodeBlock(code) => Some(code.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("fixture must resolve fenced-code chrome"));
    (resolved, code)
}

#[test]
fn top_level_code_uses_shared_box_padding_and_input_geometry() {
    let (plan, mut layout) = fixture("```rust\nlet value = 1;\n```\n");
    let (resolved, code) = resolved_code(&plan, &layout);
    let metrics = umark_theme::umark_light()
        .typography
        .markdown
        .code_block_layout;
    assert_eq!(code.paint.bounds.x, 120.0);
    assert_eq!(code.paint.bounds.x + code.paint.bounds.width, 400.0);
    assert_eq!(code.layout, metrics);
    assert_eq!(code.corner_radius, metrics.corner_radius);

    let (first, last) = touched_line_range(&layout, code.visual_range)
        .unwrap_or_else(|error| panic!("code lines must resolve: {error}"));
    let first_line = &layout.lines[first];
    let last_line = &layout.lines[last];
    assert_eq!(
        f32::from(first_line.origin.x + first_line.text_inset_x),
        code.paint.bounds.x + metrics.padding_x
    );
    assert_eq!(
        f32::from(first_line.origin.y) - code.paint.bounds.y,
        metrics.padding_top
    );
    assert_eq!(
        code.paint.bounds.y + code.paint.bounds.height
            - f32::from(last_line.origin.y + last_line.height),
        metrics.padding_bottom
    );
    let badge = code
        .language_badge
        .as_ref()
        .unwrap_or_else(|| panic!("language-bearing code needs a badge"));
    assert_eq!(
        badge.paint.bounds.y,
        code.paint.bounds.y + metrics.badge_top
    );
    assert_eq!(
        badge.paint.bounds.x + badge.paint.bounds.width,
        code.paint.bounds.x + code.paint.bounds.width - metrics.badge_right
    );

    apply_resolved_code_line_bounds(&resolved, &mut layout)
        .unwrap_or_else(|error| panic!("code input bounds must install: {error}"));
    let line = &layout.lines[first];
    let clip = line
        .text_clip_bounds
        .unwrap_or_else(|| panic!("code text must have an inner clip"));
    assert_eq!(
        f32::from(clip.origin.x),
        code.paint.bounds.x + metrics.padding_x
    );
    assert_eq!(
        f32::from(clip.origin.x + clip.size.width) + 8.0,
        badge.paint.bounds.x
    );
    let interaction = line
        .interaction_bounds
        .unwrap_or_else(|| panic!("code must expose exact interaction bounds"));
    assert_eq!(f32::from(interaction.origin.x), code.paint.bounds.x);
    assert_eq!(f32::from(interaction.size.width), code.paint.bounds.width);

    let caret = caret_bounds(&[layout.clone()], line.visual_utf16_start)
        .unwrap_or_else(|| panic!("code caret must resolve"));
    assert_eq!(caret.origin.x, clip.origin.x);
    let mid_y = line.origin.y + line.height / 2.0;
    assert_eq!(
        visual_utf16_for_point(
            &[layout.clone()],
            point(interaction.origin.x + px(2.0), mid_y)
        ),
        Some(line.visual_utf16_start)
    );
    assert_eq!(
        visual_utf16_for_point(
            &[layout.clone()],
            point(
                interaction.origin.x + interaction.size.width - px(2.0),
                mid_y
            ),
        ),
        Some(line.content_visual_utf16_end())
    );
    assert_eq!(
        visual_utf16_for_point(&[layout], point(interaction.origin.x - px(1.0), mid_y)),
        None
    );
}

#[test]
fn no_language_code_keeps_top_and_bottom_padding() {
    let (plan, layout) = fixture("```\ncode\n```\n");
    let (_, code) = resolved_code(&plan, &layout);
    let metrics = code.layout;
    assert!(code.language_badge.is_none());
    let (first, last) = touched_line_range(&layout, code.visual_range)
        .unwrap_or_else(|error| panic!("plain code lines must resolve: {error}"));
    assert_eq!(
        f32::from(layout.lines[first].origin.y) - code.paint.bounds.y,
        metrics.padding_top
    );
    assert_eq!(
        code.paint.bounds.y + code.paint.bounds.height
            - f32::from(layout.lines[last].origin.y + layout.lines[last].height),
        metrics.padding_bottom
    );
}

#[test]
fn focused_fence_rows_replace_resting_chrome_without_reflow() {
    for (source, needle, has_language) in [
        ("```rust\nlet value = 1;\n```\n", "value", true),
        ("```\nfirst\nsecond\n```\n", "second", false),
    ] {
        let (resting_plan, resting_layout) = fixture(source);
        let (focused_plan, focused_layout) = focused_code_fixture(source, needle);
        let (_, resting_code) = resolved_code(&resting_plan, &resting_layout);
        let (_, focused_code) = resolved_code(&focused_plan, &focused_layout);

        assert_eq!(resting_layout.height, focused_layout.height);
        assert_eq!(resting_code.paint.bounds.y, focused_code.paint.bounds.y);
        assert_eq!(
            resting_code.paint.bounds.height,
            focused_code.paint.bounds.height
        );
        assert_eq!(resting_code.language_badge.is_some(), has_language);
        assert!(focused_code.language_badge.is_none());
    }
}

#[test]
fn semantic_parent_indent_keeps_nested_code_bounded() {
    let (mut plan, mut layout) = fixture("```rust\ncode\n```\n");
    let parent_indent = umark_theme::umark_light().typography.markdown.list_indent;
    let planned_code = plan
        .primitives
        .iter_mut()
        .find_map(|primitive| match primitive {
            RichPresentationPrimitive::CodeBlock(code) => Some(code),
            _ => None,
        })
        .unwrap_or_else(|| panic!("fixture must retain code geometry"));
    planned_code.parent_indent_x = parent_indent;
    let (first, last) = touched_line_range(&layout, planned_code.visual_range)
        .unwrap_or_else(|error| panic!("nested code lines must resolve: {error}"));
    for line in &mut layout.lines[first..=last] {
        line.text_inset_x += px(parent_indent);
    }
    let (_, code) = resolved_code(&plan, &layout);
    let theme = umark_theme::umark_light();
    let expected_left = 100.0
        + theme.typography.markdown.code_block_layout.outer_margin_x
        + theme.typography.markdown.list_indent;
    assert_eq!(code.paint.bounds.x, expected_left);
    assert_eq!(code.paint.bounds.x + code.paint.bounds.width, 400.0);
    assert!(code.paint.bounds.x > 120.0);
    assert!(code.paint.bounds.width > code.layout.padding_x * 2.0);
}

#[test]
fn code_chrome_uses_only_its_visual_range_and_resolves_badge() {
    let (plan, mut layout) = fixture("```rust\nlet value = 1;\n```\n");
    let extra_start = layout
        .lines
        .last()
        .map(|line| line.visual_utf8_start.get() + line.boundaries.len_utf8())
        .unwrap_or_else(|| panic!("code fixture must contain a shaped line"));
    let extra_utf16 = layout.visual_utf16_end.get();
    layout.lines.push(LaidOutRichLine {
        visual_utf8_start: VisualUtf8Offset::new(extra_start),
        visual_utf16_start: VisualUtf16Offset::new(extra_utf16),
        next_visual_utf16_start: VisualUtf16Offset::new(extra_utf16 + 4),
        boundaries: TextBoundaryIndex::new("tail"),
        origin: point(px(100.0), px(200.0 + f32::from(layout.height))),
        text_inset_x: crate::selection_geometry::TEXT_INSET_X,
        text_clip_bounds: None,
        interaction_bounds: None,
        horizontal_scroll_owner: None,
        shaped: ShapedLine::default().with_len(4),
        height: px(20.0),
    });
    layout.height += px(20.0);
    let resolved = match resolve_structured_presentation(&plan, &layout, viewport(), px(0.0)) {
        Ok(resolved) => resolved,
        Err(error) => panic!("nested code geometry must resolve: {error}"),
    };
    let code = resolved
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            ResolvedPresentationPrimitive::CodeBlock(code) => Some(code),
            _ => None,
        });
    let Some(code) = code else {
        panic!("nested fenced code must retain code chrome");
    };
    assert_eq!(code.paint.bounds.y, f32::from(layout.origin.y));
    assert!(code.paint.bounds.height < f32::from(layout.height));
    let Some(badge) = code.language_badge.as_ref() else {
        panic!("language-bearing code block must retain its badge");
    };
    assert!(badge.paint.bounds.y >= code.paint.bounds.y);
    assert!(
        badge.paint.bounds.y + badge.paint.bounds.height
            <= code.paint.bounds.y + code.paint.bounds.height
    );
    assert_eq!(
        badge.paint.bounds.y,
        code.paint.bounds.y + code.layout.badge_top
    );
    assert_eq!(code.paint.viewport_clip, resolved.viewport_clip);
}

#[test]
fn inline_image_geometry_does_not_cover_trailing_text() {
    let (plan, layout) = fixture("before ![alt](images/pic.png) after\n");
    let resolved = match resolve_structured_presentation(&plan, &layout, viewport(), px(0.0)) {
        Ok(resolved) => resolved,
        Err(error) => panic!("inline image geometry must resolve: {error}"),
    };
    let image = resolved
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            ResolvedPresentationPrimitive::Image(image) => Some(image),
            _ => None,
        });
    let Some(image) = image else {
        panic!("inline image fixture must retain its semantic image");
    };
    let line = &layout.lines[0];
    let planned_image_end = plan
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            RichPresentationPrimitive::Image(image) => Some(image.visual_range.end().get()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("inline image plan must retain its visual range"));
    assert!(planned_image_end < line.boundaries.len_utf8());
    assert!(image.paint.bounds.width < viewport().size.width.into());
    assert!(
        image.paint.bounds.x + image.paint.bounds.width
            < f32::from(viewport().origin.x + viewport().size.width)
    );
    assert_eq!(image.paint.bounds.height, f32::from(line.height));
}

#[test]
fn table_scrolls_beneath_stable_clip_and_resolves_grid_and_alignment() {
    let (plan, layout) = fixture("| Name | Count |\n| :--- | ---: |\n| alpha | 42 |\n");
    let resolved = match resolve_structured_presentation(&plan, &layout, viewport(), px(48.0)) {
        Ok(resolved) => resolved,
        Err(error) => panic!("table geometry must resolve: {error}"),
    };
    let table = resolved
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            ResolvedPresentationPrimitive::Table(table) => Some(table),
            _ => None,
        });
    let Some(table) = table else {
        panic!("native table must resolve");
    };
    assert_eq!(table.paint.bounds.x, 52.0);
    assert_eq!(
        table.paint.visible_bounds.map(|bounds| bounds.x),
        Some(100.0)
    );
    assert_eq!(table.cells.len(), 4);
    assert!(table.cells.iter().any(|cell| {
        cell.alignment == umark_render_model::TableAlignment::Right && cell.text_align_width > 0.0
    }));
    assert!(
        table
            .grid_lines
            .iter()
            .any(|line| line.axis == ResolvedGridAxis::Vertical)
    );
    assert!(
        table
            .grid_lines
            .iter()
            .any(|line| line.axis == ResolvedGridAxis::Horizontal)
    );
}

#[test]
fn quote_rules_resolve_each_semantic_level_without_losing_clip() {
    let (plan, layout) = fixture("> > first\n> > second\n");
    assert_eq!(layout.height, px(80.0));
    assert_eq!(
        layout.lines[0].text_inset_x,
        crate::selection_geometry::TEXT_INSET_X + px(16.0)
    );
    let resolved = match resolve_structured_presentation(&plan, &layout, viewport(), px(0.0)) {
        Ok(resolved) => resolved,
        Err(error) => panic!("quote geometry must resolve: {error}"),
    };
    let bars = resolved
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            ResolvedPresentationPrimitive::QuoteBar(bar) => Some(bar),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(bars.len(), 2);
    assert!(bars.iter().all(|bar| bar.paint.visible_bounds.is_some()));
    assert_ne!(bars[0].paint.bounds.x, bars[1].paint.bounds.x);
    let outer = bars
        .iter()
        .find(|bar| bar.container_paint.is_some())
        .unwrap_or_else(|| panic!("outer quote must resolve one shared rounded container"));
    let container = outer
        .container_paint
        .unwrap_or_else(|| panic!("outer quote container geometry must exist"));
    assert_eq!(container.bounds.x, 108.0);
    assert_eq!(container.bounds.width, 304.0);
    assert_eq!(container.bounds.height, 60.0);
    assert_eq!(
        outer.container_background,
        crate::RichPaletteToken::QuoteBackground
    );
    assert_eq!(outer.container_border, crate::RichPaletteToken::QuoteBorder);
    assert_eq!(outer.container_corner_radius, 8.0);
    assert_eq!(outer.container_border_width, 1.0);
}

#[test]
fn task_image_raw_and_thematic_primitives_are_bounded() {
    for source in [
        "- [x] done\n",
        "![alt](images/pic.png)\n",
        "<div>raw</div>\n",
        "---\n",
    ] {
        let (plan, layout) = fixture(source);
        let resolved = match resolve_structured_presentation(&plan, &layout, viewport(), px(0.0)) {
            Ok(resolved) => resolved,
            Err(error) => panic!("atomic/card geometry must resolve for {source:?}: {error}"),
        };
        assert!(!resolved.primitives.is_empty());
        assert!(resolved.primitives.iter().all(|primitive| match primitive {
            ResolvedPresentationPrimitive::TaskControl(value) => {
                value.paint.bounds.width > 0.0 && value.paint.bounds.height > 0.0
            }
            ResolvedPresentationPrimitive::Image(value) => {
                value.paint.bounds.width > 0.0 && value.paint.bounds.height > 0.0
            }
            ResolvedPresentationPrimitive::RawCard(value) => {
                value.paint.bounds.width > 0.0 && value.paint.bounds.height > 0.0
            }
            ResolvedPresentationPrimitive::ThematicBreak(value) => {
                value.paint.bounds.width > 0.0 && value.paint.bounds.height > 0.0
            }
            ResolvedPresentationPrimitive::ListBullet(value) => {
                value.paint.bounds.width > 0.0 && value.paint.bounds.height > 0.0
            }
            ResolvedPresentationPrimitive::QuoteBar(_)
            | ResolvedPresentationPrimitive::CodeBlock(_)
            | ResolvedPresentationPrimitive::Table(_) => true,
        }));
    }
}

#[test]
fn invalid_scroll_plan_identity_and_visual_range_fail_closed() {
    let (mut plan, layout) = fixture("```rust\ncode\n```\n");
    assert!(matches!(
        resolve_structured_presentation(&plan, &layout, viewport(), px(f32::NAN)),
        Err(GeometryError::InvalidHorizontalScroll)
    ));

    plan.block_index = 1;
    assert!(matches!(
        resolve_structured_presentation(&plan, &layout, viewport(), px(0.0)),
        Err(GeometryError::PlanLayoutMismatch)
    ));
    plan.block_index = 0;
    let Some(RichPresentationPrimitive::CodeBlock(code)) = plan
        .primitives
        .iter_mut()
        .find(|primitive| matches!(primitive, RichPresentationPrimitive::CodeBlock(_)))
    else {
        panic!("code fixture needs code primitive");
    };
    code.visual_range =
        match VisualRange::try_new(VisualUtf8Offset::new(0), VisualUtf8Offset::new(usize::MAX)) {
            Ok(range) => range,
            Err(error) => panic!("large visual range remains ordered: {error}"),
        };
    assert!(matches!(
        resolve_structured_presentation(&plan, &layout, viewport(), px(0.0)),
        Err(GeometryError::CoordinateOverflow | GeometryError::VisualRangeOutsideLayout { .. })
    ));
}
