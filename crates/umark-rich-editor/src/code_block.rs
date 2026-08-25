//! Conservative fenced-code editing over exact accepted-parse evidence.

use umark_document::{LineEnding, SourceSpan, Utf8Offset};

use crate::input_rules::{BlockEditDecision, apply_single_edit, requires_split};

/// Maximum code literal inspected to prove that an edit cannot expose a fence.
pub const MAX_EDITABLE_CODE_EVIDENCE_BYTES: usize = 256 * 1024;

/// Exact source evidence for one fenced code block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FencedCodeEvidence<'a> {
    /// Exact opening marker span (only the backtick or tilde run).
    pub opening_fence_span: SourceSpan,
    /// Exact opening marker source.
    pub opening_fence_source: &'a str,
    /// Exact code literal extent, excluding both fences.
    pub content_span: SourceSpan,
    /// Exact bytes covered by `content_span`.
    pub content_source: &'a str,
    /// Exact closing marker span.
    pub closing_fence_span: Option<SourceSpan>,
    /// Exact closing marker source.
    pub closing_fence_source: Option<&'a str>,
    /// Exact info string following the opening marker.
    pub info: &'a str,
    /// Whether the parser classified this as fenced rather than indented code.
    pub fenced: bool,
    /// Whether the accepted parse proved a closing fence.
    pub closed: bool,
}

/// User input inside a source-preserving fenced code literal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodeBlockEdit<'a> {
    /// Insert the document's preferred line ending.
    Enter {
        /// Canonical code-content caret.
        caret: Utf8Offset,
        /// Preferred line-ending spelling.
        line_ending: LineEnding,
    },
    /// Insert a caller-configured count of ASCII spaces.
    Tab {
        /// Canonical code-content caret.
        caret: Utf8Offset,
        /// Space count, limited to 1 through 16.
        spaces: usize,
    },
    /// Ordinary typing, deletion, paste, or a final IME commit.
    Replace {
        /// Exact content-local source extent.
        range: SourceSpan,
        /// Valid UTF-8 replacement bytes.
        replacement: &'a str,
    },
}

/// Plans one fenced-code edit without changing either source fence.
///
/// Indented, unclosed, ambiguous, Mermaid, and PlantUML blocks are declined.
/// The bounded post-edit literal is scanned for a line that could become a
/// closing fence; such edits route to Split rather than invalidating hidden
/// marker geometry.
#[must_use]
pub fn plan_fenced_code_edit(
    evidence: FencedCodeEvidence<'_>,
    edit: CodeBlockEdit<'_>,
) -> BlockEditDecision {
    let Some(fence) = validate_fenced_code(&evidence) else {
        return requires_split(
            "fenced code edit",
            "block is indented, unclosed, unsupported, ambiguous, or exceeds bounded evidence",
            Some(evidence.content_span),
        );
    };

    let (range, replacement) = match edit {
        CodeBlockEdit::Enter { caret, line_ending } => {
            (SourceSpan::empty_at(caret), line_ending.as_str().to_owned())
        }
        CodeBlockEdit::Tab { caret, spaces } => {
            if !(1..=16).contains(&spaces) {
                return requires_split(
                    "fenced code tab",
                    "configured tab width must be between one and sixteen spaces",
                    Some(SourceSpan::empty_at(caret)),
                );
            }
            (SourceSpan::empty_at(caret), " ".repeat(spaces))
        }
        CodeBlockEdit::Replace { range, replacement } => {
            if replacement.len() > MAX_EDITABLE_CODE_EVIDENCE_BYTES {
                return requires_split(
                    "fenced code edit",
                    "replacement exceeds bounded code evidence",
                    Some(range),
                );
            }
            (range, replacement.to_owned())
        }
    };

    let Some((relative_start, relative_end)) = relative_content_range(evidence.content_span, range)
    else {
        return requires_split(
            "fenced code edit",
            "edit is outside the exact code literal or not on UTF-8 boundaries",
            Some(range),
        );
    };
    let Some(prefix) = evidence.content_source.get(..relative_start) else {
        return requires_split(
            "fenced code edit",
            "edit start is not an exact UTF-8 boundary",
            Some(range),
        );
    };
    let Some(suffix) = evidence.content_source.get(relative_end..) else {
        return requires_split(
            "fenced code edit",
            "edit end is not an exact UTF-8 boundary",
            Some(range),
        );
    };
    let Some(result_len) = prefix
        .len()
        .checked_add(replacement.len())
        .and_then(|len| len.checked_add(suffix.len()))
    else {
        return requires_split(
            "fenced code edit",
            "post-edit literal length overflowed",
            Some(range),
        );
    };
    if result_len > MAX_EDITABLE_CODE_EVIDENCE_BYTES {
        return requires_split(
            "fenced code edit",
            "post-edit literal exceeds bounded fence-hazard evidence",
            Some(range),
        );
    }
    let mut result = String::with_capacity(result_len);
    result.push_str(prefix);
    result.push_str(&replacement);
    result.push_str(suffix);
    if contains_closing_fence_line(&result, fence) {
        return requires_split(
            "fenced code edit",
            "edit would create or expose a closing-fence line inside the literal",
            Some(range),
        );
    }

    let Some(caret) = range.start().get().checked_add(replacement.len()) else {
        return requires_split(
            "fenced code edit",
            "post-edit caret coordinate overflowed",
            Some(range),
        );
    };
    apply_single_edit(range, replacement, Utf8Offset::new(caret))
}

/// Returns false unconditionally: Markdown block rules never run in code.
#[must_use]
pub const fn fenced_code_allows_block_input_rules() -> bool {
    false
}

#[derive(Clone, Copy)]
struct FenceProof {
    byte: u8,
    opening_len: usize,
}

fn validate_fenced_code(evidence: &FencedCodeEvidence<'_>) -> Option<FenceProof> {
    if !evidence.fenced
        || !evidence.closed
        || evidence.content_span.len_bytes() != evidence.content_source.len()
        || evidence.content_source.len() > MAX_EDITABLE_CODE_EVIDENCE_BYTES
        || evidence.info.len() > 1024
        || evidence
            .info
            .bytes()
            .any(|byte| matches!(byte, b'\r' | b'\n'))
        || unsupported_language(evidence.info)
    {
        return None;
    }
    let closing_span = evidence.closing_fence_span?;
    let closing_source = evidence.closing_fence_source?;
    if evidence.opening_fence_span.len_bytes() != evidence.opening_fence_source.len()
        || closing_span.len_bytes() != closing_source.len()
        || evidence.opening_fence_span.end().get() > evidence.content_span.start().get()
        || evidence.content_span.end().get() > closing_span.start().get()
    {
        return None;
    }
    let byte = exact_fence_run(evidence.opening_fence_source)?;
    if exact_fence_run(closing_source)? != byte
        || closing_source.len() < evidence.opening_fence_source.len()
    {
        return None;
    }
    Some(FenceProof {
        byte,
        opening_len: evidence.opening_fence_source.len(),
    })
}

fn exact_fence_run(source: &str) -> Option<u8> {
    let byte = *source.as_bytes().first()?;
    if source.len() < 3
        || !matches!(byte, b'`' | b'~')
        || !source.bytes().all(|candidate| candidate == byte)
    {
        return None;
    }
    Some(byte)
}

fn unsupported_language(info: &str) -> bool {
    let language = info.split_whitespace().next().unwrap_or_default();
    language.eq_ignore_ascii_case("mermaid") || language.eq_ignore_ascii_case("plantuml")
}

fn relative_content_range(content: SourceSpan, range: SourceSpan) -> Option<(usize, usize)> {
    if range.start().get() < content.start().get() || range.end().get() > content.end().get() {
        return None;
    }
    Some((
        range.start().get().checked_sub(content.start().get())?,
        range.end().get().checked_sub(content.start().get())?,
    ))
}

fn contains_closing_fence_line(source: &str, fence: FenceProof) -> bool {
    let bytes = source.as_bytes();
    let mut line_start = 0usize;
    while line_start <= bytes.len() {
        let mut cursor = line_start;
        let mut spaces = 0usize;
        while cursor < bytes.len() && bytes[cursor] == b' ' && spaces < 4 {
            spaces += 1;
            cursor += 1;
        }
        if spaces <= 3 {
            let run_start = cursor;
            while cursor < bytes.len() && bytes[cursor] == fence.byte {
                cursor += 1;
            }
            if cursor.saturating_sub(run_start) >= fence.opening_len {
                let mut tail = cursor;
                while tail < bytes.len() && matches!(bytes[tail], b' ' | b'\t') {
                    tail += 1;
                }
                if tail == bytes.len() || matches!(bytes[tail], b'\r' | b'\n') {
                    return true;
                }
            }
        }
        let Some(next) = bytes[line_start..]
            .iter()
            .position(|byte| matches!(byte, b'\r' | b'\n'))
            .and_then(|relative| line_start.checked_add(relative))
        else {
            break;
        };
        line_start =
            if bytes[next] == b'\r' && bytes.get(next + 1).is_some_and(|byte| *byte == b'\n') {
                next + 2
            } else {
                next + 1
            };
    }
    false
}
