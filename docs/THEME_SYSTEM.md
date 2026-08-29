# Umark Semantic Theme System

## Status

Introduced by Step 6A. This document is the contract for `umark-theme`; the
completion record is `docs/STEP_6A_HANDOFF.md`.

## Purpose

`umark-theme` is the single source of truth for Umark colors and typography.
Every renderer — Source Editor, Rich Editor, Preview, UI chrome, and the
Quick Look CSS adapter — consumes the same renderer-neutral values instead of
defining private palettes.

## Crate boundary

- `#![forbid(unsafe_code)]`.
- **Zero third-party dependencies**; the dependency tree is exactly
  `umark-theme` plus the standard library.
- No GPUI, gpui-component, AppKit, Swift, Comrak, Ropey, filesystem access, or
  internal Umark crate dependency.
- No `unwrap`, `expect`, `todo!`, `unimplemented!`, or `panic!` in production
  paths (enforced by workspace lints for unwrap/expect and by construction for
  the rest).
- Every public type carries Rustdoc; `cargo doc` runs with `-D warnings`.

Renderer conversion happens only in adapters:

| Consumer | Adapter location |
|---|---|
| Source Editor | `umark-source-editor/src/theme.rs` (Step 6B) |
| Preview | future `umark-preview` |
| UI chrome | future `umark-ui` |
| Quick Look CSS | future `umark-render-html` |

## Color

`umark_theme::Color` is an eight-bit-per-channel sRGB RGBA value with straight
alpha. It provides `rgb`, `rgba`, `from_rgb_hex`, `from_rgba_hex`,
`with_alpha`, `is_opaque`, `to_css_hex`, `relative_luminance` (WCAG 2.x sRGB
luminance), and `contrast_ratio` (symmetric WCAG contrast ratio). No GPUI
`Hsla`/`Rgba` value appears in this crate; adapters convert at their boundary.

## Theme identity and shape

- `ThemeId` wraps a shared `Arc<str>`; built-in ids are static
  (`umark.light`, `catppuccin.macchiato`), runtime themes may be owned.
  Equality and hashing compare by string value.
- `ThemeAppearance` is `Light` or `Dark`. System/light/dark *selection* is a
  future Settings/App concern; this crate never queries the OS.
- `UmarkTheme` bundles `id`, `name`, `appearance`, `chrome`, `editor`,
  `markdown`, `syntax`, `quicklook`, and `typography`. It is
  `Clone + Send + Sync`, contains no GPUI type, and holds no workspace state.

## Token groups

| Group | Count | Notes |
|---|---|---|
| `ChromeTheme` | 21 | window/titlebar/sidebar/content backgrounds, surfaces, borders, text hierarchy, accent + hover/pressed, selection, hover, destructive/warning/success, shadow |
| `EditorTheme` | 17 | background/foreground, caret, active/inactive selection, current line, gutter, line numbers, whitespace, indent guides, find matches, composition/diagnostic underlines |
| `MarkdownTheme` | 23 | body/headings, links, borderless quote text/bar/background, inline + fenced code, tables, tasks, thematic break, raw regions, image placeholder |
| `SyntaxTheme` | 20 | semantic source classes (comment, keyword, string, heading marker, ...), never Tree-sitter capture names |
| `QuickLookTheme` | 15 | narrow static-preview set; no CSS is generated in this crate |

## Typography

`FontRole` (`SystemUi`, `SystemMonospace`, `Named`) is resolved by each
renderer. `TextMetrics` carries `font`, `size_points`, `line_height`, and
`TextWeight` (`Regular`/`Medium`/`Semibold`/`Bold`). Groups:
`ChromeTypography` (title bar, sidebar, status bar, control, caption),
`EditorTypography` (text, line number, `tab_width`), and `MarkdownTypography`
(paragraph, H1–H6, inline code, code block, table, quote, plus spacing,
indents, and padding values). Step 16C-V2B-1 adds `CodeBlockMetrics` as the
directional fenced-code geometry contract: 20 px outer margins, 16 px inner
four-sided body padding, 12/12 px badge top/right offsets,
and a shared 7 px radius. Every field is independently validated.

Validation requires: all `f32` values finite; font sizes ≥ 4.0 pt; line height
≥ font size; H1–H6 sizes non-increasing; spacing/indent/padding ≥ 0; and
`tab_width` in `1..=16`.

Step 16C-V2A raises the formal default scale to Chrome 14-point primary and
12-point secondary roles, Source 14/22 with 12/22 line numbers, Markdown body
16/26, and a 30/38 through 16/24 H1–H6 scale. Code and Table use 14/22; Quote
uses 16/26. Both built-ins intentionally share identical geometry. Existing
spacing, indentation, and padding values remain unchanged. The complete
before/after table is `docs/VISUAL_SCALE.md`.

Step 16C-V2B-1 keeps that text scale and replaces renderer-private fenced-code
box numbers with the shared metrics above. Light and Macchiato remain
geometrically identical. `code_padding` is retained only by the unchanged
Finder Quick Look CSS adapter; Rich and Native Preview use
`code_block_layout`.

## Built-in themes

- **Umark Light** (`umark.light`): restrained monochrome light theme, blue
  `#007AFF` accent, light hairline borders; interactive states derive small
  alpha values.
- **Catppuccin Macchiato** (`catppuccin.macchiato`): canonical Macchiato
  palette on `base`/`mantle`/`surface` neutrals; blue accent, sapphire links,
  blue-alpha selection, palette-classified syntax colors, red/yellow/green
  status colors. Saturated colors are never spread across all chrome tokens.

The registry exposes `umark_light()`, `catppuccin_macchiato()`,
`builtin_theme(&ThemeId)`, and `builtin_themes()`. Each call constructs a
fresh owned value; there are no mutable global references and no runtime file
loading.

Block quotes share one visual contract in Rich Editor and Preview: a theme
background, a distinct quote text color, and a 4 px rounded vertical marker.
There is deliberately no quote-border token or painted container outline.
Light and Macchiato provide separate semantic colors while retaining identical
geometry.

## Validation

`UmarkTheme::validate()` enforces, in order:

1. non-empty id and name;
2. essential tokens (`chrome.window_background`, `chrome.content_background`,
   `editor.background`, `editor.foreground`, `markdown.body_text`) fully
   opaque;
3. all typography invariants above;
4. `tab_width` legal;
5. WCAG contrast ratio ≥ 4.5 for `markdown.body_text` on `editor.background`,
   `editor.foreground` on `editor.background`, and `chrome.text_primary` on
   `chrome.content_background` — the same rule for light and dark themes.

Registry-level id uniqueness is a registry test (`builtin_theme_ids_are_unique`).

## Test coverage

36 unit tests plus one doc-test cover color hex/alpha/luminance/contrast,
both built-in validations, id lookup and uniqueness, heading scale, syntax and
Quick Look token completeness/opaqueness, `Send + Sync` (including a
cross-thread move), clone independence, typography failure modes, and weight
values. They also cover exact fenced-code geometry equality and every invalid
directional field. The zero-dependency property is verified per step with
`cargo tree -p umark-theme --locked`.
