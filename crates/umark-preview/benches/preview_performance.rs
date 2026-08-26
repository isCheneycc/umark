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

const VISIBLE_RANGE_BATCH_SIZE: usize = 1_024;
const VIEWPORT_ANCHORS: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const VIEWPORT_HEIGHTS: [f32; 5] = [240.0, 480.0, 760.0, 1_024.0, 1_440.0];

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

fn visible_range_queries(total_height: f32) -> Vec<PreviewViewport> {
    (0..VISIBLE_RANGE_BATCH_SIZE)
        .map(|index| {
            let anchor = VIEWPORT_ANCHORS[index % VIEWPORT_ANCHORS.len()];
            let height =
                VIEWPORT_HEIGHTS[(index / VIEWPORT_ANCHORS.len()) % VIEWPORT_HEIGHTS.len()];
            let offset_step = (index / (VIEWPORT_ANCHORS.len() * VIEWPORT_HEIGHTS.len())) % 41;
            let offset = (offset_step as f32 - 20.0) * 13.0;
            PreviewViewport::new(720.0, height, total_height.mul_add(anchor, offset))
        })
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

    let visible_range_batch = visible_range_queries(planner.total_height());
    assert_eq!(visible_range_batch.len(), VISIBLE_RANGE_BATCH_SIZE);
    for viewport in &visible_range_batch {
        let visible = planner.visible_range(*viewport);
        assert!(visible.blocks.start <= visible.blocks.end);
        assert!(visible.blocks.end <= ten_estimates.len());
        assert!(visible.top_spacer.is_finite() && visible.top_spacer >= 0.0);
        assert!(visible.bottom_spacer.is_finite() && visible.bottom_spacer >= 0.0);
        assert!(visible.total_height.is_finite() && visible.total_height >= 0.0);
        assert!(
            visible
                .first_viewport_block
                .is_none_or(|index| index < ten_estimates.len())
        );
    }

    group.bench_function("preview_visible_blocks_10mb", |bencher| {
        bencher.iter(|| {
            black_box(planner.visible_range(PreviewViewport::new(
                720.0,
                760.0,
                black_box(planner.total_height() / 2.0),
            )))
        })
    });
    group.bench_function("preview_visible_blocks_batch_10mb", |bencher| {
        bencher.iter(|| {
            let mut checksum = 0_usize;
            for viewport in &visible_range_batch {
                let visible = black_box(planner.visible_range(black_box(*viewport)));
                checksum = checksum.wrapping_add(
                    visible.blocks.start
                        ^ visible.blocks.end
                        ^ visible.first_viewport_block.unwrap_or_default(),
                );
                black_box(visible);
            }
            black_box(checksum)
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
