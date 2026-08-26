use std::fmt::Debug;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::Duration;

use criterion::{BatchSize, Criterion, SamplingMode, Throughput, criterion_group, criterion_main};
use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, RecoveryId, RecoveryStore,
    SavePrecondition, Selection, SourceSpan, TextEdit, Utf8Offset, save_snapshot_atomic_blocking,
};
use umark_test_support::performance::{MIB, normal_markdown};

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

fn selection(offset: usize) -> Selection {
    Selection::collapsed_at(Utf8Offset::new(offset), AnchorBias::After)
}

fn edit(
    document: &DocumentBuffer,
    range: SourceSpan,
    replacement: &str,
    kind: EditKind,
) -> EditTransaction {
    must(EditTransaction::try_new(
        [TextEdit::new(range, replacement)],
        selection(range.start().get()),
        selection(range.start().get().saturating_add(replacement.len())),
        kind,
        document.revision(),
    ))
}

fn performance_criterion() -> Criterion {
    Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2))
        .without_plots()
}

fn document_performance(criterion: &mut Criterion) {
    let one_mib = normal_markdown(MIB);
    let ten_mib = normal_markdown(10 * MIB);
    let middle = boundary_at_or_before(&ten_mib, ten_mib.len() / 2);
    let delete_end = boundary_at_or_before(&ten_mib, middle.saturating_add(128));
    let fixture_check = DocumentBuffer::from_text(&ten_mib);
    assert_eq!(fixture_check.len_bytes(), 10 * MIB);
    assert_eq!(fixture_check.materialize_text(), ten_mib);

    let mut group = criterion.benchmark_group("document");
    group.sampling_mode(SamplingMode::Flat);
    group.throughput(Throughput::Bytes(MIB as u64));
    group.bench_function("document_construct_1mb", |bencher| {
        bencher.iter(|| DocumentBuffer::from_text(black_box(&one_mib)))
    });
    group.throughput(Throughput::Bytes((10 * MIB) as u64));
    group.bench_function("document_construct_10mb", |bencher| {
        bencher.iter(|| DocumentBuffer::from_text(black_box(&ten_mib)))
    });

    let document = DocumentBuffer::from_text(&ten_mib);
    assert_eq!(document.snapshot().len_bytes(), 10 * MIB);
    group.throughput(Throughput::Elements(1));
    group.bench_function("document_snapshot_10mb", |bencher| {
        bencher.iter(|| black_box(document.snapshot()))
    });

    group.throughput(Throughput::Bytes("插入😀".len() as u64));
    for (name, offset) in [
        ("document_insert_start_10mb", 0usize),
        ("document_insert_middle_10mb", middle),
        ("document_insert_end_10mb", ten_mib.len()),
    ] {
        group.bench_function(name, |bencher| {
            bencher.iter_batched(
                || DocumentBuffer::from_text(&ten_mib),
                |mut document| {
                    let transaction = edit(
                        &document,
                        SourceSpan::empty_at(Utf8Offset::new(offset)),
                        "插入😀",
                        EditKind::Insert,
                    );
                    black_box(must(document.apply_transaction(transaction)))
                },
                BatchSize::LargeInput,
            )
        });
    }

    group.throughput(Throughput::Bytes((delete_end - middle) as u64));
    group.bench_function("document_delete_middle_10mb", |bencher| {
        bencher.iter_batched(
            || DocumentBuffer::from_text(&ten_mib),
            |mut document| {
                let transaction = edit(&document, span(middle, delete_end), "", EditKind::Delete);
                black_box(must(document.apply_transaction(transaction)))
            },
            BatchSize::LargeInput,
        )
    });
    group.throughput(Throughput::Bytes(
        (delete_end - middle + "替换 Unicode 😀".len()) as u64,
    ));
    group.bench_function("document_replace_middle_10mb", |bencher| {
        bencher.iter_batched(
            || DocumentBuffer::from_text(&ten_mib),
            |mut document| {
                let transaction = edit(
                    &document,
                    span(middle, delete_end),
                    "替换 Unicode 😀",
                    EditKind::Replace,
                );
                black_box(must(document.apply_transaction(transaction)))
            },
            BatchSize::LargeInput,
        )
    });

    group.throughput(Throughput::Elements(1));
    group.bench_function("document_utf8_utf16_middle_10mb", |bencher| {
        bencher.iter(|| {
            let utf16 = must(document.utf8_to_utf16(black_box(Utf8Offset::new(middle))));
            black_box(must(document.utf16_to_utf8(utf16)))
        })
    });
    group.bench_function("document_line_lookup_10mb", |bencher| {
        bencher.iter(|| {
            let line = must(document.utf8_to_line(black_box(Utf8Offset::new(middle))));
            black_box(must(document.line_span(line)))
        })
    });

    group.throughput(Throughput::Bytes("undo😀".len() as u64));
    group.bench_function("document_undo_10mb", |bencher| {
        bencher.iter_batched(
            || {
                let mut document = DocumentBuffer::from_text(&ten_mib);
                let transaction = edit(
                    &document,
                    SourceSpan::empty_at(Utf8Offset::new(middle)),
                    "undo😀",
                    EditKind::Insert,
                );
                must(document.apply_transaction(transaction));
                document
            },
            |mut document| black_box(must(document.undo())),
            BatchSize::LargeInput,
        )
    });
    group.throughput(Throughput::Bytes("redo😀".len() as u64));
    group.bench_function("document_redo_10mb", |bencher| {
        bencher.iter_batched(
            || {
                let mut document = DocumentBuffer::from_text(&ten_mib);
                let transaction = edit(
                    &document,
                    SourceSpan::empty_at(Utf8Offset::new(middle)),
                    "redo😀",
                    EditKind::Insert,
                );
                must(document.apply_transaction(transaction));
                must(document.undo());
                document
            },
            |mut document| black_box(must(document.redo())),
            BatchSize::LargeInput,
        )
    });

    let target_root = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target"));
    let scratch = target_root
        .join("performance-temp/document")
        .join(std::process::id().to_string());
    must(std::fs::create_dir_all(&scratch));
    let save_path = scratch.join("save.md");
    let recovery_store = RecoveryStore::new(scratch.join("recovery"));
    let recovery_id = RecoveryId::from_stable_key(b"step-14-document-recovery-benchmark");
    let snapshot = document.snapshot();
    group.throughput(Throughput::Bytes((10 * MIB) as u64));
    group.bench_function("document_save_snapshot_10mb", |bencher| {
        bencher.iter(|| {
            black_box(must(save_snapshot_atomic_blocking(
                &save_path,
                &snapshot,
                SavePrecondition::Any,
            )))
        })
    });
    group.bench_function("document_recovery_payload_10mb", |bencher| {
        bencher.iter(|| {
            black_box(must(recovery_store.write_blocking(
                recovery_id,
                &snapshot,
                None,
                None,
            )))
        })
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = performance_criterion();
    targets = document_performance
}
criterion_main!(benches);
