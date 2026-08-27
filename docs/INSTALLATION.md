# Installation and File Association

## Local staging verification

`scripts/test-installation.sh` verifies a disposable signed App copy without
writing `/Applications` or changing the user's normal Umark Application
Support state. The test:

- copies the signed Bundle below the ignored `target` tree;
- verifies the copied nested signature;
- registers the App with the system LaunchServices tool;
- registers the containing App and its exact production `.appex` with the
  public PluginKit tool;
- checks the production App and Extension identifiers, Markdown UTI and
  Extension path;
- launches a unique Unicode/space-named Markdown fixture by Bundle ID while
  Umark is not running;
- opens a second fixture in the running process;
- opens the first fixture again and proves the tab count does not grow;
- proves there is one Umark process;
- quits through Apple Events and the native safe-termination bridge; and
- proves Quick Look stays registered while the main App is not running.

The test sets `UMARK_APPLICATION_SUPPORT_DIRECTORY` to an absolute disposable
directory. Umark rejects a relative value instead of falling back to the real
user directory. The override exists for packaging integration isolation; an
ordinary Finder launch does not set it.

The tested macOS 26 LaunchServices database records an App copied under
`/private/tmp`, but `NSWorkspace` does not return that path for Bundle-ID
lookup. Therefore the addressable disposable copy lives under
`target/umark-install-test.*`, still outside `/Applications` and removed after
the test. Quarantine simulation continues to use `/tmp` because it is never
launched.

PluginKit's documented `plugin-path` operand is the `.appex`; the script also
runs the requested containing-App registration before registering that exact
nested plugin. Acceptance requires PluginKit to report the Extension beneath
the disposable production Umark.app, never the Development Host.

## User installation

Verify `Umark-v0.1.0-arm64-unnotarized.dmg` against the adjacent fixed-name
`.dmg.sha256` file before opening it. Mount the DMG, then drag Umark.app to the
DMG's Applications alias. The image is deliberately unnotarized; a checksum
match proves byte identity, not Apple trust or notarization.

Umark declares `net.daringfireball.markdown` for `.md`, `.markdown`,
`.mdown`, `.mkd`, and `.mkdn` as an Alternate Editor. It does not claim all
text files and does not silently become the default application.

Use Finder **Open With → Umark** to choose it for a Markdown file. Cold and
warm file-open events use GPUI's native application URL callback and enter the
same safe document preparation lane as Umark's Open panel.

Because this build is unnotarized, follow the visible first-launch process in
`docs/UNNOTARIZED_DISTRIBUTION.md`. Do not disable Gatekeeper globally.
Although the Bundle and Extension declare macOS 14.0 as their minimum, that
metadata is not a runtime test. Publication remains blocked until the Hosted
RC1 Artifact passes the documented minimum QA set on a real Apple Silicon
macOS 14 environment.

Workflow Artifacts use the same three DMG/SHA/manifest names as local builds.
A successful Workflow Artifact is still ad-hoc signed and unnotarized; it does
not replace checksum verification or the manual first-launch instructions.

Step 16 RC verification keeps the Hosted files under
`target/release-candidate/rc1/`. `scripts/verify-release-candidate.sh` binds
the DMG, checksum, manifest, Bundle identities, build number, signatures, and
entitlements to the exact Hosted source commit. `scripts/test-release-candidate.sh`
then uses only that DMG for a disposable install/open/folder/termination and
App-off Quick Look registration smoke. Neither script writes `/Applications`,
uses `sudo`, clears quarantine, or touches ordinary Application Support.

## Downloading through Umark

**Umark → Check for Updates…** is manual only. When an accepted newer Release
exists, Download Update writes a bounded, three-way SHA-256-verified DMG below
`~/Library/Caches/Umark/Updates/<version>/`. Open DMG delegates the explicit
action to NSWorkspace. Umark does not install or replace the current App,
restart, write `/Applications`, mount and copy, use `sudo`, or clear
quarantine. The same unnotarized first-launch instructions still apply.
