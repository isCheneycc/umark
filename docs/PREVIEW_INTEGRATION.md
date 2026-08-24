# Preview Integration

Step 9C connects the native renderer from Step 9A and the analysis owner from
Step 9B to the formal application Shell. The integration does not create a
second Markdown parser, document buffer, or preview-specific source model.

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
accepted Arc<ParsedDocument>
        |
        +-- Arc<RenderDocument> -> existing NativePreview entity
        `-- ParsedDocument::outline -> Outline sidebar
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
- one renderer-neutral `DocumentAnalysisSession`;
- one persistent `NativePreview` entity;
- the tab-local Source or Preview mode;
- a checked latest parse-intent sequence;
- the accepted parse/preview generation used to qualify events; and
- transient preview scroll and visible-heading state.

The Preview entity is created once for the UI session and updated with
`set_document`. Tab activation, mode changes, theme changes, and accepted
reparses do not recreate the document, Source Editor, or Preview entity.
Preview holds the shared immutable Render Document, not a
`DocumentBuffer`. The UI session does not retain a second complete Markdown
`String`.

## Initial parsing for real files

A real file stays read-only. Once its background load becomes Ready, the UI:

1. obtains a committed snapshot from the session's sole document entity;
2. asks its analysis session to prepare or coalesce the parse;
3. runs any new `ParseJob` on GPUI's background executor;
4. returns the completion to the main context;
5. verifies that the tab and UI session still exist;
6. applies the completion through `DocumentAnalysisSession::accept`; and
7. updates Preview and Outline only after an accepted success.

Foreign, duplicate, closed, stale-revision, and stale-generation completions
do not update either consumer. Because Step 9C does not enable real-file
editing, the ordinary real-file path parses once after load and again only
after an explicit retry or future lifecycle action.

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
never published to Preview or Outline. Composition commit or cancel schedules
a new intent for the resulting committed revision. The parse coordinator and
analysis session then repeat revision/generation validation after worker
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
The same last-good policy applies to Outline while the accepted error remains
observable.

## Source and Preview modes

Step 9C exposes truthful temporary document chrome:

```text
Source | Preview | Split
```

Source is enabled for a Ready document. Preview is enabled when the session
has a usable accepted render model. Split remains genuinely disabled with the
tooltip `Split source and preview will be enabled in Step 10.` The future
WYSIWYG Edit mode is not shown as a working feature.

Mode is retained in memory per tab. Switching modes preserves Source
selection and Preview scroll, does not recreate an entity, and does not
modify the document. Step 9C does not add mode fields to `state.json`;
restored tabs therefore start in Source mode.

## Preview events and generation safety

Preview emits renderer-local values. The UI subscription pairs every event
with the accepted preview generation that installed its Render Document.
`RenderNodeId` is meaningful only inside that generation; a numerically equal
ID from an older parse is rejected.

- `VisibleHeadingChanged` updates only the active Preview-mode heading for the
  same accepted generation.
- `LinkActivated` is classified and routed by the UI/system boundary.
- `CopyCodeRequested` records only lightweight success feedback; the literal
  was already placed on GPUI's clipboard by Preview and is never logged.
- `ImageResourceRequested` is treated as an untrusted relative resource
  request and never as authorization for network access.

## Link policy

Link activation never changes `DocumentRevision`.

- An in-document `#fragment` is resolved against the currently accepted
  Outline and reveals its `RenderNodeId` in the existing Preview.
- `http`, `https`, and `mailto` are the only external classes eligible for a
  public macOS system-open boundary. Preview itself never calls that boundary.
- `javascript`, `data`, `file`, custom, and unknown schemes are rejected with
  a non-blocking diagnostic.
- A relative Markdown destination remains a distinct safe classification. If
  target-tab coordination is not completed in this step, Umark reports that
  opening relative Markdown links is pending; it never passes the value to an
  external URL opener by mistake.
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

## Copy Code

Ordinary code-block Copy uses GPUI's clipboard. Unicode, line endings, and
embedded NUL are preserved because the explicit Rust `String` is not passed
through a C-string boundary. Preview emits a lightweight observable event for
feedback after the write; neither the code literal nor clipboard contents are
written to logs or application state. Copy does not create a document edit or
advance the revision. Giant-code fallback intentionally directs the user to
Source instead of cloning the complete oversized literal.

## Read-only and persistence boundaries

Real Source Editors retain the Step 8B mutation guard. Source selection,
Find, Copy, scrolling, mode switching, Outline reveal, Preview link handling,
and code copy are permitted. Typing, IME mutation, Cut, Paste, Replace, Undo,
Redo, and every document transaction remain disabled. Preview and Outline are
inherently read-only and cannot construct a transaction.

Step 9C does not serialize `ParsedDocument`, `RenderDocument`, diagnostics,
Preview scroll, current heading, parse generations, source selection, or
code/image contents. Existing Shell, Workspace, tab-path, and sidebar state
remain the only persisted product state.

## Large-document behavior

Parsing uses a committed Rope snapshot and a worker-selected materialization
inside the existing parser job, never the GPUI thread. Preview continues to
use locked GPUI's variable-height `ListState`; only visible top-level blocks
plus 480 px overdraw become native elements. A 10 MiB many-block document
therefore does not create one permanent View per block.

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

Step 9C integrates Source/Preview, real Outline data, parsing, and safe event
routing. It does not implement Split, WYSIWYG Edit, editable real files,
save, autosave, watcher, external-change conflicts, full relative-document
navigation, or a complete attachment lifecycle. PNG, JPEG, and static WebP
have bounded local decode; additional formats and attachment management remain
Step 12 work.
