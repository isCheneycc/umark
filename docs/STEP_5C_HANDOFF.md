# Step 5C Handoff: Revision-aware Parse Service

## Status

Step 5C is accepted. The complete release-sensitive quality gate passed on
2026-08-21 before the independent Step 5C commit was created.

- Baseline SHA: `16c4b230b89804660029ef8114c37f626e38feff`.
- Baseline subject:
  `feat(markdown): add CommonMark GFM parser and source maps`.
- Planned completion subject:
  `feat(markdown): add revision-aware parse service`.
- After that commit exists, resolve its completion SHA from a checkout
  containing this document with:

  ```bash
  git log -1 --format=%H -- docs/STEP_5C_HANDOFF.md
  ```

A commit cannot embed its own final ID. The path-based lookup above is the
normative completion-SHA mechanism.

## Service boundary

Step 5C wraps the Step 5B synchronous whole-snapshot parser in an
executor-neutral job protocol. The production flow is:

```text
DocumentBuffer::committed_snapshot()
    -> ParseCoordinator prepares or coalesces a request
    -> caller-selected background executor runs ParseJob::run()
    -> ParseCompletion returns to the document-session coordinator
    -> explicit acceptance or stale/duplicate rejection
```

The Markdown crate still has no GPUI, Tokio, timer, permanent thread,
filesystem, or document-mutation dependency. No Comrak public value, arena
lifetime, Ropey type, `DocumentBuffer`, source borrow, or complete source
`String` is retained by the coordinator.

## Public protocol

The Step 5C API consists of:

- `ParseGeneration`, a checked monotonic request identity;
- `ParseTicket`, the generation/revision identity handed to the caller;
- `ParseJob`, which owns a committed `DocumentSnapshot` and
  `MarkdownOptions`, is `Send + 'static`, and runs synchronously;
- `ParseCompletion`, which owns the ticket and an Arc-backed successful
  `ParsedDocument` or `MarkdownError`, is cheaply cloneable for duplicate
  delivery, and is `Send + Sync`;
- `ParseCoordinator`, one per document session, which prepares/coalesces
  requests and classifies completions;
- `ParsePreparation`, which distinguishes a new schedulable job from an exact
  coalesced ticket;
- explicit `ParseAcceptance` values, including `Accepted`,
  `ForeignCoordinator`, `StaleGeneration`, `StaleRevision`, and `Duplicate`;
- ticket-guarded `ParseInvalidation` results; and
- typed `ParseCoordinatorError` plus observable `AcceptedParseError` state.

Use the exact public names and signatures exported by the completed crate as
the source of truth. This handoff describes their behavioral contract rather
than creating an application scheduler API.

## Identity, coalescing, and acceptance invariants

`DocumentRevision` remains the document core's technical text-state identity;
only snapshots with committed-text provenance may enter this service.
`ParseGeneration` is a separate coordinator-local request identity and uses
checked increment rather than wrapping. The coordinator binds to the first
snapshot's opaque `DocumentIdentity`, rejecting another document and any
revision regression atomically before request state changes.

An exact request coalesces only when the snapshot revision and
`MarkdownOptions` equal the still-valid latest request. Changed revisions,
changed options, and an invalidated latest request create a new generation and
job. Coalescing is not a time debounce.

Only a completion matching both latest requested generation and latest
requested revision may become current. Out-of-order successes and errors are
stale, a foreign coordinator origin is rejected, and redelivery is duplicate.
An accepted latest error remains visible but does not erase the last accepted
successful `ParsedDocument`. The coordinator retains no snapshot or full
parse-input string to enforce these rules.

## Composition and ownership invariants

Production callers must obtain input through
`DocumentBuffer::committed_snapshot()`. Active composition returns
`CompositionInProgress`, so the normal path cannot create a formal job for
transient marked text. The coordinator additionally validates the snapshot's
read-only committed-text provenance before mutating its state, so deliberately
passing a transient plain `snapshot()` fails with a typed error as well.

When a session enters composition with a previously scheduled job still in
flight, the session owner passes that ticket to the guarded invalidation API.
The late completion is then stale and cannot change last-good state. The
coordinator does not observe or mutate `DocumentBuffer` directly.

The owned snapshot, options, revision, and generation move into a job. Tests
may use `std::thread::spawn(move || job.run())` to prove `Send + 'static`, but
production code does not fix `std::thread` or any other executor. The parser's
single temporary source allocation and Comrak arena are destroyed before the
owned completion returns.

## Required scenario coverage

The completed Step 5C suite must cover:

- same revision plus same options coalescing;
- changed revision and changed options producing new jobs;
- cross-document preparation and revision regression failing atomically;
- cross-coordinator completion and invalidation returning explicit foreign
  classifications even when numeric revision/generation values match;
- generation overflow returning an error without wrapping;
- `ParseJob: Send + 'static` and `ParseCompletion: Send + Sync`;
- a worker-thread job whose returned `ParsedDocument` remains valid;
- active composition preventing job creation at the committed-snapshot gate;
- deliberate transient-snapshot preparation failing atomically without
  advancing generation or changing the latest request;
- entering composition invalidating an in-flight ticket, making its later
  completion stale while preserving last-good state;
- revisions 1, 2, and 3 completing in order `2 -> 1 -> 3`, with only 3
  accepted;
- an older error arriving after revision 3 success without replacing it;
- an accepted latest error retaining the last-good successful result;
- duplicate completion delivery having no state effect;
- 20 rapid committed edits completed in shuffled order, with only the final
  revision's render document/outline accepted and no old heading rollback;
- a dynamic 10 MiB snapshot parsed on a worker and accepted;
- an obsolete 10 MiB completion rejected without a coordinator-side source
  copy; and
- unchanged GPUI revisions, internal crate graph, and Rust/Swift FFI F1.

No machine-sensitive timing threshold or large committed fixture is used.

## Validation record

Every command below returned exit code 0. Observed acceptance results:

- Step 5C Markdown tests: 52 passed, 0 failed; 16 are Parse Service tests.
- Workspace tests: 221 passed, 0 failed (96 document, 17 FFI, 52 Markdown,
  13 render model, and 43 source editor).
- Worker ownership assertions: `ParseJob: Send + 'static`,
  `ParseCompletion: Send + Sync + 'static`, and coordinator thread-safety
  passed; a real `std::thread` returned an owned parse.
- Out-of-order revisions 1/2/3 completed `2 -> 1 -> 3`: revisions 2 and 1
  were `StaleRevision`; only revision 3 was accepted.
- Rapid 20-edit shuffled completion: exactly one acceptance, with revision,
  render title, and outline from Heading 20.
- Latest accepted error advanced accepted revision while retaining last-good;
  an older error changed no state, and a later success cleared the error.
- Cross-document snapshot, foreign-coordinator completion/invalidation, and
  retained revision regression were rejected atomically.
- Composition gate, deliberate transient snapshot rejection, and in-flight
  ticket invalidation all passed without publishing marked text.
- Duplicate completion redelivery was `Duplicate` and shared its immutable
  parse tree rather than deep-cloning it.
- Dynamic 10 MiB jobs completed on worker threads; the latest result was
  accepted and the obsolete result was rejected as `StaleRevision` without a
  coordinator-side input snapshot/String.
- Rustdoc with warnings denied: passed.
- GPUI revision check: passed with both locked revisions unchanged.
- Exact internal crate graph: unchanged 15-package graph passed.
- FFI result: exactly `F1`.
- FFI artifacts: static library arm64; Swift Probe arm64, platform macOS,
  `minos 14.0`.

## Verification commands

Run with the official rustup Rust 1.97.1 toolchain and release-sensitive
macOS 14 environment:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"

git status --short
git rev-parse HEAD
rustup run 1.97.1 rustc --version --verbose
rustup run 1.97.1 cargo --version
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh
rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-markdown --locked
rustup run 1.97.1 cargo tree -p umark-ffi --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-markdown --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-markdown --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```

## Dependency and release result

Step 5C adds no dependency and no internal crate edge.
`umark-markdown` continues to use exact Comrak 0.54.0 with default features
disabled, thiserror 2.0.20, `umark-document`, and the zero-dependency
`umark-render-model`. The exact GPUI revisions and macOS 14 release boundary
must remain unchanged.

Observed result: locked metadata and both dependency-tree checks passed;
Comrak resolved features remain empty, GPUI pins are unchanged, and the
macOS 14 FFI regression returned exactly `F1`.

## Known limitations

Step 5C deliberately does not provide:

- a real 40–80 ms debounce timer;
- hard or cooperative cancellation of a running parse;
- a production executor, task queue, or thread pool;
- GPUI notification, Workspace tabs, or document-session shutdown wiring;
- incremental parsing or stable cross-revision node identity;
- file I/O, autosave, editing, Undo, Preview rendering, or Rich Editor
  reconciliation.

Superseded work may run to completion, but its completion must be rejected by
generation/revision identity. Workspace may later avoid launching obsolete
work or add cooperative cancellation without relaxing this rule.

## Files and next step

Step 5C updates the Markdown parse-service implementation and exports, the
document snapshot's read-only committed provenance and opaque document
identity, its targeted tests, `docs/IMPLEMENTATION_STATUS.md`, and these three
documents:

- `docs/PARSE_SERVICE.md`;
- `docs/adr/012-revision-aware-parse-service.md`; and
- `docs/STEP_5C_HANDOFF.md`.

The protected untracked `Umark v0.1 剩余开发总执行计划.md` is not part of the
commit.

The independent commit uses subject
`feat(markdown): add revision-aware parse service`. Execution stops after that
commit. Step 6A Theme is the next plan step, but **Step 6 is not executed in
this run**.
