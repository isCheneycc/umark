# Ad-hoc Signing

## Umark 0.1 identity

Umark 0.1 packaging uses an ad-hoc signature. It has no Developer ID, Team
Identifier, notarization ticket, timestamp, or hardened-runtime flag. This is
an integrity seal for the staged bytes, not an Apple trust assertion.

Run `make sign-app`. The script always rebuilds the unsigned formal Bundle,
clears extended attributes only on the exact staging path, signs
`UmarkQuickLook.appex` first with the canonical Extension entitlements, and
then signs `Umark.app`. It never uses `codesign --deep` to sign. The final
`--deep --strict` operation is verification only.

Run `make verify-app` to check:

- both nested and main signatures are valid and `Signature=adhoc`;
- neither signature has an Authority, Team Identifier, or runtime flag;
- the main App has no entitlements;
- the Extension has exactly App Sandbox and user-selected read-only access;
- network, App Group, broad directory, read-write, and debug permissions are
  absent;
- Gatekeeper rejects the ad-hoc unnotarized artifact as expected; and
- a separate quarantined temporary copy retains quarantine and is also
  rejected without being opened or modified.

On the tested codesign version, requesting entitlements for a binary with none
produces zero bytes rather than an empty plist. Verification treats that exact
native result as no entitlements. Any non-empty result must be a valid empty
plist or verification fails.

The real Gatekeeper output is retained below
`target/distribution/verification/`; generated diagnostics are not release
inputs.
