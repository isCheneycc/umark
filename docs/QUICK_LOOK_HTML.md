# Safe Quick Look HTML Renderer

Step 13A activates `umark-render-html` as the pure renderer between Umark's
owned `RenderDocument` and the versioned Quick Look payload boundary. It does
not parse Markdown, read a file, resolve an attachment, call a platform API,
or execute content.

## Boundary

```text
RenderDocument
  + QuickLookTheme
  + QuickLookRenderOptions
  -> QuickLookHtmlDocument
```

The crate depends only on `umark-render-model` and `umark-theme`. It declares
`#![forbid(unsafe_code)]` and has no Comrak, document buffer, filesystem,
assets, GPUI, AppKit, Swift, WebView, JavaScript, or network dependency.

`QuickLookHtmlDocument` contains a bounded display title, one complete UTF-8
HTML5 string, an ordered `AttachmentManifest`, bounded diagnostics, and an
explicit truncation flag. It contains no source buffer, absolute disk path, or
attachment bytes.

## HTML and execution policy

The renderer emits a complete document with UTF-8 and viewport metadata,
inline controlled CSS, and this Content Security Policy:

```text
default-src 'none'
script-src 'none'
connect-src 'none'
object-src 'none'
frame-src 'none'
media-src 'none'
font-src 'none'
form-action 'none'
base-uri 'none'
img-src cid:
style-src 'unsafe-inline'
```

There is no script, form, interactive task checkbox, iframe, object, embed,
audio, video, external stylesheet, font request, `<base>`, inline event
handler, or user-controlled CSS value. Task state uses an inert span and a CSS
shape. The generated HTML is intended for the system Quick Look HTML renderer;
Umark does not create a WebView.

HTML text, quoted attributes, classified URL attributes, and controlled CSS
values are separate code paths. Text and attributes escape `&`, `<`, `>`,
double quote, apostrophe, and NUL. NUL is rendered as the visible control
picture `␀`, never copied into HTML data. Raw HTML block and inline source is
always escaped and inert. Front matter is omitted without retaining its source
inside an HTML comment.

## Semantic support

The renderer covers paragraphs; unique anchored H1–H6; block quotes; bullet,
ordered, nested, and task lists; fenced/indented code; aligned GFM tables;
thematic breaks; raw fallbacks; text; emphasis; strong; strikethrough; inline
code; links; images; soft/hard breaks; and raw inline source.

Code preserves spaces, line endings, Unicode, and visible NUL, but has no
execution or JavaScript copy control. Mermaid and PlantUML remain escaped,
bounded source with an explicit unsupported label. Tables use one semantic
table with horizontal overflow rather than one card per cell.

Umark Light tokens form the default light variables and Catppuccin Macchiato
tokens form the `prefers-color-scheme: dark` variables. CSS uses the macOS
system UI and monospace stacks, an approximately 860 px body column, wrapping
long links, horizontally scrolling tables/code, and images bounded to 100%.

## Links and images

Only `http`, `https`, `mailto`, and a current-document `#fragment` receive an
`href`. Every clickable link receives `rel="noopener noreferrer"`. Relative
links retain link appearance but are inert. Absolute local paths and
`javascript:`, `data:`, `file:`, temporary Umark, unknown, malformed, or
custom schemes are inert and never exposed as navigation.

A Markdown image becomes `cid:umark-image-N` only when its destination is a
bounded relative local path candidate. Validation rejects schemes, absolute
paths, NUL, query/fragment data, backslashes, literal or percent-decoded parent
traversal, and percent-encoded path separators. The renderer does not open the
candidate. It adds an attachment request containing only the generated CID,
original relative destination, bounded alt text, and optional PNG/JPEG/WebP
media hint. CIDs begin at one, contain only ASCII letters/digits/hyphens, and
cannot use user input. Other images become alt-text placeholders.

## Resource bounds

The hard HTML ceiling is 16 MiB and the hard attachment ceiling is 32. Default
limits also bound top-level blocks (20,000), one paragraph/heading (1 MiB), one
code/raw block (2 MiB), table body rows (2,000), total list items (20,000),
nesting (128), and retained diagnostics (128). Callers may lower but cannot
raise these ceilings.

Blocks are rendered into bounded scratch output and published to the final
body only when their markup closes completely. A rejected block rolls back
its tentative attachment requests and diagnostics. UTF-8 text is truncated
only at scalar boundaries and entities are appended atomically. Every limit
fallback retains valid closing HTML, sets `truncated`, records a bounded
diagnostic, and shows exactly one message:

```text
Preview truncated — open in Umark to view the complete document.
```

The dynamic 10 MiB paragraph test produces bounded valid UTF-8 HTML without
silently claiming complete output.
