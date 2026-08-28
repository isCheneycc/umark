# Step 16C-V1D Handoff — Focused Block Viewport Preservation

## Commit

- Baseline: `fa5c379663bce94d29459538cf4edf36d982bb6a`
  (`fix(rich-editor): reflow focused source blocks`).
- Resolve the V1D commit after completion with:

  ```bash
  git log -1 --format=%H \
    --grep='^fix(rich-editor): preserve viewport on focused block activation$'
  ```

This step is one independent commit. It does not rewrite V1C or release
history.

## Root cause

Focused activation preserved `scroll_y` through local measurement invalidation,
then emitted `RequestRevealSelection`. The Shell handled that generic event by
calling `reveal_source_span`, whose intentional navigation behavior sets
`scroll_y` to the owning block's top. A visible pointer click was therefore
mistaken for Outline-style navigation.

## Result

`RichRevealPolicy` now separates:

```text
PreserveViewport = pointer and focused-presentation switches
EnsureVisible    = keyboard, committed input, Undo/Redo, and IME
AlignTop         = Outline and explicit source-span navigation
```

Pointer activation captures a canonical source anchor and viewport-relative
y before projection mutation. V1C still performs at most two shape passes.
Only after final measurements does V1D consume the pending anchor, calculate
one bounded scroll correction, clamp it, and re-align the already-shaped
layouts. It cannot create a third-pass or notify loop.

`minimal_scroll_delta` returns zero inside the safe viewport and otherwise
returns only the missing top/bottom distance. Invalid or non-finite geometry is
an explicit error. Outline uses `align_source_span_to_top`; ordinary Selection
does not invoke that API.

## Automated evidence

```text
anchor y before focus = 312 px
scroll before focus   = 192 px
anchor y after focus  = 312 px
scroll after focus    = 192 px
revision delta        = 0
Undo delta            = 0
50 switches           = per-action error <= 1 px; no accumulated correction error
mounted overlap       = false
shape passes          = at most 2
```

Preview and Outline data still update through the existing committed parse
debounce. IME cancel creates no scroll request; commit and other input request
minimal caret visibility, and candidate bounds use the corrected final layout.
The 10 MiB mounted-block budget and giant-block Split fallback are unchanged.

Verification completed with:

```text
umark-rich-editor = 267 passed
umark-ui          = 235 passed, 11 ignored
umark-app check   = passed
Rich dev/release clippy with -D warnings = passed
cargo fmt --check = passed
git diff --check  = passed
```

## Local candidate

Use only:

```text
target/manual-candidate/editor-scroll-fix/Umark.app
```

The completion report records the final commit, Build, executable SHA-256, and
Mach-O UUID. These paths remain untouched:

```text
target/distribution/Umark.app
target/manual-candidate/editor-mode-fix/Umark.app
target/manual-candidate/editor-reflow-fix/Umark.app
```

## Manual status

The 12 focused viewport checks in `docs/STEP_16_MANUAL_QA.md` are **Pending**
until the user validates the exact candidate. Automated tests do not promote
manual status.

## Stop boundary

No Hosted RC3, Step 16D, Tag, GitHub Release, theme change, Quick Look CSS
change, notarization, DMG publication, or public release action is part of this
handoff.
