# ADR 006: Umark Crate Dependency Graph

## Status

Accepted on 2026-08-21 by Step 4A; amended by Step 9B to record the direct
renderer-neutral Workspace analysis edge.

## Context

Umark has 15 Workspace packages. Before formal product implementation, the
crate boundaries must form an explicit directed acyclic graph rather than let
an Editor reach upward into `umark-workspace`. A Workspace owns application
coordination and aggregate state; an Editor is a reusable document surface.
Making either Editor depend on Workspace would invert that ownership, couple
editing to global application state, and make future testing and reuse harder.

The placeholder manifests previously declared:

```text
umark-source-editor -> umark-workspace
umark-rich-editor   -> umark-workspace
umark-preview       -> umark-workspace
```

No Rust source imported `umark_workspace`, so the graph could be corrected at
the manifest boundary without source changes. Step 4A does not implement the
formal Editors, `DocumentBuffer`, Rope storage, or dependency injection; it
establishes the dependency contract those later steps must follow.

## Decision

The authoritative direct **internal** dependency graph is:

| Package | Direct Umark dependencies |
|---|---|
| `umark-document` | None |
| `umark-render-model` | None |
| `umark-theme` | None |
| `umark-assets` | None |
| `umark-macos` | None |
| `umark-test-support` | None |
| `umark-markdown` | `umark-document`, `umark-render-model` |
| `umark-source-editor` | `umark-document`, `umark-theme` |
| `umark-preview` | `umark-render-model`, `umark-theme` |
| `umark-render-html` | `umark-render-model`, `umark-theme` |
| `umark-rich-editor` | `umark-document`, `umark-markdown`, `umark-render-model`, `umark-theme` |
| `umark-workspace` | `umark-assets`, `umark-document`, `umark-markdown`, `umark-render-model` |
| `umark-ffi` | `umark-markdown`, `umark-render-html` |
| `umark-ui` | `umark-assets`, `umark-document`, `umark-macos`, `umark-preview`, `umark-rich-editor`, `umark-source-editor`, `umark-theme`, `umark-workspace` |
| `umark-app` | `umark-macos`, `umark-ui` |

The graph can be read in topological layers:

```text
Layer 0: assets, document, macos, render-model, test-support, theme
Layer 1: markdown, preview, render-html, source-editor
Layer 2: ffi, rich-editor, workspace
Layer 3: ui
Layer 4: app
```

An edge always points to the same or a lower-numbered conceptual foundation;
the table above, rather than layer membership alone, is authoritative. There
is no internal cycle.

External infrastructure dependencies such as `gpui`, `gpui-component`,
`gpui_platform`, and `anyhow` are not Umark business-crate edges and therefore
are outside this internal graph. Their existing declarations and the locked
GPUI revisions remain unchanged. In particular, `umark-source-editor` keeps
its existing GPUI dependencies while replacing its Workspace edge with direct
`umark-document` and `umark-theme` edges.

Future Editors must receive document capability explicitly through a
constructor, a narrow trait, or an `Entity<DocumentBuffer>`. They must not read
or mutate document data by reaching into Workspace global state. The precise
injection API will be selected when the formal Editor and `DocumentBuffer`
exist.

## Invariants

- `umark-document`, `umark-render-model`, and `umark-theme` remain foundational
  and do not depend on higher-level business crates.
- Neither Editor nor Preview depends on `umark-workspace`.
- `umark-workspace` coordinates assets, documents, Markdown analysis, and the
  renderer-neutral accepted Render Model; it does not own a UI dependency.
- `umark-ui` is the composition layer that may depend on Workspace and the
  presentation surfaces together.
- `umark-app` is the application root and depends only on the macOS bridge and
  UI among internal crates.
- `umark-ffi` stays on the renderer-neutral Markdown/HTML branch and does not
  acquire UI, Workspace, Editor, or GPUI dependencies.
- `umark-test-support` is independent until a concrete shared-test need
  justifies a reviewed edge.
- Every new internal edge must preserve the DAG and be reflected in this ADR
  and the executable graph check.

`scripts/check-crate-dependency-graph.sh` is the durable enforcement point. It
first requires locked Cargo metadata, then asserts the exact Workspace member
set and the exact sorted set of direct internal dependencies for every member
across all features and target-specific normal dependencies. It uses the
pinned rustup toolchain and existing Cargo/AWK tooling, so it adds no
dependency.

## Changes made by Step 4A

- `umark-source-editor`: replaced `umark-workspace` with `umark-document` and
  `umark-theme`; retained `gpui` and `gpui-component`.
- `umark-rich-editor`: replaced `umark-workspace` with `umark-document`,
  `umark-markdown`, `umark-render-model`, and `umark-theme`.
- `umark-preview`: removed `umark-workspace`; retained `umark-render-model` and
  `umark-theme`.
- The other 12 package manifests already matched the accepted graph.
- `Cargo.lock` changed only the local dependency arrays for those three
  packages.

No Rust source, third-party dependency, toolchain version, or GPUI revision
changed.

## Step 9B amendment

Step 9B adds one direct internal edge:

```text
umark-workspace -> umark-render-model
```

The per-document analysis coordinator exposes the accepted
`Arc<RenderDocument>` and uses `RenderNodeId` in a renderer-neutral Preview
reveal request. Naming those public types through a transitive Markdown edge
would hide the real dependency, so the direct edge is explicit. Both crates
remain below `umark-ui`; `umark-render-model` has no internal dependencies, so
the graph remains acyclic and the Workspace Core remains GPUI/AppKit-free.

No Preview-to-Workspace edge, parser dependency, external package, GPUI
revision, or topological layer changes. ADR 021 records the analysis-session
ownership and acceptance protocol.

## Step 12B amendment

Step 12B adds the direct renderer-neutral edge:

```text
umark-ui -> umark-assets
```

The UI composition layer constructs attachment plans from public GPUI
`ExternalPaths`/`ClipboardItem` values and schedules `AttachmentImportJob` on
the background executor. Naming `umark-assets` only through the transitive
Workspace edge would hide this real dependency. The edge remains from layer 3
to layer 0 and introduces no cycle; Editors and Preview still do not depend on
assets or Workspace.

## Alternatives rejected

### Editors depend on Workspace for convenience

Rejected because it reverses ownership and turns a reusable document surface
into an application-global component. It would also make isolated Editor
tests require Workspace construction.

### Keep placeholder edges until the Editors are implemented

Rejected because placeholder manifests are already architectural input to
Cargo and future implementation. Leaving the wrong edge in place invites new
code to depend on it and makes the eventual correction more disruptive.

### Introduce a new shared context crate

Rejected because no current capability requires it. Direct dependencies on
the document and theme boundaries are sufficient, and a speculative context
crate would obscure ownership rather than clarify it.

## Consequences

- Cargo now rejects any accidental internal cycle structurally, while the
  executable graph check detects an unintended but still acyclic edge.
- Editors can be developed and tested against explicit document capabilities
  without constructing global Workspace state.
- UI remains responsible for assembling Workspace and Editor instances.
- The next step may implement Rope-backed `DocumentBuffer` inside
  `umark-document` without moving that source of truth into Workspace or an
  Editor.
- If a future implementation demonstrates that an edge must change, update
  this ADR and its executable assertion in the same commit, with the ownership
  rationale recorded explicitly.
