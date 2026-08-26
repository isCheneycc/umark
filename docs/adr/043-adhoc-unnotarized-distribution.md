# ADR 043: Ad-hoc Unnotarized Distribution

## Status

Accepted for the Umark 0.1 pre-release pipeline.

## Context

The formal App Bundle needs a reproducible integrity seal and real
LaunchServices/PluginKit testing before Developer ID credentials and
notarization are in scope. Treating ad-hoc signing as Apple trust, disabling
Gatekeeper, or adding broad entitlements would make the artifact less honest
and less safe.

Automated application launch also must not overwrite a developer's normal
Application Support state. On the tested macOS release, `/private/tmp` apps
can enter the LaunchServices database but are not returned by Bundle-ID
lookup.

## Decision

Sign the nested Quick Look Extension first with exactly its existing Sandbox
and user-selected read-only entitlements, then sign the main App without
entitlements. Both use identity `-`, no timestamp, no hardened runtime, and no
Developer ID. `codesign --deep` is limited to strict verification.

Gatekeeper rejection is a required, recorded result. A quarantined temporary
copy is assessed but never launched, clicked through, or stripped.

Launch and file association are tested with a disposable App beneath the
ignored repository target tree, which LaunchServices can address by Bundle
ID. The app receives an explicit absolute packaging-test Application Support
directory. Invalid relative overrides fail rather than reaching normal user
storage. PluginKit acceptance names the exact production `.appex` path.

## Consequences

The App's nested bytes and permissions are mechanically verifiable and cold/
warm Markdown opening, deduplication, one-process behavior, Recovery storage,
and native termination run in a real Bundle. The result remains unsuitable for
a frictionless downloaded first launch: users receive an explicit
unnotarized-build warning and visible override instructions.

Developer ID, hardened runtime decisions, notarization, stapling, Store
distribution, and automatic updates remain out of scope. A successful `spctl`
assessment would be unexpected and stops this pipeline for identity review.
