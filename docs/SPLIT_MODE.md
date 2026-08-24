# Source / Preview Split Mode

Step 10D turns the document chrome into three truthful product surfaces:

```text
Source
Preview
Split
```

Split places the existing formal `SourceEditor` on the left and the existing
`NativePreview` on the right. It is a presentation mode over one document
session, not a second editor or a second rendering pipeline.

## Ownership and data flow

Every Ready file-backed, Untitled, or recovered tab continues to own exactly one of each long-lived
entity:

```text
UiDocumentSession
├── Entity<DocumentBuffer>       one text authority
├── Entity<SourceEditor>         one editable Source surface
├── Entity<NativePreview>        one read-only Preview surface
└── DocumentAnalysisSession      one parse/outline authority
```

`DocumentViewMode` selects which existing entities are presented. Moving
between Source, Preview, and Split does not clone or rebuild the document,
editor, Preview, parser session, Undo history, save point, or Recovery slot.
Each tab owns its mode and split ratio independently.

Source input follows the existing transaction, IME, Undo/Redo, Autosave,
Recovery, watcher, and conflict paths. It never waits for Preview. A committed
change schedules the existing asynchronous, revision-qualified analysis lane;
Preview keeps the last accepted render document while newer analysis is
pending. Stale parse completions remain unable to replace newer presentation.

## Layout contract

The requested Split ratio is the Source pane's share of the central document
surface:

```text
default: 0.50
minimum: 0.25
maximum: 0.75
```

The divider is draggable. Pointer position is interpreted relative to the
central document surface, then normalized and clamped. Both panes have a
logical minimum width of 240 px, so the frame-local layout planner may apply a
stricter dynamic clamp than the persisted 0.25–0.75 bounds.

When the center is too narrow to retain both minimums, the effective layout
temporarily shows the last focused pane (Source is the initial default). This
responsive fallback does not rewrite the tab's requested
`DocumentViewMode::Split` or its persisted ratio. Widening the window therefore
restores Split with the prior user ratio. The fallback never overlaps panes or
creates a negative width.

Source and Preview use the same resolved `UmarkTheme`. A theme change updates
both existing entities without reconstructing either one.

## Restored presentation state

Application-state Version 3 stores at most one view record per open file path
or stable Recovery ID. A record contains only bounded presentation
coordinates:

- Source, Preview, or Split mode;
- last authoritative Split pane (Source or Preview);
- normalized Split ratio;
- Source horizontal and vertical scroll offsets;
- Preview semantic top-level item plus offset within that item;
- directional Source selection, including both anchor biases; and
- current Outline heading as a Source UTF-8 offset.

It contains no Markdown text, Undo/Redo, Recovery payload, parse tree, Render
Document, search result, clipboard data, or GPUI entity identity.

Version 1 and Version 2 state migrate to Version 3 with no document-view
records. Restored tabs therefore use Source, 50/50 geometry, document start,
Source focus, and no current heading unless Version 3 explicitly stored values.

Offsets are untrusted restore input. Source UTF-8 offsets are converted with
checked integer conversion, clamped to the current document, and projected to
a valid UTF-8 boundary. Preview positions are semantic rather than raw list
pixels: the top-level item index is clamped to the current Render Document and
the intra-item offset is finite and non-negative. A pending Preview restore can
wait for the first accepted render document; it is never applied to a stale
generation.

Startup merging tracks presentation changes by stable file/Recovery identity
separately from tab-set changes. A user-modified current view wins for that
identity, untouched saved views remain eligible while background path or
Recovery validation completes, and records for tabs that are closed or
discarded are removed.

## Outline coordination

An Outline activation in Split performs both projections from the same
accepted analysis generation:

1. reveal the heading in the existing Preview;
2. collapse Source selection at the heading's canonical UTF-8 start;
3. reveal that Source offset; and
4. focus Source.

The shell compares `DocumentRevision` before and after navigation. Outline
navigation is presentation-only and must not create an edit.

Current-heading policy is deterministic:

- Source mode uses the Source selection heading;
- Preview mode uses the Preview visible heading;
- Split with Source focused prefers Source and falls back to Preview;
- Split without Source focus prefers Preview and falls back to Source.

This policy preserves useful Outline feedback while the user reads Preview,
but typing and explicit Outline navigation make Source authoritative.

## Deliberate non-features

Step 10D does not provide WYSIWYG editing. The formal editor remains Source,
and Preview remains read-only.

Step 10D also does not claim bidirectional scroll synchronization. Source and
Preview have different coordinate systems and may diverge while parsing is
pending. Their scroll positions are retained independently. A later mapping
feature must be based on accepted source spans and render generations rather
than proportional pixel coupling.

Step 10E owns Workspace file operations, Finder integration, and relative
Markdown link opening. Rich Editor remains later scope.
