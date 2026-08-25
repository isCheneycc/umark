# Step 12B Handoff

## Delivered

- Finder image drop through public GPUI `ExternalPaths`.
- Clipboard image files and encoded bitmap/PNG/TIFF through public GPUI
  clipboard entries; no private API and no AppKit fallback.
- Rich insertion in Edit, Source insertion in Split, and an explicit read-only
  notice in Preview.
- One ordered batch, independently reported item failures, one exact Markdown
  transaction, background filesystem work, lightweight progress, and exact
  cleanup on transaction/stale-result rejection.
- Tab-close, path, Ready generation, document identity/revision, selection,
  mode, composition, persistence, conflict, file-operation, and fail-closed
  gates.
- Remote URL strings remain ordinary paste text and are not downloaded.
- Existing Rich/Preview local image lane handles percent-encoded Unicode/space
  paths and bounded TIFF dimension preflight.
- Undo keeps the physical attachment.

## Tests and checks

- `cargo test -p umark-assets`
- `cargo test -p umark-ui image_import::`
- `cargo test -p umark-ui finder_drop_and_public_clipboard_bitmap_commit_one_transaction_each`
- `cargo test -p umark-ui preview_integration::tests::`
- `cargo clippy -p umark-assets -p umark-ui --all-targets -- -D warnings`
- dependency graph and GPUI pin scripts

Gate results on Apple Silicon with Rust 1.97.1:

- `umark-assets`: 12 passed.
- `umark-ui`: 211 passed.
- Clippy for both crates and all targets: passed with warnings denied.
- Internal dependency graph: passed.
- locked GPUI revision/single-source check: passed.
- `git diff --check`: passed.

Manual Finder/clipboard interaction remains a release QA item because the
automated tests inject the same public GPUI values without driving macOS UI.

## Deferred to Step 12C

Untitled temporary destinations, Recovery binding, first-Save-As migration,
and persisted attachment settings are intentionally not part of this commit.
