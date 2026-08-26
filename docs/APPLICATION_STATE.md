# Application State

Umark persists only the structural information needed to reconstruct the
Shell and Workspace session plus bounded application and presentation
preferences. The state format deliberately excludes document content and
derived runtime payloads.

## Storage boundary and path

The macOS boundary resolves:

```text
~/Library/Application Support/Umark/state.json
```

through `dirs::data_dir()` in `umark-macos`. Neither `umark-ui` nor the
Workspace Core concatenates a home-directory string. `umark-ui` defines and
validates renderer-neutral DTOs; `umark-app` owns bounded reads, generation-
ordered writes, corrupt-file backup, debounce, and shutdown handling.

All persistence filesystem work is blocking by nature and is scheduled on a
background worker. It is never performed during GPUI render.

## Version 4 schema and strict historical migration

The current outer schema is `PersistedApplicationStateV4`:

```text
version: 4
shell:
  theme_preference
  left_sidebar_visible
  left_sidebar_width
  right_sidebar_visible
  right_sidebar_width
autosave:
  enabled
  delay_ms
workspace:
  version: 1
  root
  expanded_directories
  open_tabs
  active_tab
document_views[]:
  identity:
    kind: file | recovery
    path | recovery_id
  mode
  split_focus
  split_ratio
  source_scroll
  preview_scroll
  source_selection
  rich_selection
  rich_scroll_anchor:
    source_anchor
    offset_within_block
  outline_heading_utf8_offset
```

Autosave defaults to enabled with an 800 ms delay. The delay is validated in
the inclusive range 200 through 5,000 ms; invalid persisted values fail
explicitly rather than being clamped.

Versions 1, 2, and 3 remain exact historical read types; their fields are not
repurposed. Version 1 supplies default Autosave and an empty `document_views`
vector. Version 2 preserves Autosave and likewise receives no view records.
Sessions from either format therefore use current Edit defaults.

Version 3 migration is explicit:

```text
Source  -> Edit
Preview -> Preview
Split   -> Split
```

Its sole directional `selection` seeds both Version 4 `source_selection` and
`rich_selection`, preserving the user's location at upgrade time; the two
selections evolve independently after migration. Rich receives no saved scroll
anchor. A missing mode in a Version 4 view record defaults to Edit. The next
accepted structural write persists Version 4. Unknown future versions are
rejected and quarantined; the reader never guesses their meaning.

Every Version 4 view record is keyed either by one path already present in
`workspace.open_tabs` or by the stable Recovery ID of an Untitled/recovered
tab. It stores Edit/Preview/Split mode, the last authoritative Split pane, a
finite Source share clamped to 0.25–0.75, independent Source and Preview scroll,
independent directional Source/Rich selections with both anchor biases, an
optional Rich source anchor plus finite within-block offset, and the current
Outline heading as a Source UTF-8 offset. Preview scroll is semantic: a
top-level render-item index plus an offset within that item, not an unstable
raw list pixel or `RenderNodeId`. Rich scroll is likewise source-stable rather
than a mounted-view index. Every Source/Rich/Outline offset uses checked `u64`
and is projected to a valid current-document UTF-8 boundary before use.

The workspace value is the path-only `WorkspaceRestoreStateV1` from Step 8A.
It persists no `WorkspaceId`, `TreeNodeId`, `DocumentSessionId`, open file
bytes, `FileRevision`, `DocumentBuffer`, Undo/Redo, Recovery payload,
clipboard, syntax tree, search results, parsed Markdown, or renderer entity.
Settings-open state, focus, responsive auto-collapse, and the editable
development document are also transient.

The Step 15E manual update coordinator is likewise application-scoped but
entirely transient. Check/download generations, Release metadata and notes,
rate-limit state, progress, errors, and verified-DMG paths are not written to
`state.json`, Autosave, or Recovery. A normal restart may rediscover a verified
same-version cache only by refreshing Manifest/SHA identity and re-hashing the
DMG; it does not restore a previously displayed update dialog.

The format is strict: unknown fields, unknown outer/workspace versions,
invalid sidebar widths, Autosave delay, non-finite presentation coordinates,
duplicate view identities, file identities outside the open-tab set,
malformed Recovery IDs, malformed JSON, and exceeded limits are typed errors.
The application restores at most 100 tabs. Workspace Restore retains its
10,000-expanded-directory and path-state bounds. Version 4 accepts at most 100
document-view records. Both the UI schema and storage layer apply byte bounds;
disk reads are capped at 4 MiB.

Serde's V1 `PathBuf` representation cannot encode an arbitrary non-UTF-8 Unix
path. Such a state fails explicitly instead of writing a lossy substitute.
Operational in-process path identity remains lossless.

## Write protocol

Structural and restorable presentation changes emit one persistence event.
Theme choice, manual sidebar visibility/width, Autosave preference, Workspace
root, expanded directories, file-backed tab order, active file-backed tab,
per-tab mode/ratio, Source selection/scroll, Preview semantic scroll, and
Rich selection/source-anchor scroll, and current Outline heading are persisted.
Render frames, search results, document input, Untitled content, parsed/
rendered/Rich projection payloads, image state, and Recovery progress are not.

Normal writes are debounced for 400 ms. The app snapshots DTO bytes on the
main context and sends a prepared job to the background executor. Each job:

1. verifies the payload is within the 4 MiB storage bound;
2. advances a checked process-local generation;
3. creates a collision-resistant temporary file in the state file's own
   directory with create-new semantics;
4. writes all bytes, flushes the stream, and synchronizes the file;
5. checks that no newer generation superseded it;
6. atomically renames the temporary file to `state.json`;
7. synchronizes the parent directory.

One process-local writer lock serializes jobs around the rename boundary. A
delayed older job that starts after a newer generation was prepared returns
Stale, and an older job can never overwrite bytes already committed by a
newer job. A request racing a job's final generation check is ordered after
that in-progress commit and its own prepared job follows it. Serialization
failure explicitly invalidates pending older jobs rather than allowing stale
bytes to masquerade as the failed snapshot. Errors are logged with their
operation and path; they do not crash the application or silently claim
success. A post-rename directory-sync failure is classified separately
because bytes may already be committed.

Temporary cleanup failures remain observable with both the original operation
error and leftover path. A state symlink or non-regular state path is rejected
rather than followed.

## Startup and corruption recovery

The window is presented before filesystem restoration completes. Startup
first applies any decoded shell preference so theme and manual sidebar
geometry settle before the Workspace scan finishes. Path normalization,
Workspace construction, scans, and document loads then run on background
workers. Saved state is synchronously merged with the current Shell before
path work starts. Each user-owned scope has explicit precedence: changed
theme/sidebar preferences replace saved Shell preferences, an Autosave toggle
made during the read independently replaces saved Autosave preferences, a
successfully installed user Workspace replaces the saved root, and any user
tab-set mutation makes the current tab set authoritative. Document-view
precedence is tracked independently per stable file/Recovery identity: an
explicitly changed current view replaces that identity's saved view, untouched
saved views remain eligible while validation is in flight, and records for
closed/discarded tabs are removed. A checked tab-interaction generation
rejects prepared saved tabs when that set changes again during path
validation. Transient Welcome, Settings, and Developer surfaces are preserved,
and late document loads cannot steal their focus.

Recovery-keyed presentation records remain in every durable snapshot while
the launch Recovery prompt is pending or explicitly deferred with Later. A
Restore consumes the record into the Ready session; Discard removes it; and a
successful Recovery scan removes identities for which no durable candidate
exists. This prevents the RestoreFinished write from erasing Split/scroll state
before the Recovery review begins, without persisting Recovery text in
`state.json`.

While the initial state read is in flight, structural user changes are
captured but their disk write is deferred until the read/corrupt-quarantine
decision completes. This prevents the reader from quarantining a concurrently
written valid state file. If the app closes while reading, the existing file
is left untouched. After decoding, the UI emits a complete content-free merged
fallback before background path/Recovery validation begins. Further structural changes
refresh that complete in-memory fallback during Applying, but do not schedule
an intermediate disk write. `RestoreFinished` captures the accepted Shell and
schedules the first durable write; `RestoreFailed` preserves the existing
file. A normal close during Applying flushes the latest complete merged
fallback, never a partial Shell with missing saved paths.

A folder-panel/drop intent does not become persistent merely because it was
selected. Only successful root construction marks the Workspace scope as
changed. Therefore a failed or canceled root request leaves the saved root
eligible for restoration, while a successful newer request wins over a late
saved root.

Only after application-state restoration reaches a terminal branch does Umark
start the independent Recovery scan. This preserves the user's current focus
and tab-interaction precedence while keeping every Recovery filesystem
operation off the first-window path.

If `state.json` is missing, startup uses defaults. If it is malformed,
unsupported, or otherwise invalid, the original bytes are moved beside it to
a collision-resistant name of the form:

```text
state.corrupt-<timestamp>-<pid>-<counter>.json
```

The parent directory is synchronized after that rename. Umark then opens with
default state and a non-blocking diagnostic. A corrupt file cannot prevent the
first window from appearing.

Restore is best-effort per path:

- a valid root schedules a fresh background scan;
- accepted scan data remaps persisted expanded directory paths;
- existing Markdown tabs load independently;
- a prepared/migrated Version 4 view record follows its canonicalized tab
  identity;
- accepted Ready load restores mode, last Split focus, ratio, checked
  independent Source/Rich selections, Source scroll, Rich source-anchor scroll,
  and a generation-qualified Preview scroll request;
- an accepted analysis result restores the current Outline heading only when
  its Source offset still maps to the current document;
- a saved active path is reactivated if it survived normalization;
- missing roots/files and other recoverable path diagnostics do not block
  unrelated tabs;
- loose files outside the root remain ordinary restored tabs;
- every real restored document starts read-only and becomes editable only
  after persistence initialization and the strict native safe-termination
  gate both succeed.

No single bad tab can block the rest of the restore. Canonical-path
deduplication still applies during replay.

## Shutdown flush

The app continuously keeps the newest serializable snapshot available to the
application lifecycle boundary. Cooperative application termination now
enters the Step 10A-R native bridge before AppKit accepts exit. The bridge
returns `NSTerminateLater`; after dirty-document policy has reached an allow
state and required Recovery durability is current, the application coordinator
prepares a final background state write. It does not send
`replyToApplicationShouldTerminate:YES` until those policies have completed.

Final writes retain the normal checked generation protocol. When a worker
reports a committed generation, the coordinator rechecks it against the latest
requested structural generation on the main context. If UI state superseded
the worker result, the coordinator prepares another final flush rather than
allowing termination with a stale snapshot.

Two restore phases deliberately do not replace the state file:

- while the startup read has not established whether existing bytes are
  valid; and
- after a read/serialization failure has selected preserve-existing behavior.

They return the typed `PreservedExisting` outcome. This is an explicit safe
policy, not a swallowed write error: the known prior structural state remains
untouched instead of being replaced by a partial or untrusted snapshot. Other
prepare, write, stale, or durability failures deny termination and keep the
application open.

The locked GPUI `on_app_quit` hook remains bounded and non-cancellable, so it
is used only for final cleanup/logging after AppKit accepts termination. It
does not start the first save, ask the user for a decision, or serve as the
authoritative final-state write boundary.

Native clean/dirty allow and deny flows are retained from the accepted Step
10A bridge. Step 10B adds bounded exact save/Recovery/final-flush sequencing
and stale timeout tests. The fresh complete automated
state-persistence/Workspace gate passed; see `docs/STEP_10B_HANDOFF.md` for
counts and commands. The current-build visible normal-close smoke remains
user-manual because the Mac was locked during UI control.

## Security and privacy properties

- The state file contains paths plus bounded Shell, Autosave, and document-view
  preferences only.
- Autosave contributes only its enabled flag and bounded delay.
- Document views contribute only mode, bounded geometry, independent
  directional selections, Source/Rich/Preview scroll coordinates, and one
  Source heading offset.
- It never contains Markdown text, unsaved input, Undo, Recovery contents, or
  clipboard, parse-tree, Render Document, search-result, or image data.
- Reads and writes are size-bounded.
- Symlink state files and non-regular targets are rejected.
- An old job cannot replace a newer committed generation.
- Corrupt input is preserved for diagnosis instead of silently discarded.
- All file-I/O failures are observable and recoverable at launch.

Future document-lifecycle schema changes must use a new version and must not
repurpose Version 1, Version 2, Version 3, or Version 4 fields. Untitled
content remains Recovery-only and is intentionally absent from application
state.
