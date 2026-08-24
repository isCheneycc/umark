# Step 10B Handoff: Autosave, Untitled Documents, and Crash Recovery

## Status and commit lookup

Step 10B is accepted by the complete automated, Rustdoc, dependency, and FFI
gates. The immutable baseline is:

```text
a7f2c9ab0b61003c190b98a4ea35c81e9497affe
feat(workspace): enable safe editing and manual save
```

After the independent Step 10B commit is created, obtain its completion SHA
with:

```bash
git rev-parse HEAD^0
```

Required subject:

```text
feat(workspace): add autosave and crash recovery
```

ADR 024 is already the cancellable-macOS-termination decision delivered with
Step 10A-R, so the Step 10B orchestration decision uses the next free number,
ADR 025.

## Delivered behavior

### Autosave

`AutosavePreferences` defaults to enabled with an 800 ms delay and accepts
only 200–5000 ms. Versioned application state persists the exact accepted
preference and migrates V1 state to the safe default. Settings exposes the
real enabled toggle; no unsupported delay editor is shown.

Each document session owns a generation-qualified autosave coordinator. A
committed edit replaces the prior timer; stale timers and foreign, duplicate,
closed, mismatched-revision, clean, conflicted, failed, or composition-active
work are rejected explicitly. Tab switch, window blur, Cmd-S, and native
termination use immediate save intent. Autosave uses the Step 10A exact atomic
save pipeline and never invents a target for an Untitled document.

### Untitled documents

Cmd-N creates one empty, initially clean `Entity<DocumentBuffer>` and a
pathless persistence session. Titles are `Untitled`, `Untitled 2`, and so on.
Source and Preview retain the same document entity. The first committed edit
becomes dirty; Cmd-S routes to Save As. A successful Save As retargets the
existing session, tab, editor, Preview, history, and Recovery metadata only
after its atomic completion is accepted. Application state never serializes
Untitled text.

### Crash Recovery

`RecoveryStore` retains versioned, checksummed committed snapshots with the
optional source path and exact source `FileRevision`. Every Ready UI session,
including a file-backed one, receives an isolated lifecycle Recovery ID; a
source path is metadata and tab-deduplication identity, not a reusable crash
slot. Normal writes use `Missing` for an unowned slot and exact
`Unmodified(RecoveryRevision)` replacement after accepting a record. An
unreviewed or foreign record is never overwritten.

Before real-file editing can open, a background probe creates or validates a
real non-symlink Recovery directory and completes a same-directory atomic
write, file sync, rename, guarded removal, and directory sync. The background
scan then isolates corrupt siblings. Native termination may authorize the gate
earlier, but editors stay read-only until the probe and top-level scan succeed.
A top-level failure is visible, keeps sessions read-only, and can be explicitly
retried after the filesystem is repaired.

Committed dirty changes schedule an independent 650 ms Recovery intent.
Composition is excluded. Recovery neither acknowledges a save nor writes the
source file. An accepted normal save queues exact cleanup; newer records are
preserved. A failed active write followed by queued cleanup resolves as
`NoRecord` when no physical record committed, instead of leaving a false
durability failure.

Startup shows the Shell before disk work. Valid records are reviewed one at a
time with bounded metadata and no document text:

- Restore moves the recovered Rope into a dirty path-backed or Untitled
  session without overwriting disk;
- Discard removes only the selected physical revision; and
- Later leaves the record for the next launch and proceeds to valid siblings.

Source presence is inspected on the background executor. Recovery V1 has no
wall-clock timestamp, so the prompt honestly shows captured document revision,
slot prefix, physical record fingerprint, and byte length.

## Native termination ordering

Path-backed dirty documents finish ordered exact normal saves. Untitled dirty
documents must have current durable Recovery. Save failure, conflict,
durability uncertainty, Recovery failure, or final application-state failure
denies exit. Don't Save deliberately removes current Recovery before the final
state flush so discarded edits do not reappear.

Every noninteractive native-termination segment has one 30-second,
request-epoch and generation-qualified deadline. The pre-choice settle segment
is disarmed while the user is in the native NSAlert. After Save or Don't Save,
one budget spans Save/Discard, Recovery, and the final state write, including
latest-generation retries. Timeout sends one fail-closed NO reply and restores
the running application; old timers and late completions cannot affect a newer
request.

## Files and dependency boundary

The implementation is confined to the existing Step 10 ownership layers:

- `umark-document`: strict Recovery record/storage primitives and writable
  durability probe;
- `umark-workspace`: executor-neutral autosave, Recovery, save, and pathless
  tab/session coordination;
- `umark-ui`: timers, Untitled/Save As, Recovery review, settings, and
  fail-closed editing gate;
- `umark-app`: startup ordering, application-state V2, and bounded native
  termination coordination; and
- `umark-macos`: Application Support Recovery path boundary.

No dependency version changed. The 15-package internal dependency graph,
locked GPUI revisions, Rust 1.97.1, Apple Silicon target, and macOS 14 target
remain unchanged. Workspace and Document own no GPUI/AppKit executor.

## Verification

All commands used official rustup Rust 1.97.1 with
`MACOSX_DEPLOYMENT_TARGET=14.0` and the active macOS SDK.

| Check | Result |
|---|---|
| Baseline | `a7f2c9ab0b61003c190b98a4ea35c81e9497affe` |
| Locked GPUI and single-source check | Passed, exit 0 |
| 15-package internal dependency graph | Passed, exit 0 |
| Locked Cargo metadata | 15 Workspace members / 889 resolved packages, exit 0 |
| Workspace check and Rustfmt | Passed, exit 0 |
| Workspace all-target Clippy with `-D warnings` | Passed, exit 0 |
| `umark-document` | 100 passed, including 10 MiB Recovery and writable-probe cases |
| `umark-workspace` | 92 passed |
| `umark-ui` | 127 passed |
| `umark-app` | 43 passed |
| Full Workspace | 677 unit tests + 1 doctest passed, 0 failed |
| Warning-denied Rustdoc (`umark-document`, `umark-workspace`, `umark-ui`) | Passed, exit 0 |
| `git diff --check` | Passed, exit 0 |
| FFI | F1, exit 0 |
| Rust staticlib | `target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a`, arm64 |
| Swift Probe | `/tmp/umark-ffi-spike`, arm64, macOS minos 14.0 |

The app launched from current source. Runtime logs showed the actual native
termination bridge, Recovery path configuration, deferred safe-editing request,
background scan, successful writable probe, and only then the editing gate
opening. The Mac was locked when the UI-control smoke test began, so this run
could not be closed through the visible menu and was stopped after recording
the evidence. Native visual interaction and normal-close exit for this exact
Step 10B build remain user-manual; no UI result is fabricated.

## Known limits and next step

- There is no file watcher or automatic external-change reload yet.
- There is no full external-change conflict lifecycle beyond the existing
  checked-save conflict.
- Split remains disabled.
- Rename, Move, Trash, Duplicate, and Finder reveal/selection behavior remain
  later Step 10 work.
- Recovery V1 intentionally has no timestamp.
- Cross-process compare-and-rename is not a filesystem transaction; exact
  per-process coordination prevents known stale writes, while Step 10C adds
  watcher-based external-change observation.
- Native UI/visual checks for this exact build require an unlocked Mac.

The next independent milestone is Step 10C: file watching, clean external
reload, and conflict handling. Step 10C must reuse these exact document,
session, save, Recovery, and termination authorities.
