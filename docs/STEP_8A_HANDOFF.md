# Step 8A Handoff: Workspace Tree and Session Core

## Status

Step 8A implementation and its automated quality gate are complete. The
independent commit carrying this handoff is the accepted Step 8A result.

The planned commit subject is:

```text
feat(workspace): add workspace tree and session core
```

- Baseline SHA: `a461f838ae123da5cc089e51162d9c15ae11cfe4`.
- Baseline subject: `feat(ui): add formal Umark application shell`.
- Resolve the completion SHA after the commit exists with:

  ```bash
  git log -1 --format=%H -- docs/STEP_8A_HANDOFF.md
  ```

## Implemented scope

- Renderer/executor-neutral checked Workspace, tree-node, document-session,
  and scan-generation identities.
- Display/canonical root paths with directory validation, root containment,
  process-local non-UTF-8 identity, and no lossy operational conversion.
- Case-insensitive Markdown/image classification plus explicit directory,
  symlink, and unsupported kinds.
- A sequential `ignore` walker honoring repository ignores while hiding
  dotfiles and permanently excluding `.git`.
- Descendant directory symlinks are classified but never followed; a selected
  symlink root may resolve to a real directory.
- Stable folder/Markdown/image/other natural ordering with an `OsStr`
  fallback.
- Partial scan diagnostics and default 100,000-node/128-depth limits.
- Executor-neutral scan jobs with coalescing and accepted/stale/foreign/
  duplicate completion classification.
- Validated tree queries and a visible-flattening seam for Step 8B's virtual
  list.
- A pure canonical-path-deduplicated `TabModel` with activation, close,
  close-others, close-right, next, and previous transitions.
- Bounded/versioned Workspace Restore V1 JSON containing paths only.

## Dependencies

Step 8A selects these exact direct dependencies for `umark-workspace`:

```text
ignore = 0.4.33 (default features disabled)
serde = 1.0.229 (derive)
serde_json = 1.0.151
thiserror = 2.0.20 (existing Workspace pin)
```

`ignore` is `Unlicense OR MIT` and declares MSRV 1.88. `serde` and
`serde_json` are `MIT OR Apache-2.0`. No GPUI, AppKit, Tokio, async-std,
`notify`, CLI, or permanent thread-pool dependency is introduced by the
Workspace Core.

The dependency section was reconciled against:

```bash
cargo tree -p umark-workspace --locked
```

## Path and restore policy

In-memory identity remains `PathBuf`/`OsString`, including non-UTF-8 macOS
paths. Display may be lossy, identity never is. V1 deliberately uses serde's
standard `PathBuf` JSON representation; a state containing a non-UTF-8 Unix
path fails serialization with a typed error instead of silently persisting a
different path.

Restore state contains no document contents, process-local IDs, Undo/Redo,
Recovery payload, clipboard, parse tree, or Source Editor state. The intended
limits are 200 open tabs, 10,000 expanded directories, and 4 MiB JSON; this
paragraph must be reconciled with the final implementation constants before
acceptance.

## Modified files

Workspace implementation and manifests:

- `Cargo.toml`
- `Cargo.lock`
- `crates/umark-workspace/Cargo.toml`
- `crates/umark-workspace/src/`

Documentation owned by this handoff:

- `docs/WORKSPACE_CORE.md`
- `docs/WORKSPACE_RESTORE_STATE.md`
- `docs/adr/018-workspace-tree-and-session-model.md`
- `docs/STEP_8A_HANDOFF.md`
- `docs/IMPLEMENTATION_STATUS.md`
- `docs/DEPENDENCIES.md`
- `THIRD_PARTY_NOTICES.md`

The staged file list is checked with `git diff --cached --name-only` before
the commit. The protected user plan is not included.

## Automated validation record

All commands below returned exit code 0:

- `rustup run 1.97.1 cargo tree -p umark-workspace --locked`: passed; direct
  dependencies are `ignore` 0.4.33, `serde` 1.0.229, `serde_json` 1.0.151,
  `thiserror` 2.0.20, and the accepted internal `umark-assets`,
  `umark-document`, and `umark-markdown` edges. No GPUI, AppKit, Tokio,
  async-std, `notify`, or permanent thread pool is present.
- `rustup run 1.97.1 cargo test -p umark-workspace --locked`: passed; **32
  unit tests** and 0 doctests passed.
- `RUSTDOCFLAGS="-D warnings" rustup run 1.97.1 cargo doc \
  -p umark-workspace --no-deps --locked`: passed with warnings denied.
- `./scripts/check-gpui-revision.sh`: passed at the locked revisions.
- `./scripts/check-crate-dependency-graph.sh`: passed.
- `rustup run 1.97.1 cargo metadata --format-version 1 --locked`: passed.
- `rustup run 1.97.1 cargo check --workspace --locked`: passed.
- `rustup run 1.97.1 cargo fmt --all --check`: passed.
- `rustup run 1.97.1 cargo clippy --workspace --all-targets --locked -- \
  -D warnings`: passed with warnings denied.
- `rustup run 1.97.1 cargo test --workspace --locked`: passed; **417 total
  tests** (416 unit tests plus 1 doctest) passed.
- `./scripts/test-ffi-spike.sh`: passed with **F1**. The static library and
  Swift probe are arm64, and the probe reports macOS minos 14.0. The known
  Apple `nm`/Rust LLVM metadata-reader incompatibility remains explicitly
  classified; all required ABI symbols and the runnable probe pass.
- `git diff --check`: passed.

The official rustup toolchain reported Rust 1.97.1 with host
`aarch64-apple-darwin`; release-sensitive commands used
`MACOSX_DEPLOYMENT_TARGET=14.0` and the active macOS SDK.

## Known limitations

- Step 8A exposes no GPUI view, Open File/Open Folder panel, drag and drop, or
  UI document entity.
- Scanning is a blocking job by design and must be scheduled on the caller's
  background executor. The core has no cancellation API or permanent pool.
- There is no filesystem watcher; tree refresh remains explicit in Step 8B.
- The tree indexes metadata only and never document contents.
- Tab state is descriptor-only; loading and `Entity<DocumentBuffer>` ownership
  begin in Step 8B.
- V1 cannot persist arbitrary non-UTF-8 Unix paths through standard JSON; it
  fails explicitly and preserves in-process identity.
- Restore DTO encoding/validation does not choose an Application Support path,
  write atomically, preserve corrupt bytes, or schedule debounce/close flush.
- There is no editing, dirty state, save, autosave, Recovery UI, Preview,
  Outline, or file lifecycle.

## Protected file and continuation

`Umark v0.1 剩余开发总执行计划.md` remains user-owned. Step 8A must not
stage, commit, modify, move, or delete it, and must not use `git clean`.

After every Step 8A gate passes, create the independent commit and then
continue directly to Step 8B. Step 8B must consume these path, tree, scan,
tab, and restore models rather than create a second Workspace Core.
