use std::ffi::OsStr;
use std::path::Path;

use serde::Serialize;
use umark_markdown::{MarkdownOptions, ParsedDocument, parse_text};
use umark_render_html::{QuickLookHtmlDocument, QuickLookRenderError, render_quicklook_default};

use crate::error::{FfiError, UmarkFfiStatus};

pub const UMARK_QUICKLOOK_SCHEMA_VERSION: u32 = 1;
const DEFAULT_DOCUMENT_TITLE: &str = "Document";
const MAX_TITLE_BYTES: usize = 4 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QuickLookPayloadV1 {
    schema_version: u32,
    title: String,
    html: String,
    attachments: Vec<QuickLookAttachmentV1>,
    diagnostics: Vec<QuickLookDiagnosticV1>,
    truncated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QuickLookAttachmentV1 {
    content_id: String,
    destination: String,
    alt_text: String,
    media_type_hint: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct QuickLookDiagnosticV1 {
    code: &'static str,
    message: String,
    node_id: Option<u64>,
}

pub(crate) fn render_payload(markdown: &str, document_path: &[u8]) -> Result<Vec<u8>, FfiError> {
    let parsed = parse_text(markdown, &MarkdownOptions::default()).map_err(|_| {
        FfiError::new(
            UmarkFfiStatus::QuickLookParseError,
            "Quick Look Markdown parsing failed",
        )
    })?;
    let fallback_title = title_from_path(document_path);
    let rendered = render_with_title_fallback(&parsed, &fallback_title).map_err(|_| {
        FfiError::new(
            UmarkFfiStatus::QuickLookRenderError,
            "Quick Look HTML rendering failed",
        )
    })?;
    let payload = payload_from_rendered(rendered, fallback_title);
    serde_json::to_vec(&payload).map_err(|_| {
        FfiError::new(
            UmarkFfiStatus::QuickLookSerializationError,
            "Quick Look payload serialization failed",
        )
    })
}

fn render_with_title_fallback(
    parsed: &ParsedDocument,
    fallback_title: &str,
) -> Result<QuickLookHtmlDocument, QuickLookRenderError> {
    if parsed.render_document.metadata.title.is_some() {
        return render_quicklook_default(&parsed.render_document);
    }

    let mut document = (*parsed.render_document).clone();
    document.metadata.title = Some(fallback_title.to_owned());
    render_quicklook_default(&document)
}

fn payload_from_rendered(
    rendered: QuickLookHtmlDocument,
    fallback_title: String,
) -> QuickLookPayloadV1 {
    let title = rendered.title.unwrap_or(fallback_title);
    let attachments = rendered
        .attachments
        .into_requests()
        .into_iter()
        .map(|attachment| QuickLookAttachmentV1 {
            content_id: attachment.content_id,
            destination: attachment.destination,
            alt_text: attachment.alt_text,
            media_type_hint: attachment.media_type_hint,
        })
        .collect();
    let diagnostics = rendered
        .diagnostics
        .into_iter()
        .map(|diagnostic| QuickLookDiagnosticV1 {
            code: diagnostic.code.as_str(),
            message: diagnostic.message,
            node_id: diagnostic.node_id.map(|node_id| node_id.get()),
        })
        .collect();

    QuickLookPayloadV1 {
        schema_version: UMARK_QUICKLOOK_SCHEMA_VERSION,
        title,
        html: rendered.html,
        attachments,
        diagnostics,
        truncated: rendered.truncated,
    }
}

fn title_from_path(document_path: &[u8]) -> String {
    title_from_os_str(os_str_from_bytes(document_path))
}

fn title_from_os_str(document_path: &OsStr) -> String {
    let title = Path::new(document_path)
        .file_stem()
        .and_then(OsStr::to_str)
        .filter(|title| !title.is_empty())
        .unwrap_or(DEFAULT_DOCUMENT_TITLE);
    truncate_utf8(title, MAX_TITLE_BYTES).to_owned()
}

#[cfg(unix)]
fn os_str_from_bytes(bytes: &[u8]) -> &OsStr {
    use std::os::unix::ffi::OsStrExt;

    OsStr::from_bytes(bytes)
}

#[cfg(not(unix))]
fn os_str_from_bytes(_bytes: &[u8]) -> &OsStr {
    OsStr::new(DEFAULT_DOCUMENT_TITLE)
}

fn truncate_utf8(value: &str, max_bytes: usize) -> &str {
    if value.len() <= max_bytes {
        return value;
    }
    let mut boundary = max_bytes;
    while !value.is_char_boundary(boundary) {
        boundary -= 1;
    }
    &value[..boundary]
}
