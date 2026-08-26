# Step 13C Handoff: Swift Quick Look Core

## Status

Step 13C is implemented on the independent Step 13B commit:

```text
5ba6f865de1aaa2095e879875024aec0bff57ee7
feat(ffi): add Quick Look rendering payload
```

Required independent commit subject:

```text
feat(quicklook): add Swift payload and attachment core
```

Resolve the completion SHA after commit with:

```bash
git log -1 --format=%H -- docs/STEP_13C_HANDOFF.md
```

## Delivered

- Reusable eight-file Swift Core with Rust bridge, strict payload decoder,
  resolver, loader, reply factory, error page, typed errors, and fixed limits.
- ABI/schema validation, raw filesystem path representation, Data pointer/
  length input, Rust buffer copy/free, and typed body-free errors.
- Schema-v1/UTF-8/16-MiB HTML, exact unique CID, 32-entry, and NUL-free
  destination validation.
- Lexical and canonical document-directory containment with final-symlink,
  symlink-escape, directory/socket/device, and traversal rejection.
- 16-MiB one-image, 64-MiB unique total, 16,777,216-pixel, ordinary-file,
  pre/post identity, and non-animation validation.
- ImageIO-sniffed PNG/JPEG/static-WebP support with canonical Data reuse and
  isolated per-image failure.
- Public data-based HTML Quick Look reply and CID attachment construction with
  no file work in the reply closure.
- Fixed escaped Light/Dark error page without path disclosure, script, remote
  resource, or Rust details.
- Strict background command-line Core Probe; no Finder launch or HTML/body log.

## Probe coverage

The Probe covers schema drift, duplicate CID, HTML/count/NUL limits, CommonMark,
GFM, CJK, Emoji, Raw HTML, Front Matter, Tables, local/missing/traversal images,
exact 10 MiB input, invalid UTF-8, raw non-UTF8 document paths, absolute/remote/
temporary destinations, directory and symlink targets, PNG/JPEG/static WebP,
animated WebP, pixel/single/total byte limits, canonical reuse, one-image
failure isolation, exact CID reply dictionaries, UTF-8 HTML Data, escaped error
pages, and repeated Rust-buffer calls.

Accepted bounded runtime summary:

```text
QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4 bridgeCalls=101
```

## Verification

- Quick Look Core Probe: `QLCoreF1`; exit 0.
- Swift compile: version 6, warnings as errors, arm64 macOS 14 target.
- Probe Mach-O: arm64, platform macOS, minos 14.0.
- Existing payload Probe: `QLPayloadF1`.
- Existing ABI Probe: exact `F1`.
- Workspace: 1,170 tests passed, 0 failed (including the one doctest).
- Locked GPUI and internal crate graph checks, locked metadata/check/fmt/clippy,
  all three native Probe policy scans, and `git diff --check`: passed.

## Boundary result

The Core imports Foundation, CoreFoundation/Darwin file identity,
QuickLookUI, UniformTypeIdentifiers, ImageIO, and the single UmarkBridge module.
It contains no Swift Markdown parser, copied header, AppKit, GPUI, WebView,
JavaScript, network request, system logging of content, or temporary preview
file.

## Next boundary

Step 13D may place this unchanged Core behind a data-based Preview Extension,
add the Development Host and embedded arm64 static library, then prove signing,
pluginkit registration, qlmanage/Finder behavior, one-shot completion, and
warm/cold lifecycle bounds. It must not introduce a file-based HTML reply,
WebView, network access, packaging, notarization, or Step 14 benchmarking.
