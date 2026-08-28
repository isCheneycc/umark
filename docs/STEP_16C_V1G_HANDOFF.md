# Step 16C-V1G Handoff

## Identity

- Baseline: `c9ee48684b0594e5b60168b8f7517fefa8f262fd`
- Commit: run `git log -1 --format='%H %s'` after the V1G commit
- Subject: `fix(rich-editor): require explicit intent for split editing`
- Rust: 1.97.1
- Target: Apple Silicon, macOS minimum 14.0

## Root cause

The pointer path mapped `MissingSemanticUnit`, `MissingOwner`, and
`UnsupportedStructure` to the same `RequestEditInSplit` side effect. A normal
List whitespace hit could therefore change the entire product mode even
though it proved only that no exact child semantic unit owned that coordinate.
Dragging a giant block and querying giant-block IME geometry also emitted the
same implicit mode-change event.

## Resolution

- Added `FocusedSyntaxActivation::{Activate, NoEditableUnit, RequiresSplit}`.
- `MissingSemanticUnit` and `MissingOwner` now mean `NoEditableUnit`.
- `activate_focused_syntax_region` returns the typed decision and never emits a
  Split request.
- Final shaped row bounds provide exact right-side whitespace hit targets for
  List Item, Quote Paragraph, and Fenced Code units.
- Semantic nesting depth chooses the deepest exact item; no whole-List span is
  guessed.
- Single click on an unsupported structure selects it; double click requests
  Split; the explicit command continues to request Split.
- Giant-block drag and IME candidate geometry fail visibly without changing
  modes.
- Canonical Markdown, revision, Undo, viewport policy, and one-buffer identity
  are unchanged.

## Verification

- `rustup run 1.97.1 cargo test -p umark-rich-editor --locked`
- `rustup run 1.97.1 cargo clippy -p umark-rich-editor --all-targets --locked -- -D warnings`
- `cargo fmt --all -- --check`
- `git diff --check`

Coverage includes editable and unsupported typed activation, semantic gaps,
mounted right-side row geometry, deepest nested resolution, single/double
Table/Raw/Mermaid behavior, explicit Split command, IME boundaries, stable
revision and Undo identity, 50 alternating clicks, viewport preservation,
bounded reflow, giant blocks, and existing projection/input regressions.

## Manual status

Manual interaction remains Pending. Use the combined 16-item candidate matrix
in `STEP_16_MANUAL_QA.md` after V2B-1 creates the local App bundle.

Step 16D, RC3, Tag, and Release were not executed.

