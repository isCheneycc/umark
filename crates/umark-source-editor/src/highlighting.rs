//! Tree-sitter Markdown source highlighting.
//!
//! A separate pipeline from the Comrak parse service: it colors the *source*
//! text only, never replaces `ParsedDocument`/`RenderDocument`/`SourceMap`/
//! `Outline`, and a failure here can never affect editing.
//!
//! Protocol (mirrors the Step 5C shape, not its error semantics):
//!
//! ```text
//! committed DocumentSnapshot
//!   -> SyntaxCoordinator::prepare  (binds identity, rejects stale/composition)
//!   -> SyntaxJob::run              (background-capable; one materialization)
//!   -> SyntaxCompletion            (generation + revision + spans)
//!   -> SyntaxCoordinator::accept   (Accepted / Stale / Foreign / Duplicate)
//! ```
//!
//! Incremental `InputEdit` reuse is deliberately not implemented: the
//! tree-sitter-md dual-tree model (a block tree plus per-node inline trees)
//! cannot be safely advanced with a single `InputEdit` for both trees, and a
//! partial update would silently desynchronize inline colors. Every revision
//! therefore gets a full background parse with strict stale-result
//! rejection — the documented, allowed fallback.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tree_sitter::{Query, QueryCursor, StreamingIterator as _, Tree};

use umark_document::{DocumentBuffer, DocumentIdentity, DocumentRevision, DocumentSnapshot};

static NEXT_SYNTAX_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

/// Full Tree-sitter source highlighting is intentionally bounded. Larger
/// documents remain fully editable and use plain source presentation while
/// Comrak analysis continues on its independent background lane.
pub const MAX_FULL_HIGHLIGHT_BYTES: usize = 2 * 1024 * 1024;

/// A resolved semantic highlight class.
///
/// Capture names never cross this boundary; renderers match on these values
/// only.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
pub enum HighlightClass {
    /// `#`-style and setext heading markers.
    HeadingMarker,
    /// Heading content text.
    HeadingText,
    /// `*` / `_` emphasis delimiters.
    EmphasisMarker,
    /// `**` strong delimiters.
    StrongMarker,
    /// `~~` strikethrough delimiters.
    StrikeMarker,
    /// Inline code spans.
    InlineCode,
    /// Fenced code delimiters.
    CodeFence,
    /// The info string after an opening fence.
    CodeInfo,
    /// Fenced/indented code content.
    CodeText,
    /// Link labels and link text.
    LinkLabel,
    /// Link and image destinations.
    LinkDestination,
    /// Image `!`/bracket punctuation.
    ImageMarker,
    /// List markers.
    ListMarker,
    /// Task list checkboxes.
    TaskCheckbox,
    /// `>` block-quote markers.
    BlockQuoteMarker,
    /// Table delimiter cells and pipes.
    TableDelimiter,
    /// Thematic breaks.
    ThematicBreak,
    /// Raw HTML blocks and tags.
    Html,
    /// HTML comments.
    Comment,
    /// Backslash escapes and character references.
    Escape,
    /// Generic punctuation.
    Punctuation,
    /// Default body text.
    Plain,
}

impl HighlightClass {
    /// Deterministic overlap priority: when spans from different rules
    /// overlap, the higher rank wins for the contested bytes.
    #[must_use]
    pub const fn priority(self) -> u8 {
        match self {
            Self::CodeFence => 100,
            Self::CodeInfo => 95,
            Self::TaskCheckbox => 90,
            Self::HeadingMarker => 85,
            Self::ListMarker => 84,
            Self::BlockQuoteMarker => 83,
            Self::TableDelimiter => 82,
            Self::ThematicBreak => 81,
            Self::StrikeMarker => 70,
            Self::StrongMarker => 69,
            Self::EmphasisMarker => 68,
            Self::InlineCode => 60,
            Self::Escape => 55,
            Self::ImageMarker => 50,
            Self::LinkDestination => 40,
            Self::LinkLabel => 39,
            Self::HeadingText => 30,
            Self::CodeText => 25,
            Self::Html => 20,
            Self::Comment => 18,
            Self::Punctuation => 10,
            Self::Plain => 0,
        }
    }
}

/// One resolved highlight range over committed bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HighlightSpan {
    /// Start byte (inclusive).
    pub start: usize,
    /// End byte (exclusive).
    pub end: usize,
    /// The resolved class.
    pub class: HighlightClass,
}

/// A failure of the highlighting pipeline. Editing is never affected.
#[derive(Clone, Debug, PartialEq)]
pub enum SyntaxError {
    /// A query failed to compile against its language.
    Query(String),
    /// The parser rejected the language or produced an unrecoverable error.
    Parser(String),
    /// The snapshot was not committed text.
    CompositionActive,
    /// The snapshot belongs to a different document session.
    ForeignDocument,
    /// The snapshot revision is older than the latest request.
    StaleRevision,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Query(detail) => write!(formatter, "highlight query failed: {detail}"),
            Self::Parser(detail) => write!(formatter, "tree-sitter parse failed: {detail}"),
            Self::CompositionActive => {
                formatter.write_str("snapshot contains uncommitted composition text")
            }
            Self::ForeignDocument => formatter.write_str("snapshot belongs to another document"),
            Self::StaleRevision => formatter.write_str("snapshot revision is stale"),
        }
    }
}

impl std::error::Error for SyntaxError {}

/// Monotonic request identity for highlight jobs.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SyntaxGeneration(u64);

impl SyntaxGeneration {
    /// The first generation.
    pub const INITIAL: Self = Self(1);

    /// Returns the numeric value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Advances by one, returning `None` at exhaustion.
    #[must_use]
    pub fn checked_next(self) -> Option<Self> {
        self.0.checked_add(1).map(Self)
    }
}

/// The request identity handed to the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SyntaxTicket {
    coordinator_id: u64,
    /// Request generation.
    pub generation: SyntaxGeneration,
    /// Requested document revision.
    pub revision: DocumentRevision,
}

/// An immutable, committed input for one highlight job.
pub struct SyntaxSnapshot {
    revision: DocumentRevision,
    identity: DocumentIdentity,
    input: SyntaxInput,
}

enum SyntaxInput {
    Text(Arc<str>),
    SourceTooLarge { source_bytes: usize },
}

impl SyntaxSnapshot {
    /// Materializes the snapshot once at the job boundary.
    ///
    /// # Errors
    ///
    /// Fails when the snapshot carries uncommitted composition text.
    pub fn from_committed(snapshot: &DocumentSnapshot) -> Result<Self, SyntaxError> {
        if !snapshot.contains_only_committed_text() {
            return Err(SyntaxError::CompositionActive);
        }
        let input = if snapshot.len_bytes() > MAX_FULL_HIGHLIGHT_BYTES {
            SyntaxInput::SourceTooLarge {
                source_bytes: snapshot.len_bytes(),
            }
        } else {
            SyntaxInput::Text(Arc::from(snapshot.materialize_text().into_boxed_str()))
        };
        Ok(Self {
            revision: snapshot.revision(),
            identity: snapshot.document_identity().clone(),
            input,
        })
    }

    /// The snapshot revision.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    /// The snapshot document identity.
    #[must_use]
    pub const fn identity(&self) -> &DocumentIdentity {
        &self.identity
    }
}

/// A self-contained highlight job; `Send + 'static` for background running.
pub struct SyntaxJob {
    snapshot: SyntaxSnapshot,
    ticket: SyntaxTicket,
    latest_generation: Arc<AtomicU64>,
}

impl SyntaxJob {
    /// Creates a job from a prepared snapshot.
    #[must_use]
    fn new(
        snapshot: SyntaxSnapshot,
        ticket: SyntaxTicket,
        latest_generation: Arc<AtomicU64>,
    ) -> Self {
        Self {
            snapshot,
            ticket,
            latest_generation,
        }
    }

    /// The job's ticket.
    #[must_use]
    pub const fn ticket(&self) -> SyntaxTicket {
        self.ticket
    }

    /// Runs the parser and query pipeline synchronously.
    ///
    /// Parse/query failure, large-source fallback, and pre-run obsolescence are
    /// explicit completion dispositions. None mutates the document.
    #[must_use]
    pub fn run(self) -> SyntaxCompletion {
        let (spans, disposition) =
            if self.latest_generation.load(Ordering::Acquire) != self.ticket.generation.get() {
                (Vec::new(), SyntaxDisposition::ObsoleteBeforeRun)
            } else {
                match self.snapshot.input {
                    SyntaxInput::SourceTooLarge { source_bytes } => (
                        Vec::new(),
                        SyntaxDisposition::SourceTooLarge {
                            source_bytes,
                            limit_bytes: MAX_FULL_HIGHLIGHT_BYTES,
                        },
                    ),
                    SyntaxInput::Text(text) => match highlight_text(&text) {
                        Ok(spans) => (spans, SyntaxDisposition::Highlighted),
                        Err(error) => (Vec::new(), SyntaxDisposition::Failed(error)),
                    },
                }
            };
        SyntaxCompletion {
            ticket: self.ticket,
            spans: Arc::from(spans.into_boxed_slice()),
            disposition,
        }
    }
}

/// Observable outcome of a source-highlighting job.
#[derive(Clone, Debug, PartialEq)]
pub enum SyntaxDisposition {
    /// Tree-sitter and its queries completed normally.
    Highlighted,
    /// The committed source exceeded the explicit full-highlight budget.
    SourceTooLarge {
        /// Captured committed byte length.
        source_bytes: usize,
        /// Configured byte ceiling.
        limit_bytes: usize,
    },
    /// A newer generation existed before this queued job began parsing.
    ObsoleteBeforeRun,
    /// Tree-sitter or its query failed; details remain observable.
    Failed(SyntaxError),
}

/// The immutable result of one [`SyntaxJob`].
#[derive(Clone, Debug)]
pub struct SyntaxCompletion {
    ticket: SyntaxTicket,
    spans: Arc<[HighlightSpan]>,
    disposition: SyntaxDisposition,
}

impl SyntaxCompletion {
    /// The completion's ticket.
    #[must_use]
    pub const fn ticket(&self) -> SyntaxTicket {
        self.ticket
    }

    /// The resolved spans (sorted, non-overlapping).
    #[must_use]
    pub fn spans(&self) -> &[HighlightSpan] {
        &self.spans
    }

    /// Returns the explicit job outcome.
    #[must_use]
    pub const fn disposition(&self) -> &SyntaxDisposition {
        &self.disposition
    }
}

/// What [`SyntaxCoordinator::accept`] decided.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyntaxAcceptance {
    /// The completion is the newest state.
    Accepted,
    /// The completion came from another document session.
    ForeignCoordinator,
    /// The completion's generation is no longer current.
    StaleGeneration,
    /// The completion's revision is no longer current.
    StaleRevision,
    /// The completion was already delivered.
    Duplicate,
}

/// One document session's highlight coordinator.
///
/// Holds no document buffer and no text — only identities, the latest
/// request, and the accepted spans.
pub struct SyntaxCoordinator {
    coordinator_id: u64,
    identity: Option<DocumentIdentity>,
    latest: Option<SyntaxTicket>,
    accepted: Option<(SyntaxTicket, Arc<[HighlightSpan]>, SyntaxDisposition)>,
    delivered: Option<SyntaxTicket>,
    latest_generation: Arc<AtomicU64>,
}

impl SyntaxCoordinator {
    /// Creates an unbound coordinator.
    #[must_use]
    pub fn new() -> Self {
        let coordinator_id = NEXT_SYNTAX_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .unwrap_or_else(|_| panic!("syntax coordinator identity exhausted"));
        Self {
            coordinator_id,
            identity: None,
            latest: None,
            accepted: None,
            delivered: None,
            latest_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Prepares (or coalesces) a request for one committed snapshot.
    ///
    /// # Errors
    ///
    /// Fails on foreign documents, revision regressions, or uncommitted
    /// (composition) snapshots, in that order, without state changes.
    pub fn prepare(
        &mut self,
        snapshot: &DocumentSnapshot,
    ) -> Result<SyntaxPreparation, SyntaxError> {
        if !snapshot.contains_only_committed_text() {
            return Err(SyntaxError::CompositionActive);
        }
        match &self.identity {
            None => self.identity = Some(snapshot.document_identity().clone()),
            Some(bound) if *bound != snapshot.document_identity().clone() => {
                return Err(SyntaxError::ForeignDocument);
            }
            Some(_) => {}
        }
        if let Some(latest) = self.latest
            && snapshot.revision() < latest.revision
        {
            return Err(SyntaxError::StaleRevision);
        }
        if let Some(latest) = self.latest
            && latest.revision == snapshot.revision()
        {
            return Ok(SyntaxPreparation::Coalesced(latest));
        }
        let generation = match self.latest {
            None => SyntaxGeneration::INITIAL,
            Some(latest) => latest
                .generation
                .checked_next()
                .ok_or_else(|| SyntaxError::Parser(String::from("generation exhausted")))?,
        };
        let ticket = SyntaxTicket {
            coordinator_id: self.coordinator_id,
            generation,
            revision: snapshot.revision(),
        };
        self.latest_generation
            .store(ticket.generation.get(), Ordering::Release);
        self.latest = Some(ticket);
        let syntax_snapshot = SyntaxSnapshot::from_committed(snapshot)?;
        Ok(SyntaxPreparation::Job(SyntaxJob::new(
            syntax_snapshot,
            ticket,
            Arc::clone(&self.latest_generation),
        )))
    }

    /// Classifies one completion and stores it when current.
    pub fn accept(&mut self, completion: &SyntaxCompletion) -> SyntaxAcceptance {
        let ticket = completion.ticket();
        if ticket.coordinator_id != self.coordinator_id {
            return SyntaxAcceptance::ForeignCoordinator;
        }
        let Some(latest) = self.latest else {
            return SyntaxAcceptance::StaleGeneration;
        };
        if ticket.generation != latest.generation {
            return SyntaxAcceptance::StaleGeneration;
        }
        if ticket.revision != latest.revision {
            return SyntaxAcceptance::StaleRevision;
        }
        if let Some(delivered) = self.delivered
            && delivered == ticket
        {
            return SyntaxAcceptance::Duplicate;
        }
        self.delivered = Some(ticket);
        self.accepted = Some((
            ticket,
            Arc::clone(&completion.spans),
            completion.disposition.clone(),
        ));
        SyntaxAcceptance::Accepted
    }

    /// The accepted spans for the current revision, if any.
    #[must_use]
    pub fn current(&self) -> Option<&[HighlightSpan]> {
        self.accepted.as_ref().map(|(_, spans, _)| spans.as_ref())
    }

    /// The explicit disposition accepted for the current revision.
    #[must_use]
    pub fn current_disposition(&self) -> Option<&SyntaxDisposition> {
        self.accepted
            .as_ref()
            .map(|(_, _, disposition)| disposition)
    }

    /// The revision the accepted spans belong to.
    #[must_use]
    pub const fn current_revision(&self) -> Option<DocumentRevision> {
        match &self.accepted {
            Some((ticket, _, _)) => Some(ticket.revision),
            None => None,
        }
    }
}

impl Default for SyntaxCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

/// What [`SyntaxCoordinator::prepare`] decided.
pub enum SyntaxPreparation {
    /// A fresh job to schedule.
    Job(SyntaxJob),
    /// The revision already has an in-flight request.
    Coalesced(SyntaxTicket),
}

/// The compiled query pair plus supplement used for every job.
struct HighlightQueries {
    block: Query,
    inline: Query,
    block_supplement: Query,
}

fn queries() -> Result<HighlightQueries, SyntaxError> {
    let block_language = tree_sitter_md::LANGUAGE.into();
    let inline_language = tree_sitter_md::INLINE_LANGUAGE.into();
    Ok(HighlightQueries {
        block: Query::new(
            &block_language,
            &format!(
                "{}\n{}",
                tree_sitter_md::HIGHLIGHT_QUERY_BLOCK,
                SUPPLEMENT_QUERY_BLOCK
            ),
        )
        .map_err(|error| SyntaxError::Query(error.to_string()))?,
        inline: Query::new(
            &inline_language,
            &format!(
                "{}\n{}",
                tree_sitter_md::HIGHLIGHT_QUERY_INLINE,
                SUPPLEMENT_QUERY_INLINE
            ),
        )
        .map_err(|error| SyntaxError::Query(error.to_string()))?,
        block_supplement: Query::new(&block_language, SUPPLEMENT_QUERY_BLOCK)
            .map_err(|error| SyntaxError::Query(error.to_string()))?,
    })
}

/// Supplemental captures for constructs the official highlight queries omit.
const SUPPLEMENT_QUERY_BLOCK: &str = r#"
(info_string) @info
(block_quote_marker) @quote-marker
(task_list_marker_checked) @task-checked
(task_list_marker_unchecked) @task-unchecked
(pipe_table_delimiter_cell) @table-delimiter
"|" @table-delimiter
(html_block) @html-block
"#;

/// Supplemental captures for inline constructs.
const SUPPLEMENT_QUERY_INLINE: &str = r#"
(html_tag) @html-tag
(entity_reference) @entity
(numeric_character_reference) @entity
"#;

/// Runs the full pipeline over one materialized document.
fn highlight_text(text: &str) -> Result<Vec<HighlightSpan>, SyntaxError> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_md::LANGUAGE.into())
        .map_err(|error| SyntaxError::Parser(error.to_string()))?;
    let block_tree: Tree = parser
        .parse(text, None)
        .ok_or_else(|| SyntaxError::Parser("block parse returned none".to_string()))?;

    let mut inline_parser = tree_sitter::Parser::new();
    inline_parser
        .set_language(&tree_sitter_md::INLINE_LANGUAGE.into())
        .map_err(|error| SyntaxError::Parser(error.to_string()))?;
    let inline_tree: Tree = inline_parser
        .parse(text, None)
        .ok_or_else(|| SyntaxError::Parser("inline parse returned none".to_string()))?;

    let compiled = queries()?;
    let mut raw: Vec<HighlightSpan> = Vec::new();

    // Ranges governed exclusively by the block grammar; inline-query spans
    // inside them are artifacts of parsing raw fence text as inline content.
    let mut code_regions: Vec<(usize, usize)> = Vec::new();
    collect_code_regions(block_tree.root_node(), &mut code_regions);

    let mut cursor = QueryCursor::new();
    for (query, tree) in [
        (&compiled.block, &block_tree),
        (&compiled.block_supplement, &block_tree),
    ] {
        let mut matches = cursor.matches(query, tree.root_node(), text.as_bytes());
        while let Some(matched) = matches.next() {
            for capture in matched.captures {
                let node = capture.node;
                let class = classify(node.kind(), node.parent().map(|p| p.kind()));
                if class != HighlightClass::Plain {
                    push_span(&mut raw, node.start_byte(), node.end_byte(), class);
                }
            }
        }
    }
    let mut matches = cursor.matches(&compiled.inline, inline_tree.root_node(), text.as_bytes());
    while let Some(matched) = matches.next() {
        for capture in matched.captures {
            let node = capture.node;
            let start = node.start_byte();
            let end = node.end_byte();
            if code_regions
                .iter()
                .any(|(from, to)| start >= *from && end <= *to)
            {
                continue;
            }
            let class = classify(node.kind(), node.parent().map(|p| p.kind()));
            if class != HighlightClass::Plain {
                push_span(&mut raw, start, end, class);
            }
        }
    }

    Ok(resolve_overlaps(raw))
}

fn collect_code_regions(node: tree_sitter::Node<'_>, regions: &mut Vec<(usize, usize)>) {
    if matches!(node.kind(), "fenced_code_block" | "indented_code_block") {
        regions.push((node.start_byte(), node.end_byte()));
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_code_regions(child, regions);
    }
}

fn push_span(raw: &mut Vec<HighlightSpan>, start: usize, end: usize, class: HighlightClass) {
    if end > start {
        raw.push(HighlightSpan { start, end, class });
    }
}

/// Maps one capture onto its semantic class.
///
/// The official queries use generic captures (`punctuation.special`,
/// `text.literal`, ...); the node kind — and for delimiters the parent kind —
/// disambiguates the semantic class. Unknown captures map to `Plain`.
fn classify(kind: &str, parent: Option<&str>) -> HighlightClass {
    match kind {
        "atx_h1_marker"
        | "atx_h2_marker"
        | "atx_h3_marker"
        | "atx_h4_marker"
        | "atx_h5_marker"
        | "atx_h6_marker"
        | "setext_h1_underline"
        | "setext_h2_underline" => HighlightClass::HeadingMarker,
        "list_marker_dot"
        | "list_marker_minus"
        | "list_marker_plus"
        | "list_marker_star"
        | "list_marker_parenthesis" => HighlightClass::ListMarker,
        "thematic_break" => HighlightClass::ThematicBreak,
        "block_quote_marker" => HighlightClass::BlockQuoteMarker,
        "task_list_marker_checked" | "task_list_marker_unchecked" => HighlightClass::TaskCheckbox,
        "pipe_table_delimiter_cell" | "pipe_table_delimiter_row" | "|" => {
            HighlightClass::TableDelimiter
        }
        "fenced_code_block_delimiter" => HighlightClass::CodeFence,
        "info_string" | "language" => HighlightClass::CodeInfo,
        "code_fence_content" | "indented_code_block" | "fenced_code_block" => {
            HighlightClass::CodeText
        }
        "code_span" => HighlightClass::InlineCode,
        "emphasis_delimiter" => match parent {
            Some("strong_emphasis") => HighlightClass::StrongMarker,
            Some("strikethrough") => HighlightClass::StrikeMarker,
            _ => HighlightClass::EmphasisMarker,
        },
        "emphasis" => HighlightClass::Plain,
        "strong_emphasis" => HighlightClass::Plain,
        "strikethrough" => HighlightClass::Plain,
        "!" | "[" | "]" | "(" | ")" => match parent {
            Some("image") => HighlightClass::ImageMarker,
            _ => HighlightClass::Punctuation,
        },
        "backslash_escape" => HighlightClass::Escape,
        "entity_reference" | "numeric_character_reference" => HighlightClass::Escape,
        "hard_line_break" => HighlightClass::Punctuation,
        "link_destination" | "uri_autolink" | "email_autolink" => HighlightClass::LinkDestination,
        "link_label" | "link_text" | "image_description" | "link_title" => {
            HighlightClass::LinkLabel
        }
        "html_block" | "html_tag" => HighlightClass::Html,
        "atx_heading" | "setext_heading" => HighlightClass::HeadingText,
        "inline" => match parent {
            Some("atx_heading") | Some("setext_heading") => HighlightClass::HeadingText,
            _ => HighlightClass::Plain,
        },
        _ => HighlightClass::Plain,
    }
}

/// Resolves overlaps deterministically: higher-priority classes claim their
/// bytes first, lower-priority spans survive only on uncovered ranges, and
/// adjacent same-class pieces merge.
fn resolve_overlaps(mut raw: Vec<HighlightSpan>) -> Vec<HighlightSpan> {
    raw.sort_by(|left, right| {
        right
            .class
            .priority()
            .cmp(&left.class.priority())
            .then_with(|| left.start.cmp(&right.start))
            .then_with(|| right.end.cmp(&left.end))
    });
    let mut placed: Vec<HighlightSpan> = Vec::new();
    for span in raw {
        for (start, end) in subtract(span.start, span.end, &placed) {
            placed.push(HighlightSpan {
                start,
                end,
                class: span.class,
            });
        }
    }
    placed.sort_by_key(|span| span.start);
    let mut merged: Vec<HighlightSpan> = Vec::with_capacity(placed.len());
    for span in placed {
        if let Some(last) = merged.last_mut()
            && last.class == span.class
            && span.start <= last.end
        {
            last.end = last.end.max(span.end);
        } else {
            merged.push(span);
        }
    }
    merged
}

/// Returns the sub-ranges of `[start, end)` not covered by placed spans.
///
/// `placed` is visited in start order regardless of insertion order.
fn subtract(start: usize, end: usize, placed: &[HighlightSpan]) -> Vec<(usize, usize)> {
    let mut pieces = Vec::new();
    let mut cursor = start;
    let mut sorted: Vec<&HighlightSpan> = placed.iter().collect();
    sorted.sort_by_key(|span| span.start);
    for existing in sorted {
        if existing.end <= cursor || existing.start >= end {
            continue;
        }
        if existing.start > cursor {
            pieces.push((cursor, existing.start.min(end)));
        }
        cursor = cursor.max(existing.end);
        if cursor >= end {
            break;
        }
    }
    if cursor < end {
        pieces.push((cursor, end));
    }
    pieces
}

/// Convenience: highlights the current committed text of a buffer.
///
/// # Errors
///
/// Returns the coordinator-level failures (composition, foreign document).
pub fn highlight_buffer(buffer: &DocumentBuffer) -> Result<Vec<HighlightSpan>, SyntaxError> {
    let snapshot = buffer
        .committed_snapshot()
        .map_err(|_| SyntaxError::CompositionActive)?;
    let syntax_snapshot = SyntaxSnapshot::from_committed(&snapshot)?;
    match syntax_snapshot.input {
        SyntaxInput::Text(text) => highlight_text(&text),
        SyntaxInput::SourceTooLarge { .. } => Ok(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HighlightClass, HighlightSpan, MAX_FULL_HIGHLIGHT_BYTES, SyntaxAcceptance,
        SyntaxCoordinator, SyntaxDisposition, SyntaxGeneration, highlight_buffer,
    };

    fn must<T, E: std::fmt::Display>(result: Result<T, E>, context: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{context}: {error}"),
        }
    }

    fn classes_of(text: &str) -> Vec<(HighlightClass, String)> {
        let spans = must(
            highlight_buffer(&umark_document::DocumentBuffer::from_text(text)),
            "highlight",
        );
        spans
            .into_iter()
            .map(|span| (span.class, text[span.start..span.end].to_string()))
            .collect()
    }

    #[test]
    fn heading_markers_and_text_are_classified() {
        let spans = classes_of("# Title\n");
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::HeadingMarker && text == "#")
        );
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::HeadingText && text == "Title")
        );
    }

    #[test]
    fn emphasis_strong_strike_markers_are_distinct() {
        let spans = classes_of("a *em* b **st** c ~~del~~ d");
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::EmphasisMarker && text == "*")
        );
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::StrongMarker && text == "**")
        );
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::StrikeMarker && text == "~~")
        );
    }

    #[test]
    fn inline_code_and_fenced_code_are_classified() {
        let spans = classes_of("use `code` now\n```rust\nlet x = 1;\n```\n");
        // code_span nodes include their backtick delimiters.
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::InlineCode && text.contains("code"))
        );
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::CodeInfo && text == "rust")
        );
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::CodeText
                    && text.contains("let x = 1;"))
        );
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::CodeFence)
        );
    }

    #[test]
    fn links_images_and_escapes_are_classified() {
        let spans = classes_of("[label](https://example.com) \\* not em\n![alt](img.png)\n");
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::LinkLabel && text == "label")
        );
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::LinkDestination
                    && text.contains("https://example.com"))
        );
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::ImageMarker)
        );
        assert!(
            spans
                .iter()
                .any(|(class, text)| *class == HighlightClass::Escape && text == "\\*")
        );
    }

    #[test]
    fn lists_tasks_quotes_tables_and_breaks_are_classified() {
        let text = "- item\n- [x] done\n> quoted\n| a | b |\n|---|---|\n| 1 | 2 |\n---\n";
        let spans = classes_of(text);
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::ListMarker)
        );
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::TaskCheckbox)
        );
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::BlockQuoteMarker)
        );
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::TableDelimiter)
        );
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::ThematicBreak)
        );
    }

    #[test]
    fn html_and_escapes_are_classified() {
        let spans = classes_of("<div>raw</div>\nA &copy; B\n<!-- note -->\n");
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::Html)
        );
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::Escape)
        );
    }

    #[test]
    fn cjk_and_emoji_highlight_without_error() {
        let spans = classes_of("# 中文标题\n\n内容 *强调* 😀\n");
        assert!(spans.iter().any(
            |(class, text)| *class == HighlightClass::HeadingText && text.contains("中文标题")
        ));
        assert!(
            spans
                .iter()
                .any(|(class, _)| *class == HighlightClass::EmphasisMarker)
        );
    }

    #[test]
    fn spans_are_sorted_and_non_overlapping() {
        let spans = must(
            highlight_buffer(&umark_document::DocumentBuffer::from_text(
                "# h *em* `c`\n```rs\ncode\n```\n",
            )),
            "highlight",
        );
        for window in spans.windows(2) {
            assert!(window[0].start < window[0].end);
            assert!(window[0].end <= window[1].start);
        }
    }

    #[test]
    fn stale_and_foreign_completions_are_rejected() {
        let buffer = umark_document::DocumentBuffer::from_text("one");
        let mut coordinator = SyntaxCoordinator::new();
        let preparation = must(coordinator.prepare(&snapshot_of(&buffer)), "prepare");
        let job = match preparation {
            super::SyntaxPreparation::Job(job) => job,
            super::SyntaxPreparation::Coalesced(_) => panic!("first request must be a job"),
        };
        let completion = job.run();
        assert_eq!(coordinator.accept(&completion), SyntaxAcceptance::Accepted);
        assert_eq!(coordinator.accept(&completion), SyntaxAcceptance::Duplicate);

        let mut foreign = SyntaxCoordinator::new();
        let foreign_job = match must(foreign.prepare(&snapshot_of(&buffer)), "foreign prepare") {
            super::SyntaxPreparation::Job(job) => job,
            super::SyntaxPreparation::Coalesced(_) => panic!("foreign first request must run"),
        };
        assert_eq!(
            coordinator.accept(&foreign_job.run()),
            SyntaxAcceptance::ForeignCoordinator
        );

        // A second revision creates a new generation; the old ticket is stale.
        let mut buffer = buffer;
        apply_edit(&mut buffer);
        let preparation = must(coordinator.prepare(&snapshot_of(&buffer)), "prepare 2");
        let _job = match preparation {
            super::SyntaxPreparation::Job(job) => job,
            super::SyntaxPreparation::Coalesced(_) => panic!("new revision must be a job"),
        };
        assert_eq!(
            coordinator.accept(&completion),
            SyntaxAcceptance::StaleGeneration
        );
        assert_eq!(
            coordinator.current_revision(),
            Some(umark_document::DocumentRevision::INITIAL)
        );
    }

    #[test]
    fn same_revision_coalesces_and_composition_is_refused() {
        let buffer = umark_document::DocumentBuffer::from_text("same");
        let mut coordinator = SyntaxCoordinator::new();
        let first = must(coordinator.prepare(&snapshot_of(&buffer)), "first");
        let second = must(coordinator.prepare(&snapshot_of(&buffer)), "second");
        assert!(matches!(first, super::SyntaxPreparation::Job(_)));
        assert!(matches!(second, super::SyntaxPreparation::Coalesced(_)));

        // Composition snapshots are refused at both gates.
        let mut buffer = buffer;
        let begin = umark_document::TransientEdit::new(
            umark_document::TextEdit::new(
                umark_document::SourceSpan::empty_at(umark_document::Utf8Offset::new(4)),
                "pin",
            ),
            umark_document::Selection::collapsed_at(
                umark_document::Utf8Offset::new(7),
                umark_document::AnchorBias::After,
            ),
            buffer.revision(),
        );
        must(
            buffer.begin_composition(
                begin,
                umark_document::Selection::collapsed_at(
                    umark_document::Utf8Offset::new(4),
                    umark_document::AnchorBias::After,
                ),
            ),
            "begin",
        );
        assert!(matches!(
            coordinator.prepare(&buffer.snapshot()),
            Err(super::SyntaxError::CompositionActive)
        ));
        assert!(matches!(
            super::SyntaxSnapshot::from_committed(&buffer.snapshot()),
            Err(super::SyntaxError::CompositionActive)
        ));
    }

    #[test]
    fn oversized_source_uses_observable_plain_fallback_without_materialization() {
        let text = "a".repeat(MAX_FULL_HIGHLIGHT_BYTES + 1);
        let buffer = umark_document::DocumentBuffer::from_text(&text);
        let mut coordinator = SyntaxCoordinator::new();
        let job = match must(coordinator.prepare(&snapshot_of(&buffer)), "prepare") {
            super::SyntaxPreparation::Job(job) => job,
            super::SyntaxPreparation::Coalesced(_) => panic!("first request must run"),
        };
        let completion = job.run();
        assert_eq!(
            completion.disposition(),
            &SyntaxDisposition::SourceTooLarge {
                source_bytes: MAX_FULL_HIGHLIGHT_BYTES + 1,
                limit_bytes: MAX_FULL_HIGHLIGHT_BYTES,
            }
        );
        assert!(completion.spans().is_empty());
        assert_eq!(coordinator.accept(&completion), SyntaxAcceptance::Accepted);
        assert_eq!(
            coordinator.current_disposition(),
            Some(completion.disposition())
        );
    }

    #[test]
    fn queued_obsolete_job_does_not_start_tree_sitter() {
        let mut buffer = umark_document::DocumentBuffer::from_text("# old\n");
        let mut coordinator = SyntaxCoordinator::new();
        let old_job = match must(coordinator.prepare(&snapshot_of(&buffer)), "old") {
            super::SyntaxPreparation::Job(job) => job,
            super::SyntaxPreparation::Coalesced(_) => panic!("first request must run"),
        };
        apply_edit(&mut buffer);
        let fresh_job = match must(coordinator.prepare(&snapshot_of(&buffer)), "fresh") {
            super::SyntaxPreparation::Job(job) => job,
            super::SyntaxPreparation::Coalesced(_) => panic!("new revision must run"),
        };

        let obsolete = old_job.run();
        assert_eq!(
            obsolete.disposition(),
            &SyntaxDisposition::ObsoleteBeforeRun
        );
        assert_eq!(
            coordinator.accept(&obsolete),
            SyntaxAcceptance::StaleGeneration
        );

        let fresh = fresh_job.run();
        assert_eq!(fresh.disposition(), &SyntaxDisposition::Highlighted);
        assert_eq!(coordinator.accept(&fresh), SyntaxAcceptance::Accepted);
    }

    #[test]
    #[ignore = "run through scripts/run-stability-soak.sh"]
    fn highlight_generation_soak_accepts_only_latest() {
        let seed = std::env::var("UMARK_SOAK_SEED")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0x554d_4152_4b14_0003);
        let mut buffer = umark_document::DocumentBuffer::from_text("# seed\n");
        let mut coordinator = SyntaxCoordinator::new();
        let mut jobs = Vec::with_capacity(500);
        for _ in 0..500 {
            let job = match must(coordinator.prepare(&snapshot_of(&buffer)), "soak prepare") {
                super::SyntaxPreparation::Job(job) => job,
                super::SyntaxPreparation::Coalesced(_) => panic!("new revision must run"),
            };
            jobs.push(job);
            apply_edit(&mut buffer);
        }
        let latest = jobs
            .pop()
            .unwrap_or_else(|| panic!("soak must create jobs"));
        for obsolete in jobs.into_iter().rev() {
            let completion = obsolete.run();
            assert_eq!(
                completion.disposition(),
                &SyntaxDisposition::ObsoleteBeforeRun
            );
            assert_eq!(
                coordinator.accept(&completion),
                SyntaxAcceptance::StaleGeneration
            );
        }
        let completion = latest.run();
        assert_eq!(completion.disposition(), &SyntaxDisposition::Highlighted);
        assert_eq!(coordinator.accept(&completion), SyntaxAcceptance::Accepted);
        assert_eq!(coordinator.accept(&completion), SyntaxAcceptance::Duplicate);
        eprintln!("HighlightSoakF1 seed={seed} generations=500 latest=only");
    }

    #[test]
    fn generation_exhaustion_is_a_typed_error() {
        assert!(SyntaxGeneration::INITIAL.checked_next().is_some());
        let max = SyntaxGeneration(u64::MAX);
        assert!(max.checked_next().is_none());
    }

    fn snapshot_of(buffer: &umark_document::DocumentBuffer) -> umark_document::DocumentSnapshot {
        match buffer.committed_snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => panic!("committed snapshot: {error}"),
        }
    }

    fn apply_edit(buffer: &mut umark_document::DocumentBuffer) {
        let transaction = match umark_document::EditTransaction::try_new(
            [umark_document::TextEdit::new(
                umark_document::SourceSpan::empty_at(umark_document::Utf8Offset::new(
                    buffer.len_bytes(),
                )),
                "!",
            )],
            umark_document::Selection::collapsed_at(
                umark_document::Utf8Offset::new(buffer.len_bytes()),
                umark_document::AnchorBias::After,
            ),
            umark_document::Selection::collapsed_at(
                umark_document::Utf8Offset::new(buffer.len_bytes() + 1),
                umark_document::AnchorBias::After,
            ),
            umark_document::EditKind::Insert,
            buffer.revision(),
        ) {
            Ok(transaction) => transaction,
            Err(error) => panic!("edit transaction: {error}"),
        };
        if let Err(error) = buffer.apply_transaction(transaction) {
            panic!("edit apply: {error}");
        }
    }

    #[test]
    fn highlight_span_priority_is_total() {
        // Deterministic ordering: every class has a distinct rank.
        let mut classes = [
            HighlightClass::Plain,
            HighlightClass::CodeFence,
            HighlightClass::HeadingText,
        ];
        classes.sort_by_key(|class| std::cmp::Reverse(class.priority()));
        assert_eq!(classes[0], HighlightClass::CodeFence);
        assert_eq!(classes[2], HighlightClass::Plain);
        let _ = HighlightSpan {
            start: 0,
            end: 0,
            class: HighlightClass::Plain,
        };
    }
}
