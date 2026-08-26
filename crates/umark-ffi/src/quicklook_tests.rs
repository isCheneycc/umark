use std::ptr;
use std::slice;

use serde_json::Value;
use umark_render_html::quicklook::{MAX_QUICKLOOK_ATTACHMENTS, MAX_QUICKLOOK_MARKDOWN_BYTES};

use crate::{
    UMARK_FFI_VERSION, UMARK_QUICKLOOK_SCHEMA_VERSION, UmarkBuffer, UmarkFfiStatus,
    umark_buffer_free, umark_ffi_probe_roundtrip, umark_ffi_version,
    umark_quicklook_schema_version, umark_render_quicklook,
};

fn buffer_bytes(buffer: &UmarkBuffer) -> &[u8] {
    if buffer.len == 0 {
        assert!(buffer.ptr.is_null());
        return &[];
    }
    assert!(!buffer.ptr.is_null());
    unsafe { slice::from_raw_parts(buffer.ptr, buffer.len) }
}

fn render(markdown: &[u8], document_path: &[u8]) -> (i32, UmarkBuffer, UmarkBuffer) {
    let mut payload = UmarkBuffer::empty();
    let mut error = UmarkBuffer::empty();
    let status = unsafe {
        umark_render_quicklook(
            markdown.as_ptr(),
            markdown.len(),
            document_path.as_ptr(),
            document_path.len(),
            &mut payload,
            &mut error,
        )
    };
    (status, payload, error)
}

fn parse_payload(buffer: &UmarkBuffer) -> Value {
    match serde_json::from_slice(buffer_bytes(buffer)) {
        Ok(payload) => payload,
        Err(error) => panic!("Quick Look payload must be JSON: {error}"),
    }
}

fn free(buffer: &mut UmarkBuffer) {
    unsafe {
        umark_buffer_free(buffer);
    }
}

fn assert_success(markdown: &[u8]) -> Value {
    let (status, mut payload, mut error) = render(markdown, b"/tmp/Document.md");
    assert_eq!(status, UmarkFfiStatus::Ok.code());
    assert!(buffer_bytes(&error).is_empty());
    let value = parse_payload(&payload);
    free(&mut payload);
    free(&mut error);
    value
}

#[test]
fn schema_and_abi_versions_are_independent_and_stable() {
    assert_eq!(umark_ffi_version(), UMARK_FFI_VERSION);
    assert_eq!(UMARK_FFI_VERSION, 1);
    assert_eq!(umark_quicklook_schema_version(), 1);
    assert_eq!(UMARK_QUICKLOOK_SCHEMA_VERSION, 1);
}

#[test]
fn empty_markdown_accepts_a_null_pointer_and_uses_filename_title() {
    let mut payload = UmarkBuffer::empty();
    let mut error = UmarkBuffer::empty();
    let path = b"/tmp/Empty Document.md";
    let status = unsafe {
        umark_render_quicklook(
            ptr::null(),
            0,
            path.as_ptr(),
            path.len(),
            &mut payload,
            &mut error,
        )
    };

    assert_eq!(status, UmarkFfiStatus::Ok.code());
    let value = parse_payload(&payload);
    assert_eq!(value["schemaVersion"], 1);
    assert_eq!(value["title"], "Empty Document");
    assert_eq!(value["attachments"], Value::Array(Vec::new()));
    assert_eq!(value["truncated"], false);
    assert!(value["html"].as_str().is_some_and(|html| {
        html.starts_with("<!doctype html>") && html.ends_with("</main></body></html>")
    }));
    assert!(buffer_bytes(&error).is_empty());
    free(&mut payload);
    free(&mut error);
}

#[test]
fn utf8_text_and_embedded_nul_render_without_nul_in_html() {
    for markdown in [
        b"ASCII".as_slice(),
        "中文".as_bytes(),
        "Emoji 🦀".as_bytes(),
        b"a\0b".as_slice(),
    ] {
        let value = assert_success(markdown);
        let html = value["html"].as_str().unwrap_or_default();
        assert!(!html.as_bytes().contains(&0));
    }
}

#[test]
fn gfm_raw_html_front_matter_and_mermaid_follow_safe_renderer_policy() {
    let markdown = br#"---
secret: hidden
---

| A | B |
| - | - |
| 1 | 2 |

<script>alert(1)</script>

```mermaid
graph TD; A-->B
```
"#;
    let value = assert_success(markdown);
    let html = value["html"].as_str().unwrap_or_default();
    assert!(html.contains("<table>"));
    assert!(!html.contains("secret: hidden"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("graph TD; A--&gt;B"));
}

#[test]
fn local_image_manifest_is_json_only_and_cid_matches_html() {
    let value = assert_success("![中文 🖼](<./assets/图 片.PNG>)".as_bytes());
    let attachments = value["attachments"].as_array().cloned().unwrap_or_default();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0]["contentId"], "umark-image-1");
    assert_eq!(attachments[0]["destination"], "./assets/图 片.PNG");
    assert_eq!(attachments[0]["altText"], "中文 🖼");
    assert_eq!(attachments[0]["mediaTypeHint"], "image/png");
    assert!(
        value["html"]
            .as_str()
            .is_some_and(|html| html.contains("src=\"cid:umark-image-1\""))
    );
    assert!(attachments[0].get("bytes").is_none());
}

#[test]
fn dangerous_links_and_raw_html_never_become_active_markup() {
    let value = assert_success(b"[unsafe](javascript:alert(1)) <img src=x onerror=alert(1)>");
    let html = value["html"].as_str().unwrap_or_default();
    assert!(!html.contains("href=\"javascript:"));
    assert!(!html.contains("<img src=x"));
    assert!(!html.contains("<script"));
}

#[test]
fn exact_input_limit_succeeds_and_one_byte_over_is_rejected() {
    let exact = vec![b'a'; MAX_QUICKLOOK_MARKDOWN_BYTES];
    let (status, mut payload, mut error) = render(&exact, b"/tmp/large.md");
    assert_eq!(status, UmarkFfiStatus::Ok.code());
    let value = parse_payload(&payload);
    assert_eq!(value["truncated"], true);
    assert!(
        value["html"]
            .as_str()
            .is_some_and(|html| html.contains("Preview truncated"))
    );
    free(&mut payload);
    free(&mut error);

    let over = vec![b'a'; MAX_QUICKLOOK_MARKDOWN_BYTES + 1];
    let (status, mut payload, mut error) = render(&over, b"/tmp/large.md");
    assert_eq!(status, UmarkFfiStatus::QuickLookInputTooLarge.code());
    assert!(buffer_bytes(&payload).is_empty());
    assert!(!buffer_bytes(&error).is_empty());
    free(&mut payload);
    free(&mut error);
}

#[test]
fn invalid_utf8_and_invalid_pointer_shapes_return_owned_errors() {
    let invalid = [0xf0, 0x28, 0x8c, 0x28];
    let (status, mut payload, mut error) = render(&invalid, b"/tmp/invalid.md");
    assert_eq!(status, UmarkFfiStatus::InvalidUtf8.code());
    assert!(buffer_bytes(&payload).is_empty());
    assert!(str::from_utf8(buffer_bytes(&error)).is_ok());
    free(&mut payload);
    free(&mut error);

    let mut payload = UmarkBuffer::empty();
    let mut error = UmarkBuffer::empty();
    let path = b"/tmp/null.md";
    let status = unsafe {
        umark_render_quicklook(
            ptr::null(),
            1,
            path.as_ptr(),
            path.len(),
            &mut payload,
            &mut error,
        )
    };
    assert_eq!(status, UmarkFfiStatus::NullInput.code());
    assert!(buffer_bytes(&payload).is_empty());
    free(&mut payload);
    free(&mut error);
}

#[test]
fn document_path_is_required_rejects_nul_and_accepts_non_utf8_bytes() {
    let (status, mut payload, mut error) = render(b"body", b"");
    assert_eq!(status, UmarkFfiStatus::InvalidArgument.code());
    assert!(buffer_bytes(&payload).is_empty());
    free(&mut payload);
    free(&mut error);

    let mut payload = UmarkBuffer::empty();
    let mut error = UmarkBuffer::empty();
    let status = unsafe {
        umark_render_quicklook(
            b"body".as_ptr(),
            4,
            ptr::null(),
            1,
            &mut payload,
            &mut error,
        )
    };
    assert_eq!(status, UmarkFfiStatus::InvalidArgument.code());
    assert!(buffer_bytes(&payload).is_empty());
    free(&mut payload);
    free(&mut error);

    let (status, mut payload, mut error) = render(b"body", b"/tmp/a\0b.md");
    assert_eq!(status, UmarkFfiStatus::InvalidArgument.code());
    assert!(buffer_bytes(&payload).is_empty());
    free(&mut payload);
    free(&mut error);

    let non_utf8 = [b'/', b't', b'm', b'p', b'/', 0xff, b'.', b'm', b'd'];
    let (status, mut payload, mut error) = render(b"body", &non_utf8);
    assert_eq!(status, UmarkFfiStatus::Ok.code());
    let value = parse_payload(&payload);
    assert_eq!(value["title"], "Document");
    assert!(!value.to_string().contains("/tmp/"));
    free(&mut payload);
    free(&mut error);
}

#[test]
fn attachment_limit_is_visible_and_content_ids_remain_unique() {
    let markdown = (1..=MAX_QUICKLOOK_ATTACHMENTS + 1)
        .map(|index| format!("![image {index}](images/{index}.png)"))
        .collect::<Vec<_>>()
        .join("\n\n");
    let value = assert_success(markdown.as_bytes());
    let attachments = value["attachments"].as_array().cloned().unwrap_or_default();
    assert_eq!(attachments.len(), MAX_QUICKLOOK_ATTACHMENTS);
    assert_eq!(value["truncated"], true);
    for (index, attachment) in attachments.iter().enumerate() {
        assert_eq!(
            attachment["contentId"],
            format!("umark-image-{}", index + 1)
        );
    }
}

#[test]
#[ignore = "run through scripts/run-stability-soak.sh"]
fn quicklook_ffi_soak_releases_every_buffer() {
    let seed = std::env::var("UMARK_SOAK_SEED")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0x554d_4152_4b14_0003);
    let image_set = (1..=MAX_QUICKLOOK_ATTACHMENTS)
        .map(|index| format!("![alt {index}](./assets/image-{index}.png)"))
        .collect::<Vec<_>>()
        .join("\n");
    for iteration in 0..100 {
        let markdown = match iteration % 4 {
            0 => format!("# seed {seed} iteration {iteration}\n\n正文 😀"),
            1 => String::from("<script>alert(1)</script> [x](javascript:alert(2))"),
            2 => image_set.clone(),
            _ => String::new(),
        };
        let (status, mut payload, mut error) = render(markdown.as_bytes(), b"/tmp/soak.md");
        assert_eq!(status, UmarkFfiStatus::Ok.code());
        let value = parse_payload(&payload);
        let html = value["html"].as_str().unwrap_or_default();
        assert!(html.contains("connect-src &#39;none&#39;") || html.contains("connect-src 'none'"));
        assert!(!html.contains("<script>alert"));
        assert!(buffer_bytes(&error).is_empty());
        free(&mut payload);
        free(&mut error);
        assert!(payload.ptr.is_null() && payload.len == 0);
        assert!(error.ptr.is_null() && error.len == 0);
    }

    let exact = vec![b'a'; MAX_QUICKLOOK_MARKDOWN_BYTES];
    let (status, mut payload, mut error) = render(&exact, b"/tmp/exact.md");
    assert_eq!(status, UmarkFfiStatus::Ok.code());
    free(&mut payload);
    free(&mut error);
    let over = vec![b'a'; MAX_QUICKLOOK_MARKDOWN_BYTES + 1];
    let (status, mut payload, mut error) = render(&over, b"/tmp/over.md");
    assert_eq!(status, UmarkFfiStatus::QuickLookInputTooLarge.code());
    free(&mut payload);
    free(&mut error);
    let (status, mut payload, mut error) = render(&[0xff], b"/tmp/invalid.md");
    assert_eq!(status, UmarkFfiStatus::InvalidUtf8.code());
    free(&mut payload);
    free(&mut error);
    eprintln!(
        "QuickLookFfiSoakF1 seed={seed} renders=103 exact10MiB=passed overLimit=rejected buffers=freed"
    );
}

#[test]
fn output_alias_is_rejected_and_repeated_free_remains_safe() {
    let markdown = b"body";
    let path = b"/tmp/body.md";
    let mut output = UmarkBuffer::empty();
    let status = unsafe {
        umark_render_quicklook(
            markdown.as_ptr(),
            markdown.len(),
            path.as_ptr(),
            path.len(),
            &mut output,
            &mut output,
        )
    };
    assert_eq!(status, UmarkFfiStatus::AliasedOutputs.code());
    assert!(!buffer_bytes(&output).is_empty());
    free(&mut output);
    free(&mut output);
}

#[test]
fn existing_roundtrip_probe_is_unchanged() {
    let input = "F1 regression \0 中文".as_bytes();
    let mut payload = UmarkBuffer::empty();
    let mut error = UmarkBuffer::empty();
    let status =
        unsafe { umark_ffi_probe_roundtrip(input.as_ptr(), input.len(), &mut payload, &mut error) };
    assert_eq!(status, UmarkFfiStatus::Ok.code());
    assert_eq!(buffer_bytes(&payload), input);
    assert!(buffer_bytes(&error).is_empty());
    free(&mut payload);
    free(&mut error);
}
