# ADR 031: Lossless Block Editing and Inert Fallback Policy

## Status

Accepted for Step 11C.

## Context

Lists, tasks, quotes, fences, thematic breaks, tables, Raw blocks, and images
carry structure outside their visible text. A Rich editor that deletes hidden
markers, rewrites a complete rendered block, or infers indentation from pixels
can silently normalize or corrupt valid Markdown. The risk grows across nested
containers, mixed line endings, source-specific marker choices, IME commits,
and selections spanning editable and read-only blocks.

Umark already has one Rope-backed `DocumentBuffer`, revision-aware background
parsing, exact UTF-8/UTF-16 projection maps, and a shared transaction/history
path. Block editing must extend those authorities rather than introduce a
second document model or a synchronous parser in the GPUI input loop.

## Decision

Block operations use a pure typed planning boundary. A planner returns
`Apply(BlockEditPlan)`, `NoOp`, or `RequiresSplit(BlockPlanIssue)`. An applicable
plan contains exact pre-edit `TextEdit` ranges and a post-edit canonical
selection. The integration layer validates it as one `EditTransaction`,
re-authorizes every range against the accepted top-level projection, applies it
to the existing `DocumentBuffer`, and requests background analysis.

The parser must retain exact markers before a structure can participate:

- bullet character or ordered number/delimiter for list items;
- exact task checkbox;
- quote marker at the appropriate depth on every logical line;
- opening/closing fence runs and byte-identical code content span;
- exact thematic-break and table delimiter markers.

Incomplete marker ownership, non-lossless children, ambiguous indentation, or
source mismatch removes Rich mutation authority. Exact source choices are
preserved rather than normalized.

Editability is a parser-owned subtree proof. Lists and list items require exact
marker metadata plus losslessly editable descendants. Blockquotes require the
correct marker at their nesting depth on every continuation line. Fenced code
requires a closed fence and a CR/LF/CRLF-aware content span byte-equal to the
parsed literal. Thematic breaks remain read-only even when exact. An unsafe
child therefore makes its parent read-only; the View cannot locally upgrade it.

Projection retains bounded typed semantic regions for list/item/task, quote,
fenced-code/body info, thematic, table/cell, raw, and image meaning. An
optimistic transaction clears proof on touched blocks, migrates unaffected
region source spans through the exact transaction anchor transform, and
revalidates containment. Only an accepted background parse restores the
affected regions.

## Input-rule decision

Rules operate only on a bounded complete Paragraph prefix at a physical line
start and only after committed ordinary input or an explicit IME commit.
Transient marked text, code, inline code, list, Raw, and Table contexts cannot
trigger them.

Committed-space recognition covers exact bullet, ordered, task, and quote
prefixes. Enter recognition covers an exact three-backtick fence and exact
thematic markers. Thematic behavior requires an explicit context proof that
Setext heading and front-matter interpretations are impossible. Thus `---`
without that proof returns `RequiresSplit`. Four-or-more-backtick openings are
also declined rather than being reduced to three; tilde fences are not created
by the first input rule. Existing exact tilde-fenced blocks may still use the
fenced-code planner.

The fence Enter plan inserts both preferred line endings and the closing
three-backtick fence as one transaction, with the caret in the literal. Undo
returns to the exact pre-Enter paragraph.

## List, task, and quote decision

List continuation preserves bullet character, ordered delimiter, indentation,
and leading-zero width. Ordered values increment only within the proven
one-to-nine-digit CommonMark limit; later existing items are never renumbered.
A new task item is unchecked. Empty top-level Enter removes the exact item
prefix; empty nested Enter removes one exact indentation layer. Tab requires a
legal parent and exact parent-content indentation bytes. Shift+Tab removes one
exact prefix layer. Mid-item/multiline splitting or incomplete nesting proof
requests Split.

A task toggle replaces only the middle byte of exact `[ ]`, `[x]`, or `[X]`
source. An unchecked task becomes lowercase `x`; checked tasks become a space.
No other marker byte changes.

Blockquote continuation copies the complete exact nesting prefix. Empty Enter
and Backspace at the visible start remove only the innermost exact layer. A
missing continuation marker or multiline/mid-content ambiguity requests Split.

## Fenced-code decision

Rich code mutation is limited to fenced, closed, parser-proven blocks whose
literal equals the exact snapshot slice. Enter, configured-space Tab, ordinary
replacement, deletion, Paste, and final IME commit target only the content
span. Markdown input rules are disabled within it.

The planner inspects a bounded prospective literal and rejects any edit that
can create or expose a closing-fence line. It does not alter either fence.
Indented code, unclosed/ambiguous fences, Mermaid, PlantUML, and literals beyond
the bounded hazard proof use Split.

## Read-only and Raw decision

Thematic breaks and tables are `ReadOnlyStructured`. Raw HTML, front matter,
Mermaid, PlantUML, unsupported extensions, and parser fallbacks are inert.
Images are atomic placeholders whose bytes may arrive only through the existing
bounded local-resource lane. None of these paths executes HTML/diagram source,
reads the filesystem, or accesses the network.

A Raw or inert-code descriptor retains the complete canonical source span and
at most a 4 KiB UTF-8-safe excerpt, never an unbounded descriptor copy. Generic
malformed or over-limit structured fallbacks retain lazy exact source mapping
and may shape only within the shared 256 KiB mounted-block cap. Any edit request
emits the exact Split reveal span. A projected block above the Rich shaping
limit uses a Split presentation without changing source bytes.

The interactive shaping limit and fenced-code prospective-literal proof share
one 256 KiB ceiling. This prevents a block from being advertised as editable
after the input planner has already declined to prove its mutation safety.
Descriptor limits are independent and fail closed: 512-byte labels, 4 KiB raw
excerpts, 128 list levels, 8,192 regions per block, and Table ceilings of 128
columns, 1,024 rows, 4,096 cells, and 1 MiB aggregate cell-label text.

## Cross-block selection decision

Copy may traverse visual blocks and exports marker-free plain text. Cut/Delete
requires the entire canonical range to be identity-editable and structurally
safe. In addition to the single-block proof, Step 11C defines one exact
cross-block transform for precisely two adjacent, top-level Paragraph/Heading
blocks. It proves both complete content extents, grapheme edges, the intervening
physical line endings, any exact second-heading prefix, delimiter safety, and a
word/whitespace join before authorizing one deletion transaction.

Hidden or atomic markers, Lists/Quotes/Code/Table/Raw/Image geometry, inline
formatting markers, non-adjacent blocks, and every broader range produce a
copy-only refusal and Split route. `Cmd+A` can therefore Copy the visual
document without authorizing unsafe whole-document Rich deletion. No further
cross-block behavior is inferred from visual adjacency; future transforms
require their own exact planner.

## Presentation and image-resource decision

Structured presentation has a renderer-neutral planning layer and a GPUI
geometry/paint adapter. Plans contain only bounded semantic labels, exact
source/visual identities, layout scalars, and semantic theme tokens. Native
table cells, alignment, grid geometry, code/quote chrome, raw cards, task
controls, thematic dividers, and image placeholders are resolved from mounted
shaped lines under a viewport clip. The table remains atomic and read-only;
painting it never creates a second editable table model.

Local images reuse the existing application resource boundary. Rich Editor
emits an exact revision/node/span/descriptor ticket with a checked generation,
retains only decoded `Arc<RenderImage>` handles plus bounded metadata, and
rejects stale or duplicate completions. Exact request state is revision-bound;
decoded resources are separately keyed by the complete, non-truncated resource
kind and destination and may survive projection pruning. Root/path identity
changes explicitly clear both layers. Per-editor limits cap tracked requests,
concurrent loads, cached handles, decoded pixels, and failure text. Rich Editor
does not resolve paths, read files, decode bytes, or fetch network resources.

## State and scheduling boundary

There is one `Entity<DocumentBuffer>` and one transaction/Undo/dirty/save
authority. Rich block projection, Source/Split, Preview, and background analysis
refer to its revisions. No block planner owns a Rope, complete snapshot, second
buffer, private Undo stack, or serialized rich document.

No block operation parses Markdown synchronously. A plan applies against the
currently accepted matching projection, transitions structural presentation to
the existing pending-reparse state, and waits for revision-aware background
analysis. Stale parse completions cannot overwrite newer source or grant
editability.

## Consequences

- Supported operations are lossless, source-local, and one Undo unit.
- Marker spelling, CRLF/LF choice, Unicode, task case outside the toggled byte,
  fences, and unrelated source remain unchanged.
- Ambiguous but valid Markdown may require Split more often than a speculative
  rich-tree editor.
- Fallback UI can be honest and bounded without blocking large documents.
- Adding broader List, Table, diagram, or image editing requires new exact
  planners rather than weakening the shared safety gate.

## Rejected alternatives

- **Serialize a modified render tree:** normalizes unrelated Markdown source.
- **Infer markers from visible glyphs:** loses exact marker ownership and
  indentation semantics.
- **Apply first and validate with a parser afterward:** corrupts source before
  safety is known.
- **Parse synchronously for every block command:** blocks the GPUI input loop
  and duplicates the accepted-analysis lane.
- **Give each Rich block its own text buffer or Undo:** splits document truth,
  dirty state, save, Recovery, and conflict handling.
- **Execute Raw HTML or diagram code for fidelity:** violates the inert content
  and resource-security boundary.
- **Permit partial cross-structure deletion:** can orphan hidden markers and
  produce invalid source.
- **Normalize entire lists after local edits:** rewrites user marker and number
  choices outside the requested operation.

## Follow-up

Step 11D integrates Rich, Preview, Source, and Split modes over the same
document and accepted analysis result. Step 12 owns image insertion and
attachment copying. Future table-cell editing, multiline list restructuring,
diagram rendering, or broader fence creation must add bounded exact-source
plans and revalidate single-transaction Undo, IME commit timing, marker
completeness, cross-block deletion refusal, and large-document behavior.
