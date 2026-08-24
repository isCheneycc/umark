# Step 9B Handoff: Document Analysis and Outline Coordination

## Status and commits

Step 9B implementation and automated acceptance are complete. The independent
Step 9B commit is created with the subject shown below; its immutable SHA is
resolved from the committed handoff path rather than duplicated inside the
commit that creates this file.

The Step 9B baseline must be the accepted independent Step 9A commit. Resolve
it from the Step 9A handoff path with:

```bash
git log -1 --format=%H -- docs/STEP_9A_HANDOFF.md
```

The planned Step 9B subject is:

```text
feat(workspace): add document analysis and outline coordination
```

After the independent Step 9B commit is created, record/verify its completion
SHA from that committed checkout with:

```bash
git rev-parse HEAD
```

The path-based audit query is:

```bash
git log -1 --format=%H -- docs/STEP_9B_HANDOFF.md
```

## Delivered scope

The implementation provides all of the following:

- one renderer-neutral, executor-neutral `DocumentAnalysisSession` per open
  document session;
- explicit Unparsed, Pending, Ready, and Failed state;
- reuse of the Step 5C `ParseCoordinator` rather than a second generation/
  revision protocol;
- shared `Arc<ParsedDocument>` and `Arc<RenderDocument>` ownership for
  Preview and Outline without deep cloning or reparsing;
- exact same-revision/options coalescing;
- explicit accepted, stale-revision, stale-generation, foreign, and duplicate
  completion behavior;
- ticket invalidation and a closed-session barrier;
- checked, executor-neutral debounce intent tokens over session, sequence, and
  document revision;
- composition/transient-snapshot rejection;
- accepted-error state that preserves last-good parse data;
- Outline lookup by render node, current source offset, previous heading, and
  next heading using the existing parsed Outline;
- renderer-neutral `PreviewRevealRequest` pairing a heading `RenderNodeId`
  with its `SourceSpan`;
- diagnostics containing identity/revision/count metadata but no full source
  text; and
- rapid-edit and dynamic 10 MiB acceptance/stale coverage.

Workspace Core must still own no GPUI value, timer, executor, `DocumentBuffer`,
Rope, Comrak AST, source `String`, Preview view, filesystem loader, or
persistence writer.

## Arc and dependency result

`ParsedDocument` stores the render model behind an `Arc`, so an already shared
parsed result provides `Arc<RenderDocument>` without an O(n) deep clone.
Preview and Outline consume one accepted parse revision.

Step 9B intentionally adds this direct internal dependency:

```text
umark-workspace -> umark-render-model
```

Reason: Workspace's public reveal/query seam names `RenderNodeId` and shared
`RenderDocument` directly. Acceptance requires the same change to be recorded
in:

- `crates/umark-workspace/Cargo.toml` and `Cargo.lock`;
- `scripts/check-crate-dependency-graph.sh`;
- `docs/adr/006-crate-dependency-graph.md`;
- `docs/DEPENDENCIES.md`; and
- `docs/adr/021-document-analysis-and-outline-coordination.md`.

The dependency gate proves that this edge creates no cycle and introduces no
GPUI, AppKit, WebView, Tokio, or new parser dependency into Workspace.

## Analysis lifecycle contract

The intended lifecycle is:

```text
committed snapshot
    -> issue/validate latest debounce intent
    -> prepare or coalesce with ParseCoordinator
    -> caller runs new ParseJob off the UI thread
    -> accept only the current completion
    -> expose one shared parse to Preview and Outline
```

An older debounce token must not launch work. A running older job may finish,
but its completion must be stale. Entering composition invalidates current
intent/work and prevents transient marked text from becoming formal Preview
or Outline state. Closing the session invalidates the latest ticket and makes
every later token, preparation, and completion inapplicable.

An accepted latest error must remain observable while preserving the prior
last-good parse and its Outline. A later accepted success clears that error.
Foreign, stale, and duplicate completions must not mutate any observable
state.

## Outline and reveal contract

Outline queries must use `ParsedDocument::outline` from the accepted or
retained last-good parse. They must not reparse Markdown.

- H1-to-H3 level jumps preserve the parser-produced hierarchy.
- Duplicate headings retain distinct node IDs and unique anchors.
- Caret inside a heading resolves to that heading.
- Caret in following body text resolves to the latest preceding heading.
- Before the first heading and in a heading-free document, resolution is
  `None`.
- Previous/next navigation follows depth-first source order.
- A reveal request contains the same Outline item's heading ID and source
  span; Step 9C must also guard Preview events by accepted document generation.

## Step 9B files

Implementation and internal-edge reconciliation are in:

- `crates/umark-markdown/src/` for the minimal shared-render ownership seam;
- `crates/umark-workspace/Cargo.toml`;
- `crates/umark-workspace/src/document_session.rs` and crate exports;
- `Cargo.lock` if Cargo records a manifest-edge change;
- `scripts/check-crate-dependency-graph.sh`;
- `docs/adr/006-crate-dependency-graph.md`;
- `docs/DEPENDENCIES.md`; and
- `docs/IMPLEMENTATION_STATUS.md`.

Step 9B documentation is:

- `docs/DOCUMENT_ANALYSIS_SESSION.md`;
- `docs/adr/021-document-analysis-and-outline-coordination.md`; and
- `docs/STEP_9B_HANDOFF.md`.

The exact staged list must be reviewed before commit. No unrelated Step 9C UI
file or protected user plan may be included.

## Required behavior tests

All of the following passed:

- initial Unparsed and prepare-to-Pending transitions;
- accepted success to Ready;
- exact request coalescing;
- stale revision and stale generation rejection;
- foreign coordinator and duplicate rejection;
- accepted latest error preserving last-good;
- later success clearing accepted error;
- active composition/transient snapshot rejection;
- closed-session late completion rejection;
- stale debounce-token rejection;
- 20 rapid edits with only the newest result accepted;
- dynamic 10 MiB latest parse accepted;
- dynamic obsolete 10 MiB parse rejected;
- current Outline and item-by-node lookup;
- current/previous/next source-offset heading queries;
- H1-to-H3 jumps, no headings, and duplicate headings;
- `PreviewRevealRequest` source/render identity pairing;
- `DocumentAnalysisSession: Send + Sync` if the final design permits it; and
- no retained full source `String` or content-bearing Debug output.

No machine-sensitive time threshold or committed large fixture is allowed.

## Automated validation record

Every required command exited 0:

- official rustup Rust 1.97.1 with `aarch64-apple-darwin` host;
- locked GPUI revision/single-source check;
- exact internal crate graph and locked Cargo metadata;
- locked dependency trees for `umark-workspace` and `umark-ffi`;
- Workspace-wide check and Rustfmt check;
- warning-denied all-target Workspace Clippy;
- `umark-workspace`: 51 tests passed;
- `umark-markdown`: 53 tests passed;
- full Workspace: 506 unit tests and 1 theme doctest passed;
- warning-denied `umark-workspace` Rustdoc;
- FFI result exactly `F1`;
- Rust static library: arm64;
- Swift Probe: arm64, macOS platform, minimum version 14.0;
- `git diff --check`; and
- protected-plan/worktree review before exact staging.

The default Apple `nm` reader still reports the already documented LLVM 22
attribute incompatibility and symbol-free standard-library members. The FFI
script classifies that exact diagnostic, verifies the required Umark exports,
links the strict macOS 14 Swift Probe, verifies its final Mach-O, and returns
`F1`; no diagnostic or failing status is silently discarded.

Run the common release-sensitive gate with:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"

git status --short
git rev-parse HEAD
rustup run 1.97.1 rustc --version --verbose
rustup run 1.97.1 cargo --version
./scripts/check-gpui-revision.sh
./scripts/check-crate-dependency-graph.sh
rustup run 1.97.1 cargo metadata --format-version 1 --locked
rustup run 1.97.1 cargo tree -p umark-workspace --locked
rustup run 1.97.1 cargo tree -p umark-ffi --locked
rustup run 1.97.1 cargo check --workspace --locked
rustup run 1.97.1 cargo fmt --all --check
rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- -D warnings
rustup run 1.97.1 cargo test -p umark-workspace --locked
rustup run 1.97.1 cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-workspace --no-deps --locked
./scripts/test-ffi-spike.sh
git diff --check
```

These are the exact commands used for the recorded results. No failure was
replaced with a fallback, and no manual result is inferred from inspection.

## Known limits

Even after acceptance, Step 9B deliberately does not provide:

- a GPUI timer or the production 60 ms debounce;
- UI/background task scheduling;
- a Native Preview entity or Outline sidebar;
- Source/Preview mode switching or current-heading presentation;
- hard cancellation of a running parse;
- incremental parsing or stable cross-revision `RenderNodeId` values;
- document editing, dirty state, save, autosave, watcher, conflict handling,
  or Split mode.

Already-running obsolete work may consume CPU until completion, but it must be
rejected. Last-good content may remain visible after a latest parse error, but
the error and differing revisions must remain observable.

## Continuation and protected file

Step 9C may begin only after every Step 9B automated gate passes and the
independent Step 9B commit exists. Step 9C must use this analysis session; it
must not add a second parser, Outline parse, document buffer, or generation
model.

Step 10 editing/saving, autosave, watcher integration, and Split mode are not
part of Step 9B.

`Umark v0.1 剩余开发总执行计划.md` remains user-owned. It must not be
staged, committed, modified, moved, or deleted, and `git clean` must not be
used.
