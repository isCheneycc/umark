# Performance Results

## Result Identity

- Step 14A baseline commit: `ad399f8f1e9c9a737f1238bb97bfb8d504c490c2`.
- Baseline measurement identity:
  `20260826T075134Z-b4d0a62298d7-baseline`.
- Machine: Mac16,7, Apple M4 Pro, 24 GiB physical memory.
- Host: macOS 26.6.2 (25G83); SDK 26.5.
- Target: arm64, minimum macOS 14.0, Rust/Cargo 1.97.1.
- Power-condition mixing: none observed during the recorded run.

Numbers in this document are current-machine evidence, not cross-machine
release guarantees. Physical macOS 14 validation remains pending.

## Step 14B Before / After

| Path | Step 14A before | Step 14B after | Improvement |
|---|---:|---:|---:|
| 10 MiB Source Tree-sitter highlight | 20.997 s | 50.676 ns | explicit 2 MiB fallback; Tree-sitter work eliminated |
| Source Map, 1,024 deepest/top-level query pairs | 253.925 ms | 242.02 µs | about 1,049× faster |
| 10 MiB Source search | 21.716 ms | 14.261 ms | about 34.3% faster |

The highlight result is not a faster full parse: it is the intended safe,
observable plain-source fallback above the fixed 2 MiB budget. The Source Map
result uses a source-ordered prefix maximum-end interval index. Search uses a
chunk-aware non-overlapping KMP scan and never creates a full lowercased copy.

Correctness evidence: Source Editor 154 tests and Markdown 57 tests pass,
including Unicode/chunk-boundary search, stale/foreign result rejection,
oversized highlight disposition, obsolete-before-run behavior, source-map
tree geometry, IME, Undo/Redo, and 10 MiB coverage. Full-gate results are in
`docs/STEP_14B_HANDOFF.md`.

## Interaction Measurement

Release-mode Performance Lab, 20 warm-up edits plus 200 recorded edits, fixed
seed `0x554d41524b140002`:

| Scenario | Document ready | Parse accepted | Rich projection | First viewport plans | Edit P50 | Edit P95 | Edit P99 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Normal 1 MiB | 0.669 ms | 20.608 ms | 7.089 ms | 0.092 ms | 0.003 ms | 0.003 ms | 0.004 ms |
| Normal 10 MiB | 2.786 ms | 372.812 ms | 274.757 ms | 0.145 ms | 0.002 ms | 0.003 ms | 0.004 ms |

The first 10 MiB Editor model/layout surface is usable after approximately
2.931 ms (Document ready plus first viewport plan), below the three-second
target. First accepted Preview model/layout is approximately 375.743 ms. This
is not compositor or pixel-present timing.

Targets: ordinary P95 ≤ 16 ms and 10 MiB P95 ≤ 33 ms. Both passed on this
machine.

## Process RSS Probes

Each row is a separate optimized diagnostic test process measured by
`/usr/bin/time -l`. Values include the 10,485,760-byte test-harness baseline
and formal production models, but exclude a live AppKit window/compositor.

| Probe | Maximum RSS |
|---|---:|
| Idle diagnostic process | 10,485,760 bytes |
| 1 MiB Source/open | 12,992,512 bytes |
| 1 MiB Edit, 200 operations | 13,549,568 bytes |
| 10 MiB Source | 33,161,216 bytes |
| 10 MiB Edit, 200 operations | 33,767,424 bytes |
| 10 MiB Preview model | 147,259,392 bytes |
| 10 MiB Split Source/Rich/Preview model | 167,247,872 bytes |
| 1,000 mode plans plus 100 open/close buffers | 30,212,096 bytes |
| 10 MiB Quick Look Criterion process | 237,404,160 bytes |

A real idle application window, `vmmap -summary`, and `leaks` are pending
manual QA. The table does not relabel the diagnostic-process idle row as app
RSS. No evidence of unbounded retained cache growth appeared; deterministic
cache ceilings are listed in `docs/PERFORMANCE.md`.

## Remaining Top Bottlenecks

1. Giant GFM table full parse: about 2.651 s.
2. Heading-heavy full parse: about 1.109 s.
3. Normal 10 MiB Comrak parse/render model: about 470 ms baseline.
4. Normal 10 MiB Rich accepted-parse projection/reconciliation: about 289 ms.
5. 10 MiB Preview/Rich retained parsed model RSS is the largest editor-mode
structural memory contributor in the current probes.

These remaining paths are honest background or conservative reconciliation
costs. No unreliable partial parser, cross-revision NodeId cache, or unbounded
projection history was introduced.

## Step 14C Final Gate

The eight-key release candidate gate on 2026-08-26 passed without a repeated
confirmation run:

| Path | Step 14A estimate | Step 14C estimate | Change |
|---|---:|---:|---:|
| Document middle insert, 10 MiB | 250.839 µs | 245.464 µs | -2.14% |
| Markdown parse, 10 MiB | 470.215 ms | 366.153 ms | -22.13% |
| Source Map queries | 253.925 ms | 242.692 µs | -99.90% |
| Source search, 10 MiB | 21.716 ms | 15.124 ms | -30.36% |
| Source highlight, 10 MiB | 20.997 s | 52.396 ns | bounded fallback |
| Rich projection, 10 MiB | 289.968 ms | 278.798 ms | -3.85% |
| Preview visible-block plan | 38.056 ns | 35.677 ns | -6.25% |
| Quick Look payload, 10 MiB | 31.065 ms | 30.986 ms | -0.26%, noise |

No candidate was more than 15% slower with a confirmed non-overlapping
regression confidence interval. Source, Rich, and Preview structural-budget
tests also passed. Timing remains machine-specific.

The fixed-seed full stability run passed 10,000 edits over 1 MiB, 2,000 edits
over 10 MiB, all session/persistence/background scenarios, and ten complete
FFI/Quick Look repetitions. One optimized Rust FFI soak test process peaked at
153,649,152 bytes during 103 payload renders with every owned buffer freed.
This is test-process evidence, not live Finder Extension RSS.

Final classification is **P1 on the current development machine**. Automated
correctness, structural budgets, latency targets, performance regression,
soak, and bridge gates pass. Manual Performance Lab interaction, live AppKit
and Extension memory tools, and physical macOS 14 validation remain pending
and are not inferred.
