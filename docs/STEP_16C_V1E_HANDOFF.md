# Step 16C-V1E Handoff — Focused Syntax Reveal

## Commit

- Baseline: `39f67d4f327aaf301bf365c7d1a40eed5f76a7c1`
  (`fix(rich-editor): preserve viewport on focused block activation`).
- Resolve the V1E commit after completion with:

  ```bash
  git log -1 --format=%H \
    --grep='^feat(rich-editor): reveal Markdown syntax without losing rich styling$'
  ```

This step is one independent commit and does not rewrite V1D or release
history.

## Root cause

The previous focused path replaced a complete top-level block with one raw
identity source projection, source-only styles, and no semantic regions.
Correct Markdown bytes therefore came at the cost of heading metrics, inline
styles, list-item granularity, and block chrome.

## Result

Edit mode now uses `FocusedSyntaxReveal`. A pure parser/projection resolver
chooses the deepest safe Paragraph, Heading, ListItem, QuoteParagraph, or
FencedCode. A local, text-free projection patch exposes exact hidden and atomic
source spelling, marks only syntax segments with `SyntaxMarker`, and retains
the original Rich style and semantic projections.

One list item or quote paragraph activates independently. Only the active task
checkbox is suppressed. Fenced Code retains its block presentation and omits
the language badge while the exact info string is visible. Heading and inline
content keep their existing Rich font roles and styles.

Tables, raw HTML, front matter, Mermaid, PlantUML, unsafe structures, and giant
blocks continue to request Split. `DocumentBuffer` remains the sole text
authority; no SourceEditor dependency, second buffer, AST serialization,
synchronous Comrak parse, whole-document diff, or Markdown block copy exists.

## State, input, and geometry

At most one `FocusedSyntaxRegion` exists. Activation, Escape, and switching
units create no revision or Undo entry. Edits use the existing exact visual
mapping, one `EditTransaction`, unified Undo, and committed parse debounce.
Stale parses are rejected and accepted parses re-resolve the source anchor.

V1C's at-most-two-pass reflow and V1D's `PreserveViewport`, `EnsureVisible`, and
`AlignTop` policies are unchanged. A real marker-induced soft wrap may change
height; activation cannot exchange heading/code metrics for paragraph/source
metrics or reset all block measurements.

## Automated evidence

```text
umark-rich-editor = 276 passed, 0 failed
umark-ui test compilation = passed
product Rich/Preview/Outline integration = 1 passed, 0 failed
umark-rich-editor Clippy -D warnings = passed
format check = passed
internal dependency graph = passed
git diff check = passed
```

Coverage includes heading/inline style retention, exact markers,
list/task/quote unit isolation, fenced-code chrome, no duplicate language
badge, edit/Undo, IME, stale parse, Split requests, viewport retention,
giant-block bounds, and 50 switches without projection/history drift.

The combined `umark-ui` warning-denied Clippy run reaches an unrelated baseline
warning in `title_bar.rs`: `render_workspace_title_bar` has ten parameters. V1E
does not alter that API or suppress the lint. UI test compilation and the
product integration test pass; this handoff does not claim a clean UI Clippy
gate.

## Local candidate

Use only:

```text
target/manual-candidate/editor-syntax-reveal/Umark.app
```

The completion report records Build, executable SHA-256, and Mach-O UUID. The
candidate is tied to this handoff's commit using the commit lookup above. These
paths remain untouched:

```text
target/distribution/Umark.app
target/manual-candidate/editor-mode-fix/Umark.app
target/manual-candidate/editor-reflow-fix/Umark.app
target/manual-candidate/editor-scroll-fix/Umark.app
```

## Manual status

`Focused Syntax Reveal` is **Pending user manual verification**. The exact 18
checks are in `docs/STEP_16_MANUAL_QA.md`; automated tests do not promote their
status.

## Stop boundary

No Hosted RC3, Step 16D, Tag, GitHub Release, global theme change, Quick Look
CSS change, notarization, DMG publication, or public release action is part of
this handoff.
