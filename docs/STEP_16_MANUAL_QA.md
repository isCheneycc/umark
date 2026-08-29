# Umark 0.1.0 RC2 Manual QA

## Gate status

```text
Automated = Passed
Manual = Pending
Manual QA total = 150
Pending = 146
Passed = 2
Failed = 2
Not Applicable = 0
macOS 14 runtime = Blocked
```

This document is the publication-blocking manual gate. Each item may use only
`Pending`, `Passed`, `Failed`, or `Not Applicable`. Codex prepared the matrix
and has now executed only the exact Hosted RC2 startup check recorded below.
A person must record evidence for every remaining item after testing the
private Hosted candidate.

## Candidate authority

| Field | Value |
|---|---|
| Hosted Release run | `33047941779` (`workflow_dispatch`, `publish=false`) |
| Hosted source commit | `46ae7656cb1b8d76db266c975a84fba03a592bcf` |
| Artifact | `Umark-v0.1.0-arm64-unnotarized` |
| DMG SHA-256 | `6f4401f88a41f07ca6cf79be15159c68e0cbf0975a8adfa9876e17cace7bdde8` |
| App build | `60` |
| App / private dSYM UUID | `7C945026-5A0F-35E2-8853-0F5A25D9B9F9` |
| Products | App and Quick Look Extension: arm64, minos 14.0 |
| Signing | ad-hoc; unnotarized |
| QA Workspace | `target/release-candidate/qa-workspace/` or a disposable copy |

Do not substitute `cargo run`, `target/distribution/Umark.app`, a Debug build,
an unsigned executable, or the Quick Look Development Host.

## Environments

### Environment A — startup check executed; remaining execution Pending

| Field | Value |
|---|---|
| Mac model | `Mac16,7` |
| Apple Silicon | Apple M4 Pro |
| RAM | 24 GB |
| macOS | 26.6.2 (`25G83`) |
| Candidate | Hosted RC2 Artifact above |
| DMG SHA-256 | `6f4401f88a41f07ca6cf79be15159c68e0cbf0975a8adfa9876e17cace7bdde8` |
| App build | 60 |
| Preparation date | 2026-08-27 |
| Manual execution | Item 8 only; all other items Pending |

No device serial number is recorded.

### Environment B — unavailable

| Field | Value |
|---|---|
| Required runtime | Apple Silicon macOS 14.x, physical or supported VM |
| Candidate | Hosted RC2 Artifact above |
| Status | `macOS 14 runtime = Blocked` |
| Manual execution | Pending |

An arm64 binary with `LC_BUILD_VERSION minos 14.0` is not evidence of real
macOS 14 compatibility. Do not create a Tag or public Release while this
environment remains Blocked.

## Installation and first open

| ID | Check | Status | Notes |
|---:|---|---|---|
| 1 | Download/copy Hosted RC2 DMG | Pending | |
| 2 | Verify SHA-256 | Pending | |
| 3 | Mount DMG | Pending | |
| 4 | Drag into Applications | Pending | |
| 5 | Confirm quarantine | Pending | |
| 6 | First double-click is blocked by Gatekeeper | Pending | |
| 7 | Use Control-click → Open or System Settings “Open Anyway” | Pending | |
| 8 | App starts normally | Passed | Exact Hosted RC2 DMG App, UUID `7C945026-5A0F-35E2-8853-0F5A25D9B9F9`: Finder double-click and direct launch both showed the main window; real state ran 51 seconds, isolated state 27 seconds, and Finder-only launch 43 seconds; normal Cmd-Q exited cleanly and no new `.ips` was generated. |
| 9 | Normal user path does not use `xattr -d` | Pending | |
| 10 | App icon is correct | Pending | |
| 11 | Dock icon is correct | Pending | |
| 12 | About shows 0.1.0 and the correct Build | Pending | |

## Window and visual quality

| ID | Check | Status | Notes |
|---:|---|---|---|
| 13 | Traffic Lights | Pending | |
| 14 | Window Drag | Pending | |
| 15 | Resize | Pending | |
| 16 | Minimum window | Pending | |
| 17 | Left Sidebar | Pending | |
| 18 | Right Outline | Pending | |
| 19 | Sidebar divider | Pending | |
| 20 | Light Theme | Pending | |
| 21 | Catppuccin Macchiato | Pending | |
| 22 | Theme switching has no obvious flash | Pending | |
| 23 | Settings | Pending | |
| 24 | Update Dialog | Pending | |
| 25 | No excessive borders, cards, or heavy shadows | Pending | |
| 26 | Narrow window has no overlap or negative width | Pending | |

## Files and Workspace

| ID | Check | Status | Notes |
|---:|---|---|---|
| 27 | Open File | Pending | |
| 28 | Open Folder | Pending | |
| 29 | Finder Drop | Pending | |
| 30 | Loose File | Pending | |
| 31 | File tree | Pending | |
| 32 | `.gitignore` | Pending | |
| 33 | Multiple Tabs | Pending | |
| 34 | Tab deduplication | Pending | |
| 35 | Close / Close Others / Close Right | Pending | |
| 36 | Rename | Pending | |
| 37 | Move | Pending | |
| 38 | Trash | Pending | |
| 39 | Reveal in Finder | Pending | |
| 40 | Relative Markdown Link | Pending | |

## Rich Editor

| ID | Check | Status | Notes |
|---:|---|---|---|
| 41 | Paragraph | Pending | |
| 42 | Typing `## ` becomes H2 | Pending | |
| 43 | One Undo restores `##` | Pending | |
| 44 | Heading Enter | Pending | |
| 45 | Heading Backspace | Pending | |
| 46 | Bold | Pending | |
| 47 | Italic | Pending | |
| 48 | Strike | Pending | |
| 49 | Inline Code | Pending | |
| 50 | Link | Pending | |
| 51 | Bullet List | Pending | |
| 52 | Ordered List | Pending | |
| 53 | Task List | Pending | |
| 54 | Quote | Pending | |
| 55 | Code Fence | Pending | |
| 56 | Table fallback | Pending | |
| 57 | Raw HTML inert | Pending | |
| 58 | Mermaid fallback | Pending | |
| 59 | CRLF fidelity | Pending | |
| 60 | Unicode/Emoji/Grapheme deletion | Pending | |

## Chinese IME

| ID | Check | Status | Notes |
|---:|---|---|---|
| 61 | Simplified Chinese Pinyin input | Pending | |
| 62 | Space commit | Pending | |
| 63 | Enter commit | Pending | |
| 64 | Numeric candidate | Pending | |
| 65 | Escape cancel | Pending | |
| 66 | Selection replacement | Pending | |
| 67 | Composition Undo is one transaction | Pending | |
| 68 | Undo/Redo restores Selection | Pending | |
| 69 | Candidate window on first line | Pending | |
| 70 | Candidate window in middle of multiline text | Pending | |
| 71 | Candidate window after moving the window | Pending | |
| 72 | Candidate window after Resize | Pending | |
| 73 | Candidate window after scrolling to the bottom | Pending | |

## Preview, Split, and Outline

| ID | Check | Status | Notes |
|---:|---|---|---|
| 74 | Edit focused-block layout and viewport | Pending | V1D corrected the reported viewport jump. V1E keeps that geometry path while replacing whole-block source typography; the exact V1E candidate requires user validation. |
| 75 | Preview | Pending | |
| 76 | Split mode displays editable Source pane | Passed | V1A/V1B manual follow-up confirmed the Source pane is visible and editable; V1C keeps the same entity and transaction path. |
| 77 | Split Source clipping / overflow | Failed | V1C baseline `a20febf`: text overlapped the gutter and long lines crossed the Split divider. New local candidate requires re-validation. |
| 78 | Mode switching preserves Selection | Pending | |
| 79 | Preview preserves Scroll | Pending | |
| 80 | Outline → Edit | Pending | |
| 81 | Outline → Preview | Pending | |
| 82 | Outline → Split | Pending | |
| 83 | Current Heading highlight | Pending | |
| 84 | Table styling | Pending | |
| 85 | Code Block styling | Pending | |
| 86 | Local image | Pending | |
| 87 | Missing image placeholder | Pending | |
| 88 | Remote image is not downloaded | Pending | |

### Step 16C-V1D focused viewport recheck

These 12 checks are a focused subset of the existing Edit/Outline rows and do
not change the 150-item total above. All remain **Pending** until the user tests
the exact `editor-scroll-fix` candidate:

1. Scroll to the middle of the document.
2. Click a middle-viewport Paragraph; its position does not jump.
3. Click a middle-viewport Heading; its position does not jump.
4. Click a multiline List; it expands without aligning to the top.
5. Click a Quote; its position does not jump.
6. Click a Code Fence; its position does not jump.
7. Click another block; the former block restores with a stable viewport.
8. Press Escape; Rich presentation returns with a stable viewport.
9. Insert a newline; only the minimum caret-visible scroll occurs.
10. Delete a newline; the viewport does not jump.
11. Alternate blocks 50 times; no correction error or overlap accumulates.
12. Click an Outline row; the requested Heading still aligns intentionally.

### Step 16C-V1E Focused Syntax Reveal check

These 18 checks are the V1E acceptance subset. They do not change the numbered
150-item matrix and remain **Pending** until the user tests the exact
`editor-syntax-reveal` candidate:

1. Click an H2; its size and weight do not change.
2. The active H2 adds only its exact `##` marker.
3. The active H2 keeps its before/after spacing.
4. Click a formatted paragraph; bold content remains bold.
5. The exact `**` markers are visible and editable.
6. Inline Code keeps its code typography/background when backticks appear.
7. A Link label keeps Link styling while its destination becomes visible.
8. Click one List Item; only that item reveals source markers.
9. Other List Items retain semantic bullets.
10. A Quote retains its quote bar and indentation.
11. Fenced Code retains its background, border, and monospace presentation.
12. Escape restores Rich presentation without a viewport jump.
13. Activating another unit restores the former unit; only one stays active.
14. Committed input updates Preview and Outline through the normal debounce.
15. Undo/Redo restore text, selection, and Rich reconciliation correctly.
16. Chinese IME commit/cancel and candidate placement behave normally.
17. Fifty alternating activations cause no style leak, overlap, or drift.
18. Syntax markers remain readable but subordinate in Light and Macchiato.

Only after all 18 pass may the result be recorded as
`Focused Syntax Reveal = Passed`.

### Step 16C-V1F overflow scrolling check

These checks remain **Pending** for the combined `editor-scale-scroll`
candidate:

1. Keep the pointer over a Code Block and scroll vertically without a pause.
2. Keep the pointer over a Table and scroll vertically without a pause.
3. Scroll a long Code line and a wide Table horizontally.
4. Use Shift + Wheel for horizontal movement.
5. At either horizontal boundary, a gesture with a vertical component resumes
   document scrolling immediately.

No result may be promoted from automated evidence alone.

### Step 16C-V2A visual scale check

These 18 checks remain **Pending** for the exact `editor-scale-scroll`
candidate and do not change the numbered 150-item release matrix:

1. Code Block vertical scrolling is continuous.
2. Table vertical scrolling is continuous.
3. A long Code line scrolls horizontally.
4. Shift + Wheel scrolls overflowing Code/Table horizontally.
5. Horizontal boundary fallback resumes vertical scrolling immediately.
6. Markdown body text is visibly larger and readable.
7. Source Editor text and 22-point line rhythm are visibly larger.
8. Sidebar, title-bar, and mode-control typography is larger.
9. Title-bar icons render at 16 × 16 inside unchanged controls; primary-toolbar
   icons retain their 18 × 18 semantic scale.
10. Icons are centered, unclipped, and do not move traffic lights.
11. H1–H6 retain a natural hierarchy.
12. Fenced and inline Code remain readable.
13. Focused Syntax activation/restoration does not change block typography.
14. Umark Light renders normally.
15. Catppuccin Macchiato renders normally.
16. A narrow window has no control or sidebar overlap.
17. Chinese IME candidate placement remains correct.
18. Scrolling and input show no obvious regression.

Only the user may promote this set to Passed.

### Step 16C-V1G explicit activation check

The Build 72 `editor-interaction-code-style` candidate is **superseded**. User
QA showed that moving the caret from a paragraph into a visible fenced-code
block repositioned the viewport. That result is retained as a reported
failure; do not use Build 72 for sign-off.

These combined V1G/V2B-1 checks remain **Pending** for the successor
`editor-interaction-code-style-scroll-fix` candidate:

1. Single-click a List Item; only that item reveals syntax.
2. Click the List Item row's right-side blank; mode does not switch to Split.
3. Click the vertical gap between List Items; mode does not switch to Split.
4. Single-click Table; mode does not switch to Split.
5. Double-click Table; it requests Split exactly once.
6. Single-click Raw HTML and Mermaid; neither switches to Split.
7. Code Block left edge aligns with the body content column.
8. Code Block right edge retains the same outer margin.
9. The last code line has visible space above the bottom border.
10. A code block without language has correct top and bottom padding.
11. A language-bearing block has balanced badge/body spacing.
12. A long code line still scrolls horizontally.
13. Vertical scrolling remains continuous over a Code Block.
14. Edit and Preview code-block proportions are coordinated.
15. Umark Light and Catppuccin Macchiato both render normally.
16. Chinese IME, caret, and selection align inside the padded code body.

The successor must additionally reproduce the reported sequence: scroll to the
middle, click a visible paragraph, then click a visible fenced-code line. The
document viewport must remain stationary and the viewport diagnostic must be
`EnsureVisible` with a zero correction while the caret remains visible.

Only the user may promote any item or the combined set to Passed.

## Save and safety

| ID | Check | Status | Notes |
|---:|---|---|---|
| 89 | Cmd+S | Pending | |
| 90 | Save As | Pending | |
| 91 | New input during save remains Dirty | Pending | |
| 92 | Autosave 800 ms | Pending | |
| 93 | Tab switch Autosave | Pending | |
| 94 | Dirty Close → Save | Pending | |
| 95 | Dirty Close → Don't Save | Pending | |
| 96 | Dirty Close → Cancel | Pending | |
| 97 | Dock Quit Dirty Guard | Pending | |
| 98 | Cmd-Q Dirty Guard | Pending | |
| 99 | Multiple Dirty Tabs | Pending | |
| 100 | Save failure blocks exit | Pending | |
| 101 | External clean reload | Pending | |
| 102 | External dirty conflict | Pending | |
| 103 | Keep Local | Pending | |
| 104 | Reload from Disk | Pending | |
| 105 | DeletedOnDisk | Pending | |
| 106 | Recreate | Pending | |
| 107 | Recovery after forced termination | Pending | |
| 108 | Untitled Recovery | Pending | |

## Attachments

| ID | Check | Status | Notes |
|---:|---|---|---|
| 109 | Finder image drop | Pending | |
| 110 | Clipboard bitmap | Pending | |
| 111 | Clipboard file | Pending | |
| 112 | Copy | Pending | |
| 113 | Move | Pending | |
| 114 | Reference | Pending | |
| 115 | Untitled temporary attachment | Pending | |
| 116 | First Save As migration | Pending | |
| 117 | Undo does not delete physical attachment | Pending | |
| 118 | 10 MiB boundary | Pending | |

## Quick Look

| ID | Check | Status | Notes |
|---:|---|---|---|
| 119 | App is closed | Pending | |
| 120 | Select `.md` in Finder and press Space | Pending | |
| 121 | Paragraph/GFM | Pending | |
| 122 | Chinese/Emoji | Pending | |
| 123 | Code/Table | Pending | |
| 124 | Raw HTML inert | Pending | |
| 125 | Front Matter hidden | Pending | |
| 126 | Mermaid fallback | Pending | |
| 127 | Safe placeholder for local image | Pending | |
| 128 | Remote image is not downloaded | Pending | |
| 129 | 10 MiB truncation notice | Pending | |
| 130 | Open 20 consecutive times without crash | Pending | |

## Update checking

| ID | Check | Status | Notes |
|---:|---|---|---|
| 131 | Check for Updates menu | Pending | |
| 132 | Live endpoint → No Published Release | Pending | |
| 133 | NoPublishedRelease copy is correct | Pending | |
| 134 | Debug fixture is absent from Release build | Pending | |
| 135 | Dialog keyboard navigation | Pending | |
| 136 | Cancel Download fixture | Pending | |
| 137 | Open DMG route fixture | Pending | |
| 138 | Reveal in Finder route fixture | Pending | |
| 139 | Does not install automatically | Pending | |
| 140 | Does not clear quarantine | Pending | |

## Subjective performance

| ID | Check | Status | Notes |
|---:|---|---|---|
| 141 | 1 MiB Edit | Pending | |
| 142 | 10 MiB Edit | Pending | |
| 143 | 10 MiB Preview | Pending | |
| 144 | 10 MiB Split | Pending | |
| 145 | Find | Pending | |
| 146 | Tabs | Pending | |
| 147 | Outline | Pending | |
| 148 | No obvious input jank | Pending | |
| 149 | No obvious sustained memory growth | Pending | |
| 150 | App exits normally | Pending | |

## macOS 14 minimum set

Environment B must cover installation, Gatekeeper override, App launch, Open
File, Open Folder, Chinese or English input, Save, Autosave, Preview, Split,
Quick Look, Update Check, Dock Quit, and restart/Recovery. Record model, Apple
Silicon type, exact macOS version, RAM, DMG SHA-256, App Build, and date, but
never a serial number.

## Publication boundary

No Tag or public Release may be created from this document while any item is
Pending or Failed, or while the macOS 14 runtime is Blocked. Step 16D requires
the user to return exactly:

```text
Manual QA = Passed
macOS 14 runtime = Passed
Explicit Tag approval = Granted
Explicit public Release approval = Granted
```
