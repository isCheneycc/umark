use umark_document::{DocumentBuffer, SourceSpan};
use umark_markdown::{MarkdownOptions, parse_snapshot};

use crate::presentation::{
    ImagePresentationResult, ImagePresentationState, ImageResourceGeneration, LoadedImageMetadata,
    MAX_TABLE_COLUMN_WIDTH, PresentationError, PresentationTextRole, RichPaletteToken,
    RichPresentationMetrics, RichPresentationPrimitive, plan_structured_presentation,
};
use crate::projection::RichProjection;

fn must_project(document: &DocumentBuffer) -> RichProjection {
    let parsed = match parse_snapshot(&document.snapshot(), &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("presentation fixture must parse: {error}"),
    };
    match RichProjection::build(document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("presentation fixture must project: {error}"),
    }
}

fn metrics() -> RichPresentationMetrics {
    match RichPresentationMetrics::try_new(
        320.0,
        48.0,
        20.0,
        umark_theme::umark_light()
            .typography
            .markdown
            .code_block_layout,
        umark_theme::umark_light().typography.markdown.list_indent,
    ) {
        Ok(metrics) => metrics,
        Err(error) => panic!("fixture metrics must be valid: {error}"),
    }
}

fn measure(text: &str, role: PresentationTextRole) -> f32 {
    let unit = match role {
        PresentationTextRole::CodeLanguageBadge => 7.0,
        PresentationTextRole::TableCell { header: true } => 9.0,
        PresentationTextRole::TableCell { header: false }
        | PresentationTextRole::RawBlock
        | PresentationTextRole::ImagePlaceholder => 8.0,
    };
    text.chars().count() as f32 * unit
}

#[test]
fn nested_quotes_plan_exact_bounded_palette_rules() {
    let document = DocumentBuffer::from_text("> > first\n> > second");
    let projection = must_project(&document);
    let plan = match plan_structured_presentation(&projection, 0, metrics(), measure, |_| {
        ImagePresentationState::NotRequested
    }) {
        Ok(Some(plan)) => plan,
        Ok(None) => panic!("quote must produce presentation chrome"),
        Err(error) => panic!("quote plan must succeed: {error}"),
    };
    let bars = plan
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            RichPresentationPrimitive::QuoteBar(bar) => Some(bar),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(bars.len(), 2);
    assert!(bars.iter().any(|bar| bar.nesting_level == 1));
    assert_eq!(bars.iter().filter(|bar| bar.draws_container).count(), 1);
    let outer = bars
        .iter()
        .find(|bar| bar.draws_container)
        .unwrap_or_else(|| panic!("the outer quote must own the shared container"));
    assert_eq!(outer.nesting_level, 0);
    assert_eq!(
        outer.container_background,
        RichPaletteToken::QuoteBackground
    );
    assert_eq!(outer.container_corner_radius.get(), 8.0);
    assert_eq!(outer.container_padding_y.get(), 10.0);
    assert!(bars.iter().all(|bar| {
        bar.color == RichPaletteToken::QuoteBar
            && bar.width.get() == 4.0
            && bar.corner_radius.get() == 2.0
            && projection.blocks()[0]
                .source_span
                .contains(bar.source_span.start())
            && bar.width.get() > 0.0
    }));
}

#[test]
fn fenced_code_plan_has_theme_chrome_and_bounded_language_badge() {
    let document = DocumentBuffer::from_text("```rust extra\nfn main() {}\n```\n");
    let projection = must_project(&document);
    let plan = match plan_structured_presentation(&projection, 0, metrics(), measure, |_| {
        ImagePresentationState::NotRequested
    }) {
        Ok(Some(plan)) => plan,
        Ok(None) => panic!("fenced code must produce presentation chrome"),
        Err(error) => panic!("code plan must succeed: {error}"),
    };
    let code = plan
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            RichPresentationPrimitive::CodeBlock(code) => Some(code),
            _ => None,
        });
    let Some(code) = code else {
        panic!("code chrome must exist");
    };
    assert_eq!(code.background, RichPaletteToken::CodeBackground);
    assert_eq!(code.border, RichPaletteToken::CodeBorder);
    assert_eq!(code.source_span, projection.blocks()[0].source_span);
    assert_eq!(
        code.visual_range,
        projection
            .semantic_regions(0)
            .and_then(|regions| regions.iter().find_map(|region| {
                matches!(region.kind, crate::RichSemanticRegionKind::FencedCode(_))
                    .then_some(region.visual_range)
            }))
            .unwrap_or_else(|| panic!("code semantic region must exist"))
    );
    let Some(badge) = &code.language_badge else {
        panic!("language badge must exist");
    };
    assert_eq!(badge.label.as_str(), "rust");
    assert!(badge.bounds.width < metrics().viewport_width);
}

#[test]
fn table_plan_is_rectangular_aligned_and_horizontally_bounded() {
    let document = DocumentBuffer::from_text(
        "| Name | Very long value |\n| :--- | ---: |\n| 中文 | 42 |\n| emoji | 😀 |",
    );
    let projection = must_project(&document);
    let plan = match plan_structured_presentation(
        &projection,
        0,
        metrics(),
        |text, role| {
            if text == "Very long value" {
                MAX_TABLE_COLUMN_WIDTH * 4.0
            } else {
                measure(text, role)
            }
        },
        |_| ImagePresentationState::NotRequested,
    ) {
        Ok(Some(plan)) => plan,
        Ok(None) => panic!("table must produce a native plan"),
        Err(error) => panic!("table plan must succeed: {error}"),
    };
    let table = plan
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            RichPresentationPrimitive::Table(table) => Some(table),
            _ => None,
        });
    let Some(table) = table else {
        panic!("table primitive must exist");
    };
    assert_eq!(table.column_widths.len(), 2);
    assert_eq!(table.column_widths[1], MAX_TABLE_COLUMN_WIDTH);
    assert_eq!(table.cells.len(), 6);
    assert_eq!(
        table.cells[0].background,
        Some(RichPaletteToken::TableHeaderBackground)
    );
    assert_eq!(
        table.cells[1].alignment,
        umark_render_model::TableAlignment::Right
    );
    assert_eq!(table.grid, RichPaletteToken::TableBorder);
    assert_eq!(
        plan.horizontal_extent,
        table.bounds.width.max(metrics().viewport_width)
    );
    for (index, cell) in table.cells.iter().enumerate() {
        assert_eq!(cell.row, index / 2);
        assert_eq!(cell.column, index % 2);
        assert!(cell.bounds.width <= MAX_TABLE_COLUMN_WIDTH);
        assert!(
            projection.blocks()[0]
                .source_span
                .contains(cell.source_span.start())
        );
    }
}

#[test]
fn thematic_raw_and_task_plans_are_inert_and_tokenized() {
    for (source, expected) in [
        ("---\n", RichPaletteToken::ThematicBreak),
        ("<div>raw</div>\n", RichPaletteToken::RawBackground),
        ("- [x] done", RichPaletteToken::TaskChecked),
    ] {
        let document = DocumentBuffer::from_text(source);
        let projection = must_project(&document);
        let plan = match plan_structured_presentation(&projection, 0, metrics(), measure, |_| {
            ImagePresentationState::NotRequested
        }) {
            Ok(Some(plan)) => plan,
            Ok(None) => panic!("structured fixture must produce a plan: {source:?}"),
            Err(error) => panic!("structured fixture must plan: {error}"),
        };
        let has_expected = plan.primitives.iter().any(|primitive| match primitive {
            RichPresentationPrimitive::ThematicBreak(value) => value.color == expected,
            RichPresentationPrimitive::RawCard(value) => value.background == expected,
            RichPresentationPrimitive::TaskControl(value) => value.color == expected,
            RichPresentationPrimitive::QuoteBar(_)
            | RichPresentationPrimitive::CodeBlock(_)
            | RichPresentationPrimitive::Table(_)
            | RichPresentationPrimitive::Image(_)
            | RichPresentationPrimitive::ListBullet(_) => false,
        });
        assert!(has_expected, "missing {expected:?} for {source:?}");
    }
}

#[test]
fn image_plan_has_exact_request_identity_and_stale_result_rejection() {
    let document = DocumentBuffer::from_text("before ![替代](images/pic.png) after");
    let projection = must_project(&document);
    let generation = ImageResourceGeneration::new(7);
    let plan = match plan_structured_presentation(&projection, 0, metrics(), measure, |_| {
        ImagePresentationState::Loading { generation }
    }) {
        Ok(Some(plan)) => plan,
        Ok(None) => panic!("image must produce a placeholder plan"),
        Err(error) => panic!("image plan must succeed: {error}"),
    };
    let image = plan
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            RichPresentationPrimitive::Image(image) => Some(image),
            _ => None,
        });
    let Some(image) = image else {
        panic!("image placeholder must exist");
    };
    assert_eq!(plan.presentation_height, metrics().block_height);
    assert_eq!(image.request.revision, projection.revision());
    assert_eq!(
        image.request.descriptor.destination.as_str(),
        "images/pic.png"
    );
    assert_eq!(image.state, ImagePresentationState::Loading { generation });
    let loaded = match LoadedImageMetadata::try_new(generation, 640, 480) {
        Ok(metadata) => metadata,
        Err(error) => panic!("loaded dimensions must be accepted: {error}"),
    };
    let result = ImagePresentationResult {
        request: image.request.clone(),
        state: ImagePresentationState::Loaded(loaded),
    };
    assert!(result.applies_to(&projection, 0));
    let mut stale = result.clone();
    stale.request.source_span = SourceSpan::empty_at(stale.request.source_span.start());
    assert!(!stale.applies_to(&projection, 0));
}

#[test]
fn standalone_image_reserves_placeholder_height() {
    let document = DocumentBuffer::from_text("![alt](images/pic.png)");
    let projection = must_project(&document);
    let plan = match plan_structured_presentation(&projection, 0, metrics(), measure, |_| {
        ImagePresentationState::NotRequested
    }) {
        Ok(Some(plan)) => plan,
        Ok(None) => panic!("standalone image must produce a placeholder plan"),
        Err(error) => panic!("standalone image plan must succeed: {error}"),
    };
    assert!(plan.presentation_height >= 96.0);
}

#[test]
fn planner_rejects_invalid_metrics_measurements_and_image_dimensions() {
    assert!(matches!(
        RichPresentationMetrics::try_new(
            f32::NAN,
            1.0,
            1.0,
            umark_theme::umark_light()
                .typography
                .markdown
                .code_block_layout,
            umark_theme::umark_light().typography.markdown.list_indent,
        ),
        Err(PresentationError::InvalidMetrics)
    ));
    let document = DocumentBuffer::from_text("| a |\n| --- |\n| b |");
    let projection = must_project(&document);
    assert!(matches!(
        plan_structured_presentation(
            &projection,
            0,
            metrics(),
            |_, _| f32::INFINITY,
            |_| ImagePresentationState::NotRequested,
        ),
        Err(PresentationError::InvalidTextMeasurement)
    ));
    assert!(matches!(
        LoadedImageMetadata::try_new(ImageResourceGeneration::new(0), 0, 10),
        Err(PresentationError::InvalidImageDimensions)
    ));
}

#[test]
fn palette_tokens_resolve_only_through_rich_palette() {
    let palette = crate::theme::RichPalette::new(&umark_theme::umark_light());
    assert_eq!(
        palette.resolve(RichPaletteToken::TableHeaderBackground),
        palette.table_header_background
    );
    assert_eq!(
        palette.resolve(RichPaletteToken::CodeBackground),
        palette.code_block_background
    );
    assert_eq!(
        palette.resolve(RichPaletteToken::ImagePlaceholder),
        palette.image_placeholder
    );
}
