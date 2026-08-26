# Stability and Soak Testing

Step 14C provides deterministic, release-mode repetition for the editor,
session lifecycle, background-result coordinators, persistence, attachments,
and Quick Look. It adds no product feature and never reads or modifies a user
document. Runtime fixtures are generated in memory or under uniquely named
temporary directories.

## Entry Points

```text
./scripts/run-stability-soak.sh --quick [--seed <u64>]
./scripts/run-stability-soak.sh --full  [--seed <u64>]
./scripts/run-performance-gate.sh
./scripts/run-release-regression.sh
```

The default seed is decimal `6074588837589286915`
(`0x554d41524b140003`). Every failure prints the seed and the failing stage.
`--quick` runs 1,000 edits over 1 MiB, 200 edits over 10 MiB, and three
FFI/Quick Look repetitions. `--full` runs the accepted 10,000/2,000 edit
counts and ten repetitions. Neither mode runs indefinitely.

The scripts require rustup Rust 1.97.1 on `aarch64-apple-darwin`, set minos
14.0, use the locked graph, disable Cargo network access, and fail nonzero.
Successful repeated Apple probes show only their F1 summaries; complete
per-repetition logs are retained under the ignored
`target/stability-soak/` directory and are printed in full on failure.

## Deterministic Edit Soak

The formal `DocumentBuffer` receives inserts, deletes, replacements,
directional selection replacements, Chinese, Emoji, CRLF, headings, inline
formatting, and list-marker edits. Operations are selected from the fixed
seed and valid current line spans, so every edit starts and ends on a UTF-8
boundary.

All edits use the production transaction/history path. External anchors are
migrated through edit, undo, and redo transforms and checked against the
current byte length. Intermediate undo/redo verifies the actual current
history unit; after all operations, complete undo restores the exact initial
bytes and complete redo restores the exact final bytes. Failure diagnostics
report seed, operation, stage, and lengths without dumping a 1 MiB or 10 MiB
document into logs.

## Session and Persistence Soak

The full accepted run covers:

- 1,000 mode switches, 1,000 tab switches, and 500 Outline reveals;
- 500 Find Next/Previous operations;
- 100 explicit save plus 100 autosave cycles, 100 self-save classifications,
  100 clean reloads, and 100 dirty conflicts;
- 100 Recovery write/list/remove cycles;
- 100 Rename plus 100 Move operations in temporary directories;
- 100 Copy/Move/Reference attachment imports with bounded collision handling;
- 100 Quick Look payload renders in one Rust FFI process and 100 repeated
  renders in the Swift payload probe.

No fixture path points outside a generated temporary directory. Tests remove
their exact temporary roots only after successful assertions.

## Background Result Ordering

Parse, Highlight, Search, image-import, Save, watcher, and attachment work is
prepared in rapid generations and completed in reverse or otherwise hostile
order. Tests assert latest-only acceptance, duplicate rejection, closed-
session rejection, bounded pending state, and exact save-point behavior.

Step 14C also closes two identity gaps found while constructing the soak:

- Search tickets now carry a checked coordinator identity and preserve a
  generation high-water mark across `clear()`. A completion from another
  coordinator or from before clear can never alias a fresh request.
- Syntax tickets now carry a checked coordinator identity. Equal generation
  and revision values from another session are classified as foreign before
  stale/duplicate processing.

Atomic identity exhaustion panics visibly instead of wrapping and reusing an
old identity. These changes strengthen existing stale-result semantics; they
do not relax cancellation, revision, or document-identity checks.

## Quick Look Soak

The Rust FFI soak performs 100 successful renders that rotate ordinary
Unicode Markdown, inert malicious HTML/links, exactly 32 image references,
and an empty document. It then verifies exact 10 MiB success, 10 MiB + 1
rejection, invalid UTF-8 rejection, and that every owned payload/error buffer
is freed.

The Swift payload probe performs its formal schema/CID assertions and then
100 more renders. The full script repeats FFI, payload, Core, and Finder
Extension gates ten times. The Finder result remains
`localImages=placeholder network=disabled`; Step 14C never broadens filesystem
or network authority.

An optimized FFI soak process containing Cargo's test harness peaked at
153,649,152 bytes maximum RSS during 103 renders. This is bounded evidence for
the repeated Rust payload path, not a claim about a live Finder Extension
process. Live extension RSS, `vmmap`, and `leaks` remain manual QA.

## Performance and Release Gates

The performance gate runs eight key Criterion scenarios plus deterministic
Source, Rich, and Preview resource-budget tests. It compares against the
accepted Step 14A mean and confidence interval. A change within ±2% is noise;
a timing failure requires both a greater-than-15% regression and a candidate
lower confidence bound above the baseline upper bound. An initial timing
failure is repeated before the gate fails. Structural-budget failure is
immediate.

The release regression script validates locked GPUI and internal dependency
identity, runs all Workspace tests in release mode, compiles every Workspace
benchmark target, and runs FFI, QLPayload, QLCore, and QLFinderAuto. It never
creates a DMG, signs for distribution, notarizes, publishes, or pushes.

## Accepted Result

The fixed-seed full run on 2026-08-26 completed with
`StabilitySoakF1`: 1 MiB/10 MiB exact undo/redo, every session/background
scenario, and all ten FFI/Quick Look repetitions passed. The release Workspace
gate passed 1,175 tests with 14 explicit soak/diagnostic tests ignored by the
ordinary runner; the ignored full soak tests were run separately and passed.

Manual Performance Lab interaction, live AppKit/Extension memory tools, and a
physical macOS 14 machine remain pending. Automated evidence must not be
relabeled as those manual results.
