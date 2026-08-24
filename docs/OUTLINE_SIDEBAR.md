# Outline Sidebar

Step 9C replaces the Step 8 document-aware placeholder with a real,
virtualized Outline for the active tab. Outline is a consumer of the same
accepted `ParsedDocument` as Native Preview; it never reparses Markdown or
derives headings from Source Editor highlighting.

## Source of truth

The complete identity path is:

```text
accepted Arc<ParsedDocument>
        |
        +-- ParsedDocument::outline
        |       +-- OutlineItem.heading_id: RenderNodeId
        |       `-- OutlineItem.span: SourceSpan
        |
        +-- Source mode: span -> SourceEditor selection/reveal
        `-- Preview mode: heading_id -> NativePreview::reveal_node
```

The heading ID and source span must come from one Outline item in one accepted
parse. An ID is local to that render snapshot and is never treated as stable
across revisions or tabs.

## Ownership

The active `UiDocumentSession` owns its `DocumentAnalysisSession`, accepted
parse generation, Source Editor, and Preview. The right sidebar reads a
flattened presentation of the current or last-good accepted Outline from that
session. It owns row/selection presentation state only; it does not own a
parser, `DocumentBuffer`, full source string, render tree copy, or document
transaction.

Changing the active tab changes the sidebar's session and generation
immediately. A failure or stale event in one tab cannot alter another tab's
Outline.

## States

The panel presents five honest states:

| State | Presentation |
|---|---|
| No active document | `No document` |
| Unparsed or first parse Pending | `Preparing outline…` |
| Accepted parse with no headings | `No headings` |
| Accepted parse with headings | virtualized H1–H6 tree |
| Accepted parse error | safe non-blocking error; last-good tree remains if available |

Starting a newer parse does not blank an existing last-good Outline. The
pending indicator and accepted error remain visible so retained data is not
misrepresented as the newest successful result.

## Tree projection and virtualization

The hierarchical parser result is projected depth-first into lightweight row
values. Each row contains only the session/generation qualification, heading
ID, source span, level/tree depth, title presentation, and active state needed
for interaction. It does not duplicate source text or allocate a View.

The panel renders the projected rows through locked GPUI's `uniform_list` (or
its exact accepted equivalent). The render closure creates elements only for
the visible row range. Indexing an Outline is allowed; retaining one permanent
GPUI View for every heading is not.

H1 through H6 retain the hierarchy supplied by Markdown Core, including level
jumps such as H1 to H3. Indentation reflects tree depth rather than inventing
missing heading levels. Long titles use ellipsis and a complete tooltip.
Chinese, Emoji, combining content, and duplicate titles remain display-safe.
Duplicate headings stay distinct through their parser-assigned node IDs and
anchors.

## Click behavior

Clicking a row never switches Source/Preview mode implicitly.

### Source mode

The UI obtains the selected item's source span from the current accepted
analysis result, creates a collapsed selection at `span.start()`, reveals the
selection, and focuses the existing Source Editor. Moving a caret is permitted
for read-only files; no transaction or revision change occurs.

### Preview mode

The UI obtains the same item's heading ID and asks the existing Native Preview
to reveal that node. The Preview retains focus and scroll ownership according
to the Shell interaction policy. If the node is absent from the currently
installed generation, the request is rejected instead of revealing a
numerically matching node from another snapshot.

## Current-heading selection

Source and Preview have independent observation paths but one selected row:

- Source mode reads the Source selection head, converts it to the canonical
  UTF-8 offset, and calls
  `DocumentAnalysisSession::heading_for_source_offset`. A heading containing
  the caret wins; otherwise the latest preceding heading is active.
- Preview mode consumes `PreviewEvent::VisibleHeadingChanged` only when the
  event subscription is qualified by the generation that installed the
  current Render Document.

Changing mode recomputes the selected row from that mode's current state.
Source movement does not overwrite a Preview error or scroll state, and a
Preview event does not move Source selection. Before the first heading and in
a heading-free document, the active heading is cleared.

## Pending, failure, and stale behavior

Every Outline update is traceable to a document session, revision, and
accepted generation. The panel rejects:

- a completion for a closed or replaced tab;
- a completion older than the latest request;
- a Preview event from an old installed generation;
- a Source selection event from a non-active session; and
- a reveal request whose node is not in the current accepted Outline.

These conditions are classified rather than silently remapped. Observable
diagnostics may contain identity, revision, generation, and counts, but never
the document body or complete render payload.

## Keyboard and accessibility baseline

Rows expose readable heading labels and level/depth context. The active row is
represented semantically, not by color alone. Keyboard traversal and Enter
activation follow visual order; focusable controls retain visible focus
treatment and the panel collapse action keeps its label and tooltip. Long
titles remain available through a tooltip.

Step 9C does not claim complete VoiceOver, rotor, or announcement acceptance;
those require user/platform verification.

## Read-only and persistence boundaries

Outline navigation may change selection or scrolling only. It cannot type,
paste, cut, replace, create Undo history, or advance `DocumentRevision`.

Expanded heading rows, selected heading, parse results, node IDs, and Outline
contents are transient. Step 9C does not add them to `state.json`. Workspace
tree expansion remains a separate Step 8 persisted model and must not be
confused with Outline hierarchy.

## Step boundary

Step 9C provides active-tab Outline display and navigation for Source and
Preview. It does not add document editing, save, autosave, watcher behavior,
file lifecycle, Split mode, WYSIWYG Edit, outline reordering, heading edits,
or cross-document symbol navigation.
