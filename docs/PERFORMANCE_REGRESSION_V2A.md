# Step 16C-V2A Source-Map Performance Attribution

## Outcome

The V2A source-map timing concern is resolved as:

```text
Historical environment drift; paired source-equivalent comparison passed.
```

The three-round B mean is 3.01% slower than A, well below the unchanged 15%
practical threshold. The direction also reverses in round 3 and the complete
A/B run envelopes overlap, so the measurements do not show a stable
candidate-specific regression. The Step 14 baseline, gate threshold,
confidence rule, benchmark, and structural budgets were not changed.

## Exact candidates and source audit

- A — V2A baseline:
  `c9ee48684b0594e5b60168b8f7517fefa8f262fd`
- B — final V2B-1 implementation:
  `7848dffbea7337c9827bda0c15573e6c9efe4f16`

The A-to-B range does not change `Cargo.toml`, `Cargo.lock`,
`umark-markdown`, `umark-document`, `umark-render-model`, or the source-map
benchmark. V1G changes Rich activation intent; V2B-1 changes shared theme,
Rich layout, and Native Preview geometry. This source audit supports, but does
not replace, the controlled measurements below.

## Method

All six measurements ran in one local time window with Rust 1.97.1, the macOS
14.0 deployment target, the same locked dependency graph, and the same
`markdown/markdown_source_map_queries` Criterion case. A and B used detached
source trees and independent target directories:

```text
A source: /private/tmp/umark-perf-v2b-a
A target: /private/tmp/umark-perf-v2b-target-a
B source: /Users/cheney/Documents/ai/umark
B target: /private/tmp/umark-perf-v2b-target-b
```

Each round used five seconds of warm-up, ten seconds of measurement, and 50
samples. The interleaving order was A1/B1, B2/A2, A3/B3. No full build or
unrelated benchmark ran between paired samples.

## Results

Values are Criterion mean estimates; brackets contain the mean confidence
interval.

| Round | A | B | B vs A |
|---:|---:|---:|---:|
| 1 | 264.672 us [260.324, 269.147] | 274.631 us [269.886, 279.826] | +3.76% |
| 2 | 248.405 us [244.823, 252.638] | 267.577 us [264.217, 271.263] | +7.72% |
| 3 | 256.840 us [252.758, 261.250] | 250.867 us [246.933, 255.152] | -2.33% |
| Three-round arithmetic mean | 256.639 us | 264.358 us | **+3.01%** |

The unchanged historical Step 14 source-map baseline is 239.263 us
[238.262, 240.315]. A is +7.26% and B is +10.49% relative to that historical
mean. Both move in the same direction, while B remains below 15% and differs
from contemporaneous A by only 3.01%. The earlier single V2A result of +21.12%
did not reproduce as a stable B-over-A effect.

The run-to-run ranges overlap:

```text
A means: 248.405–264.672 us
B means: 250.867–274.631 us
```

This is evidence of time-dependent local variation, not permission to weaken
the gate. A future B result that is stably more than 15% slower than a paired A
and satisfies the existing confidence rule must still block release.

## Evidence

Raw Criterion estimates and command logs are retained at:

```text
/private/tmp/umark-perf-v2b-results/
```

The directory contains `a1` through `a3` and `b1` through `b3` estimate JSON
and log pairs. The historical baseline remains unchanged at:

```text
benchmarks/baselines/step15d-paired-preview-batch/summary.tsv
```

No RC3, Tag, Release, performance rebaseline, or Step 16D action was taken.
