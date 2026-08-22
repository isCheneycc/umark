# Umark Source Editor Interactions

## Status

Introduced by Step 6C. Contract for grapheme-safe editing, keyboard
navigation, mouse selection, and clipboard behavior; the completion record is
`docs/STEP_6C_HANDOFF.md`.

## Grapheme boundary engine

`grapheme.rs` wraps `unicode_segmentation::GraphemeCursor` (pinned 1.12.0)
over the document core's O(log N) chunk API:

- `umark_document::DocumentBuffer::chunk_at_utf8(offset)` — the storage chunk
  containing an offset (renderer-neutral; no Ropey type leaks);
- `chunk_beginning_at_utf8(offset)` — forward chunk walking.

Public surface: `next_boundary`, `prev_boundary`, `is_boundary`,
`boundary_at_or_before`, `boundary_at_or_after`, `expand_span_to_graphemes`,
`cluster_at`, plus word queries below. Properties:

- Clusters resolve across Ropey chunk boundaries via `PreContext` /
  `NextChunk` context feeding; nothing is materialized.
- Offsets inside a multi-byte scalar snap outward before cursor use, so no
  mid-surrogate request can panic or silently clip.
- CRLF is one cluster (UAX #29 GB3); Emoji, flags (RI pairs), ZWJ families,
  combining sequences, keycap, skin-tone, and variation-selector sequences
  delete as units.
- Document start/end behave exactly (no next boundary at EOF, none before 0).

## Word movement policy (explicit)

Segments follow UAX #29 (`split_word_bound_indices`): consecutive whitespace
forms one segment, punctuation is its own segment, and CJK ideographs segment
per character (plain UAX #29; documented limitation).

- `word_prev_boundary` / `word_next_boundary`: pure-whitespace segments are
  *transparent* — movement jumps whole runs and stops at the start/end of the
  nearest significant segment (one containing a non-whitespace character).
  Punctuation stops.
- `word_span_at`: the raw UAX-#29 segment containing the offset — the
  double-click target, including whitespace/punctuation segments.
- Search windows start at 2048 bytes and grow on demand; a truncated window
  never yields a false boundary. No full-document scan ever runs.

## Keyboard navigation

`navigation.rs` implements macOS semantics over typed offsets:

| Keys | Behavior |
|---|---|
| Left / Right | One Extended Grapheme Cluster; non-extending moves over a non-empty selection collapse to that edge first |
| Shift+Left/Right | Extend from the fixed anchor; direction flips preserve the anchor |
| Up / Down | Preserve `desired_visual_x`; measured once on the source line, remembered across lines, clamped to target-line content |
| Home / End | Physical line content boundaries (line ending excluded) |
| Cmd+Left / Cmd+Right | Line start / end |
| Cmd+Up / Cmd+Down | Document start / end |
| Option+Left / Right | Word boundaries per the policy above |
| Shift+Option variants | Extending word movement |
| Cmd+A | Select the entire document |

The caret can never rest inside a cluster: every landing offset is a resolved
boundary. Vertical movement receives measured x through the
`VisualXProvider` trait (the editor supplies shaped-frame geometry; tests use
synthetic monospace metrics).

## Deletion

Backspace / Delete remove exactly one cluster (or the entire ordered
selection) through one `EditTransaction { EditKind::Delete }` — one history
unit; Undo restores text and selection byte-exactly. Collapsed carets at
document edges are explicit no-ops. While composition is active the action is
refused with `TransactionError::CompositionInProgress`; the IME owns those
keys.

## Mouse selection

- Click: focus + caret at the clicked boundary (Step 6B path).
- Shift+Click: extend from the current anchor.
- Drag: mouse-down stores the anchor; mouse-move updates the head with live
  selection quads from real shaped geometry; mouse-up ends the drag.
- Autoscroll: dragging past the viewport edge scrolls one line per event.
- Double-click: select the raw word segment under the click.
- Triple-click: select the physical line's content.
- During composition clicks only take focus; commit/cancel stays with the
  platform callback order.

## Clipboard

Plain text only; the clipboard is never treated as a C string (NUL survives).
Operations refuse during active composition.

- **Copy** (`cmd-c`): collapsed selection → explicit no-op; otherwise writes
  the ordered slice. The revision never changes.
- **Cut** (`cmd-x`): two phases — stage (verify eligibility + write) then
  delete through one transaction only after the write returned success. A
  failing clipboard leaves the document untouched with no history entry.
- **Paste** (`cmd-v`): reads plain text and replaces the selection in one
  transaction (`EditKind::Paste`); empty clipboard is an explicit no-op.
- The platform seam is abstracted behind `ClipboardWrite` / `ClipboardRead`;
  GPUI binds them to `read_from_clipboard` / `write_to_clipboard`, tests use
  recording/failing fakes to prove atomicity.
