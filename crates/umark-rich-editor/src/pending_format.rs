//! Renderer-neutral state for collapsed-caret inline formatting.
//!
//! Pending formatting never inserts empty Markdown delimiters. The state is
//! armed at one exact source caret and becomes active only after one committed
//! formatting transaction has installed visible content and parser-safe
//! markers.

use umark_document::{Selection, SourceSpan, Utf8Offset};

/// One inline format that can be armed at a collapsed caret.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum PendingInlineFormatKind {
    /// Strong emphasis.
    Bold,
    /// Emphasis.
    Italic,
    /// Strikethrough.
    Strikethrough,
    /// Literal inline code.
    InlineCode,
}

impl PendingInlineFormatKind {
    const fn bit(self) -> u8 {
        match self {
            Self::Bold => 1 << 0,
            Self::Italic => 1 << 1,
            Self::Strikethrough => 1 << 2,
            Self::InlineCode => 1 << 3,
        }
    }
}

/// Compact set of pending inline formats.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PendingInlineFormatSet(u8);

impl PendingInlineFormatSet {
    /// Whether no format is armed.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether the set contains one format.
    #[must_use]
    pub const fn contains(self, kind: PendingInlineFormatKind) -> bool {
        self.0 & kind.bit() != 0
    }

    fn toggle(&mut self, kind: PendingInlineFormatKind) {
        self.0 ^= kind.bit();
    }

    /// Iterates enabled formats in stable nesting order.
    pub fn iter(self) -> impl Iterator<Item = PendingInlineFormatKind> {
        [
            PendingInlineFormatKind::Bold,
            PendingInlineFormatKind::Italic,
            PendingInlineFormatKind::Strikethrough,
            PendingInlineFormatKind::InlineCode,
        ]
        .into_iter()
        .filter(move |kind| self.contains(*kind))
    }
}

/// Lifecycle of a pending inline format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingInlineFormatPhase {
    /// No source marker has been inserted; the next committed text owns the
    /// first formatting transaction.
    Armed {
        /// Exact caret at which formatting was requested.
        caret: Utf8Offset,
    },
    /// Exact visible source content currently enclosed by installed markers.
    Active {
        /// Marker-free content range. Its end is an eligible insertion edge.
        content_span: SourceSpan,
    },
}

/// A pending inline-format toggle that cannot be represented without first
/// changing source marker geometry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingInlineFormatConflict {
    /// Inline code cannot be combined with emphasis or strikethrough.
    IncompatibleInlineCode {
        /// Newly requested format.
        requested: PendingInlineFormatKind,
    },
    /// An active marker pair cannot be changed by editor-only state.
    ActiveRangeRetoggle {
        /// Newly requested format.
        requested: PendingInlineFormatKind,
    },
}

impl core::fmt::Display for PendingInlineFormatConflict {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::IncompatibleInlineCode { requested } => write!(
                formatter,
                "pending inline code cannot be combined with {requested:?}"
            ),
            Self::ActiveRangeRetoggle { requested } => write!(
                formatter,
                "active inline marker geometry cannot retoggle {requested:?} without a source transaction"
            ),
        }
    }
}

impl std::error::Error for PendingInlineFormatConflict {}

/// Collapsed-caret inline formatting state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PendingInlineFormat {
    formats: PendingInlineFormatSet,
    phase: PendingInlineFormatPhase,
}

impl PendingInlineFormat {
    /// Arms one initial format at an exact caret.
    #[must_use]
    pub const fn new(kind: PendingInlineFormatKind, caret: Utf8Offset) -> Self {
        Self {
            formats: PendingInlineFormatSet(kind.bit()),
            phase: PendingInlineFormatPhase::Armed { caret },
        }
    }

    /// Enabled format set.
    #[must_use]
    pub const fn formats(self) -> PendingInlineFormatSet {
        self.formats
    }

    /// Current pending lifecycle phase.
    #[must_use]
    pub const fn phase(self) -> PendingInlineFormatPhase {
        self.phase
    }

    /// Toggles a format at a collapsed caret.
    ///
    /// Moving to another caret starts a fresh armed state. Returning `None`
    /// means the final enabled format was toggled off.
    pub fn toggled(
        mut self,
        kind: PendingInlineFormatKind,
        caret: Utf8Offset,
    ) -> Result<Option<Self>, PendingInlineFormatConflict> {
        if matches!(self.phase, PendingInlineFormatPhase::Active { .. }) {
            return Err(PendingInlineFormatConflict::ActiveRangeRetoggle { requested: kind });
        }
        let owns_caret = match self.phase {
            PendingInlineFormatPhase::Armed { caret: armed } => armed == caret,
            PendingInlineFormatPhase::Active { .. } => false,
        };
        if !owns_caret {
            return Ok(Some(Self::new(kind, caret)));
        }
        let has_inline_code = self.formats.contains(PendingInlineFormatKind::InlineCode);
        let requests_inline_code = kind == PendingInlineFormatKind::InlineCode;
        if has_inline_code != requests_inline_code && (has_inline_code || !self.formats.is_empty())
        {
            return Err(PendingInlineFormatConflict::IncompatibleInlineCode { requested: kind });
        }
        self.formats.toggle(kind);
        Ok((!self.formats.is_empty()).then_some(self))
    }

    /// Promotes armed state after the first single committed formatting
    /// transaction starts at the exact armed caret and installs marker-free
    /// content at or after that insertion point.
    #[must_use]
    pub fn activated(
        self,
        source_insert_start: Utf8Offset,
        content_span: SourceSpan,
    ) -> Option<Self> {
        let PendingInlineFormatPhase::Armed { caret } = self.phase else {
            return None;
        };
        if source_insert_start != caret || content_span.start() < source_insert_start {
            return None;
        }
        Some(Self {
            formats: self.formats,
            phase: PendingInlineFormatPhase::Active { content_span },
        })
    }

    /// Extends active content after an ordinary replacement wholly inside its
    /// marker-free source range. Edits outside the range invalidate the state.
    #[must_use]
    pub fn after_committed_edit(
        self,
        edited_before: SourceSpan,
        replacement_len_bytes: usize,
    ) -> Option<Self> {
        let PendingInlineFormatPhase::Active { content_span } = self.phase else {
            return Some(self);
        };
        if !content_span.contains_inclusive_end(edited_before.start())
            || !content_span.contains_inclusive_end(edited_before.end())
        {
            return None;
        }
        let retained = content_span
            .len_bytes()
            .checked_sub(edited_before.len_bytes())?;
        let new_len = retained.checked_add(replacement_len_bytes)?;
        let end = content_span.start().get().checked_add(new_len)?;
        let content_span = SourceSpan::try_new(content_span.start(), Utf8Offset::new(end)).ok()?;
        Some(Self {
            formats: self.formats,
            phase: PendingInlineFormatPhase::Active { content_span },
        })
    }

    /// Keeps state only while a collapsed caret remains at its armed position
    /// or within its active marker-free range.
    #[must_use]
    pub fn retained_for_selection(self, selection: Selection) -> Option<Self> {
        if !selection.is_collapsed() {
            return None;
        }
        let caret = selection.head.offset;
        let retained = match self.phase {
            PendingInlineFormatPhase::Armed { caret: armed } => caret == armed,
            PendingInlineFormatPhase::Active { content_span } => {
                content_span.contains_inclusive_end(caret)
            }
        };
        retained.then_some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use umark_document::{AnchorBias, TextAnchor};

    fn span(start: usize, end: usize) -> SourceSpan {
        match SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
            Ok(value) => value,
            Err(error) => panic!("test span: {error}"),
        }
    }

    #[test]
    fn formats_toggle_without_creating_empty_markers() {
        let pending = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(4));
        let pending = match pending.toggled(PendingInlineFormatKind::Italic, Utf8Offset::new(4)) {
            Ok(Some(value)) => value,
            other => panic!("italic must compose with bold: {other:?}"),
        };
        assert!(pending.formats().contains(PendingInlineFormatKind::Bold));
        assert!(pending.formats().contains(PendingInlineFormatKind::Italic));
        let pending = match pending.toggled(PendingInlineFormatKind::Bold, Utf8Offset::new(4)) {
            Ok(Some(value)) => value,
            other => panic!("italic must remain armed: {other:?}"),
        };
        assert!(!pending.formats().contains(PendingInlineFormatKind::Bold));
        assert_eq!(
            pending.toggled(PendingInlineFormatKind::Italic, Utf8Offset::new(4)),
            Ok(None)
        );
    }

    #[test]
    fn inline_code_is_mutually_exclusive_with_markdown_styles() {
        let bold = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0));
        assert!(
            bold.toggled(PendingInlineFormatKind::InlineCode, Utf8Offset::new(0))
                .is_err()
        );
        let code =
            PendingInlineFormat::new(PendingInlineFormatKind::InlineCode, Utf8Offset::new(0));
        assert!(
            code.toggled(PendingInlineFormatKind::Italic, Utf8Offset::new(0))
                .is_err()
        );
    }

    #[test]
    fn active_marker_geometry_cannot_be_changed_by_state_only() {
        let armed = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(2));
        let active = match armed.activated(Utf8Offset::new(2), span(4, 7)) {
            Some(value) => value,
            None => panic!("test pending format must activate"),
        };
        assert!(matches!(
            active.toggled(PendingInlineFormatKind::Italic, Utf8Offset::new(7)),
            Err(PendingInlineFormatConflict::ActiveRangeRetoggle {
                requested: PendingInlineFormatKind::Italic
            })
        ));
        assert!(matches!(
            active.toggled(PendingInlineFormatKind::Bold, Utf8Offset::new(7)),
            Err(PendingInlineFormatConflict::ActiveRangeRetoggle {
                requested: PendingInlineFormatKind::Bold
            })
        ));
    }

    #[test]
    fn active_range_expands_and_caret_departure_clears() {
        let armed = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(2));
        assert_eq!(
            armed.retained_for_selection(Selection::collapsed_at(
                Utf8Offset::new(2),
                AnchorBias::After,
            )),
            Some(armed)
        );
        assert_eq!(
            armed.retained_for_selection(Selection::collapsed_at(
                Utf8Offset::new(3),
                AnchorBias::After,
            )),
            None
        );
        let active = match armed.activated(Utf8Offset::new(2), span(4, 7)) {
            Some(value) => value,
            None => panic!("exact armed content must activate"),
        };
        let active = match active.after_committed_edit(span(7, 7), 4) {
            Some(value) => value,
            None => panic!("in-range insertion must extend"),
        };
        assert_eq!(
            active.phase(),
            PendingInlineFormatPhase::Active {
                content_span: span(4, 11)
            }
        );
        let inside = Selection::collapsed(TextAnchor::after(Utf8Offset::new(7)));
        assert_eq!(active.retained_for_selection(inside), Some(active));
        let outside = Selection::collapsed_at(Utf8Offset::new(12), AnchorBias::After);
        assert_eq!(active.retained_for_selection(outside), None);
        let range = Selection::new(
            TextAnchor::before(Utf8Offset::new(5)),
            TextAnchor::after(Utf8Offset::new(7)),
        );
        assert_eq!(active.retained_for_selection(range), None);
    }

    #[test]
    fn activation_proves_the_original_insertion_caret() {
        let armed = PendingInlineFormat::new(PendingInlineFormatKind::Italic, Utf8Offset::new(3));
        assert_eq!(armed.activated(Utf8Offset::new(2), span(3, 4)), None);
        assert_eq!(armed.activated(Utf8Offset::new(3), span(2, 4)), None);
        assert!(armed.activated(Utf8Offset::new(3), span(4, 5)).is_some());
    }
}
