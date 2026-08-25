# Step 12C Handoff

## Delivered

- Recovery-bound Untitled storage at Application Support
  `TemporaryAttachments/<recovery-id>` with no temporary paths in `state.json`.
- Stable, non-network `umark-temp-asset://` Markdown resources resolved only
  for the current Recovery identity by Rich Editor and Preview.
- Finder drop, clipboard file, and clipboard bitmap insertion into Untitled
  documents through the existing ordered one-transaction image batch.
- Copy, Move, and Reference behavior across temporary import and first Save
  As, including Reference source metadata and encoded-bitmap rejection in
  Reference mode.
- First Save As publication, complete URI replacement in one frozen internal
  transaction, exact save-candidate capture, atomic Markdown save, clean
  non-undoable success baseline, final Move handling, and exact old-session
  cleanup.
- New-edit/stale-session rejection, pre-commit rollback, exact final-file
  cleanup, orphan diagnostics, and durability-uncertain fail-closed handling.
- Explicit local and native **Don't Save** cleanup with directory/child identity
  protection. Ordinary restart retains temporary images.
- Persisted Settings controls for mode, directory template, link style, and
  naming strategy. The fixed limit remains 10 MiB.
- Saved Markdown rename/move continues to avoid automatic link rewriting.

## Automated coverage

- Copy, Move, Reference, collision, Unicode, 10 MiB boundary, traversal,
  symlink, transaction cleanup, and orphan diagnostics.
- Finder drop, clipboard bitmap/file, multi-image ordering, stale result, and
  one Markdown transaction.
- Untitled temporary import, Recovery reopen, first-save migration, migration
  failure cleanup, exact discard identity, frozen new edits, clean success
  baseline, and 10 MiB Markdown with a temporary image.
- Settings roundtrip/default migration and absence of temporary data in
  application state.
- Rich temporary-resource classification and the existing bounded native image
  loader.

## Verification commands

- `cargo test -p umark-assets`: 17 passed.
- `cargo test -p umark-ui`: 213 passed (also confirmed by the workspace run).
- `cargo test --workspace`: 1,140 passed: 1,139 crate tests plus one
  doctest.
- `cargo clippy -p umark-assets -p umark-document -p umark-macos -p umark-rich-editor -p umark-ui -p umark-app --all-targets -- -D warnings`:
  passed.
- Repository dependency and locked GPUI revision gates: passed.
- Rust 1.97.1, arm64, macOS 14 static-library/Swift FFI gate: exact `F1`.
- `cargo fmt --all -- --check` and `git diff --check`: passed.

Manual macOS Finder/clipboard/Settings/Save As interaction remains a release QA
item; automated tests exercise the same public GPUI values and core state
transitions without driving the native UI.

Step 13 Quick Look was not started.
