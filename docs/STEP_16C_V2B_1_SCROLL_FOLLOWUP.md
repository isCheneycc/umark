# Step 16C-V2B-1 Pointer Viewport Follow-up

## User-observed failure

The Build 72 candidate visibly repositioned the document after the user moved
the caret from a paragraph into an already-visible fenced-code line. The
window and sidebar geometry stayed fixed while an earlier heading became
visible at the top, proving that the document viewport changed. Build 72 is
retained for provenance but is not eligible for sign-off.

## Root cause

The pointer activation path reused `PreserveViewport`. After Focused Syntax
revealed code fences and applied the shared code-block padding, final reflow
moved the caret. `PreserveViewport` then forced that caret back to its exact
pre-activation window Y by changing vertical scroll. The correction worked as
implemented, but its product intent was wrong for a normal visible click.

The path was not a wheel event, an Outline reveal, or a scrollbar defect. It
was an explicit source-anchored correction requested by pointer activation.

## Resolution

- Visible pointer activation now requests `EnsureVisible` with the existing
  16 px safe margin.
- A caret that remains visible produces exactly zero scroll delta.
- A caret that genuinely leaves the safe area receives only the minimum
  correction.
- Programmatic focused activation retains `PreserveViewport`.
- Outline and other explicit navigation retain `AlignTop`.
- A new activation replaces any pending viewport request left while restoring
  the former Focused Syntax unit.
- `RichViewportRevealDiagnostic` records policy, anchor, current/requested
  scroll, delta, maximum, and changed state without retaining text.

## Automated evidence

The real GPUI pointer regression test scrolls a multi-block document, clicks a
mounted fenced-code text line, completes the Focused Syntax reflow, and proves:

```text
scroll before == scroll after
policy = EnsureVisible
delta = 0
changed = false
focused unit = FencedCode
```

The complete `umark-rich-editor` suite passes with 295 tests. Warning-denied
Clippy for all Rich Editor targets passes. Existing programmatic anchor
preservation, 50-switch drift, explicit navigation, keyboard, IME, selection,
code geometry, horizontal scrolling, and vertical gesture tests remain green.

## Successor candidate

Use only this non-overwriting successor:

```text
target/manual-candidate/editor-interaction-code-style-scroll-fix/Umark.app
```

- Source commit: `bf14324fe3bf794520bd2544a0e13f9dac0a4d7d`
- App version/build: `0.1.0 (74)`
- Executable SHA-256:
  `3849ea288046d8285ff6855e910f190257b02dddfce148722e414d40a4084ab7`
- Mach-O UUID: `5B5D667C-5934-376B-9DE7-10CEB57D0C38` (`arm64`)
- Minimum macOS: 14.0
- Signature: ad-hoc; deep strict verification passed

The App was built from the detached exact source commit. Build 72,
`target/distribution/Umark.app`, and every older manual candidate remain
untouched.

The 16-item combined matrix and the reported paragraph-to-code viewport
sequence remain Pending user verification. No automated test promotes manual
status.

No RC3, Tag, Release, Step 16D, Quick Look CSS change, Markdown semantic
change, performance rebaseline, second buffer, or Rich-to-Source dependency is
part of this follow-up.
