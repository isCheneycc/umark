# Asset System

Step 12A establishes the attachment boundary in `umark-assets`. The crate is
renderer-neutral and executor-neutral: it has no GPUI, AppKit, UI, editor, or
Workspace Entity dependency. Callers decide which background executor runs
every function named `_blocking`, and callers alone own the Markdown
`EditTransaction`.

## Default policy

```text
mode               = Copy
directory_template = ./assets/${document_stem}
link_style         = Relative
name_strategy      = OriginalWithSuffix
max_asset_bytes    = 10 MiB (10 * 1024 * 1024)
```

`AttachmentMode` is `Copy`, `Move`, or `Reference`. `LinkStyle` is `Relative`
or `Absolute`. `NameStrategy` is `OriginalWithSuffix`, `Timestamp`, or
`ContentHash`. The settings-facing values use stable snake-case Serde spelling.

Only `${document_stem}` is supported in the directory template. The template
must be relative and cannot contain any parent, root, or platform-prefix
component. `.` components are removed and the resulting absolute destination
is lexically normalized beneath the Markdown document directory before I/O.

## Import protocol

```text
AttachmentImportRequest
  -> AttachmentImportPlan::try_new        (pure lexical validation)
  -> AttachmentImportJob::run_blocking    (caller-selected background executor)
  -> complete hidden staging file
  -> sync staging file
  -> no-overwrite publish
  -> sync destination directory
  -> AttachmentImportOutcome              (Published or Referenced)
  -> exact Markdown TextEdit/EditTransaction owned by caller
  -> finalize_after_markdown_commit_blocking
```

The public `AttachmentImportState` names `Planned`, `Staged`, `Published`,
`Referenced`, `RolledBack`, and `Committed`. A staging path is never returned as
a Markdown destination. Publication uses a same-directory hard link from the
complete hidden staging file, which atomically creates the final name and fails
instead of overwriting an existing entry. The hidden link is removed only
after publication.

Copy retains the original. Move deliberately uses a copy-on-stage protocol and
retains the exact source until the Markdown transaction succeeds. Finalization
then verifies the source file identity and removes it. This ordering makes a
rejected Markdown transaction recoverable. Reference validates an ordinary,
non-symlink, bounded local file and creates no filesystem entry.

## Path and naming policy

The source and saved Markdown path must be absolute. The request path,
document path, and target directory are lexically normalized. Existing
destination components are inspected without following a symlink, missing
components are created one at a time, and the resulting directory is
canonicalized and checked beneath the canonical document directory.

Only ordinary source files are accepted. A lexical source symlink is rejected;
the opened file identity must also match the inspected file identity. Every
mode enforces the 10 MiB default by bounded reading, including Reference.

`OriginalWithSuffix` preserves the Unicode source stem. ASCII extensions are
normalized to lower case (`PNG` becomes `png`); non-ASCII extensions are
preserved exactly. Collisions are deterministic and never overwrite:

```text
image.png
image-2.png
image-3.png
```

Timestamp uses Unix-epoch milliseconds as the base name. ContentHash uses the
lower-case SHA-256 digest. Both retain the normalized original extension and
use the same collision suffix rule.

Relative Markdown links are computed from the canonical document directory.
Safe path characters and Unicode remain readable; ASCII URI/Markdown
delimiters are percent-encoded. The default result is:

```markdown
![image](./assets/document/image.png)
```

Alt text defaults to the original Unicode file stem and escapes only Markdown
label punctuation. `percent_decode_path` is the matching local-resource
boundary helper; it performs no URL or network operation.

Step 12B also permits an `EncodedBytes` request source for public clipboard
image payloads. Its debug representation records only byte length. Encoded
requests use the same bounded staged/published lane as files; Reference is
rejected because clipboard bytes have no external file identity, and Move has
Copy semantics because there is no source file to remove.

## Transaction failure and Undo

The file is published before the document transaction because Preview/Rich may
request it immediately after the edit is accepted. If transaction construction
or application fails, the caller invokes
`cleanup_after_transaction_failure_blocking`. Cleanup checks the exact
device/inode/length identity captured at publication and removes only that
file. A missing file is idempotent. A replacement, symlink, permission failure,
or other unsafe condition is preserved and recorded as an `OrphanDiagnostic`.

Cleanup errors never replace the primary import failure silently. A staging
cleanup failure returns both the primary `AttachmentError` and bounded orphan
evidence. Diagnostics contain paths, stage, and I/O category, never image
bytes.

Undo is document history only. Undo removes the Markdown reference but never
deletes a Copy/Move target or Reference source. Umark does not scan for or
automatically delete orphaned assets.

## Explicit exclusions

- No network client exists in `umark-assets`; remote URLs are never downloaded.
- No renderer or editor reads attachment bytes through this crate.
- No Markdown buffer is mutated by an import job.
- No automatic orphan collection or link rewrite exists.
- Untitled storage, Recovery binding, the `umark-temp-asset://` resource lane,
  explicit discard, and first-save migration are described in
  `TEMPORARY_ATTACHMENTS.md` and ADR 035.
