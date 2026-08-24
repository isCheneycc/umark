# Step 10A Blocked: macOS Application Termination Cannot Be Cancelled

## Status

The original blocker is resolved in the current Step 10A-R implementation.
Runtime injection and the native/manual dirty-termination flows passed, with a
literal Dock-menu click still requiring user verification because the
available control surface could not acquire Dock accessibility. The fresh
complete automated/FFI gate passed, so the blocker is resolved and Step 10A is
accepted for its cooperative-termination scope. The independent completion
commit has not yet been recorded here. Step 10B has not started.

This file intentionally retains the original blocked investigation below as
historical evidence. Statements in that historical record describe the
pre-resolution stop point; this Resolution section is the current source of
truth.

## Resolution

### Root cause retained

The locked GPUI revision installs an actual Objective-C delegate class named
`GPUIApplicationDelegate`. It implements `applicationWillTerminate:` and its
public Rust surface offers only `quit()` / non-cancellable `on_quit()`. It does
not implement or expose the earlier AppKit
`applicationShouldTerminate:` negotiation. Window-close callbacks and
gesture-specific Cmd-Q handling could not cover Dock Quit, Apple Events,
logout, or shutdown.

### Chosen bridge

`umark-macos` now installs the missing public AppKit protocol method directly
on the **actual delegate class**:

1. resolve `NSApplication.sharedApplication` and its current delegate;
2. retain that exact object and resolve its actual class;
3. verify that it does not already respond to
   `applicationShouldTerminate:`;
4. obtain the optional instance-method encoding from the public
   `NSApplicationDelegate` protocol;
5. call Objective-C runtime `class_addMethod` on
   `GPUIApplicationDelegate`;
6. set the same object back as the application delegate; and
7. verify selector response, exact encoding, unchanged object identity, and
   the preserved `applicationWillTerminate:` implementation.

No GPUI source/revision is modified, no proxy delegate replaces GPUI, no
`terminate:` swizzle is used, and no private AppKit API is involved. On the
locked Apple Silicon ABI the protocol/installed encoding is
`Q24@0:8@16`; the protocol description remains the source of truth and the
literal value is runtime evidence. The installation report verified return
size 8, pointer width 64, unchanged delegate object identity, and preserved
`applicationWillTerminate:`.

### Native termination behavior

The initial native request must also cross the GPUI/AppKit reentrancy boundary.
A synchronous `terminate:` call can enter AppKit's Later modal loop before the
originating GPUI action returns, so the Umark handler re-enters GPUI while its
mutable `App` `RefCell` remains borrowed. Deferring that initial request to the
main dispatch queue can instead deadlock through queue ordering with the
handler work.

The final adapter uses public
`NSObject performSelector:withObject:afterDelay:` on `NSApplication`, with
selector `terminate:`, nil, and zero delay. This schedules `terminate:` on the
next AppKit run-loop turn after the GPUI stack releases, without placing it
behind the native handler's main-dispatch callback.

The injected method returns `NSTerminateLater`, schedules the Umark handler on
the next main-queue turn, and uses this document-free native state machine:

```text
Idle -> RequestQueued -> Reviewing
Reviewing -> ReplyingAllow -> Terminating
Reviewing -> ReplyingCancel -> Idle
```

Repeated Quit while a request is queued/reviewing/replying returns Later
without another dispatch or alert. Missing handlers, unexpected state, and
panics fail closed. Both the Objective-C entry point and dispatch trampoline
have panic barriers, so Rust unwinding does not cross a C/Objective-C ABI.
Exactly one valid pending request may call
`replyToApplicationShouldTerminate:YES/NO`; reply without pending state and
duplicate reply are typed errors.

Umark menu Quit, Cmd-Q, Dock Quit, native Apple Event termination, the debug
native-termination probe, and normal native application termination converge
on `NSApplication terminate:`. `applicationWillTerminate:` remains final
non-cancellable cleanup/logging only; it does not first inspect dirty state or
start a save.

### Application policy and alert

`umark-app` owns one application-level termination coordinator. It freezes
real-file editors, validates the complete tab/session bijection, lets an
already active/pending save chain settle before asking the user, and then uses
the public native `NSAlert` presenter supplied by `umark-macos`:

```text
one dirty:  Save / Don't Save / Cancel
many dirty: Save All / Don't Save / Cancel
```

Save All runs exact immutable candidates sequentially. Only an explicit Don't
Save choice discards an **unstarted** pending-latest candidate; it never
cancels an active atomic writer and cannot allow termination until no writer
remains. Save failure, disk conflict, durability uncertainty, missing/orphan
session, stale lifecycle state, or final application-state failure replies NO.
Conflicts are deferred until AppKit has received that cancellation and are
then presented sequentially in stable tab order.

The final path-only application-state flush is generation-qualified. A
committed result is rechecked against the latest requested generation on the
main context and retried if superseded. During an unresolved startup read or
explicit preserve-existing restore state, `PreservedExisting` is the safe,
observable policy: the prior state file remains untouched instead of receiving
partial/untrusted state. Application state contains no document text.

### Fail-closed editing gate

The Shell starts startup-pending and real files remain read-only. Editing is
enabled only after both bridge installation and application-coordinator
registration/attachment succeed. A permanent failure cannot later be toggled
to editable; Preview, Copy, Find, selection, and scrolling remain available
with the explicit diagnostic:

```text
Editing is disabled because macOS safe-termination handling is unavailable.
```

### Verification status

The following results are intentionally not inferred from the earlier blocked
work gate:

| Evidence | Current result |
|---|---|
| Actual delegate class / selector / encoding / return 8 / pointer 64 / same identity / preserved willTerminate | **PASSED** |
| Native `NSRunningApplication.terminate` reaches injected delegate; Cargo run exits normally when allowed | **PASSED** |
| Clean Cmd-Q / Umark menu Quit / debug native probe / last-window close | **PASSED** |
| Dirty Cancel preserves text and dirty state | **PASSED** |
| Dirty Don't Save exits with disk unchanged | **PASSED** |
| Dirty Save atomically writes and exits | **PASSED** |
| Conflict and permission failure deny exit and preserve local text | **PASSED** |
| Multiple dirty Save All / Cancel / Don't Save; repeated Quit | **PASSED; single alert and consistent state** |
| Literal Dock icon menu Quit | **Needs user manual verification; Dock AX window unavailable** |
| Logout / shutdown | **Same selector; intentionally not destructively exercised** |
| Native state-machine and coordinator tests | **PASSED: macOS 17 + runtime harness; app 36** |
| Workspace/UI regression | **PASSED: workspace 72; UI 97** |
| Complete Workspace/Rustdoc gate | **PASSED: 615 unit + 1 doctest; Rustdoc exit 0** |
| FFI F1, arm64 staticlib/Probe, macOS minos 14 | **PASSED, exit 0** |
| Step 10A completion commit | **Resolve after commit with `git rev-parse HEAD^0`** |

Force Quit, `SIGKILL`, power loss, and process crashes do not call cooperative
AppKit delegate negotiation and are not fixed by this bridge. Step 10B
Autosave/Recovery remains required. Logout and shutdown use the same delegate
method but are not to be destructively exercised on a development machine.

## Historical blocker record

The remainder of this document is preserved from the original Step 10A stop
point. It explains why the runtime bridge was necessary and must not be read as
the current implementation status.

## Baseline

```text
HEAD:    4d1f76f5d5b297573b71e1247b557d76d4a06e25
Subject: feat(ui): integrate native preview and outline sidebar
Branch:  main
```

The locked Zed GPUI revision remains:

```text
e0931d5a9dbf4f781b336fdf448739e74a2ac0b5
```

It is recorded in `Cargo.lock` and `docs/DEPENDENCIES.md`. No GPUI revision change was attempted.

## Blocking behavior

The following close path can be guarded with the current public API:

```text
window close request
-> NSWindowDelegate.windowShouldClose:
-> Window::on_window_should_close callback returns bool
-> Umark may return false and finish Save / Don't Save / Cancel first
```

Umark's own `QuitUmark` action can also run its dirty-session coordinator before it explicitly
calls `App::quit()`.

The following application-termination paths are not covered by either mechanism:

- Quit selected from the Dock;
- a normal termination request initiated by macOS;
- the normal application-termination negotiation used during logout or shutdown.

Those paths reach AppKit application termination without first passing through Umark's custom
action. The locked GPUI macOS delegate has no `applicationShouldTerminate:` implementation and no
public callback that can return `NSTerminateCancel` or `NSTerminateLater`. Its only application
termination callback is `applicationWillTerminate:`, which is too late to cancel termination.

This is distinct from force termination or `SIGKILL`, which no application can safely intercept.
The blocker concerns normal, cooperatively cancellable AppKit termination requests.

## Root cause

The locked GPUI lifecycle exposes a post-decision quit notification, not a pre-decision
termination protocol:

```text
AppKit terminate request
-> no applicationShouldTerminate: delegate method
-> application termination is accepted
-> applicationWillTerminate:
-> Platform::on_quit callback
-> App::shutdown()
-> on_app_quit observers, bounded to 200 ms
```

`on_app_quit` cannot show an asynchronous dirty-document prompt and then veto termination. GPUI's
own Rustdoc explicitly states that the quit event cannot be cancelled at that point.

`windowShouldClose:` is a separate `NSWindowDelegate` decision. It protects a user request to
close that window; it is not an application-level replacement for
`NSApplicationDelegate.applicationShouldTerminate:`. GPUI's macOS `Platform::quit()` comment also
describes application quit as invoking window `on_close` callbacks, not the cancellable
`windowShouldClose:` callback.

## Locked-source evidence

The current machine resolved the locked checkout at:

```text
/Users/cheney/.cargo/git/checkouts/zed-a70e2ad075855582/e0931d5
```

Cargo checkout directory hashes are machine-local. The revision directory and source locations
below are reproducible from the `Cargo.lock` revision even when the `zed-*` parent name differs.

### macOS application delegate

```text
/Users/cheney/.cargo/git/checkouts/zed-a70e2ad075855582/e0931d5/
  crates/gpui_macos/src/platform.rs:81-102
```

The delegate registers `applicationWillTerminate:` at lines 96-99. It does not register
`applicationShouldTerminate:`. A search of the locked revision finds no implementation of:

```text
applicationShouldTerminate:
NSTerminateCancel
NSTerminateLater
replyToApplicationShouldTerminate:
```

The `applicationWillTerminate:` implementation only invokes the stored callback and returns no
decision:

```text
crates/gpui_macos/src/platform.rs:1338-1345
```

The platform's quit method ultimately sends `[NSApplication terminate:nil]`:

```text
crates/gpui_macos/src/platform.rs:520-537
```

The platform callback has the non-cancellable type `Box<dyn FnMut()>`:

```text
crates/gpui/src/platform.rs:202
crates/gpui_macos/src/platform.rs:936-938
```

### GPUI application lifecycle

The platform quit callback immediately enters `App::shutdown()`:

```text
crates/gpui/src/app.rs:906-913
```

`App::quit()` only delegates to the platform quit method:

```text
crates/gpui/src/app.rs:1001-1004
```

The public `on_app_quit` documentation explicitly says that the event cannot be cancelled:

```text
crates/gpui/src/app.rs:2272-2289
```

Quit observers receive at most 200 ms before shutdown proceeds:

```text
crates/gpui/src/app.rs:75-76
crates/gpui/src/app.rs:949-973
```

`QuitMode::Explicit` only controls automatic quit after the last window closes; it does not add a
termination veto:

```text
crates/gpui/src/app.rs:332-341
crates/gpui/src/app.rs:1582-1585
```

### Window close lifecycle

The public cancellable window callback is:

```text
crates/gpui/src/window.rs:5856-5866
```

It maps specifically to `NSWindowDelegate.windowShouldClose:`:

```text
crates/gpui_macos/src/window.rs:414-417
crates/gpui_macos/src/window.rs:2739-2749
```

The separate, non-vetoing window `on_close` callback is registered and executed at:

```text
crates/gpui_macos/src/window.rs:1687-1693
crates/gpui_macos/src/window.rs:2752-2766
crates/gpui/src/window.rs:1503-1511
```

### Reproducing the source lookup

```bash
git rev-parse HEAD
rg -n 'e0931d5a9dbf4f781b336fdf448739e74a2ac0b5' Cargo.lock docs/DEPENDENCIES.md

find "$HOME/.cargo/git/checkouts" \
  -path '*/e0931d5/crates/gpui_macos/src/platform.rs' \
  -print

rg -n \
  'applicationShouldTerminate|applicationWillTerminate|NSTerminateCancel|NSTerminateLater|replyToApplicationShouldTerminate' \
  "$HOME/.cargo/git/checkouts"/zed-*/e0931d5/crates/gpui_macos/src

rg -n 'It is not possible to cancel|on_app_quit|on_window_should_close' \
  "$HOME/.cargo/git/checkouts"/zed-*/e0931d5/crates/gpui/src
```

## Approaches attempted or evaluated

### Custom Umark Quit action

The working tree routes Umark's own Quit menu action through `UmarkRoot`. That coordinator can
inspect every dirty session and complete Save / Don't Save / Cancel before calling `App::quit()`.
This protects only termination initiated through that action.

It does not receive Dock Quit or normal logout/shutdown termination requests.

### Cmd-Q

Routing Cmd-Q to the same custom action can protect that keyboard gesture. It does not change
AppKit's application delegate and therefore cannot protect Dock Quit, system termination, logout,
or shutdown. A key binding is not an application termination protocol and cannot satisfy the full
gate by itself.

### Window close guard

The working tree installs `Window::on_window_should_close` and can return `false` while dirty tabs
are resolved. This correctly protects the window close button and equivalent window-close
requests.

It cannot veto application termination because the locked GPUI application delegate does not ask
the Umark window for an application-level termination decision.

### `on_app_quit`

The existing application-state persistence layer uses `on_app_quit` for a bounded final state
flush. That is an appropriate best-effort finalization hook. It cannot safely be repurposed for a
user decision because termination is already irreversible and the hook is limited to 200 ms.

## Completed but uncommitted Step 10A work

The working tree currently contains substantial, uncommitted Step 10A implementation, including:

- renderer-neutral save coordination and immutable `SaveJob` candidates;
- exact save-point acknowledgement and strict disk revision preconditions;
- editable real-file Source Editor session wiring after persistence initialization;
- clean, dirty, saving, save-failed, conflict, and durability-uncertain presentation states;
- manual Save and Save As actions using background file I/O;
- tab path retargeting after a committed Save As;
- dirty-tab close coordination for Save / Don't Save / Cancel;
- a cancellable native window-close hook;
- a custom Umark Quit action that coordinates known dirty tabs before calling `App::quit()`;
- draft Step 10A documentation, ADR, and handoff material.

None of this work has been committed because the application-level Dirty Quit Guard is incomplete.
It must remain available for recovery; do not reset, clean, or discard it.

The stop-point quality gate completed successfully for the portions that can be automated:

```text
official rustup Rust: 1.97.1, aarch64-apple-darwin
macOS deployment target: 14.0
GPUI single source: passed
crate dependency graph: passed
locked metadata/check/fmt: passed
Clippy workspace all targets -D warnings: passed
umark-document: 96 passed
umark-workspace: 70 passed
umark-ui: 84 passed
full workspace: 559 passed (including 1 doctest)
warning-denied Rustdoc: passed
10 MiB manual save: passed
FFI: F1
staticlib: arm64
Swift Probe: arm64 / macOS / minos 14.0
git diff --check: passed
```

These results do not exercise or solve the missing pre-termination veto. Native Save Panel,
dirty-prompt visuals, and normal window interaction remain user-manual pending. No `cargo run`
termination was relabeled as proof of Dock/system Quit safety.

To inspect the exact current working tree without changing it:

```bash
git rev-parse HEAD
git status --short
git diff --stat
git diff -- apps/umark-app crates/umark-ui crates/umark-workspace docs
git ls-files --others --exclude-standard
```

At the time this blocker was recorded, the worktree contained modified application, UI,
workspace, and documentation files plus new save-core and Step 10A documentation files. The
command output above is the source of truth because concurrent corrective work may update that
list.

## Why Step 10A cannot be claimed as accepted

Step 10A changes real files from read-only to editable before Step 10B Recovery exists. Claiming
acceptance would mean that every normal close and quit path either saves, receives an explicit
Don't Save decision, or is cancelled. That statement is false for Dock Quit and normal system
termination with the locked public GPUI API.

An `on_app_quit` callback cannot retroactively cancel termination. A window close callback cannot
be presented as an application termination callback. A Cmd-Q action cannot be presented as
coverage for Dock Quit or logout/shutdown. Doing so would hide a real data-loss path and violate the
project's fail-fast and errors-never-pass-silently rules.

Consequently:

- Step 10A has no commit;
- the editable-file work is not accepted as a safe release boundary;
- Step 10B Autosave and Recovery has not started;
- Step 10B must not be used to paper over the missing application termination contract.

## Required upstream public API

GPUI needs a public macOS application termination decision protocol backed by
`NSApplicationDelegate.applicationShouldTerminate:`. It must support all three AppKit outcomes:

```text
Now
Cancel
Later
```

A suitable public design would provide:

1. a pre-termination callback invoked for menu Quit, Cmd-Q, Dock Quit, logout, and shutdown;
2. an immediate `Now` or `Cancel` decision;
3. a `Later` decision for asynchronous Save / Don't Save / Cancel prompts;
4. an exactly-once public reply handle that maps to
   `replyToApplicationShouldTerminate(true | false)`;
5. safe handling for multiple windows and stale or duplicate replies;
6. `on_app_quit` retained as post-acceptance finalization only.

Conceptually:

```rust
pub enum ApplicationTerminationDecision {
    Now,
    Cancel,
    Later(ApplicationTerminationReply),
}

pub fn on_application_should_terminate(
    &mut self,
    callback: impl FnMut(&mut App) -> ApplicationTerminationDecision + 'static,
);
```

The macOS implementation would map those decisions to `NSTerminateNow`, `NSTerminateCancel`, and
`NSTerminateLater`, then complete `Later` through AppKit's reply API. Umark could return `Later`,
run its existing dirty-session coordinator, and reply only after all documents have reached a safe
decision.

Until that API exists or another explicitly approved public system-boundary solution is available,
Step 10A remains blocked.

## Stop point

```text
Step 10A: BLOCKED
Step 10B: NOT STARTED
Step 10C: NOT STARTED
Step 10D: NOT STARTED
Step 10E: NOT STARTED
```

No Step 10A commit or push was created from this blocked work.

## Current post-resolution stop point

```text
Step 10A-R implementation: PRESENT
Step 10A final verification: PASSED
Step 10A completion commit: resolve after commit with git rev-parse HEAD^0
Step 10B: NOT STARTED
```

The authoritative final outcome and any completion SHA must be recorded in
`docs/STEP_10A_HANDOFF.md`; this historical file does not pre-announce them.
