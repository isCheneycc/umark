# Workspace File Operations

Step 10E adds controlled creation, Rename, Move, macOS Trash, and Finder
integration to the established Workspace shell. These operations change path
identity and filesystem structure; they do not create another text buffer or
become part of document Undo.

## Ownership

The responsibility boundary is deliberately narrow:

```text
umark-workspace
  lossless path/name validation
  containment and collision checks
  blocking New/Rename/Move jobs
  typed operation outcomes and errors

umark-macos
  public Foundation system Trash
  public AppKit Finder reveal

umark-ui
  user prompts and confirmation
  GPUI background dispatch
  generation and session coordination
  tab/persistence/watcher/Recovery reconciliation
```

`umark-workspace` remains renderer- and executor-neutral. It owns no GPUI
entity, window, watcher thread, or document text. `umark-macos` accepts and
returns Rust paths and typed result values; Foundation/AppKit objects do not
cross into Workspace or UI. `umark-ui` never invokes the Objective-C runtime
directly.

## Blocking job protocol

`WorkspaceFileOperationJob` is a self-contained `Send` blocking operation.
Before it can prepare a mutating job, the UI runs a renderer-neutral
`WorkspaceDirectoryPreflightJob` or `WorkspaceSourcePreflightJob` on GPUI's
background executor. The resulting opaque authorization binds the trusted
Workspace root, root-relative path, parent directory, and final no-follow
device/inode/kind evidence. The eventual job consumes that authorization and
revalidates it through stable root-relative directory handles immediately
before mutation. A same-path, same-kind replacement is therefore a typed
`AuthorizationChanged`, not a newly authorized object.

The UI then prepares one of these job variants and runs `run` on the same
background executor:

- `NewMarkdownFile`;
- `NewFolder`;
- `Rename`; or
- `MoveToDirectory`.

A successful `WorkspaceFileOperationOutcome` identifies the exact operation
kind, optional old path, new physical path, and whether that lexical path was
still verified after commit. `PathVerified` permits UI reconciliation;
`PathChanged` means the mutation committed through the original stable
directory handle but a concurrent path replacement made the returned path
untrusted. Failures retain an operation stage, affected path, and stable I/O
category. No job owns a document entity or performs UI reconciliation.

The shell admits one Workspace file operation at a time and gives it a checked
generation. A stale completion cannot mutate a newer shell state. Save As,
every active or queued document save, application-termination review,
pending/active close, Workspace-root selection/drop, and active conflict
presentation exclude file operations. Rename/Move preflight also rejects
loading/failed affected sessions, unresolved external state, path collisions
with another open tab, and Save-As target reservations. Conflicts arriving
during physical I/O are queued. Autosave decisions are globally deferred and
every eligible session is explicitly rearmed after completion or cancellation;
failures are not silently discarded. Rename/Move suspend affected Autosave and
watcher reconciliation before source authorization is captured and keep them
suspended while the system dialog is open. New File/Folder dialogs remain
bound to the directory authorized before the dialog; choosing another parent
requires starting the action from that directory. Move captures the directory
chosen by its system panel before constructing the job. A root-identity loss
during any preflight uses the same root-wide fail-closed path as a worker root
loss; an ordinary stale entry authorization rejects only the uncommitted
operation and returns to watcher conflict policy.

## Names, containment, and collision safety

Names remain `OsString`; paths remain `PathBuf`. Lossy strings are used only
for labels and diagnostics, never as filesystem identity. A name must be one
non-empty normal component. Umark rejects NUL, separators, `.`, `..`, root
components, and path escape. Markdown creation recognizes `.md`, `.markdown`,
`.mdown`, `.mkd`, and `.mkdn` case-insensitively and appends `.md` when a
user-supplied name has no extension.

At Workspace creation, Umark captures the selected display entry before and
after canonicalization, re-resolves it, and requires both the no-follow display
identity and canonical target device/inode to remain coherent. A selection
replacement during capture is a typed `RootChangedDuringResolution`, never a
mixed display/canonical root. Each operation reopens that root from a trusted
`/` descriptor one
component at a time using `DIRECTORY | NOFOLLOW`, verifies the recorded
identity, then opens every requested parent relative to that stable descriptor.
Mutation uses the resulting source/destination directory descriptors rather
than resolving an absolute path again. Missing, symlinked, non-directory, or
physically replaced canonical-root components are uniformly reported as
`WorkspaceRootChanged`. Intermediate directory symlinks and lexical escape are
rejected; a leaf symlink remains an exact no-follow entry that may itself be
renamed, moved, or sent to Trash.
The Workspace root itself cannot be renamed or moved by an entry job. Moving a
directory into itself or a descendant is rejected.

Creation never overwrites:

- explicit Markdown creation uses `OpenOptions::create_new`;
- the default sequence atomically tries `Untitled.md`, `Untitled 2.md`, and so
  on until one `create_new` succeeds; and
- folder creation uses a private, collision-safe staged directory, opens that
  exact directory with `DIRECTORY | NOFOLLOW`, then publishes it with the same
  atomic `NOREPLACE` primitive. A rare staging/publish verification failure is
  explicit and retains the private stage for inspection rather than deleting a
  pathname that another process may have replaced.

Rename/Move also never overwrites. On macOS and Linux, Umark uses exactly
`rustix` 1.1.4 with default features disabled and only `fs`, calling
`renameat_with(..., RenameFlags::NOREPLACE)`. This avoids the time-of-check /
time-of-use race inherent in checking a destination and then calling
`std::fs::rename`. Source and destination devices are checked and cross-volume
moves are rejected; Step 10E does not implement copy-then-remove.

After mutation, Umark reopens the expected parent through the trusted root and
compares physical identities. If an ancestor changed concurrently, the core
returns committed `PathChanged` evidence instead of pretending the lexical
destination is safe. The UI never opens or retargets to that path: it closes
the untrusted Workspace, marks every accepted root-backed session
`Inaccessible`, closes Loading/Failed root tabs so late loads and Retry cannot
revive them, and requires the user to reopen and inspect the Workspace. The
same root-wide fail-closed path handles pre-mutation `WorkspaceRootChanged`.
This also installs a sticky persistence-identity latch: watcher reactivation,
an exact same-byte probe, and an already queued Autosave cannot restore write
authority to a replacement tree. Only closing the session or a committed Save
As to a newly verified target clears the latch. Explicit Recreate uses that
same verified, missing-precondition Save-As lane and clears it only after the
new file commits.

## Creation behavior

New Markdown File and New Folder are available only with an active Workspace.
The selected directory is the parent; for a selected file, its containing
directory is used; otherwise the root is used.

A new Markdown file is empty, then the ordinary document-open pipeline creates
its single tab and sole `Entity<DocumentBuffer>`. Failure does not create a
partial session. A new folder contains no generated README. Successful
creation starts an ordinary generation-checked tree refresh; folder creation
retains the parent as expanded.

## Rename and Move reconciliation

Rename stays within the source parent. Move uses the public directory chooser
and accepts only a destination inside the current Workspace. Tree drag is not
implemented.

Before physical I/O, the shell computes every affected open-tab path. A
directory operation includes all open descendants. After the blocking
no-replace operation succeeds, one main-context reconciliation updates:

- pure `TabModel` display and canonical paths, including title;
- the `UiDocumentSession` descriptor;
- `DocumentPersistenceSession` target while retaining its exact file revision,
  clean/dirty state, and save point;
- path-only application-state identity;
- Workspace tree selection and expanded paths;
- watcher targets/probe identity and self-save evidence; and
- current Recovery metadata for each affected session.

The existing `Entity<DocumentBuffer>`, Source Editor, Preview, analysis owner,
selection, and Undo history are retained. Path-sensitive Preview image
requests and decoded resources are invalidated and re-requested from the new
document directory; stale old-path completions are rejected. Rename/Move never
enters document Undo and never materializes or rewrites Markdown. A 10 MiB
integration fixture locks the same-entity behavior across file and directory
path changes.

After reconciliation, Umark performs one normal tree refresh and watcher
reconfiguration. Deferred exact watcher probes and Autosave resume only under
the new identity. The UI presents a one-time notice that relative Markdown
links and images were not rewritten.

## Move to Trash

Trash is not permanent deletion. Before showing confirmation, Umark captures
the target's exact no-follow device/inode/kind identity. Workspace-contained
targets are resolved through the stable root; display aliases to outside
targets still retain a Workspace root token. Immediately after confirmation,
the root and item are revalidated.
`umark-macos::move_item_to_trash_if_identity` then calls the public Foundation
`NSFileManager`
`trashItemAtURL:resultingItemURL:error:` API. It runs as background filesystem
work through a Foundation file-reference URL, returns a typed
`TrashItemOutcome`, and never falls back to `remove_file`, `remove_dir_all`, or
any other permanent-delete path. The resulting Trash item must have the same
physical identity. Workspace root identity is checked again on every
non-root completion path.

Every Trash request shows its confirmation only after identity capture and
describes that macOS Trash is used. A path replacement before the native call
performs no mutation. On native failure, the adapter explicitly checks whether
the exact source identity was preserved. `FailurePreservation` and
`AfterNativeCommit` uncertainty are never reported as an ordinary safe failure:
Workspace sessions fail closed root-wide, while loose sessions become
inaccessible/read-only. Both paths use the same sticky persistence-identity
latch, which can be cleared only by closing the session, completing Save As to
a newly verified target, or successfully committing explicit Recreate through
the same verified Save-As lane.

After success:

- an open file tab remains open;
- dirty local content, Undo, and Recovery remain available;
- its persistence external state becomes `DeletedOnDisk`;
- Autosave does not recreate the old target;
- trashing a directory applies that state to every open descendant tab; and
- trashing the Workspace root closes the tree/root model but retains those
  open tabs as missing-on-disk sessions.

A descendant that was still Loading when its parent entered Trash never
becomes Ready from a late result. Its load ticket is permanently closed and
the retained tab becomes a typed, non-retryable `MovedToTrash` error surface.
Already accepted Ready documents retain their bytes and use `DeletedOnDisk`.

The adapter inspects the exact source without following the final symlink.
Affected sessions are the stable union of canonical and display subtrees, so a
Workspace selected through a symlink cannot omit tabs opened through nested
aliases. Trashing a
selected file or Workspace-root symlink moves only that link, never its target.
Canonical target-backed sessions remain `InSync`; any tab display path that
depended on the removed alias is retargeted to its still-existing canonical
path so restore and Finder actions do not persist a dead alias. The same
per-session physical classification handles a real directory containing an
alias to an outside document: only the alias path disappeared, so the outside
target remains `InSync` rather than being mislabeled `DeletedOnDisk`. Sessions known
to be `DeletedOnDisk` or `Inaccessible` are excluded from watcher target
planning; a later successful Save As returns that session to normal coverage
without missing siblings poisoning the replacement watcher.

The existing conflict/recreate/Save As/close policy remains authoritative.

## Reveal in Finder

`umark-macos::reveal_item_in_finder` uses public
`NSWorkspace::activateFileViewerSelectingURLs` on the macOS main thread. It
can reveal the Workspace root, a selected tree item, a file-backed tab, or a
Preview local-image resource. Image reveal first runs the same background
containment, no-symlink, ordinary-file resolver as the bounded image loader;
only the final Finder call runs on the main thread. Root, tree, and tab reveal
preserve selected path and symlink identity instead of canonicalizing it.

For a missing item, Umark selects its immediate existing directory parent and
returns `SelectedExistingParent`. If neither target nor a usable parent exists,
the operation returns a typed error. It never panics or reconstructs a path
from lossy UI text.

## Menus and operation state

The file tree context menu provides New Markdown File, New Folder, Rename,
Move, Reveal in Finder, Move to Trash, and Refresh. The root header exposes
Reveal in Finder and Move Workspace to Trash. The tab context menu provides
Save, Save As, Reveal in Finder, Move to Trash, Close, Close Others, and Close
Right. Preview image resources expose Finder reveal through their secondary-
click interaction.

Mutating items are disabled while another file operation or system path dialog
owns the interaction. Loading/error/Untitled sessions do not pretend to support
file-backed actions. Any unresolved external state or active save in an
affected descendant blocks Trash before confirmation; conflict is never hidden
behind the generic prompt. Conflict and active-save state are checked before
physical Rename, Move, or Trash reconciliation.

## Deliberate limits

Step 10E does not implement automatic Markdown link or image rewriting, tree
drag-to-move, cross-volume copy/remove, batch rename, Git operations, or
permanent delete. It also does not add a second incremental tree index: the
accepted Workspace scanner remains the only tree truth.

Relative Markdown navigation is specified separately in
`RELATIVE_MARKDOWN_LINKS.md`. Rich Editor remains Step 11 and was not executed
as part of this work.
