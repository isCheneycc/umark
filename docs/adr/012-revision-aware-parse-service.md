# ADR 012: Revision-aware, Executor-neutral Parse Service

## Status

Accepted on 2026-08-21 by Step 5C. The complete verification record is in
`docs/STEP_5C_HANDOFF.md`; resolve the immutable completion commit with
`git log -1 --format=%H -- docs/STEP_5C_HANDOFF.md`.

## Context

Step 5B established a synchronous `parse_snapshot` boundary that consumes an
immutable committed `DocumentSnapshot` and returns a fully owned,
`Send + Sync` `ParsedDocument`. That parser deliberately knows nothing about
UI scheduling. A future Workspace can therefore move parsing off the UI
thread, but asynchronous completion introduces a correctness risk: an older
parse can finish after a newer edit and overwrite the newer document model.

IME composition creates a second risk. A normal snapshot may include transient
marked text whose technical revision does not represent an eligible committed
parse state and must not enter the formal parse pipeline.

Umark needs one small protocol that makes these states observable without
coupling the Markdown core to GPUI, Tokio, a permanent OS thread, or a full
source-string cache.

## Decision

`umark-markdown` provides an executor-neutral parse service built from
`ParseGeneration`, `ParseTicket`, `ParseJob`, `ParseCompletion`, and
`ParseCoordinator`.

The caller first obtains `DocumentBuffer::committed_snapshot()`, then asks one
document-session coordinator to prepare a request. A newly prepared
`ParseJob` owns the snapshot and `MarkdownOptions`, is `Send + 'static`, and
executes the existing parser synchronously through `run()`. The caller chooses
where to run it. The resulting owned `ParseCompletion` is `Send + Sync` and is
returned to the same coordinator for explicit classification and acceptance.

The coordinator owns no `DocumentBuffer`, Rope, Comrak arena, source borrow,
or complete Markdown `String`.

## Why executor-neutral

Executor choice belongs to the application layer. GPUI owns UI lifecycle and
notification; a command-line or test caller may prefer a direct call or a
standard thread; future platforms may choose another executor. Keeping a
synchronous job protocol allows all of them to share the same identity and
stale-result guarantees.

The Markdown crate therefore does not depend on GPUI or Tokio and does not
create one permanent OS thread per document. This preserves the existing
crate graph, keeps Quick Look and FFI linkage free of UI/runtime dependencies,
and makes ownership testable with `std::thread::spawn` without fixing that
choice in production.

## Generation versus DocumentRevision

`DocumentRevision` is the document core's identity for a technical text
state. The service uses that exact type and does not copy it into an unrelated
`u64` model. Only snapshots with committed-text provenance may enter a job;
transient composition may advance the live buffer revision without creating a
committed parse request.

`ParseGeneration` is a coordinator-local request identity. A new options set
can require another generation at the same revision, while multiple revisions
always require distinct requests. Its monotonic increment is checked; overflow
returns an explicit error rather than wrapping.

Both identities are necessary: revision prevents old content from becoming
current, and generation prevents an earlier request for the same content from
overwriting a later options request or invalidation. In addition, an opaque
process-local `DocumentIdentity` prevents independent documents with the same
revision from sharing one coordinator accidentally.

## Stale-result strategy

The coordinator records the latest requested generation and revision and
binds itself to the first scheduled snapshot's document identity. A completion
is classified explicitly as `Accepted`, `ForeignCoordinator`,
`StaleGeneration`, `StaleRevision`, or `Duplicate`.

Only a completion matching its coordinator origin and both latest identities
can be accepted. Revision mismatch takes precedence over generation mismatch;
an older revision is `StaleRevision`, while an older same-revision options
request is `StaleGeneration`. Older successes and errors have no state effect.
Re-delivery of an already accepted exact completion is a duplicate. Thus
arrival order can never choose the current parse result; request identity
does.

The rule is deliberately stronger than comparing only revisions. It covers
reparsing the same snapshot with changed options and explicit invalidation.

## Exact request coalescing

The coordinator coalesces a request only when its snapshot revision and
`MarkdownOptions` exactly equal the still-valid latest request. Coalescing
reuses the latest ticket and does not issue a new job or generation.

A changed revision, changed options, or invalidated latest request creates a
new checked generation. A different document identity or a regressed snapshot
revision is a typed, atomic error rather than a new request. No fuzzy option
comparison and no source-content hash is used. The coordinator does not retain
source text to decide equivalence.

## Composition gate

The formal flow begins with `DocumentBuffer::committed_snapshot()`. Active
composition causes `CompositionInProgress`, so the normal call path never
receives a snapshot. The document snapshot also exposes only its read-only
committed-text provenance, and `ParseCoordinator::prepare` checks it before
changing generation state. A normal transient `snapshot()` passed by mistake
is rejected with a typed error and cannot create a job.

Because the coordinator deliberately does not retain or observe a mutable
buffer, the document-session owner invalidates its current ticket when
composition begins or the session is closed/replaced. Any already running job
may finish, but its completion is then stale. This lifecycle signal is not
hard cancellation.

This keeps each ticket's `DocumentRevision` aligned with the committed
snapshot actually requested and prevents provisional IME text from becoming a
durable render/outline result without exposing Ropey or permitting callers to
forge snapshot provenance.

## Error-result policy

An accepted latest error is returned explicitly so the application can show
it. It does not erase the coordinator's last accepted successful
`ParsedDocument`. A stale error is rejected like any other stale completion.

Retaining last-good state gives the UI a usable prior model while keeping the
new failure observable. The application may explicitly choose a different
presentation policy; the core service does not silently replace success with
absence.

## No hard cancellation in Step 5C

Step 5C does not interrupt a Comrak parse already running. Rust ownership and
an executor-neutral API make universal hard cancellation impractical without
introducing runtime policy into the Markdown core. Superseded work may finish,
but its completion is harmless because generation and revision checks reject
it.

Future application code may avoid launching coalesced work, defer jobs with a
timer, or add a cooperative cancellation token. None of those optimizations
may weaken the mandatory acceptance checks.

## Future Workspace debounce integration

Workspace/GPUI will own the 40–80 ms input debounce timer. When the timer fires,
it will request a committed snapshot, call the coordinator, schedule a newly
returned job on its background executor, and classify the completion on the
document session. Focus changes, tab closure, notification, and executor
lifetime remain application responsibilities.

The coordinator's exact coalescing remains useful beneath that timer, but it
is not itself a clock or debounce implementation.

## Consequences

- Old success or error completions cannot overwrite a newer revision.
- Same-revision option changes are distinguished from older requests.
- Parse input and result ownership can safely cross a worker boundary.
- Comrak arenas and temporary source strings remain confined to `run()`.
- The coordinator retains identity metadata and last-good parsed state, not a
  second document copy.
- Composition is rejected before job construction.
- Runtime, UI, timer, and cancellation policy stay outside the Markdown crate.
- Superseded jobs may consume CPU until they finish; correctness does not
  depend on stopping them.

## Rejected alternatives

### Depend on GPUI or Tokio in `umark-markdown`

Rejected because it reverses the crate boundary, constrains non-UI consumers,
and expands the release/FFI dependency graph.

### Spawn one permanent OS thread per document

Rejected because thread lifetime, resource policy, and document-session
shutdown belong to the application executor.

### Accept the last completion to arrive

Rejected because completion order is unrelated to document freshness.

### Compare only `DocumentRevision`

Rejected because changed Markdown options or explicit request invalidation can
produce multiple requests for one revision.

### Retain the full source string in the coordinator

Rejected because the immutable snapshot already owns the parse input and the
Step 5B parser's one O(n) materialization is deliberately scoped to `run()`.

### Parse transient composition snapshots

Rejected because provisional marked text is not a committed document revision
and can disappear without a committed transaction.

### Treat latest failure as deletion of last-good state

Rejected because it destroys a usable accepted model while obscuring the
distinction between parse failure and absence of prior success.

## Status and next decision

This accepted decision governs Step 5C. All release-sensitive gates passed;
execution stops after the independent Step 5C commit. Step 6 is the next plan
area, but it requires a later execution request.
