# Relative Markdown Links

Step 10E connects native Preview's side-effect-free link classification to the
existing document-open and analysis pipelines. A relative Markdown link opens
or focuses a normal document tab; it does not let Preview read files, request a
network resource, or construct a second document.

## Classification boundary

Preview continues to classify destinations without I/O:

```text
./other.md
../docs/guide.markdown
notes/design.MD#constraints
        -> RelativeDocument

images/diagram.png
        -> RelativeResource

https:, mailto:
        -> explicit external policy

javascript:, data:, file:, custom:, /absolute, //network
        -> UnsupportedScheme
```

Only the classified `RelativeDocument` event reaches Workspace navigation.
Relative images remain on the bounded Preview resource loader. Umark does not
reinterpret an image as a document or send a local Markdown target to a system
URL opener.

## Parsing and validation

`umark-workspace::RelativeMarkdownLink` is renderer-neutral and performs no I/O
while parsing. It preserves the original destination, one relative `PathBuf`,
and an optional fragment without its leading `#`.

It rejects:

- every URI scheme, including `javascript`, `data`, `file`, and custom
  schemes;
- absolute and scheme-relative/network paths;
- query strings, which have no local-document semantics in Umark v0.1;
- empty destinations without a fragment;
- leading/trailing whitespace and control characters; and
- lexical traversal above the filesystem root.

Path identity remains platform-native. CJK, Emoji, spaces, and non-UTF-8 parent
paths are not round-tripped through `String`. The Markdown destination itself
originates as UTF-8 text, but joining it to a native parent produces and
retains a `PathBuf` identity.

## Background resolution

Resolution is blocking filesystem work and runs on the GPUI background
executor:

```text
current document's canonical parent
  -> join destination
  -> lexical `.` / `..` normalization
  -> canonicalize existing target
  -> verify ordinary file
  -> verify Markdown extension
  -> classify Workspace-contained or Loose File
```

The recognized extensions are `.md`, `.markdown`, `.mdown`, `.mkd`, and
`.mkdn`, case-insensitively. A fragment-only link such as `#overview` resolves
to the current document. A missing target, directory target, non-Markdown
target, unavailable current document, or canonicalization failure produces a
typed diagnostic instead of opening a partial tab.

Canonicalization resolves symlinks before the target is classified. A target
inside the active root is a Workspace document. A target outside it remains a
valid Loose File; Umark does not change the active Workspace or invent a tree
node for it. With no open Workspace, the current file's parent supplies the
local resolution boundary and the ordinary loose-file tab behavior is retained.

## Open, focus, and stale-result rules

Preview emits a source document session ID and installed Preview generation.
The shell queues the request, validates that source identity before scheduling
and again when the background result returns, then uses the established
canonical-path open/focus path.

Consequently:

- an already-open canonical target is focused rather than duplicated;
- a new target follows the usual loading-tab, background UTF-8 loader, sole
  `Entity<DocumentBuffer>`, Source Editor, Preview, and analysis path;
- a stale result from a replaced source Preview cannot open a tab;
- close intent and document-load generations remain authoritative; and
- no relative-link worker owns a GPUI entity or document content.

The link resolver never fetches a URL and never reads target text. The
established loader performs the actual bounded UTF-8 file load, including the
64 MiB physical-file limit, BOM/line-ending metadata, exact `FileRevision`, and
typed load failures.

## Fragment reveal

For `other.md#heading`, the fragment is retained while the target tab loads and
its normal revision-aware parse runs. After an accepted Render Document is
available, the shell asks the shared `DocumentAnalysisSession` for
`reveal_for_anchor`.

An accepted match:

- reveals the parser-owned heading in the existing Native Preview;
- projects its `SourceSpan` to a collapsed selection in the existing Source
  Editor; and
- does not edit the document or change its revision.

If the heading does not exist, the document remains open and Umark presents a
non-blocking `heading not found` notice. Pending parse work does not cause a
false missing-heading result: the fragment remains queued until current
analysis exists. Stale parse completions retain the same generation/revision
rejection rules as every other Preview/Outline update.

The navigation request also captures the source document's canonical path.
Both job dispatch and completion acceptance compare it with the current tab,
so a late result resolved against the pre-Rename/Move parent cannot open the
wrong file after the source path changes.

If the Workspace root itself loses physical identity, root-wide fail-closed
handling closes unresolved Loading/Failed tabs and rejects their late link/load
work. Accepted documents become inaccessible until the user explicitly
reopens a trusted Workspace.

## No link rewriting

Rename and Move can change the interpretation of relative Markdown links and
images. Step 10E deliberately does not rewrite source text. Automatic rewrite
would require a complete reference graph, syntax-aware edits, conflict policy,
and one coherent Undo transaction across documents. The shell therefore keeps
document bytes unchanged and shows one explicit non-blocking notice after a
successful path operation.

This also means external links, relative image resources, fragment syntax, and
unsupported destinations retain their original Markdown spelling.

## Deliberate limits

- No network requests originate from relative document navigation.
- No directory or non-Markdown target opens as a document.
- Query-string semantics are not implemented.
- Link rewriting and backlink/reference indexing are not implemented.
- Relative images continue through the existing strict Preview resource path.
- Rename, Move, and Save As invalidate old-path image tickets and decoded
  resources before visible resources are requested from the new parent.
- A Preview image can request Finder reveal only after the same background
  containment/no-symlink/ordinary-file resolution succeeds.
- Rich Editor remains outside Step 10E.
