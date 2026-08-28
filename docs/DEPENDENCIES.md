# Umark Dependencies

This document is the source of truth for selected direct dependencies,
document-core version policy, and revisions that affect GPUI type identity.

## Toolchain and Target

- Rust: official rustup-managed `1.97.1`
- Edition: `2024`
- Cargo resolver: `3`
- Target: `aarch64-apple-darwin`
- Minimum macOS: `14.0`

`rust-toolchain.toml` pins the release, components, profile, and target. Put
`$HOME/.cargo/bin` before Homebrew on `PATH`, and run release-sensitive builds
through the official rustup toolchain. Homebrew Rust may remain installed but
must not build the Rust/Swift static library, Quick Look extension, `.app`,
DMG, or release CI artifacts.

Those builds explicitly set `MACOSX_DEPLOYMENT_TARGET=14.0`, use a real macOS
`SDKROOT`, and use a clean toolchain-specific Cargo target directory. See
[`TOOLCHAIN.md`](TOOLCHAIN.md) for setup, path verification, deployment audits,
and revalidation triggers.

## Locked GPUI Revisions

Selection date: 2026-08-20

```text
gpui_component_commit = "5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3"
gpui_base_commit = "5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3"
zed_gpui_commit = "e0931d5a9dbf4f781b336fdf448739e74a2ac0b5"
```

| Package | Repository | Locked commit |
|---|---|---|
| `gpui-component` | `https://github.com/longbridge/gpui-component.git` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| `gpui-base` | `https://github.com/longbridge/gpui-component.git` | `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3` |
| `gpui`, `gpui_platform`, `gpui_macros`, and platform implementation crates | `https://github.com/zed-industries/zed` | `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5` |

The selected longbridge commit contains both `gpui-component` 0.5.2 and `gpui-base` 0.5.2. Its root manifest uses the same unqualified Zed Git source for GPUI packages, and its committed lockfile resolves that source to the Zed commit recorded above. The revision was selected because it is one auditable repository snapshot containing both required packages, its own lockfile supplies a coherent Zed revision, and the combination compiles with Umark's pinned Rust toolchain.

## Source Identity Rule

Rust treats two crates from different Cargo sources as different types even when their package names and versions match. A `gpui::Window` from one Zed source cannot safely substitute for a `gpui::Window` used by gpui-component from another source. Umark therefore requires exactly one resolved source for every Zed GPUI package.

The longbridge manifests declare Zed dependencies as:

```toml
git = "https://github.com/zed-industries/zed"
```

Adding a `rev` only to Umark's direct Zed dependencies would create a second Cargo source identity. Umark deliberately uses the identical Git declaration and pins the resolved Zed commit in `Cargo.lock`. The check script verifies the full commit in the lockfile. Do not delete `Cargo.lock`, and do not run an unscoped `cargo update`.

## Enabled Features

Umark directly requests:

- `gpui`: `profiler`, matching the selected longbridge workspace declaration.
- `gpui_platform`: `font-kit`, required for native macOS text rendering.
- `gpui-component`: default features only.
- `gpui-base`: default features only. `umark-ui` directly uses its keyed value-transition primitive for interruptible sidebar width animation and automatic reduced-motion handling; the package source and revision remain identical to gpui-component's locked dependency.

The selected longbridge workspace also enables `runtime_shaders`, `x11`, and
`wayland` on its shared `gpui_platform` dependency. Cargo unifies those
feature names, while the `aarch64-apple-darwin` target builds the macOS
platform implementation. Umark does not enable gpui-component's Tree-sitter
or inspector features and does not add WebView or `gpui-wry`. Step 15E's
network boundary is the separate public NSURLSession adapter described below.

## Performance Benchmark Dependency

Step 14A pins Criterion exactly at `0.8.2` as a Workspace development-only
dependency:

```toml
criterion = { version = "=0.8.2", default-features = false, features = ["cargo_bench_support"] }
```

It is referenced only from the seven explicit `harness = false` benchmark
targets in `umark-document`, `umark-markdown`, `umark-source-editor`,
`umark-rich-editor`, `umark-preview`, `umark-workspace`, and
`umark-render-html`. `plotters`, `rayon`, `html_reports`, `async_tokio`,
`async_smol`, and `async_futures` are not enabled. Criterion does not enter any
normal/build dependency edge, production binary, static library, or Quick Look
Extension. The benchmark scripts run locked and offline in an isolated target
directory; updating Criterion requires regenerating the complete baseline and
auditing the development-only Cargo subtree.

Step 14C adds only release-gate scripts and test/soak code. It introduces no
new Cargo package, feature, normal/build edge, Workspace member, Swift
framework, or production binary dependency. Criterion remains confined to the
same seven development-only benchmark targets, and the locked GPUI, Comrak,
Tree-sitter, Rust, target, and deployment versions are unchanged.

## Manual Update Dependencies

Step 15E pins one new package identity only in `umark-app`:

```toml
semver = { version = "=1.0.28", default-features = false, features = ["std"] }
```

It provides canonical stable version parsing and numeric ordering. No semver
type crosses an Umark crate boundary. The updater reuses exact locked
`serde` 1.0.229, `serde_json` 1.0.151, `sha2` 0.10.9, and `dirs` 6.0.0. It adds
no reqwest, Tokio, async-std, ureq, curl subprocess, OpenSSL, or custom TLS.

The macOS-only adapter reuses `objc2` 0.6.4, `objc2-app-kit` 0.3.2,
`objc2-foundation` 0.3.2, and `block2` 0.6.2 already present in the locked
GPUI graph. `block2` becomes a direct target-scoped edge of `umark-macos`; no
new package identity is resolved. Foundation keeps default features disabled
and enables exactly:

```text
NSArray, NSBundle, NSData, NSDate, NSError, NSFileManager, NSProcessInfo,
NSString, NSURL, NSURLRequest, NSURLResponse, NSURLSession, block2, std
```

`NSArray` and `NSFileManager` preserve the existing Finder/Trash boundary;
the remaining additions expose bundle/OS identity and public ephemeral
NSURLSession data/download tasks. Objective-C unsafe stays in `umark-macos`.
The Quick Look Extension neither links this adapter nor receives a network
entitlement.

### Update dependency upgrade procedure

1. Audit semver syntax/ordering changes, MSRV, license, and default-feature
   behavior; preserve canonical `vX.Y.Z` rejection tests.
2. Keep objc2/Foundation/AppKit/block2 aligned with the locked GPUI binding
   family and enable no broad Foundation feature set.
3. Re-run exact Release URL/assets, manifest/SHA/DMG, cancellation, timeout,
   stale generation, cache identity, and 500 MiB tests.
4. Re-run the crate graph, Workspace Debug/Release, FFI, Quick Look,
   performance, soak, Bundle, DMG, and release dry-run gates.
5. Confirm Quick Look remains network-disabled and update these documents and
   notices in the same commit.

## Source Editor Dependencies

Steps 6C and 6D give `umark-source-editor` three direct production
dependencies beyond GPUI:

```text
umark-source-editor
├── gpui (locked Zed revision)
├── gpui-component (locked longbridge revision)
├── unicode-segmentation = 1.12.0 (default features)
├── tree-sitter = 0.26.9 (default features disabled)
├── tree-sitter-md = 0.5.3 (default features disabled; parser)
├── umark-document
└── umark-theme
```

`unicode-segmentation` powers Extended Grapheme Clusters and UAX #29 word
segments in the Source Editor boundary engine and the independent Rich Editor
visual-input boundary engine. `tree-sitter`/`tree-sitter-md` power the
source-highlighting side pipeline; their resolved trees contain regex,
streaming-iterator, tree-sitter-language, and cc/serde_json build-time only —
no CLI, Clap, Oniguruma, second GPUI, or network runtime. The pre-existing
Syntect entry inside pinned `gpui-base` predates Step 6D and is unchanged.
Tree-sitter remains exclusive to `umark-source-editor`.

## Rich Editor Dependencies

Step 11A gives `umark-rich-editor` two direct external dependencies already
present under exact Workspace policy:

```text
umark-rich-editor
├── gpui (locked Zed revision)
├── unicode-segmentation = 1.12.0 (default features)
├── umark-document
├── umark-markdown
├── umark-render-model
└── umark-theme
```

GPUI provides only the custom View, shaping, focus, event, and public platform
input interfaces. `unicode-segmentation` provides Extended Grapheme Cluster and
word boundaries over bounded source/visual fragments. Rich Editor does not add
`gpui-component`, Tree-sitter, a parser, a filesystem crate, an async runtime,
or another internal dependency. Its four internal dependencies are the exact
edges already reserved by ADR 006; adding external renderer/input packages does
not change the 15-package internal graph.

## Document Core Dependencies

Step 4D gives `umark-document` exactly three direct production dependencies
and no internal Umark dependency:

```text
umark-document
├── ropey = 1.6.1 (default features disabled; simd, cr_lines)
├── sha2 = 0.10.9
└── thiserror = 2.0.20
```

The root Workspace manifest pins both versions exactly. `ropey` is configured
with `default-features = false` so the default `unicode_lines` behavior cannot
enter the document model accidentally. The enabled features are:

- `simd`, for Ropey's accelerated string-index operations; and
- `cr_lines`, so LF, CRLF, and a lone CR are line endings, with CRLF counted as
  one break.

`unicode_lines` is intentionally disabled. VT, FF, NEL, U+2028, and U+2029
therefore remain ordinary document content rather than Markdown line endings.
`thiserror` is used only to define the library's typed public errors;
`umark-document` does not use `anyhow`.

Step 4D pins `sha2` exactly at `0.10.9` and uses SHA-256 for content-addressed
file revisions and Recovery integrity checks. A file hash covers the complete
physical byte stream, including a leading UTF-8 BOM. Umark exposes only its
own fixed-size `FileContentHash`; no RustCrypto type crosses the public API.
The implementation does not enable the optional assembly feature.

`Cargo.lock` also contains `ropey` 2.0.0-beta.1 because the pinned upstream
GPUI graph already uses it. The two packages have distinct Cargo identities:

- Umark's private `DocumentBuffer` backend is exactly `ropey` 1.6.1.
- GPUI continues to resolve its pre-existing `ropey` 2.0.0-beta.1 dependency.

No Ropey type crosses an Umark public API, so Editors, Markdown, Workspace,
FFI, and future file services are not coupled to either Ropey package identity.
Adding Ropey and thiserror to `umark-document` does not alter the direct
internal dependency graph accepted in ADR 006.

Step 4C also pins `quickcheck` exactly at `1.1.0` with default features
disabled, solely as an `umark-document` development dependency. It provides
repeatable property tests for transaction, anchor, selection, and undo/redo
invariants. It is not a normal or build dependency, is not compiled into
`umark-document` library artifacts, and does not enter the `umark-ffi` or any
other release linkage chain. With default features disabled, QuickCheck's
optional logging and regular-expression integrations are not enabled.

The accepted dependency boundaries are therefore:

```text
umark-document normal/build dependencies
├── ropey = 1.6.1
├── sha2 = 0.10.9
└── thiserror = 2.0.20

umark-document test-only dependencies
└── quickcheck = 1.1.0 (default features disabled)
```

### Document dependency upgrade procedure

1. Review a stable Ropey release; do not select a beta merely to gain an API.
2. Audit its Cargo features and keep Markdown line-ending behavior explicit.
3. Change the exact Workspace pin and the member lock entry without updating
   GPUI or unrelated packages.
4. Confirm no Ropey type appears in public rustdoc or another Umark manifest.
5. Run all UTF-8, UTF-16, char, line, snapshot, primitive-edit, 1 MB, and 10 MB
   correctness tests.
6. Re-run the dependency graph check and the complete Rust/Swift FFI F1 probe.
7. Update ADR 007, this document, the lockfile, and third-party notices in the
   same commit.

For a `thiserror` update, also verify its matching `thiserror-impl` version,
license metadata, minimum supported Rust version, generated public errors, and
the same Workspace and FFI checks.

For a SHA-2 update, keep the exact pin, audit feature and transitive dependency
changes, rerun file hash and Recovery corruption fixtures, confirm the public
hash representation remains algorithm-explicit, and rebuild the complete FFI
F1 probe because `umark-ffi -> umark-markdown -> umark-document` links the
production hash implementation.

For a QuickCheck update, keep it test-only, review its feature and transitive
dependency changes, run the complete document property suite, and confirm with
Cargo's normal-edge tree that neither `umark-document` production artifacts
nor the FFI graph acquire the test framework.

## Markdown Core Dependencies

Step 5B gives `umark-markdown` exactly four direct normal dependencies and no
crate-local build or development dependencies:

```text
umark-markdown
├── comrak = 0.54.0 (default features disabled)
├── thiserror = 2.0.20
├── umark-document
└── umark-render-model
```

The root Workspace manifest pins Comrak exactly at `0.54.0`. Its default
feature set is deliberately disabled. In particular, Umark does not enable
Comrak's `default`, `cli`, `clap`, `bon`, `syntect`, `syntect-onig`,
`syntect-fancy`, `xdg`, `shortcodes`, `phoenix_heex`, or `attributes` feature
paths. This keeps the Markdown core independent of a command-line interface,
syntax-highlighting engines, native Oniguruma, async runtimes, and platform
configuration directories. `thiserror` defines typed library errors; `anyhow`
is not a Markdown-core dependency.

The actual Comrak normal/build subtree selected by Cargo is:

```text
comrak 0.54.0
├── caseless 0.2.2
│   └── unicode-normalization 0.1.25
│       └── tinyvec 1.12.0
│           └── tinyvec_macros 0.1.1
├── finl_unicode 1.4.0
├── jetscii 0.5.3
├── phf 0.13.1
│   └── phf_shared 0.13.1
│       └── siphasher 1.0.3
├── rustc-hash 2.1.3
├── smallvec 1.15.2
├── typed-arena 2.0.2
└── build dependencies
    ├── entities 1.0.1
    └── phf_codegen 0.13.1
        └── phf_generator 0.13.1
            ├── fastrand 2.5.0
            └── phf_shared 0.13.1
```

Adding this subtree introduces eight new lockfile package identities:
`comrak`, `caseless`, `unicode-normalization`, `finl_unicode`, `jetscii`,
`typed-arena`, `entities`, and `phf_codegen`. The other exact package
identities shown above were already present in the locked Workspace graph and
are now also reachable from Comrak. Cargo's normal/build and feature trees
contain no GPUI package, AppKit binding, CLI framework, syntax highlighter,
Oniguruma binding, async runtime, or file-system configuration helper below
`umark-markdown`.

Comrak and its arena-backed AST remain an implementation detail of
`umark-markdown`: no Comrak type crosses an Umark public API. The owned parsed
document and renderer-neutral model are the stable crate boundary.

### Markdown dependency upgrade procedure

1. Review Comrak's release notes, MSRV, source-position behavior, Cargo
   features, license file, and normal/build dependency tree.
2. Keep an exact Workspace version pin and `default-features = false`; enable a
   named feature only with an explicit product requirement and ADR update.
3. Update only Comrak and newly required transitive lock entries; do not update
   GPUI or unrelated packages.
4. Re-run CommonMark/GFM fixtures, UTF-8 and CRLF source-map tests, marker-map
   fixtures, 1 MB/10 MB correctness tests, and public rustdoc checks.
5. Confirm no Comrak type appears in public rustdoc and no prohibited feature
   or dependency enters the normal/build graph.
6. Re-run the complete Rust/Swift FFI F1 probe because
   `umark-ffi -> umark-markdown -> umark-document` links this dependency path.
7. Update ADR 011, this document, `Cargo.lock`, and third-party notices in the
   same commit.

## Quick Look FFI Dependencies

Step 13B reuses the already locked Serde packages as direct production
dependencies of `umark-ffi` for its versioned JSON payload:

```text
umark-ffi
├── serde = 1.0.229 (derive)
├── serde_json = 1.0.151
├── umark-markdown
└── umark-render-html
```

No new third-party package identity or feature is selected. Serde derives only
private camelCase payload DTOs; serde_json produces one owned UTF-8 byte vector
after parsing and bounded HTML rendering succeed. Neither package receives
filesystem, network, GPUI, AppKit, Workspace, or UI authority. The exact
internal graph remains unchanged: document construction stays behind the
existing `umark-markdown -> umark-document` edge, and `umark-ffi` retains only
its direct Markdown and HTML renderer edges.

## Attachment Core Dependencies

Step 12A activates `umark-assets` without adding an internal Umark edge:

```text
umark-assets
├── serde = 1.0.229 (derive)
├── sha2 = 0.10.9
└── thiserror = 2.0.20
```

All three exact packages were already locked for other Workspace crates, so
the change adds no third-party package identity. Serde gives settings-facing
policy enums stable persistence spelling, SHA-2 implements the opt-in
content-hash name strategy while bytes already cross the bounded staging loop,
and thiserror provides typed diagnostics. None introduces GPUI, AppKit, a
renderer, an async runtime, or a network client. `umark-assets` remains
executor-neutral and has no direct internal Umark dependency.

## Workspace Core Dependencies

Step 8A selects four exact external dependencies for `umark-workspace`. Step
9B adds only the renderer-neutral internal `umark-render-model` edge required
by the analysis session's public Render Document and node-reveal values. Step
10C adds one exact external watcher dependency without changing an internal
Umark edge. Step 10E makes the already locked `rustix` 1.1.4 package a direct
dependency for stable directory-handle operations and atomic macOS no-replace
Rename/Move:

```text
umark-workspace
├── ignore = 0.4.33 (default features disabled)
├── notify = 8.2.0 (default features disabled; macos_fsevent)
├── rustix = 1.1.4 (default features disabled; fs)
├── serde = 1.0.229 (derive)
├── serde_json = 1.0.151
├── thiserror = 2.0.20
├── umark-assets
├── umark-document
├── umark-markdown
└── umark-render-model
```

`ignore` supplies the sequential, ignore-aware directory walker. Its default
features are disabled; the selected normal dependency subtree is limited to
filesystem walking, ignore/glob matching, deterministic work-queue support,
logging, and platform path helpers:

```text
ignore 0.4.33
├── crossbeam-deque
├── globset
├── log
├── memchr
├── regex-automata
├── same-file
├── walkdir
└── winapi-util (Windows target support)
```

The package is licensed `Unlicense OR MIT` and declares MSRV 1.88, below
Umark's locked Rust 1.97.1. Umark uses the walker sequentially behind an
executor-neutral `WorkspaceScanJob`; it does not enable a CLI, create a
permanent pool, or introduce Tokio/async-std. It remains the sole authority for
ignore-aware file-tree construction; the watcher added in Step 10C does not
create a second directory scanner.

`notify` is pinned exactly at 8.2.0 with default features disabled and only
`macos_fsevent` enabled. Its selected macOS normal path is:

```text
notify 8.2.0 (CC0-1.0, MSRV 1.77)
├── notify-types 2.1.0 (MIT OR Apache-2.0, MSRV 1.85)
├── fsevent-sys 4.1.0 (MIT)
│   └── libc 0.2.189
├── bitflags 2.13.1
├── log 0.4.33
└── walkdir 2.5.0
```

`fsevent-sys`, `bitflags`, `log`, `walkdir`, and `libc` package identities
already existed in the locked Workspace graph. Step 10C adds the direct
`notify` 8.2.0 identity and its `notify-types` 2.1.0 generation alongside the
pre-existing upstream `notify` 7.0.0 / `notify-types` 1.0.1 instances. Cargo
keeps those versions distinct; Umark code imports only its exact Workspace pin.
The feature tree contains no crossbeam/flume async channel feature, Tokio,
async-std, notify-debouncer runtime, or second GPUI source.

The dedicated watcher owner thread lives in `umark-workspace` and is
explicitly stoppable. Native callbacks send only bounded path/event messages;
they do not read files, hash content, decode UTF-8, or mutate documents. Exact
file probes run later on the caller's blocking executor. No `notify` type
crosses into Umark's UI or document public identity.

`rustix` is pinned exactly at 1.1.4 with default features disabled and only
`fs` enabled. Workspace mutation begins at a trusted `/` handle, opens every
canonical-root and descendant directory component with
`DIRECTORY | NOFOLLOW`, verifies the root's construction-time device/inode,
and performs create/mkdir/rename relative to stable parent descriptors.
Rename/Move use `renameat_with(RenameFlags::NOREPLACE)`, which maps to public
macOS `renameatx_np(RENAME_EXCL)`. After mutation, Umark freshly reopens the
root/parent chain and verifies destination device/inode; a concurrent topology
change is returned as explicit committed `PathChanged` evidence that callers
must not open or retarget. These rules close both ancestor-symlink containment
escape and destination-overwrite races without unsafe code. Cross-volume moves
remain rejected; no copy-and-remove fallback exists. Rustix 1.1.4 and its macOS
dependencies were already present in `Cargo.lock`; Step 10E adds only the
direct Workspace edge and selects no new package version.

`serde` derives the versioned Workspace Restore V1 values. `serde_json`
performs bounded JSON encode/decode at that model boundary. Both are licensed
`MIT OR Apache-2.0`. Runtime workspace/path identity remains
`PathBuf`/`OsString`; serialization never calls `to_string_lossy()` to make an
otherwise non-UTF-8 path persist. `thiserror` is the already pinned typed-
library-error dependency and stays free of `anyhow` in this core.

None of these dependency types crosses into GPUI UI identity. The core remains
free of GPUI, `umark-ui`, AppKit, Objective-C bindings, and async runtimes.
The locked tree and selected features must be confirmed with:

```bash
cargo tree -p umark-workspace --locked
cargo tree -e features -p umark-workspace --locked
```

### Workspace dependency upgrade procedure

1. Review the candidate crate's release notes, license, MSRV, default
   features, and complete normal/build dependency tree.
2. Keep exact Workspace pins. Preserve `ignore`'s default-features-off policy,
   `notify`'s default-features-off / explicit `macos_fsevent` policy, and
   `rustix`'s default-features-off / `fs`-only policy unless a named feature has
   a documented product requirement.
3. Update only the selected packages and necessary lock entries; do not update
   GPUI, Comrak, Tree-sitter, Rust, or the deployment target.
4. Re-run ignore-source, hidden-file, symlink, natural-sort, limit,
   generation, stale/foreign/duplicate, non-UTF-8 path, and Restore V1 tests,
   plus watcher start/stop, debounce, overflow, exact self-save, root switch,
   clean reload, conflict, deletion, atomic no-replace rename races, root
   identity/ancestor replacement, committed-path-change handling,
   containment, self-child moves, and 10 MiB fixtures.
5. Confirm no GPUI/AppKit/async runtime, second scanner, or document contents
   enter `umark-workspace` or persisted JSON. Confirm `notify` remains confined
   to the Workspace watcher adapter.
6. Re-run the internal dependency-graph check, complete Workspace gate,
   public Rustdoc, and Rust/Swift FFI F1 probe.
7. Update the applicable Workspace/watcher ADRs and contracts, this document,
   notices, and `Cargo.lock` in the same independent commit.

## Application State Dependencies

Step 8B adds one exact direct external dependency to the macOS system-boundary
crate:

```text
umark-macos
└── dirs = 6.0.0
    └── dirs-sys = 0.5.0
        ├── libc = 0.2.189
        └── option-ext = 0.2.0
```

`dirs` supplies only `dirs::data_dir()`. On macOS that public API resolves the
per-user Application Support directory, allowing `umark-macos` to return
`~/Library/Application Support/Umark/state.json` without parsing `$HOME`,
using a Homebrew-specific path, or making `umark-ui` concatenate platform
directories. Directory creation, bounded reads, atomic writes, corrupt-file
backup, debounce, and quit-time flushing remain application responsibilities;
`dirs` performs none of that policy.

The exact `dirs` 6.0.0 package is licensed `MIT OR Apache-2.0` and has checksum
`c3e8aa94d75141228480295a7d0e7feb620b1a5ad9f12bc40be62411e38cce4e`.
Its locked macOS normal subtree is only `dirs-sys` 0.5.0, `libc` 0.2.189, and
`option-ext` 0.2.0. Cargo also records target-specific Windows/Redox entries
under `dirs-sys`; those are not selected for Umark's macOS target. The package
already existed transitively in the locked GPUI graph, but Step 8B is the first
Umark direct dependency and exact product use; no unrelated package version
was updated.

`umark-ui` directly reuses the existing Workspace pins `serde` 1.0.229
(`derive`) and `serde_json` 1.0.151 for
`PersistedApplicationStateV1`. Those package identities were introduced and
noticed by Step 8A; Step 8B does not describe them as newly added crates.
Application state contains structural paths and Shell preferences only, never
document text, Undo, Recovery contents, clipboard, parse trees, or search
results.

No file-dialog dependency, Objective-C runtime wrapper, Tokio, async-std,
`notify`, or new permanent thread pool is added. Open File/Open Folder and
external-path drop use public APIs in the already locked GPUI dependency.

### Application-state dependency upgrade procedure

1. Review `dirs` release notes, license, MSRV, platform behavior, and complete
   normal/build tree before changing the exact pin.
2. Verify `data_dir()` still resolves the macOS Application Support boundary
   without lossy path conversion or shell-environment assumptions.
3. Update only `dirs` and its necessary lock entries; do not update GPUI,
   Comrak, Tree-sitter, Rust, or the macOS deployment target.
4. Re-run application-path, bounded-state, atomic-write, stale-generation,
   corrupt-backup, restore, and final-flush tests.
5. Confirm state JSON still excludes document text, Undo, Recovery data, and
   clipboard and that `umark-ui` performs no persistence I/O.
6. Re-run the crate-graph, Workspace, Rustdoc, FFI F1, and normal-close app
   smoke gates, then update ADR 019, `APPLICATION_STATE.md`, notices, and this
   inventory in the same commit.

## macOS cancellable-termination dependencies

Step 10A-R reuses four exact packages that already exist in the locked GPUI
macOS graph and makes them direct, target-scoped dependencies of
`umark-macos`:

```text
umark-macos [macOS only]
├── objc2 = 0.6.4                 (default features off, std)
├── objc2-app-kit = 0.3.2         (default features off)
│   ├── NSAlert
│   ├── NSApplication
│   ├── NSButton / NSControl
│   ├── NSResponder / NSView
│   └── NSWorkspace
├── objc2-foundation = 0.3.2      (default features off, NSString, std)
└── dispatch2 = 0.3.1             (default features off, std)
```

This selection deliberately matches the versions used by locked
`gpui_macos` at Zed revision
`e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`. The lock also contains older
`objc2` 0.5.2 and `objc2-app-kit` / `objc2-foundation` 0.2.2 instances for
other upstream packages; Umark must not resolve its termination bridge against
those types. Umark also avoids mixing the older `objc` / `cocoa` binding family
into the new bridge.

`objc2` provides the public Objective-C runtime access used to query the
`NSApplicationDelegate` protocol, add the missing method to the actual GPUI
delegate class, and verify method identity and encoding. `objc2-app-kit`
provides typed application termination, reply, alert, and public Finder reveal
APIs. `objc2-foundation` supplies bounded alert copy plus public file-URL,
file-manager, array, and error types used by recoverable system Trash and
Finder integration. `dispatch2` schedules the application-level handler on the
next main-queue turn so GPUI state is not re-entered from the synchronous
Objective-C callback.

All Objective-C unsafe operations stay inside `umark-macos`. No new internal
Umark dependency edge is introduced, and `umark-workspace`, `umark-document`,
and `umark-ui` gain no direct Objective-C dependency. The selected licenses
and checksums are recorded in `THIRD_PARTY_NOTICES.md`.

### Termination dependency upgrade procedure

1. Keep the four packages aligned with the locked GPUI macOS binding family;
   do not update them independently without auditing type and ABI compatibility.
2. Inspect the candidate `NSApplicationDelegate` protocol description and
   verify the actual delegate class, object identity, selector, encoding,
   return size, argument count, and existing `applicationWillTerminate:` IMP.
3. Re-run the single-process runtime installation test and the real
   `NSApplication terminate:` debug probe on Apple Silicon.
4. Exercise Menu Quit, Cmd-Q, Dock Quit, Cancel, Save All, Don't Save, save
   failure, conflict, and last-window termination.
5. Confirm the bridge and dispatched closure retain separate panic barriers,
   missing handlers fail closed, and duplicate requests cannot dispatch twice.
6. Re-run the complete locked Workspace, Rustdoc, dependency-graph, GPUI-pin,
   macOS 14, and FFI F1 gates before accepting an upgrade.

## GPUI Upgrade Procedure

1. Select one exact longbridge commit that contains both `gpui-component` and `gpui-base`.
2. Inspect that commit's root `Cargo.toml`, `Cargo.lock`, `crates/base/Cargo.toml`, and `crates/ui/Cargo.toml`.
3. Record the exact Zed commit resolved by the upstream lockfile.
4. Change the `gpui-component` and `gpui-base` revisions together in the root workspace manifest.
5. Keep Umark's Zed Git declarations byte-for-byte compatible with the longbridge declaration.
6. Update only the Zed source to the audited commit with `cargo update -p gpui --precise <full-zed-sha>`.
7. Update the machine-readable revisions in this document and the GPUI pinning ADR.
8. Run every command below and manually verify the native window and interaction.

Required checks after an update:

```bash
cargo metadata --format-version 1 --locked
cargo tree -d
cargo tree -i gpui
cargo tree -i gpui_platform
./scripts/check-gpui-revision.sh
cargo check --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -p umark-app --locked
```
