# ADR 008: Transactions, Anchors, and Unified Undo

## Status

Accepted by Step 4C on 2026-08-21. The complete quality gate and FFI F1 result
are recorded in `docs/STEP_4C_HANDOFF.md`.

## Context

Step 4B established a private Ropey-backed `DocumentBuffer`, typed UTF-8
positions, `SourceSpan`, biased anchors, directional selections, revisions,
and a crate-private replacement primitive. Umark now needs one editing model
for ordinary typing, Source Editor, Rich Editor, image commands, input-method
composition, Undo/Redo, and future Workspace commands.

Allowing each surface to mutate text or keep its own history would immediately
split the document source of truth. It would also make anchor behavior depend
on which surface initiated an edit, make Undo depend on the currently focused
caret, and let transient marked text escape to Markdown parsing or autosave.
The transaction boundary must remain independent of Ropey's public types and
must fail atomically when a revision, position, selection, history fragment,
or composition invariant is stale.

## Decision

`DocumentBuffer::apply_transaction` is the only public entry for committed
forward text mutations. Every editing surface constructs the same
`EditTransaction`; `EditKind` records intent but does not select a different
mutation engine. `undo` and `redo` replay document-owned history, while the
explicit composition methods are the only public transient mutation path.
The raw Rope and `replace_primitive` remain crate-private.

An `EditTransaction` contains:

- zero or more `TextEdit` replacements in pre-transaction UTF-8 coordinates;
- the full directional `Selection` before and after the command;
- an `EditKind`;
- the expected `DocumentRevision`; and
- an optional explicit `TransactionGroup`.

The expected revision is an optimistic concurrency guard. A transaction is
accepted only when it still matches `DocumentBuffer::revision()`. A stale
request returns `TransactionError::StaleRevision`; Umark never silently rebases
it against newer text.

## Multi-edit validation and atomic application

All edit spans refer to the same pre-transaction document state. Construction
sorts edits by ascending start position while retaining the caller's original
indices for diagnostics. It rejects intersecting spans and rejects any shared
start coordinate, including two insertions or an insertion and replacement.
The latter rule avoids an implicit, surface-dependent tie-break order.

Application follows this sequence:

1. reject an active composition and a stale expected revision;
2. validate the pre-edit selection and every exact UTF-8 range;
3. read only the affected deleted fragments and remove content-identical
   no-ops;
4. compute each retained edit's post-state range with checked arithmetic;
5. clone the shared Rope root into a candidate and apply retained edits from
   highest source offset to lowest;
6. validate the requested post-edit selection against the candidate;
7. allocate a new content-state identity and history entry; and
8. publish candidate Rope, revision, and history together.

Every failure before publication leaves text, revision, dirty state, and both
history stacks unchanged. Applying right to left preserves all pre-state
coordinates. Each changed primitive replacement advances `DocumentRevision`
once, so a multi-edit transaction advances it by its changed-edit count. A
transaction consisting entirely of no-ops creates no history, does not clear
redo, and does not advance the revision.

## Anchor and selection transformation

`TextAnchor::transformed_by` implements the single-replacement rule below.
The anchor always retains its original bias.

| Anchor position relative to replacement `[start, end)` | `Before` | `After` |
|---|---|---|
| before `start` | unchanged | unchanged |
| pure insertion at its position (`start == end`) | stays at `start` | moves to inserted end |
| at `start` or inside a non-empty replaced range | new start | new end |
| exactly at the old exclusive `end` | new end | new end |
| after `end` | shifted by the replacement byte delta | shifted by the replacement byte delta |

All arithmetic is checked. `AnchorTransform` records the exact geometry of
changed replacements in the order in which they affected the Rope. It can
migrate a `TextAnchor` or both endpoints of a `Selection`; selection
anchor/head order and both biases are preserved, including for a reversed
selection. `EditTransaction::transform_anchor` and `transform_selection`
describe prospective request geometry, whereas the `AnchorTransform` returned
by `TransactionOutcome` or `HistoryOutcome` excludes actual content no-ops and
is the correct transform for durable anchors.

`DocumentBuffer` does not own a view's live caret or a global anchor registry.
Editors own their live selections and durable anchors, submit the before/after
selection values, and apply the returned exact transform where needed.

## Fragment-only unified history

`UndoHistory` is owned by `DocumentBuffer`. A committed entry retains only the
deleted and inserted UTF-8 fragments, their before/after spans, original edit
indices, selection before/after, edit kind, grouping token, and content-state
identities. It does not retain a materialized document or a Rope snapshot.
`retained_text_bytes()` makes that memory property observable.

Undo verifies the currently affected bytes against the recorded inserted
fragment before restoring the deleted fragment. Redo performs the inverse
verification and reapplies the exact inserted fragment. Both operations build
and validate a Rope candidate before publishing it. History replay restores
the recorded directional selection and never consults the view's current
caret.

A fresh committed edit clears redo. A rejected or all-no-op transaction does
not. Adjacent transactions carrying the same non-`None` `TransactionGroup`
token form one stack unit; ungrouped transactions and different tokens remain
separate. Undo replays a group in reverse transaction order, and redo replays
it forward.

## Save points and dirty identity

Dirty state is not a mutable boolean and is not inferred from
`DocumentRevision`. History assigns a monotonically increasing,
branch-unique, crate-private `ContentStateId` to every new committed state.
IDs are never reused after Undo followed by a new edit. `DocumentSavePoint` is
an opaque, document-bound marker for one such state, and
`DocumentBuffer::is_dirty()` compares the current committed state with its
saved marker.

This model lets Undo return to a saved state even though replay advanced the
technical document revision. Redo makes it dirty again. A new branch after
Undo cannot accidentally compare equal to an abandoned redo state.
Background persistence captures `(DocumentSnapshot, DocumentSavePoint)` with
`snapshot_for_save()`, which immediately creates a grouping barrier. The exact
candidate is later passed to `acknowledge_saved()`. A save of state A therefore
cannot mark later state B clean, and Undo can still return to A. Cross-document
acknowledgement is rejected. Step 4D deliberately removed direct current-state
marking: only the candidate paired with bytes that actually reached durable
storage can be acknowledged. Snapshot capture is rejected during composition
so transient bytes cannot become a persisted save point.

## Composition transactions and downstream gating

Input-method marked text uses `TransientEdit` and a document-owned
`CompositionTransaction`:

- `begin_composition` captures only the original affected fragment and the
  full pre-composition selection, then installs marked text without history;
- `update_composition` must target the exact active marked span and current
  revision, and replaces it without history;
- `commit_composition` validates the final marked span and records at most one
  original-to-final `CompositionCommit` history transaction; and
- `cancel_composition` restores the exact original fragment and selection,
  without adding history or clearing existing redo.

Empty marked text cancels an active composition and is ignored while idle.
`unmark_composition` reports an ambiguous active state without guessing commit
or cancel; explicit resolution remains required.

Returning to the original bytes is a committed-content no-op and preserves
history. While composition is active, committed edits, Undo/Redo,
`snapshot_for_save`, and `committed_snapshot` are rejected.
Transient update and cancel outcomes report `should_parse() == false` and
`should_autosave() == false`; only a committed history result opens those
downstream gates. Parse callers should use `committed_snapshot()`; save callers
should use `snapshot_for_save()` and acknowledge the returned candidate only
after durable persistence. Neither boundary may publish unrestricted transient
marked text.

## Private Rope and primitive boundary

Ropey remains an implementation detail. No transaction, outcome, error,
history value, transform, save point, or composition value exposes a Ropey
type. Candidate mutation uses Rope structural sharing internally. The
crate-private primitive remains unavailable to Source Editor, Rich Editor,
Markdown, Workspace, FFI, and application code, so they cannot bypass history,
revision, anchor, or composition invariants.

## Consequences

- Source, Rich, image, formatting, paste, merge, and ordinary input commands
  share one committed mutation and Undo/Redo implementation.
- Revision checks make stale asynchronous or view-generated commands explicit
  failures rather than guessed rebases.
- Multi-edit application is deterministic and atomic, at the cost of rejecting
  ambiguous same-start requests that callers must combine first.
- History memory scales with changed fragments, not document size, while Rope
  candidate construction retains structural sharing.
- Selection restoration is deterministic and independent of focus or current
  caret state.
- Durable anchor owners must consume the returned `AnchorTransform`; the
  document does not maintain an implicit global anchor registry.
- Composition is visible to the active editor without becoming committed
  history, parse input, autosave input, or a save point.
- `DocumentRevision` identifies technical text mutations; `ContentStateId`
  identifies logical committed content. They deliberately answer different
  questions.

## Rejected alternatives

### Public `replace` or Rope access

Rejected because a surface could bypass revision checks, anchor migration,
Undo/Redo, dirty identity, and composition gating, permanently coupling the
public API to the backend.

### Separate history per editor surface

Rejected because the same source document can be edited through multiple
surfaces. Independent histories cannot replay one byte-exact command order or
restore selections consistently.

### Store complete document snapshots in every history entry

Rejected because a one-byte edit in a 10 MiB document must not retain another
10 MiB materialization. History stores changed fragments only.

### Use the current caret when undoing

Rejected because focus and selection may change after a command. Undo restores
the selection recorded with the committed transaction or group.

### Dirty boolean or revision equality

Rejected because Undo can return to saved bytes after the revision advances,
and branching after Undo must not reuse the identity of an abandoned state.

### Commit every marked-text update

Rejected because an input method can issue many intermediate replacements for
one user-visible input. Intermediate marked text must not pollute Undo,
Markdown parsing, or autosave.

### Automatically reorder or merge same-start edits

Rejected because there is no universal semantic ordering between coincident
insertions and replacements. The command producer must express one
unambiguous replacement.

## Upgrade validation

Any change to this model must keep the following checks in the same review:

1. verify exact UTF-8 boundary, overlap, same-start, selection, and stale
   revision failures are atomic;
2. verify multi-edits apply from pre-state coordinates and Undo/Redo restore
   byte-identical text;
3. verify the actual anchor bias table, checked arithmetic, reversed selection
   direction, and returned no-op-free transforms;
4. verify grouped history ordering, redo invalidation, and caret-independent
   selection restoration;
5. verify branch-unique save points across save, Undo, Redo, and divergent new
   edits;
6. verify composition begin/update/commit/cancel, history count, and
   parse/autosave/snapshot/save gating;
7. verify 10 MiB middle edits retain only affected history fragments and do
   not require full-document materialization;
8. run the fixed-seed property suite plus all document and Workspace tests;
9. confirm Ropey remains absent from public rustdoc and the internal Umark
   dependency graph remains unchanged; and
10. rebuild and rerun the arm64/macOS 14 FFI Probe, which must remain F1.
