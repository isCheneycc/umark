# Temporary Attachments

Untitled documents have no final filesystem directory. Umark therefore stores
their imported images below:

`~/Library/Application Support/Umark/TemporaryAttachments/<recovery-id>/`

The directory name is the document's stable 64-character `RecoveryId`. It is
not copied into `state.json`; Recovery is the source of truth that reconnects a
restored Untitled session to the same directory after an ordinary app restart.

## Markdown URI

Untitled Markdown uses the non-network internal spelling:

`umark-temp-asset://<recovery-id>/<attachment-id>`

The attachment identifier is a SHA-256-derived lowercase hexadecimal identity
for the published filename. Rich Editor and Preview classify this as a Umark
temporary resource. Only the application-owned resolver may open it. It
requires the URI recovery identity to equal the current session, opens an
existing exact session directory without creating one, rejects symbolic links
and non-regular files, and then uses the ordinary bounded native image loader.
The URI is never passed to a URL or network loader.

## Lifetime

- A successful Untitled Markdown transaction publishes the temporary image.
- Recovery writes retain the URI as ordinary document text, so recovery after
  restart can render the image from the same Recovery-derived directory.
- Normal app restart does not clean temporary attachment directories.
- Closing an Untitled document does not clean the directory merely because a
  tab disappears. Cleanup begins only after an explicit **Don't Save** choice.
- Native application **Don't Save** waits for the same exact cleanup alongside
  Recovery cleanup.
- Cleanup captures the canonical directory device/inode identity, preflights
  every child as a regular non-symlink file, and removes only exact child
  identities. A replaced directory or child fails closed.

Umark does not scan for or automatically delete other “orphaned” directories.
An explicit per-session discard or a successful first-save migration is the
only deletion authority.

## First Save As

Every internal URI must be resolved and published at the final policy target
before document mutation. Umark then replaces all URI ranges in one frozen
internal `EditTransaction`, captures that exact save candidate, and performs
the normal atomic Markdown save. Ordinary edit, Undo, Redo, and composition
operations are blocked while this candidate is in flight.

On success the migrated bytes become a new clean, non-undoable history
baseline. This is deliberate: Undo must never resurrect an internal URI after
its temporary files have been deleted. Only after the save is acknowledged are
Move sources finalized and the exact old temporary directory removed.

Before the atomic rename, any failure rolls back the in-memory Markdown,
removes only this attempt's exact final publications, retains the temporary
session, retains the Untitled path identity, and leaves the document dirty. If
the atomic rename became visible but parent-directory sync failed, Umark does
not adopt the target or mark the document clean; it retains the complete final
asset set so the visible complete Markdown candidate is not made broken, while
also retaining the original Untitled Markdown and temporary resources for
recovery and diagnosis.
