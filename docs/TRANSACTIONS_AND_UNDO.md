# Transactions and Unified Undo/Redo

`umark-document` has one committed editing path. Ordinary input, Source
Editor, Rich Editor, image insertion, formatting, paste, and merge commands
all submit `EditTransaction` values to the same `DocumentBuffer`. The edit kind
is descriptive metadata; it does not open a second mutation implementation.

## Apply a committed edit

A command producer captures the current revision and its complete directional
selection, builds exact UTF-8 spans, and submits a transaction:

```rust
use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection,
    SourceSpan, TextAnchor, TextEdit, Utf8Offset,
};

fn insert_text(
    document: &mut DocumentBuffer,
    byte: usize,
    text: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let at = Utf8Offset::new(byte);
    let range = SourceSpan::empty_at(at);
    let before = Selection::collapsed(TextAnchor::after(at));
    let after_offset = byte
        .checked_add(text.len())
        .ok_or("selection position overflow")?;
    let after = Selection::collapsed(TextAnchor::new(
        Utf8Offset::new(after_offset),
        AnchorBias::After,
    ));
    let transaction = EditTransaction::try_new(
        [TextEdit::new(range, text)],
        before,
        after,
        EditKind::Insert,
        document.revision(),
    )?;

    let outcome = document.apply_transaction(transaction)?;
    if outcome.should_parse() {
        let _snapshot = document.committed_snapshot()?;
        // Schedule Markdown work with the committed snapshot.
    }
    Ok(())
}
```

Real editor code should calculate the post-edit selection with checked typed
position helpers rather than reuse bare `usize` across coordinate systems.
The example keeps the arithmetic visible to emphasize that the transaction
does not silently clamp or rebase positions.

`selection_before` and `selection_after` preserve anchor/head direction and
both anchor biases. `DocumentBuffer` does not own the view's current selection;
it records the supplied values in history and returns them in outcomes.

## Multi-edit commands

Every `TextEdit` in a transaction uses the document coordinates at
`expected_revision`. The constructor normalizes them into ascending order.
The following are rejected before mutation:

- intersecting replacement spans;
- two edits with the same start coordinate;
- stale expected revision;
- out-of-range or interior UTF-8 boundaries; and
- pre- or post-edit selections outside the corresponding document state.

On application, content-identical replacements are removed. Remaining edits
are installed on a shared Rope candidate from right to left, so an earlier
edit cannot invalidate a later pre-state coordinate. Only after the candidate
and post-edit selection validate are Rope, revision, content-state identity,
and history published.

Every error is atomic. It does not alter text, revision, dirty state, Undo, or
Redo. An all-no-op transaction also leaves those values unchanged. Each
changed primitive advances the document revision once, so callers should
always capture the returned revision rather than assume a transaction adds
exactly one.

## Migrate anchors and selections

`TransactionOutcome::anchor_transform()` reports the exact changed geometry.
Apply it to persistent annotations, diagnostics, or view-owned anchors:

```rust
# use umark_document::{AnchorBias, DocumentBuffer, EditKind, EditTransaction,
#     Selection, SourceSpan, TextAnchor, TextEdit, Utf8Offset};
# fn update(document: &mut DocumentBuffer) -> Result<(), Box<dyn std::error::Error>> {
# let caret = Selection::collapsed(TextAnchor::after(Utf8Offset::new(0)));
# let range = SourceSpan::empty_at(Utf8Offset::new(0));
# let transaction = EditTransaction::try_new(
#     [TextEdit::new(range, "x")], caret, caret, EditKind::Insert,
#     document.revision())?;
let durable = TextAnchor::new(Utf8Offset::new(0), AnchorBias::After);
let outcome = document.apply_transaction(transaction)?;
let migrated = outcome.anchor_transform().transform_anchor(durable)?;
# let _ = migrated;
# Ok(())
# }
```

At an insertion point, a `Before` anchor stays before inserted bytes and an
`After` anchor follows them. For a non-empty replacement, a biased anchor at
the start or inside resolves to the corresponding new edge; an anchor at the
old exclusive end resolves to the new exclusive end. Positions after the edit
shift by its byte delta. `transform_selection` migrates both endpoints without
normalizing a reversed selection or discarding bias.

The transform returned by an applied or replayed operation excludes content
no-ops. `EditTransaction::transform_anchor` is useful for prospective command
geometry, but it cannot inspect current bytes and therefore includes every
requested edit.

## Undo, Redo, and explicit groups

`DocumentBuffer::undo()` and `redo()` return `Ok(None)` when their stack is
empty. A successful `HistoryOutcome` includes direction, primary edit kind,
transaction/edit counts, revision before/after, exact selection before/after,
and an anchor transform for the replay.

Undo never reads the currently focused caret. It verifies the live affected
fragments and restores the selection captured before the transaction. Redo
verifies the inverse fragments and restores the recorded post-transaction
selection. A mismatch fails atomically and returns the history entry to its
original stack.

By default each transaction is one stack unit. Adjacent commands can opt into
one logical unit with a fresh caller-managed token:

```rust
# use umark_document::{DocumentBuffer, EditKind, EditTransaction,
#     Selection, TextAnchor, TextEdit, TransactionGroup, Utf8Offset,
#     SourceSpan};
# fn grouped(document: &DocumentBuffer) -> Result<(), Box<dyn std::error::Error>> {
# let selection = Selection::collapsed(TextAnchor::after(Utf8Offset::new(0)));
let group = TransactionGroup::new(42);
let transaction = EditTransaction::try_new(
    [TextEdit::new(SourceSpan::empty_at(Utf8Offset::new(0)), "x")],
    selection,
    selection,
    EditKind::Format,
    document.revision(),
)?.with_group(group);
# let _ = transaction;
# Ok(())
# }
```

Only adjacent transactions with the same non-`None` token combine. Reusing a
global token is incorrect. A new changed committed command clears Redo; an
invalid or all-no-op command does not.

`UndoHistory::retained_text_bytes()` reports the total inserted plus deleted
UTF-8 payload in both stacks. History retains fragments and geometry, not a
full document copy or Rope snapshot.

## Save points and dirty state

`DocumentBuffer::is_dirty()` compares opaque committed content-state
identities. It is deliberately not `revision != saved_revision`: Undo and
cancelled composition can advance the technical revision while returning to
previous committed bytes.

For background file I/O, capture bytes and identity atomically with
`snapshot_for_save()`. It returns `(DocumentSnapshot, DocumentSavePoint)` and
immediately closes the current transaction group. Write that snapshot, then
pass the same candidate to `acknowledge_saved(&candidate)`. If committed edits
arrive during I/O, the old candidate is acknowledged while the current
document remains dirty. Closing the group at capture also guarantees that Undo
can return to the exact saved state.

Save points carry private document identity; acknowledging a candidate issued
by another buffer returns `SavePointDocumentMismatch`. There is no direct
current-state marking shortcut: only a candidate captured alongside the bytes
actually persisted may be acknowledged. Snapshot capture fails while
composition is active, so transient marked text cannot become durable content.

## Input-method composition

Composition is an explicit transient lifecycle:

1. `begin_composition(TransientEdit, selection_before)` stores the original
   affected fragment and selection and installs initial marked text.
2. `update_composition(TransientEdit)` replaces exactly the current marked
   range. The request must use the current revision.
3. `commit_composition(TransientEdit)` installs the final text and records one
   original-to-final `EditKind::CompositionCommit` history transaction when
   the committed bytes differ from the original.
4. `cancel_composition(expected_revision)` restores the original fragment and
   directional selection without creating history or clearing Redo.

An empty marked-text begin/update follows the verified macOS input state
machine: it cancels an active composition and is an ignored no-op while idle.
`unmark_composition()` never guesses an outcome. It returns
`CompositionUnmarkOutcome::Ambiguous` while keeping marked text active, or
`Inactive` when no composition exists; an explicit commit/cancel must resolve
the ambiguous state.

Use `composition()` to inspect the active original/current fragment state.
Ordinary committed transactions, Undo, Redo, `snapshot_for_save`, and
`committed_snapshot` are rejected while composition is active.

Always drive downstream work from outcome gates:

```rust
# use umark_document::TransactionOutcome;
fn schedule(outcome: &TransactionOutcome) {
    if outcome.should_parse() {
        // Schedule a committed Markdown parse.
    }
    if outcome.should_autosave() {
        // Schedule autosave for committed content.
    }
}
```

Marked updates and cancel return `false` for both gates. A real composition
commit returns `true`. Returning to the original bytes creates no history and
keeps both gates closed.

## Editor integration contract

Source Editor, Rich Editor, image commands, and other command producers must:

- hold or receive the same `DocumentBuffer` source of truth;
- express commands with `TextEdit`, typed UTF-8 spans, selections, the current
  revision, and the appropriate `EditKind`;
- submit through `apply_transaction` rather than create local text mutation
  or history paths;
- consume the returned selection and `AnchorTransform`;
- use `TransactionOutcome`/`HistoryOutcome` gates for parse and autosave; and
- treat every `TransactionError` as an observable rejected command, not hide
  or retry it against different text without reconstructing the command.

No consumer may add Ropey to its public boundary or call the crate-private
primitive.

## Complexity and large documents

For `k` requested edits, transaction normalization is O(k log k). Exact span
mapping uses Ropey's tree/chunk indexes. A transaction reads and retains only
the affected fragments, clones Rope's shared root into a candidate, and
performs localized remove/insert operations; it does not materialize the full
document as an algorithmic prerequisite. Undo/Redo work is proportional to the
recorded changed fragments and Rope edit costs.

The Step 4C large-document check creates a 10 MiB document dynamically,
inserts in the middle, snapshots it, and verifies history retained-byte
accounting against the affected fragment rather than document size. It uses no
machine-sensitive wall-clock threshold and commits no large fixture.

## Step 4D integration

Step 4D implements strict UTF-8/BOM loading, preferred-ending detection,
physical-byte file revisions, explicit save preconditions, same-directory
atomic replacement, and versioned Recovery. The normal file lifecycle uses
`snapshot_for_save()` for bytes plus the exact content-state candidate and
calls `acknowledge_saved()` only after a durable save succeeds. Recovery uses
`committed_snapshot()` instead: it must not close transaction grouping or mark
the document saved. Neither path mutates through another text engine or turns
dirty state back into a boolean. See `docs/FILE_IO_AND_RECOVERY.md`.
