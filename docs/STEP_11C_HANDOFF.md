# Step 11C Handoff: Block Markdown Editing and Safe Fallbacks

## Status and commit lookup

The immutable Step 11C baseline is:

```text
c7150ded526887fb54aebed6bb4e03767d18c09a
feat(rich-editor): add inline markdown formatting
```

The completion commit is intentionally not hard-coded into the document it
contains. Resolve it after checkout with:

```bash
git log -1 --format=%H -- docs/STEP_11C_HANDOFF.md
```

Required subject:

```text
feat(rich-editor): add block markdown editing and fallbacks
```

At documentation closeout the implementation and complete locked automated gate
are accepted. Native interaction and visual QA remain pending user verification;
the independent completion commit is still created after this document is
staged with the rest of Step 11C.

## Delivered boundary

Step 11C adds source-driven block editing and presentation over the existing
single `Entity<DocumentBuffer>`:

- exact Bullet, Ordered, Task, nested List, and list-item projection;
- conservative List Enter, Tab, Shift+Tab, and task-checkbox toggle plans;
- exact nested Blockquote projection, continuation, one-layer exit, and
  visible-start Backspace planning;
- closed parser-proven backtick and tilde Fenced Code projection and bounded
  Enter, Tab, replacement, deletion, Paste, and final-IME planning;
- paragraph-start List/Task/Quote, three-backtick fence, and explicitly-safe
  thematic input-rule candidates;
- atomic read-only Thematic Break, Table, Raw, and Image semantic regions;
- bounded renderer-neutral presentation plans plus mounted-line GPUI geometry
  for quote/code/table/raw/image/task/thematic chrome;
- distinct inert Mermaid and PlantUML parser/render classifications, while
  indented, unclosed, or otherwise ambiguous code uses a labelled, bounded Raw
  fallback instead of editable code geometry;
- exact generation-checked local-image request state separated from a bounded
  decoded-handle cache, plus the mounted GPUI placeholder/loaded-image painter,
  with no filesystem or network authority;
- bounded `RequestEditInSplit` fallbacks for unsafe structure; and
- marker-free multi-block Copy, one exact adjacent Paragraph/Heading deletion
  transform, and conservative Cut/Delete refusal across every other hidden,
  atomic, or structural boundary.

It does not add a second Rich document, Rope, Undo stack, synchronous parser,
Markdown serializer, filesystem reader, network client, or separate dirty/save
authority. Step 11D remains responsible for the formal product Edit surface and
Rich/Preview/Source/Split shell integration.

## Parser and editability changes

`umark-markdown` now grants block editability only from complete exact proof:

- list markers agree with Comrak's exact bullet byte or ordered delimiter and
  have a legal suffix;
- List and ListItem editability requires every descendant subtree to remain
  `LosslessEditable`;
- Blockquote markers are extracted at the correct depth on every physical
  continuation line, and unsafe children make the complete Quote read-only;
- a Fenced Code block must be fenced, closed, carry exact opening/closing
  markers, and expose a CR/LF/CRLF-aware content span byte-equal to its parsed
  literal; and
- Thematic Break is always `ReadOnlyStructured`, even with an exact marker.

Missing or inconsistent proof fails closed. The projection layer cannot upgrade
parser-owned read-only structure.

## Pure planner contract

Every block planner returns one `BlockEditDecision`:

```text
Apply(BlockEditPlan)
NoOp
RequiresSplit(BlockPlanIssue)
```

An applicable plan contains only bounded evidence, exact pre-operation
`TextEdit` ranges, and the canonical post-operation `Selection`.
`BlockEditPlan::try_transaction` represents one user command as one checked
`EditTransaction`; the existing document history therefore records one Undo
unit. The editor re-authorizes the plan against the matching accepted
projection before mutation, emits `RequestReparse`, and never parses Markdown
synchronously on the input callback.

List continuation preserves `-`, `*`, `+`, ordered `.`/`)`, indentation, and
leading-zero width. New task siblings use `[ ]`; toggling exact `[ ]`, `[x]`,
or `[X]` replaces only the middle ASCII byte. Empty list/quote operations remove
only one parser-proven layer. Tab uses an exact proven parent-content
indentation unit, while ambiguous tab/mixed-prefix geometry requests Split.

## Input, IME, Quote, and fence safety

Input rules inspect at most a 4 KiB complete Paragraph prefix at a physical
line start. Transient marked text never triggers a rule; only ordinary committed
input or final IME commit can establish a candidate. List, Code, Raw, Table,
and inline-code contexts are excluded.

The first fence rule accepts exactly three backticks plus an optional bounded,
single-line, backtick-free info string. It inserts both preferred line endings
and the exact closing three-backtick fence in one transaction. Four-or-more
backticks and tilde-fence creation request Split; accepted existing tilde fences
remain editable. `---`, `***`, and `___` require explicit caller proof against
Setext/front-matter ambiguity. This deterministic policy does not guess from
marker spelling alone.

Blockquote continuation preserves the exact complete nesting prefix and CR/LF/
CRLF choice. Physical line endings and following quote markers are structural,
not ordinary identity text. Fenced-code mutation is confined to the exact
content span and rejects any prospective edit that can create or expose a valid
closing-fence line. Markdown rules do not run inside code.

## Semantic regions and optimistic reconciliation

`RichProjection` retains bounded typed regions for:

```text
List / ListItem / TaskCheckbox
BlockQuote
FencedCode / FencedCodeInfo
ThematicBreak
Table / TableCell
Raw
Image
```

Regions carry snapshot-local identity, exact source span, block-local visual
range, nesting depth, and bounded metadata. They expose no Rope, parser node,
complete raw source, or decoded image bytes.

An optimistic edit clears semantic proof for every touched or
boundary-adjacent block. Unaffected regions survive and migrate through the
exact transaction `AnchorTransform`; source containment is checked before the
projection is published. Heading and inline-format optimistic rebuilds use the
same rule. An accepted background parse is the only way to restore affected
semantic regions.

## Bounds and fallback policy

The current hard limits are:

| Boundary | Limit |
|---|---:|
| Input-rule prefix | 4 KiB |
| List or Blockquote evidence | 64 KiB |
| Fenced-code literal/hazard proof | 256 KiB |
| Mounted interactive Rich block | 256 KiB |
| Semantic label | 512 bytes |
| Raw excerpt | 4 KiB |
| List nesting | 128 levels |
| Semantic regions per top-level block | 8,192 |
| Table | 128 columns / 1,024 rows / 4,096 cells |
| Aggregate bounded table labels | 1 MiB |
| Image requests retained | 128 |
| Concurrent image requests | 2 |
| Decoded image handles | 32 |
| Decoded image pixels | 32 Mi pixels |
| Image failure text | 512 bytes |

The interactive shaping and fenced-code proof limits deliberately share the
same 256 KiB authority. Larger individual blocks and all ambiguous structures
route to bounded Split without truncating or copying canonical source. The 10
MiB tests retain one Rope-backed document and exercise giant-block and
virtualized-many-block fallback behavior.

Raw HTML is inert and never executed. Exact `mermaid`, `plantuml`, and `puml`
fence classifications retain distinct Mermaid/PlantUML Raw kinds. Unsupported
extensions and parser fallbacks remain read-only; indented, unclosed, and
ambiguous fenced code projects through the same labelled Raw presentation lane
with an UTF-8-safe excerpt bounded to 4 KiB. Table cells and Thematic Breaks do
not receive a caret.

Image request/generation state is revision-bound and is separate from the
decoded cache keyed by the complete, non-truncated local resource kind and
destination. Projection pruning cannot accept stale results but may reuse a
decoded handle; explicit path/root invalidation clears both layers. The actual
mounted painter handles loading, failed, and loaded states, alt text, atomic
selection, and exact pointer geometry. Rich Editor itself performs no file or
network I/O.

## Verification status

Completed locally with official rustup Rust 1.97.1:

- `cargo test -p umark-markdown --locked`: **57 passed**;
- `cargo test -p umark-rich-editor --locked`: **245 passed**;
- `cargo test -p umark-preview --locked`: **37 passed**;
- `cargo test -p umark-ui --locked`: **191 passed**;
- `cargo test --workspace --locked`: **1,092 passed**;
- `cargo check --workspace --locked`: passed;
- Workspace all-target Clippy with `-D warnings`: passed;
- required warning-denied Rustdoc commands: passed;
- GPUI revision and exact crate-dependency graph guards: passed;
- `cargo fmt --all -- --check`: passed;
- FFI spike: **F1**; staticlib and Swift Probe remain arm64 and the Probe
  remains macOS minos 14.0;
- `git diff --check`: passed.

The Rich suites cover exact markers, CRLF/LF/CR, Unicode, nested List/Quote,
task middle-byte toggles, one-transaction/Undo geometry, input-rule and IME
timing, fence hazards, no inner code rules, inert Raw/Table/Image/Thematic
behavior, semantic-region migration, 10 MiB source, and bounded giant-block
fallback.

The full locked automated gate is accepted from the real command exits above;
no result is inferred from an earlier milestone. Native window interaction and
visual quality remain a separate manual boundary.

## Native/manual QA

Native GPUI visual and interaction QA is **pending user manual verification**.
In particular, no pass is claimed yet for real Chinese IME/candidate-window
behavior, List/Quote/Code pointer geometry, task checkbox activation, Table
header/alignment/overflow presentation, Split reveal, theme parity, or
giant-block fallback in the product window. The request/cache/paint boundary for
images is implemented and automatically tested, but file-backed Rich image
loading end to end awaits the formal product surface in Step 11D and manual QA.

## Known limits and next step

- Mid-item or multiline List restructuring requests Split.
- Later ordered items are not renumbered.
- Cross-block Cut/Delete is supported only for the exact two-adjacent
  Paragraph/Heading transform. More blocks and every structural/atomic
  boundary are refused; Copy remains available.
- Table cells, Thematic Break, Raw, diagrams, and Image Markdown are not edited
  directly in Rich mode.
- HTML and diagram source are never executed; remote images are never fetched.
- Image insertion, attachment copying, resizing, and drag operations remain
  Step 12 work.

Step 11D is the next allowed scope. It must integrate formal Edit, Preview,
Source, and Split presentation over the same document/editor/analysis entities
without replacing this planner, offset, projection, transaction, or fallback
authority.

## Final verification commands

```bash
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh
rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-rich-editor --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-markdown --locked
rustup run 1.97.1 cargo test -p umark-rich-editor --locked
rustup run 1.97.1 cargo test -p umark-ui --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-rich-editor -p umark-ui --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```
