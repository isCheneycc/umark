# Step 14A Handoff — Reproducible Performance Baseline

## Scope and Commit

- Baseline before Step 14A:
  `b4d0a62298d756bbbee4d784bfa5dddba91c296e`.
- Commit subject: `perf: add reproducible Umark performance baselines`.
- Resolve the independent Step 14A commit after checkout with:
  `git log -1 --format='%H' --grep='^perf: add reproducible Umark performance baselines$'`.
- Step 14B was not included in this commit.

## Harness

- Criterion: exact `0.8.2`, `default-features = false`, only
  `cargo_bench_support`.
- Role: development-only; absent from every normal/build production edge.
- Seven `harness = false` targets: Document, Markdown, Source, Rich, Preview,
  Workspace, and Render HTML/Quick Look.
- Benchmark count: 72.
- Fixture seed: `0x554d41524b140001`.
- Runner: locked, offline, optimized, arm64, minos 14.0, no plot dependency.
- Result identity:
  `20260826T075134Z-b4d0a62298d7-baseline`.
- Raw result directory:
  `target/performance-results/20260826T075134Z-b4d0a62298d7-baseline`
  (ignored, never overwritten).

## Machine

- Mac: Mac16,7, Apple M4 Pro.
- Physical memory: 25,769,803,776 bytes (24 GiB).
- Host OS: macOS 26.6.2 (25G83).
- Target: `aarch64-apple-darwin`; minimum macOS 14.0.
- Rust/Cargo: 1.97.1.
- SDK used: macOS 26.5 SDK.

All timing is **machine-specific, not a cross-machine release guarantee**.
Physical macOS 14 validation remains pending.

## Key Baseline Results

- Document construct 10 MiB: 1.927 ms estimate.
- Document middle insert 10 MiB: 250.839 µs.
- Document UTF-8/UTF-16 roundtrip: 233.34 ns.
- Document atomic save 10 MiB: 44.657 ms.
- Markdown parse 10 MiB: 470.215 ms.
- Rich projection 10 MiB: 289.968 ms.
- Rich same-structure next-revision reconciliation: 289.279 ms.
- Source visible-line extraction: 18.986 µs.
- Source search 10 MiB: 21.716 ms.
- Preview visible-block plan: 38.06 ns.
- Quick Look HTML 10 MiB: 31.033 ms.
- Attachment import 10 MiB boundary: 45.768 ms.

The complete P50, estimate, confidence interval, throughput, fixture, profile,
machine, and commit record is in `docs/PERFORMANCE_BASELINE.md`.

## Top Five Bottlenecks

1. Source Tree-sitter highlight, 10 MiB: 20.997 s.
2. Comrak giant-table parse, 20,000 rows: 2.651 s.
3. Comrak heading-heavy parse, 50,000 headings: 1.109 s.
4. Normal 10 MiB Parse/Render Model: about 470 ms.
5. Normal 10 MiB Rich reconciliation/projection: about 289 ms.

Duplicate parse-service views were collapsed when ranking impact. Source-map
1,024-query lookup (253.925 ms) is next. UTF-16 conversion (233 ns) is not a
bottleneck and must not receive an unmeasured cache in Step 14B.

## Measurement Corrections Preserved as Evidence

Earlier ignored run directories remain diagnostic evidence of three harness
errors caught before acceptance: a structure-heavy “normal” fixture, an empty
Source visible range, and a same-revision Rich reconciliation that the formal
coordinator would coalesce. The accepted run uses paragraph-dominant fixtures,
a real middle viewport, precomputed stale completions, accurately classified
throughput, and a real next-revision same-structure edit.

## Diagnostics

`umark-ui` exposes a debug/feature-gated, per-owner diagnostics value for active
parse/search/highlight work, stale parse completions, visible Source lines,
mounted Rich/Preview blocks, layout entries, image bytes, parse generation,
accepted revision, and explicit full materialization. It stores no content or
global unsynchronized state; counter misuse returns an observable error.

## Automated Gate

These results are from the independent Step 14A gate immediately before the
commit. No manual/native performance result is inferred from Rust automation.

- GPUI revision guard: passed.
- Crate dependency graph guard: passed.
- Workspace metadata/check/fmt/Clippy: passed with the locked graph.
- Workspace tests: passed, 1,174 tests.
- FFI: `F1`, static library and Swift probe are arm64, probe minos 14.0.
- QLPayload: `QLPayloadF1`.
- QLCore: `QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4
  bridgeCalls=101`.
- Quick Look: passed; `QLFinderAutoF1 body=passed
  localImages=placeholder network=disabled`, Markdown-specific UTI, arm64,
  minos 14.0, registered.
- `git diff --check`: passed.

## Manual Status and Boundaries

- Manual interaction/performance QA: pending.
- Physical macOS 14 machine: pending.
- No user document was read or modified by a benchmark.
- No network request, Finder launch, WebView, new Workspace package, Rust/GPUI
  upgrade, DMG, notarization, or release was performed.
- Step 15 was not executed.
