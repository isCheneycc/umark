# Umark Implementation Status

## Current milestone

M0 — Step 16C-V1G/V2B-1 interaction intent and fenced-code geometry —
**automated implementation verification and paired source-map attribution
complete; Build 72 was superseded after user QA exposed pointer-triggered
viewport movement, the root-cause follow-up is verified, and the exact Build
74 local successor is ready; user validation remains the completion boundary**

## Outcome

> **Step 16C-V1G separates semantic misses from unsupported structures, so a
> normal Rich single click cannot change the document mode. Mounted exact-row
> geometry handles List Item whitespace and deepest nesting; unsupported
> Table/Raw/Mermaid requires double click or an explicit command. Step
> 16C-V2B-1 gives Rich and Native Preview one validated fenced-code geometry:
> 20 px outer margins, 16 px horizontal inner padding, 14/16 px body vertical
> padding, 10/12 px badge offsets, and one radius. Paint, scroll, caret,
> selection, hit testing, and IME consume final mounted geometry. Finder Quick
> Look CSS, Markdown semantics, one-buffer ownership, thresholds, and release
> state remain unchanged. Interleaved A/B resolves the prior source-map timing
> concern as environment drift: B is +3.01% versus contemporaneous A, below the
> unchanged 15% threshold. User QA then showed that clicking from a visible
> paragraph into a visible fenced-code line repositioned the viewport. The
> pointer path now uses zero-delta `EnsureVisible` instead of pinning the caret
> with `PreserveViewport`; explicit programmatic and Outline policies remain
> distinct. Build 72 is superseded; exact Build 74 is ready and remains
> user-manual. No Hosted RC3, Tag, Release, or Step 16D is included.**

The current contracts and independent handoffs are recorded in
`docs/RICH_EDITOR_ACTIVATION.md`, `docs/MARKDOWN_BLOCK_GEOMETRY.md`,
`docs/STEP_16C_V1G_HANDOFF.md`, and
`docs/STEP_16C_V2B_1_HANDOFF.md`. The performance attribution is recorded in
`docs/PERFORMANCE_REGRESSION_V2A.md`; the user-reported viewport follow-up is
recorded in `docs/STEP_16C_V2B_1_SCROLL_FOLLOWUP.md`.

The V1F/V2A record below remains accepted history.

> **Step 16C-V1F prevents horizontal Code/Table lanes from consuming dominant
> vertical gestures or blocked mixed gestures. Step 16C-V2A establishes the
> formal 14/22 Source, 16/26 Markdown body, 30/38–16/24 Heading, 14-point Chrome
> primary, 12-point secondary, and 18-point title-bar icon defaults. Both
> built-in themes share the same geometry. The 42-point title bar, native
> traffic lights, responsive shell, spacing tokens, motion, Quick Look-specific
> CSS, and dependencies remain unchanged. Exact automated evidence and the
> local `editor-scale-scroll` candidate do not replace the required 18-item
> user manual acceptance. Its historical paired performance gate reported the
> Markdown source-map query path at +21.12%; the later V1G/V2B-1 interleaved
> attribution above resolves that result as environment drift without hiding
> it or changing the baseline. No Hosted RC3, Tag, Release, or Step 16D is
> included.**

The contracts and independent handoffs are recorded in
`docs/RICH_EDITOR_SCROLLING.md`, `docs/VISUAL_SCALE.md`,
`docs/STEP_16C_V1F_HANDOFF.md`, and `docs/STEP_16C_V2A_HANDOFF.md`.

The V1E record below remains accepted history.

> **Step 16C-V1E retires Edit mode's whole-block `FocusedSource` identity
> replacement. The active Paragraph, Heading, ListItem, QuoteParagraph, or
> FencedCode now retains Rich typography, spacing, indentation, styles, and
> semantic chrome while exact Markdown markers/source spelling become visible
> and editable. A pure resolver selects the deepest safe unit; one local
> projection patch remaps existing style/source regions without owning Markdown
> text. V1C bounded reflow and V1D viewport policies remain authoritative.
> Tables, raw/front matter, Mermaid/PlantUML, ambiguous structures, and oversized
> blocks still request Split. No second DocumentBuffer, AST reserialization,
> SourceEditor dependency, global theme change, Quick Look CSS change, Hosted
> RC3, Tag, Release, or Step 16D is included. Native Light/Macchiato and 18-item
> interaction QA remain user-manual.**

The current architecture, decision, QA subset, and independent handoff are
recorded in `docs/FOCUSED_SYNTAX_REVEAL.md`,
`docs/adr/047-rich-syntax-reveal-presentation.md`,
`docs/STEP_16_MANUAL_QA.md`, and `docs/STEP_16C_V1E_HANDOFF.md`.

The accepted private RC2 evidence below remains release history; V1E does not
create or alter a Hosted candidate.

> **Step 16C-R proves the startup abort report came from a same-version local
> staging App rather than Hosted RC1 by comparing Mach-O UUIDs. Exact Hosted
> RC2 then passes Finder, direct, real-state, clean-state, and normal-exit
> checks. Manual remains Pending with item 8 Passed and exactly 149 Pending,
> zero Failed, and zero Not Applicable items. Release infrastructure now binds
> a manually tested App to the Hosted DMG by UUID and executable SHA-256 and
> emits a verified private dSYM without changing product startup code. No
> Apple Silicon macOS 14.x runtime was available, so compatibility remains
> Blocked rather than inferred from minos 14.0. A reusable checker enforces
> ordered IDs 1–150 and legal statuses.
> Known release blocks distinguish unexecuted manual work from expected v0.1
> constraints. No Tag, Release, publish=true dispatch, Developer ID,
> notarization, product feature, or real user Workspace was changed.**

Hosted CI `33046106891` and build-only Release run `33047941779` passed for
corrective commit `46ae7656cb1b8d76db266c975a84fba03a592bcf`. RC2 is Build 60 with DMG
SHA-256 `6f4401f88a41f07ca6cf79be15159c68e0cbf0975a8adfa9876e17cace7bdde8`
and matching App/dSYM UUID `7C945026-5A0F-35E2-8853-0F5A25D9B9F9`.

The investigation, manual matrix, known issues, and handoff are recorded in
`docs/BLOCKED_16_STARTUP.md`, `docs/STEP_16_MANUAL_QA.md`,
`docs/RC1_KNOWN_ISSUES.md`, and `docs/STEP_16C_R_HANDOFF.md`.

> **Step 16B validates the private Hosted Umark 0.1.0 RC1 Artifact against its
> exact source commit, checksum, manifest, Bundle identities, arm64/minos-14
> Mach-O contract, nested ad-hoc signatures, exact DMG root, production updater,
> and network-disabled Quick Look entitlements. A disposable Hosted-DMG smoke
> passes cold/warm/deduplicated file opening, native Open Folder, one-instance
> behavior, isolated state, guarded termination, and production Quick Look
> registration with the App stopped. The fixed live endpoint returns 404 and
> is classified as NoPublishedRelease. A clean-run-only blocker correction
> creates `target/` before dry-run metadata output; no product behavior changes.
> The performance gate now deterministically uses its committed Step 15D paired
> eight-metric baseline without weakening the 15%/CI or structural rules. No
> Tag, Release, Developer ID, notarization, real Workspace mutation, visual QA,
> or macOS 14 runtime pass is claimed.**

RC identity, automated evidence, generated QA Workspace, and the independent
handoff are recorded in `docs/RELEASE_CANDIDATE_1.md`,
`docs/RC_AUTOMATED_RESULTS.md`, and `docs/STEP_16B_HANDOFF.md`.

> **Step 16A freezes Umark 0.1.0 and changes Release publication into two
> explicit decisions. Tag push and manual `publish=false` use a read-only
> build Job and upload only a private Workflow Artifact. Only a separate
> `workflow_dispatch` on the exact existing remote `v0.1.0` Tag with
> `publish=true` can enter the isolated write-permission Job; it revalidates
> source/Tag/Release absence, downloads this run's verified Artifact, and
> repeats DMG validation before `gh release create --verify-tag`. Missing,
> mismatched, branch, duplicate-Release, and indeterminate API states fail
> closed. No Tag, Release, Developer ID, notarization, product feature, or
> locked toolchain dependency is changed by this freeze.**

The two-stage contract, decision, and independent handoff are recorded in
`docs/TWO_PHASE_RELEASE.md`,
`docs/adr/046-two-phase-release-publication.md`, and
`docs/STEP_16A_HANDOFF.md`.

> **Step 15E adds a manual-only, application-scoped update coordinator using
> one fixed GitHub endpoint and public NSURLSession. Canonical semantic
> versions, exact arm64-unnotarized assets, strict known manifest fields, and
> manifest/SHA/actual-DMG agreement gate a no-overwrite 500 MiB cache
> publication. GitHub 404 is a distinct NoPublishedRelease state. The UI
> never executes Release notes or downloaded bytes and does not install,
> replace, restart, clear quarantine, send document data, or add Quick Look
> network access. Local Debug fixtures cover pre-release product states.**

> **Step 15D adds arm64 `macos-15` CI and release workflows using only current
> official Node-24 GitHub Actions pinned to audited full SHAs. Read-only CI
> runs debug/release Rust gates, FFI/Quick Look probes, final Bundle signing,
> DMG/SHA/manifest verification, and quarantine smoke before a private
> Workflow Artifact upload. Release defaults to build-only; publication
> requires an existing exact Workspace-version tag at the checked-out commit
> and `gh release create --verify-tag`. It cannot create or push a tag and has
> no Apple secret, Developer ID, notarization, stapling, third-party Action,
> or `pull_request_target` surface. The local dry run repeats every
> release-sensitive gate without changing refs or calling GitHub. The first
> hosted run reached the Workspace tests and exposed the compatibility issue
> documented below; physical macOS 14 and installation QA remain Step 16
> work.**

The first hosted run (`32964671402`) exposed one macOS 15 runtime difference:
`NSApplicationDelegate` was not present in the Objective-C registered-protocol
table even though AppKit and the typed delegate method were available. The
independent compatibility correction records the method-encoding source,
prefers the runtime protocol description, and otherwise uses the explicitly
gated arm64/64-bit AppKit encoding before repeating typed selector, installed
encoding, delegate identity, and preserved GPUI method verification. Focused
macOS tests plus complete Debug and Release Workspace tests pass locally. The
hosted rerun is not yet claimed because this follow-up has not been pushed.

The workflow policy, guarded publication model, release checklist, decision,
notes, and independent handoff are recorded in `docs/GITHUB_ACTIONS.md`,
`docs/GITHUB_RELEASE_WORKFLOW.md`, `docs/RELEASE_CHECKLIST.md`,
`docs/adr/044-github-unnotarized-release-pipeline.md`,
`docs/RELEASE_NOTES_0.1.0.md`, and `docs/STEP_15D_HANDOFF.md`.

> **Step 15C packages the exact ad-hoc-signed production App in a compressed,
> read-only UDZO HFS+ image whose root contains only Umark.app and an
> Applications link. The deterministic artifact names cover the DMG, its
> fixed-basename SHA-256 record, and a path-free JSON manifest bound to the
> source commit. Read-only mount verification rechecks nested signatures,
> arm64/minos-14 identities, production Bundle IDs, Markdown UTI, and absence
> of source or Development Host content. Existing artifacts require explicit
> `--force`. A temporary quarantine smoke test proves propagation while
> preserving the expected Gatekeeper rejection; it does not launch or bypass
> the App. Visual installation and first-launch QA remain manual, and CI,
> tags, publication, Developer ID, and notarization have not started.**

The DMG contract, artifact identity, and independent gate are recorded in
`docs/DMG_PACKAGING.md`, `docs/RELEASE_ARTIFACTS.md`, and
`docs/STEP_15C_HANDOFF.md`.

> **Step 15B signs the production Quick Look Extension nested-first with its
> exact two read-only Sandbox entitlements, then signs the entitlement-free
> main App ad hoc. Strict deep verification passes; neither product has a Team
> Identifier, Authority, hardened runtime, Developer ID, or notarization.
> Gatekeeper rejects both ordinary and quarantined copies as expected. A
> disposable, Bundle-ID-addressable App passes LaunchServices and production
> PluginKit registration, cold/warm Unicode Markdown opening, same-file tab
> deduplication, single-instance behavior, isolated Application Support,
> Recovery readiness, and guarded native termination. Visual and physical
> macOS 14 QA remain manual; DMG and publication have not started.**

The signing, unnotarized-distribution, installation, architecture, and gate
contracts are recorded in `docs/ADHOC_SIGNING.md`,
`docs/UNNOTARIZED_DISTRIBUTION.md`, `docs/INSTALLATION.md`,
`docs/adr/043-adhoc-unnotarized-distribution.md`, and
`docs/STEP_15B_HANDOFF.md`.

> **Step 15A builds the Rust GPUI executable directly into a standard unsigned
> arm64/minos-14 `Umark.app`, embeds the existing data-based Quick Look
> Extension under stable production identifiers, registers only the Markdown
> UTI and five Markdown extensions at Alternate rank, and distributes the real
> icon and third-party notices. The welcome icon is now compile-time data, and
> GPUI's public macOS open-URL callback queues cold and warm local file events
> into the existing safe document-opening lane. Release path remapping and the
> final Bundle inspection reject checkout paths, user/Homebrew dylibs,
> Development Host identity, WebView/network surfaces, and `public.text`.
> Signing, installation, DMG, CI, tags, and publication remain later steps.**

The formal Bundle contract, packaging boundary, architecture decision, and
independent gate are recorded in `docs/APP_BUNDLE.md`, `docs/PACKAGING.md`,
`docs/adr/042-rust-gpui-app-bundle.md`, and `docs/STEP_15A_HANDOFF.md`.

> **Step 14C adds fixed-seed release soak for byte-exact edit history, session
> navigation, persistence, file operations, attachments, hostile background
> completion ordering, and repeated Quick Look/FFI resource release. The full
> run passes 10,000 operations over 1 MiB, 2,000 over 10 MiB, every specified
> 100/500/1,000-cycle session lane, and 10/10 bridge repetitions. Search now
> preserves generation high-water across clear and Search/Syntax tickets carry
> checked coordinator identity, closing equal-number foreign/stale aliasing
> without relaxing any revision or session guard. Eight key Criterion paths
> show no practical regression, release Workspace tests and every benchmark
> target compile, and FFI/QLPayload/QLCore/QLFinderAuto remain F1. Manual
> Performance Lab, live AppKit/Extension memory tools, and physical macOS 14
> QA remain pending; Step 15 and publication were not executed.**

Step 14C's reproducible commands, fixed seed, exact scenario counts,
performance comparison, release gate, and stop boundary are recorded in
`docs/STABILITY_AND_SOAK.md` and `docs/STEP_14C_HANDOFF.md`.

> **Step 14B replaces the measured 20.997-second 10 MiB Tree-sitter path with
> an explicit 2 MiB plain-source fallback, makes queued obsolete highlight and
> search jobs exit before expensive work, moves search to a Rope-chunk KMP
> scan, and adds an interval prefix index to Source Map point queries. On the
> current Apple M4 Pro, Source Map queries improve from about 253.925 ms to
> 242 µs and 10 MiB search from about 21.716 ms to 14.261 ms. Formal fixed-seed
> edit-to-layout P95 is 0.003 ms for both normal 1 MiB and 10 MiB fixtures;
> first 10 MiB Editor model/layout is usable in about 2.931 ms. Debug builds
> add Developer → Performance Lab without logging source content. Source,
> Rich, Preview, image, and background-work limits are explicit ordinary-test
> contracts. Live AppKit/compositor memory and physical macOS 14 QA remain
> pending and are not inferred from model-process probes.**

Step 14B's measurements, tradeoffs, memory probes, structural budgets, and
independent gate are recorded in `docs/PERFORMANCE_RESULTS.md`,
`docs/PERFORMANCE.md`, and `docs/STEP_14B_HANDOFF.md`.

> **Step 14A adds Criterion 0.8.2 as development-only infrastructure across
> seven existing crates, deterministic runtime performance fixtures, isolated
> immutable result directories, comparison tooling, and opt-in per-owner
> diagnostics. The accepted current-machine baseline covers 72 scenarios on
> Apple M4 Pro. Its measured top path is 10 MiB Tree-sitter highlighting at
> about 21 seconds, followed by giant-table and heading-heavy Comrak parsing;
> UTF-8/UTF-16 conversion is not a bottleneck. Timing is machine-specific and
> no production dependency edge, parser, renderer, FFI, Quick Look policy,
> or user file is changed by the harness.**

The exact baseline, fixture mapping, confidence bounds, and top-five ranking
are recorded in `docs/PERFORMANCE_BASELINE.md`. Step 14A's complete gate and
commit are recorded in `docs/STEP_14A_HANDOFF.md`.

> **Step 13D adds an arm64/macOS-14 data-based Preview Extension and an ad-hoc
> signed Development Host for Markdown-specific Finder registration. Finder
> renders the bounded Rust HTML payload without launching Umark, WebView,
> JavaScript, or network access. The tested Finder sandbox authorizes the
> requested Markdown but not arbitrary sibling/nested image resources, so
> permission-denied CIDs become escaped local-image placeholders by product
> design. Explicitly accessible Bundle/Core Probe PNG, JPEG, and static WebP
> still prove ImageIO and exact CID mapping. The extension retains only App
> Sandbox plus user-selected read-only access, and `public.text`, network, App
> Group, broad directories, and temporary exceptions remain mechanically
> rejected.**

Step 13D's Extension gate passes 11 Swift tests, exact built-plist and
entitlement audits, deep strict ad-hoc signature verification, arm64/minos-14
Mach-O checks, framework and Rust-symbol checks, and the bounded
`QLFinderAutoF1 body=passed localImages=placeholder network=disabled` result.
Finder manual validation and the complete final Workspace gate are recorded in
`docs/STEP_13D_HANDOFF.md`.

Step 13A remains accepted at independent commit `e2aa6fa`; its gate passed 18
focused renderer tests and 1,158 complete Workspace tests, warning-denied
checks, dependency/GPUI guards, and FFI F1.

The Step 13B gate passes 29 focused FFI tests and 1,170 complete Workspace
tests, warning-denied Workspace Clippy, exact dependency/GPUI guards, the
existing exact `F1` Probe, and the new `QLPayloadF1` Probe. The static library
exports all five required symbols and both linked Probe executables are arm64,
platform macOS, with minos 14.0.

Step 13B is accepted at independent commit `5ba6f86`.

Step 13C passes the locked dependency and policy gates, warning-denied Swift
compile, 1,170 complete Workspace tests, the exact existing `F1` Probe, the
existing `QLPayloadF1` Probe, and the new bounded `QLCoreF1` Probe. The Core
Probe executable is arm64, platform macOS, with minos 14.0.

Steps 12A–12C are accepted as three independent commits. They provide the
renderer-neutral attachment core, Finder/clipboard/editor image insertion,
Recovery-bound Untitled resources, first-Save-As migration, and persisted
attachment settings. Their final gate passed 17 assets tests, 213 UI tests,
1,140 complete Workspace tests, and FFI F1; native interaction remains manual
QA as recorded in `docs/STEP_12C_HANDOFF.md`.

The prior milestone results remain accepted:

> **Step 11D makes Rich Editor the formal Edit surface, retains Native Preview,
> and keeps Split as Source Editor + Native Preview. Every Ready session owns
> one `Entity<DocumentBuffer>` plus one persistent Rich, Source, and Preview
> entity. One accepted `Arc<ParsedDocument>` fans out to Rich, Preview, and
> Outline after revision/generation acceptance; stale work updates none of
> them. Rich mutations reuse the established history, dirty/save point,
> Save/Autosave/Recovery, watcher/conflict, termination, and file-operation
> lifecycle. Application State Version 4 persists bounded independent
> Source/Rich selections and scroll plus Preview scroll/Split state, with exact
> V3 Source-to-Edit migration. Native menu actions use a focus-scoped adapter,
> session-bound Rich link editing cannot target another tab, and relative Rich
> images reuse the bounded background loader. No second Rope, full Markdown
> copy, Rich AST serializer, parser, history, or persistence authority exists.
> The accepted gate passes 57 Markdown, 248 Rich, 206 UI, and 1,110 complete
> Workspace unit/integration tests plus one doctest, warning-denied
> Clippy/Rustdoc, exact dependency guards, and FFI F1 on arm64/macOS minos
> 14.0. Native visual, Chinese IME, candidate-window, mode, lifecycle, image,
> 10 MiB interaction, and normal-close QA remains pending user manual
> verification.**

- Step 11C provides exact parser-proven List/Task/Quote/Fenced Code editing,
  bounded Table/Raw/Image/Thematic/diagram fallbacks, real structured GPUI
  paint, and revision-checked local-image request/cache boundaries. Its full
  locked gate passed 57 Markdown, 245 Rich, 37 Preview, 191 UI, 1,092 Workspace
  tests, dependency guards, warning-denied checks, and FFI F1. Native/manual
  evidence remains pending in `docs/STEP_11C_HANDOFF.md`.

- Step 11B provides exact-source Bold, Italic, Strike, Inline Code, simple
  Link, pending formatting, IME-commit, and marker-free clipboard operations.
  Its accepted final gate passed 133 Rich Editor tests, 191 UI tests, and 975
  Workspace unit tests plus one doctest, warning-denied Clippy/Rustdoc, and FFI
  F1. Its accepted handoff remains `docs/STEP_11B_HANDOFF.md`; native/manual
  evidence remains pending as recorded there.

- Step 11A provides the source-driven Rich projection, exact virtual
  UTF-8/UTF-16 mapping, Paragraph and ATX H1-H6 editing, native input/IME
  bridge, grapheme-safe selection, optimistic reconciliation, and bounded
  virtualization over one document entity. Its accepted handoff remains
  `docs/STEP_11A_HANDOFF.md`.

> **Step 10E adds renderer-neutral background New Markdown File, New Folder,
> Rename, and Move jobs with native path identity, strict Workspace containment,
> atomic `create_new`, and exact Rustix 1.1.4 no-replace rename. Successful
> file/directory path changes retarget open and descendant tabs, persistence,
> watcher, Recovery, and path-only state while retaining the sole document,
> editor, Preview, analysis, save point, dirty state, and Undo identity. Public
> Foundation/AppKit adapters provide recoverable system Trash and Finder reveal
> without private API or permanent-delete fallback. Preview relative Markdown
> links now resolve in the background, open or focus Workspace/Loose tabs, and
> reveal accepted heading anchors without network access or source rewriting.
> Final gates pass 160 Workspace, 186 UI, and 31 macOS tests, 837 unit tests plus
> one doctest across the Workspace, warning-denied Clippy/Rustdoc, exact locked
> dependency checks, and FFI F1 (arm64, macOS minos 14.0). A clean public
> macOS termination request also completed final flush and Cargo exited 0. The
> 35 interactive native/manual checks remain pending; no such result is claimed
> by automated suites. Cross-volume
> Move, link rewriting, tree drag, batch Rename, permanent Delete, Git operations,
> and the then-future Step 11 Rich Editor were outside that milestone.**

- Step 10D provides truthful Source, Preview, and Split presentations over the
  same document/editor/Preview/analysis identities, checked 25%–75% ratios,
  narrow-window fallback without changing requested mode, dual Outline reveal,
  and bounded Version 3 presentation restoration. Its final gate passed 755
  unit tests plus one doctest, warning-denied Clippy/Rustdoc, dependency checks,
  and FFI F1. Native/manual Split evidence remains pending in
  `docs/STEP_10D_HANDOFF.md`.

- Step 10C provides a renderer-neutral, generation-qualified native watcher
  over exact Notify 8.2.0/macOS FSEvents, background exact-revision probes,
  fail-closed active coverage, same-entity clean reload, explicit dirty/deleted
  conflict policy, and an observable terminal watcher barrier. Its final gate
  passed 731 unit tests plus one doctest, warning-denied Clippy/Rustdoc, exact
  dependency checks, and FFI F1. Native/manual watcher and conflict evidence
  remains pending in `docs/STEP_10C_HANDOFF.md`.

- Step 10B provides versioned enabled/800 ms Autosave preferences,
  generation-checked timers, pathless Untitled sessions, Save As promotion
  without rebuilding the document, and an independent committed-snapshot Crash
  Recovery lane. Its official-rustup final gate passed 677 unit tests plus one
  doctest, warning-denied Clippy/Rustdoc, dependency checks, and FFI F1. Its
  accepted handoff is `docs/STEP_10B_HANDOFF.md`.

- Step 10A and Step 10A-R provide the sole-document manual-save lifecycle,
  exact save points and physical preconditions, dirty tab/window/application
  guards, and the runtime-injected cancellable macOS
  `applicationShouldTerminate:` bridge. Menu, Cmd-Q, Dock, Apple Event, and
  native termination converge on `NSTerminateLater`, public native choices,
  and one checked AppKit reply. Its blocker history remains in
  `docs/BLOCKED_10A.md` and its accepted handoff is
  `docs/STEP_10A_HANDOFF.md`.

- Step 9C connects each Ready UI document session to one persistent native
  Preview and the Step 9B analysis authority. Source and Preview share the
  existing document and editor entities; accepted background parses drive both
  Render Model and a virtualized H1-H6 Outline. Its official-rustup gate passed
  531 unit tests plus one doctest, warning-denied Clippy/Rustdoc, exact
  dependency checks, and FFI F1. Real files remained intentionally read-only
  at that milestone; the accepted Step 10A/10B lifecycle now enables them only
  after native termination and writable Recovery validation succeed.

- Step 9B adds one renderer-neutral `DocumentAnalysisSession` per open
  document lifecycle. It reuses the Step 5C parse coordinator, shares one
  accepted `Arc<ParsedDocument>` and `Arc<RenderDocument>` with Preview and
  Outline, rejects stale/foreign/duplicate/closed/transient work, preserves
  last-good analysis on an accepted error, and exposes source-aware Outline
  queries without reparsing. Step 9C now supplies the GPUI timer, executor,
  Preview, and Outline consumers while retaining those contracts.

- Step 9A adds a native, read-only GPUI renderer over the existing
  `Arc<RenderDocument>` authority. Locked GPUI's measured variable-height list
  virtualizes top-level blocks, while bounded fallbacks prevent a single giant
  paragraph, compound block, code fence, or table from forcing unbounded View
  construction or shaping. Preview never reparses Markdown, reads files,
  requests networks, executes raw content, or uses a WebView. Its independent
  locked Workspace and FFI F1 gate passed.

- Step 8B connects the accepted Workspace Core to the formal Shell through
  public GPUI panels/drop APIs, background generation-checked scans and UTF-8
  loads, virtualized real tree rows, canonical-path-deduplicated tabs, exactly
  one document entity per Ready tab, and a fail-closed read-only Source Editor.
  Versioned path-only application state restores theme, sidebars, Workspace,
  expansion, tabs, and active tab through bounded atomic background storage.
  No watcher, save/dirty/autosave, Preview, Outline data, or fake document
  state is introduced. The complete locked automated gate and FFI F1 probe
  pass. Native panels, menu interaction, visual behavior, and a normal-close
  exit remain pending user verification because the raw Cargo executable could
  not be addressed by the available computer-control surface.

- Step 8A establishes the renderer/executor-neutral Workspace Core: checked
  process identities, canonical/display roots, bounded ignore-aware scans,
  validated tree queries, canonical-path-deduplicated pure tab state, and a
  bounded/versioned path-only restore DTO. It introduces no GPUI, AppKit,
  Tokio, watcher, document contents, or application-state file I/O. Its 32
  crate tests, 417-test Workspace gate, Rustdoc/Clippy gates, dependency checks,
  and FFI F1 probe pass.

- Step 7 establishes the formal native macOS application shell: public GPUI
  title-bar integration with genuine traffic lights, one semantic theme
  adapter, honest Welcome/file/outline placeholders, responsive resizable
  sidebars, in-memory Settings, native menus/actions, and a development-only
  integration surface over one shell-owned formal Source Editor document.
  Workspace/file/session data and persistence remain deliberately outside the
  Step 7 UI layer. Its automated gate passed; user visual acceptance remains
  pending.

- Step 6D completes the Step 6 arc: a formalized viewport (bounded shaped-
  line cache, clamped vertical + horizontal scroll, page keys, gutter line
  numbers with theme tokens, long-line degradation), a Tree-sitter Markdown
  highlight side pipeline (official queries + supplement, deterministic
  overlap priority, stale-rejection protocol, composition gate), and
  current-document search (wrap-around find, ASCII-insensitive option,
  Replace Current through unified history) with a minimal Find bar; the full
  locked quality gate and FFI F1 regression passed (140 source-editor tests,
  351 workspace tests).

- Step 6C makes the formal editor grapheme-safe: UAX #29 cluster and word
  boundaries over a new O(log N) document chunk API, full macOS keyboard
  navigation (arrows/Home/End/Cmd/Option with desired-x and anchor
  preservation), cluster-atomic Backspace/Delete through single history
  units, drag/double/triple-click mouse selection, and atomic Copy/Cut/Paste
  over an injectable clipboard seam; the full locked quality gate and FFI F1
  regression passed (114 source-editor tests, 325 workspace tests).

- Step 6B ships the formal `SourceEditor`: one injected
  `Entity<DocumentBuffer>` as the only text truth, checked UTF-16 bridging,
  verified IME composition rules over the unified transaction/history layer,
  a visible-lines-only GPUI viewport, Umark undo/redo actions, and the Step 6A
  theme adapter as the default product page; the full locked quality gate and
  FFI F1 regression passed (92 source-editor tests, 303 workspace tests).

The editor never owns text, history, or revisions. Production modules are
statically tested to avoid `SpikeBuffer`, `gpui_component::input::Editor`,
and `materialize_text()`. The default app page is the formal demo; the Step 3C
IME spike remains available behind an explicit dev action with all 43 of its
tests running. Real-system IME behavior is recorded as **pending manual
verification** per the handoff.

- Step 6A provides the zero-dependency semantic theme crate consumed through
  the new Source Editor adapter.

- Step 5C wraps committed-snapshot parsing in an executor-neutral,
  revision/generation-aware job protocol.
- Step 5B provides the private Comrak adapter, CommonMark/GFM semantics, typed
  SourceMap, conservative MarkerMap/raw fallback, diagnostics, and outline.
- Step 5A provides the zero-dependency, renderer-neutral, fully owned semantic
  model shared by Preview, Quick Look, and future exporters.
- Step 4D provides strict UTF-8/BOM loading, physical-byte SHA-256 revisions,
  atomic replacement, and versioned integrity-checked Recovery.
- Step 4C provides revision-guarded transactions, checked anchor migration,
  unified Undo/Redo, branch-unique save points, and transient composition.
- Step 4B provides the private Ropey-backed UTF-8 core, typed positions,
  exact-boundary conversions, immutable snapshots, and tested 1 MiB/10 MiB
  behavior.
- Step 4A fixed and mechanically enforces the exact acyclic internal
  dependency graph across all 15 Workspace packages.
- Step 3D remains F1: the Rust static library is arm64, links into Swift with
  a strict macOS 14 deployment target, and passes the complete runtime Probe.
- The Step 3C input-foundation result remains B1 under the locked GPUI
  revisions and verified Simplified Pinyin environment.

## Baseline and locked environment

- Step 13D baseline: `cd12afb451e89e11af4463b036294ac339c5b4fd`.
- Baseline subject: `feat(quicklook): add Swift payload and attachment core`.
- Step 13C baseline: `5ba6f865de1aaa2095e879875024aec0bff57ee7`.
- Baseline subject: `feat(ffi): add Quick Look rendering payload`.
- Step 13B baseline: `e2aa6fad8850cdcaa0ea0e6e62f86523607acf78`.
- Baseline subject: `feat(render-html): add safe Quick Look HTML renderer`.
- Step 13A baseline: `4e024c7507adff52de8fca54f12ba25a03bab30c`.
- Baseline subject:
  `feat(assets): add temporary attachments and first-save migration`.
- Step 11D baseline: `4853e87977bfdf750e7b9c1509640b5a1288f063`.
- Baseline subject: `feat(rich-editor): add block markdown editing and fallbacks`.
- Step 11C baseline: `c7150ded526887fb54aebed6bb4e03767d18c09a`.
- Baseline subject: `feat(rich-editor): add inline markdown formatting`.
- Step 11B baseline: `c319cd72d5dbd1db90b69bab0e56d807c13e5a8c`.
- Baseline subject: `feat(rich-editor): add paragraph and heading editing`.
- Step 11A baseline: `dc3c6d15612da4b69b32be8aa0fb9a25b71505bf`.
- Baseline subject: `feat(workspace): add file operations and Finder integration`.
- Step 10E baseline: `b4a0c4331a5734ace92c35abe5058c5dfb0ee8ee`.
- Baseline subject: `feat(ui): add source preview split mode`.
- Step 10D baseline: `c16b8636b7762f1ee5826da9fdc9ef92dbebe6ea`.
- Baseline subject: `feat(workspace): add file watching and conflict handling`.
- Step 10C baseline: `f878cb2cb904f2194a7dc5358d51395601600dff`.
- Baseline subject: `feat(workspace): add autosave and crash recovery`.
- Step 10B baseline: `a7f2c9ab0b61003c190b98a4ea35c81e9497affe`.
- Baseline subject: `feat(workspace): enable safe editing and manual save`.
- Step 10A baseline: `4d1f76f5d5b297573b71e1247b557d76d4a06e25`.
- Baseline subject:
  `feat(ui): integrate native preview and outline sidebar`.
- Step 9C baseline: `06ce04410b0dc613e81c872fdffa28a7cac846e7`.
- Baseline subject:
  `feat(workspace): add document analysis and outline coordination`.
- Step 9B baseline: `dbca935b3823d6f0dfd9002117db008944664ce4`.
- Baseline subject: `feat(preview): add native markdown renderer`.
- Step 9A baseline: `c8c2b5174938734394221b5a8ec2508eed3de173`.
- Baseline subject: `feat(ui): integrate workspace file tree and document tabs`.
- Step 8B baseline: `e06bee5aaff2ae2868daa97fda47440e8ffb535b`.
- Baseline subject: `feat(workspace): add workspace tree and session core`.
- Step 8A baseline: `a461f838ae123da5cc089e51162d9c15ae11cfe4`.
- Baseline subject: `feat(ui): add formal Umark application shell`.
- Step 7 baseline: `12e1a1c9d83d8b9b2a1db21adc0dec1f8031676f`.
- Baseline subject:
  `feat(source-editor): add viewport search and markdown highlighting`.
- Step 6D baseline: `94962c1b333dd65d2585dccbd04ef01e4b5874a1`.
- Baseline subject:
  `feat(source-editor): add grapheme-safe editing and selection`.
- Step 6C baseline: `1139416a25686c6486e7c3fc4a901d1672dd0715`.
- Baseline subject:
  `feat(source-editor): add document-backed GPUI editor core`.
- Step 6B baseline: `ddafec7fad8cf2de387d8e7a71721c84a6beaa23`.
- Baseline subject: `feat(theme): add Umark semantic theme system`.
- Step 6A baseline: `133cfdae44b8d3cc1d420b807667da2cb0bd3fdd`.
- Baseline subject: `feat(markdown): add revision-aware parse service`.
- Step 5C baseline: `16c4b230b89804660029ef8114c37f626e38feff`.
- Baseline subject:
  `feat(markdown): add CommonMark GFM parser and source maps`.
- Step 5B baseline: `eb1721576dca916721727a07e4aa36da21694213`.
- Baseline subject:
  `feat(render-model): define renderer-neutral document model`.
- Step 5A baseline: `c2013872c38ce40d30b1977295ebc6fb59e8be25`.
- Baseline subject: `feat(document): add safe file IO and recovery primitives`.
- Step 4D baseline: `9b16b1ae081946f142d82e5a0a5c88838e0e0b61`.
- Baseline subject:
  `feat(document): add transactions anchors and unified undo`.
- Step 4C baseline: `1ef3e02b6e6505c88ef720f2233d6680ec136515`.
- Baseline subject: `feat(document): add rope-backed document buffer`.
- Step 4B baseline: `0c379469c26ccf6bd4acf92078b504510bdcd91a`.
- Baseline subject: `refactor: normalize Umark crate dependency graph`.
- Workspace: 15 Cargo packages.
- Rust: official rustup 1.97.1, host/target `aarch64-apple-darwin`.
- Rust commit:
  `8bab26f4f68e0e26f0bb7960be334d5b520ea452`.
- Umark build deployment target: macOS 14.0, Apple Silicon arm64.
- `gpui-component` / `gpui-base`:
  `5e5a1a304b2a5a3d725c03b8759e9ba2b4ad58b3`.
- Zed GPUI: `e0931d5a9dbf4f781b336fdf448739e74a2ac0b5`.
- The locked transitive `block v0.1.6` future-incompatibility notice remains;
  no lint or dependency constraint was weakened to hide it.

Release-sensitive builds continue to use the official rustup toolchain. The
Homebrew Rust installation remains present but is not used to produce Umark
release artifacts.

## Step 11D final editor-mode integration

`DocumentViewMode` now has exactly Edit, Preview, and Split. Edit mounts the
persistent Rich Editor and is the default; Preview mounts the persistent Native
Preview; Split remains persistent Source Editor + Native Preview. Raw Source is
available only through the development surface. Mode, theme, tab, path, and
same-entity reload changes do not reconstruct any document or renderer entity.

Every Ready session validates that Rich and Source share its sole
`Entity<DocumentBuffer>`. Rich/Source committed events enter the same document-
change coordinator, so dirty/save point, manual Save, Autosave, Recovery,
watcher/conflict, safe termination, and Rename/Move/Trash/Save As remain the
accepted Step 10 authorities. Source and Rich invalidate only peer renderer
caches after a shared revision change. Their histories are the one document
history.

After `DocumentAnalysisSession` accepts a completion, the Shell obtains one
`Arc<ParsedDocument>`. The same Arc updates Rich, its shared Render Document
updates Preview, and the same accepted analysis drives Outline. Stale/foreign/
duplicate/closed completions update none of them. Composition marked text is
not parsed; last-good Rich/Preview/Outline remains available on failure.

Outline reveals/focuses Rich in Edit, Preview in Preview, and the exact Source
fallback plus accepted Preview mapping in Split. Source and Rich retain
independent directional selections. Version 4 state adds Rich selection and a
source-stable Rich scroll anchor while retaining Source/Preview scroll, Split
focus/ratio, and Outline Source position. Historical V3 Source maps strictly to
Edit; Preview/Split preserve meaning; a missing V4 mode defaults to Edit.

The native Edit menu uses a Shell-owned target adapter instead of routing every
action to Source. Rich is the target in Edit and focused Source is the target
in Split; Preview is non-mutating. Find deliberately reveals Source in Split.
Rich link editing is session-bound, and file-backed relative images reuse the
bounded Preview local-image loader without giving Rich filesystem/network
authority. Path changes clear Rich request/cache state before re-request.

The accepted Step 11D gate passes **57 Markdown**, **248 Rich Editor**, and
**206 UI** tests. The complete Workspace run passes **1,110 unit/integration
tests plus one doctest**, together with Workspace check, format, all-target
Clippy with `-D warnings`, warning-denied Rustdoc, dependency guards, and FFI
F1 on arm64/macOS minos 14.0. The native app built and launched, installed its
termination bridge, validated Recovery storage, and opened the editing gate;
normal window-close exit and full native UI/IME/lifecycle/visual QA remain
**Needs user manual verification** because the raw Cargo process could not be
addressed by the available bundle-ID-based UI controller.

## Step 11C block editing and fallback implementation

The Markdown adapter now treats block editability as an exact subtree proof.
List markers must match Comrak bullet/delimiter metadata, List and ListItem
children must all be losslessly editable, Blockquote continuation markers must
exist at the correct nesting depth on every physical line, and closed fenced
code must expose a CR/LF/CRLF-aware content span byte-equal to its literal.
Thematic breaks remain read-only even with exact marker geometry.

The Rich Editor exposes pure bounded block planners returning
`Apply(BlockEditPlan)`, `NoOp`, or `RequiresSplit(BlockPlanIssue)`. Applicable
List/Task/Quote/Code and input-rule operations re-authorize exact source ranges
and become one revision-checked `EditTransaction`; structural updates then use
the existing background parse lane. Marker spelling, ordered delimiter,
indentation, line ending, and untouched source remain unchanged. Transient IME
text cannot trigger block rules, and fenced-code final commits are checked for
closing-fence hazards before mutation.

Projection retains bounded semantic List/Item/Task, Quote, Code/Info, Thematic,
Table/Cell, Raw, and Image regions without leaking Rope or parser nodes. Touched
blocks lose optimistic semantic proof until an accepted parse; unaffected
regions migrate through the exact transaction anchor transform. Raw, Table,
Thematic, diagram, ambiguous Code, and Image Markdown mutation route to exact
Split spans. Copy may cross visual blocks, while structurally unsafe Cut/Delete
fails closed.

Exact Mermaid and PlantUML fence classifications remain distinct inert Raw
kinds. Indented, unclosed, and ambiguous fenced code uses an explicit bounded
Raw card rather than editable code presentation. The mounted GPUI adapter paints
the actual code badge, table, raw card, task, thematic, and loading/failed/loaded
image surfaces from semantic theme tokens and exact pointer geometry.

Image request/generation identity is stored separately from the decoded-handle
cache. Projection pruning rejects stale request completions while allowing an
unchanged complete local resource key to reuse its decoded handle; root/path
invalidation explicitly clears both layers. Rich Editor owns no path resolution,
file I/O, decoding job, or network authority.

Input prefixes are bounded to 4 KiB, List/Quote evidence to 64 KiB, and both
code-hazard proof and mounted interactive Rich blocks to one shared 256 KiB
limit. Labels, raw excerpts, semantic-region count, List depth, and Table shape
also have explicit fail-closed caps. The crate-local gate currently passes 57
Markdown and 245 Rich Editor tests. The complete locked gate passes 37 Preview,
191 UI, and 1,092 total Workspace tests plus check, formatting, Clippy, Rustdoc,
dependency guards, and FFI F1. Native/manual QA remains pending in
`docs/STEP_11C_HANDOFF.md`.

## Step 10E Workspace file operations and relative links

Workspace now owns typed, renderer/executor-neutral blocking jobs for New
Markdown File, New Folder, Rename, and Move. Names remain `OsString`, identity
remains `PathBuf`, and canonical parents/destinations must be existing
directories inside the root. File creation atomically uses `create_new` and a
checked Untitled sequence. Folder creation uses `create_dir` and creates no
README.

Rename/Move is a single no-overwrite operation through exact Rustix 1.1.4,
default features off and only `fs`, using `renameat_with(..., NOREPLACE)`.
Collision, root mutation, self-descendant directory move, and cross-volume
Move are typed failures. There is no racy destination pre-check followed by an
overwriting rename and no copy/remove fallback.

The Shell owns a checked operation generation and preflights every open tab
under the path. Opaque background authorizations bind the Workspace root,
parent, and final no-follow device/inode/kind rather than trusting a pathname
across a system dialog. Rename/Move suspend affected Autosave/watcher work
before source capture; Move separately authorizes the selected destination.
Every job revalidates its authorization immediately before mutation, so a
same-path replacement is rejected. The Shell then retargets tab,
persistence/file-revision context, path-only state, tree selection/expansion,
watcher identity, and Recovery metadata on accepted completion. A directory
operation updates all descendant tabs. DocumentBuffer, Source Editor, Preview,
analysis owner, selection, Undo, dirty/save-point, and 10 MiB content identity
remain unchanged. The operation never becomes document Undo and never rewrites
Markdown links or images.

File operations are mutually exclusive with Save As, pending/active close,
conflict presentation, Workspace-root requests/external folder drops, and
native termination review. Conflicts arriving during I/O are queued, while
completion or cancellation rearms every eligible Autosave session. Rename,
Move, and Save As invalidate path-sensitive Preview image work so stale old-
parent resources cannot repopulate the retained Preview entity.

The macOS boundary now wraps public Foundation system Trash and public AppKit
Finder reveal. Trash never permanently deletes as a fallback and verifies
source preservation on native failure. An open trashed file or descendant of a
trashed directory stays open as `DeletedOnDisk`, retaining dirty content and
Recovery. Trashing the root closes the Workspace model but retains tabs.
Finder selects an existing item or its immediate existing directory parent.
Trash preserves selected symlink identity: moving an alias does not mark the
canonical target deleted, and dead alias-backed tab paths switch to the
existing canonical target. Known deleted/inaccessible sessions are excluded
from watcher replacement so sibling missing tabs cannot block Save As recovery.
The Workspace root and Preview local-image resources both have reachable Finder
integration; image reveal uses the same background containment/no-symlink path
validation as Preview loading.

Preview relative Markdown classification now enters a background Workspace
resolver. It validates local-only syntax, joins and lexically normalizes
against the current document parent, canonicalizes an existing Markdown file,
and opens/focuses it as a Workspace or Loose tab. A fragment waits for accepted
analysis and reveals the shared Source/Preview heading mapping; a missing
anchor leaves the file open and reports a notice. Dangerous schemes, absolute
and network paths, queries, missing/non-file/non-Markdown targets, and stale
source generations or source canonical paths are rejected. No network request
or automatic link rewrite is performed.

Step 10E suites pass 160 `umark-workspace`, 186 `umark-ui`, and 31
`umark-macos` tests. The complete exact-candidate gate passes 837 unit tests
plus one doctest, warning-denied Clippy/Rustdoc, dependency checks, and FFI F1.
Interactive native/manual scenarios remain explicitly pending in
`docs/STEP_10E_HANDOFF.md`.

## Step 10D Source / Preview Split mode

`DocumentViewMode` now represents Source, Preview, and Split. Each Ready UI
session retains the same sole document entity, formal Source Editor, Native
Preview, analysis session, persistence lifecycle, Recovery slot, and watcher
identity across every transition. Split renders those existing entities side
by side; it creates no second Rope, editor, Preview, parser, or complete source
string. Theme changes reach both through the existing semantic theme path.

The per-tab Source share defaults to 0.50 and clamps to 0.25–0.75. A draggable
divider interprets pointer position in the central surface. The pure layout
planner also enforces a 240 px logical minimum per pane. When the current width
cannot fit both panes, only effective presentation falls back to the last
focused pane (Source initially); requested Split and its ratio remain unchanged
and return on widening. Ratios remain independent across tabs.

Source editing keeps the accepted transaction, IME, Undo/Redo, Autosave,
Recovery, watcher, and conflict paths. It never waits for Preview. Committed
changes use the existing background analysis lane; pending work keeps last-good
Preview, and generation/revision checks still reject stale completion. No
bidirectional scroll synchronization is claimed.

Outline activation in Split reveals the accepted heading in Preview and Source,
focuses Source, and verifies `DocumentRevision` is unchanged. Source selection
owns current heading in Source mode; Preview visibility owns Preview mode. In
Split, focused Source is primary, otherwise Preview is primary, with a stable
fallback to the other side.

Application state advances to Version 3 with at most 100 unique file- or
Recovery-identified view records. Each stores mode, last Split focus,
normalized ratio, Source horizontal/vertical and semantic Preview scroll,
directional selection with bias, and a current heading Source UTF-8 offset. Numeric input is
finite/checked, Source offsets are projected to current UTF-8 boundaries, and
Preview positions are clamped to the accepted Render Document. V1 and V2
migrate with empty view records and thus Source defaults. No Markdown, Undo,
Recovery payload, parse/render data, search result, clipboard value, or GPUI
entity identity is persisted.

Focused integration gates pass 149 Source Editor tests, 36 Preview tests, and
159 UI tests. The complete Workspace gate passes 755 unit tests plus one
doctest, warning-denied Rustdoc, and FFI F1 on arm64/macOS minos 14.0. Native
and manual evidence remains explicitly pending in `docs/STEP_10D_HANDOFF.md`.

## Step 10C file watching and external conflicts

Workspace now owns a renderer-neutral `FileWatchService`, checked complete
target configurations, 150 ms semantic debounce, stale/foreign/root-switch
rejection, bounded queue overflow evidence, exact external-file probing, and a
short-lived `SelfSaveRegistry`. The sole new exact dependency is Notify 8.2.0
with default features disabled and only `macos_fsevent`; the service uses one
controlled native owner thread and no Tokio, async-std, async debouncer, GPUI,
or second tree scanner.

The current Workspace root is observed recursively, while exact loose files
outside it are represented through non-recursive parent registrations. The UI
tracks latest desired targets, one submitted replacement, and acknowledged
active targets independently. A configuration activates only after native
installation succeeds; in-flight changes coalesce into the next submission,
and failure retains desired intent for a controlled observable retry. Active
coverage is part of the real-file editing gate, so newly Ready or Save-As-
retargeted sessions remain fail-closed read-only until covered. Callback events
contain only lightweight paths and kinds. Every matured event is confirmed on
a background executor with existence and exact SHA-256/physical-length
`FileRevision`; event kind and mtime are never disk truth.

Activation, a new Ready load, and a Save-As handoff each schedule exact
reconciliation bound to current watcher generation, session, canonical path,
and accepted file revision. A completion made stale by a newer path/revision is
re-probed with current identity. Runtime backend errors invalidate coverage and
schedule reconfiguration; disconnected status/event channels retire the old
runtime, stop/join it in the background, and start a checked replacement.

Successful saves register exact path, resulting revision, save generation,
and a short validity window. A subsequent event is suppressed only when a
fresh disk probe matches all content evidence. A same-window hash mismatch is
external, preserving same-mtime detection.

Clean external changes use `DocumentBuffer::reload_from_loaded_document` to
replace committed text/metadata in the existing document entity, advance
revision, invalidate old lifecycle identity, clear Undo/Redo, establish a clean
save point, and return a valid directional selection. Active composition
blocks reconciliation before mutation; after composition ends, an accepted
reload starts the new lifecycle with no composition. The existing Source Editor
and Native Preview entities remain; analysis is reset and rescheduled to
refresh Preview/Outline. Active save work also defers reload, and reload failure
resumes exact probing instead of silently accepting `InSync`.

Dirty external changes enter unresolved conflict, pause Autosave, and retain
Recovery. Reload from Disk, Keep Local, Save As, Cancel, and any separate
double-confirmed Overwrite have explicit effects; neither ordinary Save nor
Autosave can silently overwrite. Confirmed deletion requires explicit
Recreate, Save As, or guarded Close and is never undone automatically by
Autosave. Inaccessible files remain blocked. External Rename/Move is
conservatively the old path's deletion plus normal scan discovery; no inode
tracking is claimed.

Undo returning a dirty session to its clean save point retains any pending
external state and enters the same exact probe -> clean reload or one-prompt
reconciliation lane; an active composition, save, prompt, or reload defers that
work. Autosave and Recovery retain their prior safety boundaries.

Workspace `begin_stop` returns a unique observable `FileWatchStopHandle`; UI
retains every retirement and aggregates it with the active service when the
terminal handoff installs its one-way shutdown tombstone. Cancel before that
handoff does not set the tombstone. The application tracks `NotStarted`,
`InFlight`, `Completed`, or `Failed` and requires: accepted current final flush
-> background join of all active/retiring watcher handles -> unconditional
second current final flush -> AppKit Allow. A join/flush timeout or failure
after handoff permanently fail-closes editing and later Quit; late completion
only updates lifecycle evidence and cannot reply twice. No callback,
reconfiguration, probe, reload, or shutdown join performs filesystem I/O on the
GPUI foreground thread.

The final Step 10C automated/Rustdoc/FFI gate is accepted; its native/manual
watcher and conflict evidence remains user-pending. See
`docs/FILE_WATCHING_AND_CONFLICTS.md`, ADR 026, and
`docs/STEP_10C_HANDOFF.md` for the contract and evidence.

## Step 10B Autosave, Untitled, and Crash Recovery

Autosave defaults to enabled/800 ms, persists through application-state V2,
and is controlled by generation-checked per-session timers. Old timers cannot
save newer or closed state. Immediate tab-switch, window-blur, Cmd-S, and
termination triggers reuse the exact Step 10A save coordinator; composition,
clean, failed, conflicted, Loading, closed, and pathless sessions are explicit
gates.

Cmd-N creates a pathless Untitled tab over one new `Entity<DocumentBuffer>`.
The Source Editor and Preview share that entity, and Save As promotes the
existing session only after accepted atomic persistence. No default Markdown
path is invented and no document text enters `state.json`.

Crash Recovery stores committed snapshots independently from normal save and
never acknowledges a document clean. Every Ready session has an isolated
Recovery slot; guarded replacement and cleanup use the exact accepted physical
record revision. Startup Recovery runs after the first window appears,
isolates corrupt siblings, and offers Restore, Discard, or Later. Before the
editing gate opens, the background job proves the Recovery root through an
atomic write, sync, rename, removal, and directory sync. Root failure keeps
real sessions read-only and is explicitly retryable after repair.

Native termination orders path saves and Untitled Recovery before entering
Step 10C's first-current-flush -> watcher barrier -> second-current-flush
sequence. Request-epoch/generation deadlines bound only automatic background
segments; user time in the native alert is not charged. Timeout and every
durability error deny termination exactly once. See
`docs/AUTOSAVE_AND_RECOVERY.md`, ADR 025, and
`docs/STEP_10B_HANDOFF.md` for contracts and evidence.

## Step 10A real-file editing and manual save

Each successfully loaded real tab retains the same single
`Entity<DocumentBuffer>`, Source Editor, analysis session, Native Preview, and
Outline established by Steps 8B–9C. Persistence initialization adds path,
physical `FileRevision`, lifecycle identity, and renderer-neutral save state;
it does not add another text buffer. The formal Source Editor leaves
fail-closed read-only mode only after persistence initialization and the
application bootstrap's proof that the native termination bridge is installed
and its coordinator is attached. A permanent bridge failure preserves
Preview/Copy/Find while keeping real files read-only. The enabled editor then
uses its existing IME, transaction, clipboard mutation, search replacement,
and unified history paths.

The Workspace save core owns checked `DocumentPersistenceSession`,
`SaveGeneration`, `SaveTicket`, `SaveJob`, `SaveCompletion`, and
`SaveCoordinator` state. One persistence session runs at most one physical
writer and records a latest follow-up intent rather than racing writers. Jobs
move an immutable committed snapshot, its exact `DocumentSavePoint` candidate,
target, and explicit precondition to a caller-selected background executor;
Workspace owns neither GPUI entities nor full Markdown text.

Manual save is fixed as `snapshot_for_save` → prepare → background
`save_snapshot_atomic_blocking` → classify → acknowledge the captured
candidate → install returned `FileRevision`. An edit made while older bytes are
in flight therefore remains dirty. Foreign, stale, duplicate, and closed-
session completions cannot update state or resurrect a tab. Active composition
blocks capture, so transient marked text never enters persistence.

Opened files use `SavePrecondition::Unmodified` with the exact revision from
load or the last accepted disk write. A mismatch preserves disk and local text
and enters Conflict; Keep Local grants no implicit overwrite authority. A
post-rename directory-sync failure updates the known visible disk revision but
conservatively enters DurabilityUncertain and stays dirty, with an explicit
warning rather than a false success or false untouched-target claim.

Save As uses the locked GPUI public system panel. Session path, title, revision,
persisted tab path, and Workspace refresh/reveal intent change only after an
accepted successful write; cancellation or failure leaves the previous
identity intact. Source is editable and Preview remains read-only, while Cmd-S
from either mode saves the same document entity.

Dirty, saving, save-failed, and conflict states have separate tab signals.
Local tab close retains its Save/Don't Save/Cancel guard. Application
termination now adds `applicationShouldTerminate:` with `class_addMethod` to
the actual `GPUIApplicationDelegate`; the same object remains the AppKit
delegate and the verified arm64 encoding is `Q24@0:8@16`. Umark menu, Cmd-Q,
Dock Quit, Apple Event, last-window/native quit, and the debug probe converge
on `NSApplication terminate:` and one `NSTerminateLater` state machine. The
installation report also verifies return size 8, pointer width 64, unchanged
delegate identity, and preserved `applicationWillTerminate:`.

The initial request uses public
`NSObject performSelector:withObject:afterDelay:` (`terminate:`, nil, zero
delay). Synchronous termination re-entered GPUI while its mutable `App`
`RefCell` was live; main-dispatch deferral created a queue-ordering deadlock.
The delayed selector instead starts negotiation on the next AppKit run-loop
turn after the GPUI callback stack releases.

The application coordinator freezes editors, lets existing active/pending
save work settle before presenting the native `NSAlert`, and processes Save
All in exact sequence. Only Don't Save discards an unstarted pending-latest
candidate; it never cancels an active writer. Failed/conflicted/uncertain Save
and Cancel reply NO. Deferred conflicts drain sequentially after cancellation.
Final structural-state persistence rechecks the committed generation and
retries when superseded; Step 10C now performs this current-state proof both
before watcher ownership handoff and unconditionally after all watcher joins.
Unresolved/failed restore uses the explicit safe `PreservedExisting` policy
instead of writing partial state. No direct process exit or `cx.quit()`
bypasses the native route.

Step 10A adds no Autosave, untitled document, Recovery UI, watcher, Split,
file operations, or relative Markdown navigation. Force Quit, `SIGKILL`, power
loss, and crashes remain outside cooperative AppKit termination.

Native interaction passed clean Cmd-Q/menu/developer/external terminate and
last-window close; dirty Save, Don't Save, Cancel, conflict, permission
failure, multiple-tab choices, and repeated Quit behaved fail-closed with one
alert. A literal Dock-menu click is **Needs user manual verification** because
the available control surface could not obtain the Dock AX window. The
independent Step 10A quality gate passed 615 unit tests plus one doctest,
warning-denied Clippy/Rustdoc, the native runtime harness, and FFI F1. See
`docs/FILE_EDITING_AND_MANUAL_SAVE.md`,
`docs/adr/023-manual-save-and-dirty-session.md`, and
`docs/STEP_10A_HANDOFF.md`.

## Step 9C Preview, Source mode, and Outline integration

Each Ready `UiDocumentSession` now retains its Step 8B sole document entity and
Source Editor together with one `DocumentAnalysisSession`, one persistent
`NativePreview`, and a tab-local Source/Preview mode. Accepted background
analysis updates the existing Preview with the shared Render Document and
projects the same parse's Outline into a GPUI virtual list. Mode, theme, and
tab switches do not recreate document/editor/Preview entities or mutate the
document. Step 10D subsequently adds Split over those same entities; WYSIWYG
Edit remains absent.

Real files schedule a committed snapshot only after their background UTF-8
load is Ready. The editable development demo uses a 60 ms GPUI debounce and
formal editor change events. Composition invalidates pending/in-flight work,
marked text never enters Preview, and commit/cancel schedules fresh committed
analysis. Session, document identity, intent sequence, revision, coordinator,
parse generation, Preview generation, and duplicate classification prevent
late results or old row callbacks from changing a new tab/snapshot. Accepted
errors preserve last-good Preview/Outline and expose a Retry that allocates a
fresh generation.

The real Outline supports H1-H6 hierarchy, duplicate IDs, CJK/Emoji, current
heading, and Source/Preview reveal without mode or revision changes. Link
routing permits only validated HTTP/HTTPS/mailto through the macOS boundary;
fragments remain internal, unsafe schemes are rejected, and relative Markdown
was initially a safe not-yet-opened class. Step 10E now connects only that
class to checked local document navigation. Code copy uses GPUI's clipboard
and logs no literal.

Local PNG, JPEG, and static WebP decode runs through the public locked GPUI
path after background containment/symlink/ordinary-file/inode checks, a 32 MiB
compressed bound, and strict format/dimension/pixel preflight. One image is
limited to 16,384 px per side and 16,777,216 pixels; one Preview is limited to
two concurrent jobs, 32 decoded images, and 33,554,432 cached pixels (about
128 MiB BGRA). Stale completion and resource saturation are observable; cache
overflow becomes a Failed placeholder. GIF, SVG, AVIF, animated WebP, and
network images remain unsupported.

The isolated official-rustup gate passes 34 Preview tests, 54 Workspace tests,
73 UI tests, 148 Source Editor tests, 531 total unit tests plus one theme
doctest, warning-denied Clippy/Rustdoc, the locked dependency graph, and FFI F1.
The static library and Swift Probe remain arm64, and the Probe remains macOS
`minos 14.0`. The app built and launched, but the raw Cargo executable could
not be addressed by the available computer-control surface, so normal-close
and Step 7/8/9 visual/system acceptance remain explicitly pending user manual
verification. See `docs/PREVIEW_INTEGRATION.md`,
`docs/OUTLINE_SIDEBAR.md`, `docs/adr/022-preview-outline-and-analysis-integration.md`,
and `docs/STEP_9C_HANDOFF.md`.

## Step 9B document analysis and Outline coordination

`umark-workspace` now owns an executor-neutral `DocumentAnalysisSession` that
wraps the existing `ParseCoordinator`. Checked debounce intents, parse tickets,
document revision, session identity, and close/composition barriers make every
completion traceable and prevent obsolete work from replacing newer analysis.
The session stores no document text, Rope, GPUI entity, timer, executor, or
filesystem loader.

`ParsedDocument` now shares its render model as `Arc<RenderDocument>`.
Preview, Outline, source mapping, diagnostics, and reveal requests therefore
refer to the same accepted parse without O(n) cloning or a second parse.
Outline lookup supports render-node identity, current source position, and
previous/next heading navigation. An accepted latest error remains observable
while retaining the prior last-good result.

The Step 9B gate passes with 51 Workspace Core tests, 53 Markdown tests, 506
Workspace unit tests plus 1 theme doctest, warning-denied Clippy/Rustdoc, the
locked dependency graph, and FFI F1. The Rust static library and Swift Probe
remain arm64; the Probe remains a macOS binary with minimum version 14.0.
Production debounce scheduling, Preview/Outline views, mode switching, and
current-heading presentation were assigned to Step 9C and are now integrated
under the contracts above.

## Step 9A native Markdown Preview

`umark-preview` now accepts only `Arc<RenderDocument>` plus `UmarkTheme` and
renders native GPUI elements. Production dependencies are the locked GPUI,
`umark-render-model`, and `umark-theme`; there is no document, Markdown parser,
Workspace, filesystem, networking, HTML renderer, or WebView dependency. A
source audit test locks this boundary, and real GPUI Entity subscriptions
exercise visible-heading, classified-link, code-copy, and image-resource
events.

Locked GPUI `list`/`ListState` is the single runtime scroll and variable-height
measurement authority. Only visible top-level blocks plus 480 px overdraw are
created. Exact laid-out heading bounds support nested reveal and current-
heading events. A separate pure Fenwick planner tests measurement replacement,
bounded caching, overscan, width/theme invalidation, anchor preservation, and
10 MiB-equivalent many-block planning without competing with runtime scroll
coordinates.

Native semantics cover paragraph and nested inline styles, H1–H6, bullet and
ordered lists, read-only tasks, block quotes, code, aligned tables, thematic
breaks, inert raw content, safe links, and image placeholders. Front matter is
hidden by policy; raw HTML is displayed inertly; Mermaid/PlantUML remain an
honest unsupported fallback. Links are classified and emitted without opening;
images emit resource requests without path, disk, or network access. Giant
paragraph/compound, code, and table blocks have explicit byte/node/line/row
bounds, and giant code does not clone its full literal during render.

The targeted gate passes with 28 Preview tests, all-target warning-denied
Clippy, and warning-denied Rustdoc. The independent Step 9A full Workspace and
FFI F1 gate is recorded in `docs/STEP_9A_HANDOFF.md`. Application integration,
parse scheduling, Outline, local image decoding, language-specific code
highlighting, and complete VoiceOver validation remain outside Step 9A.

## Step 8B Workspace Shell integration

The locked public GPUI path panel now supplies multi-select Open File and
single-directory Open Folder. Public `ExternalPaths` handles Finder drops.
Markdown extension validation and canonical path preparation run away from
render; replacing a root clears the old tree while retaining open documents
as loose tabs. The Step 8A scan remains ignore-aware, hidden-by-default,
non-following for directory symlinks, bounded at 100,000 nodes/depth 128, and
generation-checked. The sidebar uses `WorkspaceUiModel` plus GPUI
`uniform_list`, so only visible rows become elements.

`TabModel` remains the pure ordering/deduplication authority. A renderer-side
load coordinator coalesces the same canonical path and rejects stale,
foreign, duplicate, or closed-session completions. Each Ready tab verifies
exactly one `Entity<DocumentBuffer>` shared with one formal Source Editor.
Loading, strict UTF-8/64 MiB/file-I/O errors, Retry, tab close variants, and
loose files have explicit states. Theme, tab, tree, and sidebar changes retain
the existing document entity.

Real files are fail-closed read-only: typing, IME mutation, deletion, history,
Cut, Paste, and Replace cannot mutate, while Copy, Find, selection, scroll, and
bounded viewport behavior remain. Native mutating Edit actions are unavailable
in read-only render state. The development demo remains separately editable.
There is no fake dirty dot and no claim that Source is the future Edit mode.

`PersistedApplicationStateV1` contains `ShellUiPreferences` and path-only
Workspace Restore V1. `umark-macos` resolves Application Support with exact
`dirs` 6.0.0; `umark-app` owns 4 MiB-bounded reads, 400 ms-debounced
generation-ordered background writes, same-directory temporary files, flush/
sync/atomic rename, corrupt-state backup, and a finite final-close flush under
GPUI's approximately 200 ms quit-hook ceiling. State contains no document
text, Undo, Recovery data, clipboard, parse/search data, or runtime IDs and
restores at most 100 tabs.

The Step 8B gate passes with 32 Workspace Core tests, 60 UI tests, 147 Source
Editor tests, 458 total Workspace unit tests, one theme doctest, warning-denied
Clippy/Rustdoc, and FFI F1. The native window built and launched, but native
panel/menu interaction and a normal-close exit could not be controlled by app
identity; those checks, plus Step 7 and Step 8 visual acceptance, remain
pending user manual verification. See
`docs/WORKSPACE_UI.md`, `docs/APPLICATION_STATE.md`,
`docs/adr/019-workspace-ui-and-restore.md`, and
`docs/STEP_8B_HANDOFF.md`.

## Step 8A Workspace Core

`umark-workspace` is the renderer-neutral model for
workspace roots, indexed tree metadata, prepared blocking scan jobs, pure tab
state, and Workspace Restore V1. Operational paths remain `PathBuf`/`OsString`;
the canonical path defines containment and deduplication while the user's
selected path remains available for display. A selected symlink root may
resolve to a directory, but descendant directory symlinks are never followed.

The sequential `ignore` walker honors repository ignore sources, hides dot
entries by default, and always excludes `.git`. Scans are bounded at 100,000
nodes and depth 128, use stable folder/Markdown/image/other natural ordering,
and preserve usable partial results with typed diagnostics. The caller runs
the prepared job on a background executor; coordinator generations reject
stale, foreign, or duplicate completions and can coalesce identical work.

Tree flattening is a virtual-list seam rather than a GPUI view allocation.
`TabModel` deduplicates canonical paths without owning document/editor
entities. Restore V1 contains only root/expanded/tab/active paths, is bounded,
and contains no contents, runtime IDs, Undo, Recovery, or clipboard. Its
standard JSON `PathBuf` encoding fails explicitly for a non-UTF-8 Unix path
rather than persisting a lossy replacement.

Exact new direct pins are `ignore` 0.4.33 (default features disabled), `serde`
1.0.229 (`derive`), and `serde_json` 1.0.151; the crate reuses `thiserror`
2.0.20. No GPUI, AppKit, Tokio/async-std, or `notify` dependency is introduced.
Automated validation passed: 32 `umark-workspace` unit tests, 417 total
Workspace tests (416 unit plus one doctest), warning-denied Clippy/Rustdoc,
the locked dependency checks, and the arm64/macOS 14 FFI F1 probe. See
`docs/WORKSPACE_CORE.md`, `docs/WORKSPACE_RESTORE_STATE.md`,
`docs/adr/018-workspace-tree-and-session-model.md`, and
`docs/STEP_8A_HANDOFF.md`.

## Step 7 formal application shell

`apps/umark-app` now owns the 1120 × 760 native window and Umark/Edit/View
menus while `umark-ui` owns renderer-specific chrome and transient shell
state. Locked public `gpui-component::TitleBar` behavior retains genuine
macOS traffic lights and normal native window drag/control behavior; no fake
controls, private AppKit calls, Swift host, or unsafe bridge were introduced.

The Step 7 shell launched into an honest Welcome surface with file/outline
placeholders. Step 8B replaced only the file/tree/tab/document placeholders;
its Edit/Preview/Split chrome remained explicitly disabled and no heading,
dirty state, or unsupported operation was fabricated. Steps 9C and 10D later
enable truthful Source/Preview/Split over real sessions without claiming
WYSIWYG Edit. The 236 px left and 220 px right panels
still resize within 180–420 px and restore their last expanded widths.
Responsive layout retains temporary right-first and then left collapse
without overwriting the user's manual visibility preference.

`ThemePreference` resolves System/Light/Catppuccin Macchiato at the app/UI
boundary. A single semantic adapter maps renderer-neutral Umark tokens into
GPUI/gpui-component chrome and updates the existing Source Editor theme in
place. Settings exposes only this live Appearance choice and real About data.
Step 8B serializes the existing `ShellUiPreferences` through the app-state
boundary; Settings itself still performs no disk I/O.

The development surface receives one shell-owned `Entity<DocumentBuffer>`;
surface/theme switches do not recreate it. Formal editing stays in
`umark-source-editor`. Debug builds retain Source Editor Demo, IME Spike, and
Low-Level Input Spike entries without mixing them into Welcome or Settings.
The locked automated gate passes with 32 `umark-ui` tests, 142 Source Editor
tests, 385 total Workspace tests, strict Workspace Clippy/Rustdoc, and FFI
F1 (arm64, macOS `minos 14.0`). Native-window appearance and interaction still
await the user's visual acceptance.
See `docs/APP_SHELL.md`, `docs/adr/017-formal-application-shell.md`, and
`docs/STEP_7_HANDOFF.md`. Step 7 visual acceptance remains intentionally
pending; Step 8B extends rather than replaces its accepted Shell contracts.

## Step 6A semantic theme system

`umark-theme` is now a real crate: zero third-party dependencies,
`#![forbid(unsafe_code)]`, and renderer-neutral semantic tokens only.
`Color` provides WCAG luminance/contrast math; `ThemeId` compares by string
value; `UmarkTheme` bundles chrome (21 tokens), editor (17), Markdown (22),
syntax (20), Quick Look (15), and complete typography behind one identity.

Two built-ins validate: `umark.light` (restrained monochrome light, `#007AFF`
accent) and `catppuccin.macchiato` (canonical palette with blue accent and
neutral chrome). The registry constructs fresh values on demand — no mutable
globals and no runtime file loading. `UmarkTheme::validate()` enforces
non-empty id/name, opacity of essential tokens, finite/minimum typography
metrics, line height ≥ font size, non-increasing H1–H6 scale, tab width
`1..=16`, and body-text contrast ≥ 4.5 in both appearances.

GPUI conversion stays out of the crate; `umark-source-editor/src/theme.rs`
becomes the first adapter in Step 6B. See `docs/THEME_SYSTEM.md`,
`docs/adr/013-semantic-theme-system.md`, and `docs/STEP_6A_HANDOFF.md`.

## Step 6B formal source editor core

`umark-source-editor` now contains the formal editor path: `editor.rs`
(injection, edit entry points, actions, render), `buffer_bridge.rs` (headless
UTF-16/transaction/composition bridge), `input_handler.rs` (locked-GPUI
`EntityInputHandler`), `layout.rs` + `selection_geometry.rs` + `element.rs`
(visible-lines-only viewport, shaped geometry shared by caret/selection/
underline/candidate bounds), `editor_state.rs` (interactive state only),
`events.rs`, `actions.rs`, and `theme.rs` (the sole `umark-theme → gpui`
conversion point).

Composition follows the verified Step 3C-2C machine exactly; committed input
always becomes one revision-guarded transaction; Undo/Redo restore recorded
selections regardless of the caret. The internal graph gained one documented
edge (`umark-ui → umark-document`) so the demo page can create the shared
buffer entity; ADR-006 and the executable check both reflect it. See
`docs/SOURCE_EDITOR_CORE.md`, `docs/adr/014-document-backed-source-editor.md`,
and `docs/STEP_6B_HANDOFF.md`.

## Step 6C grapheme-safe interactions

`umark-source-editor` gained `grapheme.rs` (GraphemeCursor engine fed by the
new document chunk API), `editing.rs` (cluster-atomic Backspace/Delete as one
history unit), `navigation.rs` (macOS keyboard matrix over a testable
`VisualXProvider`), and `clipboard.rs` (staged Cut with write-before-delete
atomicity, one-transaction Paste, trait-injected platform seam). The
document core exposes exactly two new methods (`chunk_at_utf8`,
`chunk_beginning_at_utf8`) and stays Ropey-private. See
`docs/SOURCE_EDITOR_INTERACTIONS.md`,
`docs/adr/015-grapheme-selection-and-clipboard.md`, and
`docs/STEP_6C_HANDOFF.md`.

## Step 6D viewport, search, highlighting

`umark-source-editor` gained `viewport.rs` (formal scroll/cache/invalidation
state), `highlighting.rs` (SyntaxCoordinator/Job/Completion over
tree-sitter-md with the official highlight queries plus a typed supplement),
and `search.rs` (generation-tied coordinator with one materialization per
generation on a worker thread). The element paints a gutter, colored runs
from accepted highlight spans, find-match quads, and degrades lines beyond
20 000 shaped bytes. Incremental InputEdit reuse is deliberately not
implemented (dual-tree grammar), documented as full background parse with
stale rejection. See `docs/SOURCE_EDITOR_VIEWPORT.md`,
`docs/SOURCE_HIGHLIGHTING.md`, `docs/SOURCE_SEARCH.md`,
`docs/adr/016-source-editor-viewport-and-highlighting.md`, and
`docs/STEP_6D_HANDOFF.md`.

## Step 5A renderer-neutral semantic model

`umark-render-model` remains a zero-dependency leaf. It exposes owned semantic
paragraph, H1–H6 heading, quote, bullet/ordered/task list, code, table,
thematic-break, raw block, text/formatting, link, image, break, and raw inline
types. Unicode, combining sequences, Emoji, NUL, code info strings, and inert
raw source are preserved without a source-buffer borrow.

`RenderNodeId` is a non-zero snapshot-local identity. One document-wide
namespace covers blocks, inlines, list items, table rows, and table cells;
cross-revision reconciliation is explicitly deferred. Whole-document
validation rejects duplicate identities and heading anchors, invalid ordered
starts, malformed tables, and inconsistent code-language caches.

Source geometry remains separate: Step 5B joins the same IDs to typed
`umark-document::SourceSpan` values in `umark-markdown::SourceMap`. No Ropey,
Comrak, document, parser, editor, filesystem, GPUI, AppKit, or Swift type enters
the renderer-facing crate.

Plain-text extraction requires an explicit break and raw-source policy. It
uses semantic link labels and image alternative content, never destinations,
and never executes raw input.

## Step 5B Markdown core

`umark-markdown::parse_snapshot` consumes an immutable committed
`DocumentSnapshot` plus owned `MarkdownOptions` and returns an owned
`ParsedDocument`. It intentionally materializes the source exactly once at the
background whole-document parse boundary, creates a local Comrak arena, and
drops both before returning. Parsing never mutates the snapshot or buffer.

The Workspace pins `comrak = 0.54.0` exactly with default features disabled.
The resolved Comrak feature set is empty; its dependency tree contains no CLI,
Clap, Syntect, Oniguruma, XDG integration, async runtime, GPUI, or AppKit.
Defaults implement CommonMark 0.31.2 with GFM tables, tasks, strikethrough,
autolinks, and tag filtering plus exact front matter and escaped-character
spans. Unsupported extensions remain explicitly disabled.

One checked, snapshot-local non-zero ID namespace covers every block, inline,
list item, table row, and table cell. The renderer model, parsed tree,
`SourceMap`, `MarkerMap`, and outline reuse these IDs; they deliberately make
no cross-revision identity promise.

Comrak's one-based inclusive UTF-8 byte positions are converted into exact
zero-based half-open `SourceSpan` values using authoritative snapshot line
APIs and boundary round trips. LF, CRLF, lone CR, mixed endings, CJK, Emoji,
and combining text are covered. CRLF remains one line break while mapped spans
retain both bytes. A narrowly observed Comrak 0.54 later-line, column-zero
container end sentinel is accepted only when it is provably an exclusive
later line start; every other zero or invalid coordinate fails.

`MarkerMap` stores only delimiters proven from validated original source for
headings, emphasis/strong/strike, inline code, links/images, lists/tasks,
quotes, fences, thematic breaks, and table delimiters. Missing or ambiguous
markers produce stable diagnostics and `ReadOnlyStructured`/`RawFallback`
rather than guessed punctuation. HTML, exact front matter, and unsupported
diagram fences remain inert exact raw slices. Outline generation reuses parsed
headings and creates unique Unicode-safe anchors without reparsing.

## Step 5C revision-aware Parse Service

`ParseCoordinator::prepare` accepts only a `DocumentSnapshot` whose provenance
contains committed text. It binds permanently to the first snapshot's opaque
process-local `DocumentIdentity`, rejects another document even when revisions
coincide, and rejects a retained revision older than its latest request. These
errors occur before coalescing, generation allocation, or state mutation.

Each distinct valid request receives a checked `ParseGeneration`; exact latest
revision plus exact `MarkdownOptions` coalesces without allocating or launching
another job. Ticket-guarded invalidation prevents a stale lifecycle callback
from invalidating newer work. Generation exhaustion is explicit and atomic;
it never wraps.

Tickets are also bound to an opaque coordinator identity. Completion
classification distinguishes `ForeignCoordinator`, `StaleRevision`,
`StaleGeneration`, `Duplicate`, and `Accepted` in deterministic order. Only
the exact valid latest ticket can update coordinator state. A cheaply cloned,
Arc-backed completion supports real duplicate delivery without deep-cloning a
large parse tree.

An accepted success becomes last-good and clears the latest accepted error.
An accepted latest error advances the accepted revision and remains observable
without erasing last-good; any foreign/stale/duplicate success or error is
state-neutral. The coordinator retains neither `DocumentBuffer`, snapshot,
Rope, Comrak state, source borrow, nor a complete parse-input `String`.

The production module contains no executor, thread creation, timer, debounce,
hard cancellation, filesystem access, document mutation, GPUI, or Tokio.
Tests move jobs through `std::thread`, exercise revisions 1/2/3 completing
2→1→3, 20 shuffled committed edits, composition invalidation and transient
rejection, foreign document/session identity, revision regression, last-good
error policy, duplicate delivery, and latest/stale 10 MiB worker completions.

## Accepted document core and current dependencies

`umark-document` has exactly three production dependencies and no internal
Umark dependency:

```text
umark-document
├── ropey = 1.6.1 (default features off; simd + cr_lines)
├── sha2 = 0.10.9
└── thiserror = 2.0.20
```

`unicode_lines` is intentionally disabled. LF, CRLF, and standalone CR are
logical line endings; CRLF is one break, while U+2028 remains ordinary text.

The public model consists of:

- `DocumentBuffer`, `DocumentSnapshot`, `DocumentIdentity`, and
  `DocumentRevision`;
- `Utf8Offset`, `Utf16Offset`, `CharOffset`, and `LineIndex`;
- `OffsetEncoding`, `DocumentError`, and `SourceSpan`;
- `AnchorBias`, `TextAnchor`, and directional `Selection`; and
- `TextEncoding`, `Utf8Bom`, `DocumentMetadata`, and `LineEnding`.

UTF-8 byte offsets are canonical. UTF-16 exists for platform boundaries and
char offsets count Unicode scalar values. Every fallible conversion verifies
the requested boundary by round trip, accepts the one-past-end document
position, and rejects an interior UTF-8 byte, interior surrogate position,
out-of-range coordinate, reversed span, or invalid line index without
clipping or panicking.

The Ropey `Rope` remains a private field. Read APIs provide chunk iteration,
explicit full materialization, allocated span/line extraction, exact position
conversion, and line spans with or without their delimiter. Empty documents
have one empty line; a trailing line ending produces Ropey's final empty line.
Metadata records UTF-8 encoding, BOM state, and the preferred future line
ending without normalizing stored text.

`DocumentBuffer::snapshot` clones Ropey's shared structure without first
materializing the text. A snapshot is immutable, `Send + Sync`, and retains
its captured text, metadata, revision, committed/transient provenance, and
opaque document identity after the source buffer changes. The read-only
identity distinguishes independent documents with coincident revisions
without becoming a persisted file/content ID.

The only mutation foundation is `replace_primitive`, which is `pub(crate)`.
It validates before mutation, applies a replacement atomically through a
cloned rope, advances a checked revision exactly once for a real change, and
leaves both text and revision unchanged for a no-op or invalid input. Step 4C
keeps it private beneath the formal public transaction/composition layer; no
downstream crate can bypass that layer.

The crate source declares `#![forbid(unsafe_code)]`. Production code contains
no `unwrap`, `expect`, `todo!`, `unimplemented!`, or `panic!` path.

## Step 4C transaction implementation

Committed text changes now enter through one `EditTransaction` API. Each
transaction carries pre-state `TextEdit` spans, directional selection before
and after, descriptive `EditKind`, expected `DocumentRevision`, and an optional
explicit `TransactionGroup`. Construction sorts edits while preserving caller
indices, rejects overlap and all same-start ambiguity, and application rejects
stale revisions and inexact UTF-8 geometry.

Changed edits are prepared against the same pre-state and applied from right
to left to a structurally shared Rope candidate. Candidate text and the
post-edit selection validate before publication. Errors preserve text,
revision, dirty identity, Undo, and Redo. Content no-ops create no history, do
not clear Redo, and do not advance revision; each actual primitive change
advances revision once.

`TextAnchor::transformed_by` and `AnchorTransform` implement checked insertion,
deletion, and replacement migration. Insertion bias distinguishes staying
before inserted bytes from following them. Non-empty replacement resolves
start/interior anchors to the selected new edge and maps the old exclusive end
to the new exclusive end. Both selection endpoints migrate without losing
direction or bias. Applied and history outcomes expose exact no-op-free edit
geometry for view-owned durable anchors.

`UndoHistory` is document-owned and stores only affected deleted/inserted
fragments plus geometry and transaction metadata. Undo/Redo validates live
fragments and restores recorded directional selections independently of the
view's current caret. Adjacent commands with one explicit group token replay
as one unit; new changed input clears Redo.

Dirty state compares a document-bound `DocumentSavePoint` with a branch-unique
committed content-state identity rather than a boolean or document revision.
`snapshot_for_save()` captures immutable bytes and their exact candidate while
closing transaction grouping; `acknowledge_saved()` marks only that candidate
after durable I/O. Later edits therefore remain dirty, Undo can return to the
persisted state after its technical revision advances, and a candidate from a
different document is rejected.

Input-method composition captures only its original/current affected
fragments. Begin/update is transient, commit creates at most one
original-to-final history transaction, and cancel restores exact bytes and
selection without history or redo invalidation. Committed transactions,
Undo/Redo, save-point capture/marking, and committed snapshots are blocked
during composition. Empty marked text cancels an active composition and is
ignored while idle; an unmark event reports ambiguity without guessing commit
or cancel. Transient and cancel outcomes keep parse/autosave gates closed.

QuickCheck 1.1.0 is an exact, default-features-disabled, test-only dependency.
The property suite runs three properties with 256 successful cases each,
maximum 2048 generated attempts, size 24, and fixed seeds ending in `4331`,
`4332`, and `4333` for reproducibility. It does not enter the production graph
or FFI archive.

## Step 4D file and Recovery implementation

`load_utf8_file_blocking` accepts only regular, non-symlink UTF-8 files. It
strips only a physical leading UTF-8 BOM, reports invalid UTF-8 at the exact
absolute disk offset, and preserves all decoded text bytes. Preferred line
ending is detected by CRLF/LF/CR majority with first-occurrence tie-breaking;
no text is normalized, trimmed, or formatted.

`FileRevision` combines the physical byte length with a SHA-256
`FileContentHash` over every disk byte, including BOM. It is a deterministic
content observation rather than a timestamp or monotonic counter. Save callers
must explicitly choose `Missing`, `Unmodified(revision)`, or `Any` rather than
receive an implicit overwrite policy.

`save_snapshot_atomic_blocking` streams BOM metadata and Rope snapshot chunks
to a same-directory `create_new` temporary file, copies existing permissions,
flushes and syncs data, rechecks the precondition, atomically renames, and
syncs the directory. Every rename-before failure explicitly cleans the temp;
cleanup failure retains both errors. A rename-after directory-sync error says
the new revision was committed but durability is uncertain.

Load and save are bounded to 64 MiB of physical bytes, with save-side BOM bytes
included before any disk mutation. File and Recovery writers also reject a
Snapshot carrying transient input-method provenance. Direct current-state
`mark_saved` was removed; only the `DocumentSavePoint` paired with the bytes
actually persisted can be acknowledged.

`RecoveryStore` maps a SHA-256 `RecoveryId` to one fixed filename. Version 1
authenticates magic/version, the embedded identifier, document metadata and
revision, optional source revision and raw Unix path, bounded UTF-8 payload,
and the whole-record checksum. Reading rejects all ambiguity and returns an
explicit candidate; the blocking read prebuilds its revision-zero, dirty Rope
buffer, and `into_document` moves it without a second full copy. Recovery
payloads are bounded to 64 MiB; contiguous `text()` is a lazy O(n) cache.
Writes return `RecoveryRevision`, and `remove_if_current_blocking` preserves a
superseding record while treating absence idempotently. Store clones serialize
operations; Workspace must share one handle per root because independent
handles and processes are outside that compare/unlink lock.

## Dependency and FFI regression

The Step 4A internal dependency graph remains exact and acyclic. Step 6A adds
no package and no internal dependency edge: `umark-theme` resolves to the
standard library only. Comrak remains only through `umark-markdown`,
`umark-render-model` remains a zero-dependency leaf, and the locked GPUI
revisions did not move.

The Step 9C FFI rebuild returned exactly `F1`: arm64 static library and Swift
Probe, platform macOS, minos 14.0.

The fresh Step 10A-R / Step 10A FFI rebuild returned exactly `F1`: staticlib
and Swift Probe are arm64, the Probe platform is macOS, and minos is 14.0.

The Step 10B and fresh Step 10C FFI rebuilds each returned exactly `F1`:
staticlib and Swift Probe are arm64, the Probe platform is macOS, and minos is
14.0. Notify changes the application dependency graph but does not enter the
`umark-ffi -> umark-markdown -> umark-document` staticlib path; no FFI ABI
changed.

Step 10D adds no dependency or internal edge. Its final isolated FFI rebuild
remains exactly F1, arm64, and macOS minos 14.0.

Step 10E adds Rustix only to the Workspace application path and expands already
locked public objc2 AppKit/Foundation features for Trash/Finder. Neither enters
the `umark-ffi -> umark-markdown -> umark-document` path and no ABI changed.
The isolated Step 10E FFI rebuild returned exactly `F1`: staticlib and Swift
Probe are arm64, the Probe platform is macOS, and minos is 14.0.

Step 11C adds no dependency, internal crate edge, ABI change, or release-target
change. Its fresh isolated FFI rebuild returned exactly `F1`: staticlib and
Swift Probe remain arm64, the Probe platform is macOS, and minos is 14.0.

Step 11D adds no dependency, internal crate edge, ABI change, or release-target
change. Its fresh isolated FFI rebuild returned exactly `F1`: the staticlib and
Swift Probe are arm64, the Probe platform is macOS, and minos is 14.0.

## Step 11D quality gate

| Validation | Result |
|---|---|
| Focused `umark-rich-editor` suite | **248 passed, 0 failed** |
| Focused `umark-markdown` suite | **57 passed, 0 failed** |
| Focused `umark-ui` suite | **206 passed, 0 failed** |
| Full Workspace tests | **1,110 unit/integration + 1 doctest passed, 0 failed** |
| Workspace check / all-target Clippy `-D warnings` | **Passed** |
| Rustfmt / `git diff --check` | **Passed** |
| Entity identity / V4 migration / mode and outline integration | **Passed, including 10 MiB and stale-result gates** |
| Warning-denied Rustdoc | **Passed** |
| GPUI revision / exact crate graph | **Passed; locked revisions unchanged** |
| FFI staticlib / Swift Probe | **F1; both arm64; Probe macOS minos 14.0** |
| Native application launch | **Built/launched; termination and Recovery gates passed; normal close manual-pending** |
| Native/manual Edit/Preview/Split scenarios | **Needs user manual verification** |

Resolve the independent completion SHA after commit with
`git log -1 --format=%H -- docs/STEP_11D_HANDOFF.md` and verify subject
`feat(editor): complete edit preview and split modes`.

## Step 11C quality gate

| Validation | Result |
|---|---|
| Focused `umark-markdown` suite | **57 passed, 0 failed** |
| Focused `umark-rich-editor` suite | **245 passed, 0 failed** |
| Focused `umark-preview` suite | **37 passed, 0 failed** |
| Focused `umark-ui` suite | **191 passed, 0 failed** |
| Full Workspace tests | **1,092 passed, 0 failed** |
| Workspace check / all-target Clippy `-D warnings` | **Passed** |
| Rustfmt / `git diff --check` | **Passed** |
| Exact marker, CRLF, Unicode, IME, fence-hazard suites | **Covered by focused tests** |
| Semantic-region invalidation and anchor migration | **Covered by focused tests** |
| 10 MiB / unified 256 KiB fallback behavior | **Covered by focused tests** |
| Warning-denied Rustdoc | **Passed** |
| GPUI revision / exact crate graph | **Passed** |
| FFI staticlib / Swift Probe | **F1; both arm64; Probe macOS minos 14.0** |
| File-backed Rich image end to end | **Step 11D integration / manual verification pending** |
| Native/manual Rich interaction scenarios | **Needs user manual verification (pending)** |

Resolve the independent completion SHA after commit with
`git log -1 --format=%H -- docs/STEP_11C_HANDOFF.md` and verify subject
`feat(rich-editor): add block markdown editing and fallbacks`.

## Step 10E quality gate

| Validation | Result |
|---|---|
| Focused `umark-workspace` suite | **160 passed, 0 failed** |
| Focused `umark-ui` suite | **186 passed, 0 failed** |
| Focused `umark-macos` suite | **31 passed, 0 failed** |
| New/name/collision/containment operations | **Covered by focused tests** |
| File/directory/subtree retarget and same-entity policy | **Covered by focused tests** |
| Watcher/persistence/Recovery retarget | **Covered by focused tests** |
| Trash/Finder typed planning and failure policy | **Covered by focused tests** |
| Relative Workspace/Loose/CJK/Emoji/non-UTF-8 navigation | **Covered by focused tests** |
| Fragment reveal / missing anchor | **Covered by focused tests** |
| 10 MiB Rename/Move identity | **Covered by focused tests** |
| Official rustup / GPUI revision / exact crate graph | **Passed** |
| Workspace check / Rustfmt / all-target Clippy `-D warnings` | **Passed** |
| Full Workspace tests | **837 unit + 1 doctest passed, 0 failed** |
| Warning-denied Rustdoc | **Passed** |
| FFI staticlib / Swift Probe | **F1; both arm64; Probe macOS minos 14.0** |
| Clean native termination smoke | **Final flush completed; Cargo exit 0** |
| 35 native/manual scenarios | **Needs user manual verification (pending)** |
| `git diff --check` | **Passed** |

Resolve the independent completion SHA after commit with
`git log -1 --format=%H -- docs/STEP_10E_HANDOFF.md` and verify subject
`feat(workspace): add file operations and Finder integration`.

## Step 10D quality gate

| Validation | Result |
|---|---|
| Focused `umark-source-editor` suite | **149 passed, 0 failed** |
| Focused `umark-preview` suite | **36 passed, 0 failed** |
| Focused `umark-ui` suite | **159 passed, 0 failed** |
| Mode/identity/divider/narrow/restore/Outline policies | **Covered by focused tests** |
| Official rustup / GPUI revision / exact crate graph | **Passed** |
| Workspace check / Rustfmt / all-target Clippy `-D warnings` | **Passed** |
| Full Workspace tests | **755 unit + 1 doctest passed, 0 failed** |
| Warning-denied Rustdoc | **Passed** |
| 10 MiB Split | **Passed in the focused and complete Workspace gates** |
| FFI staticlib / Swift Probe | **F1 / arm64 / macOS minos 14.0** |
| Native/manual Split and restoration flows | **Needs user manual verification (pending)** |
| `git diff --check` | **Passed** |

The independent completion SHA will be the commit containing
`docs/STEP_10D_HANDOFF.md`; resolve it with `git rev-parse HEAD^0` after the
required Step 10D subject is committed.

## Step 10C quality gate

| Validation | Result |
|---|---|
| Official rustup Rust 1.97.1 / arm64 / macOS 14 | **Passed** |
| GPUI revision / exact 15-package graph | **Passed; unchanged** |
| `cargo tree -p umark-workspace --locked` | **Passed: Notify 8.2.0, macOS FSEvents only, no Tokio** |
| Workspace check / Rustfmt / all-target Clippy `-D warnings` | **Passed** |
| `umark-document` | **107 passed** |
| `umark-workspace` | **119 passed** |
| `umark-ui` | **140 passed** |
| `umark-app` | **50 passed** |
| Full Workspace | **731 unit tests plus 1 doctest passed** |
| Warning-denied Rustdoc | **Passed** |
| 10 MiB external reload | **Passed** |
| FFI staticlib / Swift Probe | **F1; both arm64; Probe macOS minos 14.0** |
| Native/manual watcher and conflict flows | **Needs user manual verification (pending)** |
| `git diff --check` | **Passed** |

The independent completion SHA is the commit containing
`docs/STEP_10C_HANDOFF.md`; resolve it with `git rev-parse HEAD^0` after the
Step 10C commit is checked out.

## Step 10B quality gate

| Validation | Result |
|---|---|
| Official rustup Rust 1.97.1 / arm64 / macOS 14 | Passed, exit 0 |
| GPUI revision / exact crate graph | Passed; locked revision unchanged; 15 packages |
| Workspace check / Rustfmt / all-target Clippy `-D warnings` | Passed, exit 0 |
| `umark-document` | 100 passed, 0 failed |
| `umark-workspace` | 92 passed, 0 failed |
| `umark-ui` | 127 passed, 0 failed |
| `umark-app` | 43 passed, 0 failed |
| Full Workspace | 677 unit tests + 1 doctest passed, 0 failed |
| Warning-denied Rustdoc | Passed, exit 0 |
| FFI | Exit 0, exactly F1 |
| Staticlib | `target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a`, arm64 |
| Swift Probe | `/tmp/umark-ffi-spike`, arm64 / macOS / minos 14.0 |
| Latest app runtime | Recovery writable probe completed before editing gate; visible normal close manual-pending because Mac was locked |
| `git diff --check` | Passed, exit 0 |

## Step 10A quality gate

| Validation | Result |
|---|---|
| Official rustup Rust 1.97.1 / arm64 / macOS 14 | Passed, exit 0 |
| GPUI revision / exact crate graph | Passed; locked revision unchanged; 15 packages |
| Locked metadata | Passed; 15 members / 889 packages |
| `cargo tree -p umark-macos --locked` | Passed, exit 0 |
| Workspace check / Rustfmt / all-target Clippy `-D warnings` | Passed, exit 0 |
| `umark-macos` | 17 unit tests passed + runtime termination harness passed |
| Runtime panic probe | Intentional panic caught fail-closed; harness passed |
| `umark-workspace` | 72 passed, 0 failed |
| `umark-ui` | 97 passed, 0 failed |
| `umark-app` | 36 passed, 0 failed |
| Full Workspace | 615 unit tests + 1 doctest passed, 0 failed |
| Warning-denied Rustdoc (`umark-macos`, `umark-workspace`, `umark-ui`) | Passed, exit 0 |
| FFI | Exit 0, exactly F1 |
| Staticlib | `target/ffi-rustup-1.97.1/aarch64-apple-darwin/debug/libumark_ffi.a`, arm64 |
| Swift Probe | `/tmp/umark-ffi-spike`, arm64 / macOS / minos 14.0 |
| Latest-source Cargo run + external native termination | Delegate/flush/reply completed; exit 0 |
| `git diff --check` | Passed, exit 0 |

## Prior accepted quality gate (Step 9C)

| Validation | Result |
|---|---|
| GPUI revision check | Locked revisions unchanged |
| Exact internal dependency graph check | 15-package graph passed |
| Locked Cargo metadata | Passed |
| Locked dependency trees | Passed; single GPUI source and exact production pins retained |
| `cargo tree -p umark-ui --locked` | Passed; locked single GPUI source retained |
| Workspace check | Passed |
| Rustfmt check | Passed |
| Workspace Clippy with `-D warnings` | Passed |
| `cargo test -p umark-preview --locked` | 34 passed, 0 failed |
| `cargo test -p umark-workspace --locked` | 54 passed, 0 failed |
| `cargo test -p umark-ui --locked` | 73 passed, 0 failed |
| Workspace tests | 531 unit tests passed, 0 failed + 1 theme doctest |
| Warning-denied Rustdoc | Passed |
| FFI Spike test | Rebuilt and returned exactly `F1`; staticlib and Swift Probe arm64 / macOS minos 14.0 |
| Native application smoke | Built and window launched; panel/menu/normal-close exit pending user verification |
| `git diff --check` | Passed |

## Documentation

- Manual update product contract: `docs/UPDATE_CHECKING.md`.
- Update threat and trust model: `docs/UPDATE_SECURITY_MODEL.md`.
- GitHub Release update architecture decision:
  `docs/adr/045-github-release-update-checking.md`.
- Step 15E handoff: `docs/STEP_15E_HANDOFF.md`.
- Finder Quick Look product contract: `docs/QUICK_LOOK.md`.
- Finder Extension contract: `docs/QUICK_LOOK_EXTENSION.md`.
- Finder Extension testing: `docs/QUICK_LOOK_TESTING.md`.
- Data-based Extension architecture decision:
  `docs/adr/039-data-based-quicklook-extension.md`.
- Step 13D handoff: `docs/STEP_13D_HANDOFF.md`.
- Step 13D original blocker evidence and resolution: `docs/BLOCKED_13D.md`.
- Swift Quick Look Core contract: `docs/QUICK_LOOK_SWIFT_CORE.md`.
- Quick Look attachment loading architecture decision:
  `docs/adr/038-quicklook-attachment-loading.md`.
- Step 13C handoff: `docs/STEP_13C_HANDOFF.md`.
- Quick Look FFI payload contract: `docs/QUICK_LOOK_FFI.md`.
- Quick Look FFI architecture decision:
  `docs/adr/037-quicklook-ffi-payload.md`.
- Step 13B handoff: `docs/STEP_13B_HANDOFF.md`.
- Safe Quick Look HTML contract: `docs/QUICK_LOOK_HTML.md`.
- Safe Quick Look HTML architecture decision:
  `docs/adr/036-safe-quicklook-html-renderer.md`.
- Step 13A handoff: `docs/STEP_13A_HANDOFF.md`.
- Final Rich product integration: `docs/RICH_EDITOR_INTEGRATION.md`.
- Edit / Preview / Split contract: `docs/EDIT_PREVIEW_SPLIT_MODES.md`.
- Final editor-mode integration architecture decision:
  `docs/adr/032-final-editor-mode-integration.md`.
- Step 11D handoff: `docs/STEP_11D_HANDOFF.md`.
- Rich block-editing contract: `docs/RICH_EDITOR_BLOCK_EDITING.md`.
- Rich fallback contract: `docs/RICH_EDITOR_FALLBACKS.md`.
- Block-editing and fallback architecture decision:
  `docs/adr/031-block-editing-and-fallback-policy.md`.
- Step 11C handoff: `docs/STEP_11C_HANDOFF.md`.
- Rich Editor architecture: `docs/RICH_EDITOR_ARCHITECTURE.md`.
- Rich projection and position contract: `docs/RICH_PROJECTION.md`.
- Source-driven Rich Editor architecture decision:
  `docs/adr/029-source-driven-rich-editor.md`.
- Step 11A handoff: `docs/STEP_11A_HANDOFF.md`.
- Workspace file-operation contract: `docs/WORKSPACE_FILE_OPERATIONS.md`.
- Relative Markdown navigation contract: `docs/RELATIVE_MARKDOWN_LINKS.md`.
- Workspace file-operation architecture decision:
  `docs/adr/028-workspace-file-operations.md`.
- Step 10E handoff: `docs/STEP_10E_HANDOFF.md`.
- Source / Preview Split contract: `docs/SPLIT_MODE.md`.
- Source / Preview Split architecture decision:
  `docs/adr/027-source-preview-split-mode.md`.
- Step 10D handoff: `docs/STEP_10D_HANDOFF.md`.
- File-watching and external-conflict contract:
  `docs/FILE_WATCHING_AND_CONFLICTS.md`.
- File-watching and conflict architecture decision:
  `docs/adr/026-file-watcher-and-conflict-policy.md`.
- Step 10C handoff: `docs/STEP_10C_HANDOFF.md`.
- Autosave and Recovery contract: `docs/AUTOSAVE_AND_RECOVERY.md`.
- Autosave and Recovery architecture decision:
  `docs/adr/025-autosave-and-recovery-orchestration.md`.
- Step 10B handoff: `docs/STEP_10B_HANDOFF.md`.
- Native cancellable-termination contract:
  `docs/MACOS_TERMINATION_BRIDGE.md`.
- Native termination architecture decision:
  `docs/adr/024-cancellable-macos-termination.md`.
- Original blocker history and resolution: `docs/BLOCKED_10A.md`.
- Manual-save contract: `docs/FILE_EDITING_AND_MANUAL_SAVE.md`.
- Manual-save and dirty-session architecture decision:
  `docs/adr/023-manual-save-and-dirty-session.md`.
- Step 10A handoff: `docs/STEP_10A_HANDOFF.md`.
- Workspace UI contract: `docs/WORKSPACE_UI.md`.
- Application-state contract: `docs/APPLICATION_STATE.md`.
- Workspace UI/restore architecture decision:
  `docs/adr/019-workspace-ui-and-restore.md`.
- Step 8B completion record: `docs/STEP_8B_HANDOFF.md`.
- Workspace Core contract: `docs/WORKSPACE_CORE.md`.
- Workspace Restore V1 contract: `docs/WORKSPACE_RESTORE_STATE.md`.
- Workspace tree/session architecture decision:
  `docs/adr/018-workspace-tree-and-session-model.md`.
- Step 8A completion record: `docs/STEP_8A_HANDOFF.md`.
- Application Shell contract: `docs/APP_SHELL.md`.
- Step 7 completion record: `docs/STEP_7_HANDOFF.md`.
- Viewport contract: `docs/SOURCE_EDITOR_VIEWPORT.md`.
- Highlighting contract: `docs/SOURCE_HIGHLIGHTING.md`.
- Search contract: `docs/SOURCE_SEARCH.md`.
- Viewport/highlighting architecture decision:
  `docs/adr/016-source-editor-viewport-and-highlighting.md`.
- Step 6D completion record: `docs/STEP_6D_HANDOFF.md`.
- Editor interactions contract: `docs/SOURCE_EDITOR_INTERACTIONS.md`.
- Interactions architecture decision:
  `docs/adr/015-grapheme-selection-and-clipboard.md`.
- Step 6C completion record: `docs/STEP_6C_HANDOFF.md`.
- Source Editor core contract: `docs/SOURCE_EDITOR_CORE.md`.
- Source Editor architecture decision:
  `docs/adr/014-document-backed-source-editor.md`.
- Step 6B completion record: `docs/STEP_6B_HANDOFF.md`.
- Theme system contract: `docs/THEME_SYSTEM.md`.
- Theme architecture decision: `docs/adr/013-semantic-theme-system.md`.
- Step 6A completion record: `docs/STEP_6A_HANDOFF.md`.
- Parse Service contract: `docs/PARSE_SERVICE.md`.
- Parse Service architecture decision:
  `docs/adr/012-revision-aware-parse-service.md`.
- Step 5C completion record: `docs/STEP_5C_HANDOFF.md`.
- Markdown core contract: `docs/MARKDOWN_CORE.md`.
- Syntax support matrix: `docs/MARKDOWN_SUPPORT.md`.
- Markdown architecture decision:
  `docs/adr/011-comrak-parser-and-source-mapping.md`.
- Step 5B continuation record: `docs/STEP_5B_HANDOFF.md`.
- Render Model contract: `docs/RENDER_MODEL.md`.
- Render Model architecture decision:
  `docs/adr/010-render-model-boundary.md`.
- Step 5A continuation record: `docs/STEP_5A_HANDOFF.md`.
- File and Recovery contract: `docs/FILE_IO_AND_RECOVERY.md`.
- File architecture decision: `docs/adr/009-safe-file-io-and-recovery.md`.
- Step 4D continuation record: `docs/STEP_4D_HANDOFF.md`.
- Document core contract: `docs/DOCUMENT_BUFFER.md`.
- Transaction and integration contract: `docs/TRANSACTIONS_AND_UNDO.md`.
- Transaction architecture decision:
  `docs/adr/008-transactions-anchors-and-unified-undo.md`.
- Step 4C continuation record: `docs/STEP_4C_HANDOFF.md`.
- Architecture decision: `docs/adr/007-document-buffer-and-offset-model.md`.
- Step 4B continuation record: `docs/STEP_4B_HANDOFF.md`.
- Dependency inventory: `docs/DEPENDENCIES.md` and
  `THIRD_PARTY_NOTICES.md`.
- Prior boundaries: `docs/STEP_4A_HANDOFF.md` and
  `docs/STEP_3D_HANDOFF.md`.

## Remaining scope boundary

Steps 14A–14C provide the reproducible 72-scenario baseline, evidence-driven
large-document hardening, deterministic release soak, and final performance
gate. Steps 15A–15E provide the formal Bundle, ad-hoc integrity seal,
disposable installation verification, unnotarized DMG/checksum/manifest,
GitHub workflow definitions, local release dry run, and manual update
checking/download. They do not push, create a version tag, publish a Release,
notarize, use Developer ID, or automatically install/restart.
Physical installation and release approval remain later work.

Workspace Restore V1 intentionally rejects non-UTF-8 paths during JSON
serialization rather than writing lossy identity. Literal Dock-menu and full
Light/Macchiato/Split/file-operation visual acceptance remain user-manual, and
Step 10C native watcher/conflict flows retain their recorded manual status.

Earlier editor, parser, document, and disk limitations remain as recorded in
their handoffs.

**Steps 10A–10E, 11A–11D, 12A–12C, 13A–13D, 14A–14C, and 15A–15E have accepted
independent commits. Step 16A is the current Release Candidate freeze; Step
16B RC1 construction has not started.**
