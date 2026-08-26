# Umark Performance Methodology

## Scope

Step 14A establishes a reproducible measurement system. It does not redefine
correctness, relax security boundaries, or make machine-independent release
promises. Every benchmark exercises the production Rust boundary named by the
scenario; there is no fake editor, parser, document model, renderer, or Quick
Look host.

Timing data is **machine-specific, not a cross-machine release guarantee**.
Structural budgets and correctness invariants are portable; nanosecond values
are not.

## Reproduction Contract

Run from the repository root:

```bash
./scripts/run-performance-baseline.sh
```

The runner requires Rust 1.97.1 on `aarch64-apple-darwin`, sets the deployment
target to macOS 14.0, obtains the active macOS SDK, forces Cargo offline, uses
`--locked`, and selects Criterion's optimized bench profile. It creates a new
timestamped target and result directory for every invocation. An existing
result is never overwritten.

Raw outputs are written below ignored paths:

```text
target/performance/<run-id>/
target/performance-results/<run-id>/
```

Each result directory contains the console log, Criterion estimate envelopes,
a tab-separated summary, commit and dirty-diff identity, fixture seed,
toolchain/SDK/target, hardware, macOS, physical memory, and detectable power
configuration. A dirty candidate is valid only when its recorded diff SHA-256
matches the code under review.

Use `compare-performance-baseline.sh <baseline> <candidate>` to order estimate
deltas. A comparison is evidence, not an automatic correctness waiver.

## Fixtures

All large inputs are generated at runtime with seed
`0x554d41524b140001`. No fixture uses a user path, user document, repository
write, or network resource. Exact-size normal fixtures contain paragraph-heavy
Markdown plus headings, lists, code, tables, Chinese, Emoji, local links, and
image references. Stress fixtures cover 1/10 MiB giant paragraphs, a 2 MiB
20,000-line unclosed fence, a 20,000-row table, 50,000 headings, bounded deep
lists, and local/missing/remote/traversal image classes.

Generator tests assert exact byte counts, deterministic output, Unicode
retention, and hostile image classes. A fixture change requires a new baseline
and must not silently overwrite older results.

## Measured Boundaries

- Document: construct, O(1) snapshot, edits at representative positions,
  UTF-8/UTF-16 and line lookup, history, atomic save, and Recovery write.
- Markdown: Comrak parse, Render/Outline construction, source/marker maps,
  hostile structures, background job execution, and stale acceptance.
- Source: viewport planning, visible-line extraction, grapheme lookup, search,
  Tree-sitter highlight, stale acceptance, giant-line horizontal planning,
  selection geometry, and replacement.
- Rich: projection, reconciliation, viewport/mapping, editing plans, and giant
  fallback planning.
- Preview: visibility, measurement cache, reveal, table layout, theme
  invalidation, and giant fallbacks.
- Workspace: scan/flatten, tabs/state, save/Recovery/watcher/conflict/path
  coordination, and the 10 MiB attachment limit boundary.
- Quick Look: HTML, payload limits, giant inputs, and repeated rendering without
  launching Finder.

Benchmark setup is outside the measured body unless construction is the named
operation. `black_box` protects inputs and results. Assertions and fail-fast
setup helpers preserve semantic validity. Stale-result benchmarks precompute
the expensive completion and time only the rejection boundary.

The release gate measures Preview visibility with
`preview_visible_blocks_batch_10mb`: one Criterion iteration performs 1,024
deterministic production `visible_range` queries across the first, quarter,
middle, three-quarter, and last document regions, with varied viewport heights
and scroll offsets. Every result is consumed through `black_box`, and the full
query set is validated before timing. The original
`preview_visible_blocks_10mb` single-query benchmark remains available as a
nanosecond-scale diagnostic, but it is not used for release regression
classification. The batch metric replaces that gate metric; it does not change
the 15% practical threshold, confidence-interval requirement, or structural
budgets.

## Sampling and Metrics

Criterion 0.8.2 uses ten samples, one second of warm-up, at least two seconds
of measurement, flat sampling, and no plots. Reports retain median (P50), mean
estimate, and lower/upper confidence bounds in nanoseconds.

Document throughput is explicit:

- constructors and physical save/Recovery report input bytes per second;
- insertion/deletion/replacement/history report edited bytes per second;
- snapshot and positional lookup report operations per second.

No byte rate is described as physical memory bandwidth unless the benchmark
actually scans or writes those bytes. Editor “layout preparation” timings do
not claim compositor pixel-present latency.

## Noise and Interpretation

Close unrelated heavy applications, retain one power configuration, and avoid
comparing runs made during thermal or energy-mode transitions. Treat changes
below roughly 2% as noise. A prospective release regression requires repeat
confirmation and both a practical delta (normally more than 15%) and
confidence evidence, or a failed deterministic structural budget.

The baseline ranks bottlenecks by measured wall time only among comparable
production operations. Before/after optimization claims must use identical
fixtures, seed, profile, machine, and benchmark definitions.

## Diagnostics

The `umark-ui/performance-diagnostics` feature, also available in debug builds,
provides per-owner counters for parse/search/highlight work, stale parse
completions, accepted generation/revision, visible Source lines, mounted Rich
and Preview blocks, layout entries, image bytes, and explicit full-document
materializations. It owns no global mutable state or document content.
Counter overflow/underflow is an error rather than a saturated or hidden
fallback. Release builds do not continuously collect expensive diagnostics.
