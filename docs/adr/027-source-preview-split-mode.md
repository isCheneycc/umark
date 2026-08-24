# ADR 027: Source / Preview Split Mode

## Status

Accepted for Step 10D, subject to the final quality gate recorded in
`STEP_10D_HANDOFF.md`.

ADR 026 is already the accepted watcher/conflict decision, so the Split
decision uses the next unused number rather than overwriting repository
history.

## Context

Steps 9A–9C established one native Preview and one revision-aware analysis
session beside the formal Source Editor. Steps 10A–10C made real Source
documents safely editable, durable, recoverable, and externally observable.
Before Step 10D a tab could present Source or Preview, but not both, and mode
and presentation positions were not restored across launches.

Split must make both existing surfaces useful without weakening the central
invariants: one `Entity<DocumentBuffer>`, one Source Editor, one Preview, one
analysis authority, no synchronous parse in the input path, and no renderer or
document payload in application state.

## Decision

### One session, three presentations

`DocumentViewMode` has `Source`, `Preview`, and `Split`. The mode and a checked
Source-share ratio live on each `UiDocumentSession`. Split renders the existing
Source entity on the left and existing Preview entity on the right. Mode,
theme, tab, and responsive-layout changes never reconstruct those entities or
the document.

The Source Editor remains the only editing surface. Preview remains read-only,
uses the last accepted shared Render Document during pending analysis, and is
updated only by the established revision/generation-qualified worker path.
Source input does not wait for parsing or presentation.

### Pure responsive layout

A pure layout planner resolves requested mode, stored ratio, and current
central width. The Source share defaults to 0.50 and is persisted within
0.25–0.75. Both panes retain a 240 px logical minimum; the frame may apply a
stricter dynamic ratio within the persisted bounds.

If the center cannot fit both panes, effective presentation temporarily falls
back to the last focused pane (Source initially). Requested Split and its ratio
remain untouched, so widening restores Split. The draggable divider updates
only the active tab's checked ratio and produces a structural persistence
event.

### Version 3 presentation state

`PersistedApplicationStateV3` adds a bounded `document_views` vector. Every
record is keyed by an open file path or a stable Recovery ID and contains mode,
last authoritative Split pane, ratio, independent Source and Preview scroll
positions, directional selection with anchor biases, and current heading as a
Source UTF-8 offset. At most 100
unique identities are accepted; each file identity must also be present in
`workspace.open_tabs`, and each Recovery identity must parse exactly.

Version 1 migrates with default Autosave and no view records. Version 2
preserves Autosave and also receives no view records. Consequently both older
formats restore Source defaults. Unknown versions and fields remain typed
errors.

Stored coordinates are untrusted. Non-finite numeric values are rejected,
ratio is normalized to 0.25–0.75, integer conversions are checked, Source
offsets are projected to a valid current UTF-8 boundary, and Preview uses a
semantic top-level block position clamped to the accepted Render Document.
State never includes Markdown content, Undo, Recovery, parsed/rendered data,
search results, clipboard data, or entity IDs.

### Independent scroll and deterministic heading

Source stores non-negative logical horizontal and vertical offsets. Preview stores a
top-level semantic item index and finite non-negative offset within that item.
The coordinates are restored independently. Step 10D deliberately implements
no bidirectional or proportional scroll synchronization.

Outline activation in Split reveals the same accepted heading in both
surfaces, moves and focuses Source selection, and verifies that
`DocumentRevision` did not change. Current heading uses Source selection in
Source mode and Preview visibility in Preview mode. In Split, focused Source
is primary; otherwise Preview is primary. Each side has the other as a stable
fallback.

## Consequences

- Source, Preview, DocumentBuffer, Undo, persistence, watcher, and analysis
  identity survive every mode transition.
- Two native surfaces are visible without a second parser or text buffer.
- Narrow windows remain usable and recover the user's Split choice when space
  returns.
- Presentation restore is bounded, versioned, file/Recovery-identified, and
  content-free.
- Source and Preview may have different visible locations by design.
- Outline navigation has a predictable focus and current-heading authority.
- A change remains immediately editable even while Preview presents last-good
  content from an earlier accepted revision.

## Rejected alternatives

- **Create a second Source Editor or Preview for Split:** rejected because
  selection, scroll, caches, and lifecycle identity would diverge.
- **Clone `DocumentBuffer` for Preview:** rejected because it creates two text
  truths and breaks save, Undo, Recovery, and watcher invariants.
- **Rebuild both panes on every mode change:** rejected because tab mode is
  presentation state, not a document lifecycle transition.
- **Permanently rewrite Split on a narrow window:** rejected because responsive
  layout must not overwrite user intent.
- **Persist raw GPUI list pixels or render-node IDs:** rejected because those
  coordinates are generation-local and unstable across reparses.
- **Persist document or render content with view state:** rejected for privacy,
  size, stale-data, and single-source-of-truth reasons.
- **Synchronize scrolling proportionally:** rejected because Markdown source
  and semantic Preview heights are not linearly related.
- **Implement WYSIWYG under the Source label:** rejected because the current
  editor is deliberately a formal Markdown Source Editor.

## Follow-up

Step 10E adds controlled Workspace file operations, Trash/Finder integration,
and relative Markdown navigation. It must preserve per-tab presentation state
when an accepted Rename, Move, or Save As retargets a path. A future semantic
scroll-sync feature must use current source spans and accepted render
generations and must retain independent restoration when mapping is missing.
Rich Editor remains later scope.
