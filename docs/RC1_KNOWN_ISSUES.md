# Umark 0.1.0 RC1/RC2 Known Issues and Release Blocks

## Publication blockers

- `macOS 14 runtime = Blocked`: no Apple Silicon macOS 14.x physical machine
  or supported VM was available. An arm64/minos-14 binary inspection does not
  replace runtime testing.
- 149 manual QA items are `Pending`. Startup item 8 is `Passed` on exact Hosted
  RC2; no other visual, mouse, menu, Chinese IME, Gatekeeper first-open,
  Finder Space, or subjective performance item has been executed.
- No manual item is `Failed`; the remaining manual gate has not been run.

These blockers prohibit a `v0.1.0` Tag and public GitHub Release. They do not
invalidate the completed automated RC1 gates.

## Test-environment limitation

On the current macOS 26.6.2 host, the system `qlmanage -p -x` command aborts
inside ExtensionFoundation with `NSInvalidArgumentException` when asked to
preview the data-based Quick Look Extension. This command is not treated as a
product oracle. The automated `QLFinderAutoF1` body gate passed; real Finder
Space behavior remains manual item 120 and is `Pending`.

## Expected v0.1 product constraints

- The App and Extension are ad-hoc signed and unnotarized. Gatekeeper may block
  first launch; the documented Control-click/System Settings override requires
  manual verification. Umark does not clear quarantine.
- Finder Quick Look receives access to the Markdown file, not arbitrary asset
  directories. A local image is therefore a safe placeholder by design. The
  full App renders accessible local images.
- Remote images are not downloaded by either the App or Quick Look.
- Source highlighting above 2 MiB uses the documented ordinary-highlighting
  fallback.
- Table and Raw HTML editing use the documented Split fallback; Raw HTML is
  inert.
- The fixed production update endpoint currently returns GitHub 404 because no
  public Release exists. Umark classifies this as `NoPublishedRelease` and does
  not install, replace, or restart itself.

## Candidate identity

The only RC1 authority is Hosted Release run `33035674685`, source commit
`f5abc789482457497fa2717a241c080b91442475`, with DMG SHA-256
`5c9d2ac3e60f8c0340686017100bc1ac311e25fd1391fe868ca942d89eb93aba`.
No Tag, GitHub Release, Developer ID signature, or notarization was created.

## Corrected startup report identity

The reported startup `.ips` has executable UUID
`F4149A49-93C5-35A3-BD33-85E61F70A391`, matching the local staging App. The
exact Hosted RC1 executable UUID is
`616B6426-1960-35BA-A856-BD6D917405F6`. After correcting the test object, the
Hosted RC1 App starts from Finder and directly with both real and isolated
Application Support, then exits normally. `docs/BLOCKED_16_STARTUP.md`
contains the retained-evidence classification and corrective identity gate.

## Current RC2 identity

The current private manual candidate is Hosted Release run `33047941779`,
source commit `46ae7656cb1b8d76db266c975a84fba03a592bcf`, Build `60`, with DMG
SHA-256 `6f4401f88a41f07ca6cf79be15159c68e0cbf0975a8adfa9876e17cace7bdde8`
and App/dSYM UUID `7C945026-5A0F-35E2-8853-0F5A25D9B9F9`. It passed the
corrected startup matrix without a new `.ips`. It remains ad-hoc,
unnotarized, private, and publication-blocked by the other 149 manual items
and the missing macOS 14 runtime.
