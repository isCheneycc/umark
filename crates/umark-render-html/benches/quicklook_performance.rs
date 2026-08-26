use std::fmt::Debug;
use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, SamplingMode, criterion_group, criterion_main};
use umark_document::DocumentBuffer;
use umark_markdown::{MarkdownOptions, ParsedDocument, parse_snapshot};
use umark_render_html::quicklook::MAX_QUICKLOOK_MARKDOWN_BYTES;
use umark_render_html::render_quicklook_default;
use umark_test_support::performance::{
    MIB, giant_paragraph, giant_table, giant_unclosed_code, normal_markdown,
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

fn performance_criterion() -> Criterion {
    Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2))
        .without_plots()
}

fn quicklook_performance(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("quicklook");
    group.sampling_mode(SamplingMode::Flat);
    let one_mib = parse(&normal_markdown(MIB));
    let ten_mib = parse(&normal_markdown(10 * MIB));
    let checked_html = must(render_quicklook_default(&ten_mib.render_document));
    assert!(!checked_html.html.is_empty());
    group.bench_function("quicklook_html_1mb", |bencher| {
        bencher.iter(|| {
            black_box(must(render_quicklook_default(black_box(
                &one_mib.render_document,
            ))))
        })
    });
    group.bench_function("quicklook_html_10mb", |bencher| {
        bencher.iter(|| {
            black_box(must(render_quicklook_default(black_box(
                &ten_mib.render_document,
            ))))
        })
    });

    let giant_code = parse(&giant_unclosed_code(2 * MIB, 20_000));
    group.bench_function("quicklook_html_giant_code", |bencher| {
        bencher.iter(|| {
            black_box(must(render_quicklook_default(black_box(
                &giant_code.render_document,
            ))))
        })
    });
    let giant_table = parse(&giant_table(20_000));
    group.bench_function("quicklook_html_giant_table", |bencher| {
        bencher.iter(|| {
            black_box(must(render_quicklook_default(black_box(
                &giant_table.render_document,
            ))))
        })
    });

    group.bench_function("quicklook_payload_10mb", |bencher| {
        bencher.iter(|| {
            let rendered = must(render_quicklook_default(&ten_mib.render_document));
            let payload_bytes = rendered
                .html
                .len()
                .saturating_add(rendered.title.as_deref().map_or(0, str::len))
                .saturating_add(
                    rendered
                        .attachments
                        .requests()
                        .iter()
                        .map(|request| {
                            request
                                .content_id
                                .len()
                                .saturating_add(request.destination.len())
                        })
                        .sum::<usize>(),
                );
            black_box((rendered, payload_bytes))
        })
    });

    let over_limit = giant_paragraph(MAX_QUICKLOOK_MARKDOWN_BYTES.saturating_add(1));
    assert_eq!(
        over_limit.len(),
        MAX_QUICKLOOK_MARKDOWN_BYTES.saturating_add(1)
    );
    group.bench_function("quicklook_payload_too_large", |bencher| {
        bencher.iter(|| black_box(over_limit.len() > MAX_QUICKLOOK_MARKDOWN_BYTES))
    });
    group.bench_function("quicklook_repeated_render", |bencher| {
        bencher.iter(|| {
            for _ in 0..10 {
                black_box(must(render_quicklook_default(&one_mib.render_document)));
            }
        })
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = performance_criterion();
    targets = quicklook_performance
}
criterion_main!(benches);
