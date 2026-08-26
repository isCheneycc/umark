# Performance Budgets and Large-Document Policy

Umark treats performance as a set of measurable resource contracts. Timing
numbers are machine-specific; structural limits are product guarantees and run
in ordinary tests. The canonical baseline methodology is
`docs/PERFORMANCE_METHODOLOGY.md` and the immutable Step 14A reference is
`docs/PERFORMANCE_BASELINE.md`.

## Interaction Targets

On the current development machine, edit transaction start through visible
layout preparation targets P95 at or below 16 ms for ordinary documents and
33 ms for 10 MiB documents. The first usable Editor surface for 10 MiB targets
three seconds. These measurements end at model/layout preparation. They do not
claim compositor pixel-present latency.

The measurement uses 20 separate warm-up edits, 200 recorded edits, fixed seed
`0x554d41524b140002`, and reports P50/P95/P99. The Debug-only Developer →
Performance Lab exposes the same formal DocumentBuffer, Analysis Session,
Source layout planner, Rich projection/virtualization, and Preview planner.
It generates fixtures in memory and never logs document content.

## Structural Resource Contracts

### Source Editor

- One frame shapes visible physical lines plus six lines of overscan per edge.
- The shaped-line cache is hard-capped at 256 entries, even if a larger
  capacity is requested.
- Each production shaped-line input is capped at 20,000 source bytes. The
  derived retained shaped-input budget is therefore at most 5,120,000 source
  bytes plus fixed GPUI geometry overhead.
- A giant line uses an explicit degraded presentation; no invisible full-line
  shaped object is retained.
- Full Tree-sitter highlighting is capped at 2 MiB. Larger sources receive the
  observable `SourceTooLarge` plain-source disposition and remain editable.

### Rich Editor

- A frame mounts no more than 512 ordinary blocks plus at most one required
  offscreen composition block.
- A source block above 256 KiB uses the existing bounded interactive fallback.
- The editor retains one current Rich projection, not a projection history.
  Optimistic same-block edits rebuild only affected geometry; accepted parse
  reconciliation may conservatively rebuild the projection.
- Snapshot-local RenderNodeId values are never used across revisions.
- Pending reveal is resolved to viewport position and does not retain an extra
  historical projection or semantic tree.

### Preview

- A frame mounts at most 512 top-level blocks after pixel overscan.
- The measurement cache retains at most 2,048 fixed-size entries.
- Image state retains at most 32 images, 32 MiPixels, and two concurrent image
  requests per document.
- Paragraphs above 1 MiB, code above 2 MiB or 20,000 lines, tables above 20,000
  rows, and semantic blocks above 20,000 nodes use explicit bounded fallbacks.

### Background Work

- A Document Analysis Session owns one latest Parse intent. Debounced obsolete
  tokens are rejected before ParseJob creation; identical revision/options
  requests coalesce and accepted ParsedDocument data fans out through Arc.
- Source highlighting and search own one latest generation each. A queued job
  compares its generation before Tree-sitter or chunk scanning begins and
  reports `ObsoleteBeforeRun` when superseded.
- Work already executing may finish, but generation/revision/session guards
  reject obsolete, duplicate, foreign, and closed-session results.
- Full Comrak parsing remains the safe background fallback. Umark does not
  pretend a partial Comrak or tree-sitter-md dual-tree `InputEdit` is correct.

## Deliberate Non-Optimizations

UTF-8/UTF-16 conversion measured about 233 ns in Step 14A, so Step 14B adds no
conversion cache or second full document string. Comrak giant-table and
heading-heavy behavior remains a measured upstream/full-parse cost. Rich
accepted-parse reconciliation remains conservative when structure certainty
is unavailable.

## Memory Policy

Process RSS is recorded with `/usr/bin/time -l` and is not promoted to an
absolute release limit without multi-machine evidence. Structural entry,
source-byte, pixel, block, and concurrency ceilings are enforced now. `vmmap`
and `leaks` remain manual tools because attaching them reliably requires a
long-lived native process; no result is inferred when they were not run.

## Final Regression Policy

Step 14C's release performance gate compares eight high-impact Criterion
estimates with the accepted Step 14A baseline. A change within ±2% is treated
as timing noise. Timing fails only when the candidate is more than 15% slower
and its lower mean confidence bound is above the baseline upper bound; an
initial timing failure is repeated before rejection. Structural-budget tests
remain deterministic and fail immediately.

The deterministic soak uses checked, per-coordinator ticket identities for
Parse, Highlight, Search, image, Save, watcher, and attachment lanes. Search
also keeps its generation high-water across clear. Obsolete, duplicate,
foreign, and closed-session completions cannot become current merely because
their generation/revision numbers match. See `docs/STABILITY_AND_SOAK.md` for
the fixed seed, scenario counts, and release entry points.
