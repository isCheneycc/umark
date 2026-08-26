# macOS Cancellable Application Termination

## Purpose

Umark must be able to stop a normal macOS application-termination request while
dirty documents are reviewed and saved. Window-close callbacks are not enough:
Dock Quit, Cmd-Q, Apple Events, logout, and shutdown negotiate termination with
the `NSApplicationDelegate`.

The locked GPUI revision implements `applicationWillTerminate:` but does not
implement the earlier, cancellable `applicationShouldTerminate:` method. Umark
therefore installs one method on GPUI's existing delegate class at runtime. It
does not replace the delegate, modify GPUI's checkout, change the locked
revision, or intercept individual keyboard events.

## Boundary

`umark-macos` owns only the AppKit and Objective-C boundary:

- locating the actual `NSApplication` delegate;
- installing and validating `applicationShouldTerminate:`;
- translating typed AppKit termination replies;
- requesting `terminate:` on a later AppKit run-loop turn;
- scheduling one application-level request on the next main-queue turn;
- replying once through `replyToApplicationShouldTerminate:`; and
- presenting the native Save / Don't Save / Cancel alert.

It does not know about documents, workspaces, save jobs, dirty state, or
application-state JSON. Those decisions remain in `umark-app`, `umark-ui`, and
`umark-workspace`.

## Installation

Installation happens on the macOS main thread after GPUI has installed its
delegate. The bridge:

1. obtains `NSApplication.sharedApplication` and retains its actual delegate;
2. resolves the delegate object's actual Objective-C class;
3. verifies that `applicationShouldTerminate:` is not already implemented;
4. obtains the optional instance-method description from the public
   `NSApplicationDelegate` protocol when the runtime registered that protocol;
5. otherwise uses the explicit Apple Silicon 64-bit AppKit encoding after the
   architecture/layout gate, then passes the selected encoding to
   `class_addMethod`;
6. sets the same delegate object back on `NSApplication`, allowing AppKit to
   refresh optional-method capability caching; and
7. verifies selector response, exact method encoding, object identity, and the
   unchanged `applicationWillTerminate:` implementation.

On Apple Silicon the method encoding is `Q24@0:8@16`. Newer tested runtimes
expose that value through the protocol description. The macOS 15 hosted Runner
does not register the `NSApplicationDelegate` protocol object even though the
public delegate method and AppKit ABI are available. In that case the bridge
uses the same explicit encoding only after requiring arm64, 64-bit pointers,
and the typed `NSApplicationTerminateReply` size/alignment. Installation then
verifies the class method through objc2's typed selector ABI check, in addition
to the exact installed encoding, three Objective-C arguments (`self`, `_cmd`,
and sender), delegate identity, and the unchanged GPUI termination callback.
The installation report records which source was used; protocol absence is not
silently swallowed.

Installation is process-wide and may occur only once. A missing delegate,
unexpected pre-existing selector, invalid protocol description, ABI mismatch,
changed delegate identity, or changed GPUI termination method is a typed
failure. Real-file editing stays disabled after any such failure.

At the locked GPUI revision the actual class is
`GPUIApplicationDelegate`. The bridge adds the method to that class with
`class_addMethod`; it neither allocates a proxy delegate nor changes the
existing object's class or identity. Runtime installation verified that exact
class, selector, `Q24@0:8@16` encoding, 8-byte return, 64-bit pointer width,
unchanged delegate object identity, and preserved
`applicationWillTerminate:` implementation.

## Native state machine

The bridge contains no document data. Its state is:

```text
Idle
  -> RequestQueued
  -> Reviewing
  -> ReplyingAllow -> Terminating
  -> ReplyingCancel -> Idle
```

The first request from `Idle` schedules exactly one Umark handler and returns
`NSTerminateLater`. Repeated requests while queued, reviewing, or replying also
return `NSTerminateLater` without scheduling another handler or dialog.

An allow reply is valid only while a request is pending. It calls
`replyToApplicationShouldTerminate:YES` exactly once and leaves AppKit to
continue to `applicationWillTerminate:`. A cancel reply calls the corresponding
`NO` reply exactly once and returns the state to `Idle`, so a later Quit can be
reviewed again. Replying with no pending request is a typed error and does not
call AppKit.

## Scheduling and panic boundary

Calling `terminate:` synchronously from a GPUI action or window callback is
unsafe at the framework boundary: AppKit may enter the `NSTerminateLater` modal
run loop before that call returns, while GPUI still holds the mutable `App`
`RefCell` borrow. The termination handler then re-enters GPUI and fails that
borrow. Deferring the initial request with a main-dispatch block also proved
incorrect: it can place the request behind work that the resulting modal path
must itself service, producing a main-queue ordering deadlock.

Umark therefore requests native termination with the public inherited
`NSObject` API:

```text
performSelector:withObject:afterDelay:(terminate:, nil, 0)
```

More precisely, `NSApplication` receives
`performSelector:withObject:afterDelay:` with selector `terminate:`, a nil
sender, and zero delay. This releases the originating GPUI stack and invokes
`terminate:` on the next AppKit run-loop turn without putting that request
behind the termination handler's main-dispatch work.

`applicationShouldTerminate:` is synchronous. It does not traverse GPUI
entities, open a dialog, start a save, or mutate a document. It only advances
the native state and places one request on the main dispatch queue. The Umark
handler runs on the next event-loop turn, outside the Objective-C callback
stack.

Both the Objective-C method implementation and the asynchronously dispatched
closure have outer `catch_unwind` barriers. A Rust panic never crosses either
Objective-C or dispatch C ABI. A missing handler, poisoned bridge state,
wrong-thread call, scheduling failure, or panic fails closed. Before a Later
reply this means `NSTerminateCancel`; after a Later reply it means an explicit
`replyToApplicationShouldTerminate:NO`, preventing an indefinitely suspended
termination.

## Application coordination

`umark-app` owns the application-level coordinator. A native request freezes
real-file editors, validates a complete tab/session bijection, obtains a
stable dirty-session snapshot, and selects one of these flows. Any save chain
already in flight is allowed to settle before the native choice is presented;
the user is never asked to discard while a physical writer is still running.

```text
clean
  -> final application-state flush
  -> reply YES

dirty + Save / Save All
  -> sequential exact snapshot saves
  -> acknowledge each exact save point
  -> final application-state flush
  -> reply YES

dirty + Don't Save
  -> discard only unstarted pending-latest save candidates
  -> never cancel or invalidate an already-running writer
  -> wait until no physical writer remains
  -> final application-state flush
  -> reply YES

dirty + Cancel
  -> restore real-file editing
  -> reply NO
```

A save error, disk conflict, durability-uncertain result, missing/orphan
session, state-flush failure, or stale lifecycle observation denies
termination and restores editing. Conflicts discovered while native review is
active are deferred. AppKit first receives the cancel reply, then those
conflicts are presented one at a time in stable tab order; resolving one
advances the queue rather than opening overlapping dialogs.

The final application-state write is also generation-qualified. A committed
worker result is compared with the latest requested generation on the main
context; a superseded result triggers another flush rather than an allow
reply. During an unresolved startup read or an explicit preserve-existing
restore phase, `PreservedExisting` is an intentional safe outcome: Umark
leaves the prior state file untouched instead of serializing a partial or
untrusted replacement. The state file contains structural paths/preferences,
never document contents.

The Umark menu, Cmd-Q, Dock Quit, native Apple Event termination, and the debug
native-termination probe all call `NSApplication terminate:`. They do not call
the dirty guard or `cx.quit()` directly. `applicationWillTerminate:` remains a
non-cancellable cleanup and logging boundary; it never starts the first save
or confirmation.

## Native alert

The termination decision uses public `NSAlert` API after AppKit has received
`NSTerminateLater`. One dirty document shows Save; multiple dirty documents
show Save All. Both forms also show Don't Save and Cancel. The presenter accepts
only a bounded count and a bounded set of display names. It never receives
document contents or save objects.

Closing the alert or receiving an unknown modal response is treated as Cancel.
Ordinary tab-close decisions may continue to use GPUI prompts because they are
not running inside application-termination negotiation.

## Fail-closed editing gate

Loaded real files become editable only when bridge installation and the
application handler registration/attachment have both succeeded. The Shell is
constructed in a startup-pending, read-only mode; only the application
bootstrap may make the gate available after both proofs exist. A permanent
failure cannot later be toggled back to editable. In that failure mode, real
files remain usable for Preview, selection, Copy, Find, and scrolling, but
mutation is disabled and the shell reports:

```text
Editing is disabled because macOS safe-termination handling is unavailable.
```

The in-memory developer editor is not a persistent real-file session and is
outside this gate.

## Revalidation

Re-run the native installation and termination probes whenever any of these
change:

- GPUI or `gpui_macos` revision;
- `objc2`, `objc2-app-kit`, or `dispatch2` version;
- Rust toolchain or target architecture;
- minimum macOS version or SDK;
- GPUI delegate class or its termination methods; or
- the application bootstrap/quit lifecycle.

Validation must confirm the actual delegate class and identity, protocol and
installed encodings, unchanged `applicationWillTerminate:` implementation,
single scheduling, exact replies, and a real `NSApplication terminate:` call.

The runtime and native interaction gate verified the injected selector through
clean Cmd-Q, Umark menu Quit, Developer Native Termination, final-window close,
and an external `NSRunningApplication.terminate` request against the running
Cargo process. Dirty Cancel, Don't Save, Save, conflict, permission failure,
multiple-dirty Save All/Cancel/Don't Save, and repeated Quit also exercised the
same state machine; the application stayed open on every denied path and used
one alert.

The available computer-control surface could not obtain a Dock accessibility
window, so a literal click on the Dock icon's Quit item remains **Needs user
manual verification**. Dock Quit nevertheless uses AppKit's same native
termination negotiation, whose injected selector and externally initiated
native request were verified. Logout and shutdown share that selector but were
not destructively exercised. The fresh automated Workspace/FFI gate passed and
is recorded separately in the handoff.

## Limits

Force Quit, `SIGKILL`, power loss, and process crashes cannot participate in
the AppKit delegate negotiation. Crash recovery and autosave remain required
in Step 10B. Logout and shutdown use the same public delegate method, but they
must not be destructively exercised on a developer workstation merely to prove
the shared code path.
