# Step 10A Handoff: Safe Real-file Editing and Manual Save

## Status and commit lookup

Step 10A-R and the original Step 10A implementation are present in the
worktree. Runtime injection and the native/manual dirty-termination scenarios
passed. A literal Dock-menu click remains user-manual pending because the
available computer-control surface could not acquire the Dock accessibility
window. The fresh complete automated/FFI gate passed. Step 10A is accepted for
the guarded cooperative-termination scope and ready for its independent
commit; this pre-commit handoff does not record the current baseline as the
completion SHA.

The immutable baseline is:

```text
4d1f76f5d5b297573b71e1247b557d76d4a06e25
feat(ui): integrate native preview and outline sidebar
```

Only after the complete gate passes and the required commit is created, obtain
the completion SHA with:

```bash
git rev-parse HEAD^0
```

Completion SHA: **resolve after commit with `git rev-parse HEAD^0`**

Required commit subject:

```text
feat(workspace): enable safe editing and manual save
```

The original uncommitted Step 10A work was preserved before Step 10A-R. The
historical blocker and its resolution remain in `docs/BLOCKED_10A.md`.

## Delivered document and save contract

Every Ready real tab retains the sole `Entity<DocumentBuffer>`, formal Source
Editor, analysis session, Native Preview, and Outline established by Steps
8B–9C. Persistence adds identity, `FileRevision`, and renderer-neutral save
state; no second Rope, synchronized editor `String`, or Undo stack exists.

Manual Save is fixed as:

```text
snapshot_for_save
  -> immutable snapshot + exact DocumentSavePoint candidate
  -> generation-qualified SaveJob
  -> background save_snapshot_atomic_blocking
  -> accepted completion
  -> acknowledge only the captured candidate
  -> install returned FileRevision
```

Opened files use `SavePrecondition::Unmodified(FileRevision)`. Foreign, stale,
duplicate, and closed-session completions are state-neutral. A newer edit made
while an older snapshot is written stays dirty. Active composition blocks
capture. A physical revision mismatch becomes Conflict rather than an implicit
overwrite.

`CommittedButDirectorySyncFailed` records the newly visible disk revision but
keeps the document dirty in `DurabilityUncertain`; it is neither ordinary
success nor an untouched-target failure. Save As uses the locked public GPUI
save panel and changes path/title/persisted identity only after accepted
success, while retaining the same document/editor/Preview/history entities.

## macOS termination bridge

Locked GPUI
`e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` creates an actual delegate class
named `GPUIApplicationDelegate`, implements `applicationWillTerminate:`, and
does not implement `applicationShouldTerminate:`. `umark-macos` resolves the
actual delegate and class on the main thread, reads the optional method
description from `NSApplicationDelegate`, and uses `class_addMethod` to add the
missing method to that class.

The same delegate object is set back on `NSApplication`. Installation verifies
that:

- `applicationShouldTerminate:` now responds;
- the installed encoding exactly matches the protocol encoding;
- the current arm64 encoding is `Q24@0:8@16`;
- the typed return size is 8 bytes and pointer width is 64 bits;
- the delegate object identity did not change; and
- GPUI's original `applicationWillTerminate:` implementation remains.

No proxy delegate, GPUI fork/patch/revision change, `terminate:` swizzle,
private AppKit API, or gesture-specific quit bypass is used. All Objective-C
unsafe remains inside `umark-macos`, has concrete safety invariants, and is
bounded by `catch_unwind` at the Objective-C and dispatch ABI entries.

The integration also found a separate request-scheduling root cause. Calling
`terminate:` synchronously from a GPUI action allows AppKit to enter the Later
modal loop while GPUI still holds its mutable `App` `RefCell`; the handler then
re-enters that borrow. Scheduling the initial request with main dispatch can
instead deadlock by putting it behind work the modal path needs. The final
adapter uses the public inherited
`NSObject performSelector:withObject:afterDelay:` API on `NSApplication`, with
selector `terminate:`, a nil object, and delay zero. AppKit receives the request
on its next run-loop turn after the originating GPUI callback stack releases.

## Native state machine and alert

The document-free bridge state is:

```text
Idle -> RequestQueued -> Reviewing
Reviewing -> ReplyingAllow -> Terminating
Reviewing -> ReplyingCancel -> Idle
```

The first native request returns `NSTerminateLater` and dispatches exactly one
application request on the next main-queue turn. Repeated requests while
pending remain Later without another handler, alert, or Save. A missing
handler, panic, invalid state, reply without pending request, or duplicate
reply fails closed.

Application termination uses public native `NSAlert`, after the synchronous
delegate frame has returned:

```text
one dirty document:   Save / Don't Save / Cancel
multiple dirty docs:  Save All / Don't Save / Cancel
```

Closing the alert or receiving an unknown response means Cancel. The presenter
receives bounded counts/names only; it never sees document text, Workspace
state, or save jobs.

## Application termination coordination

Umark menu Quit, Cmd-Q, Dock Quit, Apple Event/native termination, normal
last-window application termination, and the Debug Developer native probe all
request the same delayed `NSApplication terminate:` path. They do not call
`cx.quit()` or a private dirty-guard shortcut. `applicationWillTerminate:`
performs final non-cancellable cleanup/logging only.

The application-level coordinator:

1. freezes every Ready real-file editor;
2. validates the full tab/session bijection and persistence identity;
3. lets an existing active/pending save chain settle before user choice;
4. handles clean, Save All, Don't Save, Cancel, failure, and conflict;
5. flushes the newest structural application state; and
6. sends exactly one AppKit YES/NO reply.

Save All uses stable, sequential exact candidates. Only Don't Save discards an
unstarted pending-latest save candidate. It never cancels an active atomic
writer and waits until no writer remains. Don't Save performs no new document
write and, because Step 10B Recovery does not yet exist, explicitly discards
remaining unsaved in-memory edits.

Save failure, conflict, durability uncertainty, missing/orphan session, stale
lifecycle state, and application-state failure deny exit. A conflict found
during native review is shown only after AppKit receives NO. Multiple deferred
conflicts drain sequentially in stable tab order rather than opening
overlapping prompts.

The final application-state write is generation-qualified. After a worker
commits, the main context verifies that generation is still latest and retries
if it was superseded. During unresolved startup read or explicit preserve-
existing restore state, `PreservedExisting` is an intentional safe result: the
prior path-only state remains untouched rather than being replaced by partial
or untrusted state.

## Fail-closed editing gate

The Shell is constructed startup-pending and real files remain read-only.
Bootstrap enables editing only after both bridge installation and native
handler/coordinator attachment succeed. The failure transition is permanent
for that application run and reports:

```text
Editing is disabled because macOS safe-termination handling is unavailable.
```

Preview, Copy, Find, selection, and scrolling remain usable. The in-memory
development demo is not a persistent real-file session and remains outside the
gate.

## Files and dependency boundary

The Step 10A completion slice spans:

- `crates/umark-workspace` for renderer-neutral save coordination;
- `crates/umark-ui` for session, action, close, conflict, and editing-gate UI;
- `apps/umark-app` for application termination and final-state coordination;
- `crates/umark-macos` for the public AppKit/Objective-C bridge and native
  alert; and
- the Step 10A/termination documentation.

`umark-macos` does not depend on UI, Workspace, or Document. The 15-package
internal dependency graph must remain unchanged. GPUI, Comrak, Tree-sitter,
Rust 1.97.1, Apple Silicon, and macOS 14 pins remain unchanged. The Objective-C
adapter reuses exact compatible crate versions recorded in the dependency
inventory.

## Automated verification

No result below is copied from the earlier blocker-era gate. Record only the
fresh final run:

| Check | Result |
|---|---|
| Official rustup Rust 1.97.1 / arm64 / macOS 14 environment | Passed, exit 0 |
| Locked GPUI revision | Passed, unchanged, exit 0 |
| Exact internal dependency graph | Passed, 15 packages, exit 0 |
| Locked metadata | Passed, 15 members / 889 packages, exit 0 |
| `cargo tree -p umark-macos --locked` | Passed, exit 0 |
| Workspace check / Rustfmt | Passed, exit 0 |
| Workspace all-target Clippy, `-D warnings` | Passed, exit 0 |
| `umark-macos` tests | 17 unit tests passed; runtime termination harness passed, exit 0 |
| Runtime panic probe | Intentional panic caught at fail-closed boundary; harness continued and passed |
| `umark-workspace` tests | 72 passed, 0 failed |
| `umark-ui` tests | 97 passed, 0 failed |
| `umark-app` tests | 36 passed, 0 failed |
| Full Workspace tests | 615 unit tests + 1 doctest passed, 0 failed |
| Warning-denied Rustdoc (`umark-macos`, `umark-workspace`, `umark-ui`) | Passed, exit 0 |
| 10 MiB manual-save regression | Passed in the Workspace suite |
| FFI | Exit 0, exactly `F1` |
| Rust staticlib | `target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a`, arm64 |
| Swift Probe | `/tmp/umark-ffi-spike`, arm64, platform macOS, minos 14.0 |
| Latest-source Cargo run + external native terminate | Delegate/flush/reply completed; command exited 0 |
| `git diff --check` | Passed, exit 0 |

## Native/manual acceptance

Only a temporary test Workspace may be used. Current results:

| Scenario | Result |
|---|---|
| Actual `GPUIApplicationDelegate`; selector; `Q24@0:8@16`; return 8; pointer 64; same identity; preserved willTerminate | **PASSED** |
| Clean Umark menu Quit | **PASSED; normal exit 0** |
| Clean Cmd-Q | **PASSED; normal exit 0** |
| External `NSRunningApplication.terminate` against Cargo-run process | **PASSED; same delegate, normal exit 0** |
| Literal Dock icon menu Quit | **Needs user manual verification; Dock AX window unavailable** |
| Last-window close / normal exit 0 | **PASSED** |
| Debug Request Native Termination probe | **PASSED** |
| Dirty + Cancel preserves text/dirty state | **PASSED** |
| Dirty + Don't Save exits without changing disk | **PASSED** |
| Dirty + Save atomically writes and exits | **PASSED** |
| Permission save failure denies exit and preserves local state | **PASSED** |
| Conflict denies exit, preserves local state, and presents conflict UI | **PASSED** |
| Multiple dirty tabs: Save All / Don't Save / Cancel | **PASSED; one alert and consistent state** |
| Repeated Quit | **PASSED; one alert** |
| Light/Macchiato visual presentation | **Needs user manual verification; not re-adjudicated by the native bridge run** |

Logout and shutdown use the same verified AppKit delegate method but were not
destructively exercised on the development machine. Force Quit, `SIGKILL`,
power loss, and crashes bypass the bridge and are not acceptance scenarios.

## Known limits and continuation

- There is no Autosave, untitled-document workflow, or Recovery UI.
- There is no watcher, clean external reload, deliberate overwrite, or full
  external-change resolution.
- Split remains disabled.
- New/Rename/Move/Trash and relative Markdown tab navigation remain absent.
- Don't Save deliberately loses unsaved in-memory changes until Step 10B adds
  Recovery.
- Cooperative termination is guarded; Force Quit/crash recovery is not.

Step 10B may begin automatically after the independent Step 10A commit exists.
Step 10C–10E and Step 11 have not been entered in this handoff.

The temporary manual fixture's application-state backup was moved recoverably
to:

```text
/tmp/umark-step10a-manual-state-backup-20260824-1655
```

The protected user plan `Umark v0.1 剩余开发总执行计划.md` was absent at the
baseline. It must not be recreated, added, modified, moved, or deleted.
