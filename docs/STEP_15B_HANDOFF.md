# Step 15B Handoff — Ad-hoc Signing and Installation Verification

## Scope and commit

- Step 15A: `2f409fbd3b07c97e4e659242b7bc86b43f85dc8e`.
- Subject: `build: add ad-hoc signing and installation verification`.
- Resolve the independent Step 15B SHA after checkout with:
  `git log -1 --format='%H' --grep='^build: add ad-hoc signing and installation verification$'`.

## Signature and Gatekeeper result

- Signing order: production `UmarkQuickLook.appex`, then `Umark.app`.
- App: `Signature=adhoc`, flags `adhoc`, Team Identifier not set, no Authority,
  no hardened runtime, no entitlements.
- Extension: `Signature=adhoc`, only App Sandbox and user-selected read-only;
  no network, App Group, broad directories, read-write, or debug entitlement.
- `codesign --verify --deep --strict --verbose=4`: passed.
- `spctl`: `/.../Umark.app: rejected`.
- Classification: **Expected Gatekeeper rejection for ad-hoc unnotarized
  build**.
- A separate `/tmp` copy retained its exact quarantine attribute and was also
  rejected. It was not launched, clicked through, or stripped.

## LaunchServices and application result

- `UmarkSignedAppF1`: passed.
- `UmarkInstallF1`: passed.
- LaunchServices Bundle-ID lookup resolved the disposable production Umark.app.
- Markdown UTI and Alternate Editor claim: registered; `public.text`: absent.
- Production Quick Look Extension: registered from the embedded path; Dev Host
  was not used.
- Cold Markdown open: passed with a Unicode/space filename.
- Warm Markdown open: passed.
- Same-file open deduplication: passed (`tabs=1`, then `tabs=2`, then
  `tabs=2`).
- Process instances: exactly one.
- Application Support, Recovery, temporary attachments, and state were
  isolated below the disposable test directory.
- Safe termination bridge installation: passed.
- Guarded Recovery and final application-state flush: passed.
- Apple Event quit / `open -W` result: passed; process no longer running.
- Quick Look registration while App was not running: passed.

The tested macOS 26.6.2 LaunchServices database records `/private/tmp` Apps but
does not return them for Bundle-ID lookup. The test therefore uses a removable
`target/umark-install-test.*` App rather than `/Applications`; quarantine still
uses `/tmp`. PluginKit is invoked first with the containing App and then with
its documented exact `.appex` plugin path.

## Independent verification

- `cargo test -p umark-macos --locked`: 33 passed plus the intentional
  fail-closed runtime panic probe.
- Locked Workspace check, format, Clippy and tests: passed.
- App/Extension structure, identity, arm64/minos 14.0 and dylibs: passed.
- Quick Look regression policy: `QLFinderAutoF1` remains passed with local
  image placeholders and network disabled.
- `git diff --check`: passed.

## Manual status and boundary

- Automated native App launch and termination: passed.
- Visual confirmation of final icon, window traffic lights, Editor/Preview/
  Split interaction, Finder Space preview, and Gatekeeper override UI:
  pending Step 16 manual QA.
- Physical macOS 14 execution remains pending; the tested machine is macOS
  26.6.2 while both Mach-O minimum versions are 14.0.
- No real `/Applications` App was read or overwritten.
- No Developer ID, notarization, hardened runtime, tag, public Release, push,
  DMG, Step 16, `notarytool`, or `stapler` operation was performed.
