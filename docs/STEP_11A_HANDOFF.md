# Step 11A Handoff: Paragraph and Heading Rich Editing

## Status and commit lookup

The immutable Step 11A baseline is:

```text
dc3c6d15612da4b69b32be8aa0fb9a25b71505bf
feat(workspace): add file operations and Finder integration
```

The completion commit is intentionally not hard-coded into the document it
contains. Resolve it after checkout with:

```bash
git log -1 --format=%H -- docs/STEP_11A_HANDOFF.md
```

Required subject:

```text
feat(rich-editor): add paragraph and heading editing
```

## Delivered boundary

Step 11A adds the source-driven projection, typed visual UTF-8/UTF-16 mapping,
Paragraph and conservative ATX H1-H6 surfaces, document-backed transactions,
the exact IME callback state machine, candidate geometry, reconciliation,
bounded block virtualization, and explicit structured/raw Split fallbacks.

The Rich Editor owns no second Rope, complete Markdown string, parser, rich
serialization model, history, persistence path, or file lifecycle. It depends
only on GPUI, the existing exact Unicode segmentation version, and the four
renderer-neutral Umark core crates already assigned to it. It does not depend
on Source Editor, Workspace, UI, Preview, or gpui-component.

Paragraph/Heading edits use the one injected `Entity<DocumentBuffer>`. Exact
identity edits can update one projection block optimistically; structural and
ambiguous edits enter a visible pending-reparse state. Accepted parse results
must match the live revision and rebuild snapshot-local node identities without
rebuilding either the editor entity or document.

The Debug Developer menu retains the historical input spikes and Source Editor
demo and adds a separate Rich Editor demo. Its first parse and later 60 ms
requests use `DocumentAnalysisSession` on the background executor.

## Verification evidence

The final independent gate used official rustup Rust 1.97.1 with
`aarch64-apple-darwin`, `MACOSX_DEPLOYMENT_TARGET=14.0`, and the macOS SDK.

| Validation | Result |
|---|---|
| Rust / Cargo | 1.97.1; host `aarch64-apple-darwin` |
| Locked GPUI sources | Passed; `e0931d5` and `5e5a1a3` unchanged |
| Internal crate graph | Passed; exact 15-package graph unchanged |
| Locked metadata / Rich dependency tree | Passed |
| Workspace check / Rustfmt | Passed, exit 0 |
| Workspace all-target Clippy `-D warnings` | Passed, exit 0 |
| `umark-rich-editor` | 63 passed, 0 failed |
| `umark-ui` | 187 passed, 0 failed |
| `umark-workspace` | 160 passed, 0 failed |
| Full Workspace | 901 unit tests + 1 doctest passed, 0 failed |
| Warning-denied Rustdoc (Rich Editor + UI) | Passed, exit 0 |
| FFI | Exit 0, exactly `F1` |
| Staticlib | `target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a`, arm64 |
| Swift Probe | `/tmp/umark-ffi-spike`, arm64 / macOS / minos 14.0 |
| Latest app runtime | Started; external public native termination completed final flush and Cargo exited 0 |
| `git diff --check` | Passed, exit 0 |

The known Apple `nm` reader diagnostics for Rust LLVM 22 metadata remain
explicitly classified by the accepted FFI script; all three ABI symbols,
linking, final-binary symbols, runtime probes, architecture, and minos checks
passed.

## Dependencies and modules

No new package version was introduced. `umark-rich-editor` now consumes the
already locked GPUI source and the existing exact
`unicode-segmentation = 1.12.0`, plus `umark-document`, `umark-markdown`,
`umark-render-model`, and `umark-theme`. It still has no dependency on
Workspace, UI, Preview, Source Editor, Ropey, or gpui-component.

The delivered modules cover actions/events, source projection and mapping,
paragraph/heading projection, reconciliation, input/IME/clipboard/cursor,
selection and shared geometry, semantic theme adaptation, and bounded
virtualization. Later inline/block modules remain intentionally unimplemented.

## Mapping, input, and reconciliation results

- Visual UTF-8 and UTF-16 are typed independently from canonical source UTF-8.
- Collapsed positions choose one editable side of zero-width markers; scalar,
  surrogate, grapheme, atomic, and stale interiors fail closed.
- ATX markers come from exact `MarkerMap` spans. Leading indentation is never
  guessed or removed by Heading Enter/Backspace.
- Terminal LF, CRLF, and CR create an EOF synthetic insertion surface without
  creating a parser node or altering source bytes.
- Ordinary safe insertions may patch one identity block. Deletions,
  replacements, line endings, Markdown punctuation, cross-block, marker, and
  atomic edits enter an observable pending-reparse surface.
- Accepted revisions retain directional source selection and a source-based
  scroll anchor while snapshot-local block IDs are rebuilt. Stale results are
  rejected and parse failure retains the last good projection.
- GPUI hard-line and soft-wrap geometry is shared by paint, hit testing,
  selection, and IME candidate bounds. Width changes invalidate measurements.
- Marked text never triggers structural rules. An explicit composition commit
  can trigger the exact `# ` through `###### ` Heading rule, and one Undo
  removes only the trigger space.

The dynamically generated 10 MiB and 100,000-block tests prove lazy source
slicing, bounded mounted views, retained composition blocks, explicit giant
block Split fallback, logarithmic prefix lookup, and one batched height-index
rebuild rather than one rebuild per mounted block. No full document string or
second document buffer is an algorithmic prerequisite.

## Native/manual status

The Debug Developer menu exposes a separate Rich Editor Demo using one
document entity, one analysis session, and one Rich Editor entity. Its real
GPUI drawing regression (Heading, CJK, multiline raw fallback, background
parse, and theme changes) passed. The raw Cargo executable is not addressable
by the available accessibility controller, so visual appearance, real Chinese
IME candidate-window placement, pointer feel, and focus interaction remain
**Needs user manual verification**; no manual pass is claimed.

## Known scope limits

Step 11A does not add inline format commands, Lists, Tasks, Quotes, editable
Code Blocks, editable Tables/Raw content, or the final application Edit mode.
Those remain Step 11B, 11C, and 11D work. Read-only and raw fallback requests
only emit a typed Split intent; this crate does not change application mode.

## Next step

After this commit passes its independent gate, Step 11B adds lossless inline
format and Link planning over the same projection, transaction, and position
model. It must not introduce a parallel text or parse authority.
