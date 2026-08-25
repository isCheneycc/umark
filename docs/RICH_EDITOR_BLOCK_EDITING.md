# Rich Editor Block Editing

Step 11C extends the source-driven Rich Editor with conservative block-level
planning. Markdown bytes in the existing `Entity<DocumentBuffer>` remain the
only text authority. A list, quote, task, or code operation never mutates a
second rich tree and never serializes a rendered block back to Markdown.

## Planning and transaction boundary

Every supported block command first produces a pure `BlockEditDecision`:

- `Apply(BlockEditPlan)` contains exact pre-transaction `TextEdit` ranges and
  the canonical post-edit `Selection`;
- `NoOp` records a valid command that intentionally changes nothing;
- `RequiresSplit(BlockPlanIssue)` records the operation, stable reason, and
  relevant source span.

`BlockEditPlan::try_transaction` validates the complete plan as one
revision-checked `EditTransaction`. The Rich Editor re-authorizes every range
against the matching accepted top-level projection before applying it. One
user command therefore becomes at most one document transaction and one Undo
history unit. A structural edit requests the existing background analysis
lane; it does not parse synchronously on the input callback.

The planner owns neither `DocumentBuffer` nor a snapshot. Its evidence consists
of exact, bounded source fragments and `SourceSpan` values supplied from the
accepted parse/projection. The normal revision, dirty state, save, Autosave,
Recovery, watcher, and conflict paths observe the resulting transaction in the
same way as Source Editor edits.

## Parser evidence and marker policy

Block editing is allowed only when the parser can prove complete source
geometry:

- list items retain an exact `ListMarker` (`-`, `*`, `+`, one-to-nine digit
  ordered number, and `.` or `)` delimiter);
- task items retain the exact three-byte `TaskCheckbox` marker;
- each logical blockquote line has its parser-owned `BlockQuoteMarker` at the
  correct nesting depth;
- fenced code has exact opening and closing marker runs plus a content span
  whose snapshot bytes equal the parsed literal;
- a thematic break has its exact marker span but remains read-only.

Missing markers, inconsistent child editability, uncertain indentation,
ambiguous nesting, or source-length mismatches remove Rich mutation authority.
Existing marker spelling is preserved. The planner does not convert `*` to
`-`, `1)` to `1.`, uppercase `[X]` to lowercase unless that checkbox is
actually toggled, or a tilde fence to backticks.

Step 11C tightens parser editability rather than compensating in the View:

- List and ListItem editability now requires every descendant subtree to be
  losslessly editable and every marker to agree with Comrak's exact bullet or
  ordered-delimiter metadata.
- A blockquote is editable only when the parser finds the correct quote marker
  at its nesting depth on every physical continuation line and every child is
  losslessly editable.
- A fenced code block is editable only when it is fenced, closed, has exact
  opening/closing markers, and its CR/LF/CRLF-aware content span is byte-equal
  to the parsed literal.
- Thematic breaks are always `ReadOnlyStructured`, even when their marker is
  exact.

This proof bubbles upward: an uncertain child makes its containing List or
Quote read-only instead of leaving an editable parent around unsafe syntax.

## Semantic projection boundary

The source/visual zipper retains bounded typed `RichSemanticRegion` entries
for List, ListItem, TaskCheckbox, BlockQuote, FencedCode, FencedCodeInfo,
ThematicBreak, Table, TableCell, Raw, and Image meaning. Each entry carries a
snapshot-local node ID, exact canonical source span, block-local visual range,
nesting depth, and a bounded semantic payload. Ropey, parser nodes, image bytes,
and complete raw/table source are not exposed through this API.

An optimistic transaction clears semantic regions only for every touched or
boundary-adjacent top-level block. Regions on unaffected blocks are retained,
and their source spans migrate through the transaction's exact
`AnchorTransform`; containment is revalidated before the projection is
published. A Heading trigger follows the same invalidation rule. The accepted
background parse is the only path that restores semantic proof for an affected
block.

## Input rules

Block input-rule recognition is bounded to the complete prefix of a
parser-proven paragraph at the physical line start. Transient IME marked text
never triggers a rule. Recognition happens only after an ordinary input or IME
commit has produced the final text.

Committed-space candidates are:

- `- `, `* `, and `+ `;
- one-to-nine digit ordered markers ending in `. ` or `) `;
- `- [ ] `, `- [x] `, and `- [X] `;
- `> `.

Enter candidates are intentionally narrower:

- an exact three-backtick opening, optionally followed by a bounded, single-line,
  backtick-free info string;
- exact `---`, `***`, or `___` only when the caller has already ruled out
  Setext-heading and front-matter ambiguity.

The `---` policy is therefore deterministic: it is never inferred merely from
three hyphens. The exact context proof must opt in to thematic-break behavior.
Likewise, the first fence input rule does not guess four-or-more-backtick or
tilde-fence intent. Four backticks request Split; `~~~` is not an input-rule
candidate. The code-fence Enter plan keeps the typed opening source unchanged,
inserts the preferred line endings and an exact closing three-backtick fence in one
transaction, and leaves the caret in the empty code literal. Undo restores the
pre-Enter paragraph.

Input rules are disabled in List, Code, Raw, Table, and inline-code contexts and
when the prefix is not the paragraph's complete content.

## Lists and tasks

List Enter uses exact item prefix, indentation, marker, task state, content,
caret, and preferred line ending evidence.

- A non-empty item continues only from its exact content end.
- Bullet continuation preserves `-`, `*`, or `+`.
- Ordered continuation preserves `.` or `)` and leading-zero width while
  incrementing within CommonMark's nine-digit limit.
- A task continuation always starts unchecked as `[ ]` while preserving the
  list marker.
- A top-level empty item deletes only its complete structural prefix and exits
  to a paragraph.
- A nested empty item removes one parser-proven indentation layer. A later
  empty Enter may then exit the list.

Mid-item and multiline list splitting is not guessed; it requests Split until
accepted block-tree reconciliation can prove the resulting structure.

Tab inserts only the exact indentation bytes derived by the integration layer
from a legal parent item's content column. There is no global fixed-width
rewrite. With no legal parent it is a no-op. Shift+Tab deletes one exact
prefix indentation layer; missing or non-prefix evidence requests Split so
child items are not accidentally detached.

Task checkbox activation accepts only exact `[ ]`, `[x]`, or `[X]` source. It
replaces the single middle ASCII byte in one transaction. An unchecked task
becomes lowercase `x`; either checked spelling becomes a space. Read-only
checkbox activation is a no-op.

## Blockquotes

Quote continuation preserves the complete exact nesting prefix and preferred
line ending. It is supported only at the end of one bounded, single-line
content fragment. Enter on an empty quote or Backspace at the first visible
content position removes only the innermost parser-proven `>` layer. Nested
quotes therefore exit one layer per operation and retain all outer source.

Malformed prefixes, missing line markers, mid-content splits, or multiline
evidence request Split rather than synthesizing quote bytes.

## Fenced code

Direct Rich code editing is limited to parser-proven, fenced, closed blocks
whose content bytes exactly match the parsed literal. Exact backtick and tilde
fences are retained. Enter inserts the preferred line ending; Tab inserts a
validated configured count of spaces; ordinary replacement and final IME
commit operate only inside the content span. Markdown block and inline input
rules never run inside code.

The planner builds only a bounded prospective literal and checks whether the
operation would create or expose a line that can close the existing fence. A
fence hazard requests Split before mutation. Indented code, unclosed or
ambiguous fences, Mermaid, and PlantUML are read-only fallbacks. Editing a code
literal larger than the bounded proof limit also moves to Split instead of
scanning the complete document on the input path.

## Selection and clipboard

Canonical selections remain source anchors while visual movement may cross
Paragraph and Heading projections. Copy uses the visual projection and can
emit marker-free plain text across blocks. Cut/Delete normally requires one
complete identity-editable source proof. One deliberately narrow cross-block
case is also accepted: exactly two adjacent, top-level Paragraph/Heading blocks
whose retained content is marker-free, grapheme-aligned, and free of
Markdown-sensitive delimiter bytes. That planner deletes the selected suffix,
the exact physical line-ending gap, an exact second-heading prefix when
present, and the selected second-block prefix as one transaction. It does not
generalize to three blocks or infer structure from visual adjacency.

A selection crossing List/Quote/Code/Table/Raw/Image structure, inline markers,
non-adjacent blocks, or any unproven boundary is copy-only and the mutation is
refused with an explicit Split route. `Cmd+A` may therefore copy the visual
document without granting a dangerous whole-document Rich deletion.

## Structured presentation and image resources

Structured presentation is split into two bounded phases. A renderer-neutral
planner converts accepted semantic regions into quote, fenced-code, table,
raw, image, task, and thematic primitives that contain semantic palette tokens
instead of RGB values. A GPUI geometry adapter resolves only the mounted
block's shaped lines into window coordinates, applies the stable viewport clip,
and paints native table cells/grid/alignment and the other block chrome. Table
text comes from bounded semantic cell labels; the canonical Markdown table is
not copied into a second editable model.

The Rich Editor owns a renderer-handle cache, not a loader. Exact image
requests carry accepted revision, node, source span, descriptor, and a checked
generation. At most 128 requests are tracked, two are in flight, 32 decoded
single-frame handles are cached, and aggregate decoded pixels are capped at
32 Mi pixels. Stale and duplicate completions are rejected. Projection changes
prune exact request/generation state while retaining decoded handles under the
complete bounded `(resource kind, destination)` key, so an unrelated revision
does not decode the same resource again. A root, rename, or move boundary calls
the explicit cache clear operation because relative-path meaning may change.
File containment, decoding, and background I/O stay in the application
resource lane; the editor retains only `Arc<RenderImage>` handles and bounded
failure text.

## Bounded work

The first block planners enforce local evidence caps:

- input-rule prefix: 4 KiB;
- list item or blockquote evidence: 64 KiB;
- editable code literal and fence-hazard proof: 256 KiB;
- mounted interactive Rich block: 256 KiB before `EditInSplitFallback`.

The last two limits intentionally share the same 256 KiB authority through
`MAX_INTERACTIVE_BLOCK_BYTES`. Input authorization, mounted-block shaping, and
fallback presentation must not advertise different interactive ceilings.

Semantic projection is bounded independently:

- semantic label: 512 bytes;
- raw excerpt: 4 KiB;
- list nesting: 128 levels;
- semantic regions per top-level block: 8,192;
- table: 128 columns, 1,024 rows, 4,096 cells, and 1 MiB aggregate bounded
  cell-label text.

Exceeding one of these semantic limits fails closed to a read-only or Split
fallback; it never truncates canonical document bytes into an editable model.

These are safety boundaries, not document-size limits. A large document stays
in the shared Rope-backed buffer, uses the existing virtualized projection, and
can be edited in Source/Split without creating a second full text copy.

## Deliberate limits

Step 11C does not normalize complete lists, renumber later items, infer a
parent from indentation alone, restructure multiline list items, make thematic
breaks caret-bearing, edit table cells, execute HTML or diagrams, load image
resources from the filesystem, or perform network requests. Those cases remain
source-preserving and expose an exact `RequestEditInSplit` span.
