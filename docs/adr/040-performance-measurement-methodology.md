# ADR 040: Performance Measurement Methodology

- Status: Accepted
- Date: 2026-08-26

## Context

Umark already has correctness, FFI, Quick Look, dependency, and deployment
gates, but it lacked a reproducible way to distinguish large-document costs
from intuition or one-off stopwatch readings. Production dependency identity,
renderer boundaries, source losslessness, and sandbox policy cannot be changed
merely to make a benchmark convenient.

## Decision

Use Criterion 0.8.2 only as an exact, development-only dependency with default
features disabled and `cargo_bench_support` enabled. Seven existing crates own
independent `harness = false` targets. A shared test-support module generates
deterministic runtime fixtures without creating a Workspace member or a normal
production edge.

Runs are locked, offline, optimized, arm64, minos 14.0, and isolated in unique
ignored target/result directories. Metadata binds every result to the commit,
dirty diff, seed, machine, OS, toolchain, SDK, memory, and available power
configuration. Raw Criterion envelopes are retained; summaries never replace
them.

Benchmark names describe the exact production boundary. Setup is excluded
unless construction is the subject. Stale acceptance does not include the
expensive job it rejects. Byte throughput is reported only for the bytes a
scenario logically constructs, edits, or writes; positional operations use
operations per second. Timing remains machine-specific.

Add low-cost, opt-in, per-owner performance diagnostics. They contain counts
and identities, never document content, image bytes, or unsynchronized global
mutable state. Misbalanced counters fail observably.

## Consequences

- Baselines can be regenerated and compared without network access or user
  files.
- Criterion and its support subtree do not enter release artifacts, FFI, or
  Quick Look.
- Fixture or benchmark-boundary changes require a fresh baseline; historical
  result directories remain immutable.
- Nanosecond targets require current-machine evidence and cannot be advertised
  as cross-machine guarantees.
- Step 14B optimization choices must cite the measured top five and preserve
  all correctness and safety gates.

## Rejected Alternatives

- Debug-profile timing: unrepresentative of release execution.
- Stored 10 MiB fixtures: unnecessary repository weight and possible user-path
  leakage.
- Wall-clock labels without confidence intervals: insufficient to separate
  noise from practical change.
- Global telemetry enabled in release: needless cost and ownership ambiguity.
- A synthetic second editor/parser implementation: it would measure the wrong
  architecture.
