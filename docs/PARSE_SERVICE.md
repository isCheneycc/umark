# Revision-aware Parse Service

`umark-markdown` exposes an executor-neutral protocol for moving a committed
document snapshot to a background worker and safely returning its parse
result. The protocol solves job identity, revision identity, request
coalescing, and stale-result rejection. It does not select or run an executor.

The intended call path is:

```text
DocumentBuffer::committed_snapshot()
    -> ParseCoordinator::prepare(snapshot, options)
    -> ParsePreparation
       |-- Coalesced(ParseTicket): no new work
       `-- Scheduled(ParseJob): owned, Send + 'static
           -> caller-selected background executor
           -> ParseJob::run() (synchronous)
           -> ParseCompletion (owned, Send + Sync)
           -> ParseCoordinator acceptance/classification
```

The Workspace or GPUI layer may later place the job on its own background
executor and notify the UI after classification. `umark-markdown` has no GPUI,
Tokio, timer, filesystem, or document-mutation dependency.

## Committed-snapshot gate

A production parse request starts at the document core's composition gate:

```rust
let snapshot = document.committed_snapshot()?;
let prepared = coordinator.prepare(snapshot, options)?;
```

While an IME composition is active, `committed_snapshot()` returns
`CompositionInProgress`; no formal `ParseJob` is prepared. As a second,
fail-fast boundary, `ParseCoordinator::prepare` checks the snapshot's read-only
committed-text provenance and rejects an ordinary `DocumentBuffer::snapshot()`
captured during composition. A caller mistake therefore cannot publish
transient marked text as a formal parse job.

The document-session owner also ticket-invalidates any in-flight request when
it enters composition or closes/replaces the session. The coordinator does not
own `DocumentBuffer` and cannot observe that lifecycle transition itself.
Invalidation makes a late completion `StaleGeneration`, preserves last-good
state, and ensures the next eligible committed request receives a fresh
generation rather than coalescing with the invalidated job.

The coordinator never owns or accepts a `DocumentBuffer`. A prepared job owns
the immutable `DocumentSnapshot`, so later document edits cannot change the
job's input.

## Core values and ownership

The service uses five core identity and transport concepts:

- `ParseGeneration` is a coordinator-local, monotonically increasing request
  identity. It is not a document revision and uses checked arithmetic.
- `ParseTicket` identifies the generation and revision of the committed
  snapshot associated with one prepared request and is bound to the issuing
  coordinator. It lets the caller correlate scheduling and completion without
  retaining document text.
- `ParseJob` owns its committed snapshot and `MarkdownOptions`, together with
  the ticket identity. It is `Send + 'static`, and `run()` synchronously calls
  the Step 5B whole-snapshot parser.
- `ParseCompletion` owns the ticket identity and an Arc-backed successful
  `ParsedDocument` or `MarkdownError`. It is cheaply cloneable for real
  duplicate delivery and is `Send + Sync`; neither a Comrak arena nor a source
  borrow escapes into it.
- `ParseCoordinator` records only request/acceptance metadata and the last
  accepted successful `ParsedDocument`. It does not retain a full Markdown
  `String`, Ropey value, source borrow, or mutable document.

Supporting public values make every state transition observable:

- `ParsePreparation` distinguishes a newly scheduled job from a coalesced
  ticket;
- `ParseAcceptance` classifies accepted, foreign, stale, and duplicate
  completions;
- `ParseInvalidation` reports ticket-guarded invalidation outcomes;
- `ParseCoordinatorError` rejects transient, foreign-document, regressed, or
  generation-exhausted preparation atomically; and
- `AcceptedParseError` retains the ticket and error for the latest accepted
  failure while the last successful document remains available.

`ParseJob::run()` is synchronous by design. Tests may prove the ownership
boundary with `std::thread::spawn(move || job.run())`, but production code in
this crate neither creates a thread nor prescribes an async runtime.

## Generation and revision are different identities

`DocumentRevision` identifies a technical document text state. It comes
directly from `umark-document`; the parse service does not introduce a second
raw revision counter. Parse jobs accept only snapshots whose provenance says
that state contains committed text. Composition updates may advance the live
buffer revision without producing such a snapshot.

`ParseGeneration` identifies the latest parse request in one document
session. It changes when the same revision is reparsed under different
options, and it can invalidate an older request even if that older job is
still running. Generation overflow returns an explicit error; it never wraps.

The coordinator also binds to the first successfully scheduled snapshot's opaque
`DocumentIdentity`. Independent documents commonly share revision numbers, so
later requests from another document are rejected before coalescing or
generation allocation. A retained snapshot older than the latest requested
revision is likewise rejected rather than promoted into a newer generation.

Ticket origin, revision, and generation are checked in that order when a
completion returns:

```text
different coordinator origin                  -> ForeignCoordinator
non-latest document revision                  -> StaleRevision
same revision but non-latest/invalid generation -> StaleGeneration
already accepted exact latest completion      -> Duplicate
exact unsettled latest completion              -> Accepted
```

The classification result is explicit (`Accepted`, `ForeignCoordinator`,
`StaleGeneration`, `StaleRevision`, or `Duplicate`). A foreign, stale, or
duplicate completion cannot replace current state, even when it contains a
successful parse.

## Exact request coalescing

Preparing an exact repeat of the current latest request coalesces when all of
the following remain true:

- the committed snapshot has the same `DocumentRevision`;
- `MarkdownOptions` compare equal; and
- the preceding request is still the coordinator's latest valid request.

Coalescing reuses that request identity and does not allocate another
generation or another schedulable parse job. A changed revision, changed
options, or explicitly invalidated latest request creates a new checked
generation and a new job.

This is identity coalescing, not time-based debounce. The future Workspace or
GPUI integration owns the 40–80 ms input timer because only that layer knows
document focus, tab lifetime, UI scheduling, and user-input cadence.

## Acceptance and last-good result

Only the latest generation for the latest requested revision may be accepted.
This remains true when jobs finish out of order. For jobs prepared from
revisions 1, 2, and 3, a completion order of `2 -> 1 -> 3` rejects the first
two and accepts only revision 3.

An accepted successful completion becomes the coordinator's last-good parsed
document and records its accepted revision. An accepted latest error remains
observable to the caller, but it does not erase the last-good successful
document. A later error from an older generation is stale and likewise cannot
change either current identity or last-good state. The UI may decide how to
surface the latest error, but data loss is never the parse service's default.

Delivering the same completion again is `Duplicate` and has no state effect.
The coordinator does not infer success from arrival order and never silently
accepts a result after its request identity ceased being latest.

## Memory and threading boundary

The job owns a cheap immutable Rope-backed snapshot. The Step 5B parser makes
its single documented O(n) source allocation inside `ParseJob::run()`, copies
all returned state into owned Umark models, and destroys that source `String`
and Comrak arena before completion. The coordinator retains neither parse
input nor a second complete source string.

This boundary supports a dynamically generated 10 MiB snapshot without a
hard time threshold: a worker can parse it, send the owned completion back,
and the coordinator can accept or reject it using identity metadata alone.
An obsolete 10 MiB completion is dropped as stale rather than installed.

## Deliberate limits

Step 5C does not implement:

- a real timer or input debounce;
- hard cancellation of a running Comrak parse;
- a production thread pool or task executor;
- GPUI notification, Workspace tabs, or session lifetime management;
- file I/O, autosave, document mutation, Undo, or composition mutation;
- incremental parsing or cross-revision node reconciliation;
- Preview rendering or Rich Editor reconciliation.

Hard cancellation is intentionally absent. Work already running may finish,
but generation and revision checks make its completion harmless. Future
Workspace integration may avoid scheduling superseded jobs or add cooperative
cancellation without weakening the acceptance rule.

Step 5C is the final executed step in this development run. Step 6 is the next
planned area, but it is not entered as part of this step.
