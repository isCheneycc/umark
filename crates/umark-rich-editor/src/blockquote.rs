//! Exact blockquote prefix planning.

use umark_document::{LineEnding, SourceSpan, Utf8Offset};

use crate::input_rules::{BlockEditDecision, apply_single_edit, requires_split};

/// Maximum quote-local source evidence inspected by one operation.
pub const MAX_BLOCKQUOTE_EVIDENCE_BYTES: usize = 64 * 1024;

/// Exact source evidence for Enter within one editable quote paragraph.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockquoteEnterRequest<'a> {
    /// Complete quote prefix, including every retained nesting layer.
    pub prefix_span: SourceSpan,
    /// Exact bytes covered by `prefix_span`.
    pub prefix_source: &'a str,
    /// Innermost parser-proven quote marker plus its optional following space.
    pub active_layer_span: SourceSpan,
    /// Exact bytes covered by `active_layer_span` (`>` or `> `).
    pub active_layer_source: &'a str,
    /// Exact current quote content extent.
    pub content_span: SourceSpan,
    /// Exact current quote content bytes.
    pub content_source: &'a str,
    /// Canonical caret position.
    pub caret: Utf8Offset,
    /// Preferred new-line spelling.
    pub line_ending: LineEnding,
}

/// Plans Enter in a quote while preserving every source marker byte.
///
/// A non-empty quote continues with the complete existing prefix. An empty
/// quote removes only its innermost exact layer, so nested quotes exit one
/// level per operation.
#[must_use]
pub fn plan_blockquote_enter(request: BlockquoteEnterRequest<'_>) -> BlockEditDecision {
    if !valid_quote_evidence(&request) {
        return requires_split(
            "blockquote enter",
            "quote prefix, active marker, content, or caret evidence is not exact",
            Some(request.prefix_span),
        );
    }
    if request.content_source.is_empty() {
        let Some(caret) = request
            .caret
            .get()
            .checked_sub(request.active_layer_span.len_bytes())
        else {
            return requires_split(
                "blockquote enter",
                "quote exit caret coordinate underflowed",
                Some(request.active_layer_span),
            );
        };
        return apply_single_edit(request.active_layer_span, "", Utf8Offset::new(caret));
    }
    if request.caret != request.content_span.end()
        || request
            .content_source
            .bytes()
            .any(|byte| matches!(byte, b'\r' | b'\n'))
    {
        return requires_split(
            "blockquote enter",
            "mid-content or multiline quote splitting needs accepted block-tree reconciliation",
            Some(request.content_span),
        );
    }
    let ending = request.line_ending.as_str();
    let mut insertion = String::with_capacity(ending.len() + request.prefix_source.len());
    insertion.push_str(ending);
    insertion.push_str(request.prefix_source);
    let Some(caret) = request.caret.get().checked_add(insertion.len()) else {
        return requires_split(
            "blockquote enter",
            "quote continuation caret coordinate overflowed",
            Some(request.content_span),
        );
    };
    apply_single_edit(
        SourceSpan::empty_at(request.caret),
        insertion,
        Utf8Offset::new(caret),
    )
}

/// Plans Backspace at the first visible quote-content position.
#[must_use]
pub fn plan_blockquote_backspace(
    prefix_span: SourceSpan,
    prefix_source: &str,
    active_layer_span: SourceSpan,
    active_layer_source: &str,
    content_start: Utf8Offset,
    caret: Utf8Offset,
) -> BlockEditDecision {
    if caret != content_start {
        return BlockEditDecision::NoOp;
    }
    let request = BlockquoteEnterRequest {
        prefix_span,
        prefix_source,
        active_layer_span,
        active_layer_source,
        content_span: SourceSpan::empty_at(content_start),
        content_source: "",
        caret,
        line_ending: LineEnding::Lf,
    };
    if !valid_quote_evidence(&request) {
        return requires_split(
            "blockquote backspace",
            "quote prefix or active marker evidence is not exact",
            Some(prefix_span),
        );
    }
    let Some(caret_after) = caret.get().checked_sub(active_layer_span.len_bytes()) else {
        return requires_split(
            "blockquote backspace",
            "quote backspace coordinate underflowed",
            Some(active_layer_span),
        );
    };
    apply_single_edit(active_layer_span, "", Utf8Offset::new(caret_after))
}

fn valid_quote_evidence(request: &BlockquoteEnterRequest<'_>) -> bool {
    if request.prefix_source.is_empty()
        || request.prefix_source.len() > MAX_BLOCKQUOTE_EVIDENCE_BYTES
        || request.content_source.len() > MAX_BLOCKQUOTE_EVIDENCE_BYTES
        || request.prefix_span.len_bytes() != request.prefix_source.len()
        || request.content_span.len_bytes() != request.content_source.len()
        || request.prefix_span.end() != request.content_span.start()
        || !request.content_span.contains_inclusive_end(request.caret)
        || !matches!(request.active_layer_source, ">" | "> ")
        || request.active_layer_span.len_bytes() != request.active_layer_source.len()
        || request.active_layer_span.start().get() < request.prefix_span.start().get()
        || request.active_layer_span.end().get() > request.prefix_span.end().get()
        || !request
            .prefix_source
            .bytes()
            .all(|byte| matches!(byte, b'>' | b' ' | b'\t'))
    {
        return false;
    }
    let Some(relative_start) = request
        .active_layer_span
        .start()
        .get()
        .checked_sub(request.prefix_span.start().get())
    else {
        return false;
    };
    let Some(relative_end) = relative_start.checked_add(request.active_layer_source.len()) else {
        return false;
    };
    request
        .prefix_source
        .get(relative_start..relative_end)
        .is_some_and(|source| source == request.active_layer_source)
}
