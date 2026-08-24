# Step 10D Handoff: Source / Preview Split Mode

## Status and commit lookup

The immutable Step 10D baseline is:

```text
c16b8636b7762f1ee5826da9fdc9ef92dbebe6ea
feat(workspace): add file watching and conflict handling
```

After the independent Step 10D commit is created, obtain its completion SHA
with:

```bash
git rev-parse HEAD^0
```

Required subject:

```text
feat(ui): add source preview split mode
```

This handoff is committed with Step 10D. Resolve the immutable completion SHA
after checkout with `git rev-parse HEAD^0`; verify the required subject above
before using it.

ADR 026 is already occupied by Step 10C. Step 10D therefore records its
decision as ADR 027.

## Delivered behavior

### Three truthful modes

Ready file-backed, Untitled, and recovered tabs now support `Source`, `Preview`, and `Split`. Split uses
the existing formal Source Editor on the left and the existing Native Preview
on the right. WYSIWYG Edit is still absent and is not exposed as a working
surface.

Each tab owns its mode and Source-share ratio independently. Source-to-Split,
Preview-to-Split, Split-to-Source, and Split-to-Preview transitions preserve
the same `Entity<DocumentBuffer>`, Source Editor entity, Native Preview entity,
analysis session, Undo history, save point, Recovery slot, and watcher state.
Theme changes update both visible sides through the same semantic theme.

### Divider and responsive layout

Split starts at 50/50. The draggable divider updates the active tab using the
central document surface as its coordinate frame. Persisted ratios are clamped
to 0.25–0.75, and each pane has a 240 px logical minimum.

If both minimums cannot fit, the effective frame temporarily presents the
last focused pane (Source is the initial default). The requested Split mode
and stored ratio are not changed, so widening the window restores the two
panes. No pane overlap or negative-width layout is permitted.

### Live Preview and identity

Source editing remains on the existing transaction/IME/Undo/Autosave/Recovery
path and never waits for Preview. A committed change enters the existing
background analysis coordinator. Pending analysis preserves last-good Preview,
and stale/foreign/duplicate parse results cannot roll it back. Split creates no
second document, editor, Preview, parser, or complete source string.

### Outline and focus

Clicking an Outline heading in Split reveals the accepted heading in Preview,
projects the same source span to a collapsed Source selection, reveals the
Source offset, and focuses Source. The shell verifies that navigation does not
change `DocumentRevision`.

Current heading is deterministic: Source selection owns Source mode, Preview
visibility owns Preview mode, focused Source is primary in Split, and Preview
is primary when Source is not focused. Each side falls back to the other when
its own heading is unavailable.

### Versioned state restoration

Application state advances to `PersistedApplicationStateV3`. Its bounded
`document_views` records use either an open file path or a stable Recovery ID
for an Untitled/recovered tab and retain:

- mode;
- last authoritative Split pane;
- normalized split ratio;
- Source horizontal and vertical scroll;
- Preview semantic top-level item and intra-item offset;
- directional Source selection with anchor/head bias; and
- current Outline heading as canonical Source UTF-8 position.

At most 100 unique view records are accepted. File identities must correspond
to an open path and Recovery identities must parse exactly. V1 and V2 migrate
to V3 with empty view records, so older states use Source and default
positions. Non-finite numeric data, unknown fields and versions, duplicate
identities, malformed Recovery IDs, and file identities outside the open-tab
set fail with a typed error. Restored source offsets are checked and projected
to a valid UTF-8 boundary; Preview restoration is clamped against the accepted
Render Document. Restoring Split focus preserves which pane owns the saved
current Outline heading.

No document text, Undo, Recovery payload, parse/render data, search result,
clipboard value, or GPUI entity identity enters `state.json`.
Pending Recovery presentation records survive the initial RestoreFinished
write and the Later choice. They are consumed only by Restore or removed by an
explicit Discard/no-candidate reconciliation.

## Files and modules

The Step 10D change is contained in:

- `crates/umark-ui/src/application_state.rs`
- `crates/umark-ui/src/document_session.rs`
- `crates/umark-ui/src/split_layout.rs`
- `crates/umark-ui/src/mode_switcher.rs`
- `crates/umark-ui/src/shell.rs`
- `crates/umark-ui/src/source_editor_demo.rs`
- `crates/umark-ui/src/title_bar.rs`
- `crates/umark-source-editor/src/editor.rs`
- `crates/umark-source-editor/src/element.rs`
- `crates/umark-source-editor/src/events.rs`
- `crates/umark-source-editor/src/tests.rs`
- `crates/umark-preview/src/lib.rs`
- `crates/umark-preview/src/preview.rs`
- `apps/umark-app/src/persistence.rs`
- `docs/SPLIT_MODE.md`
- `docs/adr/027-source-preview-split-mode.md`
- this handoff and the related documentation updates.

No internal crate edge, external dependency version, GPUI revision, Rust
version, or macOS deployment target changes in Step 10D.

## Automated evidence

The focused implementation suites completed during integration:

| Validation | Result |
|---|---|
| `umark-source-editor` | **149 passed, 0 failed** |
| `umark-preview` | **36 passed, 0 failed** |
| `umark-ui` | **159 passed, 0 failed** |
| Source/Preview/Split transitions and identity | **Covered by focused tests** |
| Divider default/clamp and narrow fallback | **Covered by focused tests** |
| V1/V2 to V3 migration and V3 validation | **Covered by focused tests** |
| Source/Preview scroll capture and restore | **Covered by focused tests** |
| Outline dual reveal/current-heading policy | **Covered by focused tests** |
| Independent multi-tab ratio | **Covered by focused tests** |
| 10 MiB Split and bounded Preview path | **Covered by focused tests** |
| WYSIWYG remains unavailable | **Covered by focused tests** |

The final Step 10D gate completed against the exact commit candidate:

| Validation | Result |
|---|---|
| Official rustup Rust 1.97.1 / arm64 / macOS 14 | **Passed** |
| GPUI revision / exact 15-package graph | **Passed** |
| Workspace check / Rustfmt / all-target Clippy `-D warnings` | **Passed** |
| Full Workspace tests | **755 unit + 1 doctest passed, 0 failed** |
| Warning-denied Rustdoc | **Passed** |
| FFI staticlib / Swift Probe | **F1; arm64; macOS minos 14.0** |
| `git diff --check` | **Passed** |

## Verification commands

Run with official rustup Rust 1.97.1 and the macOS 14 environment:

```bash
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh

rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings

rustup run 1.97.1 cargo test -p umark-source-editor --locked
rustup run 1.97.1 cargo test -p umark-preview --locked
rustup run 1.97.1 cargo test -p umark-ui --locked
rustup run 1.97.1 cargo test --workspace --locked

RUSTDOCFLAGS="-D warnings" \
rustup run 1.97.1 cargo doc \
  -p umark-source-editor \
  -p umark-preview \
  -p umark-ui \
  --no-deps \
  --locked

./scripts/test-ffi-spike.sh
cargo run -p umark-app --locked
git diff --check
```

## Manual verification

The automated model and integration checks do not establish visual or native
interaction quality. The following remains **Needs user manual verification**
until exercised in the running application:

1. Open two or more real Markdown tabs and confirm independent modes/ratios.
2. Move Source → Split and Preview → Split without losing selection or scroll.
3. Drag the divider and confirm both panes remain usable at both clamps.
4. Narrow the window until the focused-pane fallback appears, switch pane
   focus, then widen it and confirm Split plus the previous ratio return.
5. Type and use Chinese IME in Source while Preview stays responsive and
   eventually reflects the committed revision.
6. Switch Light/Macchiato and confirm both panes update together.
7. Click Outline headings and confirm both sides reveal while Source receives
   focus and no edit/dirty transition occurs.
8. Restart and confirm mode, ratio, both scroll positions, selection, and
   heading restore without any document content appearing in `state.json`.
9. Open a 10 MiB Markdown fixture and confirm Split remains bounded and usable.
10. Confirm there is no false WYSIWYG Edit or bidirectional-scroll-sync claim.

Prior Step 7–10C visual/system acceptance that was already pending remains
pending; Step 10D does not retroactively satisfy it.

## Known limits and next step

- Source and Preview scrolling are intentionally independent.
- Narrow-window fallback follows the last focused pane (Source initially); it
  is a temporary effective layout, not a persisted mode change.
- Preview remains read-only; WYSIWYG/Rich Editor is not implemented.
- Presentation state is retained for file-backed and stable Recovery-identified
  tabs in `state.json`; document content remains exclusively in the existing
  file/Recovery lanes.
- Existing image-format, relative-navigation, and renderer budgets remain as
  documented by Step 9C.

After the final Step 10D gate and independent commit, continue automatically
to Step 10E. Step 10E owns New Markdown File/Folder, Rename, Move, Trash,
Finder integration, and relative Markdown link opening. Do not enter Step 11.
