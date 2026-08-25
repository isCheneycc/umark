# ADR 034: Image Drop and Clipboard Integration

- Status: Accepted
- Date: 2026-08-26

## Context

Image input crosses platform events, blocking filesystem work, two editor
surfaces, one shared document, and asynchronous parse/preview reconciliation.
Publishing a file before validating a late result can otherwise attach it to a
closed or retargeted tab; editing Markdown item-by-item can leave a partial user
action.

The locked GPUI revision publicly exposes both `ExternalPaths` and encoded
clipboard `Image` entries.

## Decision

`umark-ui::image_import` is the renderer-side coordinator. It converts public
GPUI inputs into renderer-neutral `AttachmentImportRequest` values and runs an
ordered, independently fallible batch on the background executor.

Each ticket captures session, Ready generation, canonical path,
`DocumentIdentity`, document revision, exact selection, and Edit/Split lane.
The UI must revalidate all evidence before applying one `EditKind::Image`
transaction for every successful item in the action. Rejection triggers exact
identity cleanup through `umark-assets`; orphan diagnostics are never hidden.
Move finalization occurs only after the document transaction commits.

String clipboard entries are not attachment requests. This preserves remote
URLs as text and makes network download impossible in the attachment path.
Preview handles paste as a read-only command and explains that Edit or Split is
required.

The existing native local-image resource lane remains the sole renderer path.
It decodes Umark percent escapes and adds bounded TIFF dimension preflight; it
does not receive filesystem capabilities from a renderer and does not perform
network requests.

## Consequences

- Finder, clipboard-file, and clipboard-bitmap inputs share one observable
  import and cleanup model.
- Partial filesystem success can coexist with per-item failure, while Markdown
  remains one atomic history item.
- A selection or document edit made during import intentionally cancels the
  whole pending Markdown insertion and cleans this action's exact new files.
- No AppKit pasteboard bridge is necessary. If GPUI changes, any future native
  fallback belongs only in `umark-macos` and requires a new decision.
- Untitled destinations remain outside this decision and are added by ADR 035.

