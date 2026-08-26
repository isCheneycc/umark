# Quick Look Testing

## Automated gate

Use the locked environment:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"

./scripts/test-ffi-spike.sh
./scripts/test-quicklook-payload.sh
./scripts/test-quicklook-core-probe.sh
./scripts/test-quicklook.sh
```

Expected bounded summaries are:

```text
F1
QLPayloadF1
QLCoreF1 fixtures=7 imageTypes=3 isolatedFailures=4 bridgeCalls=101
QLFinderAutoF1 body=passed localImages=placeholder network=disabled ...
```

`test-quicklook.sh` builds and tests the Xcode project, rebuilds a normal signed
product after test-only entitlement injection, then audits final plists,
entitlements, architecture, deployment target, linked frameworks, Rust
symbols, Bundle fixtures, forbidden APIs, and registration state.

The UTI gate always requires `UniformTypeIdentifiers` to resolve `.md` as
`net.daringfireball.markdown`. Spotlight is an additional environment probe:
a real nonmatching `kMDItemContentType` fails, while an explicit `mdls`
failure or `(null)` from an unindexed Hosted CI checkout is reported as
`spotlight=unavailable`. It is never reported as verified in that case.

Swift Extension tests cover:

- exact Markdown UTI;
- exact 10 MiB Markdown and one-byte-over rejection;
- symlinked Markdown rejection;
- background Rust bridge and data reply;
- remote image nonattachment;
- Cocoa 257 and POSIX permission classification;
- escaped Finder local-image placeholder without destination, absolute path,
  or raw sandbox error;
- multiple inaccessible images in one successful reply;
- bounded attachment failure count;
- Bundle PNG/JPEG/static-WebP decode and exact CID attachment mapping;
- fixed escaped error page.

## Build and register

```bash
./scripts/build-quicklook.sh
./scripts/register-quicklook-dev.sh
pluginkit -m -A -D -i io.umark.quicklook.devhost.preview
```

The development output stays under `target/quicklook-dev`. Registration does
not install the Host in `/Applications`. To unregister explicitly:

```bash
./scripts/unregister-quicklook-dev.sh
```

## Finder acceptance

1. Ensure the Umark application is not running.
2. Select `resources/quicklook/finder-qa.md` in Finder.
3. Press Space.
4. Verify the following without using `qlmanage` as a substitute:

| Check | Expected |
|---|---|
| Paragraph, H1-H6 | Rendered |
| Chinese, Emoji | Preserved |
| Bold, Italic, Strike, Inline Code | Rendered |
| Lists, nested lists, tasks, quote | Rendered |
| Code block, long code | Inert and bounded |
| GFM table and alignment | Rendered |
| Raw HTML | Escaped; never executes |
| Front Matter | Hidden |
| Mermaid | Unsupported source fallback |
| Local PNG/JPEG/WebP references | Safe placeholders by design |
| Missing image | Missing placeholder |
| Traversal image | Rejected placeholder |
| Remote image | Not loaded; no network |
| Long link | Safe wrapping |
| App not running | Preview still succeeds |

The local-image result must be reported as `Safe placeholder — by design`, not
as local PNG/JPEG/WebP rendering support.

Test Light and Dark appearance when the UI environment permits changing the
system appearance. If either appearance is not exercised, record it as manual
pending rather than inferring it from CSS.

For an exact 10 MiB Finder fixture, the extension must complete without a
crash or unbounded allocation and must show the renderer's explicit truncation
notice. A truly macOS 14 machine remains Release QA; arm64/minos 14.0 metadata
on a newer host is not a macOS 14 runtime claim.

## Bounded diagnostics

The extension logs only lifecycle counts and stable reason/disposition names.
It never logs Markdown, HTML, paths, NSError descriptions, or image bytes.
Example:

```text
Preview completed attachments=0 failures=4 ... dispositions=missing=1,unavailableInFinderSandbox=3
```

`attachments=0` is a successful Finder result when all local image references
are unavailable inside its sandbox.
