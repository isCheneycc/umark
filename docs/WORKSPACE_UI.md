# Workspace UI

Step 8B connects the renderer-neutral Workspace Core from Step 8A to the
formal GPUI application shell. It displays real filesystem metadata and real
Markdown documents, but deliberately keeps those documents read-only until
the file-lifecycle work in Step 10.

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
                  v
          one read-only SourceEditor
```

`umark-workspace` remains renderer- and executor-neutral. It owns canonical
path identity, tree metadata, scan generations, tab ordering, and restore
paths. `umark-ui` owns GPUI entities and view state. It invokes the established
`umark-document` UTF-8 loader on GPUI's background executor; it does not call
`fs::read_to_string`, parse file bytes itself, or save files. `umark-macos`
resolves the Application Support location, while `umark-app` owns persistent
state I/O and lifecycle scheduling.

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
  read-only in Step 8B, this transition cannot discard unsaved edits.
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

There is no filesystem watcher in Step 8B. Refresh Workspace is the only claim
of freshness and always starts a new scan generation.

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
entity identity before accepting Ready state. Tab switching, theme changes,
sidebar changes, and tree refreshes retain the entity; no second Rope, text
copy, or Undo stack is created.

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
or fake save state. The development Source Editor demo remains editable and is
visually identified as development-only; it is not a real document session.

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
- ready tab: formal read-only Source Editor;
- failed tab: typed message, Retry, and Close;
- development action: the pre-existing editable Source Editor demo.

Closing the last tab returns to the appropriate Welcome or Workspace-empty
surface without closing the application or discarding the tree. Edit, Preview,
and Split remain disabled. A real Markdown tab is labeled Source; it is not
presented as the future WYSIWYG Edit mode.

Startup restore treats a user-mutated tab set as authoritative. It does not
blindly append saved tabs after an Open/Close operation. If the user changes
the set while saved paths are being prepared, a checked tab-interaction
generation rejects the whole stale prepared set; close intent cannot be
reversed by a late restore completion. Welcome, Settings, and Developer
surfaces remain presentation overrides, and both immediate and deferred load
focus checks prevent a restored document from stealing focus from them.

## Deliberate boundaries

Step 8B does not implement editing or saving real files, dirty state, file
watching, external-change conflicts, autosave, rename/move/delete, Preview,
Outline data, Rich Editor, file associations, `.app` packaging, or DMG work.
The right panel remains an honest document-aware Outline placeholder. Step 9
owns Preview/Outline, and Step 10 owns the editable file lifecycle.
