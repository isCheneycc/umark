# Unnotarized Distribution

Umark 0.1 development distribution is ad-hoc signed and not notarized. macOS
Gatekeeper rejection is expected and is not converted into a false passing
assessment. Umark does not claim Developer ID, Apple notarization, hardened
runtime, or Mac App Store eligibility.

For a downloaded build, first verify the published SHA-256. Then use one of
Apple's visible first-launch override paths:

1. Control-click `Umark.app`, choose **Open**, and confirm the displayed app.
2. If macOS blocks it, open **System Settings → Privacy & Security** and choose
   **Open Anyway** for Umark.

The packaging tests never click these controls automatically and never remove
quarantine to obtain a pass. Finder/Gatekeeper visual acceptance remains a
manual Step 16 task.

As an advanced-user last resort only, quarantine can be removed from the exact
verified App after comparing its DMG SHA-256 with the published checksum. Do
not use `xattr` before checksum verification, and do not apply recursive
attribute changes to Downloads, Applications, a home directory, or another
broad path.

This limitation is resolved only by a future Developer ID and notarization
release process. It is not resolved by broad entitlements, private APIs, Full
Disk Access, disabling Gatekeeper, or silently stripping quarantine.
