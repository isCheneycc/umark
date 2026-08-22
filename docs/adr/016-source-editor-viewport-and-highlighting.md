# ADR 016: Source Editor Viewport, Search, and Tree-sitter Highlighting

## Status

Accepted on 2026-08-21 by Step 6D. The verification record is
`docs/STEP_6D_HANDOFF.md`; resolve the completion commit with
`git log -1 --format=%H -- docs/STEP_6D_HANDOFF.md`.

## Context

Step 6B delivered the formal editor with a minimal viewport; Step 5C
established the revision-aware job protocol for Comrak parsing. Three gaps
remained in the source mode: scroll/line-number behavior was ad hoc, there
was no search, and no source syntax coloring existed. Tree-sitter needed to
enter the workspace without violating any locked boundary (GPUI revisions,
crate graph, FFI, 10 MiB behavior).

## Decision

1. **Viewport formalization.** `SourceEditorViewport` owns planning, clamped
   vertical + horizontal scroll states, a capacity-bounded `ViewportCache`
   keyed by `(revision, line, font size, theme hash)`, `LayoutRevision`/
   `LayoutInvalidation`, and an explicit overscan policy. v0.1 stays no-wrap:
   wrapped visual-line source mapping is unstable territory and belongs to a
   future WrapMode. Long lines degrade at 20 000 shaped bytes (documented,
   counted) instead of risking hangs.
2. **Gutter.** Line numbers sized from total line digits; background,
   divider, active-line color from `umark-theme`; click selects the line;
   text selection is never stolen.
3. **Tree-sitter as a side pipeline.** `tree-sitter = 0.26.9` (default
   features off) and `tree-sitter-md = 0.5.3` (`parser`) become production
   dependencies of `umark-source-editor` only. The highlighter mirrors the
   Step 5C coordinator shape — generation/ticket/job/completion with strict
   stale rejection and a composition gate — but shares nothing with Comrak:
   no `ParsedDocument`, `RenderDocument`, `SourceMap`, or `Outline` is
   produced or consumed, and parse failure degrades to plain coloring without
   touching editing.
4. **No pseudo-incremental parsing.** tree-sitter-md's dual-tree model cannot
   safely accept a single `InputEdit` for both block and inline trees; Umark
   runs a full background parse per revision instead, exactly the documented
   fallback, preserving stale-result guarantees.
5. **Official queries plus supplement.** The shipped official highlight
   queries run alongside a small Umark supplement covering info strings, quote
   markers, task checkboxes, table delimiters/pipes, HTML blocks/tags, and
   character references. Captures map onto semantic `HighlightClass` values by
   node/parent kind — capture names never leak into public API. Overlaps
   resolve by deterministic class priority with interval subtraction and
   adjacent merging.
6. **Search.** One materialization per generation on a worker thread;
   byte-wise matching with ASCII-only case folding (documented); wrap-around
   next/previous; Replace Current through one unified-history transaction
   followed by a re-query. Regex, replace-all, and global search stay out.

## Consequences

- The editor now colors real Markdown structure while Comrak remains the
  sole semantic authority; the two pipelines cannot corrupt each other.
- The dependency graph gains two external leaves under `umark-source-editor`;
  no internal edge changed and the prohibited set (CLI, Clap, Syntect *via
  the new deps*, Oniguruma, second GPUI, network runtimes) stayed out of the
  new trees. The pre-existing transitive Syntect entry inside pinned
  gpui-base predates this step and is untouched.
- Full reparse per edit is acceptable at v0.1 scale; incremental reuse can be
  revisited only with a grammar whose dual trees support safe InputEdits.
- ASCII-only case folding is an honest limitation, documented in UI docs and
  tests rather than over-claimed.

## Verification

`docs/STEP_6D_HANDOFF.md` records the full gate: 140 source-editor tests
(viewport/cache/clamp/page, gutter math via element tests, highlight classes
incl. CJK/Emoji/CRLF, stale/duplicate/coalescing protocols, 10 MiB worker
search), 351 workspace tests total, clippy `-D warnings`, rustdoc
`-D warnings`, unchanged GPUI pins and internal graph, app boot verification,
and FFI F1 arm64/macOS 14.0.
