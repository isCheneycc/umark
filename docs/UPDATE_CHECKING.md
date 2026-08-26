# Manual Update Checking

Umark 0.1 provides a user-initiated GitHub Release check. Choose **Umark →
Check for Updates…**. Umark never checks at launch, schedules a periodic
check, or downloads in the background without that explicit action.

## States

- **Checking** permits one request generation. Repeated actions do not create
  another request.
- **No published release** is the distinct result for GitHub `404`; it is not
  described as “up to date.”
- **Up to date** means the newest accepted release version is less than or
  equal to the running version.
- **Update available** shows bounded Release notes as inert plain text and
  offers View Release or Download Update.
- **Incompatible** identifies a release whose manifest requires a newer
  macOS version and does not offer Download Update.
- **Downloading** shows truthful byte progress when a total is known and
  otherwise remains indeterminate. Closing the dialog does not cancel the
  application-scoped download; Cancel Download is explicit.
- **Downloaded** means the DMG, manifest, and checksum agree. Open DMG asks
  NSWorkspace to open the image. Reveal in Finder only selects it.

The app does not install, replace, delete, restart, mount-and-copy, write to
`/Applications`, use `sudo`, or clear quarantine. The downloaded candidate is
still ad-hoc signed and unnotarized; follow `INSTALLATION.md`.

## Fixed production source

Production requests only:

```text
https://api.github.com/repos/isCheneycc/umark/releases/latest
```

with `Accept: application/vnd.github+json`, GitHub API version `2026-03-10`,
and `User-Agent: Umark/<current-version>`. No GitHub token, document path,
workspace path, filename, clipboard, document text, Recovery identity,
machine serial, or telemetry identifier is sent.

The running identity comes from `NSBundle.mainBundle`:
`CFBundleIdentifier`, `CFBundleShortVersionString`, and `CFBundleVersion`.
Formal bundles fail closed on a missing or malformed value. A Cargo Debug
process without the formal bundle may use an explicitly marked Development
identity based on the Workspace package version.

## Release contract

Only canonical `v<major>.<minor>.<patch>` tags are accepted. Versions use
`semver::Version`, so `0.10.0 > 0.9.0` and `1.0.0 > 0.99.99`. Drafts,
prereleases, build metadata, partial versions, non-canonical spellings, and
foreign Release pages are rejected.

For version `<version>`, the release must contain exactly:

```text
Umark-v<version>-arm64-unnotarized.dmg
Umark-v<version>-arm64-unnotarized.dmg.sha256
Umark-v<version>-arm64-unnotarized.json
```

The JSON manifest must identify Umark, arm64, macOS 14-or-later policy,
ad-hoc signing, `notarized=false`, both exact Bundle identifiers, the
Markdown UTI, exact DMG basename, a 40-character lowercase commit, and a
64-character lowercase SHA-256. Unknown JSON fields may be ignored; every
known field is strict.

The checksum record is one exact lowercase line with two spaces before the
DMG basename. Before publication, Umark requires the manifest hash, checksum
asset hash, and actual DMG hash to be identical.

## Cache and lifecycle

Verified files live below:

```text
~/Library/Caches/Umark/Updates/<version>/
```

The path is system-provided and not user-configurable. Directory components
and files are inspected without following symbolic links, writes use
create-new semantics, `.partial` files have exact device/inode cleanup
identity, and verified DMGs publish without overwrite. The DMG limit is 500
MiB. Content-Length and streamed byte counts are both enforced.

A verified same-version cache entry is reused only after refreshing and
matching the manifest/checksum identity and hashing the cached DMG. Cancel,
timeout, HTTP failure, downgrade redirect, overflow, or checksum failure
removes only the exact staged `.partial`. Application quit signals both data
and download tasks, waits for their bounded completion cleanup, and rejects
late generations. Update state is not ordinary application state and does not
participate in document autosave or Recovery.

Before the first public GitHub Release exists, the live endpoint correctly
produces **No published release**. Debug builds offer deterministic local
fixtures for all product states without publishing a tag or calling GitHub.
