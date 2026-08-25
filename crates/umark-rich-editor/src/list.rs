//! Lossless, source-preserving list edit planning.
//!
//! This module consumes exact prefix/content evidence from an accepted parse
//! and emits only pre-transaction [`umark_document::TextEdit`] geometry. It
//! never owns or mutates a document buffer.

use umark_document::{LineEnding, SourceSpan, Utf8Offset};

use crate::input_rules::{
    BlockEditDecision, MAX_BLOCK_RULE_PREFIX_BYTES, apply_single_edit, requires_split,
};

/// Maximum item-local source inspected by a list planner.
pub const MAX_LIST_ITEM_EVIDENCE_BYTES: usize = 64 * 1024;

/// Exact unordered-list marker spelling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BulletMarker {
    /// Hyphen (`-`).
    Hyphen,
    /// Asterisk (`*`).
    Asterisk,
    /// Plus (`+`).
    Plus,
}

impl BulletMarker {
    /// Returns the exact source byte used by the marker.
    #[must_use]
    pub const fn as_char(self) -> char {
        match self {
            Self::Hyphen => '-',
            Self::Asterisk => '*',
            Self::Plus => '+',
        }
    }
}

/// Exact ordered-list delimiter spelling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrderedDelimiter {
    /// Period delimiter (`1.`).
    Period,
    /// Closing-parenthesis delimiter (`1)`).
    Parenthesis,
}

impl OrderedDelimiter {
    /// Returns the exact source byte used by the delimiter.
    #[must_use]
    pub const fn as_char(self) -> char {
        match self {
            Self::Period => '.',
            Self::Parenthesis => ')',
        }
    }
}

/// Parsed source spelling of one list marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListMarker {
    /// An unordered marker whose character must be preserved.
    Bullet(BulletMarker),
    /// A one-to-nine-digit ordered marker.
    Ordered {
        /// Numeric value represented in source.
        number: u64,
        /// Number of source digits, including retained leading zeroes.
        digit_width: usize,
        /// Exact delimiter spelling.
        delimiter: OrderedDelimiter,
    },
}

/// Parses an exact one-byte bullet or CommonMark ordered marker.
#[must_use]
pub fn parse_list_marker(source: &str) -> Option<ListMarker> {
    match source {
        "-" => return Some(ListMarker::Bullet(BulletMarker::Hyphen)),
        "*" => return Some(ListMarker::Bullet(BulletMarker::Asterisk)),
        "+" => return Some(ListMarker::Bullet(BulletMarker::Plus)),
        _ => {}
    }

    let split = source.len().checked_sub(1)?;
    let (digits, delimiter) = source.split_at_checked(split)?;
    let delimiter = match delimiter {
        "." => OrderedDelimiter::Period,
        ")" => OrderedDelimiter::Parenthesis,
        _ => return None,
    };
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = digits.bytes().try_fold(0_u64, |value, digit| {
        value
            .checked_mul(10)
            .and_then(|value| value.checked_add(u64::from(digit - b'0')))
    })?;
    Some(ListMarker::Ordered {
        number,
        digit_width: digits.len(),
        delimiter,
    })
}

/// Exact evidence for pressing Enter within one editable list item.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ListEnterRequest<'a> {
    /// Entire item prefix: indentation, marker, spacing, and optional task box.
    pub prefix_span: SourceSpan,
    /// Exact bytes covered by `prefix_span`.
    pub prefix_source: &'a str,
    /// Exact leading indentation contained in the prefix.
    pub indent_source: &'a str,
    /// Exact parser-proven list marker source.
    pub marker_source: &'a str,
    /// Exact item content extent, excluding the structural prefix.
    pub content_span: SourceSpan,
    /// Exact content bytes; multiline content is conservatively declined.
    pub content_source: &'a str,
    /// Canonical caret position.
    pub caret: Utf8Offset,
    /// Preferred new-line spelling.
    pub line_ending: LineEnding,
    /// Whether this item is a task item.
    pub task: bool,
    /// Nesting depth where zero means a top-level list item.
    pub depth: u32,
    /// Exact one-level indentation to delete when an empty nested item exits.
    pub outdent_span: Option<SourceSpan>,
    /// Exact bytes covered by `outdent_span`.
    pub outdent_source: Option<&'a str>,
}

/// Plans list Enter while retaining the current marker and indentation style.
///
/// Non-empty items continue only from their exact content end. Top-level empty
/// items delete their full structural prefix. Nested empty items remove one
/// parser-proven indentation layer, so a second empty Enter can exit normally.
#[must_use]
pub fn plan_list_enter(request: ListEnterRequest<'_>) -> BlockEditDecision {
    let Some(marker) = validate_list_enter(&request) else {
        return requires_split(
            "list enter",
            "item prefix, marker, content, or caret evidence is not exact",
            Some(request.prefix_span),
        );
    };

    if request.content_source.is_empty() {
        if request.depth == 0 {
            return apply_single_edit(request.prefix_span, "", request.prefix_span.start());
        }
        let (Some(outdent_span), Some(outdent_source)) =
            (request.outdent_span, request.outdent_source)
        else {
            return requires_split(
                "list enter",
                "nested empty item has no exact one-level indentation",
                Some(request.prefix_span),
            );
        };
        if !valid_outdent(request.prefix_span, outdent_span, outdent_source) {
            return requires_split(
                "list enter",
                "nested outdent evidence is not a prefix whitespace layer",
                Some(outdent_span),
            );
        }
        let Some(caret) = request.caret.get().checked_sub(outdent_span.len_bytes()) else {
            return requires_split(
                "list enter",
                "nested outdent caret coordinate underflowed",
                Some(outdent_span),
            );
        };
        return apply_single_edit(outdent_span, "", Utf8Offset::new(caret));
    }

    if request.caret != request.content_span.end() || contains_line_ending(request.content_source) {
        return requires_split(
            "list enter",
            "mid-item or multiline list splitting needs accepted block-tree reconciliation",
            Some(request.content_span),
        );
    }

    let Some(next_marker) = continuation_marker(marker) else {
        return requires_split(
            "list enter",
            "ordered marker cannot be incremented within CommonMark's nine-digit limit",
            Some(request.prefix_span),
        );
    };
    let ending = request.line_ending.as_str();
    let task_prefix = if request.task { " [ ] " } else { " " };
    let mut insertion = String::with_capacity(
        ending.len() + request.indent_source.len() + next_marker.len() + task_prefix.len(),
    );
    insertion.push_str(ending);
    insertion.push_str(request.indent_source);
    insertion.push_str(&next_marker);
    insertion.push_str(task_prefix);
    let Some(caret) = request.caret.get().checked_add(insertion.len()) else {
        return requires_split(
            "list enter",
            "continuation caret coordinate overflowed",
            Some(request.content_span),
        );
    };
    apply_single_edit(
        SourceSpan::empty_at(request.caret),
        insertion,
        Utf8Offset::new(caret),
    )
}

fn validate_list_enter(request: &ListEnterRequest<'_>) -> Option<ListMarker> {
    if request.prefix_span.len_bytes() != request.prefix_source.len()
        || request.content_span.len_bytes() != request.content_source.len()
        || request.prefix_span.end() != request.content_span.start()
        || !request.content_span.contains_inclusive_end(request.caret)
        || request.prefix_source.len() > MAX_LIST_ITEM_EVIDENCE_BYTES
        || request.content_source.len() > MAX_LIST_ITEM_EVIDENCE_BYTES
        || request.indent_source.len() > MAX_BLOCK_RULE_PREFIX_BYTES
        || !request
            .indent_source
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
        || !request.prefix_source.starts_with(request.indent_source)
    {
        return None;
    }
    let marker = parse_list_marker(request.marker_source)?;
    let after_indent = request.prefix_source.strip_prefix(request.indent_source)?;
    let after_marker = after_indent.strip_prefix(request.marker_source)?;
    let expected_suffix = if request.task {
        matches!(after_marker, " [ ] " | " [x] " | " [X] ")
    } else {
        after_marker == " "
    };
    expected_suffix.then_some(marker)
}

fn continuation_marker(marker: ListMarker) -> Option<String> {
    match marker {
        ListMarker::Bullet(marker) => Some(marker.as_char().to_string()),
        ListMarker::Ordered {
            number,
            digit_width,
            delimiter,
        } => {
            let next = number.checked_add(1)?;
            if next > 999_999_999 {
                return None;
            }
            let digits = next.to_string();
            let padding = digit_width.saturating_sub(digits.len());
            let mut source = String::with_capacity(digit_width.max(digits.len()) + 1);
            source.extend(std::iter::repeat_n('0', padding));
            source.push_str(&digits);
            source.push(delimiter.as_char());
            Some(source)
        }
    }
}

fn contains_line_ending(source: &str) -> bool {
    source.bytes().any(|byte| matches!(byte, b'\r' | b'\n'))
}

fn valid_outdent(prefix: SourceSpan, span: SourceSpan, source: &str) -> bool {
    !source.is_empty()
        && span.start() == prefix.start()
        && span.end().get() <= prefix.end().get()
        && span.len_bytes() == source.len()
        && source.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
}

/// Exact evidence for indenting a list item beneath a previous sibling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ListIndentRequest<'a> {
    /// Empty insertion point at the current item line start.
    pub item_start: Utf8Offset,
    /// Exact indentation unit derived from the parent content column.
    pub parent_content_indent: &'a str,
    /// Whether a parser-proven previous sibling can be the parent.
    pub has_legal_parent: bool,
    /// Whether moving only the marker line would strand descendant source.
    pub requires_subtree_migration: bool,
}

/// Plans Tab for a list item.
///
/// The caller supplies the exact indentation bytes derived from the intended
/// parent's content column. This avoids a fixed-width rewrite and preserves
/// tabs or mixed indentation selected by the source parser.
#[must_use]
pub fn plan_list_indent(request: ListIndentRequest<'_>) -> BlockEditDecision {
    if !request.has_legal_parent {
        return BlockEditDecision::NoOp;
    }
    if request.requires_subtree_migration {
        return requires_split(
            "list indent",
            "list item descendants require one exact subtree migration transaction",
            Some(SourceSpan::empty_at(request.item_start)),
        );
    }
    if request.parent_content_indent.is_empty()
        || request.parent_content_indent.len() > MAX_BLOCK_RULE_PREFIX_BYTES
        || !request
            .parent_content_indent
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
    {
        return requires_split(
            "list indent",
            "parent content indentation is not exact bounded whitespace",
            Some(SourceSpan::empty_at(request.item_start)),
        );
    }
    let Some(caret) = request
        .item_start
        .get()
        .checked_add(request.parent_content_indent.len())
    else {
        return requires_split(
            "list indent",
            "indent caret coordinate overflowed",
            Some(SourceSpan::empty_at(request.item_start)),
        );
    };
    apply_single_edit(
        SourceSpan::empty_at(request.item_start),
        request.parent_content_indent,
        Utf8Offset::new(caret),
    )
}

/// Plans Shift+Tab by deleting one parser-proven indentation layer.
#[must_use]
pub fn plan_list_outdent(
    item_prefix: SourceSpan,
    one_level_span: Option<SourceSpan>,
    one_level_source: Option<&str>,
    caret: Utf8Offset,
    requires_subtree_migration: bool,
) -> BlockEditDecision {
    let (Some(span), Some(source)) = (one_level_span, one_level_source) else {
        return BlockEditDecision::NoOp;
    };
    if requires_subtree_migration {
        return requires_split(
            "list outdent",
            "list item descendants require one exact subtree migration transaction",
            Some(item_prefix),
        );
    }
    if !valid_outdent(item_prefix, span, source) || caret.get() < span.end().get() {
        return requires_split(
            "list outdent",
            "one-level indentation or caret evidence is not exact",
            Some(span),
        );
    }
    let Some(caret_after) = caret.get().checked_sub(span.len_bytes()) else {
        return requires_split(
            "list outdent",
            "outdent caret coordinate underflowed",
            Some(span),
        );
    };
    apply_single_edit(span, "", Utf8Offset::new(caret_after))
}
