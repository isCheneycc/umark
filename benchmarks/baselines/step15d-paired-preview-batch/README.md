# Step 15D Paired Release-Gate Baseline

This minimal summary is the durable release-gate projection of the full
source-equivalent baseline generated from Step 15D commit
`a651ae53e8e970e324f21cff9f0011f99026cb8b` with the benchmark-only
`preview_visible_blocks_batch_10mb` patch from
`fe5be7f63e69608961fad89ace1e91a0ae52253c` applied.

The full 72-scenario raw run was created on 2026-08-26 at:

```text
/tmp/umark-perf-step15d/target/performance-results/20260826T180600Z-a651ae53e8e9-baseline
```

`summary.tsv` contains only the eight metrics consumed by
`scripts/run-performance-gate.sh`; its values are copied exactly from that
full run. The original Step 14 baseline remains unchanged. This batched metric
replaces the roughly 36 ns single-query Preview timing only for the formal
release gate. The original microbenchmark remains a diagnostic.

The practical regression rule remains greater than 15% plus separated mean
confidence intervals. Structural budgets remain mandatory. This file is
measurement evidence, not permission to weaken or rewrite a product path.
