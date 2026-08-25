# Attachment Settings

Settings exposes the renderer-neutral `AttachmentPolicy` used by the next
image import or first-save migration:

- **Attachment Mode:** Copy, Move, or Reference.
- **Attachment Directory Template:** default
  `./assets/${document_stem}`.
- **Link Style:** Relative or Absolute.
- **Name Strategy:** Original with suffix, Timestamp, or Content hash.

The default is Copy + `./assets/${document_stem}` + Relative + Original with
suffix. The per-file byte ceiling is fixed at exactly 10 MiB and is not a user
setting.

The policy is stored in version-4 application state. Older version-4 files
that do not contain the additive field receive the default policy. Versions 1
through 3 also migrate to that default. Validation occurs before persistence:
absolute templates, parent traversal, unknown placeholders, and a changed byte
ceiling are rejected rather than silently normalized to a fallback.

Temporary attachment roots, session directories, attachment URIs, image
bytes, and document contents have no field in `state.json`.

## Mode semantics

- **Copy** publishes a new target and keeps the source.
- **Move** publishes first and deletes the exact source only after the related
  Markdown transaction commits. During first Save As, deletion of the old
  temporary file waits until the Markdown save succeeds.
- **Reference** validates an ordinary local source but does not copy or delete
  it. Encoded clipboard bitmap data has no external source identity and is
  therefore rejected in Reference mode as an independent batch-item failure.

Changing the policy does not rewrite existing Markdown. Renaming or moving an
already saved Markdown file also does not rewrite existing attachment links;
Umark keeps the Step 10E rule and warns that relative-path meaning may change.
