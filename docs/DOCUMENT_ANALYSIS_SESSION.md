# Document Analysis Session

Step 9B adds a renderer-neutral, executor-neutral analysis owner for each open
document session. It connects the committed-snapshot parse protocol from Step
5C to the Preview and Outline consumers introduced in Step 9 without moving
GPUI, timers, filesystem I/O, or document mutation into `umark-workspace`.

## Data flow

The formal analysis path is:

```text
DocumentBuffer::committed_snapshot()
        |
        v
DocumentAnalysisSession::prepare(snapshot, options)
        |
        v
ParseCoordinator::prepare
        |
        +-- Coalesced(ParseTicket): no second job
        |
        `-- Scheduled(ParseJob: Send + 'static)
                | caller-selected background executor
                v
           ParseCompletion
                |
                v
DocumentAnalysisSession::accept
        |
        +-- Accepted success -> Arc<ParsedDocument>
        |                       +-- Arc<RenderDocument> -> Preview
        |                       `-- Outline            -> Outline sidebar
        |
        `-- foreign / stale / duplicate -> no state change
```

The session never parses Markdown itself. It reuses `ParseCoordinator` for
document identity, revision identity, generation allocation, exact request
coalescing, completion classification, and last-good parse ownership.

## Ownership boundary

`DocumentAnalysisSession` is a Workspace Core value. It may own parse
coordination metadata and shared immutable parse results, but it does not own:

- a `DocumentBuffer` or Rope;
- a GPUI `Entity`, view, focus handle, task, or timer;
- a complete Markdown source `String`;
- a Comrak arena or parser AST;
- a Source Editor or Preview view;
- a file handle, path loader, or persistence writer.

One UI document session owns one `DocumentAnalysisSession`. The application
layer obtains a committed snapshot from that UI session's sole
`Entity<DocumentBuffer>`, schedules the returned job on its background
executor, and returns the completion to the same analysis session on the main
context.

## Shared parse and render ownership

The accepted result is retained as `Arc<ParsedDocument>`. Preview and Outline
therefore observe the same immutable parse, revision, source map, and heading
identity instead of cloning or reparsing the document.

`ParsedDocument` stores its renderer-neutral document as
`Arc<RenderDocument>`. `current_render_document()` clones only this `Arc`; it
does not deep-clone a render tree and does not materialize source text. The
Outline remains part of the same `ParsedDocument`, so a heading's
`RenderNodeId` and `SourceSpan` always originate from one accepted parse.

This shared public result requires an explicit direct internal dependency:

```text
umark-workspace -> umark-render-model
```

The edge exists because Workspace's renderer-neutral reveal model exposes
`RenderNodeId` and its current-render query returns `Arc<RenderDocument>`. It
must be recorded in the exact dependency-graph script, ADR 006, and
`docs/DEPENDENCIES.md`; it must not be hidden behind an unrelated re-export.
The edge does not add GPUI, AppKit, Comrak, WebView, or a runtime to Workspace.

## Analysis state

The observable state distinguishes four conditions:

- `Unparsed`: no request has produced an accepted result;
- `Pending`: the latest request has a `ParseTicket` and may be running;
- `Ready`: the latest accepted result succeeded and exposes a shared parsed
  document;
- `Failed`: the latest accepted result failed, the error remains observable,
  and an earlier last-good parsed document may remain available.

Preparing a new distinct request makes the analysis pending. Exact
same-revision and same-options preparation coalesces through the underlying
coordinator. Coalescing a session that is already ready or failed does not
misrepresent that accepted result as new in-flight work.

An accepted success publishes the new shared parse and clears the accepted
error. An accepted latest error publishes the failure but does not delete the
last-good result. Foreign, stale, and duplicate completions are classifications,
not successful transitions, and cannot alter state.

## Prepare, accept, invalidate, and close

The session's preparation and completion methods are a lifecycle wrapper over
`ParseCoordinator`; they do not duplicate its identity algorithm.

Preparation accepts only an immutable committed `DocumentSnapshot` and
`MarkdownOptions`. The underlying coordinator rejects transient composition
snapshots, a different document identity, revision regression, and checked
generation exhaustion before publishing a job.

Acceptance applies a completion only when all of these identities still
match:

1. the document analysis session is open;
2. the completion came from this session's coordinator;
3. the completion revision is the latest requested revision;
4. the completion generation is the latest valid generation; and
5. the exact completion has not already been accepted.

Invalidation is ticket-guarded. It makes an in-flight result stale without
discarding the prior accepted parse. Closing a tab/session marks the analysis
closed, invalidates its latest ticket, and rejects every later preparation,
debounce token, and completion. Replacing a Workspace or root must construct
new document sessions; an old completion cannot be routed into them merely
because a numeric revision matches.

There is no hard cancellation in Step 9B. Already-running work may finish,
but identity checks make its late completion harmless.

## Debounce intent token

Workspace Core defines the intent carried across the UI's debounce timer:

```rust
pub struct AnalysisRequestToken {
    session_id: DocumentSessionId,
    sequence: u64,
    revision: DocumentRevision,
}
```

The sequence is checked and monotonic; exhaustion is an explicit error rather
than wrapping. Issuing a newer token makes older timers stale. Before a timer
starts work, the application must verify that:

- the document session still exists and is open;
- the token belongs to that session;
- its sequence is still latest;
- the live document revision equals the token revision; and
- composition has ended, so a committed snapshot can be obtained.

Only then may the caller pass the committed snapshot to `prepare`. Workspace
Core intentionally contains no clock and no timer. Step 9C owns the 40–80 ms
GPUI debounce (60 ms by default) and performs these checks again at the
renderer/session boundary. Coordinator coalescing remains a second identity
guard; it is not a substitute for debounce.

## Outline queries

All Outline queries traverse the already accepted `ParsedDocument::outline`.
They never invoke Comrak or build a second heading index from source text.

The supported semantic queries are:

- return the current accepted Outline;
- find an `OutlineItem` by its heading `RenderNodeId`;
- find the heading for a UTF-8 source offset;
- find the previous heading in source order;
- find the next heading in source order.

Traversal is depth-first in source order and preserves the Markdown Core's
hierarchy, including level jumps such as H1 to H3. The source-offset query
prefers a heading whose own `SourceSpan` contains the caret. Otherwise it
returns the latest preceding heading. Before the first heading, or in a
document with no headings, it returns `None`.

Duplicate heading titles are not conflated. Markdown Core has already assigned
unique anchors and `RenderNodeId` values, and the query layer preserves them.
Outline methods use the last-good parsed document when the newest accepted
parse failed, so the UI can retain a usable outline while displaying the
failure.

## Source and Preview reveal

`PreviewRevealRequest` is a renderer-neutral bridge:

```rust
pub struct PreviewRevealRequest {
    pub heading_id: RenderNodeId,
    pub source_span: SourceSpan,
}
```

The two fields must come from the same accepted Outline item. Source mode uses
`source_span.start()` to move and reveal the selection without editing.
Preview mode uses `heading_id` to reveal the corresponding render node. A UI
must still validate that the request belongs to its current accepted Preview
generation because `RenderNodeId` is document-local and snapshot-local, not a
cross-revision stable identity.

## Diagnostics and observability

The session exposes enough metadata to debug coordination without logging
user content:

- pending generation and revision;
- latest accepted revision;
- last-good revision;
- latest accepted error, if any;
- diagnostic count from the last-good parsed document;
- open/closed lifecycle state.

Its `Debug` output must summarize identities and counts. It must not render
the full Markdown source, parsed text, render tree contents, or diagnostic
payload excerpts containing document text.

## Concurrency and large documents

The analysis model is designed to be `Send + Sync` without adding a lock or
runtime solely for a trait assertion. Jobs and completions keep the Step 5C
ownership rules; accepted results are immutable Arcs.

A dynamically generated 10 MiB committed snapshot may be parsed by the
caller-selected background executor. Acceptance stores shared result
ownership only. A newer revision makes an older 10 MiB completion stale; the
session never retains a second source `String` to compare results.

## Step boundary

Step 9B does not implement the GPUI timer, Preview view, Outline sidebar,
selection wiring, mode switcher, file loading, document editing, save,
autosave, watcher, or Split mode. Step 9C consumes this protocol. Step 10 owns
the editable file lifecycle and must not weaken the committed-snapshot,
revision, composition, or stale-result gates.
