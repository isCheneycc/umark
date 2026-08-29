# Rich Editor Fallbacks

Rich mode is allowed to hide or replace Markdown syntax only when the accepted
parse supplies exact source/visual geometry. A fallback is a first-class safe
state, not a failed attempt to imitate editing. It preserves canonical source,
keeps the block selectable where appropriate, and gives the shell an exact
span to reveal in Split.

## Fallback classes

The first block editor distinguishes these inert classes:

| Class | Rich presentation policy | Mutation policy |
| --- | --- | --- |
| Table | Structured read-only table when the render model is complete | Edit in Split |
| Thematic break | Semantic divider; Focused Syntax reveals the exact marker | Edit the revealed marker in Rich |
| Raw HTML | Escaped/inert source; never executed | Edit in Split |
| Front matter | Inert metadata, collapsed by default | Edit in Split |
| Mermaid | Labelled inert diagram source | Edit in Split |
| PlantUML | Labelled inert diagram source | Edit in Split |
| Unsupported extension | Labelled source fallback | Edit in Split |
| Parse fallback | Labelled source fallback with diagnostic | Edit in Split |
| Image | Semantic placeholder fed only by the existing resource lane | Edit Markdown in Split |

An indented code block, unclosed fenced block, ambiguous fence marker, or code
block without exact content geometry is also read-only. Mermaid and PlantUML
remain fallback code even when their fences are otherwise complete.

## Inert means inert

Raw HTML is not evaluated, attached to a DOM, or passed to a web view. Diagram
source is not executed. The fallback layer performs no filesystem access and
no network request. Image presentation may request a source-mapped resource
from the existing bounded Step 9 integration lane, but Rich Editor does not
open paths itself and does not fetch remote URLs.

The parser owns semantic classification and the exact `SourceSpan`. UI labels,
icons, table layout, and placeholders never become text authority. A single
click selects an atomic fallback without rewriting it. Double-click, the
explicit Rich `Edit in Split` action, or a structure-sensitive Backspace emits
`RequestEditInSplit { source_span }`. Step 11C does not advertise a context
menu that has not been implemented.

## Bounded raw description

`RichFallbackDescriptor` and the actual Raw/inert-code semantic descriptor retain:

- the fallback kind;
- the exact complete source span;
- at most 4 KiB of a UTF-8-boundary-safe excerpt;
- whether additional source was truncated.

They never retain a complete unbounded Raw/Table/Image source copy. A span/source
length mismatch is a typed planning issue, not a lossy excerpt. Even when only
an excerpt is displayed, Split reveal uses the complete canonical span in the
shared document.

A mounted projected block above the unified 256 KiB interactive limit uses
`EditInSplitFallback` before shaping. The code-literal hazard proof uses that
same ceiling. This does not truncate or replace document source; it limits the
current Rich presentation only.

Other generic malformed/over-limit structured fallbacks retain lazy exact
source-span mapping rather than a Raw excerpt; mounted shaping is still bounded
by the unified 256 KiB limit.

Semantic descriptors have separate hard caps: 512 bytes per label, 8,192
regions per top-level block, 128 list levels, and at most 128 columns, 1,024
rows, 4,096 cells, and 1 MiB aggregate cell-label text for a Table. Exceeding a
cap discards the partial semantic projection and keeps the complete source in
an inert fallback.

## Table policy

The Markdown parser retains table rows, cells, header identity, delimiter-row
marker, and alignment semantics in the renderer-neutral model. The Rich block
surface may render that structure and copy its visible plain text, but cells do
not receive text carets and there are no add/remove row or column commands.
Whole-table or cell editing stays in Split.

If table structure or marker ownership is incomplete, the block is shown as a
source fallback rather than partially editable cells.

## Image policy

An image remains one semantic atomic item with alt text and parser-owned source
geometry. The placeholder may represent loading, loaded, or failed resource
state supplied by the integration layer. It cannot resize, drag, copy an
attachment, write a file, or fetch a URL. Image insertion and attachment
copying remain Step 12 work.

Selections may copy an image's visible semantic text according to projection
policy, but a Cut/Delete that would orphan `!`, brackets, parentheses, or a
destination is rejected.

## Cross-block safety

Copy and structural deletion deliberately have different authorization:

1. Copy materializes only the selected visible plain text from the existing
   virtual projection.
2. Cut stages and writes that plain text first.
3. Deletion proceeds only when the complete canonical range is one safe
   identity-editable source extent, or the dedicated adjacent-plain-block
   planner proves exactly two top-level Paragraph/Heading content extents and
   their exact physical line-ending gap.
4. That adjacent planner additionally rejects inline marker bytes, unsafe
   delimiter flanking, non-grapheme boundaries, Lists/Quotes/Code/Table/Raw,
   and selections spanning more than two blocks.
5. Every other hidden marker, atomic segment, read-only block, or structure
   boundary changes the result to copy-only plus a typed refusal.

Step 11C does not infer a "safe enough" cross-block deletion. It implements one
explicit, tested adjacent Paragraph/Heading transform and refuses every broader
case. Future cross-block transforms must gain their own exact planner rather
than weaken this authorization rule.

This permits useful selection across Paragraph/Heading boundaries without
pretending that deleting through a List marker, Code fence, Table delimiter,
Raw block, or Image source is lossless. `Cmd+A` follows the same rule: Copy is
available; unsafe Rich deletion is refused.

## Parse and document ownership

Fallback decisions use the same accepted, revision-matched parse as all Rich
projection. A stale completion cannot grant editability. There is no
synchronous Markdown parse during render, selection, fallback activation, or a
mutation command.

All spans refer to the sole Rope-backed `Entity<DocumentBuffer>`. Fallbacks do
not create another `DocumentBuffer`, Rope, full Markdown string, private Undo
stack, or shadow dirty state. Source/Split reveal, Rich selection, Preview,
save, Recovery, and external-modification handling continue to converge on the
same document revision.

## Revalidation triggers

Parser, Comrak, marker extraction, projection mapping, or code-fence policy
changes must revalidate:

- exact list/task/quote/fence/thematic/table markers;
- HTML and diagram inertness;
- UTF-8-safe bounded excerpts;
- copy-only behavior for dangerous cross-block deletion;
- giant-block fallback without source truncation;
- absence of synchronous parse and duplicate text storage.
