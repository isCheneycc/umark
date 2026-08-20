# Umark GPUI Editor and macOS IME Spike

## Scope

This report covers M0 Step 3A only: a technical spike of the locked
`gpui-component` multiline editor on macOS Apple Silicon. It does not introduce
`DocumentBuffer`, a source-editor adapter, Markdown input rules, Swift/FFI, or
any product editor behavior.

The dependency revisions remain unchanged:

| Dependency | Revision |
|---|---|
| `gpui-component` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| `gpui-base` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| Zed GPUI source | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

The spike was investigated and run on 2026-08-20 with Rust 1.97.1 and
`aarch64-apple-darwin`.

## 1. Actual Component

### 1.1 Types and source locations

The spike uses the real public multiline component:

- View: `gpui_component::input::Editor`, defined in
  `crates/ui/src/input/editor.rs` in the locked gpui-component checkout.
- State: `gpui_component::input::EditorState`, re-exported from gpui-base and
  defined as `InputBaseState<EditorMode>` in
  `crates/base/src/input/editor/mod.rs`.
- Shared input implementation: `crates/base/src/input/base/state.rs`.

No custom text box, `NSTextView`, HTML textarea, WebView, upstream fork, or
Cargo-cache modification is used.

### 1.2 Creation and ownership

`umark-source-editor::ime_spike::ImeSpike` owns an
`Entity<EditorState>`. It creates the entity with
`EditorState::new(window, cx)`, enables soft wrapping, and assigns the initial
multiline value. `umark-ui` renders it with `Editor::new(&editor_entity)` and
owns only the surrounding spike layout and controls.

The initial value is:

```text
English input test
中文输入测试
Emoji input test
```

The existing `umark-app` bootstrap still only creates the GPUI application and
window. The only application-layer change is passing `Window` into the root
view constructor so the editor state can be initialized through its real API.

### 1.3 Focus

The focus handle is obtained through the public `Focusable::focus_handle`
implementation on `EditorState`. The `Focus Editor` button calls the public
`EditorState::focus(window, cx)`. Undo and Redo first focus that same handle and
then dispatch the public `Undo` or `Redo` action to it.

The displayed `Focus` field is true only when the editor is on the window focus
path and the window is active. `InputEvent::Focus` and `InputEvent::Blur` are
also shown separately as the most recent input event.

## 2. Spike Diagnostics

The UI displays only structural diagnostics; it never writes the document
contents to application logs.

| Field | Source and units |
|---|---|
| Focus | Public focus handle plus GPUI window-active state |
| Text bytes | Full public `value()` length in UTF-8 bytes |
| Text chars | Rust Unicode scalar-value count from the public full value |
| Selection | Public `selected_range()`, UTF-8 byte offsets |
| Cursor | Public `cursor()` UTF-8 byte offset and `cursor_position()` line/character |
| Composition state | Whether public `EntityInputHandler::marked_text_range` returns `Some` |
| Marked range | Public platform-input range in UTF-16 units |
| Last edit | Public `InputEvent` classification; unavailable fields are stated explicitly |
| Revision counter | Count of public `InputEvent::Change` events plus known programmatic operations |
| Caret bounds | Availability of the public laid-out cursor bounds |

The diagnostic code caches state from GPUI observations rather than mutating
the editor entity from inside the root view's render pass.

## 3. Text Change API

### 3.1 What can be observed

`EditorState` emits the public `InputEvent` enum. At this revision its variants
are only:

- `Change`
- `PressEnter { secondary, shift }`
- `Focus`
- `Blur`

`InputEvent::Change` has no payload. A consumer can react to a change and then
read the complete text through `value()` or `text()`, but it does not receive an
incremental edit.

| Capability | Result |
|---|---|
| Listen for a text change | Yes, through `InputEvent::Change` |
| Read text after a change | Yes, as a complete string or Rope view |
| Receive an incremental edit | No |
| Receive the replacement range | **Unavailable through public API** |
| Receive the replacement text | **Unavailable through public API** |
| Receive replacement length | **Unavailable through public API** |
| Distinguish user edit from every programmatic edit using the event alone | No |

The spike therefore displays the full text byte/character counts but does not
pretend to know an edit range or replacement length for ordinary input.

### 3.2 External updates

The public state API supports:

- `set_value`: replace the entire value while suppressing change events and
  clearing built-in undo history.
- `replace_all`: replace the entire value while preserving built-in undo
  history and emitting the normal change event.
- `insert` and `replace`: programmatic cursor/selection edits.

The spike's `Clear` button uses `set_value("")`, so Clear is an explicit reset
boundary and clears the component's built-in history. Undo/Redo are validated
on ordinary editor changes before Clear; the spike does not imply that Clear is
part of a future unified Umark history.

An automated stress sequence also tried `replace_all("")` immediately after an
IME selected-text commit. The replacement was coalesced with the still-internal
IME undo transaction: Undo restored only the original selected fragment rather
than the whole pre-Clear value. Because there is no public transaction-commit
API, the spike does not use `replace_all` for Clear. This observation is a Step
3B risk, not a workaround claiming that unified Undo is solved.

### 3.3 Selection and cursor

`selected_range()` reads the current selection as UTF-8 byte offsets.
`set_selected_range(range, cx)` is public and can set a cursor or selection;
the implementation clips offsets to valid character boundaries. `cursor()` and
`cursor_position()` are also public.

This is sufficient for a future adapter to inspect and set a selection, but it
does not solve incremental change capture or define how selection should map to
a future unified document model.

### 3.4 Undo and Redo

Public `Undo` and `Redo` GPUI actions are available and work when dispatched to
the editor focus handle. The internal handlers and `UndoManager` are not public
(`pub(super)` / `pub(crate)` in the locked source).

No public API was found to:

- disable only the editor's built-in undo manager;
- replace it with an external history;
- inject or extract undo transactions; or
- take ownership of its transaction boundaries.

The buttons in this spike therefore validate only the component's current
built-in history. They do **not** represent Umark's future unified Undo design.

## 4. IME API and Event Boundary

### 4.1 Marked text and composition state

`EditorState` publicly implements GPUI's `EntityInputHandler`. Calling its
public `marked_text_range(window, cx)` method returns `Some(range)` while the
macOS input method has marked text and `None` otherwise. The range is UTF-16,
matching the platform text-input protocol.

The locked implementation receives marked updates in
`replace_and_mark_text_in_range`, stores a private UTF-8 `ime_marked_range`, and
notifies observers without emitting `InputEvent::Change`. A final
`replace_text_in_range` clears the marked range and emits
`InputEvent::Change`. `unmark_text` can also clear the range without emitting a
change event.

Actual Simplified Pinyin testing observed:

1. Pinyin keystrokes made `marked_text_range` available and the spike displayed
   `Composition state: Active`.
2. Further Pinyin keystrokes and Backspace updated the marked text while the
   public Change counter stayed unchanged.
3. Pressing Space committed the selected candidate, cleared the marked range,
   and emitted one `InputEvent::Change`.
4. Pressing Escape cleared the marked range without a Change event.

### 4.2 Can Umark distinguish update from commit?

The precise answer is: **partially, but not as an explicit event stream**.

- Active marked-text phase: reliably queryable through the public marked range.
- Tested Space/Return-style commit: observable as marked range becoming absent
  together with `InputEvent::Change`.
- Composition update: observable as the full value changing while the marked
  range remains present, but no public incremental update payload exists.
- End without Change: the public API cannot say whether it was cancel, plain
  unmark, or a commit path that produced no separate edit event.
- Explicit start/update/commit/cancel enum: unavailable.

The spike's Input Rule indicator is consequently conservative:

```text
marked range present          -> Blocked during composition
committed Change observed     -> Eligible after committed edit
marked range ended no Change  -> Unavailable through public API
```

It does not infer composition from keyboard characters or timers.

### 4.3 Impact on future Markdown Input Rules

Umark can prevent a rule such as `## ` from firing while marked text is active,
and the tested Pinyin commit path supplies a post-commit Change signal. It
cannot obtain the actual replacement range/text from that signal, and it
cannot classify every no-Change composition ending.

Step 3B must therefore evaluate whether a Source Editor adapter can derive a
safe incremental transaction by diffing snapshots or by using an appropriate
public lower-level API. This spike does not implement either approach and does
not implement any Heading conversion.

## 5. Candidate Window Positioning

The locked editor's `EntityInputHandler::bounds_for_range` implementation is in
`crates/base/src/input/base/state.rs`. The source comment states that it is used
to position IME candidates. It converts the platform UTF-16 range, uses the
last laid-out visible lines, applies the editor bounds and line-number width,
and returns a rectangle extending below the current line. GPUI's macOS
platform layer consumes that handler result for the system candidate panel.

The editor also exposes `range_to_bounds` for a laid-out visible range; the
spike only reports whether a cursor rectangle is available and does not claim
that this is the candidate panel's actual system position.

The automation used for this run captured the Cargo-launched Umark window but
not the separate macOS input-method candidate overlay. Candidate-window
accuracy, including after scroll/move/resize, is therefore **Needs user manual
verification**. It is not marked Passed based solely on source inspection.

## 6. Manual Test Results

These results describe the real native `cargo run` process. A successful app
launch is not counted as an IME pass.

### 6.1 English input

| Check | Status | Evidence / note |
|---|---|---|
| Ordinary English input | Passed | Visible text and byte/character counters updated through real editor events. |
| Multiple lines | Passed | Return created another line and subsequent text was editable. |
| Direction-key movement | Passed | Left/right movement changed the visible caret and public cursor offset. |
| Shift + direction selection | Passed | A visible selection appeared and `selected_range()` changed to a non-empty UTF-8 range. |
| Replace selected text with English input | Needs user manual verification | The automated Unicode text injector did not preserve an existing selection reliably; no result is claimed. |
| Backspace and Delete | Passed | Both changed the real editor content and emitted Change without a crash. |
| Undo and Redo | Passed | Public actions dispatched by the two real buttons removed and restored an edit. |

### 6.2 Simplified Pinyin

| Check | Status | Evidence / note |
|---|---|---|
| Enter `中文输入测试` | Passed | Entered with Simplified Pinyin in the real Editor and visible in the AX text value. |
| Keep Pinyin uncommitted | Passed | Marked range became available and composition displayed Active. |
| Backspace during composition | Passed | Marked text shortened/updated while composition remained Active and no Change was emitted. |
| Switch candidate word | Needs user manual verification | Candidate overlay was not capturable by this automation. |
| Commit with Space or Return | Passed | Space committed Chinese text, cleared the marked range, and emitted Change. |
| Enter multiple Chinese phrases | Passed | Multiple marked/commit cycles completed without panic. |
| Enter `Umark 是一个 Markdown 编辑器` | Passed | The mixed string was visible after real Latin insertion plus Pinyin commits. |
| Replace an existing selection using Chinese IME | Passed | Selected `English`, composed `xian'zai`, and committed `现在`; the selection was replaced and one Change was emitted. |
| Click elsewhere during composition | Needs user manual verification | Requires observing the system IME behavior interactively. |
| Blur window during composition and return | Needs user manual verification | Window Blur was observed independently, but not a complete active-composition round trip. |
| Move/resize window, then enter Chinese | Needs user manual verification | System candidate overlay position must be inspected by a person. |
| Candidate window follows the caret | Needs user manual verification | System overlay was outside the captured application window. |

### 6.3 Scrolled candidate window

| Check | Status |
|---|---|
| Fill enough lines to scroll | Needs user manual verification |
| Scroll and place caret near viewport bottom | Needs user manual verification |
| Enter Chinese at the scrolled caret | Needs user manual verification |
| Candidate follows visible caret rather than document/window origin | Needs user manual verification |

### 6.4 Emoji

| Check | Status | Evidence / note |
|---|---|---|
| Insert `😀`, `👨‍👩‍👧‍👦`, and `🇨🇳` as Unicode text | Passed | All three appeared in the real editor and the app remained responsive. |
| Insert through the macOS Emoji panel | Needs user manual verification | Automation injected Unicode directly; it did not open the system panel. |
| Left/right cursor movement around inserted emoji | Passed | Cursor movement completed without panic or invalid text. |
| Backspace keeps valid UTF-8 | Passed | Text remained readable and the app did not crash. One Backspace over `🇨🇳` removed one regional-indicator scalar and left the other; grapheme-cluster deletion needs future evaluation. |

### 6.5 User manual procedure still required

Run:

```bash
cargo run -p umark-app --locked
```

Then use macOS Simplified Pinyin and complete every row above marked **Needs
user manual verification**, especially candidate switching, candidate placement
at the caret, active-composition focus changes, and the scrolled-caret case.
Record screen-relative placement after moving and resizing the window. Also
open the macOS Emoji panel and repeat the three requested emoji insertions.

## 7. Initial Conclusion

**B. IME is usable, but the public API lacks some required state; the next step
must evaluate lower-level public capabilities.**

Evidence:

- Real Simplified Pinyin marked text, updates, Backspace, commit, and cancel all
  ran without panic in the locked multiline Editor.
- Active marked state and its UTF-16 range are publicly queryable.
- The tested commit path is distinguishable from marked updates by the public
  Change signal plus the cleared marked range.
- The public Change event does not include replacement range or text.
- No explicit public composition start/update/commit/cancel event exists, and a
  no-Change composition end cannot be classified reliably.
- Selection can be read and set publicly, but built-in undo cannot be disabled,
  replaced, or taken over through a public API.
- Candidate placement has a concrete upstream implementation, but its actual
  system-window accuracy still needs human visual confirmation.

This conclusion permits only a future Step 3B adapter/capability investigation;
it is not approval to implement a formal source editor or Markdown input rules.

## 8. Known Limitations

- macOS Apple Silicon is the only tested platform and target.
- Candidate-window visual accuracy is not yet manually verified.
- The public event API exposes full-state observation, not incremental edits.
- Composition end without Change remains ambiguous.
- Built-in undo is suitable only for this spike and cannot currently be taken
  over through a public API.
- An undo-preserving `replace_all` issued immediately after the tested IME
  selected-text commit coalesced with the internal composition transaction;
  the public API exposes no explicit boundary to prevent this. Spike Clear
  therefore uses the documented history-resetting `set_value` behavior.
- Emoji Backspace is scalar-oriented for the tested flag sequence rather than
  deleting the whole flag grapheme in one operation.
- The transitive `block v0.1.6` future-incompatibility notice remains recorded
  and unchanged; no GPUI dependency was moved to address it.
- Closing the IME-tested window produced the macOS input-method stderr line
  `error messaging the mach port for IMKCFRunLoopWakeUpReliable` during process
  teardown. The window closed and `cargo run` still returned exit code 0 with
  no panic; this shutdown diagnostic remains observable for future retesting.
