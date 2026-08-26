# Step 15E Performance Regression Isolation

## Outcome

The Step 15E timing block is resolved as:

```text
Historical environment drift; paired source-equivalent comparison passed.
```

No Update Checker source reaches the affected Document or Preview production
paths. More importantly, the controlled A/B/C measurements show no
candidate-specific Document regression. Preview's former release metric was a
single roughly 36 ns query and produced percentage-sensitive classifications;
the release gate now uses a 1,024-query deterministic batch while retaining the
single-query benchmark as a diagnostic.

The practical regression threshold remains 15%, confidence-interval separation
is still required, structural budgets remain mandatory, and the original Step
14 baseline was not overwritten.

## Candidates and source audit

- A — Step 15D: `a651ae53e8e970e324f21cff9f0011f99026cb8b`
- B — Hosted CI fixes only: `574b38b1d734ef999449bfd2aed27fa6afd575d9`
- C — B plus the uncommitted Step 15E candidate

The A-to-B changes are limited to macOS termination compatibility and Hosted
CI, FFI, Quick Look, App-build, and Spotlight-policy scripts. They do not alter
`Cargo.toml`, `Cargo.lock`, `umark-document`, `umark-preview`, either benchmark,
`umark-test-support`, the release profile, LTO, codegen units, or an allocator.

C changes the workspace manifests only for the Update Checker (`semver`,
`block2`, and Foundation URL-session features). Neither `umark-document` nor
`umark-preview`, their benchmarks, or their transitive benchmark dependency
closures change. Normalized `cargo tree --locked` evidence was identical across
A/B/C:

| Crate | Lines | SHA-256 |
|---|---:|---|
| `umark-document` | 94 | `6ac27e6a327463fa644a929f72a5da2feb74b3078fe0738df66bd8c510fd9d7a` |
| `umark-preview` | 917 | `5e545a7d53295c01acffc364ab08849f58f611351159cda82ff34f76e262b75d` |

No direct source or dependency path exists from Update Checker to the two
affected benchmarks. This audit is supporting evidence, not a substitute for
the paired measurements below.

## Historical gate triage

All three runs used the exact original Step 14 baseline:

```text
/Users/cheney/Documents/ai/umark/target/performance-results/20260826T075134Z-b4d0a62298d7-baseline
```

| Candidate | Document mean | Historical change | Preview mean | Historical change | Result |
|---|---:|---:|---:|---:|---|
| A Step 15D | 276.646 us | +10.29% | 36.803 ns | -3.29% | PASS |
| B CI fixes | 301.650 us | +20.26% | 35.733 ns | -6.10% | FAIL: Document only |
| C Step 15E | 268.292 us | +6.96% | 36.309 ns | -4.59% | PASS |

Reports were retained at:

- A: `/tmp/umark-perf-step15d/target/performance-gate/20260826T173640Z-a651ae53e8e9/`
- B: `/tmp/umark-perf-cifix/target/performance-gate/20260826T174045Z-574b38b1d734/`
- C: `target/performance-gate/20260826T174759Z-574b38b1d734/`

B's isolated failure did not reproduce in A or C despite the identical
Document source and dependency closure. It therefore required paired long-form
measurement rather than either dismissal or a product-code change.

## Interleaved long-form A/B/C results

Every measurement used a separate per-candidate target and Criterion output,
five seconds of warm-up, ten seconds of measurement, and 50 samples. The fixed
order was R1 A/B/C, R2 C/B/A, and R3 B/A/C. Values are mean estimates; brackets
show the mean confidence interval.

| Benchmark / round | A Step 15D | B CI Fix | C Step 15E | C - A | C vs A | CI overlap |
|---|---:|---:|---:|---:|---:|---:|
| Document R1 | 291.606 us [290.903, 292.307] | 306.145 us [304.660, 307.765] | 284.993 us [283.918, 286.072] | -6.612 us | -2.27% | No; C faster |
| Document R2 | 291.823 us [290.681, 293.270] | 284.305 us [283.052, 285.690] | 288.462 us [286.953, 290.358] | -3.361 us | -1.15% | No; C faster |
| Document R3 | 290.857 us [289.384, 292.802] | 303.945 us [302.463, 305.681] | 285.292 us [284.162, 286.473] | -5.564 us | -1.91% | No; C faster |
| Preview micro R1 | 35.932 ns [35.895, 35.974] | 36.966 ns [36.915, 37.020] | 35.918 ns [35.902, 35.937] | -0.014 ns | -0.04% | Yes |
| Preview micro R2 | 35.577 ns [35.547, 35.607] | 36.463 ns [36.429, 36.494] | 36.431 ns [36.399, 36.464] | +0.855 ns | +2.40% | No |
| Preview micro R3 | 35.522 ns [35.476, 35.570] | 36.252 ns [36.216, 36.288] | 35.244 ns [35.199, 35.290] | -0.279 ns | -0.79% | No; C faster |

The three-round means were:

| Benchmark | A Step 15D | B CI Fix | C Step 15E | C - A | C vs A | Run-envelope overlap |
|---|---:|---:|---:|---:|---:|---:|
| `document_insert_middle_10mb` | 291.429 us | 298.132 us | 286.249 us | -5.179 us | -1.78% | Yes across rounds |
| `preview_visible_blocks_10mb` diagnostic | 35.677 ns | 36.560 ns | 35.864 ns | +0.187 ns | +0.53% | Yes across rounds |

C was faster than A in every Document round and was 3.99% faster than B on the
three-round mean. The earlier historical-baseline failures therefore do not
meet the candidate-specific regression condition. B's own Document mean moved
between 284.305 us and 306.145 us across the controlled rounds, demonstrating
the time-dependent variation that made a single historical comparison
insufficient.

## Preview batch replacement

`preview_visible_blocks_batch_10mb` performs 1,024 deterministic production
queries per Criterion iteration. It covers first, quarter, middle,
three-quarter, and last anchors, varied heights, and varied scroll offsets.
Every returned range is consumed with `black_box`; all ranges, spacers, totals,
and first-visible indices are validated before timing. The original
`preview_visible_blocks_10mb` remains in the benchmark binary as a diagnostic.

The same benchmark-only patch was applied to the Step 15D worktree to produce a
new, non-overwriting baseline:

```text
/tmp/umark-perf-step15d/target/performance-results/20260826T180600Z-a651ae53e8e9-baseline
```

The original Step 14 baseline remains unchanged. The formal candidate gate is:

| Metric | Step 15D patched baseline | Step 15E candidate | Delta | Relative | CI overlap | Gate |
|---|---:|---:|---:|---:|---:|---|
| Preview 1,024-query batch | 44.836 us [44.750, 44.923] | 45.368 us [45.307, 45.432] | +0.533 us | +1.19% | No | PASS: noise |

The final gate report is
`target/performance-gate/20260826T181308Z-574b38b1d734/summary.md` and reports:

```text
PerformanceGateF1 keyBenchmarks=8 structuralBudgets=passed
```

Document was 273.852 us versus the paired Step 15D baseline 281.425 us
(-2.69%). The batched Preview gate, Document gate, all other key timings, and
the structural budgets passed without changing the 15% rule.

## Measurement environment

The tests ran on Apple Silicon (`Mac16,7`, 14 logical CPUs, 24 GiB) with Rust
1.97.1, macOS deployment target 14.0, AC attached, power mode 0, and no public
thermal or performance warning. No third-party monitoring tool was installed.
Full workspace builds and Finder Quick Look soak were not run concurrently with
the long-form samples. Raw Criterion estimates for all nine paired positions
are retained below `/tmp/umark-perf-long/results/`.
