# Image Import

Umark routes Finder drops and clipboard images through the same attachment
pipeline. The UI owns input identity and the final document transaction;
`umark-assets` owns filesystem policy and publication.

## Public input APIs

- Finder drag/drop uses GPUI `ExternalPaths`.
- Clipboard file lists use GPUI `ClipboardEntry::ExternalPaths`.
- Encoded clipboard images use GPUI `ClipboardEntry::Image`, including PNG and
  TIFF payloads exposed by the locked GPUI revision.
- Umark does not inspect private pasteboard types. No Objective-C runtime or
  `NSPasteboard` fallback is needed for the locked dependency.
- String clipboard entries stay in the ordinary editor paste lane. An HTTP(S)
  image URL is inserted as text and is never downloaded.

Image bytes are bounded by the attachment policy and never written to logs or
debug output.

## Transaction boundary

One user action captures the active session, Ready generation, canonical
document path, `DocumentIdentity`, document revision, mode-specific selection,
and insertion lane. Its filesystem jobs run in the background. Each item is
planned and imported independently in selection order.

After all items settle, Umark rechecks the captured evidence. A closed tab,
path change, new document revision, changed selection, mode change, active
composition, save, conflict, inaccessible/deleted file, or fail-closed editing
gate rejects the result. Exact files created by the rejected batch are cleaned
using their recorded filesystem identities; cleanup failures remain visible as
orphan diagnostics.

All successful Markdown fragments from the batch are joined in original order
and applied as one `EditTransaction` with `EditKind::Image`. A non-empty
selection is replaced. A failed item does not roll back other successful items,
but no filesystem success can produce a partial Markdown transaction. Move
sources are removed only after that transaction commits.

Undo removes only the Markdown transaction. It deliberately keeps the physical
attachment.

For Untitled sessions, this same input and transaction pipeline publishes into
the Recovery-derived temporary directory and inserts `umark-temp-asset://`
links. The application-owned Rich/Preview loader resolves those links locally.
First Save As migrates every internal link before final Markdown is written;
see `TEMPORARY_ATTACHMENTS.md`.

## Mode behavior

- Edit inserts at the RichEditor source selection.
- Split inserts at the SourceEditor selection.
- Preview rejects the mutation and asks the user to switch to Edit or Split.

Both RichEditor and Preview continue to request images through the existing
bounded local-resource lane after parse/reconciliation. Umark-generated percent
escapes are decoded before local path validation, preserving spaces, Chinese
text, and Emoji. TIFF dimensions receive a bounded header preflight before the
locked GPUI decoder runs.

## Progress and diagnostics

The active tab shows a small `Importing N image(s)…` indicator. Completion
diagnostics contain only item indexes, paths, state identities, and typed
errors—never encoded image bytes.
