# ADR 024: Cancellable macOS Application Termination

## Status

Accepted.

Step 10A completion still depends on the fresh automated quality gate recorded
in `docs/STEP_10A_HANDOFF.md`; that milestone gate does not change this
architecture decision's status.

## Context

Step 10A makes real files editable and adds manual atomic saving. Before crash
recovery exists, every normal application exit must allow dirty documents to
be saved, explicitly discarded, or kept open.

Window-level `windowShouldClose:` can cancel a window close, but it is not the
application-level negotiation used by Dock Quit, Cmd-Q, Apple Events, logout,
or shutdown. The locked GPUI revision
`e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` implements
`applicationWillTerminate:` and exposes `quit()` / `on_quit()`. It does not
implement `applicationShouldTerminate:` or expose a cancellable equivalent.
The post-decision `on_app_quit` hook cannot veto termination.

## Locked GPUI limitation

GPUI creates one runtime class named `GPUIApplicationDelegate`, stores its
platform pointer in an ivar, and installs one instance as the actual
`NSApplication` delegate. Replacing it risks losing launch, menu, Dock menu,
URL-open, and shutdown behavior. Updating or patching the locked GPUI revision
would also violate the repository's single-source dependency contract.

## AppKit protocol

The public `NSApplicationDelegate` protocol defines the optional instance
method `applicationShouldTerminate:`. Returning `NSTerminateLater` keeps the
application alive until exactly one
`replyToApplicationShouldTerminate:YES/NO` response is sent.

`NSApplicationTerminateReply` is an `NS_ENUM` backed by `NSUInteger`. Umark
uses the typed AppKit wrapper and obtains the Objective-C method encoding from
the protocol at runtime. The current arm64 runtime reports
`Q24@0:8@16`; this is verified evidence, not a guessed hard-coded ABI.

## Decision

Umark adds `applicationShouldTerminate:` to the actual GPUI delegate's existing
Objective-C class using the public runtime. The original object is retained
and set back as the delegate after installation. Umark verifies that
object identity, installed encoding, and GPUI's existing
`applicationWillTerminate:` implementation remain unchanged.

The bridge is isolated in `umark-macos`. The application-level dirty/save
decision remains in `umark-app`, renderer state remains in `umark-ui`, and
save coordination remains in `umark-workspace`. No Umark lower layer depends
on GPUI or AppKit as a consequence of this decision.

For the locked revision the actual class is `GPUIApplicationDelegate`, the
installation operation is `class_addMethod`, and the current arm64 runtime
encoding is `Q24@0:8@16`. The protocol description remains the source of truth;
the literal encoding is evidence checked by the runtime probe rather than a
business-layer magic value.

## Runtime installation mechanism

Installation is main-thread-only and process-wide:

1. inspect the actual delegate and class;
2. reject an unexpected existing selector;
3. read the optional instance-method description from
   `NSApplicationDelegate`;
4. add the method with that exact encoding;
5. reinstall the same delegate object; and
6. verify selector, ABI, identity, and preserved existing methods.

Every unsafe operation is contained in the Objective-C adapter and documents
its concrete safety invariant. No unsynchronized mutable static is used.

## NSTerminateLater state machine

The bridge owns a document-free state machine:

```text
Idle -> RequestQueued -> Reviewing
Reviewing -> ReplyingAllow -> Terminating
Reviewing -> ReplyingCancel -> Idle
```

The first request schedules one handler for the next main-queue turn and
returns Later. Repeated requests remain Later without duplicate dispatch,
dialog, or save. A reply without a pending request and a duplicate reply are
typed errors. Cancel permits a later request to start from Idle.

Both the Objective-C callback and dispatch callback catch Rust panics. Missing
handlers and failures are fail-closed: Cancel before Later, or an explicit NO
reply after Later.

The application coordinator freezes real-file editors and lets any existing
active/pending save chain settle before presenting the native choice. Only an
explicit Don't Save choice discards an unstarted pending-latest candidate; it
never cancels an active atomic writer. Save All runs exact candidates in stable
order. Failures, conflicts, uncertain durability, missing sessions, or stale
lifecycle observations deny termination.

## Native alert decision

Application termination uses a public AppKit `NSAlert` with Save or Save All,
Don't Save, and Cancel. It is invoked after the synchronous delegate callback
has returned Later and after GPUI mutable access has been released. The native
modal loop is therefore the reliable interaction boundary for termination.
Tab and ordinary non-termination prompts may remain GPUI UI.

## Native request scheduling

A synchronous `terminate:` call from a GPUI action can enter AppKit's Later
modal run loop while GPUI still owns its mutable `App` `RefCell`, causing the
termination handler to re-enter a live borrow. Deferring the initial
`terminate:` through the main dispatch queue can instead deadlock through
queue ordering with handler work.

The application adapter therefore asks `NSApplication` to perform selector
`terminate:` with nil after delay zero using the public inherited
`NSObject performSelector:withObject:afterDelay:` API. The request runs on the
next AppKit run-loop turn after the GPUI callback stack is released; the
`applicationShouldTerminate:` callback may then safely schedule its one Umark
handler on the main dispatch queue.

## Fail-closed editing gate

Real-file editing is enabled only after bridge installation and native handler
registration/attachment both pass. The Shell begins startup-pending and
read-only; only bootstrap may open the gate after both proofs exist. A
permanent failure leaves real files read-only and surfaces an explicit
diagnostic. This prevents either a transient startup gap or a warning-only
bridge failure from exposing editable persistent content without a cancellable
exit.

## No GPUI fork decision

The method is additive, uses only public AppKit/runtime APIs, does not alter the
delegate layout, and preserves the delegate instance. A GPUI fork or revision
change would introduce a much larger maintenance and dependency-verification
surface without being necessary for the locked implementation.

## Consequences

- Every cooperative AppKit termination entry reaches one dirty guard.
- Asynchronous saves and final application-state persistence finish before an
  allow reply.
- Save failure, conflict, uncertain durability, or state-flush failure keeps
  the process alive.
- Deferred conflicts are shown only after AppKit receives the cancel reply and
  are drained sequentially in stable tab order.
- Final application-state persistence rechecks the committed generation on the
  main context and retries if newer structural state superseded it.
- `PreservedExisting` is an explicit safe policy during unresolved/failed
  restore phases: the known prior state is retained instead of writing a
  partial replacement.
- Runtime ABI validation and a small unsafe boundary become release gates.
- `applicationWillTerminate:` is limited to non-cancellable final cleanup.
- Real files remain read-only if the bridge cannot be installed.

## Upgrade revalidation

Any GPUI, Objective-C binding, Rust target, SDK, deployment-target, or delegate
lifecycle change requires re-running the runtime installation probe and real
native termination tests. If a future GPUI exposes a public cancellable hook,
Umark should prefer it and retire the injected method after equivalent tests.

## Verification evidence

The runtime bridge reported `GPUIApplicationDelegate`, selector
`applicationShouldTerminate:`, encoding `Q24@0:8@16`, return size 8, pointer
width 64, unchanged delegate identity, and preserved
`applicationWillTerminate:`. Native interaction passed clean Cmd-Q, Umark menu
Quit, Developer Native Termination, final-window close, and external
`NSRunningApplication.terminate`; dirty Save, Don't Save, Cancel, conflict,
permission failure, multiple-dirty choices, and repeated Quit used one alert
and denied exit when required.

A literal Dock-menu click is still **Needs user manual verification** because
the available computer-control surface could not obtain the Dock accessibility
window. Dock and externally initiated native termination share AppKit's
delegate negotiation; the latter was exercised. Logout and shutdown use the
same selector but were intentionally not exercised destructively.

## Force Quit limitation

Force Quit, `SIGKILL`, power loss, and crashes bypass cooperative AppKit
termination. Step 10B crash recovery remains necessary and is not replaced by
this bridge.

## Rejected alternatives

- **Use `on_app_quit`.** It is post-decision and cannot cancel.
- **Guard only Cmd-Q or Umark's menu.** Dock and system requests bypass those
  gesture-specific paths.
- **Use window-close callbacks.** They do not implement application
  termination negotiation.
- **Observe termination notifications.** Notifications cannot return Cancel
  or Later.
- **Swizzle `terminate:`.** This changes a broader AppKit method and is harder
  to reason about than implementing the documented delegate protocol.
- **Replace the delegate with an incomplete proxy.** It risks breaking GPUI's
  launch, menus, URL handling, Dock menu, ivar, and shutdown lifecycle.
- **Patch or update GPUI.** The direct additive bridge is sufficient and keeps
  the locked dependency graph intact.
