# Step 12A Handoff: Safe Attachment Import Core

## Status and commit lookup

The immutable Step 12A baseline is:

```text
142513030714774c36a6a8ce53c128cd91423998
```

The completion commit is intentionally not hard-coded into the document it
contains. Resolve it after checkout with:

```bash
git log -1 --format=%H -- docs/STEP_12A_HANDOFF.md
```

Required subject:

```text
feat(assets): add safe attachment import core
```

Implementation, documentation, and crate-level automated verification are
complete. Step 12B/12C integration and native manual QA are outside this commit.

## Delivered boundary

`umark-assets` now implements:

- `AttachmentPolicy`, `AttachmentMode`, `LinkStyle`, and `NameStrategy`;
- `AttachmentImportRequest`, `AttachmentImportPlan`,
  `AttachmentImportJob`, and `AttachmentImportOutcome`;
- explicit `AttachmentImportState` and Move/cleanup outcomes;
- `TemporaryAttachment` plus validated temporary session/attachment identity
  foundations for Step 12C;
- `AttachmentError`, exact `CreatedAttachmentIdentity`, and observable
  `OrphanDiagnostic`; and
- Unicode-preserving alt text, local percent-encoded Markdown paths, and
  renderer-neutral image fragment construction.

The crate retains no GPUI, AppKit, UI, Editor, Workspace Entity, parser, or
renderer dependency. Its only direct external dependencies are already locked
Workspace packages: Serde, SHA-2, and thiserror.

## Safety result

- Absolute request identities and lexical normalization: passed.
- Template traversal/unknown placeholder rejection: passed.
- Destination containment and symlink-component rejection: passed.
- Ordinary source and source symlink rejection: passed.
- Exact 10 MiB accepted; 10 MiB + 1 rejected: passed.
- Hidden complete staging and no-overwrite publication: passed.
- Collision names `image.png`, `image-2.png`, ...: passed.
- ASCII extension lower-casing with Unicode stem preservation: passed.
- Copy source retained: passed.
- Move source retained until commit, then exact source removed: passed.
- Reference creates/deletes no file: passed.
- Transaction rejection removes the exact created file: passed.
- Replacement-path cleanup is refused and records Orphan Diagnostic: passed.
- Undo/physical asset separation: encoded by API and test; document integration
  remains Step 12B.
- Remote download and automatic orphan deletion: absent by construction.

## Automated verification

Completed on Apple Silicon with official rustup Rust 1.97.1:

```text
cargo test -p umark-assets --locked
11 passed, 0 failed; doctests 0 failed
```

Targeted rustfmt, Clippy with warnings denied, locked metadata/dependency graph,
and `git diff --check` are required immediately before the independent commit.
The complete Workspace/UI/FFI gate belongs to the final Step 12C handoff so
this small foundational change does not repeatedly run an unrelated full build.

## Documentation

- Core contract: `docs/ASSET_SYSTEM.md`.
- Architecture decision: `docs/adr/033-attachment-import-and-path-policy.md`.
- This handoff: `docs/STEP_12A_HANDOFF.md`.

## Next boundary

Step 12B may add Finder file drop, pasteboard file/bitmap ingestion, background
batch coordination, one exact document transaction, stale-result rejection,
and local image reconciliation. It must not move Objective-C runtime code into
`umark-ui`, fetch remote images, or weaken FFI F1.

Step 13 Quick Look has not been executed.
