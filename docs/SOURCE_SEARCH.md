# Umark Source Search

## Status

Introduced by Step 6D. Completion record:
`docs/STEP_6D_HANDOFF.md`.

## Scope

Current-document Find / Find Next / Find Previous / Replace Current.
Explicitly out of scope: regex, Replace All, cross-document global search.

## Types

`SearchQuery` (validated needle; empty matches nothing), `SearchOptions`
(`case_sensitive`; `ascii_case_insensitive` — ASCII-only folding, documented
and honest; full Unicode folding is future work), `SearchMatch` (typed
`SourceSpan`), `SearchResultSet` (revision-tied spans + current-match
cursor), `SearchGeneration`/`SearchTicket`, `SearchJob` (Send + 'static),
`SearchCompletion`, and `SearchCoordinator`.

## Protocol

```text
committed DocumentSnapshot + query + options
  → SearchCoordinator::prepare   identity bind · coalescing · composition gate
  → SearchJob::run               ONE materialization, on the executor's thread
  → SearchCompletion             generation + revision + Arc<[SearchMatch]>
  → SearchCoordinator::accept    Accepted / Foreign / StaleGen / StaleRev / Duplicate
```

- **Execution boundary**: one generation materializes the committed snapshot
  exactly once, never per render frame and never per match. The coordinator
  retains identities, spans, and the cursor — never document text.
- **Stale results**: a completion older than the latest request is rejected
  (`StaleGeneration`/`StaleRevision`) and can never overwrite the live set.
- **Wrap-around**: `advance`/`retreat` wrap modulo the match count;
  `select_from` re-anchors the cursor after edits.
- **Replace current**: one `EditKind::Replace` transaction through the
  unified history (`replace_current`), refused during composition; the editor
  then re-queries the new revision so counts stay truthful. Undo restores the
  replaced text and selection exactly.
- **Empty query**: an empty needle yields an empty live set; closing the Find
  bar clears the coordinator entirely.

## Matching details

The scan is byte-wise over the materialized snapshot with optional ASCII
lowercasing of both sides. Matches are accepted only when both ends sit on
UTF-8 character boundaries, so needles spanning Ropey chunks, CJK text, and
Emoji work unchanged; a needle that splits a multi-byte scalar simply never
matches mid-scalar. A 10 MiB document search runs on a worker thread
(`SearchJob: Send + 'static`) and cannot block the UI.

## Find UI

Minimal bar on the demo page: query input, match count (`current / total`),
previous, next, replace-with input + Replace button, Close. The bar uses the
gpui-component generic input — never as a document editor. Bindings in the
`UmarkSourceEditor` context: `cmd-f` open, `escape` close (restores editor
focus), `cmd-g` next (select + reveal), `cmd-shift-g` previous. Clicking a
result's next/previous selects the match and scrolls it into view.
