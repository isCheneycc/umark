# ADR 033: Attachment Import and Path Policy

## Status

Accepted on 2026-08-26 for Step 12A.

## Context

Image insertion crosses three independent authorities: an untrusted local
input path, filesystem publication, and a revision-checked Markdown edit. If a
renderer copies files, if the document mutates before publication completes,
or if a failed transaction leaves an untracked file, the application can
overwrite user data or show Markdown that refers to a partial asset.

The attachment core must also be usable by Finder drop, pasteboard data, and
future non-GPUI callers without pulling UI or Workspace Entity ownership into
the filesystem layer.

## Decision

`umark-assets` owns policy, lexical planning, bounded ordinary-file validation,
staging, no-overwrite publication, Markdown fragment construction, exact
created-file identity, Move finalization, and transaction-failure cleanup. It
has no internal Umark dependency and no GPUI/AppKit/renderer/editor dependency.
Callers schedule its blocking methods and apply its Markdown through the sole
`DocumentBuffer` transaction lane.

All Copy/Move imports are complete before publication. A hidden file is opened
with `create_new`, filled through a 10 MiB bounded stream, synced, and exposed
under a collision-checked final name with a same-directory hard link. This
avoids overwrite behavior and prevents a renderer from seeing partial bytes.
The directory is synced after the hidden link is removed.

Move is copy-first and source-delete-last. The exact source remains available
until the Markdown transaction succeeds. Only then does finalization revalidate
the original file identity and remove it. Reference produces no target and
performs the same ordinary-file, symlink, identity, and byte-limit checks.

The directory template is relative to the Markdown document directory, accepts
only `${document_stem}`, rejects all parent/root/prefix components, and is
lexically normalized. Existing destination symlinks are rejected and the final
canonical directory must remain within the canonical document directory.

Names preserve the Unicode stem. ASCII extensions are lower-cased; non-ASCII
extensions remain exact. Collision suffixes begin at `-2`. Timestamp and
SHA-256 content-hash strategies use the same extension and suffix policy.
Markdown path delimiters are percent-encoded locally; no URI is fetched.

After Markdown transaction failure, cleanup is limited to the exact file
identity created by that outcome. Identity mismatch or cleanup failure produces
an `OrphanDiagnostic`; a replacement is never removed. Undo has no filesystem
side effect, and no orphan collector is introduced.

## Consequences

- Finder, pasteboard, and Untitled flows can share one import primitive while
  retaining their own stale-result and transaction rules.
- The Markdown mutation remains all-or-nothing even though filesystem
  publication necessarily precedes it.
- A Move source survives every pre-transaction failure.
- Published assets intentionally survive Undo.
- Empty destination directories can remain after a failed import; Umark does
  not recursively remove directories it may no longer exclusively own.
- Relative Reference paths may contain `..`; the UI resource boundary must
  resolve them lexically, reject symlinks, and validate a final ordinary file
  rather than equating parent traversal with a network request.

## Rejected alternatives

- **Copy inside RichEditor or Preview:** gives a renderer filesystem authority
  and duplicates policy.
- **Write directly to the final path:** exposes partial bytes and makes failure
  state ambiguous.
- **Use ordinary rename for publication:** Rust/macOS rename can replace an
  existing target, violating the no-overwrite rule.
- **Delete Move source before Markdown commit:** makes transaction rejection
  destructive and difficult to recover.
- **Delete any file found at the target path during rollback:** permits a path
  replacement attack to delete unrelated user data.
- **Delete assets on Undo or scan for orphans:** mixes document history with
  external filesystem ownership and can remove files referenced elsewhere.
- **Accept remote image URLs as import sources:** creates an implicit network
  client and violates the local-only resource policy.
