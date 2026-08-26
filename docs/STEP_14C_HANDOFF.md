# Step 14C Handoff — Release Stability and Final Performance Gate

## Scope and Commits

- Step 14A: `ad399f8f1e9c9a737f1238bb97bfb8d504c490c2`
  (`perf: add reproducible Umark performance baselines`).
- Step 14B: `ed81f2f17d53f5954af14fa0c1a3699d6d86ed8b`
  (`perf: harden large-document editing and rendering`).
- Step 14C subject: `test: add performance and stability release gates`.
- Resolve the independent Step 14C SHA after checkout with:
  `git log -1 --format='%H' --grep='^test: add performance and stability release gates$'`.
- Criterion remains exact 0.8.2, development-only, default features disabled,
  with only `cargo_bench_support`; all 72 benchmark scenarios remain present.

## Final Performance Classification

Result: **P1 — passed on the current development machine**.

- Correctness, structural budgets, release tests, deterministic soak, and all
  Rust/Swift/Extension bridge gates passed.
- Ordinary 1 MiB edit-to-layout preparation: P50 0.003 ms, P95 0.003 ms,
  P99 0.004 ms; target P95 ≤16 ms passed.
- Normal 10 MiB edit-to-layout preparation: P50 0.002 ms, P95 0.003 ms,
  P99 0.004 ms; target P95 ≤33 ms passed.
- 10 MiB Document ready: 2.786 ms; first Editor model/layout usable:
  approximately 2.931 ms; first accepted Preview model/layout:
  approximately 375.743 ms. The Editor target ≤3 seconds passed.
- These end at model/layout preparation and do not claim compositor
  pixel-present latency.

The eight-key-candidate gate passed without a repeat-confirmation run:

| Path | Step 14A | Step 14C candidate | Change |
|---|---:|---:|---:|
| Document middle insert, 10 MiB | 250.839 µs | 245.464 µs | -2.14% |
| Markdown parse, 10 MiB | 470.215 ms | 366.153 ms | -22.13% |
| Source Map queries | 253.925 ms | 242.692 µs | -99.90% |
| Source search, 10 MiB | 21.716 ms | 15.124 ms | -30.36% |
| Source highlight, 10 MiB | 20.997 s | 52.396 ns | bounded fallback |
| Rich projection, 10 MiB | 289.968 ms | 278.798 ms | -3.85% |
| Preview visible-block plan | 38.056 ns | 35.677 ns | -6.25% |
| Quick Look payload, 10 MiB | 31.065 ms | 30.986 ms | -0.26%, noise |

No key timing met the practical regression rule (>15% slower with confirmed
non-overlapping regression confidence intervals). Source, Rich, and Preview
structural-budget tests passed before timing.

## Retained Budgets and Bottlenecks

- Source: visible + six overscan lines per edge, 256 cache entries, 20,000
  source bytes per shaped input, 2 MiB full-highlight ceiling.
- Rich: 512 ordinary mounted blocks plus at most one composition block,
  256 KiB interactive-block ceiling, one current projection.
- Preview: 512 mounted blocks, 2,048 measurements, 32 images/32 MiPixels/two
  image jobs, bounded giant-content fallbacks.
- Background work: one latest Parse/Highlight/Search intent; save retains only
  active + latest; watcher duplicate pending work coalesces to one.

Remaining top five bottlenecks are: giant 20,000-row GFM table parse (about
2.651 s), 50,000-heading parse (about 1.109 s), normal 10 MiB Comrak parse
(366 ms candidate, 470 ms baseline), normal 10 MiB Rich projection (279 ms
candidate), and retained Parsed/Rich/Preview model memory for 10 MiB content.

Step 14B's evidence-driven optimizations remain: oversized highlighting uses
the observable 2 MiB fallback (20.997 s → about 52 ns); Source Map point
queries use the immutable prefix maximum-end index (253.925 ms → about
243 µs); and Search uses the Rope-chunk non-overlapping KMP path (21.716 ms →
15.124 ms in the final gate). Tradeoffs and correctness tests are recorded in
`docs/STEP_14B_HANDOFF.md`.

## Soak Evidence

Fixed seed: decimal `6074588837589286915`
(`0x554d41524b140003`).

- Edit: 1 MiB × 10,000 operations and 10 MiB × 2,000 operations passed; UTF-8,
  anchors, and selections stayed bounded; complete undo/redo was byte-exact.
- Session: 1,000 mode switches, 1,000 tab switches, 500 Outline reveals, and
  500 Find Next/Previous passed.
- Persistence/files: 100 save + 100 autosave, 100 self-save, 100 reload,
  100 conflict, 100 Recovery write/list/remove, and 100 Rename + 100 Move
  passed in temporary directories.
- Attachments: 100 imports across Copy/Move/Reference passed without collision
  overwrite or unbounded publication state.
- Background: 501 Parse, 500 Highlight, 500 Search, 500 image, 500 Save, and
  500 watcher generations accepted only latest, rejected duplicate/foreign/
  closed results, and retained bounded pending work.
- Quick Look: 103 Rust renders covered ordinary/Unicode, malicious HTML,
  32 images, empty, exact 10 MiB, 10 MiB + 1, and invalid UTF-8. All owned
  buffers were freed. The Swift payload probe performed 101 bridge renders.
- Full repetition: FFI, QLPayload, QLCore, and QLFinderAuto passed 10/10.
- Optimized FFI soak test-process maximum RSS: 153,649,152 bytes. This is not
  labeled as live Finder Extension RSS.

The soak exposed and fixed two pre-existing coordinator identity gaps: Search
now preserves generation high-water across clear and both Search/Syntax
tickets carry checked coordinator identity. Old/foreign equal-number tickets
therefore cannot alias current work. No stale-result or safety rule was
relaxed.

## Memory Evidence

Step 14B optimized diagnostic-process RSS remains:

- idle harness 10,485,760 bytes;
- 1 MiB Source/open 12,992,512 bytes;
- 1 MiB Edit 13,549,568 bytes;
- 10 MiB Source 33,161,216 bytes;
- 10 MiB Edit 33,767,424 bytes;
- 10 MiB Preview model 147,259,392 bytes;
- 10 MiB Split model 167,247,872 bytes;
- repeated mode/open-close model 30,212,096 bytes;
- 10 MiB Quick Look Criterion process 237,404,160 bytes.

These are separate optimized diagnostic processes, not a live idle AppKit
window or compositor. No unbounded cache or queue growth was observed, and
deterministic entry/byte/pixel/mount limits pass ordinary tests. Live AppKit
and Finder Extension RSS, `vmmap -summary`, and `leaks` remain manual pending.

## Independent Gates

- GPUI revision and internal crate dependency guards: passed at the locked
  revisions.
- rustup Rust/Cargo 1.97.1, `aarch64-apple-darwin`, minos 14.0: passed.
- Locked metadata/check/fmt and warning-denied Workspace Clippy: passed.
- Debug Workspace: 1,184 passed, 23 explicit diagnostic/soak tests ignored;
  all Step 14C ignored soak tests were run separately in release mode.
- Release Workspace: 1,175 passed, 14 explicit soak/diagnostic tests ignored.
- `cargo bench --workspace --no-run --locked`: every benchmark target compiled.
- Performance gate: `PerformanceGateF1 keyBenchmarks=8
  structuralBudgets=passed`.
- Stability: `StabilitySoakF1 ... mode=full ... repetitions=10`.
- FFI: `F1`; static library and probes remain arm64/minos 14.0.
- Payload: `QLPayloadF1`.
- Core: `QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4
  bridgeCalls=101`.
- Finder: `QLFinderAutoF1 body=passed localImages=placeholder
  network=disabled uti=net.daringfireball.markdown hostArch=arm64
  extensionArch=arm64 minos=14.0 registration=registered`.
- `git diff --check`: passed.

## Manual Status, Limits, and Stop Boundary

- Manual Performance Lab interaction/visual QA: pending.
- Live AppKit/Extension RSS, `vmmap`, and `leaks`: pending.
- Physical macOS 14 validation: pending; the build target/minos is 14.0, but
  this automated run used macOS 26.6.2 and SDK 26.5.
- Giant table/heading-heavy Comrak parse and conservative Rich accepted-parse
  projection remain the known background costs. Source above 2 MiB is
  intentionally plain-highlighted. Finder local images remain safe
  placeholders. These are documented product limits, not silent failures.
- No dependency version, Workspace member, production package, FFI ABI,
  Quick Look image/network policy, or user file changed in Step 14C.
- Step 15 was not executed.
- No DMG, notarization, GitHub Release, push, or other publication was
  performed.
