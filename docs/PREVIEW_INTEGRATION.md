# Preview Integration

Step 9C connected the native renderer and analysis owner to the formal Shell.
Step 10D added Source/Preview Split. Step 11D adds the formal Rich Edit surface
to the same accepted-analysis fanout without creating another Markdown parser,
document buffer, editor history, Preview entity, or source model.

## Authoritative data flow

The only production path into Preview is:

```text
one UI Entity<DocumentBuffer>
        |
        v
committed DocumentSnapshot
        |
        v
DocumentAnalysisSession::prepare
        |
        v
ParseJob on GPUI background executor
        |
        v
one accepted Arc<ParsedDocument>
        |
        +-- same Arc -------------> existing RichEditor entity
        +-- Arc<RenderDocument> --> existing NativePreview entity
        `-- ParsedDocument outline -> Outline sidebar
```

Comrak remains the semantic authority through `umark-markdown`. Preview does
not parse Markdown, consult Tree-sitter, read a `DocumentBuffer`, load a file,
or hold the complete source string. Tree-sitter remains Source Editor syntax
highlighting infrastructure only.

The renderer boundary stays:

```text
umark-preview
    -> umark-render-model
    -> umark-theme
    -> locked GPUI
```

There is no Preview dependency on `umark-document`, `umark-markdown`,
`umark-workspace`, `umark-macos`, Comrak, a filesystem API, a network client,
or WebView/WKWebView.

## Per-document ownership

Every Ready product tab has one logical UI session. That session retains:

- the one document entity loaded in Step 8B;
- the one Source Editor created over that same entity;
- one Rich Editor created over that same entity;
- one renderer-neutral `DocumentAnalysisSession`;
- one persistent `NativePreview` entity;
- the tab-local Edit, Preview, or Split mode and checked Split ratio;
- a checked latest parse-intent sequence;
- the accepted parse/preview generation used to qualify events; and
- independently restorable Source/Rich selections, Source/Rich/Preview scroll,
  and visible-heading state.

The Preview entity is created once for the UI session and updated with
`set_document`. Tab activation, Edit/Preview/Split mode changes, responsive
narrow-window fallback, divider movement, theme changes, and accepted reparses
do not recreate the document, Rich Editor, Source Editor, or Preview entity.
Preview holds the shared immutable Render Document, not a
`DocumentBuffer`. The UI session does not retain a second complete Markdown
`String`.

## Parsing for real files

A real file remains read-only until the safe-termination, Recovery, and active
watch-coverage gates accept editing. Parsing is independent of that mutation
gate. Once its background load becomes Ready, the UI:

1. obtains a committed snapshot from the session's sole document entity;
2. asks its analysis session to prepare or coalesce the parse;
3. runs any new `ParseJob` on GPUI's background executor;
4. returns the completion to the main context;
5. verifies that the tab and UI session still exist;
6. applies the completion through `DocumentAnalysisSession::accept`; and
7. obtains the accepted `Arc<ParsedDocument>` once and updates Rich, Preview,
   and Outline only after that accepted success.

Foreign, duplicate, closed, stale-revision, and stale-generation completions
update none of the consumers. Rich and Source commits plus same-entity external
reloads schedule the same committed-snapshot path. Neither editor input waits
for parsing; pending analysis keeps last-good Rich, Preview, and Outline.

## Development-demo debounce and composition gate

The editable Source Editor Development surface uses the same analysis
protocol. `SourceEditorEvent::DocumentChanged` issues a new checked intent;
the UI schedules a 60 ms GPUI timer and returns immediately to the input
path. No Tokio runtime or blocking parse is introduced.

When the timer fires, the UI revalidates all of the following before it can
create work:

- the same development/UI document session is still alive;
- the intent sequence is still latest;
- the live document revision equals the intent revision;
- composition is not active; and
- `committed_snapshot()` succeeds with committed provenance.

Composition begin invalidates pending intent/work. Transient marked text is
never published to Rich projection, Preview, or Outline. Commit or cancel
schedules a new intent for the resulting committed revision. The parse
coordinator and analysis session then repeat revision/generation validation after worker
completion, so an older long-running parse cannot roll the display back.

## Parse presentation state

The central Preview surface reflects the analysis state without discarding
useful last-good content:

| State | Presentation |
|---|---|
| Unparsed / first Pending | `Preparing preview…` |
| Pending with last-good | existing Preview plus a restrained pending indicator |
| Ready | existing Native Preview updated in place |
| Failed with last-good | existing Preview plus a non-blocking safe error strip and Retry |
| Failed without last-good | concise error state and Retry |

User-facing errors never expose a Comrak debug dump or document contents.
The same last-good policy applies to Rich projection and Outline while the
accepted error remains observable.

## Edit, Preview, and Split modes

Step 11D exposes the final truthful document chrome:

```text
Edit | Preview | Split
```

Edit presents the existing Rich Editor and is the default. Preview presents the
existing Native Preview. Split presents the existing Source Editor on the left
and Native Preview on the right; it deliberately does not use Rich in Split.
Source-only remains a Developer surface.

Mode and Source-share ratio are retained independently per tab. Split defaults
to 50/50; persisted ratios are clamped to 0.25–0.75, with a 240 px logical
minimum per pane. A narrow center temporarily presents the last focused pane
(Source initially) without changing the requested Split mode or stored ratio,
so Split returns when the window is widened. Switching modes, dragging the
divider, and responsive fallback do not modify the document or recreate an
entity.

Application-state Version 4 stores bounded presentation state keyed by an open
file path or stable Recovery ID: mode, last authoritative Split pane, ratio,
Source horizontal/vertical scroll, semantic Preview scroll, Rich source-anchor
scroll, independent directional Source/Rich selections, and current heading as
a canonical Source UTF-8 offset. V3 Source migrates to Edit, while Preview and
Split preserve their meanings; V1/V2 have no records and use Edit defaults.
No Markdown, Rich projection, or renderer payload is persisted. See
`EDIT_PREVIEW_SPLIT_MODES.md` and `APPLICATION_STATE.md`.

Step 10D deliberately provides no bidirectional scroll synchronization.
Source and Preview coordinates remain independent because semantic Markdown
blocks do not have a stable proportional relationship to source pixels.

## Preview events and generation safety

Preview emits renderer-local values. The UI subscription pairs every event
with the accepted preview generation that installed its Render Document.
`RenderNodeId` is meaningful only inside that generation; a numerically equal
ID from an older parse is rejected.

- `VisibleHeadingChanged` updates only the matching accepted generation. It is
  authoritative in Preview mode and in Split while Source is not focused;
  focused Split Source selection remains primary.
- `LinkActivated` is classified and routed by the UI/system boundary.
- `CopyCodeRequested` records only lightweight success feedback; the literal
  was already placed on GPUI's clipboard by Preview and is never logged.
- `ImageResourceRequested` is treated as an untrusted relative resource
  request and never as authorization for network access.

In Split, Outline activation reveals the same accepted heading in both
existing surfaces, projects its Source span to the editor selection, and
focuses Source. The operation verifies that `DocumentRevision` is unchanged.
In Edit, Outline reveals the accepted Source span in the persistent Rich
Editor; in Preview it reveals the render node only.

## Link policy

Link activation never changes `DocumentRevision`.

- An in-document `#fragment` is resolved against the currently accepted
  Outline and reveals its `RenderNodeId` in the existing Preview.
- `http`, `https`, and `mailto` are the only external classes eligible for a
  public macOS system-open boundary. Preview itself never calls that boundary.
- `javascript`, `data`, `file`, custom, and unknown schemes are rejected with
  a non-blocking diagnostic.
- A relative Markdown destination remains a distinct safe classification and
  uses the Step 10E background resolver plus ordinary open-or-focus path. It is
  never passed to an external URL opener by mistake.
- Other relative resources remain non-navigating presentation values.

No URL, path, or fragment is executed as script or raw HTML.

## Local-image boundary

Preview renders a semantic placeholder first and automatically emits one typed
resource request when the containing top-level block enters the virtualized
render window. Preview itself still performs no disk or network I/O. A failed
placeholder remains keyboard/click retryable.

Step 9C accepts local PNG, JPEG, and static WebP through the locked public GPUI
decoder. The UI schedules the blocking load against the real document's parent
directory, then installs the decoded `RenderImage` only if the original tab,
Preview generation, and render node are still current. Duplicate requests
coalesce; tab close, newer parse generation, foreign coordinator, and duplicate
completion are classified and rejected.

The untrusted-resource checks run before native decode:

- the destination must be a relative local path with no URL scheme, absolute
  root, parent traversal, control characters, or ambiguous leading/trailing
  whitespace;
- every path component and final target must be non-symlink, the canonical
  result must remain below the document directory, and the opened file's
  device/inode must match the inspected target;
- the target must be a regular file no larger than 32 MiB;
- PNG IHDR, JPEG SOF, and WebP RIFF/VP8/VP8L/VP8X dimensions are parsed before
  decoding;
- either dimension must be at most 16,384 pixels and total pixels at most
  16,777,216 (about 64 MiB of BGRA output); and
- native decode must still produce exactly one frame whose dimensions pass
  the same pixel budget.

The decoded lifecycle is bounded per `NativePreview`: no more than two image
jobs are emitted concurrently, no more than 32 decoded images are retained,
and their combined cache may contain at most 33,554,432 pixels (about 128 MiB
of BGRA). Concurrency saturation leaves later visible requests waiting and
records a bounded diagnostic; a completion resumes request scheduling. Cache
overflow becomes an explicit failed placeholder rather than silent eviction
or unbounded retention. Installing a new Render Document clears the cache,
usage counters, and resource diagnostic.

Malformed headers or bodies become a bounded failure placeholder rather than
`Loaded`. GIF, SVG, AVIF, and animated WebP are intentionally unsupported in
Step 9C because the locked public decode path does not expose a sufficiently
early frame/complexity budget for those formats. Step 12 may add them only
with an equivalent bounded lifecycle. No image bytes enter logs, Debug output,
or application state, and no WebView, private AppKit, or network fetch is used.

Step 11D reuses `load_local_image_blocking` for file-backed Rich requests.
Rich emits its own revision/node/span/resource ticket and retains separately
bounded request/generation state and decoded handles, but does not resolve a
path or decode bytes. The Shell runs the same loader off-thread and accepts a
completion only while the same session, Rich entity, and ticket are current.
Save As, Rename, Move, root/path identity change, and same-entity reload clear
path-sensitive Rich resource state before re-request. Preview and Rich do not
share mutable renderer caches or bypass either renderer's caps.

## Copy Code

Ordinary code-block Copy uses GPUI's clipboard. Unicode, line endings, and
embedded NUL are preserved because the explicit Rust `String` is not passed
through a C-string boundary. Preview emits a lightweight observable event for
feedback after the write; neither the code literal nor clipboard contents are
written to logs or application state. Copy does not create a document edit or
advance the revision. Giant-code fallback intentionally directs the user to
Source instead of cloning the complete oversized literal.

## Editing and persistence boundaries

Rich and Source become editable only after the accepted compound durability
gate. Selection, Find through Source, Copy, scrolling, mode switching, Outline,
Preview link handling, and code copy remain available while a file is fail-
closed read-only. Once enabled, Rich and Source transactions share one document
history, dirty/save point, Autosave, Recovery, watcher/conflict, and termination
path. Preview and Outline remain read-only.

Version 4 serializes only the bounded presentation coordinates described
above. It does not serialize `ParsedDocument`, `RenderDocument`, Rich
projection, diagnostics, parse generations, source text, code/image contents,
or entity identity.

## Large-document behavior

Parsing uses a committed Rope snapshot and a worker-selected materialization
inside the existing parser job, never the GPUI thread. Preview continues to
use locked GPUI's variable-height `ListState`; only visible top-level blocks
plus 480 px overdraw become native elements. A 10 MiB many-block document
therefore does not create one permanent View per block.

Rich uses the same visible-block principle and Step 11C mounted-block limits.
Edit/Preview/Split retain one document source rather than one complete Markdown
copy per mode; Rich input/layout/paint does not call `materialize_text()`.

The Step 9A giant paragraph, compound-block, code, and table budgets remain
the presentation safety boundary. Step 9C does not weaken them to make Shell
integration convenient.

## Observability

The integration may record session ID, parse-intent sequence, revision,
generation, acceptance class, analysis state, and diagnostic counts. It must
not log source text, code literals, clipboard content, image bytes, or parsed
render payloads. A late result is classified explicitly rather than silently
applied or hidden behind a fallback.

## Step boundary

Step 11D integrates Rich Edit, Native Preview, and Source/Preview Split while
retaining the established analysis, Outline, event routing, file operations,
save/Recovery, and watcher lanes. It does not add bidirectional Source/Preview
scroll synchronization, Rich Table/Raw editing, diagram execution, remote
image loading, or a complete attachment lifecycle. PNG, JPEG, and static WebP
retain bounded local decode; additional formats, insertion, copying, and
attachment management remain Step 12 work.
