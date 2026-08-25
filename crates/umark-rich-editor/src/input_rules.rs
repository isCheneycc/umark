//! Pure Markdown input-rule planning.
//!
//! Plans use exact source spans supplied by the accepted projection. They do
//! not inspect parser delimiters heuristically and never mutate a document.

use umark_document::{LineEnding, SourceSpan, Utf8Offset};
use umark_render_model::HeadingLevel;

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
