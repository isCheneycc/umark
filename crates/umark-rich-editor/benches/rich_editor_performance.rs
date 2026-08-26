use std::fmt::Debug;
use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, SamplingMode, criterion_group, criterion_main};
use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, LineEnding, Selection, SourceSpan,
    TextAnchor, TextEdit, Utf8Offset,
};
use umark_markdown::{MarkdownOptions, ParsedDocument, parse_snapshot};
use umark_rich_editor::formatting::{FormattingCommand, FormattingPlanner};
use umark_rich_editor::input_rules::heading_trigger;
use umark_rich_editor::list::{ListEnterRequest, plan_list_enter};
use umark_rich_editor::projection::RichProjection;
use umark_rich_editor::reconciliation::reconcile_projection;
use umark_rich_editor::virtualization::{BlockViewportIndex, DEFAULT_BLOCK_HEIGHT};
use umark_rich_editor::{VisualUtf8Offset, VisualUtf16Offset};
use umark_test_support::performance::{
    MIB, giant_paragraph, giant_table, giant_unclosed_code, normal_markdown,
};

fn must<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("benchmark setup failed: {error:?}"),
    }
}

fn must_some<T>(value: Option<T>, context: &str) -> T {
    match value {
        Some(value) => value,
        None => panic!("benchmark setup failed: {context}"),
    }
}

fn parse(document: &DocumentBuffer) -> ParsedDocument {
    must(parse_snapshot(
        &must(document.committed_snapshot()),
        &MarkdownOptions::default(),
    ))
}

fn project(document: &DocumentBuffer, parsed: &ParsedDocument) -> RichProjection {
    must(RichProjection::build(document, parsed))
}

fn span(start: usize, end: usize) -> SourceSpan {
    must(SourceSpan::try_new(
        Utf8Offset::new(start),
        Utf8Offset::new(end),
    ))
}

fn selected(start: usize, end: usize) -> Selection {
    Selection::new(
        TextAnchor::before(Utf8Offset::new(start)),
        TextAnchor::after(Utf8Offset::new(end)),
    )
}

fn boundary_at_or_before(text: &str, offset: usize) -> usize {
    let mut boundary = offset.min(text.len());
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    boundary
}

fn performance_criterion() -> Criterion {
    Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2))
        .without_plots()
}

fn rich_editor_performance(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("rich");
    group.sampling_mode(SamplingMode::Flat);
    let one_mib = normal_markdown(MIB);
    let ten_mib = normal_markdown(10 * MIB);
    let one_document = DocumentBuffer::from_text(&one_mib);
    let ten_document = DocumentBuffer::from_text(&ten_mib);
    let one_parsed = parse(&one_document);
    let ten_parsed = parse(&ten_document);
    let ten_projection = project(&ten_document, &ten_parsed);
    assert_eq!(ten_projection.revision(), ten_document.revision());
    assert!(!ten_projection.blocks().is_empty());

    group.bench_function("rich_projection_build_1mb", |bencher| {
        bencher.iter(|| black_box(must(RichProjection::build(&one_document, &one_parsed))))
    });
    group.bench_function("rich_projection_build_10mb", |bencher| {
        bencher.iter(|| black_box(must(RichProjection::build(&ten_document, &ten_parsed))))
    });
    let mut same_structure_document = DocumentBuffer::from_text(&ten_mib);
    let same_structure_before = parse(&same_structure_document);
    let same_structure_projection = project(&same_structure_document, &same_structure_before);
    let same_structure_offset = must_some(
        ten_mib.find("ordinary paragraphs"),
        "normal fixture omitted the paragraph edit target",
    );
    let transaction = must(EditTransaction::try_new(
        [TextEdit::new(
            SourceSpan::empty_at(Utf8Offset::new(same_structure_offset)),
            "x",
        )],
        selected(same_structure_offset, same_structure_offset),
        selected(
            same_structure_offset.saturating_add(1),
            same_structure_offset.saturating_add(1),
        ),
        EditKind::Rich,
        same_structure_document.revision(),
    ));
    must(same_structure_document.apply_transaction(transaction));
    let same_structure_after = parse(&same_structure_document);
    let same_structure_check = must(reconcile_projection(
        &same_structure_projection,
        &same_structure_document,
        &same_structure_after,
        selected(
            same_structure_offset.saturating_add(1),
            same_structure_offset.saturating_add(1),
        ),
        None,
    ));
    assert_eq!(
        same_structure_check.projection.revision(),
        same_structure_document.revision()
    );
    group.bench_function("rich_reconcile_same_structure", |bencher| {
        bencher.iter(|| {
            black_box(must(reconcile_projection(
                &same_structure_projection,
                &same_structure_document,
                &same_structure_after,
                selected(
                    same_structure_offset.saturating_add(1),
                    same_structure_offset.saturating_add(1),
                ),
                None,
            )))
        })
    });

    let mut changed_document = DocumentBuffer::from_text("one\n\ntwo\n");
    let old_parsed = parse(&changed_document);
    let old_projection = project(&changed_document, &old_parsed);
    let insertion = "# new\n\n";
    let transaction = must(EditTransaction::try_new(
        [TextEdit::new(
            SourceSpan::empty_at(Utf8Offset::new(0)),
            insertion,
        )],
        selected(0, 0),
        selected(insertion.len(), insertion.len()),
        EditKind::Rich,
        changed_document.revision(),
    ));
    must(changed_document.apply_transaction(transaction));
    let changed_parsed = parse(&changed_document);
    group.bench_function("rich_reconcile_structure_change", |bencher| {
        bencher.iter(|| {
            black_box(must(reconcile_projection(
                &old_projection,
                &changed_document,
                &changed_parsed,
                selected(insertion.len(), insertion.len()),
                None,
            )))
        })
    });

    let viewport = must(BlockViewportIndex::with_estimate(
        ten_projection.blocks().len(),
        DEFAULT_BLOCK_HEIGHT,
    ));
    group.bench_function("rich_visible_block_plan_10mb", |bencher| {
        bencher.iter(|| {
            black_box(viewport.plan(black_box(viewport.total_height() / 2.0), 760.0, None))
        })
    });
    let middle = boundary_at_or_before(&ten_mib, ten_mib.len() / 2);
    group.bench_function("rich_source_visual_mapping", |bencher| {
        bencher.iter(|| {
            black_box(must(ten_projection.source_anchor_to_visual_utf8(
                &ten_document,
                TextAnchor::after(Utf8Offset::new(middle)),
            )))
        })
    });
    let visual_middle =
        must(ten_projection.source_anchor_to_visual_utf16(
            &ten_document,
            TextAnchor::after(Utf8Offset::new(middle)),
        ));
    group.bench_function("rich_visual_utf16_mapping", |bencher| {
        bencher.iter(|| {
            black_box(must(ten_projection.visual_utf16_to_source_anchor(
                &ten_document,
                black_box(VisualUtf16Offset::new(visual_middle.get())),
                AnchorBias::After,
            )))
        })
    });

    group.bench_function("rich_heading_input_rule", |bencher| {
        bencher.iter(|| black_box(heading_trigger(black_box("###### "))))
    });
    let format_document = DocumentBuffer::from_text("paragraph text");
    let format_snapshot = must(format_document.committed_snapshot());
    let format_parsed = parse(&format_document);
    group.bench_function("rich_inline_format_plan", |bencher| {
        bencher.iter(|| {
            black_box(FormattingPlanner::plan(
                &format_snapshot,
                &format_parsed,
                selected(0, 9),
                FormattingCommand::ToggleBold,
            ))
        })
    });
    group.bench_function("rich_list_enter_plan", |bencher| {
        let request = ListEnterRequest {
            prefix_span: span(0, 2),
            prefix_source: "- ",
            indent_source: "",
            marker_source: "-",
            content_span: span(2, 6),
            content_source: "item",
            caret: Utf8Offset::new(6),
            line_ending: LineEnding::Lf,
            task: false,
            depth: 0,
            outdent_span: None,
            outdent_source: None,
        };
        bencher.iter(|| black_box(plan_list_enter(black_box(request))))
    });

    let giant_paragraph_document = DocumentBuffer::from_text(&giant_paragraph(10 * MIB));
    let giant_paragraph_parsed = parse(&giant_paragraph_document);
    group.bench_function("rich_giant_paragraph_fallback", |bencher| {
        bencher.iter(|| {
            black_box(must(RichProjection::build(
                &giant_paragraph_document,
                &giant_paragraph_parsed,
            )))
        })
    });
    let giant_code_document = DocumentBuffer::from_text(&giant_unclosed_code(2 * MIB, 20_000));
    let giant_code_parsed = parse(&giant_code_document);
    group.bench_function("rich_giant_code_fallback", |bencher| {
        bencher.iter(|| {
            black_box(must(RichProjection::build(
                &giant_code_document,
                &giant_code_parsed,
            )))
        })
    });
    let giant_table_document = DocumentBuffer::from_text(&giant_table(20_000));
    let giant_table_parsed = parse(&giant_table_document);
    group.bench_function("rich_giant_table_fallback", |bencher| {
        bencher.iter(|| {
            black_box(must(RichProjection::build(
                &giant_table_document,
                &giant_table_parsed,
            )))
        })
    });

    black_box(VisualUtf8Offset::new(0));
    group.finish();
}

criterion_group! {
    name = benches;
    config = performance_criterion();
    targets = rich_editor_performance
}
criterion_main!(benches);
