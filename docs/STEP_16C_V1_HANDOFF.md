# Step 16C-V1 Handoff — Editor Surfaces and Focused Block Source

## Commits

- Baseline: `95655e4ad369a9b0a90a7f7bb353c16c9ed989e5`
  (`feat(ui): redesign native editor shell`).
- Step 16C-V1A: `026bec5e7f491b25204e57aca70d3d3cae0c29fa`
  (`fix(ui): restore edit and split editor surfaces`).
- Resolve Step 16C-V1B after the final commit with:

  ```bash
  git log -1 --format=%H \
    --grep='^feat(rich-editor): reveal Markdown source for focused block$'
  ```

The two fixes remain independent commits. No earlier release commit was
rewritten.

## V1A root cause and measured bounds

Both blank surfaces were layout failures, not missing entities, missing
documents, failed parses, or invisible paint colors. The complete evidence is
in `BLOCKED_16_EDITOR_SURFACES.md`.

Source before/after:

```text
outer editor lane       1920 × 1040 → 1920 × 1040
editor container        1920 × 0    → 1920 × 1040
Source custom viewport  1920 × 0    → 1920 × 1040
classification          L2
```

Rich before/after in the product shell:

```text
menu adapter             1683 × 1038 → 1683 × 1038
viewport wrapper         1683 × 1038 → 1683 × 1038
Rich custom viewport     1683 × 0    → 1683 × 1038
projection               present     → present
mounted blocks           1           → 3
classification           L2
```

The Source body now owns remaining height and its non-flex adapter child has an
explicit fill contract. The reusable Rich Editor root now fills and clips its
parent. Existing DocumentBuffer, SourceEditor, RichEditor, and Preview entity
identities remain unchanged.

At a 70% Split ratio the measured Source viewport was 1177.5 × 998 and Preview
was 408.5 × 1038. Resizing to 30% kept both non-zero. Source input advanced the
document once; the existing 60 ms committed parse path updated Preview and
Outline; Undo restored both.

## V1B result

- Unfocused blocks remain parser-backed Rich presentation.
- Clicking one supported block exposes its exact Markdown source through the
  existing Rich Editor input handler.
- Heading, bold/link, list, quote, and ordinary fence markers are preserved.
- Only one `FocusedSourceBlock` exists; activation/switch/Escape do not mutate
  the document or history.
- Input, clipboard, selection replacement, newline, Undo/Redo, and IME use the
  shared `DocumentBuffer` and exact source ranges.
- IME marked updates remain transient; commit creates one history unit; cancel
  creates none; candidate bounds use exact focused-source geometry.
- Accepted parses relocate focus by source anchor. Stale revisions are rejected
  and an accepted unsupported replacement safely clears focused state.
- Table, raw HTML, front matter, Mermaid, PlantUML, ambiguous/read-only/raw
  fallback, and giant blocks retain Split fallback.
- No SourceEditor is created per block, no duplicate block/document string is
  retained, and `umark-rich-editor` does not depend on `umark-source-editor`.

The integrated product-shell check proves focused Rich input also updates the
existing Preview and Outline after the normal debounce and Undo restores them.

## V1C geometry successor

The V1A/V1B candidate is superseded for the two manual failures by Step
16C-V1C. Resolve its independent commits with:

```bash
git log -1 --format=%H \
  --grep='^fix(source-editor): constrain source viewport geometry$'
git log -1 --format=%H \
  --grep='^fix(rich-editor): reflow focused source blocks$'
```

V1C gives Source one gutter/text geometry and independent content masks, then
replaces focused-block full height resets with local invalidation and bounded
same-frame reflow. Use only the successor candidate:

```text
target/manual-candidate/editor-reflow-fix/Umark.app
```

The earlier `target/manual-candidate/editor-mode-fix/Umark.app` remains intact
for provenance and must not be used for V1C sign-off. Detailed evidence and
the focused 15-item manual scope are in `STEP_16C_V1C_HANDOFF.md`.

## Automated verification

- V1A targeted Source Editor: 156 passed, 2 ignored.
- V1A targeted Rich Editor: 250 passed.
- V1A Preview: 39 passed.
- V1A UI: 235 passed, 11 ignored.
- V1B focused-source tests: passed.
- V1B product-shell Preview/Outline integration: passed.
- Exact 10 MiB Rich projection and bounded visible-block planning: passed.
- Final crate/workspace results are recorded in the completion report.

Strict V1A UI clippy also exposed one pre-existing, unrelated baseline warning:
`render_workspace_title_bar` has ten arguments. V1A did not hide or suppress
that warning.

## Local manual candidate

Only use this exact path:

```text
target/manual-candidate/editor-mode-fix/Umark.app
```

Do not use `target/distribution/Umark.app`. The candidate was rebuilt from the
final V1B commit resolved by the command in the Commits section:

```text
commit = final feat(rich-editor) commit returned by the query above
App Build = 64
executable SHA-256 = c01687711275eeb562077d498de48eb2424cfa22fa8141cf0ca77cc8caa13dad
Mach-O UUID = 4B5D02BA-7C8C-3A7B-8F7D-381A4EB63F9F (arm64)
minimum macOS = 14.0
signature = ad-hoc; codesign --verify --deep --strict passed
```

Manual status is **Pending**. Check only:

1. Split Source is immediately visible.
2. Split Source is editable.
3. Source changes update Preview.
4. Undo restores Preview.
5. Edit initially shows Rich content.
6. Clicking a heading shows its exact `##` source.
7. Clicking a formatted paragraph shows its Markdown markers.
8. Clicking another block restores the previous Rich presentation.

The failed manual-QA entries remain Failed until a person validates this exact
candidate. No broad visual polishing or full 150-item QA was resumed.

## Stop boundary

No Hosted RC3, Step 16D, Tag, GitHub Release, notarization, DMG publication, or
public release action was performed.
