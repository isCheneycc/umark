# Step 6A Handoff: Semantic Theme System

## Status

Step 6A is complete. The release-sensitive quality gate passed on 2026-08-21
before the independent Step 6A commit was created.

- Baseline SHA: `133cfdae44b8d3cc1d420b807667da2cb0bd3fdd`.
- Baseline subject: `feat(markdown): add revision-aware parse service`.
- Completion subject:
  `feat(theme): add Umark semantic theme system`.
- After the commit exists, resolve its completion SHA from a checkout
  containing this document with:

  ```bash
  git log -1 --format=%H -- docs/STEP_6A_HANDOFF.md
  ```

A commit cannot embed its own final ID. The path-based lookup above is the
normative completion-SHA mechanism.

## What was built

`crates/umark-theme` now implements the full semantic theme contract with zero
third-party dependencies and `#![forbid(unsafe_code)]`:

- `color::Color`: eight-bit sRGB RGBA with `rgb`, `rgba`, `from_rgb_hex`,
  `from_rgba_hex`, `with_alpha`, `is_opaque`, `to_css_hex`,
  `relative_luminance`, and symmetric WCAG `contrast_ratio`. No GPUI color
  type appears anywhere in the crate.
- `ThemeId` (`Arc<str>` value identity, static or owned), `ThemeAppearance`,
  and `UmarkTheme { id, name, appearance, chrome, editor, markdown, syntax,
  quicklook, typography }`; the whole value is `Clone + Send + Sync`.
- Token groups: `ChromeTheme` (21 tokens), `EditorTheme` (17),
  `MarkdownTheme` (22), `SyntaxTheme` (20), `QuickLookTheme` (15). Each group
  exposes a `TOKEN_NAMES` array used by tests.
- Typography: `FontRole`, `TextWeight`, `TextMetrics`,
  `MarkdownTypography` (paragraph/H1–H6/inline code/code block/table/quote +
  spacing), `EditorTypography` (text, line number, tab width),
  `ChromeTypography` (title bar, sidebar, status bar, control, caption), and
  `UmarkTypography`.
- Built-ins: `umark.light` (restrained monochrome light, `#007AFF` accent,
  alpha-derived interaction states) and `catppuccin.macchiato` (canonical
  palette; blue accent, sapphire links, blue-alpha selection, palette syntax
  classes, neutrals for ordinary chrome). Registry: `umark_light()`,
  `catppuccin_macchiato()`, `builtin_theme(&ThemeId)`, `builtin_themes()` —
  all construct fresh values; no mutable global state, no runtime file
  loading.
- `UmarkTheme::validate()`: non-empty id/name; essential tokens opaque;
  typography finite/minima/line-height ≥ font size/non-increasing H1–H6;
  `tab_width` in `1..=16`; WCAG ≥ 4.5 body contrast on editor and chrome
  backgrounds (light and dark alike). Errors are typed via
  `ThemeValidationError`.

No CSS generation exists in this crate; the Quick Look token set is data only,
and conversion to GPUI types is deferred to the Step 6B Source Editor adapter.

## Verification record

Every command ran with the pinned toolchain (`rustup run 1.97.1`) and the
release-sensitive environment (`MACOSX_DEPLOYMENT_TARGET=14.0`,
`SDKROOT=$(xcrun --sdk macosx --show-sdk-path)`). All exit codes were 0.

- `rustc 1.97.1 (8bab26f4f 2026-07-14)` / `cargo 1.97.1` confirmed.
- `./scripts/check-gpui-revision.sh`: locked revisions unchanged
  (gpui-component/base `5e5a1a30…`, Zed GPUI `e0931d5a…`).
- `./scripts/check-crate-dependency-graph.sh`: exact internal graph passed;
  no new crate or edge.
- `cargo metadata --format-version 1 --locked`: passed.
- `cargo check --workspace --locked`: passed.
- `cargo fmt --all --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed.
- `cargo test -p umark-theme --locked`: **32 passed, 0 failed** plus **1
  doc-test**.
- `cargo test --workspace --locked`: **254 passed, 0 failed**
  (96 document, 17 FFI, 52 Markdown, 13 render-model, 43 source-editor,
  32 theme unit tests, 1 theme doc-test counted in the doc-test binary).
- `RUSTDOCFLAGS="-D warnings" cargo doc -p umark-theme --no-deps --locked`:
  passed.
- `cargo tree -p umark-theme --locked`: root only — zero dependencies, std
  library exclusively.
- `./scripts/test-ffi-spike.sh`: exactly `F1`; Rust static library arm64;
  Swift Probe arm64, platform macOS, `minos 14.0`.
- `git diff --check`: clean.

## Test coverage map

Required scenario → test:

- Color hex → `css_hex_round_trips_opaque_and_translucent_values`,
  `hex_constructors_match_channel_spelling`.
- Alpha → `rgba_preserves_explicit_alpha`.
- Luminance → `white_and_black_anchor_the_luminance_scale`,
  `mid_gray_luminance_stays_between_the_extremes`.
- Contrast → `contrast_ratio_is_symmetric_and_bounded`,
  `body_text_against_white_exceeds_wcag_aa`.
- Light/Macchiato validation → `umark_light_validates`,
  `catppuccin_macchiato_validates`.
- Built-in ID lookup → `builtin_id_lookup_resolves_both_themes_...`.
- ID uniqueness → `builtin_theme_ids_are_unique`.
- Heading scale → `heading_scale_is_monotonic_in_both_builtins`,
  `increasing_heading_scale_fails_validation`.
- Syntax/Quick Look tokens present and opaque →
  `syntax_tokens_are_present_and_opaque`,
  `quicklook_tokens_are_present_and_opaque`.
- `Send + Sync` → compile-time assertions plus a real thread move.
- Clone independence → `clone_does_not_share_mutable_state`,
  `builtin_themes_are_freshly_constructed_values`.
- Failure modes → empty id, transparent essential color, zero/oversized tab
  width, insufficient contrast, non-finite metric, negative spacing,
  line height below font size, font size below minimum.

## Files

Added: `crates/umark-theme/src/{lib,color,error,chrome,editor,markdown,syntax,
quicklook,typography,umark_light,catppuccin_macchiato,tests}.rs`;
`docs/THEME_SYSTEM.md`; `docs/adr/013-semantic-theme-system.md`; this handoff.
Removed: the empty `crates/umark-theme/src/tokens.rs` placeholder.
Updated: `docs/IMPLEMENTATION_STATUS.md`.

The protected untracked `Umark v0.1 剩余开发总执行计划.md` was not staged,
modified, moved, or committed.

## Known limitations and next step

- No runtime theme files, no user theme authoring, no CSS export, no
  system-appearance observation, and no Settings UI; these belong to later
  steps.
- Only two built-in themes exist by design for v0.1.
- The next step is **Step 6B: Document-backed formal Source Editor Core**,
  which consumes this crate through
  `umark-source-editor/src/theme.rs` (`Color → gpui::Hsla/Rgba`,
  `TextWeight → gpui::FontWeight`, `FontRole → GPUI font family`).
