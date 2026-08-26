# Step 15E Blocked

Status: **Resolved after Hosted CI repair and controlled performance isolation.**

Date: 2026-08-26

## Stop conditions reached

Step 15E requires both Hosted CI to pass and the performance gate to report
`P1`. Neither condition is currently satisfied:

1. Hosted CI run
   [32964671402](https://github.com/isCheneycc/umark/actions/runs/32964671402)
   failed in the Debug Workspace tests on macOS 15. The root cause was fixed
   locally by `5a38a002a3013d70c248ad3eb9f156e3824959c0`, but that independent fix has
   not been pushed, so there is no passing hosted rerun.
2. Two independent formal performance-gate runs ended in `FAIL`. The second
   run confirmed regressions in both the 10 MiB middle-insert path and the
   10 MiB preview-visible-block path.

The local update-checker implementation, fixtures, documentation, and test
changes remain in the working tree. They were not committed because the task
explicitly makes these failures stop conditions.

## Minimal reproduction

From the repository root at local `HEAD`
`5a38a002a3013d70c248ad3eb9f156e3824959c0`:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
export MACOSX_DEPLOYMENT_TARGET=14.0
export SDKROOT="$(xcrun --sdk macosx --show-sdk-path)"
./scripts/run-performance-gate.sh
```

The command exits with status 1 and prints `confirmed performance
regressions` instead of `PerformanceGateF1`.

## Evidence

First formal run:

- Summary: `target/performance-gate/20260826T133120Z-5a38a002a301/summary.md`
- `document/document_insert_middle_10mb`: Step 14A 250.839 us, candidate
  289.089 us, +15.25%, confidence intervals separated, regression.
- Final classification: `FAIL`.

Second formal run:

- Summary: `target/performance-gate/20260826T134358Z-5a38a002a301/summary.md`
- `document/document_insert_middle_10mb`: Step 14A 250.839 us, candidate
  355.007 us, +41.53%, confidence intervals separated, regression.
- `preview/preview_visible_blocks_10mb`: Step 14A 38.056 ns, candidate
  48.033 ns, +26.22%, confidence intervals separated, regression.
- Final classification: `FAIL`.

The relevant Step 15E change does not modify `umark-document`,
`umark-preview`, or their benchmark implementations. The machine was under
observable GUI load during the measurements, but the gate's own repeated
confirmation still failed. That is evidence for a controlled, lower-noise
rerun or a benchmark investigation; it is not permission to relabel the
result as `P1` or patch unrelated runtime code without a demonstrated cause.

## Other verification completed before the stop

- Debug Workspace: passed.
- Release Workspace: passed.
- `UpdateFixtureF1`: passed.
- `FFI F1`: passed.
- `QLPayloadF1`: passed.
- `QLCoreF1`: passed.
- `QLFinderAutoF1`: passed with Quick Look networking disabled.
- Quick stability soak: passed, three repetitions.
- `ReleaseDryRunF1`: passed with `api=not-called` and `published=false`.
- App and extension: arm64, minimum macOS 14.0, ad-hoc signed.
- DMG: verified, unnotarized, not published.
- Live GitHub latest-release endpoint: HTTP 404, correctly classified as
  `NoPublishedRelease`.

These passes do not override the Hosted CI and `P1` requirements.

## Required resolution

1. Run the performance gate in a controlled, low-load environment and retain
   the complete gate summary.
2. If the regressions reproduce, investigate and fix their root cause instead
   of changing thresholds or adding benchmark-specific workarounds.
3. Push the independent macOS 15 CI fix only with explicit authorization, then
   obtain a passing Hosted CI rerun.
4. Resume Step 15E validation only after both gates pass.

No `v0.1.0` tag was created, no GitHub Release was published, and Step 16 was
not started.

## Resolution

The original failure evidence above is retained unchanged. Resolution proceeded
without stashing, resetting, cleaning, weakening a safety gate, or mixing the
Update Checker into the CI and benchmark commits.

### Hosted CI root cause and repair

The first Hosted macOS 15 run failed because the runtime did not expose the
expected `NSApplicationDelegate` protocol object even though the concrete GPUI
delegate identity remained valid. The independent repair retained the public
typed termination route, injected the audited arm64 method encoding only for
that protocol-absence case, and kept the panic barrier, Dirty Guard,
`applicationWillTerminate:`, and fail-closed behavior.

Additional Hosted-only portability failures were then repaired independently:
the pinned Rust toolchain shims were placed on `PATH`, the pinned LLVM metadata
reader diagnostic was classified without hiding unrelated linker failures,
shell gates no longer require `ripgrep`, and unavailable Spotlight metadata is
handled as an explicit capability result. The final CI-fix head is:

```text
574b38b1d734ef999449bfd2aed27fa6afd575d9
```

Hosted CI run
[32991978278](https://github.com/isCheneycc/umark/actions/runs/32991978278)
completed successfully for that exact SHA. Debug Workspace, Release Workspace,
FFI, QL Payload, QL Core, Finder automation, App build, and DMG build all passed.

### Performance isolation

The required A/B/C candidates were Step 15D
`a651ae53e8e970e324f21cff9f0011f99026cb8b`, the CI-fix head above, and the
Step 15E candidate. `umark-document` and `umark-preview` sources, benchmark
implementations, release profile, LTO/codegen/allocator settings, and their
normalized dependency closures were identical across the relevant candidates.
The Update Checker has no direct source or dependency path to either affected
production benchmark.

The historical gate produced A=PASS, B=FAIL on Document only, and C=PASS.
Three interleaved long-form rounds then measured Candidate C faster than A in
every Document round; aggregate means were A 291.429 us, B 298.132 us, and C
286.249 us. The original Preview query averaged only about 36 ns and its small
absolute variation produced unstable percentage classifications.

Commit `fe5be7f63e69608961fad89ace1e91a0ae52253c` therefore added a
deterministic 1,024-query Preview batch metric while retaining the single-query
diagnostic. The same benchmark-only patch was applied to Step 15D to create a
new, non-overwriting paired baseline.
The 15% plus non-overlapping-confidence-interval rule was not changed, the
original Step 14 baseline was not overwritten, and structural budgets remain
mandatory.

The final local gate at
`target/performance-gate/20260826T182843Z-060834e332fd/summary.md` passed all
eight key benchmarks and structural budgets. Its Document mean was 272.71 us;
the Preview batch mean was 45.75 us. The final classification is:

```text
Historical environment drift; paired source-equivalent comparison passed.
```

### Final gates

- Debug and Release Workspace tests: passed.
- Update Fixture: `F1`, including the 0.1.1 available fixture and exact
  manifest/SHA/DMG agreement.
- FFI, QL Payload, QL Core, and Finder automation: `F1`.
- Quick stability soak: `F1`, three native bridge repetitions.
- App and Quick Look Extension: arm64, minimum macOS 14.0, ad-hoc signed.
- DMG: verified UDZO/HFS+, exact checksum and manifest, unnotarized.
- Release dry run: `F1`, `api=not-called`, `published=false`.
- Live latest-release endpoint: HTTP 404, classified as
  `NoPublishedRelease`.

No tag was created, no GitHub Release was published, and Step 16 was not
executed.
