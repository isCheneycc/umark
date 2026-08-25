# ADR 035: Recovery-bound Untitled attachments and first-save migration

- Status: Accepted
- Date: 2026-08-26

## Context

An Untitled document cannot use the final `assets/${document_stem}` directory,
but imported images must survive Recovery and ordinary restart. A first Save
As must never leave a mix of temporary and final links, must not mark an older
snapshot clean, and must not let Undo resurrect a temporary link after its
physical resource has been removed.

## Decision

Use `umark-temp-asset://<recovery-id>/<attachment-id>` as a dedicated local,
non-network URI. Store files in the Application Support
`TemporaryAttachments/<recovery-id>` directory. Recovery identity, not
ordinary application state, reconnects the resource lane after restart.

The assets crate owns session-directory identity, URI parsing, temporary
import, migration planning, exact cleanup, Reference source metadata, and
finalization. It remains independent of GPUI, AppKit, editors, and workspace
entities.

First Save As is an ordered protocol:

1. Capture document identity/revision and final Save As target.
2. Publish every unique temporary resource under the final attachment policy.
3. Reject the result if the tab, Recovery identity, document identity, or
   revision changed.
4. Replace all URI ranges in one internal Markdown transaction.
5. Freeze ordinary edits and capture the exact migrated save candidate.
6. Atomically save Markdown through the existing save coordinator.
7. On success, establish a clean history baseline, retarget the tab, finalize
   Move sources, and remove the exact temporary directory.
8. On pre-commit failure, roll back the transaction and clean only exact files
   published by this migration attempt.

The internal migration is reversible until save completion but is not added to
user Undo history. Successful migration clears prior Undo/Redo history because
older history can contain temporary URIs whose resources are no longer valid.

## Consequences

- Recovery roundtrips can render Untitled images without state-file content or
  network access.
- A new edit during background publication cancels the Save As attempt and
  leaves the original session recoverable.
- Copy, Move, and Reference retain their core semantics across the temporary
  boundary.
- Explicit discard owns cleanup; normal restart and ordinary state restore do
  not.
- Saved-document rename/move does not rewrite links.
- A post-rename directory-sync failure is represented as durability uncertain:
  the target is not adopted and the Untitled session remains recoverable. The
  complete visible final asset set is retained so already-visible Markdown is
  not deliberately broken.

## Rejected alternatives

- Ordinary relative placeholders: ambiguous after Recovery and easy to resolve
  against the wrong directory.
- `file://` temporary links: expose raw paths and bypass session identity.
- Persisting temporary paths in `state.json`: mixes recoverable content state
  into the content-free application schema.
- Deleting temporary files on every launch or tab close: destroys Recovery
  resources without an explicit discard decision.
- Recording migration in normal Undo history: permits stale internal URIs to
  reappear after physical cleanup.
