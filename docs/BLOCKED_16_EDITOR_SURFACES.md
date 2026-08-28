# Step 16 Editor Surface Blocker

## Status

Resolved in the local Step 16C-V1A implementation; manual candidate validation
remains required before either failed item in `STEP_16_MANUAL_QA.md` can change
state.

## Baseline

- Commit: `95655e4ad369a9b0a90a7f7bb353c16c9ed989e5`
- Commit subject: `feat(ui): redesign native editor shell`
- App under test: `target/distribution/Umark.app`
- Manual observation: Preview rendered normally; Edit was blank; Split showed
  the Source toolbar and Preview, but the Source Editor body was blank.

The existing local screenshots preserve the reported failure shape:

- `target/ui-qa/mode-edit.png`
- `target/ui-qa/mode-split.png`

These screenshots predate the final title-bar styling in the baseline commit;
they are evidence of the editor-surface failure only, not pixel evidence for
the final title bar. The baseline failure itself was reconfirmed by the manual
report that opened this blocker.

## Safe diagnostics

The diagnostic path records geometry, entity identity, byte count, and
revisions only. It never logs Markdown text.

The actual GPUI test viewport was 1920 × 1080 logical pixels.

### Source before

```text
DocumentSourceSurface root = 1920 × 1080
toolbar content bounds = 1920 × 39 (40 px fixed toolbar including border)
editor lane = 1920 × 1040
source-editor-container = 1920 × 0
SourceEditor custom viewport = 1920 × 0
DocumentBuffer len_bytes = 17
Document Revision = 0
SourceEditor Entity = present and unchanged
classification = L2 — Editor custom Element bounds were zero
```

The outer lane had the correct remaining height, while the container relied on
`flex_1` inside a non-flex menu-adapter parent. The custom element therefore
received zero height.

### Source after

```text
DocumentSourceSurface root = 1920 × 1080
toolbar content bounds = 1920 × 39 (40 px fixed toolbar including border)
editor lane = 1920 × 1040
source-editor-container = 1920 × 1040
SourceEditor custom viewport = 1920 × 1040
```

The root now has both zero minimum dimensions, the body owns the remaining
height through `flex_1`, and the menu-adapter child has an explicit 100% × 100%
contract.

### Rich before

The product shell installed the accepted parse before this measurement.

```text
rich menu adapter = 1683 × 1038
rich viewport wrapper = 1683 × 1038
RichEditor custom viewport = 1683 × 0
DocumentBuffer len_bytes = 32
Document Revision = 0
accepted ParsedDocument Revision = 0
projection.is_some() = true
RichEditor Entity = 22v1
mounted block count = 1
classification = L2 — Editor custom Element bounds were zero
```

The parse, projection, and entity were present. The Rich Editor render root did
not claim its parent's height, so its 100%-height custom element resolved to
zero even though both shell wrappers were non-zero.

### Rich after

```text
rich menu adapter = 1683 × 1038
rich viewport wrapper = 1683 × 1038
RichEditor custom viewport = 1683 × 1038
Document Revision = 0
accepted ParsedDocument Revision = 0
projection.is_some() = true
mounted block count = 3
RichEditor Entity = 22v1 (unchanged)
```

The formal Rich Editor now declares its reusable fill contract explicitly:
100% width and height, zero minimum dimensions, and clipped overflow. No new
Rich Editor, Source Editor, Preview, or DocumentBuffer is created.

## Split after

At a 70% Source ratio:

```text
Source surface = 1177.5 × 1038
Source editor lane = 1177.5 × 998
SourceEditor viewport = 1177.5 × 998
Preview viewport = 408.5 × 1038
```

Changing the ratio to 30% retained non-zero Source and Preview viewports and
preserved the exact DocumentBuffer, SourceEditor, RichEditor, and Preview
entity identities. A Source transaction advanced the document by one
revision; the existing committed parse debounce updated Preview and Outline;
Undo removed the new heading and reconciled Preview again.

## Resolution

- Source: replace the full-height sibling body with a remaining-height flex
  lane, then give the Source Editor container an explicit fill contract.
- Rich: keep the shell wrapper and give the reusable Rich Editor render root an
  explicit fill contract.
- Keep low-cost bounds accessors and layout tests. No high-frequency logging
  remains.
- Preview remains the existing NativePreview entity and data flow.

Manual QA items 74 and 76 remain `Failed` until the named local candidate is
opened and both behaviors are rechecked by a person.
