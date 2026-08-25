//! Pure Markdown input-rule planning.
//!
//! Plans use exact source spans supplied by the accepted projection. They do
//! not inspect parser delimiters heuristically and never mutate a document.

use umark_document::{
    AnchorBias, DocumentRevision, EditKind, EditTransaction, LineEnding, Selection, SourceSpan,
    TextEdit, TransactionError, Utf8Offset,
};
use umark_render_model::HeadingLevel;

/// Maximum source prefix inspected by a block input rule.
///
/// Input rules are intentionally local. A larger prefix indicates that the
/// accepted projection did not provide the bounded paragraph evidence the
/// planner requires.
pub const MAX_BLOCK_RULE_PREFIX_BYTES: usize = 4 * 1024;

/// An exact, mutation-free description of one Rich block operation.
///
/// All edits use coordinates from the same pre-transaction document. The
/// owning editor may turn the plan into exactly one [`EditTransaction`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockEditPlan {
    edits: Box<[TextEdit]>,
    selection_after: Selection,
}

impl BlockEditPlan {
    pub(crate) fn new(
        edits: impl IntoIterator<Item = TextEdit>,
        selection_after: Selection,
    ) -> Self {
        Self {
            edits: edits.into_iter().collect::<Vec<_>>().into_boxed_slice(),
            selection_after,
        }
    }

    /// Exact source replacements, all expressed in pre-operation coordinates.
    #[must_use]
    pub fn edits(&self) -> &[TextEdit] {
        &self.edits
    }

    /// Directional marker-free selection after applying every edit.
    #[must_use]
    pub const fn selection_after(&self) -> Selection {
        self.selection_after
    }

    /// Validates this pure plan as one revision-guarded history transaction.
    ///
    /// # Errors
    ///
    /// Returns the document transaction error when the caller supplied
    /// overlapping or otherwise ambiguous edits.
    pub fn try_transaction(
        &self,
        selection_before: Selection,
        kind: EditKind,
        expected_revision: DocumentRevision,
    ) -> Result<EditTransaction, TransactionError> {
        EditTransaction::try_new(
            self.edits.iter().cloned(),
            selection_before,
            self.selection_after,
            kind,
            expected_revision,
        )
    }
}

/// Stable, source-aware explanation for declining a Rich block operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockPlanIssue {
    /// Stable operation label for diagnostics.
    pub operation: &'static str,
    /// Stable refusal reason for tests and user-facing routing.
    pub reason: &'static str,
    /// Exact relevant source extent when one is available.
    pub source_span: Option<SourceSpan>,
}

/// Complete result of a pure block edit request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BlockEditDecision {
    /// Exact edits and the post-edit selection are ready for one transaction.
    Apply(BlockEditPlan),
    /// The request is valid but intentionally changes no source.
    NoOp,
    /// Rich mode cannot prove the structure; route this source to Split.
    RequiresSplit(BlockPlanIssue),
}

pub(crate) fn apply_single_edit(
    range: SourceSpan,
    replacement: impl Into<String>,
    caret_after: Utf8Offset,
) -> BlockEditDecision {
    BlockEditDecision::Apply(BlockEditPlan::new(
        [TextEdit::new(range, replacement)],
        Selection::collapsed_at(caret_after, AnchorBias::After),
    ))
}

pub(crate) const fn requires_split(
    operation: &'static str,
    reason: &'static str,
    source_span: Option<SourceSpan>,
) -> BlockEditDecision {
    BlockEditDecision::RequiresSplit(BlockPlanIssue {
        operation,
        reason,
        source_span,
    })
}

/// Source container in which a block input rule was requested.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockInputContainer {
    /// A parser-proven ordinary paragraph.
    Paragraph,
    /// A list item; paragraph rules must not run implicitly.
    List,
    /// Fenced or indented code; inner Markdown rules are disabled.
    Code,
    /// Inert raw source.
    Raw,
    /// A structured read-only table.
    Table,
    /// Inline code within a paragraph.
    InlineCode,
}

/// The final input event that may arm a block rule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockInputEvent {
    /// A committed ordinary or IME space, never transient marked text.
    CommittedSpace,
    /// A committed Enter after the exact paragraph prefix.
    Enter,
    /// Transient IME marked text; block rules never run here.
    TransientComposition,
}

/// Exact structural evidence supplied by the accepted paragraph projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockInputContext {
    /// Current semantic source container.
    pub container: BlockInputContainer,
    /// Whether the prefix begins at the physical source line start.
    pub at_line_start: bool,
    /// Whether the prefix is the complete paragraph content.
    pub paragraph_contains_only_prefix: bool,
    /// Whether the parser/context has ruled out Setext/front-matter ambiguity.
    pub thematic_break_safe: bool,
}

impl BlockInputContext {
    /// Creates conservative paragraph evidence with thematic rules disabled.
    #[must_use]
    pub const fn paragraph() -> Self {
        Self {
            container: BlockInputContainer::Paragraph,
            at_line_start: true,
            paragraph_contains_only_prefix: true,
            thematic_break_safe: false,
        }
    }
}

/// Exact block candidate recognized from a bounded paragraph prefix.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BlockInputRuleCandidate {
    /// `- `, `* `, or `+ `, preserving the source marker.
    Bullet { marker: char },
    /// A one-to-nine-digit ordered marker with `.` or `)` delimiter.
    Ordered { number: u64, delimiter: char },
    /// `- [ ] `, `- [x] `, or `- [X] `.
    Task { checked: bool },
    /// `> ` at an empty paragraph start.
    BlockQuote,
    /// Exactly three backticks plus a bounded, backtick-free info string.
    CodeFence { info: String },
    /// Exact `---`, `***`, or `___` in explicitly safe context.
    ThematicBreak { marker: char },
}

/// Recognition result for a block input-rule candidate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BlockInputRuleDecision {
    /// A deterministic candidate is ready for the integration layer.
    Candidate(BlockInputRuleCandidate),
    /// The prefix does not request a rule in this context.
    NoMatch,
    /// It resembles a rule, but the supplied structural proof is insufficient.
    RequiresSplit(BlockPlanIssue),
}

/// Recognizes exact paragraph-start block syntax without mutating source.
///
/// `prefix` includes the final committed space for [`BlockInputEvent::CommittedSpace`]
/// and excludes the newline for [`BlockInputEvent::Enter`]. `---` is treated
/// as a thematic break only when `thematic_break_safe` is true; this keeps
/// front matter and Setext ambiguity out of optimistic Rich editing.
#[must_use]
pub fn block_input_rule_candidate(
    prefix: &str,
    event: BlockInputEvent,
    context: BlockInputContext,
) -> BlockInputRuleDecision {
    if event == BlockInputEvent::TransientComposition {
        return BlockInputRuleDecision::NoMatch;
    }
    if context.container != BlockInputContainer::Paragraph
        || !context.at_line_start
        || !context.paragraph_contains_only_prefix
    {
        return BlockInputRuleDecision::NoMatch;
    }
    if prefix.len() > MAX_BLOCK_RULE_PREFIX_BYTES {
        return BlockInputRuleDecision::RequiresSplit(BlockPlanIssue {
            operation: "block input rule",
            reason: "paragraph prefix exceeds bounded rule evidence",
            source_span: None,
        });
    }

    match event {
        BlockInputEvent::CommittedSpace => committed_space_candidate(prefix),
        BlockInputEvent::Enter => enter_candidate(prefix, context.thematic_break_safe),
        BlockInputEvent::TransientComposition => BlockInputRuleDecision::NoMatch,
    }
}

fn committed_space_candidate(prefix: &str) -> BlockInputRuleDecision {
    match prefix {
        "- " => candidate(BlockInputRuleCandidate::Bullet { marker: '-' }),
        "* " => candidate(BlockInputRuleCandidate::Bullet { marker: '*' }),
        "+ " => candidate(BlockInputRuleCandidate::Bullet { marker: '+' }),
        "> " => candidate(BlockInputRuleCandidate::BlockQuote),
        "- [ ] " => candidate(BlockInputRuleCandidate::Task { checked: false }),
        "- [x] " | "- [X] " => candidate(BlockInputRuleCandidate::Task { checked: true }),
        _ => ordered_candidate(prefix).map_or(BlockInputRuleDecision::NoMatch, candidate),
    }
}

fn ordered_candidate(prefix: &str) -> Option<BlockInputRuleCandidate> {
    let marker = prefix.strip_suffix(' ')?;
    let (digits, delimiter) = marker.split_at_checked(marker.len().checked_sub(1)?)?;
    let delimiter = match delimiter {
        "." => '.',
        ")" => ')',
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
    Some(BlockInputRuleCandidate::Ordered { number, delimiter })
}

fn enter_candidate(prefix: &str, thematic_safe: bool) -> BlockInputRuleDecision {
    if let Some(info) = prefix.strip_prefix("```") {
        if info
            .bytes()
            .any(|byte| byte == b'`' || matches!(byte, b'\r' | b'\n'))
        {
            return BlockInputRuleDecision::RequiresSplit(BlockPlanIssue {
                operation: "code fence input rule",
                reason: "ambiguous backtick fence or multiline info string",
                source_span: None,
            });
        }
        return candidate(BlockInputRuleCandidate::CodeFence {
            info: info.to_owned(),
        });
    }

    let marker = match prefix {
        "---" => Some('-'),
        "***" => Some('*'),
        "___" => Some('_'),
        _ => None,
    };
    let Some(marker) = marker else {
        return BlockInputRuleDecision::NoMatch;
    };
    if !thematic_safe {
        return BlockInputRuleDecision::RequiresSplit(BlockPlanIssue {
            operation: "thematic break input rule",
            reason: "Setext or front-matter ambiguity was not ruled out",
            source_span: None,
        });
    }
    candidate(BlockInputRuleCandidate::ThematicBreak { marker })
}

fn candidate(candidate: BlockInputRuleCandidate) -> BlockInputRuleDecision {
    BlockInputRuleDecision::Candidate(candidate)
}

/// Plans Enter after an exact three-backtick paragraph candidate.
///
/// The opening fence remains byte-for-byte unchanged. One insertion adds the
/// preferred line ending, an empty code line, and the exact closing fence;
/// Undo of that transaction restores the pre-Enter paragraph.
#[must_use]
pub fn plan_code_fence_enter(
    prefix_span: SourceSpan,
    prefix: &str,
    line_ending: LineEnding,
    context: BlockInputContext,
) -> BlockEditDecision {
    if prefix_span.len_bytes() != prefix.len() {
        return requires_split(
            "code fence input rule",
            "prefix span does not match supplied source",
            Some(prefix_span),
        );
    }
    if !matches!(
        block_input_rule_candidate(prefix, BlockInputEvent::Enter, context),
        BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::CodeFence { .. })
    ) {
        return requires_split(
            "code fence input rule",
            "prefix is not an exact safe three-backtick candidate",
            Some(prefix_span),
        );
    }
    let ending = line_ending.as_str();
    let mut replacement = String::with_capacity(ending.len() * 2 + 3);
    replacement.push_str(ending);
    replacement.push_str(ending);
    replacement.push_str("```");
    let Some(caret) = prefix_span.end().get().checked_add(ending.len()) else {
        return requires_split(
            "code fence input rule",
            "post-rule caret coordinate overflowed",
            Some(prefix_span),
        );
    };
    apply_single_edit(
        SourceSpan::empty_at(prefix_span.end()),
        replacement,
        Utf8Offset::new(caret),
    )
}

/// Plans the preferred newline after an exact safe thematic-break candidate.
#[must_use]
pub fn plan_thematic_break_enter(
    prefix_span: SourceSpan,
    prefix: &str,
    line_ending: LineEnding,
    context: BlockInputContext,
) -> BlockEditDecision {
    if prefix_span.len_bytes() != prefix.len()
        || !matches!(
            block_input_rule_candidate(prefix, BlockInputEvent::Enter, context),
            BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::ThematicBreak { .. })
        )
    {
        return requires_split(
            "thematic break input rule",
            "source is not an exact context-proven thematic break",
            Some(prefix_span),
        );
    }
    let ending = line_ending.as_str();
    let Some(caret) = prefix_span.end().get().checked_add(ending.len()) else {
        return requires_split(
            "thematic break input rule",
            "post-rule caret coordinate overflowed",
            Some(prefix_span),
        );
    };
    apply_single_edit(
        SourceSpan::empty_at(prefix_span.end()),
        ending,
        Utf8Offset::new(caret),
    )
}

/// A valid ATX-heading trigger typed at an empty paragraph start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeadingTrigger {
    level: HeadingLevel,
    marker_count: usize,
}

impl HeadingTrigger {
    /// Heading level selected by the trigger.
    #[must_use]
    pub const fn level(self) -> HeadingLevel {
        self.level
    }

    /// Count of `#` marker bytes before the trigger space.
    #[must_use]
    pub const fn marker_count(self) -> usize {
        self.marker_count
    }
}

/// Detects `# ` through `###### ` and rejects every other prefix.
///
/// The caller supplies the text bounded to the current paragraph from its
/// exact start through the just-inserted space. Consequently this function
/// never scans the document or guesses a block boundary.
#[must_use]
pub fn heading_trigger(block_prefix: &str) -> Option<HeadingTrigger> {
    let hashes = block_prefix.strip_suffix(' ')?;
    if hashes.is_empty() || hashes.len() > 6 || !hashes.bytes().all(|byte| byte == b'#') {
        return None;
    }
    let level = match hashes.len() {
        1 => HeadingLevel::H1,
        2 => HeadingLevel::H2,
        3 => HeadingLevel::H3,
        4 => HeadingLevel::H4,
        5 => HeadingLevel::H5,
        6 => HeadingLevel::H6,
        _ => return None,
    };
    Some(HeadingTrigger {
        level,
        marker_count: hashes.len(),
    })
}

/// Context-sensitive result of pressing Enter in an editable ATX heading.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HeadingEnterPlan {
    /// Empty heading exits to an empty paragraph by removing its exact marker.
    ExitEmpty {
        /// Exact marker span, including the required marker/content space.
        marker_span: SourceSpan,
    },
    /// Caret within content splits the heading; the following block is a
    /// paragraph, matching CommonMark source semantics.
    Split {
        /// Empty insertion span at the canonical caret.
        caret: SourceSpan,
        /// Preferred line ending only.
        insertion: &'static str,
    },
    /// Caret at content end creates a following paragraph.
    ParagraphAfter {
        /// Empty insertion span at the canonical caret.
        caret: SourceSpan,
        /// Preferred line ending only.
        insertion: &'static str,
    },
}

/// Plans Enter for an ATX heading from exact marker and content spans.
///
/// Returns `None` if the caret is outside the heading content or the marker
/// span is not an exact prefix of the complete heading source span.
#[must_use]
pub fn plan_heading_enter(
    heading_span: SourceSpan,
    marker_span: SourceSpan,
    content_span: SourceSpan,
    caret: Utf8Offset,
    _level: HeadingLevel,
    line_ending: LineEnding,
) -> Option<HeadingEnterPlan> {
    if marker_span.start() != heading_span.start()
        || marker_span.end().get() > content_span.start().get()
        || !content_span.contains_inclusive_end(caret)
    {
        return None;
    }
    if content_span.is_empty() {
        return Some(HeadingEnterPlan::ExitEmpty { marker_span });
    }
    let caret_span = SourceSpan::empty_at(caret);
    if caret == content_span.end() {
        return Some(HeadingEnterPlan::ParagraphAfter {
            caret: caret_span,
            insertion: line_ending.as_str(),
        });
    }
    Some(HeadingEnterPlan::Split {
        caret: caret_span,
        insertion: line_ending.as_str(),
    })
}

/// Plans Backspace at the first editable heading-content position.
///
/// Only the parser-provided marker span is removed; adjacent source is never
/// rewritten or normalized.
#[must_use]
pub fn heading_backspace_span(
    marker_span: SourceSpan,
    content_span: SourceSpan,
    caret: Utf8Offset,
) -> Option<SourceSpan> {
    (caret == content_span.start() && marker_span.end().get() <= caret.get()).then_some(marker_span)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_through_six_hashes_trigger() {
        for count in 1..=6 {
            let text = format!("{} ", "#".repeat(count));
            assert_eq!(
                heading_trigger(&text).map(HeadingTrigger::marker_count),
                Some(count)
            );
        }
        assert_eq!(heading_trigger("####### "), None);
        assert_eq!(heading_trigger("## x"), None);
        assert_eq!(heading_trigger(" ## "), None);
    }

    #[test]
    fn middle_and_end_enter_have_distinct_source_plans() {
        let heading = SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(9));
        let marker = SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(3));
        let content = SourceSpan::try_new(Utf8Offset::new(3), Utf8Offset::new(9));
        let (Ok(heading), Ok(marker), Ok(content)) = (heading, marker, content) else {
            panic!("test spans must be ordered");
        };
        assert_eq!(
            plan_heading_enter(
                heading,
                marker,
                content,
                Utf8Offset::new(5),
                HeadingLevel::H2,
                LineEnding::CrLf,
            ),
            Some(HeadingEnterPlan::Split {
                caret: SourceSpan::empty_at(Utf8Offset::new(5)),
                insertion: "\r\n",
            })
        );
        assert_eq!(
            plan_heading_enter(
                heading,
                marker,
                content,
                Utf8Offset::new(9),
                HeadingLevel::H2,
                LineEnding::Lf,
            ),
            Some(HeadingEnterPlan::ParagraphAfter {
                caret: SourceSpan::empty_at(Utf8Offset::new(9)),
                insertion: "\n",
            })
        );
    }

    #[test]
    fn empty_heading_and_backspace_remove_only_parser_marker() {
        let heading = SourceSpan::try_new(Utf8Offset::new(10), Utf8Offset::new(13));
        let marker = SourceSpan::try_new(Utf8Offset::new(10), Utf8Offset::new(13));
        let empty = SourceSpan::empty_at(Utf8Offset::new(13));
        let (Ok(heading), Ok(marker)) = (heading, marker) else {
            panic!("test spans must be ordered");
        };
        assert_eq!(
            plan_heading_enter(
                heading,
                marker,
                empty,
                empty.start(),
                HeadingLevel::H2,
                LineEnding::Lf,
            ),
            Some(HeadingEnterPlan::ExitEmpty {
                marker_span: marker,
            })
        );
        assert_eq!(
            heading_backspace_span(marker, empty, empty.start()),
            Some(marker)
        );
        assert_eq!(
            heading_backspace_span(marker, empty, Utf8Offset::new(12)),
            None
        );
    }
}
