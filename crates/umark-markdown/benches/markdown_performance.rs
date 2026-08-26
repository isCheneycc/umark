use std::fmt::Debug;
use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, SamplingMode, criterion_group, criterion_main};
use umark_document::{DocumentBuffer, Utf8Offset};
use umark_markdown::{
    MarkdownOptions, OutlineItem, ParseAcceptance, ParseCoordinator, ParsePreparation,
    parse_snapshot, parse_text,
};
use umark_test_support::performance::{
    MIB, giant_table, giant_unclosed_code, heading_heavy, normal_markdown,
};

fn must<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("benchmark setup failed: {error:?}"),
    }
}

fn scheduled(preparation: ParsePreparation) -> umark_markdown::ParseJob {
    match preparation {
        ParsePreparation::Scheduled(job) => job,
        ParsePreparation::Coalesced(ticket) => panic!("unexpected coalesced parse: {ticket:?}"),
    }
}

fn outline_count(items: &[OutlineItem]) -> usize {
    items
        .iter()
        .map(|item| 1usize.saturating_add(outline_count(&item.children)))
        .sum()
}

fn performance_criterion() -> Criterion {
    Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2))
        .without_plots()
}

fn markdown_performance(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("markdown");
    group.sampling_mode(SamplingMode::Flat);
    let options = MarkdownOptions::default();
    let one_mib = normal_markdown(MIB);
    let ten_mib = normal_markdown(10 * MIB);
    let ten_document = DocumentBuffer::from_text(&ten_mib);
    let ten_snapshot = must(ten_document.committed_snapshot());
    let parsed_ten = must(parse_snapshot(&ten_snapshot, &options));
    assert_eq!(parsed_ten.revision, ten_snapshot.revision());
    assert!(!parsed_ten.render_document.blocks.is_empty());
    assert!(!parsed_ten.block_tree.blocks.is_empty());

    group.bench_function("markdown_parse_1mb", |bencher| {
        bencher.iter(|| black_box(must(parse_text(black_box(&one_mib), &options))))
    });
    group.bench_function("markdown_parse_10mb", |bencher| {
        bencher.iter(|| black_box(must(parse_snapshot(black_box(&ten_snapshot), &options))))
    });
    group.bench_function("markdown_outline_10mb", |bencher| {
        bencher.iter(|| black_box(outline_count(black_box(&parsed_ten.outline.items))))
    });
    group.bench_function("markdown_render_model_10mb", |bencher| {
        bencher.iter(|| {
            let parsed = must(parse_snapshot(black_box(&ten_snapshot), &options));
            black_box(parsed.render_document)
        })
    });

    let query_offsets = (0..1_024)
        .map(|index| Utf8Offset::new(index * ten_mib.len() / 1_024))
        .collect::<Vec<_>>();
    group.bench_function("markdown_source_map_queries", |bencher| {
        bencher.iter(|| {
            for offset in &query_offsets {
                black_box(parsed_ten.source_map.deepest_node_at(*offset));
                black_box(parsed_ten.source_map.top_level_block_at(*offset));
            }
        })
    });
    group.bench_function("markdown_marker_queries", |bencher| {
        bencher.iter(|| {
            for offset in &query_offsets {
                black_box(parsed_ten.marker_map.markers_at(*offset).count());
            }
        })
    });

    let headings = heading_heavy(50_000);
    group.bench_function("markdown_parse_heading_heavy", |bencher| {
        bencher.iter(|| black_box(must(parse_text(black_box(&headings), &options))))
    });
    let giant_code = giant_unclosed_code(2 * MIB, 20_000);
    group.bench_function("markdown_parse_giant_code", |bencher| {
        bencher.iter(|| black_box(must(parse_text(black_box(&giant_code), &options))))
    });
    let table = giant_table(20_000);
    group.bench_function("markdown_parse_giant_table", |bencher| {
        bencher.iter(|| black_box(must(parse_text(black_box(&table), &options))))
    });

    group.bench_function("parse_service_job_10mb", |bencher| {
        bencher.iter(|| {
            let mut coordinator = ParseCoordinator::new();
            let job = scheduled(must(
                coordinator.prepare(ten_snapshot.clone(), options.clone()),
            ));
            black_box(job.run())
        })
    });
    let mut stale_parse_coordinator = ParseCoordinator::new();
    let stale_job = scheduled(must(
        stale_parse_coordinator.prepare(ten_snapshot.clone(), options.clone()),
    ));
    let stale_ticket = stale_job.ticket().clone();
    let _invalidation = stale_parse_coordinator.invalidate_latest(&stale_ticket);
    let stale_completion = stale_job.run();
    assert_eq!(
        stale_parse_coordinator.accept(stale_completion.clone()),
        ParseAcceptance::StaleGeneration
    );
    group.bench_function("parse_service_stale_rejection", |bencher| {
        bencher.iter(|| black_box(stale_parse_coordinator.accept(stale_completion.clone())))
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = performance_criterion();
    targets = markdown_performance
}
criterion_main!(benches);
