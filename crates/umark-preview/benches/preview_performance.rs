use std::fmt::Debug;
use std::hint::black_box;
use std::time::Duration;

use criterion::{BatchSize, Criterion, SamplingMode, criterion_group, criterion_main};
use umark_document::DocumentBuffer;
use umark_markdown::{MarkdownOptions, ParsedDocument, parse_snapshot};
use umark_preview::block_renderer::present_block;
use umark_preview::{
    PreviewBlockEstimate, PreviewBlockMeasurement, PreviewLayoutPlanner, PreviewViewport,
};
use umark_test_support::performance::{
    MIB, giant_paragraph, giant_table, giant_unclosed_code, heading_heavy, normal_markdown,
};

fn must<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("benchmark setup failed: {error:?}"),
    }
}

fn parse(text: &str) -> ParsedDocument {
    let document = DocumentBuffer::from_text(text);
    must(parse_snapshot(
        &must(document.committed_snapshot()),
        &MarkdownOptions::default(),
    ))
}

fn estimates(parsed: &ParsedDocument) -> Vec<PreviewBlockEstimate> {
    parsed
        .render_document
        .blocks
        .iter()
        .map(|block| PreviewBlockEstimate::new(block.id, 28.0))
        .collect()
}

fn performance_criterion() -> Criterion {
    Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2))
        .without_plots()
}

fn preview_performance(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("preview");
    group.sampling_mode(SamplingMode::Flat);
    let ten_mib = normal_markdown(10 * MIB);
    let parsed_ten = parse(&ten_mib);
    let ten_estimates = estimates(&parsed_ten);
    let planner = PreviewLayoutPlanner::new(ten_estimates.clone(), 720.0);
    let checked_visible = planner.visible_range(PreviewViewport::new(
        720.0,
        760.0,
        planner.total_height() / 2.0,
    ));
    assert!(!checked_visible.blocks.is_empty());
    assert!(checked_visible.blocks.end <= ten_estimates.len());

    group.bench_function("preview_visible_blocks_10mb", |bencher| {
        bencher.iter(|| {
            black_box(planner.visible_range(PreviewViewport::new(
                720.0,
                760.0,
                black_box(planner.total_height() / 2.0),
            )))
        })
    });
    group.bench_function("preview_measurement_cache", |bencher| {
        bencher.iter_batched(
            || planner.clone(),
            |mut planner| {
                let scroll = planner.total_height() / 2.0;
                for (index, estimate) in ten_estimates.iter().take(4_096).enumerate() {
                    black_box(planner.record_measurement(
                        PreviewBlockMeasurement::new(
                            estimate.node_id,
                            720.0,
                            30.0 + (index % 11) as f32,
                        ),
                        scroll,
                    ));
                }
                black_box(planner.layout_cache().len())
            },
            BatchSize::LargeInput,
        )
    });

    let headings = parse(&heading_heavy(50_000));
    let heading_planner = PreviewLayoutPlanner::new(estimates(&headings), 720.0);
    let heading_id = headings.render_document.blocks[headings.render_document.blocks.len() / 2].id;
    group.bench_function("preview_reveal_heading_heavy", |bencher| {
        bencher.iter(|| black_box(heading_planner.offset_of(black_box(heading_id))))
    });

    let paragraph = parse(&giant_paragraph(10 * MIB));
    group.bench_function("preview_giant_paragraph_fallback", |bencher| {
        bencher.iter(|| black_box(present_block(&paragraph.render_document.blocks[0])))
    });
    let code = parse(&giant_unclosed_code(2 * MIB, 20_000));
    group.bench_function("preview_giant_code_fallback", |bencher| {
        bencher.iter(|| black_box(present_block(&code.render_document.blocks[0])))
    });
    let table = parse(&giant_table(20_000));
    group.bench_function("preview_giant_table_fallback", |bencher| {
        bencher.iter(|| black_box(present_block(&table.render_document.blocks[0])))
    });
    group.bench_function("preview_table_layout_planner", |bencher| {
        bencher.iter(|| {
            let presentation = present_block(&table.render_document.blocks[0]);
            black_box(presentation)
        })
    });
    group.bench_function("preview_theme_invalidation", |bencher| {
        bencher.iter_batched(
            || planner.clone(),
            |mut planner| {
                planner.invalidate_theme(black_box(ten_estimates.clone()));
                black_box(planner.total_height())
            },
            BatchSize::LargeInput,
        )
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = performance_criterion();
    targets = preview_performance
}
criterion_main!(benches);
