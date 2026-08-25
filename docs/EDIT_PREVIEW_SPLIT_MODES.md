# Edit, Preview, and Split Modes

Step 11D replaces the temporary product Source mode with three truthful modes:

```text
Edit    = RichEditor
Preview = NativePreview
Split   = SourceEditor + NativePreview
```

All three present one Ready document session. A mode is presentation state,
not a different document or editing lifecycle.

## Stable entities

Each Ready tab constructs its document, Rich Editor, Source Editor, and Native
Preview exactly once. Their identities survive:

- Edit / Preview / Split switches;
- tab activation and deactivation;
- theme changes;
- Save, Save As, Rename, and Move;
- watcher-driven clean reloads; and
- responsive narrow-window fallback.

Rich and Source share the exact `Entity<DocumentBuffer>`. Preview consumes the
Render Document from the same accepted parse. Undo/Redo, dirty/save point,
Autosave, Recovery, watcher conflict, and termination policy therefore remain
document-session authorities rather than mode-specific implementations.

## Edit

Edit is the default for new, newly loaded, Untitled, and Recovery-created
sessions unless a validated persisted mode says otherwise. It mounts the
formal source-driven Rich Editor and supports its exact Paragraph/Heading,
inline formatting, List/Task/Quote, fenced-code, IME, and fallback policies.

Parser-proven text is editable. Table, Raw, diagram, image, thematic, giant,
and ambiguous regions remain atomic or inert as defined by Step 11C. A fallback
action changes the existing session to Split and reveals the exact Source span;
it does not convert or normalize Markdown.

## Preview

Preview mounts the persistent Native Preview over the current last-good
accepted Render Document. It is read-only and does not own a document buffer,
parser, save path, filesystem loader, or network client. Link, image, code-copy,
visible-heading, and accessibility events continue through the existing Shell
generation checks.

Preview may remain visible while a newer parse is pending or failed. It cannot
overwrite a newer Rich/Source revision, and it does not reconstruct its entity
when analysis is accepted.

## Split

Split deliberately remains Source Editor on the left and Native Preview on the
right. It is the exact-source escape hatch for structure Rich cannot safely
edit, and the source-oriented mode for users who prefer Markdown syntax.

The requested Source share is clamped to 0.25–0.75 and defaults to 0.5. Each
pane has a 240 px preferred minimum. When available width is too small, the
Shell temporarily shows the last focused pane without changing the requested
Split mode or saved ratio. The two-pane layout returns when space is restored.

Source and Preview scroll independently; no proportional synchronization is
invented. Explicit Outline or fallback reveals coordinate them through the
accepted source/render mapping. The last focused Split pane owns narrow-window
fallback and current-heading semantics; Source is the initial default.

## Chrome and Developer surfaces

The document chrome presents enabled `Edit | Preview | Split` controls for a
Ready session. There is no disabled Edit placeholder and no ordinary Source
product tab. Loading, failed, Welcome, and non-document surfaces do not claim
working document modes.

Debug builds retain clearly separated Developer entries for the Source-only
development surface, Rich Editor demo, IME spike, and low-level input spike.
These are not persisted product document modes and do not masquerade as real
Workspace tabs.

## Focus, selection, and menus

Mode activation restores focus to the existing surface: Rich for Edit,
Preview for Preview, and the retained active pane for Split. Source and Rich
keep independent directional selections. Preview keeps semantic scroll by
top-level item; Rich keeps a source-anchor scroll position; Source keeps its
own x/y scroll.

The Shell's menu adapter scopes mutation actions to the active editor:

| Mode / focus | Undo, Redo, Cut, Copy, Paste, Select All |
|---|---|
| Edit | Existing Rich Editor |
| Split, Source focused | Existing Source Editor |
| Preview | Disabled |
| Split, Preview focused | Disabled until Source is focused |

Find remains Source-owned. A product Find action transitions or retains the
session in Split, focuses the existing Source Editor, and opens its bounded
search UI. A session-bound Rich link overlay temporarily blocks generic menu
routing and applies only to the requesting tab when confirmed.

## Outline behavior

Outline uses the same accepted parse for all modes:

| Mode | Reveal | Current heading |
|---|---|---|
| Edit | Rich `reveal_source_span`, then Rich focus | Rich selection head |
| Preview | Native Preview render node | Preview visible-heading event |
| Split | Source and/or Preview accepted mapping; explicit fallback focuses Source | Active pane, Source initially |

Stale Preview events, old Rich projections, and changed document revisions are
rejected. A mode switch does not reparse.

## Version 4 persistence

Application State Version 4 persists, per bounded file or Recovery identity:

- Edit / Preview / Split mode;
- checked Split ratio and last active pane;
- independent Source and Rich directional selections;
- Source x/y scroll;
- Preview semantic item/offset scroll;
- optional Rich source-anchor/within-block scroll; and
- current Outline Source offset.

Migration is explicit:

```text
Version 3 Source  -> Version 4 Edit
Version 3 Preview -> Version 4 Preview
Version 3 Split   -> Version 4 Split
missing V4 mode   -> Edit
```

Versions 1 and 2 receive an empty view-state list and therefore use Edit
defaults when their sessions are restored. No parsed document, Rich
projection/AST, document text, Undo history, image, or entity ID is persisted.

## Known boundaries

- Split is Source + Preview; Rich + Preview is not offered.
- Rich Find is not a second search engine; product Find uses Source in Split.
- Source and Preview scrolling are intentionally not bidirectionally synced.
- Table/Raw/diagram editing and attachment insertion remain future work.
- Native focus, menu, IME/candidate-window, theme, and visual behavior require
  user manual verification in the packaged GPUI window.
