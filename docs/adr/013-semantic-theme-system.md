# ADR 013: Renderer-neutral Semantic Theme System

## Status

Accepted on 2026-08-21 by Step 6A. The verification record is
`docs/STEP_6A_HANDOFF.md`; resolve the completion commit with
`git log -1 --format=%H -- docs/STEP_6A_HANDOFF.md`.

## Context

Umark will render the same document in several places: the Source Editor, a
future Rich Editor, a Preview, UI chrome, and a Quick Look HTML adapter. Each
of these needs colors and typography that stay consistent across light and
dark appearances, but none of them should own a private palette: duplicated
values drift, dark-mode support becomes per-surface work, and renderer types
(`gpui::Hsla`, CSS strings) would leak into shared code.

The workspace already pins GPUI and Comrak and keeps internal crates in an
exact dependency graph. A theme crate must therefore be usable by every
consumer without pulling any of those dependencies in.

## Options considered

1. **Theme tokens inside `umark-ui` / each consumer.** Rejected: every surface
   would need its own copy or a dependency on UI code; Quick Look (HTML) and
   Preview could not share it cleanly.
2. **GPUI-native theme crate.** Rejected: Quick Look generates CSS, not GPUI
   styles; tests would need a GPU/App context; the crate graph would gain a
   GPUI edge below `umark-theme`.
3. **Renderer-neutral semantic token crate with per-renderer adapters.**
   Accepted.

## Decision

`umark-theme` owns semantic tokens only:

- `Color` is plain eight-bit sRGB RGBA with WCAG luminance/contrast math.
- `UmarkTheme` groups `ChromeTheme`, `EditorTheme`, `MarkdownTheme`,
  `SyntaxTheme`, `QuickLookTheme`, and `UmarkTypography` behind a `ThemeId`
  and `ThemeAppearance`.
- Typography uses font *roles* (`SystemUi`, `SystemMonospace`, `Named`) and a
  closed weight set; renderers resolve roles themselves.
- Built-ins (`umark.light`, `catppuccin.macchiato`) are constructed on demand;
  there is no mutable global state and no runtime file loading.
- `UmarkTheme::validate()` enforces opacity of essential tokens, typography
  legality (finite metrics, minimum sizes, line height ≥ font size,
  non-increasing H1–H6 scale, legal tab width), and WCAG ≥ 4.5 body contrast
  for both appearances.

The crate has zero third-party dependencies, `#![forbid(unsafe_code)]`, and no
panicking production paths. Conversion to renderer types happens exclusively
in adapters at consumer boundaries (`umark-source-editor/src/theme.rs` first,
Preview/UI/Quick Look later). Tree-sitter capture names never become public
token names; syntax tokens are semantic classes.

System/Light/Dark appearance *selection* is deliberately out of scope here; it
belongs to the future Settings/App layer, which will pick one of the built-in
or runtime themes.

## Consequences

- Every consumer can adopt themes without new dependencies; the internal
  crate graph is unchanged.
- Dark mode and future themes are data problems, not per-surface rewrites.
- Adapters must repeat small conversion code per renderer; this is accepted
  because the alternative couples shared code to one renderer.
- Contrast guarantees are checked at theme construction/validation time, not
  per frame; adapters may still derive translucent interaction states from
  validated opaque cores.
- Runtime-loaded themes (files) remain possible through the same public
  structs but are intentionally not implemented in Step 6A.

## Verification

`docs/STEP_6A_HANDOFF.md` records the full gate: 32 unit tests + 1 doc-test,
workspace clippy `-D warnings`, rustdoc `-D warnings`, `cargo tree -p
umark-theme --locked` showing only the standard library, unchanged GPUI pins,
the unchanged 15-package internal graph, and FFI F1 with arm64/macOS 14.0.
