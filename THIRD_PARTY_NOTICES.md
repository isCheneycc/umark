# Umark Third-Party Notices

This file records third-party software introduced directly by Umark product
crates. Cargo's locked dependency graph remains authoritative for all
transitive packages and versions. Step 4B adds exactly two direct external
dependencies to `umark-document`: `ropey` 1.6.1 and `thiserror` 2.0.20.
`thiserror-impl` 2.0.20 is the proc-macro implementation selected by the
locked `thiserror` dependency.

Step 6C adds `unicode-segmentation` 1.12.0 as a production dependency of
`umark-source-editor` (pinned exactly, default features). Step 11A reuses the
same locked package in `umark-rich-editor`; no new package identity or feature
is introduced. It powers grapheme-boundary and UAX #29 word segmentation.
Dual-licensed under MIT OR Apache-2.0.

Step 6D adds `tree-sitter` 0.26.9 (default features disabled) and
`tree-sitter-md` 0.5.3 (`parser` feature) as production dependencies of
`umark-source-editor` for the Markdown source-highlighting side pipeline.

Step 8A adds `ignore` 0.4.33 (default features disabled), `serde` 1.0.229
(`derive`), and `serde_json` 1.0.151 as direct production dependencies of
`umark-workspace`. It also reuses the existing exact `thiserror` 2.0.20 pin.
They implement ignore-aware sequential scanning, versioned restore values,
bounded JSON, and typed errors without adding GPUI, AppKit, Tokio, or a file
watcher to the Workspace Core.

Step 13B reuses the exact locked `serde` 1.0.229 (`derive`) and `serde_json`
1.0.151 packages as direct production dependencies of `umark-ffi` for the
private version-one Quick Look payload DTO and UTF-8 JSON serialization. This
adds no package identity, feature, filesystem access, or network client.

Step 8B adds `dirs` 6.0.0 as a direct production dependency of
`umark-macos`. It is used only to resolve the native per-user Application
Support directory for `Umark/state.json`. Step 8B reuses the existing exact
`serde` and `serde_json` pins for the combined application-state DTO; those are
not new package identities.

Step 10A-R makes the already locked `objc2` 0.6.4,
`objc2-app-kit` 0.3.2, `objc2-foundation` 0.3.2, and `dispatch2` 0.3.1
packages direct macOS-only dependencies of `umark-macos`. They implement the
public AppKit cancellable-termination protocol, its native confirmation alert,
next-main-queue-turn dispatch, public Foundation system Trash, and public
AppKit Finder reveal. Their package identities and transitive versions were
already present through the locked GPUI macOS backend.

Step 10C adds `notify` 8.2.0 as an exact direct production dependency of
`umark-workspace`, with default features disabled and only `macos_fsevent`
enabled. The selected macOS backend reuses locked `fsevent-sys` 4.1.0 and adds
`notify-types` 2.1.0 alongside the older versions already used by upstream
GPUI dependencies. No Tokio, async-std, or async debouncer is selected.

Step 10E makes the already locked `rustix` 1.1.4 package a direct production
dependency of `umark-workspace`, with default features disabled and only `fs`
enabled. Its safe macOS no-replace rename wrapper prevents Rename/Move from
overwriting a destination created concurrently.

Step 4C adds `quickcheck` 1.1.0 only as a development dependency of
`umark-document`, with default features disabled. It is used by tests and is
not shipped in Umark product binaries or linked through the FFI release path.

Step 14A adds `criterion` 0.8.2 only as a Workspace development dependency for
seven explicit benchmark targets. Default features are disabled and only
`cargo_bench_support` is enabled; the Plotters, Rayon, HTML-report, and async
integrations remain disabled. Criterion and its benchmark-support subtree are
not shipped in Umark, linked into the FFI static library, or included in the
Quick Look Extension.

Step 14C adds no third-party software, package identity, Cargo feature, Swift
framework, or license obligation. Its release gates and deterministic soak
reuse only the locked Step 14A benchmark/test graph and platform tools already
documented here.

Step 15E adds exact `semver` 1.0.28 as a direct production dependency of
`umark-app`, with default features disabled and only `std` enabled. It parses
and orders canonical stable release versions. The macOS adapter also makes the
already locked `block2` 0.6.2 package a direct target-scoped dependency so its
public NSURLSession completion blocks have an explicit dependency edge. No new
TLS, HTTP-client, async-runtime, WebView, or Quick Look network dependency is
introduced.

Step 4D adds `sha2` 0.10.9 as a production dependency of `umark-document` for
SHA-256 file revisions and Recovery integrity checks. Optional assembly is not
enabled.

Step 5B adds `comrak` 0.54.0 as a production dependency of
`umark-markdown`, with all Comrak default features disabled. The parser is
licensed under BSD-2-Clause; its exact normal/build dependency inventory and
license expressions are recorded below.

The separately resolved `ropey` 2.0.0-beta.1 package is an existing upstream
GPUI dependency. Step 4B does not select it for Umark's document model and
does not change its version or source.

## semver 1.0.28

- Package: `semver`
- Version: `1.0.28`
- Role: production canonical release-version parsing and ordering
- Default features: disabled
- Enabled feature: `std`
- Source: `https://crates.io/crates/semver/1.0.28`
- Repository: `https://github.com/dtolnay/semver`
- SPDX license expression: `MIT OR Apache-2.0`
- Selected license: `MIT`
- Cargo checksum: `8a7852d02fc848982e0c167ef163aaff9cd91dc640ba85e263cb1ce46fae51cd`

## block2 0.6.2

- Package: `block2`
- Version: `0.6.2`
- Role: direct macOS-only public NSURLSession completion-block boundary
- Package identity: already present in the locked GPUI macOS graph
- Source: `https://crates.io/crates/block2/0.6.2`
- Repository: `https://github.com/madsmtm/objc2`
- SPDX license expression: `MIT`
- Selected license: `MIT`
- Cargo checksum: `cdeb9d870516001442e364c5220d3574d2da8dc765554b4a617230d33fa58ef5`

## criterion 0.8.2

- Package: `criterion`
- Version: `0.8.2`
- Role: development-only statistical benchmark harness
- Default features: disabled
- Enabled feature: `cargo_bench_support`
- Source: `https://crates.io/crates/criterion/0.8.2`
- Repository: `https://github.com/criterion-rs/criterion.rs`
- Authors: Jorge Aparicio, Brook Heisler, and contributors
- SPDX license expression: `Apache-2.0 OR MIT`
- Selected license: `MIT`
- Rust version: `1.86`
- Cargo checksum: `950046b2aa2492f9a536f5f4f9a3de7b9e2476e575e05bd6c333371add4d98f3`

Umark uses Criterion only through `cargo bench`. Raw estimates remain under
the ignored `target/performance-results/` tree and are never production
telemetry. Its direct support packages selected by the locked development
graph include `anes`, `cast`, `ciborium`, `clap`, `criterion-plot`,
`itertools`, `num-traits`, `oorandom`, `page_size`, `regex`, `serde`,
`serde_json`, `tinytemplate`, and `walkdir`; no production dependency edge is
created. Umark distributes Criterion under the MIT option. The complete
standard MIT text reproduced later in this notice applies, and the upstream
`LICENSE-MIT` and `LICENSE-APACHE` files remain authoritative.

## notify 8.2.0

- Package: `notify`
- Version: `8.2.0`
- Role: native filesystem-event adapter inside `umark-workspace`
- Default features: disabled
- Enabled feature: `macos_fsevent`
- Source: `https://crates.io/crates/notify/8.2.0`
- Repository: `https://github.com/notify-rs/notify.git`
- Authors: Félix Saparelli, Daniel Faust, Aron Heinecke, and contributors
- SPDX license expression: `CC0-1.0`
- Rust version: `1.77`
- Cargo checksum: `4d3d07927151ff8575b7087f245456e549fea62edf0ec4e565a5ee50c8402bc3`

Umark uses Notify only behind the renderer-neutral Workspace watcher service.
Its native callback sends bounded path/event messages and performs no file
read, hashing, UTF-8 decoding, or document mutation. On macOS the selected
normal path is `notify-types` 2.1.0 and `fsevent-sys` 4.1.0 plus already locked
common packages. Crossbeam/flume channel features and all async runtimes are
disabled.

The complete Creative Commons CC0 1.0 Universal legal code distributed
upstream as `LICENSE-CC0` remains authoritative. CC0 imposes no attribution
notice requirement; this inventory retains the exact package identity, SPDX
expression, checksum, and source so the shipped dependency remains auditable.

## rustix 1.1.4

- Package: `rustix`
- Version: `1.1.4`
- Role: stable no-follow directory-handle operations and atomic no-replace
  Rename/Move in `umark-workspace`
- Default features: disabled
- Enabled feature: `fs`
- Source: `https://crates.io/crates/rustix/1.1.4`
- Repository: `https://github.com/bytecodealliance/rustix`
- Authors: Dan Gohman and Jakub Konka
- SPDX license expression: `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT`
- Selected license: `MIT`
- Rust version: `1.63`
- Cargo checksum: `b6fe4565b9518b83ef4f91bb47ce29620ca828bd32cb7e408f0062e9930ba190`

Umark enables only the filesystem API. It opens the canonical Workspace root
and descendants component-by-component with stable `openat` descriptors and
no symlink following, uses relative `openat`/`mkdirat` for creation, and calls
`renameat_with(RenameFlags::NOREPLACE)` for Rename/Move; on macOS the latter
uses public `renameatx_np(RENAME_EXCL)`. Device/inode checks bind the selected
root and post-commit destination identity. There is no preflight-plus-
overwrite fallback and no copy-and-remove cross-volume behavior. The package
and its selected macOS support crates were already present in the locked
dependency graph before Step 10E, so this direct use adds no new package
identity.

Umark distributes Rustix under the MIT option. The complete standard MIT text
reproduced later in this notice applies; upstream `COPYRIGHT`, `LICENSE-MIT`,
`LICENSE-APACHE`, and `LICENSE-Apache-2.0_WITH_LLVM-exception` remain
authoritative.

## notify-types 2.1.0

- Package: `notify-types`
- Version: `2.1.0`
- Role: event value types selected by Notify 8.2.0
- Source: `https://crates.io/crates/notify-types/2.1.0`
- Repository: `https://github.com/notify-rs/notify.git`
- Author: Daniel Faust and Notify contributors
- SPDX license expression: `MIT OR Apache-2.0`
- Selected license: `MIT`
- Rust version: `1.85`
- Cargo checksum: `42b8cfee0e339a0337359f3c88165702ac6e600dc01c0cc9579a92d62b08477a`

Umark distributes `notify-types` under the MIT option. Its copyright notice is
`Copyright (c) 2023 Notify Contributors`; the complete standard MIT license
text is reproduced later in this file and the upstream `LICENSE-MIT` remains
authoritative.

## fsevent-sys 4.1.0

- Package: `fsevent-sys`
- Version: `4.1.0`
- Role: macOS FSEvents binding selected by Notify's `macos_fsevent` feature
- Source: `https://crates.io/crates/fsevent-sys/4.1.0`
- Repository: `https://github.com/octplane/fsevent-rust/tree/master/fsevent-sys`
- Author: Pierre Baillet and contributors
- SPDX license expression: `MIT`
- Cargo checksum: `76ee7a02da4d231650c7cea31349b889be2f45ddb3ef3032d2ec8185f6313fd2`

This package identity already existed in the locked GPUI dependency graph;
Step 10C reaches it through Notify 8.2.0 without changing its version. Its MIT
notice is:

```text
The MIT License (MIT)

Copyright (c) 2015 Pierre Baillet

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## dirs 6.0.0

- Package: `dirs`
- Version: `6.0.0`
- Role: resolve the macOS per-user Application Support directory in
  `umark-macos`
- Source: `https://crates.io/crates/dirs/6.0.0`
- Repository: `https://github.com/dirs-dev/dirs-rs`
- Authors: dirs-rs contributors
- SPDX license expression: `MIT OR Apache-2.0`
- Selected license: `MIT`
- Cargo checksum: `c3e8aa94d75141228480295a7d0e7feb620b1a5ad9f12bc40be62411e38cce4e`

Umark calls only `dirs::data_dir()` to locate
`~/Library/Application Support` and appends the product-owned `Umark` and
`state.json` path components. It does not use the crate for file reads,
writes, directory creation, or policy. The exact locked macOS normal subtree
is `dirs-sys` 0.5.0, `libc` 0.2.189, and `option-ext` 0.2.0. These package
identities were already present transitively in the locked Workspace graph;
Step 8B creates the first direct Umark product edge without changing their
versions.

The complete MIT license text selected for `dirs` is the standard text already
reproduced below for Umark's other MIT-selected dependencies. The upstream
`LICENSE-MIT` and `LICENSE-APACHE` files remain authoritative.

## objc2 0.6.4

- Package: `objc2`
- Version: `0.6.4`
- Role: typed Objective-C runtime objects plus the narrow runtime installation
  boundary used by `umark-macos`
- Default features: disabled
- Enabled feature: `std`
- Source: `https://crates.io/crates/objc2/0.6.4`
- Repository: `https://github.com/madsmtm/objc2`
- Author: Mads Marquart and contributors
- SPDX license expression: `MIT`
- Selected license: `MIT`
- Cargo checksum: `3a12a8ed07aefc768292f076dc3ac8c48f3781c8f2d5851dd3d98950e8c5a89f`

Umark uses public Objective-C runtime functions to read the actual application
delegate class, obtain the protocol method description, install exactly one
documented delegate method, and verify the resulting ABI. No delegate proxy,
method swizzle, or private AppKit API is used.

## objc2-app-kit 0.3.2

- Package: `objc2-app-kit`
- Version: `0.3.2`
- Role: typed `NSApplication`, termination reply, `NSAlert`, and public Finder
  reveal APIs
- Default features: disabled
- Enabled features: `NSAlert`, `NSApplication`, `NSButton`, `NSControl`,
  `NSResponder`, `NSView`, `NSWorkspace`
- Source: `https://crates.io/crates/objc2-app-kit/0.3.2`
- Repository: `https://github.com/madsmtm/objc2`
- SPDX license expression: `Zlib OR Apache-2.0 OR MIT`
- Selected license: `MIT`
- Cargo checksum: `d49e936b501e5c5bf01fda3a9452ff86dc3ea98ad5f283e1455153142d97518c`

The binding supplies named `NSTerminateCancel`, `NSTerminateNow`, and
`NSTerminateLater` equivalents and named native-alert responses, so raw AppKit
integer constants do not enter Umark application policy. Step 10E also uses
the public `NSWorkspace` selection API; no private Finder integration is used.

## objc2-foundation 0.3.2

- Package: `objc2-foundation`
- Version: `0.3.2`
- Role: bounded native strings and public file-manager/file-URL types in the
  macOS adapter
- Default features: disabled
- Enabled features: `NSString`, `std`
- Source: `https://crates.io/crates/objc2-foundation/0.3.2`
- Repository: `https://github.com/madsmtm/objc2`
- SPDX license expression: `MIT`
- Selected license: `MIT`
- Cargo checksum: `e3e0adef53c21f888deb4fa59fc59f7eb17404926ee8a6f59f5df0fd7f9f3272`

Alert message, informative text, button labels, and filesystem paths for
system Trash/Finder integration cross this boundary. Document contents never
enter an `NSString` through these adapters.

## dispatch2 0.3.1

- Package: `dispatch2`
- Version: `0.3.1`
- Role: schedule the Umark termination request after the synchronous AppKit
  delegate callback returns
- Default features: disabled
- Enabled feature: `std`
- Source: `https://crates.io/crates/dispatch2/0.3.1`
- Repository: `https://github.com/madsmtm/objc2`
- Authors: Mads Marquart, Mary, and contributors
- SPDX license expression: `Zlib OR Apache-2.0 OR MIT`
- Selected license: `MIT`
- Cargo checksum: `1e0e367e4e7da84520dedcac1901e4da967309406d1e51017ae1abfb97adbd38`

The dispatched closure has its own Rust panic barrier in addition to the
Objective-C callback barrier. A panic therefore cannot cross dispatch's C ABI
or leave an `NSTerminateLater` request without a fail-closed reply.

## ignore 0.4.33

- Package: `ignore`
- Version: `0.4.33`
- Role: sequential ignore-aware Workspace directory walking
- Default features: disabled
- Source: `https://crates.io/crates/ignore/0.4.33`
- Repository: `https://github.com/BurntSushi/ripgrep/tree/master/crates/ignore`
- Author: Andrew Gallant and contributors
- SPDX license expression: `Unlicense OR MIT`
- Selected license: `MIT`
- Declared MSRV: `1.88`
- Cargo checksum: `00b69833ed729dc5aa7d19541d96d6cf8e9137194207a04916d658e43168402f`

Umark uses `ignore` for `.gitignore`, `.ignore`, Git exclude, hidden-file, and
directory-walk semantics. Descendant symlinks are not followed, and the
blocking walker is scheduled by the caller rather than by a crate-owned async
runtime or permanent thread pool. Its selected normal subtree contains
`crossbeam-deque`, `globset`, `log`, `memchr`, `regex-automata`, `same-file`,
`walkdir`, and target-specific `winapi-util`; the lockfile is authoritative
for their exact versions and license metadata.

## serde 1.0.229

- Package: `serde`
- Version: `1.0.229`
- Role: derived serialization for versioned Workspace Restore DTOs
- Enabled feature: `derive`
- Source: `https://crates.io/crates/serde/1.0.229`
- Repository: `https://github.com/serde-rs/serde`
- Author: David Tolnay and Serde contributors
- SPDX license expression: `MIT OR Apache-2.0`
- Selected license: `MIT`
- Cargo checksum: `4148590afebada386688f18773da617792bf2ef03ffc1e4cbd2b1d45b023e0ba`

The locked derive path also selects `serde_core` 1.0.229 and `serde_derive`
1.0.229 under the same `MIT OR Apache-2.0` licensing family. Serde is used
only for state values; renderer and filesystem-handle types are not
serialized.

## serde_json 1.0.151

- Package: `serde_json`
- Version: `1.0.151`
- Role: bounded Workspace Restore V1 JSON encode/decode
- Source: `https://crates.io/crates/serde_json/1.0.151`
- Repository: `https://github.com/serde-rs/json`
- Author: David Tolnay and serde_json contributors
- SPDX license expression: `MIT OR Apache-2.0`
- Selected license: `MIT`
- Cargo checksum: `c841b55ecdae098c80dcae9cf767f6f8a0c2cdb3416bbef72181df4d0fe73f14`

Workspace JSON contains paths and structural restore intent only. It contains
no document text, Undo, Recovery payload, clipboard, or renderer state.
Application Support path selection and atomic writes are outside Step 8A.

## Comrak 0.54.0

- Package: `comrak`
- Version: `0.54.0`
- Role: CommonMark 0.31.2 and GFM parsing inside `umark-markdown`
- Default features: disabled
- Source: `https://crates.io/crates/comrak/0.54.0`
- Repository: `https://github.com/kivikakk/comrak`
- Authors: Comrak contributors
- SPDX license expression: `BSD-2-Clause`
- Upstream license file: `COPYING`
- Cargo checksum: `0d5910408554659ed848ff469e67ec83b30f179e72cec286cfdae64d1616f466`

The BSD-2-Clause notice for Comrak follows:

```text
Copyright (c) 2017–2025, Comrak contributors

All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

    * Redistributions of source code must retain the above copyright
      notice, this list of conditions and the following disclaimer.

    * Redistributions in binary form must reproduce the above
      copyright notice, this list of conditions and the following
      disclaimer in the documentation and/or other materials provided
      with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

Comrak's distributed `COPYING` file additionally preserves notices for code
derived from cmark-gfm, cmark, Houdini, utf8proc, CommonMark fixtures, and
related upstream components. That upstream file remains authoritative for
those embedded-source attributions.

### Comrak normal/build transitive inventory

This table is the exact subtree reported by:

```bash
cargo tree -p umark-markdown --locked --edges normal,build
```

“Build” means a Comrak build dependency; the remaining rows are normal parser
dependencies. A package marked “existing” already had the same version in
Umark's lockfile before Step 5B, but it is listed because Comrak now also
reaches it.

| Package | Version | Edge | SPDX/license expression | Lock effect |
|---|---:|---|---|---|
| `caseless` | 0.2.2 | normal | `MIT` | new |
| `unicode-normalization` | 0.1.25 | normal | `MIT OR Apache-2.0` | new |
| `tinyvec` | 1.12.0 | normal | `Zlib OR Apache-2.0 OR MIT` | existing |
| `tinyvec_macros` | 0.1.1 | normal | `MIT OR Apache-2.0 OR Zlib` | existing |
| `finl_unicode` | 1.4.0 | normal | `(MIT OR Apache-2.0) AND Unicode-DFS-2016` | new |
| `jetscii` | 0.5.3 | normal | `MIT OR Apache-2.0` | new |
| `phf` | 0.13.1 | normal | `MIT` | existing |
| `phf_shared` | 0.13.1 | normal/build | `MIT` | existing |
| `siphasher` | 1.0.3 | normal/build | `MIT OR Apache-2.0` | existing |
| `rustc-hash` | 2.1.3 | normal | `Apache-2.0 OR MIT` | existing |
| `smallvec` | 1.15.2 | normal | `MIT OR Apache-2.0` | existing |
| `typed-arena` | 2.0.2 | normal | `MIT` | new |
| `entities` | 1.0.1 | build | `MIT` | new |
| `phf_codegen` | 0.13.1 | build | `MIT` | new |
| `phf_generator` | 0.13.1 | build | `MIT` | existing |
| `fastrand` | 2.5.0 | build | `Apache-2.0 OR MIT` | existing |

`Cargo.lock` is authoritative for registry checksums and the complete
Workspace graph. Comrak's disabled default feature family means the Markdown
core does not select `cli`, `clap`, `bon`, `syntect`, Oniguruma, `xdg`, or any
async-runtime dependency.

## Ropey 1.6.1

- Package: `ropey`
- Version: `1.6.1`
- Source: `https://crates.io/crates/ropey/1.6.1`
- Repository: `https://github.com/cessen/ropey`
- Author: Nathan Vegdahl
- License expression: `MIT`
- Cargo checksum: `93411e420bcd1a75ddd1dc3caf18c23155eda2c090631a85af21ba19e97093b5`

The complete license notice distributed with Ropey 1.6.1 follows:

```text
Copyright (c) 2017 Nathan Vegdahl

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
of the Software, and to permit persons to whom the Software is furnished to do
so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## unicode-segmentation 1.12.0

- Package: `unicode-segmentation`
- Version: 1.12.0 (locked exactly in `Cargo.toml` and `Cargo.lock`)
- License: MIT OR Apache-2.0
- Copyright: Copyright (c) 2015 The unicode-segmentation Project Developers
- Usage: Extended Grapheme Cluster and word-boundary segmentation inside the
  Source Editor boundary engine and Rich Editor's independent visual-input
  boundary engine. Both consume the same exact locked package and neither
  exposes its types through a public Umark boundary.

## tree-sitter 0.26.9 / tree-sitter-md 0.5.3

- Packages: `tree-sitter`, `tree-sitter-md`
- Versions: locked exactly (0.26.9 / 0.5.3); md uses the `parser` feature
- License: MIT
- Copyright: Copyright (c) 2014-present, the Tree-sitter authors;
  Copyright (c) 2022 MDeiml (tree-sitter-markdown)
- Usage: Markdown block + inline grammars and the official highlight queries
  for the Source Editor's source-coloring pipeline only.

## thiserror 2.0.20

- Package: `thiserror`
- Version: `2.0.20`
- Source: `https://crates.io/crates/thiserror/2.0.20`
- Repository: `https://github.com/dtolnay/thiserror`
- Author: David Tolnay
- SPDX license expression: `MIT OR Apache-2.0`
- Upstream license files: `LICENSE-MIT`, `LICENSE-APACHE`
- Cargo checksum: `ec86235f5fcc2a73650310756d2ac5b138a5780bbbdfae3eeccec992c435ba4f`

## thiserror-impl 2.0.20

- Package: `thiserror-impl`
- Version: `2.0.20`
- Role: proc-macro implementation detail of `thiserror`
- Source: `https://crates.io/crates/thiserror-impl/2.0.20`
- Repository: `https://github.com/dtolnay/thiserror`
- Author: David Tolnay
- SPDX license expression: `MIT OR Apache-2.0`
- Upstream license files: `LICENSE-MIT`, `LICENSE-APACHE`
- Cargo checksum: `bc04cd3e1236dd4a98afca4569f2deb3f120e5422a4023be2cb683f8486292af`

Umark distributes `thiserror` and `thiserror-impl` under the MIT option of
their `MIT OR Apache-2.0` license expression. Their complete `LICENSE-MIT`
text follows:

```text
Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## SHA-2 0.10.9

- Package: `sha2`
- Version: `0.10.9`
- Role: SHA-256 file revisions and Recovery integrity checks
- Source: `https://crates.io/crates/sha2/0.10.9`
- Repository: `https://github.com/RustCrypto/hashes`
- Authors: RustCrypto Developers
- SPDX license expression: `MIT OR Apache-2.0`
- Selected license: `MIT`
- Optional assembly feature: disabled
- Cargo checksum: `a7507d819769d01a365ab707794a4084392c824f54a7a6a7862f8c3d0892b283`

Umark distributes SHA-2 0.10.9 under the MIT option of its
`MIT OR Apache-2.0` license expression. Its complete `LICENSE-MIT` text follows:

```text
Copyright (c) 2006-2009 Graydon Hoare
Copyright (c) 2009-2013 Mozilla Foundation
Copyright (c) 2016 Artyom Pavlov

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## QuickCheck 1.1.0 (test-only)

- Package: `quickcheck`
- Version: `1.1.0`
- Role: property-testing development dependency; not shipped
- Default features: disabled
- Source: `https://crates.io/crates/quickcheck/1.1.0`
- Repository: `https://github.com/BurntSushi/quickcheck`
- Author: Andrew Gallant
- SPDX license expression: `Unlicense OR MIT`
- Selected license: `MIT`
- Upstream license file: `LICENSE-MIT`
- Cargo checksum: `95c589f335db0f6aaa168a7cd27b1fc6920f5e1470c804f814d9cd6e62a0f70b`

Umark uses QuickCheck 1.1.0 under the MIT option of its
`Unlicense OR MIT` license expression. Its complete `LICENSE-MIT` text follows:

```text
The MIT License (MIT)

Copyright (c) 2015 Andrew Gallant

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```
