# Step 11B Handoff: Lossless Inline Markdown Formatting

## Status and commit lookup

The immutable Step 11B baseline is:

```text
c319cd72d5dbd1db90b69bab0e56d807c13e5a8c
feat(rich-editor): add paragraph and heading editing
```

The completion commit is intentionally not hard-coded into the document it
contains. Resolve it after checkout with:

```bash
git log -1 --format=%H -- docs/STEP_11B_HANDOFF.md
```

Required subject:

```text
feat(rich-editor): add inline markdown formatting
```

## Delivered boundary

Step 11B adds a pure exact-source formatting planner; strong, emphasis,
strikethrough, dynamic inline-code, and simple inline-link operations; collapsed
pending formatting; plain-text clipboard semantics; and a UI-owned Link editor.
Every mutation remains one checked transaction against the sole injected
`Entity<DocumentBuffer>`.

The implementation does not serialize a paragraph, normalize existing marker
choices, synchronously parse, introduce a second history or document, or make
block syntax/formal product Edit mode part of this step. Ambiguous source
evidence requests Split before mutation.

## Verification evidence

The final official-rustup gate completed with these exact results:

- `cargo test -p umark-rich-editor --locked`: **133 passed**;
- `cargo test -p umark-ui --locked`: **191 passed**;
- `cargo test --workspace --locked`: **975 unit tests plus one doctest passed**;
- Workspace check, formatting, warning-denied all-target Clippy, and
  warning-denied Rich/UI Rustdoc: passed;
- GPUI single-source and internal crate-graph checks: passed;
- FFI regression: **F1**; the static library and Swift Probe are arm64, and
  the Probe reports macOS minos 14.0;
- the application launched, completed Recovery validation, received a public
  native termination request, completed both final state flushes, and exited 0;
- `git diff --check`: passed.

The final adversarial gate compared every applicable optimistic result with a
fresh accepted parse. Its bounded suites covered 1,884 curated sources, 908,775
nested cases, 25,200 remote-sibling delimiter cases, pending ordinary/Paste/IME
input, Cut staging, GFM autolinks, line-prefix structure, links, and inline-code
padding/removal without a remaining mismatch. Ambiguous delimiter ownership
fails closed to Split before mutation.

The marker-dense whole-block proof was changed from repeated tree searches to
one allocation-free Parsed/Render lockstep traversal plus one marker scan.
The diagnostic planner probe improved from about 1,375 ms to 4.66 ms for 2,000
formatted siblings and completed 4,000 siblings in about 10.79 ms. Tests assert
one visit per inline instead of relying on a machine-sensitive time limit.

Native visual behavior, real Chinese IME, candidate-window placement, and
pointer interaction remain user-manual because they were not exercised through
a controllable native window. No manual pass is inferred from model tests.

The verification commands were:

```bash
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh
rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-rich-editor --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-rich-editor --locked
rustup run 1.97.1 cargo test -p umark-ui --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-rich-editor -p umark-ui --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```

## Known limits and next step

Only simple exact inline links are structurally editable. Reference links,
ambiguous destinations/titles, cross-block selections, Raw, Table, Code, and
other unproved syntax remain safe fallbacks. Step 11C is the next allowed scope
and adds List, Task, Quote, Code Block, thematic-break, and explicit Raw/Table
behavior over the same source and transaction authority.
