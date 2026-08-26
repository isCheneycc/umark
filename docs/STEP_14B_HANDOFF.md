# Step 14B Handoff — Large-Document Performance Hardening

## Scope and Commit

- Step 14A commit:
  `ad399f8f1e9c9a737f1238bb97bfb8d504c490c2`.
- Commit subject: `perf: harden large-document editing and rendering`.
- Resolve the independent Step 14B SHA after checkout with:
  `git log -1 --format='%H' --grep='^perf: harden large-document editing and rendering$'`.
- Step 14C is not included in this commit.

## Evidence-Driven Optimizations

### 1. 10 MiB Source Highlight

- Before: 20.997 s estimate.
- After: 50.676 ns estimate.
- Improvement: Tree-sitter work is eliminated above the explicit 2 MiB
  full-highlight ceiling.
- Correctness tests: oversized source returns `SourceTooLarge` with exact
  source/limit bytes; editing remains exact; Tree-sitter errors remain
  observable; stale and foreign completions remain rejected; an obsolete
  queued job returns `ObsoleteBeforeRun` without parsing.
- Tradeoff: source above 2 MiB is intentionally plain-colored. Comrak Preview,
  Rich reconciliation, source bytes, selection, editing, save, and Recovery
  are unchanged.

### 2. Source Map Point Queries

- Before: 253.925 ms for 1,024 deepest/top-level query pairs.
- After: 242.02 µs.
- Improvement: approximately 1,049×.
- Correctness tests: parent, child, deepest, top-level, empty and nested span
  geometry retain the original depth/length/ID ordering.
- Tradeoff: the immutable Source Map stores one additional prefix maximum-end
  `usize` per position-ordered entry.

### 3. 10 MiB Search

- Before: 21.716 ms.
- After: 14.261 ms.
- Improvement: approximately 34.3%.
- Correctness tests: ASCII sensitivity/folding, Chinese, Emoji, cross-Rope
  chunk matches, non-overlap, exact UTF-8 byte offsets, stale rejection, and
  obsolete-before-run behavior pass.
- Tradeoff: v0.1 remains intentionally ASCII-only for case folding. Full
  Unicode case folding was not added under a performance change.

### Deliberately Unchanged

- UTF-8/UTF-16 conversion remains uncached because the measured path is about
  233 ns.
- Comrak remains a full background parse with same revision/options
  coalescing, Arc fan-out, debounce-token rejection, and stale completion
  guards. No unreliable partial parser was introduced.
- Accepted Rich parse reconciliation safely rebuilds when exact structural
  reuse cannot be proven. Optimistic same-block editing still uses its existing
  affected-block path, source anchors, and full-block fallback.

## Structural Budgets

- Source: visible plus six overscan lines per edge; 256 shaped entries; 20,000
  bytes per shaped line; 5,120,000 derived cached input bytes; 2 MiB full
  highlight ceiling.
- Rich: 512 ordinary mounted blocks plus at most one active composition block;
  256 KiB interactive block ceiling; one retained current projection; no
  cross-revision RenderNodeId cache.
- Preview: 512 mounted blocks; 2,048 measurements; 32 images/32 MiPixels/two
  concurrent image jobs; existing bounded giant-content fallbacks.
- Background: one latest Parse/Highlight/Search intent per session; obsolete
  work never becomes current; queued highlight/search work can exit before
  expensive execution.

## Performance Lab and Interaction Results

Developer → Performance Lab is Debug-only (or explicitly compiled by the
`performance-diagnostics` measurement feature). It offers normal 1/10 MiB,
giant paragraph/code/table, heading-heavy, and image-heavy fixtures. It uses
the formal DocumentBuffer, Analysis Session, Rich projection/viewport, Source
layout planner, and Preview planner. It logs only bounded metrics, never body
text.

Release-mode fixed-seed results, 20 warm-up plus 200 measured edits:

- Normal 1 MiB: P50 0.003 ms, P95 0.003 ms, P99 0.004 ms.
- Normal 10 MiB: P50 0.002 ms, P95 0.003 ms, P99 0.004 ms.
- 10 MiB Document ready: 2.786 ms.
- 10 MiB first Editor model/layout usable: approximately 2.931 ms.
- 10 MiB first accepted Preview model/layout: approximately 375.743 ms.

Ordinary P95 ≤16 ms, 10 MiB P95 ≤33 ms, and first Editor ≤3 seconds pass on
the current Apple M4 Pro. These values end at layout preparation and do not
claim compositor presentation.

## Memory Results

Optimized per-process `/usr/bin/time -l` maximum RSS:

- Idle diagnostic harness: 10,485,760 bytes.
- 1 MiB Source/open: 12,992,512 bytes.
- 1 MiB Edit/200 operations: 13,549,568 bytes.
- 10 MiB Source: 33,161,216 bytes.
- 10 MiB Edit/200 operations: 33,767,424 bytes.
- 10 MiB Preview model: 147,259,392 bytes.
- 10 MiB Split model: 167,247,872 bytes.
- 1,000 mode plans plus 100 open/close buffers: 30,212,096 bytes.
- 10 MiB Quick Look Criterion process: 237,404,160 bytes.

These are formal-model/test-process peaks, not a live AppKit compositor claim.
Live idle-app RSS, `vmmap -summary`, and `leaks` remain manual pending. No
absolute RSS failure threshold is asserted without broader machine evidence.

## Automated Gate

The independent Step 14B full gate passed on 2026-08-26:

- GPUI revision guard: passed at the locked revision.
- Crate dependency graph guard: passed.
- Locked workspace metadata, check, format, and Clippy with warnings denied:
  passed.
- Workspace tests: 1,183 passed; nine explicitly ignored Performance Lab
  diagnostic probes were measured separately in release mode.
- FFI: `F1`; static and probe libraries are arm64 with minos 14.0.
- Quick Look payload: `QLPayloadF1`.
- Quick Look core: `QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4
  bridgeCalls=101`.
- Finder automation: `QLFinderAutoF1 body=passed localImages=placeholder
  network=disabled uti=net.daringfireball.markdown hostArch=arm64
  extensionArch=arm64 minos=14.0 registration=registered`.
- `git diff --check`: passed.

## Manual Status and Boundaries

- Manual Performance Lab visual/interaction QA: pending.
- Live AppKit mode RSS, `vmmap`, and `leaks`: pending.
- Physical macOS 14 validation: pending.
- No user document, network, WebView, dependency revision, FFI ABI, Quick Look
  policy, DMG, notarization, or release was changed.
- Step 15 was not executed.
