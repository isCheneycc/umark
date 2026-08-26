# ADR 041: Performance Budget and Cache Policy

- Status: Accepted
- Date: 2026-08-26

## Context

Step 14A measured a 20.997-second 10 MiB Tree-sitter highlight path, a
253.925-millisecond Source Map query batch, and a 21.716-millisecond search.
It also showed UTF-8/UTF-16 conversion at about 233 ns. Existing Source, Rich,
and Preview virtualization already bounded most visible work, but several
limits were implicit and queued highlight/search work could begin after being
superseded.

## Decision

1. Full source highlighting is limited to 2 MiB. Larger documents remain
   editable with an explicit `SourceTooLarge` disposition and plain source.
2. Highlight and search jobs share coordinator-local atomic generation guards.
   Superseded queued jobs return `ObsoleteBeforeRun`; results retain the normal
   generation/revision acceptance checks.
3. Search scans immutable Rope chunks using non-overlapping KMP with optional
   ASCII byte folding. It does not materialize or lowercase a full document.
4. Source Map point queries use a source-ordered prefix maximum-end interval
   index while preserving exact tree-depth/tie semantics.
5. Source shaped-line cache capacity is hard-capped at 256 entries and every
   production shaped input at 20,000 bytes. Preview mounts at most 512 blocks,
   Rich mounts at most 512 ordinary blocks plus one composition block, and one
   current Rich projection is retained.
6. Existing Preview measurement/image, giant paragraph/code/table/node, and
   background Analysis Session limits remain authoritative.
7. Timing budgets remain machine-scoped. Structural limits enter unit tests.
   RSS is recorded before setting an evidence-free absolute threshold.
8. UTF-16 caching is rejected because the measured conversion path is not a
   bottleneck.

## Consequences

Large Markdown retains exact bytes, selection, history, persistence, Recovery,
and parser semantics, but syntax coloring above 2 MiB intentionally degrades
to plain source. Search still produces the same non-overlapping byte spans,
including cross-chunk Unicode needles. Source Map gains one `usize` prefix
entry per mapped node. Preview can defer blocks beyond one frame's 512-block
ceiling. Accepted Rich parse reconciliation remains conservative when exact
same-block safety cannot be proven.

## Rejected Alternatives

- A full lowercased search copy: doubles the hot-path source allocation.
- tree-sitter-md dual-tree incremental `InputEdit`: cannot safely keep block
  and inline trees synchronized with the current evidence.
- Incremental/local Comrak parsing: no reliable semantic boundary exists in
  the locked parser integration.
- Cross-revision RenderNodeId caches or full-document diffing: snapshot-local
  identity and unbounded work make them unsafe.
- UTF-16 prefix/LRU caches: measured evidence does not justify memory or
  invalidation complexity.
- Silent empty spans on Tree-sitter failure: hides a real diagnostic. Failure,
  large-source fallback, and obsolescence are distinct observable outcomes.
