use std::fmt::Debug;
use std::hint::black_box;
use std::time::Duration;

use criterion::{BatchSize, Criterion, SamplingMode, criterion_group, criterion_main};
use gpui::px;
use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection, SourceSpan, TextEdit,
    Utf8Offset,
};
use umark_source_editor::grapheme::GraphemeEngine;
use umark_source_editor::highlighting::{
    SyntaxAcceptance, SyntaxCoordinator, SyntaxDisposition, SyntaxPreparation,
};
use umark_source_editor::layout::plan_visible_lines;
use umark_source_editor::search::{
    SearchCoordinator, SearchOptions, SearchPreparation, SearchQuery, replace_current,
};
use umark_source_editor::selection_geometry::line_origin_y;
use umark_source_editor::viewport::SourceEditorViewport;
use umark_test_support::performance::{MIB, giant_paragraph, normal_markdown};

fn must<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("benchmark setup failed: {error:?}"),
    }
}

fn boundary_at_or_before(text: &str, offset: usize) -> usize {
    let mut boundary = offset.min(text.len());
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    boundary
}

fn span(start: usize, end: usize) -> SourceSpan {
    must(SourceSpan::try_new(
        Utf8Offset::new(start),
        Utf8Offset::new(end),
    ))
}

fn collapsed(offset: usize) -> Selection {
    Selection::collapsed_at(Utf8Offset::new(offset), AnchorBias::After)
}

fn insert_one(document: &mut DocumentBuffer, offset: usize) {
    let transaction = must(EditTransaction::try_new(
        [TextEdit::new(
            SourceSpan::empty_at(Utf8Offset::new(offset)),
            "x",
        )],
        collapsed(offset),
        collapsed(offset.saturating_add(1)),
        EditKind::Insert,
        document.revision(),
    ));
    must(document.apply_transaction(transaction));
}

fn syntax_job(preparation: SyntaxPreparation) -> umark_source_editor::highlighting::SyntaxJob {
    match preparation {
        SyntaxPreparation::Job(job) => job,
        SyntaxPreparation::Coalesced(ticket) => {
            panic!("unexpected coalesced syntax job: {ticket:?}")
        }
    }
}

fn search_job(preparation: SearchPreparation) -> umark_source_editor::search::SearchJob {
    match preparation {
        SearchPreparation::Job(job) => job,
        SearchPreparation::Coalesced(ticket) => {
            panic!("unexpected coalesced search job: {ticket:?}")
        }
    }
}

fn performance_criterion() -> Criterion {
    Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2))
        .without_plots()
}

fn source_editor_performance(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("source");
    group.sampling_mode(SamplingMode::Flat);
    let ten_mib = normal_markdown(10 * MIB);
    let document = DocumentBuffer::from_text(&ten_mib);
    let snapshot = must(document.committed_snapshot());
    let middle = boundary_at_or_before(&ten_mib, ten_mib.len() / 2);
    let middle_scroll = px(document.len_lines() as f32 * 10.0);

    group.bench_function("source_visible_line_plan_10mb", |bencher| {
        bencher.iter(|| {
            black_box(plan_visible_lines(
                black_box(middle_scroll),
                px(900.0),
                px(20.0),
                document.len_lines(),
            ))
        })
    });
    let visible = plan_visible_lines(middle_scroll, px(900.0), px(20.0), document.len_lines());
    assert!(!visible.is_empty());
    assert!(visible.len() <= 45 + 2 * 8);
    group.bench_function("source_layout_visible_lines", |bencher| {
        bencher.iter(|| {
            for index in visible.iter() {
                black_box(must(
                    document.line_to_string(umark_document::LineIndex::new(index)),
                ));
            }
        })
    });
    group.bench_function("source_grapheme_middle_10mb", |bencher| {
        let engine = GraphemeEngine::new(&snapshot);
        bencher.iter(|| {
            black_box(must(engine.prev_boundary(Utf8Offset::new(middle))));
            black_box(must(engine.next_boundary(Utf8Offset::new(middle))));
        })
    });

    group.bench_function("source_search_10mb", |bencher| {
        bencher.iter(|| {
            let mut coordinator = SearchCoordinator::new();
            let query = SearchQuery::new("Section");
            let job = search_job(must(coordinator.prepare(
                &snapshot,
                &query,
                &SearchOptions::default(),
            )));
            black_box(job.run())
        })
    });
    group.bench_function("source_highlight_10mb", |bencher| {
        bencher.iter(|| {
            let mut coordinator = SyntaxCoordinator::new();
            let job = syntax_job(must(coordinator.prepare(&snapshot)));
            black_box(job.run())
        })
    });
    let mut highlight_precheck = SyntaxCoordinator::new();
    let highlight_completion = syntax_job(must(highlight_precheck.prepare(&snapshot))).run();
    assert!(matches!(
        highlight_completion.disposition(),
        SyntaxDisposition::SourceTooLarge { .. }
    ));
    let mut stale_document = DocumentBuffer::from_text(&ten_mib);
    let old_snapshot = must(stale_document.committed_snapshot());
    let mut stale_syntax_coordinator = SyntaxCoordinator::new();
    let old_job = syntax_job(must(stale_syntax_coordinator.prepare(&old_snapshot)));
    insert_one(&mut stale_document, middle);
    let new_snapshot = must(stale_document.committed_snapshot());
    let _new_job = syntax_job(must(stale_syntax_coordinator.prepare(&new_snapshot)));
    let old_completion = old_job.run();
    assert_eq!(
        stale_syntax_coordinator.accept(&old_completion),
        SyntaxAcceptance::StaleGeneration
    );
    group.bench_function("source_highlight_stale_rejection", |bencher| {
        bencher.iter(|| black_box(stale_syntax_coordinator.accept(&old_completion)))
    });

    let giant_line = giant_paragraph(10 * MIB);
    group.bench_function("source_horizontal_scroll_giant_line", |bencher| {
        let mut viewport = SourceEditorViewport::new(px(900.0), px(1_200.0), px(20.0));
        bencher.iter(|| {
            viewport.scroll_horizontally(black_box(px(500.0)), px(giant_line.len() as f32));
            black_box(viewport.horizontal.offset)
        })
    });
    group.bench_function("source_selection_geometry", |bencher| {
        bencher.iter(|| {
            for index in visible.iter() {
                black_box(line_origin_y(px(0.0), px(20.0), index, middle_scroll));
            }
            black_box(must(document.utf8_to_line(Utf8Offset::new(middle))))
        })
    });
    group.bench_function("source_replace_current_10mb", |bencher| {
        let end = boundary_at_or_before(&ten_mib, middle.saturating_add(64));
        bencher.iter_batched(
            || DocumentBuffer::from_text(&ten_mib),
            |mut document| {
                black_box(must(replace_current(
                    &mut document,
                    collapsed(middle),
                    span(middle, end),
                    "replacement 中文 😀",
                )))
            },
            BatchSize::LargeInput,
        )
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = performance_criterion();
    targets = source_editor_performance
}
criterion_main!(benches);
