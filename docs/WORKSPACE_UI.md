# Workspace UI

Step 8B connects the renderer-neutral Workspace Core from Step 8A to the
formal GPUI application shell. Step 9C adds revision-aware background analysis,
a native Preview, and a real Outline for those sessions. Real Markdown
documents remain read-only until the file-lifecycle work in Step 10.

## Ownership and data flow

The integration keeps the crate boundary explicit:

```text
GPUI public path panel / Finder external-path drop
        |
        v
umark-ui background preparation
        |
        +--> WorkspaceRoot + WorkspaceScanJob
        |         |
        |         v
        |    WorkspaceTree -> WorkspaceUiModel -> GPUI uniform_list
        |
        +--> load_utf8_file_blocking
                  |
                  v
          one Entity<DocumentBuffer>
                  |
                  +--> one read-only SourceEditor
                  |
                  v
          committed DocumentSnapshot
                  |
                  v
          DocumentAnalysisSession
                  |
                  v
          ParseJob on GPUI background executor
                  |
                  v
          one accepted ParsedDocument
                  |
                  +--> existing NativePreview
                  `--> virtualized Outline
```

`umark-workspace` remains renderer- and executor-neutral. It owns canonical
path identity, tree metadata, scan generations, tab ordering, restore paths,
and the renderer-neutral analysis owner. `umark-ui` owns GPUI entities,
timers, worker dispatch, and view state. It invokes the established
`umark-document` UTF-8 loader and prepared parser jobs on GPUI's background
executor; it does not call `fs::read_to_string`, parse file bytes itself,
reparse for Outline, or save files. `umark-macos` resolves system boundaries,
while `umark-app` owns persistent state I/O and lifecycle scheduling.

## Native path acquisition

Open File and Open Folder use the locked GPUI revision's public
`prompt_for_paths` API. Umark does not draw a fake picker and does not bridge
to private AppKit APIs.

- Open File accepts multiple selections, then keeps only `.md`, `.markdown`,
  `.mdown`, `.mkd`, and `.mkdn` files using case-insensitive extension
  matching.
- Open Folder accepts one directory and replaces the indexed Workspace root.
- Every folder choice receives a checked request generation before
  canonicalization, so a slow result from an earlier panel/drop cannot replace
  a later root choice.
- Root-path resolution and the currently displayed root's scan keep separate
  Loading/Error ownership. A restored-root scan cannot clear a newer folder
  request failure or end its loading state early.
- Replacing the root clears the old tree and expansion state but retains
  already open document tabs as loose files. Because all real files are
  still read-only in Step 9C, this transition cannot discard unsaved edits.
- Cmd-O and Cmd-Shift-O route to these operations through the centralized
  Shell action context.

The shell also consumes GPUI's public `ExternalPaths` drop payload. The first
dropped directory becomes the Workspace, dropped Markdown files open in drop
order, images produce a future-attachment diagnostic, and unsupported paths
produce a non-blocking diagnostic. No private drag-and-drop API is used.

Operational path identity always remains `PathBuf`/`OsString`. Labels and
tooltips may be lossy display strings, but those strings are never converted
back into paths. Finder reveal is enabled only when the display path is valid
UTF-8 because the locked public GPUI macOS implementation currently exposes a
UTF-8-only reveal path. This affects only that convenience action, not file or
tab identity.

Symbolic-link Markdown selections are rejected before a tab is created and
the diagnostic asks the user to open the real target. This matches the
established document loader's no-symlink policy and avoids a failed alias tab
poisoning canonical-path deduplication for its real target.

## Background scan and tree view

Opening or refreshing a Workspace prepares a `WorkspaceScanJob` and schedules
its blocking traversal on GPUI's background executor. The main context accepts
only the current coordinator generation. A stale, foreign, or duplicate
completion cannot replace the displayed tree.

The Step 8A scan policy remains authoritative:

- `.gitignore`, nested ignore rules, `.ignore`, and Git exclude sources are
  honored by `ignore` 0.4.33;
- dotfiles and `.git` are hidden by default;
- descendant symbolic-link directories are classified but never followed;
- directories, Markdown, images, and remaining visible entries use stable
  category/natural ordering;
- scans return explicit partial diagnostics at 100,000 nodes or depth 128.

`WorkspaceUiModel` owns renderer-side expansion and selection as tree IDs plus
lossless paths. Expansion paths survive a manual refresh and are remapped to
the new tree. Open tabs do not close merely because a refreshed tree no longer
contains their path.

The sidebar uses `WorkspaceTree::visible_flattened` and GPUI `uniform_list`.
The indexed tree may contain 100,000 nodes, but the render closure builds rows
only for the visible range; it does not retain one GPUI View per node. A
bounded virtual-window planning API is separately tested without allocating
row views.

Tree interactions are direct and honest:

- a single click selects a row;
- a directory disclosure or double-click toggles expansion;
- double-click or Enter on Markdown opens or focuses its tab;
- images remain selectable but do not pretend to be document tabs;
- unsupported files are shown with subdued semantics rather than fake
  capabilities;
- activating a tab attempts to reveal its path by expanding known ancestors.

The accepted tree is re-revealed after each scan, and the uniform-list scroll
handle brings the selected active file into view. Empty accepted trees show a
real empty state instead of an unexplained blank panel.

There is still no filesystem watcher in Step 9C. Refresh Workspace is the only
claim of freshness and always starts a new scan generation.

## Real document sessions

`TabModel` remains the pure ordering/deduplication authority. `umark-ui` pairs
each `TabDescriptor` with a `UiDocumentSession` whose state is Loading, Ready,
or Failed. Canonical paths implement open-or-focus deduplication, including
loose files outside the current Workspace.

The load pipeline is:

```text
selected path
  -> background canonicalize and Markdown classification
  -> loading tab
  -> background load_utf8_file_blocking
  -> generation acceptance on the main context
  -> one Entity<DocumentBuffer>
  -> SourceEditor over that same Entity
  -> Ready
```

`DocumentLoadCoordinator` coalesces an in-flight canonical path and attaches a
checked generation to every request. Closing a loading tab marks its session
closed. Late, stale, foreign, duplicate, or closed-session completions are
discarded before a document entity can be created, so they cannot resurrect a
tab or replace newer state.

Path preparation before a tab exists has a separate checked user-intent
sequence. Closing a canonical path records a newer per-path close intent;
therefore an older duplicate Open File or Finder-drop preparation cannot
reopen that path after Close. A later explicit open has a newer intent and is
accepted, while unrelated paths are not globally canceled.

The established loader preserves UTF-8 BOM and preferred-line-ending metadata
and returns a `FileRevision`. Invalid UTF-8, permission errors, disappearance
during load, and the 64 MiB physical-file limit become typed, user-readable
error-tab states. A failure in one tab does not block another tab. Retry uses a
new load generation.

A Ready session contains exactly one `Entity<DocumentBuffer>`. Its
`SourceEditor` receives that same entity, and the session invariant checks the
entity identity before accepting Ready state. Step 9C extends that same UI
session with one analysis owner and one persistent Native Preview. Tab
switching, theme/mode changes, sidebar changes, accepted reparses, and tree
refreshes retain all three entities; no second Rope, source text copy, or Undo
stack is created.

## Read-only contract

Every real file opens with `SourceEditor::set_read_only(true)`. The guard is at
the editor mutation boundary, not merely a visual overlay:

- typing, marked-text/IME updates, composition commit/unmark, Delete,
  Backspace, Cut, Paste, Replace Current, Undo, and Redo cannot mutate the
  document;
- mutating action handlers are absent from the read-only render tree so native
  menu validation can disable them;
- Copy, Select All, Find/Find Next/Find Previous, selection, scrolling, and
  viewport behavior remain available;
- rejected mutations leave `DocumentRevision` unchanged and produce an
  observable editor diagnostic.

The tab/editor chrome shows a restrained read-only lock and the message that
editing and saving arrive with the file-lifecycle step. There is no dirty dot
or fake save state. Preview, Outline navigation, links, Copy Code, and mode
switching cannot create a document transaction. The development Source Editor
demo remains editable and is visually identified as development-only; it is
not a real persisted file session.

## Tabs and central surfaces

The static Step 7 tab is replaced by real tab chrome when documents are open.
Tabs preserve stable order and expose active, loading, ready/read-only, and
error states. Close, Close Others, Close Right, Next, and Previous delegate to
`TabModel`; middle-click close is wired through the public mouse API where
available. A repeated canonical path focuses its existing tab. The strip is
horizontally scrollable and automatically brings the active tab into view, so
five to ten tabs remain reachable without shrinking labels into ambiguity.

Opening a real root or file exits every development surface before presenting
the product Workspace. `Show Welcome` is an explicit transient presentation
override: it does not close or mutate active tabs, and activating a real tab
returns to the document surface.

Central surface selection is truthful:

- no Workspace and no tab: Welcome with real Open File/Open Folder actions;
- Workspace but no tab: select-a-Markdown-file empty state;
- loading tab: restrained loading state;
- ready Source-mode tab: formal read-only Source Editor;
- ready Preview-mode tab with accepted analysis: native Preview;
- pending Preview without last-good content: restrained preparation state;
- pending/failed Preview with last-good content: retained Preview plus an
  observable status/error and Retry;
- failed tab: typed message, Retry, and Close;
- development action: the pre-existing editable Source Editor demo.

Closing the last tab returns to the appropriate Welcome or Workspace-empty
surface without closing the application or discarding the tree. Source and
Preview are enabled honestly for the active Ready session; Split remains
disabled and no working WYSIWYG Edit is shown. Source is a temporary mode, not
the future Edit surface.

Startup restore treats a user-mutated tab set as authoritative. It does not
blindly append saved tabs after an Open/Close operation. If the user changes
the set while saved paths are being prepared, a checked tab-interaction
generation rejects the whole stale prepared set; close intent cannot be
reversed by a late restore completion. Welcome, Settings, and Developer
surfaces remain presentation overrides, and both immediate and deferred load
focus checks prevent a restored document from stealing focus from them.

## Analysis and Preview integration

When a real load becomes Ready, the UI obtains a committed snapshot from the
session's sole document entity and asks `DocumentAnalysisSession` to prepare.
Any new `ParseJob` runs on GPUI's background executor. Completion returns to
the main context and must pass tab-exists, session, revision, generation,
origin, and duplicate checks before it can update the existing Preview and
Outline.

The accepted `ParsedDocument` is shared. Its `Arc<RenderDocument>` is installed
with `NativePreview::set_document`; its existing Outline drives the right
sidebar. Neither consumer parses Markdown. An accepted latest error remains
visible and retains last-good Preview/Outline when present. A closed tab or
obsolete worker cannot resurrect a session or roll its accepted state back.

The editable development demo listens to the formal Source Editor document-
changed event and uses a 60 ms GPUI debounce. Timer expiry validates the
latest intent and document revision. Active composition blocks committed
snapshot/job creation; composition commit or cancel schedules the resulting
committed revision. The input path never waits for parsing, and no Tokio
runtime is introduced.

Each tab retains Source/Preview mode, Preview scroll, Source selection,
visible heading, and last accepted revision in memory. Step 9C does not add
those derived/transient values to application state; restored tabs start in
Source and analyze asynchronously after their normal Ready transition.

## Outline integration

The right sidebar projects the active session's accepted H1–H6 hierarchy into
lightweight depth-first rows and uses a virtual list. Pending/error states
retain last-good rows and show an honest status. Long headings use ellipsis
and a tooltip; duplicate titles retain distinct parser-assigned identities.

In Source mode, a row click uses the current Outline item's `SourceSpan` to
move/reveal a collapsed selection and focus the existing read-only editor. In
Preview mode, the same item's `RenderNodeId` reveals the existing Preview.
Clicking never changes mode or document revision.

Source current-heading selection uses the active selection head and the
analysis session's source-offset query. Preview current-heading selection uses
a `VisibleHeadingChanged` event qualified by the generation that installed
the current Render Document. Old events and non-active-session selection
events are rejected.

## Preview side effects

Native Preview remains a pure presentation component over Render Model and
theme. It emits classified events and performs no file, network, or system
I/O.

- In-document anchors reveal a heading from the current accepted Outline.
- HTTP(S) and mail links may reach only a public macOS system-open boundary.
- JavaScript, data, file, custom, and unknown schemes are rejected.
- Relative Markdown stays distinct and is either routed through the existing
  tab open/focus path or shown as honestly pending; it is never opened as an
  external URL by mistake.
- Code copy uses GPUI's clipboard without logging the literal or changing the
  document revision.
- Image destinations remain untrusted local-resource requests. The background
  UI boundary supports PNG, JPEG, and static WebP only after strict relative-
  path/symlink/ordinary-file checks, a 32 MiB byte cap, pre-decode dimension and
  16 MiPixel budgets, native decode, and stale tab/generation acceptance. GIF,
  SVG, AVIF, animated WebP, and network images are not loaded. Each Preview
  limits concurrent requests to two and its decoded cache to 32 images /
  33,554,432 pixels; saturation is queued and cache overflow is explicit.

See `PREVIEW_INTEGRATION.md` and `OUTLINE_SIDEBAR.md` for the complete
generation, resource, virtualization, and navigation contracts.

## Deliberate boundaries

Step 9C does not implement editing or saving real files, dirty state, file
watching, external-change conflicts, autosave, rename/move/delete, Split,
WYSIWYG Edit, file associations, `.app` packaging, or DMG work. Preview remains
native and uses no WebView; raw HTML and diagrams remain inert. Parse/render/
Outline/mode/scroll state is not persisted. Step 10 owns the editable file
lifecycle and future Split integration, while Step 11 owns Rich Editor.
