use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt::Debug;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use criterion::{BatchSize, Criterion, SamplingMode, criterion_group, criterion_main};
use umark_assets::{
    AttachmentImportJob, AttachmentImportPlan, AttachmentImportRequest, AttachmentPolicy,
};
use umark_document::{
    DocumentBuffer, RecoveryId, RecoveryStore, SavePrecondition, read_file_revision_blocking,
};
use umark_test_support::performance::{MIB, normal_markdown};
use umark_workspace::{
    DocumentSessionId, FileWatchCoordinator, FileWatchEventKind, FileWatchTarget,
    RecoveryCoordinator, RelativeMarkdownLink, SaveCoordinator, ScanAcceptance, ScanOptions,
    ScanPreparation, TabModel, WorkspaceEntryKind, WorkspaceRestoreStateV1, WorkspaceRoot,
    WorkspaceScanCoordinator, WorkspaceTree, probe_external_file_blocking,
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

fn scratch_root(name: &str) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target"))
        .join("performance-fixtures")
        .join(name)
}

fn ensure_tree(root: &Path, directory_count: usize, files_per_directory: usize) {
    let marker = root.join(".umark-performance-ready");
    if marker.is_file() {
        return;
    }
    must(std::fs::create_dir_all(root));
    for directory in 0..directory_count {
        let child = root.join(format!("folder-{directory:04}"));
        must(std::fs::create_dir_all(&child));
        for file in 0..files_per_directory {
            let path = child.join(format!("document-{file:05}.md"));
            if !path.exists() {
                must(std::fs::write(path, b""));
            }
        }
    }
    must(std::fs::write(marker, b"fixture-v1\n"));
}

fn scan(root: &WorkspaceRoot, options: ScanOptions) -> WorkspaceTree {
    let mut coordinator = must(WorkspaceScanCoordinator::new());
    let job = match must(coordinator.prepare(root.clone(), options)) {
        ScanPreparation::Spawn(job) => job,
        ScanPreparation::Coalesced(ticket) => panic!("unexpected coalesced scan: {ticket:?}"),
    };
    match coordinator.accept(job.run()) {
        ScanAcceptance::Accepted(result) => must(result),
        other => panic!("unexpected scan acceptance: {other:?}"),
    }
}

fn expanded_directories(tree: &WorkspaceTree) -> HashSet<umark_workspace::TreeNodeId> {
    let mut result = HashSet::new();
    let mut pending = tree.root_node().children.clone();
    while let Some(id) = pending.pop() {
        let node = must_some(tree.node(id), "scanned node disappeared");
        if node.kind == WorkspaceEntryKind::Directory {
            result.insert(id);
            pending.extend(node.children.iter().copied());
        }
    }
    result
}

fn performance_criterion() -> Criterion {
    Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_secs(1))
        .measurement_time(Duration::from_secs(2))
        .without_plots()
}

fn workspace_performance(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("workspace");
    group.sampling_mode(SamplingMode::Flat);
    let medium_root_path = scratch_root("workspace-medium");
    ensure_tree(&medium_root_path, 25, 99);
    let medium_root = must(WorkspaceRoot::from_path_blocking(&medium_root_path));
    let medium_check = scan(&medium_root, ScanOptions::default());
    assert!(medium_check.len() >= 2_500);
    group.bench_function("workspace_scan_medium_tree", |bencher| {
        bencher.iter(|| black_box(scan(&medium_root, ScanOptions::default())))
    });

    let flat_root_path = scratch_root("workspace-flat-100k");
    ensure_tree(&flat_root_path, 100, 999);
    let flat_root = must(WorkspaceRoot::from_path_blocking(&flat_root_path));
    let flat_tree = scan(&flat_root, must(ScanOptions::new(100_101, 128, true)));
    assert!(flat_tree.len() >= 100_000);
    let expanded = expanded_directories(&flat_tree);
    group.bench_function("workspace_flatten_100k_nodes", |bencher| {
        bencher.iter(|| black_box(flat_tree.visible_flattened(black_box(&expanded))))
    });

    let tab_path = medium_root_path.join("folder-0000/document-00000.md");
    let canonical_tab_path = must(std::fs::canonicalize(&tab_path));
    group.bench_function("workspace_tab_dedupe", |bencher| {
        bencher.iter_batched(
            TabModel::new,
            |mut tabs| {
                for _ in 0..1_000 {
                    black_box(must(
                        tabs.open_or_focus(tab_path.clone(), canonical_tab_path.clone()),
                    ));
                }
                black_box(tabs.tabs().len())
            },
            BatchSize::SmallInput,
        )
    });

    let state = WorkspaceRestoreStateV1 {
        version: umark_workspace::WORKSPACE_RESTORE_VERSION,
        root: Some(medium_root_path.clone()),
        expanded_directories: (0..25)
            .map(|index| medium_root_path.join(format!("folder-{index:04}")))
            .collect(),
        open_tabs: vec![tab_path.clone()],
        active_tab: Some(tab_path.clone()),
    };
    group.bench_function("workspace_state_roundtrip", |bencher| {
        bencher.iter(|| {
            let json = must(state.to_json_pretty());
            black_box(must(WorkspaceRestoreStateV1::from_json(&json)))
        })
    });

    let ten_mib = normal_markdown(10 * MIB);
    let save_target = scratch_root("workspace-io").join("saved.md");
    must(std::fs::create_dir_all(must_some(
        save_target.parent(),
        "save target parent missing",
    )));
    let session_id = must(DocumentSessionId::try_new(1));
    group.bench_function("workspace_save_10mb", |bencher| {
        bencher.iter_batched(
            || {
                let mut document = DocumentBuffer::from_text(&ten_mib);
                let (snapshot, save_point) = must(document.snapshot_for_save());
                (snapshot, save_point, must(SaveCoordinator::new(session_id)))
            },
            |(snapshot, save_point, mut coordinator)| {
                let preparation = must(coordinator.prepare(
                    snapshot,
                    save_point,
                    save_target.clone(),
                    SavePrecondition::Any,
                ));
                let job = must_some(preparation.into_job(), "save job not spawned");
                black_box(job.run())
            },
            BatchSize::LargeInput,
        )
    });

    let recovery_store = RecoveryStore::new(scratch_root("workspace-io/recovery"));
    let recovery_id = RecoveryId::from_stable_key(b"step-14-workspace-recovery-benchmark");
    group.bench_function("workspace_recovery_10mb", |bencher| {
        bencher.iter_batched(
            || {
                let document = DocumentBuffer::from_text(&ten_mib);
                let snapshot = must(document.committed_snapshot());
                let coordinator = must(RecoveryCoordinator::new(
                    session_id,
                    recovery_store.clone(),
                    recovery_id,
                ));
                (snapshot, coordinator)
            },
            |(snapshot, mut coordinator)| {
                let preparation = must(coordinator.prepare_write(snapshot, None, None));
                let job = must_some(preparation.into_job(), "recovery job not spawned");
                black_box(job.run())
            },
            BatchSize::LargeInput,
        )
    });

    group.bench_function("workspace_watcher_coalescing", |bencher| {
        bencher.iter(|| {
            let mut coordinator = must(FileWatchCoordinator::with_debounce(Duration::from_millis(
                100,
            )));
            let configuration = must(
                coordinator
                    .prepare_targets([FileWatchTarget::workspace_root(medium_root_path.clone())]),
            );
            let _activation = black_box(coordinator.activate_configuration(&configuration));
            let now = Instant::now();
            for _ in 0..1_000 {
                let event = configuration.event(FileWatchEventKind::Modify, [tab_path.clone()]);
                let _acceptance = black_box(coordinator.accept(event, now));
            }
            black_box(coordinator.drain_ready(now + Duration::from_secs(1)))
        })
    });

    let conflict_path = scratch_root("workspace-io/conflict.md");
    must(std::fs::write(&conflict_path, b"before\n"));
    let expected_revision = must(read_file_revision_blocking(&conflict_path));
    must(std::fs::write(&conflict_path, b"after\n"));
    group.bench_function("workspace_conflict_classification", |bencher| {
        bencher.iter(|| {
            black_box(probe_external_file_blocking(
                black_box(&conflict_path),
                expected_revision,
            ))
        })
    });

    let linked_path = medium_root_path.join("folder-0000/document-00001.md");
    let linked_canonical = must(std::fs::canonicalize(&linked_path));
    let link = must(RelativeMarkdownLink::try_new("document-00001.md#heading"));
    let linked_check = must(link.resolve_blocking(&medium_root, &tab_path));
    assert_eq!(linked_check.canonical_path(), linked_canonical);
    group.bench_function("workspace_path_reconciliation", |bencher| {
        bencher.iter(|| {
            let resolved = must(link.resolve_blocking(&medium_root, &tab_path));
            black_box((resolved, &linked_path))
        })
    });

    let attachment_document = must(std::fs::canonicalize(&save_target));
    let attachment_bytes = vec![0x5a; 10 * MIB];
    let outcomes = RefCell::new(Vec::new());
    group.bench_function("attachment_import_10mb_boundary", |bencher| {
        bencher.iter_batched(
            || {
                let request = AttachmentImportRequest::from_encoded_bytes(
                    attachment_bytes.clone(),
                    "boundary.png",
                    attachment_document.clone(),
                );
                let plan = must(AttachmentImportPlan::try_new(
                    request,
                    AttachmentPolicy::default(),
                ));
                AttachmentImportJob::new(plan)
            },
            |job| outcomes.borrow_mut().push(must(job.run_blocking())),
            BatchSize::LargeInput,
        )
    });
    for mut outcome in outcomes.into_inner() {
        black_box(outcome.cleanup_after_transaction_failure_blocking());
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = performance_criterion();
    targets = workspace_performance
}
criterion_main!(benches);
