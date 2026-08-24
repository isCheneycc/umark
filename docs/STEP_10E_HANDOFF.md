# Step 10E Handoff: Workspace File Operations and Relative Links

## Status and commit lookup

The immutable Step 10E baseline is:

```text
b4a0c4331a5734ace92c35abe5058c5dfb0ee8ee
feat(ui): add source preview split mode
```

The completion commit is intentionally not hard-coded into the document that
it contains. After checkout, resolve it with:

```bash
git log -1 --format=%H -- docs/STEP_10E_HANDOFF.md
```

Required subject:

```text
feat(workspace): add file operations and Finder integration
```

ADR 027 belongs to Step 10D. Step 10E uses ADR 028.

## Delivered behavior

### Controlled Workspace operations

`umark-workspace` now provides renderer- and executor-neutral blocking jobs for
New Markdown File, New Folder, Rename, and Move. Names and paths retain
`OsString`/`PathBuf` identity. Jobs validate one safe component, canonical
Workspace containment, collision policy, descendant moves, and device
boundaries before returning typed old/new path evidence.

Markdown creation uses atomic `create_new`; its default sequence is
`Untitled.md`, `Untitled 2.md`, and later checked values. A user name without an
extension receives `.md`. Folder creation builds a private staged directory,
opens that exact entry with `DIRECTORY | NOFOLLOW`, and atomically publishes it
with `NOREPLACE`; it does not generate a README. An unverifiable staging or
publish failure is explicit and retains the private stage rather than risking
deletion of a pathname replacement.

Rename/Move use exact `rustix` 1.1.4 with default features disabled and only
`fs`. Workspace selection captures coherent display no-follow identity and
canonical target device/inode observations before accepting the root; a racing
selection replacement is rejected as `RootChangedDuringResolution`.
Each job reopens the canonical root from a trusted `/` descriptor with
`DIRECTORY | NOFOLLOW`, opens parents relative to stable descriptors, and uses
`renameat_with(..., NOREPLACE)` for one no-overwrite mutation. Cross-volume
moves are rejected and no copy/remove fallback is attempted.

The Shell never authorizes a destructive object merely by remembering its
path across a system dialog. Background directory/source preflight jobs capture
opaque root-relative no-follow authorizations. Rename/Move capture the source
before showing the dialog and suspend affected Autosave/watcher work for that
entire interval; Move captures the chosen destination directory after the
panel returns. New File/Folder stay bound to the directory captured before the
filename dialog. Every worker reopens and exactly matches the authorization
immediately before mutation, so a same-path, same-kind replacement produces a
typed rejection. A preflight root-token loss follows root-wide fail-closed
handling, while an ordinary stale entry authorization remains an uncommitted
operation error.

Every result is post-verified by reopening the expected parent through the
trusted root and comparing physical identity. A pre-mutation root-chain loss
returns `WorkspaceRootChanged`; a mutation that committed through its stable
descriptor but lost lexical path trust returns `PathChanged`. Neither is
treated as a normal error/ordinary success: the Shell closes the untrusted
Workspace, marks all accepted root-backed documents inaccessible, invalidates
Loading/Failed tabs and late completions, and never opens or retargets to the
unverified path. A sticky persistence-identity latch also blocks watcher
coverage, exact same-byte acknowledgement, delayed Autosave, and ordinary
Save; only a committed Save As to a verified target, an explicit Recreate
committed through that same missing-precondition Save-As lane, or closing the
session clears it.

### Same-entity path reconciliation

The Shell runs blocking jobs on GPUI's background executor under one checked
file-operation generation. Rename/Move preflight all affected open sessions;
a directory operation includes descendant tabs. Any active/queued document
save, unresolved external state, loading/error affected state, target-tab
collision, Save-As reservation, root selection/drop, and concurrent
close/conflict/termination/file-dialog work block the operation.

Successful reconciliation retargets tab display/canonical paths, titles,
persistence identity and exact file-revision context, path-only application
state, Workspace selection/expansion, watcher targets, and Recovery source
metadata. It preserves each sole `Entity<DocumentBuffer>`, Source Editor,
Preview, analysis owner, save point, dirty state, selection, and Undo history.
Affected Autosave/watcher work is suspended during the physical move and
resumed only after the handoff. Pending/active close, Save As, conflict review,
Workspace-root changes, external folder drops, and termination review are
mutually exclusive with this lane. Conflicts arriving during I/O are deferred,
and cancellation rearms every eligible Autosave session.

Rename, Move, and Save As invalidate path-sensitive Preview image tickets and
decoded resources without replacing the Preview entity. Old-parent results are
stale; visible images are requested again against the accepted new path.

Rename/Move never enters document Undo and never changes Markdown bytes. The
Shell reports that relative links and images were not rewritten.

### Native Trash and Finder

`umark-macos` adds Rust-only typed adapters over public macOS APIs:

- `move_item_to_trash_if_identity` uses Foundation
  `NSFileManager.trashItemAtURL:resultingItemURL:error:` as background work;
- `reveal_item_in_finder` uses
  `NSWorkspace.activateFileViewerSelectingURLs` on the main thread.

Trash never falls back to permanent deletion. Before confirmation, the Shell
captures exact no-follow device/inode/kind identity; after confirmation, it
revalidates the Workspace root and the item, then the native adapter uses a
file-reference URL and verifies the resulting Trash identity. Native failure
performs an explicit exact-identity preservation check and returns typed
evidence. `AfterNativeCommit` or preservation uncertainty fails closed rather
than claiming the original still exists. Ambiguous loose-file sessions receive
the same sticky read-only persistence latch. Open affected
tabs remain alive and become `DeletedOnDisk`; dirty content and Recovery stay
available. A directory affects descendant tabs. Moving the Workspace root to
Trash closes the root/tree state but retains open tabs. Missing Finder targets
reveal their immediate existing directory parent when possible, otherwise
return a typed error.

A Workspace opened through a display symlink or aliased ancestor binds both
the selected display path's original no-follow identity and the canonical-root
token. Replacing that display alias before Trash preflight produces
`TrashTargetChanged`; replacing it after confirmation is rejected by the
native identity check. The replacement is never accepted as the requested
Workspace root.

If an affected descendant was still Loading, Trash closes its load ticket and
retains the tab as a typed, non-retryable `MovedToTrash` surface. A delayed
background load cannot restore it to Ready or re-enable writes to the removed
path.

The affected set is the union of canonical and display subtrees, including
nested aliases beneath a symlink-selected Workspace root. The Trash adapter
records whether the exact source is a symlink. Moving a file
or Workspace-root alias never moves its canonical target: target-backed
sessions stay `InSync`, and any dead alias-backed tab path switches to the
existing canonical target. A real directory containing an alias to an outside
document likewise retargets that alias-only tab instead of falsely marking the
outside file deleted. Any unresolved external state in an affected tab blocks
the generic Trash prompt. Known `DeletedOnDisk`/`Inaccessible` sessions are
excluded from watcher target replacement, so a later Save As can regain
coverage even while sibling deleted tabs remain open.

### Relative Markdown navigation

Preview's `RelativeDocument` classification now routes through a renderer-
neutral resolver on the background executor. The resolver joins the current
document parent, lexically normalizes, canonicalizes an existing Markdown file,
and classifies it as Workspace-contained or Loose. Dangerous/custom/file/data
schemes, absolute/network paths, queries, malformed destinations, missing
targets, directories, and non-Markdown files are rejected without a network
request.

The canonical target uses the ordinary open-or-focus pipeline, preserving tab
deduplication and the sole-document invariant. A fragment waits for accepted
revision-aware analysis, then reveals the shared heading mapping in Preview
and Source. A missing heading leaves the target open and produces a
non-blocking notice. Relative image links remain on the existing bounded image
resource lane. Navigation binds both Preview generation and the source
canonical path, preventing a late pre-Rename/Move resolution from opening the
wrong target. Preview image resources can request Finder reveal only after the
same background containment/no-symlink/ordinary-file validation succeeds.

### Menus

The tree context menu provides New Markdown File, New Folder, Rename, Move,
Reveal in Finder, Move to Trash, and Refresh. The Workspace root header
provides Reveal and Move Workspace to Trash. The tab menu provides Save, Save
As, Reveal in Finder, Move to Trash, Close, Close Others, and Close Right.
Preview images expose Finder reveal through a secondary click.
Mutating operations are disabled while another operation or relevant system
dialog is active. Trash always presents a non-permanent-delete confirmation.

## Files and modules

The Step 10E implementation is contained in:

- `Cargo.toml`
- `Cargo.lock`
- `THIRD_PARTY_NOTICES.md`
- `apps/umark-app/src/bootstrap.rs`
- `crates/umark-macos/src/finder.rs`
- `crates/umark-macos/src/lib.rs`
- `crates/umark-ui/src/actions.rs`
- `crates/umark-ui/src/document_session.rs`
- `crates/umark-ui/src/document_surface.rs`
- `crates/umark-ui/src/file_sidebar.rs`
- `crates/umark-ui/src/preview_integration.rs`
- `crates/umark-ui/src/shell.rs`
- `crates/umark-ui/src/source_editor_demo.rs`
- `crates/umark-ui/src/tab_bar.rs`
- `crates/umark-ui/src/workspace_ui.rs`
- `crates/umark-preview/src/inline_renderer.rs`
- `crates/umark-preview/src/preview.rs`
- `crates/umark-workspace/Cargo.toml`
- `crates/umark-workspace/src/file_operations.rs`
- `crates/umark-workspace/src/lib.rs`
- `crates/umark-workspace/src/relative_markdown_link.rs`
- `crates/umark-workspace/src/save.rs`
- `docs/WORKSPACE_FILE_OPERATIONS.md`
- `docs/RELATIVE_MARKDOWN_LINKS.md`
- `docs/adr/028-workspace-file-operations.md`
- this handoff and related documentation updates.

The 15-package internal Umark graph, GPUI revisions, Rust 1.97.1, Apple Silicon
target, and macOS 14 deployment target remain locked.

## Automated evidence

Focused implementation suites completed during Step 10E integration:

| Validation | Result |
|---|---|
| `umark-workspace` | **160 passed, 0 failed** |
| `umark-ui` | **186 passed, 0 failed** |
| `umark-macos` | **31 passed, 0 failed** |
| Create/collision/name/containment behavior | **Covered by focused tests** |
| File and directory Rename/Move | **Covered by focused tests** |
| Open/subtree tab retarget | **Covered by focused tests** |
| Watcher/persistence/Recovery retarget | **Covered by focused tests** |
| File/directory/root Trash state planning | **Covered by focused tests** |
| Finder existing/missing-target planning | **Covered by focused tests** |
| Relative same-parent/parent/Loose/CJK/Emoji paths | **Covered by focused tests** |
| Fragment reveal and missing-anchor behavior | **Covered by focused tests** |
| Non-UTF-8 identity safety | **Covered by focused tests** |
| 10 MiB Rename/Move same-entity behavior | **Covered by focused tests** |
| No Markdown link rewrite | **Covered by focused tests** |

The final exact-candidate gate completed on the final source candidate.
Automated results are not a claim that the remaining native/manual behavior
passed:

| Final validation | Result |
|---|---|
| Official rustup Rust 1.97.1 / arm64 / macOS 14 | **Passed** |
| GPUI revision / exact 15-package graph | **Passed** |
| Workspace check / Rustfmt / all-target Clippy `-D warnings` | **Passed** |
| Full Workspace tests | **837 unit + 1 doctest passed, 0 failed** |
| Warning-denied Rustdoc | **Passed** |
| FFI staticlib / Swift Probe | **F1; both arm64; Probe macOS minos 14.0** |
| Clean native termination smoke | **Public macOS termination request entered the bridge; final flush completed; Cargo exit 0** |
| `git diff --check` | **Passed** |

## Verification commands

Run with official rustup Rust 1.97.1 and the macOS 14 environment:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"

./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh

rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-workspace --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings

rustup run 1.97.1 cargo test -p umark-document --locked
rustup run 1.97.1 cargo test -p umark-workspace --locked
rustup run 1.97.1 cargo test -p umark-ui --locked
rustup run 1.97.1 cargo test --workspace --locked

RUSTDOCFLAGS="-D warnings" \
rustup run 1.97.1 cargo doc \
  -p umark-document \
  -p umark-workspace \
  -p umark-ui \
  --no-deps \
  --locked

./scripts/test-ffi-spike.sh
cargo run -p umark-app --locked
git diff --check
```

`cargo tree -p umark-workspace` must show exact Notify 8.2.0 and exact Rustix
1.1.4, with no Tokio and no second GPUI source.

## Manual verification

The exact Cargo candidate launched, installed the termination bridge, opened
the Recovery editing gate, accepted a public macOS native termination request,
completed both final state flushes, and exited with status 0. The raw Cargo
executable has no application bundle identifier and was not addressable by the
available accessibility controller, so the literal menu/window interactions
and visual/system checks below remain **Needs user manual verification**. Use
only an automatically generated disposable Workspace, for example
`mktemp -d /tmp/umark-manual-qa.XXXXXX`; never use important documents.

1. Open Folder — **Needs user manual verification**.
2. Open File — **Needs user manual verification**.
3. Finder Drag & Drop — **Needs user manual verification**.
4. Edit a real file — **Needs user manual verification**.
5. Cmd-S — **Needs user manual verification**.
6. Continue typing during Save; newer input remains dirty — **Needs user manual verification**.
7. Save As — **Needs user manual verification**.
8. Dirty close Save / Don't Save / Cancel — **Needs user manual verification**.
9. Multiple dirty tabs Quit — **Needs user manual verification**.
10. 800 ms Autosave — **Needs user manual verification**.
11. Tab-switch Autosave — **Needs user manual verification**.
12. Untitled Recovery — **Needs user manual verification**.
13. Recovery after forced termination — **Needs user manual verification**.
14. Clean external edit auto-reload — **Needs user manual verification**.
15. Dirty external edit conflict — **Needs user manual verification**.
16. Reload / Keep Local / Save As — **Needs user manual verification**.
17. External delete — **Needs user manual verification**.
18. Source / Preview / Split — **Needs user manual verification**.
19. Split divider — **Needs user manual verification**.
20. New Markdown File — **Needs user manual verification**.
21. New Folder — **Needs user manual verification**.
22. Rename file and directory — **Needs user manual verification**.
23. Move file and directory — **Needs user manual verification**.
24. Trash and confirm the item in Finder Trash — **Needs user manual verification**.
25. Reveal in Finder — **Needs user manual verification**.
26. Relative Markdown link and heading reveal — **Needs user manual verification**.
27. Outline in Source / Preview / Split — **Needs user manual verification**.
28. Light / Macchiato — **Needs user manual verification**.
29. Narrow-window layout — **Needs user manual verification**.
30. Native menus and context menus — **Needs user manual verification**.
31. Traffic Lights — **Needs user manual verification**.
32. Window drag — **Needs user manual verification**.
33. Application-state restore after path operations — **Needs user manual verification**.
34. Normal close exits with status 0 — **native termination exit 0 passed; literal window-close interaction needs user manual verification**.
35. 10 MiB editing, Save, Preview, Split, Rename, and Move — **Needs user manual verification**.

No visual or interactive native behavior is claimed passed by the automated
suites.

## Known limits and next step

- Rename/Move do not rewrite relative Markdown links or image destinations.
- Cross-volume Move is rejected; there is no copy/remove fallback.
- Tree drag, batch Rename, Git operations, and permanent Delete are absent.
- Trash retains open tabs as `DeletedOnDisk`; it does not recreate their old
  paths.
- Finder reveal falls back only to the immediate existing directory parent.
- Query-string semantics and automatic link repair are absent.
- The clean native termination probe passed; full 35-item interactive/manual
  acceptance remains pending.

Step 10E is the stopping point. Step 11 Rich Editor was not executed. The
protected total-plan Markdown was not submitted, deleted, moved, or modified;
if it is absent, Umark does not recreate it.
