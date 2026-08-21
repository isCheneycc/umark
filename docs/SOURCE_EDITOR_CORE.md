# Umark Source Editor Core

## Status

Introduced by Step 6B. This document is the contract for the formal,
document-backed Source Editor; the completion record is
`docs/STEP_6B_HANDOFF.md`.

## Purpose

The Source Editor is the formal Markdown source editing surface. It replaces
the Step 3C technical-validation spikes as the product entry and binds one
shared `Entity<DocumentBuffer>` as the only text truth.

## Fixed data flow

```text
GPUI EntityInputHandler
        ↓
Umark SourceEditor
        ↓
Entity<DocumentBuffer>
        ↓
EditTransaction / Composition API
        ↓
Unified Undo/Redo
        ↓
GPUI shaped visible lines
```

Forbidden and absent by construction: an internal `String` or Rope copy, a
second undo stack, a private revision counter, full-text `set_value`
synchronization, per-keystroke full-text diffing, and any dependency on
`umark-workspace` or `gpui_component::input::Editor`. Static tests enforce
that production modules never reference `SpikeBuffer`, the component editor,
or `materialize_text()`.

## Module map

| Module | Responsibility |
|---|---|
| `editor.rs` | The `SourceEditor` entity: constructor injection, committed/marked edit entry points, undo/redo, focus, mouse, scroll, `Render` |
| `editor_state.rs` | Interactive state only: selection, focus handle, desired x, scroll, viewport bounds, laid-out lines, bounded layout cache, theme reference, read-only flag, last error |
| `input_handler.rs` | Locked-GPUI `EntityInputHandler` implementation |
| `buffer_bridge.rs` | Headless bridge: UTF-16↔UTF-8 via document APIs, committed transactions, composition state machine, history replay |
| `layout.rs` | Pure visible-line planning (`plan_visible_lines`, overscan), scroll clamp, hit-test y mapping, `LayoutKey` |
| `selection_geometry.rs` | Caret/selection/marked underline quads from shaped lines; pure mouse hit test |
| `element.rs` | Custom GPUI element: reads only planned lines, shapes with cache, paints background/current line/selection/text/underline/caret, installs `ElementInputHandler` |
| `theme.rs` | The only place `umark-theme` values become GPUI types (`Color → Rgba/Hsla`, `TextWeight → FontWeight`, `FontRole → family`) |
| `events.rs` | `SourceEditorEvent`: `DocumentChanged`, `SelectionChanged`, `FocusChanged`, `CompositionChanged`, `RequestRevealSelection` — never carries text |
| `actions.rs` | `SourceEditorUndo` / `SourceEditorRedo` bound to `cmd-z` / `cmd-shift-z` in the `UmarkSourceEditor` key context |

Preserved spike modules (`ime_spike.rs`, `input_handler_proof.rs`,
`low_level_input_spike/`) keep their 43 tests running but are no longer the
default page; the shell exposes them through an explicit dev button.

## Document injection

`SourceEditor::new(document: Entity<DocumentBuffer>, theme: UmarkTheme,
window, cx)` receives a caller-created buffer. The editor never constructs or
copies one. Two editors over the same entity observe the same revision; a
transaction prepared against an older revision fails atomically with
`TransactionError::StaleRevision`, leaving text, selection, and history
untouched. A future Rich Editor can receive the same entity.

## Input handling

### UTF-16 bridge

Platform ranges convert exclusively through
`DocumentBuffer::utf16_to_utf8` / `utf8_to_utf16`. Mid-surrogate offsets fail
with `DocumentError::InvalidUtf16Boundary`; out-of-bounds offsets fail with
`OffsetOutOfBounds`; reversed ranges fail without touching the document.
Selection direction survives every conversion.

### Committed input

```text
requested UTF-16 range (or current selection)
→ ordered UTF-8 span → TextEdit
→ EditTransaction { expected_revision, selection_before/after, EditKind::Insert|Replace }
→ DocumentBuffer::apply_transaction
```

The caret collapses to the end of the inserted text; both directional
selections are recorded for exact Undo/Redo restoration.

### Composition (verified macOS rules)

```text
first non-empty marked update   -> begin_composition
further non-empty marked update -> update_composition
replace_text while active       -> commit_composition (one history unit)
empty marked update while active-> cancel_composition (no history)
empty marked update while idle  -> ignored no-op
unmark_text                     -> unmark_composition -> Ambiguous while active
```

No commit/cancel inference from Escape, Space, Enter, digits, focus, timers,
content, or input source ever exists in the formal path. Mouse clicks during
composition only take focus; caret movement defers to the platform callback
order.

### Undo / Redo

Keyboard (`cmd-z` / `cmd-shift-z`), demo buttons, and menu items all call the
same `perform_undo` / `perform_redo`. Restored selections come from
`HistoryOutcome`; the current caret is never consulted. Active compositions
surface the document's typed error instead of bypassing it.

## Viewport v0

No-wrap physical lines, vertical scroll, horizontal clipping. Only
`plan_visible_lines(scroll, viewport, line_height, total_lines)` — viewport
plus six overscan lines each edge — is read via `line_content_span` +
`slice_to_string` and shaped. A bounded `LayoutCache` keys shaped lines by
`(revision, line index, font size, theme id hash)`. The caret, selection
quads, marked underline, and the IME candidate rectangle all derive from the
same painted frame geometry (`selection_geometry.rs`), so candidate windows
anchor to the real caret. Page Up/Down, reveal-selection, and search come
with Step 6D.

Deliberately deferred to Step 6C: arrow-key navigation, Backspace/Delete,
word movement, drag/double/triple-click selection, clipboard.

## Theme adapter

`umark-source-editor/src/theme.rs` converts semantic tokens into GPUI values
and derives an `EditorPalette` snapshot per theme. No reverse dependency into
`umark-theme` exists.

## Test coverage

92 crate tests (43 preserved spike + 49 new) cover: ASCII/Chinese/Emoji
insertion, selection replacement, surrogate and out-of-bounds rejection,
stale-revision atomicity across two sessions, the full composition matrix
(begin/update/commit/cancel/no-op/unmark-ambiguous), single-history-unit
commits, cancel-without-history, Undo/Redo selection restoration, failed-
request atomicity, visible-line planning incl. a ≥10 MiB document window,
overscan bounds, scroll clamping, click hit-test mapping, caret geometry,
theme palette derivation, and the production-hygiene static checks.
