# Umark Step 3C-2D Handoff

## 1. Scope and commit boundary

This step records the user's completed visual acceptance of the five required
macOS candidate-window positions. It changes documentation only; the low-level
input Spike, its geometry, and all Rust code are unchanged.

- Baseline SHA: `13b14f05f920bfbbcfbecd2ebb728ad8d9f06367`.
- Completion commit: `docs(source-editor): record candidate window acceptance`
  (the commit containing this handoff).
- Completion SHA authoritative lookup:
  `git log -1 --format=%H -- docs/STEP_3C_2D_HANDOFF.md`.
- Rust: 1.97.1.
- Target: `aarch64-apple-darwin`.
- macOS: 26.6.2 (build 25G83).
- Candidate-window acceptance date: 2026-08-21.
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.

A Git commit cannot embed its own content-addressed SHA. The path-specific Git
lookup above is the canonical record, and the next handoff records the resolved
value as its exact baseline SHA.

## 2. User visual acceptance

The user reported all five required candidate-panel checks as passed after
direct visual inspection:

| Scenario | Result |
|---|---|
| Ordinary first line | Passed |
| Multiline middle | Passed |
| After moving the window | Passed |
| After resizing the window | Passed |
| Lines 25–30 with the caret at the visible bottom after scrolling | Passed |

The system-owned candidate panel was visually compared with the red dashed
caret marker. The marker, diagnostics, painted insertion caret, and
`bounds_for_range` all use the same shaped, scroll-adjusted geometry source.

## 3. Final classification

> **B1 — under the currently locked GPUI revisions, current macOS, and the
> Simplified Pinyin environment, low-level GPUI input, Umark-owned
> Buffer/Selection/Undo, Composition, and the candidate-window coordinate
> path are verified.**

This supersedes the previous B2 classification, whose only remaining blocker
was user visual acceptance of candidate placement. ADR 004's selected
architectural option remains Decision B: build Umark's Source Editor on public
low-level GPUI input APIs with Umark-owned state.

## 4. Evidence boundary

The B1 result means only that the technical Spike established the required
input, history, composition, and candidate-coordinate foundation in the locked
environment. It does not mean that any of the following are complete:

- the formal Source Editor;
- Rope-backed `DocumentBuffer` or indexed UTF-8/UTF-16 conversion;
- 10 MB loading, editing, layout, or performance;
- grapheme-safe movement and deletion;
- Markdown parsing, Preview, or Rich Editor; or
- Swift FFI or Quick Look.

`unmark_text` remains Ambiguous because no accepted real trace established its
semantic intent. The active empty-marked cancellation rule and candidate
placement must both be revalidated after a GPUI revision, macOS, or supported
input-method change.

The B2 classification and pending candidate table in
`docs/STEP_3C_2C_HANDOFF.md` remain unchanged as the historical snapshot at the
end of Step 3C-2C. This handoff supersedes them only for current status.

## 5. Validation

| Command | Result |
|---|---|
| `git diff --check` | Passed |
| `cargo test -p umark-source-editor --locked` | Passed: 43 passed, 0 failed |

Step 3C-2D did not rerun the full workspace quality gate because it changes
documentation only. The full Step 3C-2C checks remain recorded in
`docs/STEP_3C_2C_HANDOFF.md`.

## 6. Modified files

- `docs/LOW_LEVEL_INPUT_SPIKE.md`
- `docs/MACOS_IME_CALLBACKS.md`
- `docs/SOURCE_EDITOR_FEASIBILITY.md`
- `docs/adr/004-source-editor-adapter.md`
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/STEP_3C_2D_HANDOFF.md`

No Rust source, Cargo manifest, `Cargo.lock`, dependency revision, or IME trace
changed.

## 7. Next step

Proceed to Step 3D and validate the Rust staticlib ↔ Swift C ABI boundary. Do
not treat B1 as authorization to copy the Spike UI into the formal editor.
