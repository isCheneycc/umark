# ADR 022: Preview, Outline, and Analysis Integration

## Status

Accepted by Step 9C. The independent automated gate, FFI F1 regression, and
commit lookup are recorded in `docs/STEP_9C_HANDOFF.md`.

## Context

Step 8B gives every real document tab exactly one `Entity<DocumentBuffer>` and
one read-only Source Editor. Step 9A gives Umark a native GPUI Preview whose
only semantic input is `Arc<RenderDocument>`. Step 9B gives each logical
document session a renderer-neutral `DocumentAnalysisSession` that accepts a
committed snapshot, describes background parse work, rejects stale results,
and exposes one shared `ParsedDocument` for both Render Model and Outline.

The Shell must now integrate those layers without weakening their boundaries.
Editable development-demo input requires debounce and an IME composition gate.
Background results may arrive after a newer edit, tab closure, tab switch, or
Preview replacement. `RenderNodeId` values can repeat across parses, so an
unqualified Preview event can select or reveal the wrong Outline item.

The product must also be truthful: Source and Preview can work now, while
Split, WYSIWYG Edit, real-file mutation, save, and watcher behavior cannot.
Preview links, code copy, and image requests introduce side-effect pressure,
but the renderer core must remain filesystem-, network-, and system-API-free.

## Decision

Extend each Ready UI document session with one persistent Native Preview, one
`DocumentAnalysisSession`, one tab-local `DocumentViewMode`, checked parse
intent state, and accepted Preview-generation qualification. The existing
document entity and Source Editor remain the sole text/editing entities.

Use this formal pipeline:

```text
sole document Entity
    -> committed snapshot
    -> analysis prepare/coalesce
    -> ParseJob on GPUI background executor
    -> analysis accept/classify on main context
    -> one accepted shared parse
       +-- shared RenderDocument -> existing Preview
       `-- existing Outline -> virtualized right sidebar
```

Preview and Outline are updated only after `Accepted`. Stale, foreign,
duplicate, closed, or obsolete work never publishes UI state.

## State ownership

`umark-workspace` continues to own renderer-neutral analysis/revision/
generation semantics and Outline queries. It owns no GPUI timer, entity,
executor, or view.

`umark-ui` owns:

- the GPUI debounce timer and background-task dispatch;
- the persistent Preview entity and subscription;
- Source/Preview tab-local mode;
- Preview-generation qualification;
- Outline row projection, virtualization, and current-row presentation; and
- safe routing of renderer events to system/application boundaries.

`umark-preview` owns native presentation and native scroll state only. It
does not acquire a path, parser, document buffer, file handle, or system URL
opener. `umark-app` and `umark-macos` remain the application/system boundaries.

No layer stores a second full Markdown source string to synchronize the UI.

## Parse scheduling

Real files schedule initial analysis after their existing background UTF-8
load becomes Ready. Parsing runs on GPUI's background executor and completion
returns to the main context for session and analysis acceptance.

The editable development demo listens to the formal Source Editor document-
changed event and schedules a 60 ms debounce. Issuing a new intent makes an
older timer stale. Timer expiry revalidates session, sequence, revision, and
composition state before obtaining a committed snapshot or creating a job.

Composition begin invalidates the pending intent/current ticket. Transient
marked text cannot enter formal Preview or Outline state. Composition commit
or cancel schedules the next committed revision. A parse already running may
finish, but coordinator/session acceptance makes it harmless.

No parse runs during GPUI render, in the input callback, on the UI thread, or
inside Native Preview. No Tokio runtime is added.

## Last-good and error policy

Unparsed/first Pending uses a lightweight preparation state. A newer request
does not clear an existing Preview or Outline. An accepted failure remains
observable through a safe, non-blocking error and Retry while the last-good
Preview/Outline remains visible. An accepted later success replaces the
shared model and clears the error.

This preserves usability without hiding a parser failure or presenting old
content as the latest successful revision.

## Preview binding and generation

One Preview entity is created for each Ready UI document session and updated
in place with `set_document`. Tab switch, theme switch, and mode switch do not
rebuild it. Source selection and Preview scroll therefore survive mode changes.

Every installed Render Document receives UI-side generation qualification.
Preview events are accepted only from the subscription/generation that owns
the current installed document. A `RenderNodeId` equality check alone is not
sufficient because IDs are snapshot-local.

Theme changes call the existing Preview theme update path and invalidate its
measurements without recreating the document entity or render model.

## Mode policy

The temporary product modes are:

```text
Source   enabled for a Ready document
Preview  enabled for a usable accepted render result
Split    disabled
Edit     absent as a working mode
```

Each tab retains Source/Preview in memory. Step 9C does not version the
application-state schema merely to persist this transient mode; restored tabs
default to Source. The future rich-editor milestone may replace Source chrome
with the final Edit/Preview/Split model only when WYSIWYG Edit is real.

## Outline policy

The right panel projects `ParsedDocument::outline` from the active session;
it never invokes a parser. H1–H6 hierarchy and duplicate-heading identities
come from Markdown Core. Rows are flattened depth-first into lightweight
values and rendered through a virtual list instead of permanent per-heading
Views.

Source click uses the current item's `SourceSpan` to move/reveal a collapsed
selection in the existing editor. Preview click uses the same item's
`RenderNodeId` in the existing Preview. Neither changes mode or document
revision.

Source current-heading uses the selection head and the analysis session's
source-offset query. Preview current-heading uses a generation-qualified
`VisibleHeadingChanged`. A pending/error state retains last-good Outline while
making its status explicit.

## Link and resource side effects

Preview continues to classify and emit links; it never opens them.

- Current-document fragments resolve through the accepted Outline and reveal
  the existing Preview.
- Only HTTP, HTTPS, and mailto may reach a public macOS system-open boundary.
- JavaScript, data, file, custom, and unknown schemes are rejected.
- Relative Markdown remains a distinct class and must either use the existing
  tab open/focus path safely or produce an honest pending diagnostic; it must
  never be passed to an external opener.

Image destinations remain untrusted resource requests and network loading is
forbidden. Step 9C accepts PNG, JPEG, and static WebP only. Resolution is
relative to the real document; every path component rejects symlinks, the
target must be an unchanged ordinary file below the document directory, and
the background read is capped at 32 MiB. Format-specific header parsing enforces
a 16,384-pixel side limit and 16,777,216-pixel total before public GPUI decode;
single-frame and pixel limits are checked again afterward. Requests coalesce,
late tab/generation results are rejected, and bytes never enter persistent
state or logs. GIF, SVG, AVIF, animated WebP, and network images remain honest
failure placeholders because the locked public path does not provide an early
enough frame/complexity budget for them.

Each Preview document may have two image jobs in flight, retain at most 32
decoded images, and retain at most 33,554,432 decoded pixels (about 128 MiB
BGRA). Saturation is observable: work waits when concurrency is full and a
cache overflow becomes a Failed placeholder. A new Render Document resets
usage. Silent eviction and unbounded document-lifetime accumulation are
rejected because neither would make memory behavior or failures traceable.

Code copy uses GPUI's clipboard. The document revision is unchanged and code
literals are not logged or persisted.

## Read-only boundary

Real disk documents keep `SourceEditor::set_read_only(true)`. Source movement,
selection, Find, Copy, scroll, Preview, Outline reveal, link activation, and
code copy do not create a document transaction. Typing, IME mutation, Cut,
Paste, Replace, Undo, Redo, save, dirty state, and autosave remain disabled.

The development demo remains an explicitly separate editable surface and is
not persisted as a product document.

## Persistence

Step 9C does not persist View mode, Preview scroll, visible heading, parse
intent/generation, analysis results, Render Documents, Outlines, source
selection, image bytes, clipboard data, or diagnostics. Existing versioned
Shell/Workspace/tab-path persistence remains unchanged. Missing transient
fields naturally default to Source and unparsed after restart.

## Consequences

- Preview and Outline observe one parse revision and coherent heading IDs.
- No Markdown parse, 10 MiB source materialization, or local resource read is
  performed on the GPUI thread.
- Preview entity, Source Editor, document entity, selection, and scroll survive
  ordinary mode/tab/theme changes.
- The UI has two stale-result barriers: debounce intent before work and
  coordinator/session/generation qualification after work.
- IME marked text cannot become formal preview output.
- Last-good output remains usable while the latest error remains visible.
- Source and Preview are honest; Split/Edit remain unavailable.
- Real files remain safe from unsaved mutation.
- Running obsolete parses may consume CPU until completion because Step 9C
  does not add hard cancellation.
- Local-image support is deliberately limited to bounded PNG, JPEG, and static
  WebP; relative-document navigation remains an honest pending diagnostic.

## Rejected alternatives

### Parse Markdown in Native Preview

Rejected because it duplicates Comrak semantics and violates the renderer
dependency boundary.

### Reparse separately for Outline

Rejected because Source spans and Preview node IDs could disagree, while CPU,
memory, and diagnostics would be duplicated.

### Parse synchronously during render or document-change handling

Rejected because input latency and large-document work would block GPUI.

### Accept the completion that arrives last

Rejected because worker completion order is not revision order.

### Publish composition snapshots

Rejected because marked text is provisional and may be canceled.

### Recreate Preview when its document or theme changes

Rejected because it loses scroll/subscription state and makes entity identity
dependent on parse timing.

### Store Preview state in a second DocumentBuffer or full String

Rejected because the formal document entity and immutable accepted model
already provide the required truth.

### Make Edit or Split clickable before implementation

Rejected because it presents a fake capability and risks conflating Source
with WYSIWYG Edit.

### Let Preview open URLs or read images

Rejected because it would couple renderer semantics to system/network/file
capabilities and bypass session generation checks.

### Persist parsed/render/outline state

Rejected because these are derivable, revision-sensitive values that can be
reconstructed asynchronously and must not enter user state files.

## Follow-up

Step 10 owns real-file editing, dirty/save/autosave/watcher/conflict behavior
and the future Split lifecycle. Step 11 owns WYSIWYG Rich Editor integration.
Step 12 owns the complete attachment/local-image lifecycle and may add GIF,
SVG, AVIF, animated WebP, or other formats only with equivalent pre-decode
resource limits.

Any future change must preserve one document entity, one analysis protocol,
one accepted parse for Preview and Outline, committed-snapshot/composition
gates, generation-qualified events, Preview's no-I/O/no-WebView boundary,
real-file mutation safety, and the exact crate graph. Changes must rerun the
large-document, stale-result, Source Editor, state-restore, dependency, and
FFI F1 gates.
