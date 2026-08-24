# ADR 021: Document Analysis and Outline Coordination

## Status

Accepted by Step 9B after implementation and the independent automated gate.
The verification record belongs in `docs/STEP_9B_HANDOFF.md`.

## Context

Step 5B produces one owned `ParsedDocument` containing a renderer-neutral
`RenderDocument`, source maps, a hierarchical Outline, and diagnostics. Step
5C adds `ParseCoordinator`, whose generation and revision checks safely move
a committed snapshot through a caller-selected background executor. Step 9A
adds a native Preview that consumes `Arc<RenderDocument>` and never reparses
Markdown.

Step 9C must combine those pieces per open document. Rapid edits, IME
composition, tab closure, root replacement, and out-of-order background work
make a view-owned “latest task wins” convention unsafe. Preview and Outline
also need to observe the same parse so a heading's `RenderNodeId` and
`SourceSpan` cannot drift apart.

The coordination layer must remain usable outside GPUI. It may describe work
and immutable results, but it cannot own the UI timer, executor, document
entity, Comrak tree, filesystem, or source text.

## Decision

Add one renderer-neutral `DocumentAnalysisSession` per open document session
to `umark-workspace`. It wraps, rather than reimplements,
`umark_markdown::ParseCoordinator` and owns only lifecycle/intent metadata,
observable analysis state, and shared immutable accepted results.

The end-to-end protocol is:

```text
committed DocumentSnapshot
    -> DocumentAnalysisSession::prepare
    -> ParseCoordinator prepare/coalesce
    -> ParseJob on caller-selected background executor
    -> ParseCompletion
    -> DocumentAnalysisSession::accept
    -> one shared ParsedDocument
       +-- shared RenderDocument for Preview
       `-- existing Outline for navigation
```

No formal parse may start from transient composition text, and no completion
may update a closed, replaced, foreign, older-revision, older-generation, or
already-settled session.

## State ownership

The state model is `Unparsed`, `Pending`, `Ready`, or `Failed`.

- `Pending` records the latest `ParseTicket` only when distinct work is
  prepared.
- `Ready` exposes an `Arc<ParsedDocument>` from an accepted success.
- `Failed` exposes the accepted latest error and retains an optional last-good
  `Arc<ParsedDocument>`.
- Foreign, stale, and duplicate completions make no state change.

The session holds no `DocumentBuffer`, Rope, GPUI `Entity`, Comrak arena,
complete Markdown `String`, Source Editor, Preview view, path loader, or
persistence writer. One renderer-owned UI document session supplies the
committed snapshot from its existing sole document entity.

## Shared parse and render model

Accepted parse ownership is `Arc<ParsedDocument>`. `ParsedDocument` stores its
render model as `Arc<RenderDocument>`, allowing Preview to clone shared
ownership without deep-cloning the renderer tree. Outline queries borrow the
Outline in that same parsed result.

This keeps Preview, Outline, source mapping, diagnostics, and revision
identity coherent. It also avoids a second O(n) tree allocation when an Arc
must be produced from a parsed document already owned by another Arc.

## Internal dependency edge

Step 9B adds this direct internal edge:

```text
umark-workspace -> umark-render-model
```

Workspace's public renderer-neutral API uses `RenderNodeId` in
`PreviewRevealRequest` and returns shared `RenderDocument` ownership. The
honest direct edge is preferable to hiding public type ownership behind an
unrelated re-export.

The exact crate-graph checker, ADR 006, and `docs/DEPENDENCIES.md` must be
updated in the same step. The edge introduces no GPUI, `umark-ui`, AppKit,
WebView, Comrak dependency, async runtime, or cycle.

## Prepare, accept, and last-good policy

Preparation delegates snapshot provenance, opaque document identity,
revision regression, exact option coalescing, generation allocation, and
overflow handling to `ParseCoordinator`.

Acceptance first uses the coordinator's classification. Only `Accepted`
publishes state. A successful completion installs the exact shared parsed
result and clears the previous error. An accepted latest failure updates the
visible error and accepted revision but preserves last-good success. Older
successes and errors, foreign completions, and duplicate delivery cannot
replace either current or last-good state.

This policy separates “the latest parse failed” from “no usable parse has ever
existed.” Step 9C may retain the previous Preview and Outline while surfacing
the failure, but it must not describe stale content as the newest successful
revision.

## Debounce intent and executor boundary

Workspace defines an `AnalysisRequestToken` containing a
`DocumentSessionId`, checked monotonic sequence, and `DocumentRevision`. It is
an executor-neutral intent, not a timer or job.

The GPUI layer owns the 40–80 ms timer. Before launching work it verifies that
the session still exists, the sequence is latest, the revision is unchanged,
and composition has ended. It then obtains a committed snapshot and calls
`prepare`. An older token must not create a job even though the parse
coordinator would eventually reject an older completion.

The session chooses no executor, Tokio runtime, permanent thread, or hard
cancellation mechanism. Superseded work that already began may finish; the
coordinator/session identity checks make it harmless.

## Composition and close barriers

`DocumentBuffer::committed_snapshot()` is the first composition gate.
`ParseCoordinator::prepare` independently validates committed provenance.
When composition begins, the UI cancels its debounce intent and the session
invalidates the latest parse ticket. After committed composition text lands,
a new revision receives a new token and request.

Closing or replacing a document analysis session invalidates its latest
ticket and rejects future tokens, preparation, and acceptance. A late worker
completion cannot reopen a tab or publish into a new session with an equal
numeric revision.

## Outline query policy

Outline queries traverse the accepted `ParsedDocument::outline`; they never
reparse Markdown or independently synthesize heading IDs.

- Lookup by node uses the heading's existing `RenderNodeId`.
- Source-offset lookup prefers a containing heading span and otherwise uses
  the latest preceding heading.
- Previous and next navigation use depth-first source order.
- H1-to-H3 jumps retain the hierarchy created by Markdown Core.
- Duplicate headings retain their distinct node IDs and unique parser-assigned
  anchors.
- Before the first heading and in a heading-free document, current-heading
  lookup returns `None`.

When the latest accepted parse failed, queries may use last-good state while
the error remains separately observable.

## Preview reveal model

Define `PreviewRevealRequest` with exactly the selected heading's
`RenderNodeId` and `SourceSpan`. It contains no GPUI handle or callback.
Source mode consumes the span; Preview mode consumes the node ID.

Because render IDs are snapshot-local, the UI also checks its current Preview
document generation before applying a reveal. A matching integer ID alone is
not proof that an event belongs to the current parse.

## Diagnostics and traceability

Expose pending generation/revision, accepted revision, last-good revision,
last accepted error, diagnostic count, and closed state. Custom `Debug`
output contains identities and counts only. It does not dump Markdown source,
rendered text, the render tree, or document-bearing error payloads.

These fields make stale scheduling and last-good presentation diagnosable
without retaining or logging user content.

## Consequences

- Preview and Outline share one accepted parse and coherent node identities.
- Workspace remains renderer-neutral and GPUI-free while honestly depending
  on the renderer-neutral model types it exposes.
- Revision/generation ordering remains centralized in `ParseCoordinator`.
- Old timers are rejected before work starts; old completions are rejected
  again after work finishes.
- Transient IME text cannot enter the formal Preview/Outline model.
- Accepted failure remains visible without destroying useful last-good state.
- Arc cloning is cheap, but an already-running obsolete parse may still use
  CPU until it completes.
- Node IDs remain document/snapshot-local; cross-revision UI events require an
  additional Preview-generation guard.

## Rejected alternatives

### Store parsing state directly in the GPUI view

Rejected because lifecycle and stale-result correctness would depend on one
renderer and be difficult to test without a window.

### Add a second generation/revision algorithm in Workspace

Rejected because it would diverge from the already tested Step 5C protocol.
Workspace adds session/timer lifecycle guards and delegates parse identity to
`ParseCoordinator`.

### Reparse separately for Outline

Rejected because it can disagree with Preview/source maps and duplicates CPU,
memory, diagnostics, node IDs, and anchor allocation.

### Store a complete source string in the session

Rejected because the committed Rope snapshot already owns parse input and the
parser's one full materialization is scoped to the worker job.

### Deep-clone `RenderDocument` for Preview

Rejected because the parser result is already immutable and shared. Arc
ownership provides the required lifetime without another O(n) tree copy.

### Hide the render-model dependency behind `umark-markdown`

Rejected because public Workspace values name renderer-model types. The
direct edge makes the crate graph truthful and reviewable.

### Accept whichever completion arrives last

Rejected because completion order is not revision order and would allow stale
Preview/Outline rollback.

### Parse active composition snapshots

Rejected because marked text is provisional and may disappear without a
committed edit.

### Clear Preview and Outline on every parse failure

Rejected because it destroys a valid last-good model while obscuring the
difference between failure and absence.

### Put a timer or Tokio runtime in Workspace Core

Rejected because scheduling policy belongs to the application executor and
would reverse established crate boundaries.

## Follow-up and upgrade procedure

Step 9C supplies the real 60 ms GPUI debounce, background scheduling, Preview
updates, Outline rendering, current-heading selection, and source/preview
reveal routing. It must use one analysis session and one existing document
entity per UI document session.

Any future change must:

1. preserve committed-snapshot and composition gates;
2. preserve coordinator origin, revision, generation, duplicate, and closed-
   session checks;
3. keep Preview and Outline on the same accepted parse;
4. keep `RenderNodeId` snapshot-local and pair UI events with a parse/preview
   generation;
5. preserve last-good state while making accepted errors observable;
6. avoid retaining/logging complete source text in Workspace;
7. update ADR 006, the exact graph checker, and dependency docs for any edge
   change; and
8. rerun Workspace, Markdown, full-workspace, Rustdoc, graph, and FFI F1
   gates, including rapid-edit and dynamic 10 MiB cases.

Step 10 file editing/saving, autosave, watcher integration, and Split mode are
outside this decision.
