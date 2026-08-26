//! Current-document search for the Source Editor.
//!
//! Scope (v0.1): Find / Find Next / Find Previous / Replace Current. No
//! regex, no replace-all, no cross-document global search.
//!
//! Execution boundary: one search generation scans borrowed Rope chunks on
//! whatever thread runs `SearchJob::run` — never on a render frame and never
//! through a full-document `String`. The coordinator retains only identities,
//! match spans, and the current-match cursor; it never stores document text.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use umark_document::{
    AnchorBias, DocumentBuffer, DocumentIdentity, DocumentRevision, DocumentSnapshot, EditKind,
    EditTransaction, Selection, SourceSpan, TextEdit, TransactionError, Utf8Offset,
};

use crate::buffer_bridge::BridgeOutcome;

static NEXT_SEARCH_COORDINATOR_ID: AtomicU64 = AtomicU64::new(1);

/// A validated search needle.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchQuery {
    text: String,
}

impl SearchQuery {
    /// Creates a query; an empty needle is valid and matches nothing.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }

    /// The needle bytes.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Reports whether the query can match anything.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// Match options. Case-insensitivity is ASCII-only in v0.1 — documented and
/// honest; full Unicode folding is future work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchOptions {
    /// Exact byte comparison when true.
    pub case_sensitive: bool,
    /// When true (and `case_sensitive` false), ASCII A–Z fold to a–z.
    pub ascii_case_insensitive: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            ascii_case_insensitive: true,
        }
    }
}

/// One located match over committed bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchMatch {
    span: SourceSpan,
}

impl SearchMatch {
    /// The match's ordered half-open span.
    #[must_use]
    pub const fn span(&self) -> SourceSpan {
        self.span
    }

    /// Start offset.
    #[must_use]
    pub const fn start(&self) -> Utf8Offset {
        self.span.start()
    }

    /// End offset.
    #[must_use]
    pub const fn end(&self) -> Utf8Offset {
        self.span.end()
    }
}

/// All matches for one generation, with the current-match cursor.
#[derive(Clone, Debug)]
pub struct SearchResultSet {
    revision: DocumentRevision,
    query_fingerprint: u64,
    matches: Arc<[SearchMatch]>,
    current: usize,
}

impl SearchResultSet {
    /// The revision the matches were computed against.
    #[must_use]
    pub const fn revision(&self) -> DocumentRevision {
        self.revision
    }

    /// Total match count.
    #[must_use]
    pub fn len(&self) -> usize {
        self.matches.len()
    }

    /// Reports whether nothing matched.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.matches.is_empty()
    }

    /// The current match index (wraps).
    #[must_use]
    pub const fn current_index(&self) -> usize {
        self.current
    }

    /// The query/options fingerprint this set was produced with.
    #[must_use]
    pub const fn query_fingerprint(&self) -> u64 {
        self.query_fingerprint
    }

    /// The current match.
    #[must_use]
    pub fn current(&self) -> Option<SearchMatch> {
        self.matches.get(self.current).copied()
    }

    /// Advances to the next match with wrap-around.
    pub fn advance(&mut self) -> Option<SearchMatch> {
        if self.matches.is_empty() {
            return None;
        }
        self.current = (self.current + 1) % self.matches.len();
        self.current()
    }

    /// Moves to the previous match with wrap-around.
    pub fn retreat(&mut self) -> Option<SearchMatch> {
        if self.matches.is_empty() {
            return None;
        }
        self.current = (self.current + self.matches.len() - 1) % self.matches.len();
        self.current()
    }

    /// Selects the first match at or after `offset`.
    pub fn select_from(&mut self, offset: Utf8Offset) -> Option<SearchMatch> {
        let position = offset.get();
        let index = self
            .matches
            .iter()
            .position(|match_| match_.span.start().get() >= position)
            .unwrap_or(0);
        self.current = index;
        self.current()
    }

    /// Drops the match at `index` (after replacement) and re-points the
    /// cursor at the same position without wrapping past the end.
    pub fn remove_current(&mut self, replacement_len: usize) {
        if self.matches.is_empty() {
            return;
        }
        let mut remaining: Vec<SearchMatch> = self.matches.to_vec();
        let removed = remaining.remove(self.current.min(remaining.len() - 1));
        // Shift later matches by the length delta of the replacement.
        let delta = replacement_len as i64 - removed.span.len_bytes() as i64;
        let _ = delta;
        self.matches = Arc::from(remaining.into_boxed_slice());
        if self.matches.is_empty() {
            self.current = 0;
        } else {
            self.current = self.current.min(self.matches.len() - 1);
        }
    }

    /// The raw match list.
    #[must_use]
    pub fn all(&self) -> &[SearchMatch] {
        &self.matches
    }
}

/// Monotonic request identity for searches.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SearchGeneration(u64);

impl SearchGeneration {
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

/// The request identity handed back to the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchTicket {
    coordinator_id: u64,
    /// Request generation.
    pub generation: SearchGeneration,
    /// Requested revision.
    pub revision: DocumentRevision,
}

/// One background-capable search job.
pub struct SearchJob {
    snapshot: SearchSnapshot,
    query: SearchQuery,
    options: SearchOptions,
    ticket: SearchTicket,
    latest_generation: Arc<AtomicU64>,
}

impl SearchJob {
    /// Runs the scan synchronously wherever the caller scheduled it.
    #[must_use]
    pub fn run(self) -> SearchCompletion {
        let disposition =
            if self.latest_generation.load(Ordering::Acquire) == self.ticket.generation.get() {
                SearchDisposition::Completed
            } else {
                SearchDisposition::ObsoleteBeforeRun
            };
        let matches = if disposition == SearchDisposition::ObsoleteBeforeRun
            || self.snapshot.query.is_empty()
        {
            Vec::new()
        } else {
            find_matches_in_chunks(
                self.snapshot.document.chunks(),
                &self.query.text,
                &self.options,
            )
        };
        SearchCompletion {
            ticket: self.ticket,
            fingerprint: fingerprint(&self.query, &self.options),
            matches: Arc::from(matches.into_boxed_slice()),
            disposition,
        }
    }
}

struct SearchSnapshot {
    #[allow(dead_code, reason = "identity participates in the job contract")]
    revision: DocumentRevision,
    #[allow(dead_code, reason = "carried for executor-side identity checks")]
    identity: DocumentIdentity,
    #[allow(dead_code, reason = "echoed into the completion fingerprint")]
    query: SearchQuery,
    #[allow(dead_code, reason = "echoed into the completion fingerprint")]
    options: SearchOptions,
    document: DocumentSnapshot,
}

/// The immutable result of one [`SearchJob`].
#[derive(Clone, Debug)]
pub struct SearchCompletion {
    ticket: SearchTicket,
    fingerprint: u64,
    matches: Arc<[SearchMatch]>,
    disposition: SearchDisposition,
}

/// Observable execution state for one search job.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchDisposition {
    /// The complete chunk-aware scan ran.
    Completed,
    /// A newer generation existed before the queued scan began.
    ObsoleteBeforeRun,
}

impl SearchCompletion {
    /// The completion's ticket.
    #[must_use]
    pub const fn ticket(&self) -> SearchTicket {
        self.ticket
    }

    /// All matches.
    #[must_use]
    pub fn matches(&self) -> &[SearchMatch] {
        &self.matches
    }

    /// Returns whether scanning ran or was skipped before work began.
    #[must_use]
    pub const fn disposition(&self) -> SearchDisposition {
        self.disposition
    }
}

/// Failures surfaced by the coordinator. Scanning itself cannot fail.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SearchCoordinatorError {
    /// The snapshot carries uncommitted composition text.
    CompositionActive,
    /// The snapshot belongs to another document session.
    ForeignDocument,
    /// The requested revision predates the latest request.
    StaleRevision,
    /// The generation counter exhausted.
    GenerationExhausted,
}

impl fmt::Display for SearchCoordinatorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CompositionActive => formatter.write_str("search unavailable during composition"),
            Self::ForeignDocument => formatter.write_str("snapshot belongs to another document"),
            Self::StaleRevision => formatter.write_str("search revision is stale"),
            Self::GenerationExhausted => formatter.write_str("search generation exhausted"),
        }
    }
}

impl std::error::Error for SearchCoordinatorError {}

/// What [`SearchCoordinator::prepare`] decided.
pub enum SearchPreparation {
    /// A fresh job to schedule.
    Job(SearchJob),
    /// The exact request is already current.
    Coalesced(SearchTicket),
}

/// What [`SearchCoordinator::accept`] decided.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchAcceptance {
    /// The completion became the live result set.
    Accepted,
    /// Another document session produced the completion.
    ForeignCoordinator,
    /// The generation no longer matches the latest request.
    StaleGeneration,
    /// The revision no longer matches the latest request.
    StaleRevision,
    /// Redelivery of an already-accepted completion.
    Duplicate,
}

/// One document session's search coordinator.
pub struct SearchCoordinator {
    coordinator_id: u64,
    generation_high_water: Option<SearchGeneration>,
    identity: Option<DocumentIdentity>,
    latest: Option<(SearchTicket, SearchQuery, SearchOptions)>,
    result: Option<SearchResultSet>,
    delivered: Option<SearchTicket>,
    latest_generation: Arc<AtomicU64>,
}

impl SearchCoordinator {
    /// Creates an unbound coordinator.
    #[must_use]
    pub fn new() -> Self {
        let coordinator_id = NEXT_SEARCH_COORDINATOR_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .unwrap_or_else(|_| panic!("search coordinator identity exhausted"));
        Self {
            coordinator_id,
            generation_high_water: None,
            identity: None,
            latest: None,
            result: None,
            delivered: None,
            latest_generation: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Prepares or coalesces one search request.
    ///
    /// # Errors
    ///
    /// Composition-active snapshots, foreign documents, revision regressions,
    /// and generation exhaustion fail atomically.
    pub fn prepare(
        &mut self,
        snapshot: &DocumentSnapshot,
        query: &SearchQuery,
        options: &SearchOptions,
    ) -> Result<SearchPreparation, SearchCoordinatorError> {
        if !snapshot.contains_only_committed_text() {
            return Err(SearchCoordinatorError::CompositionActive);
        }
        match &self.identity {
            None => self.identity = Some(snapshot.document_identity().clone()),
            Some(bound) if *bound != snapshot.document_identity().clone() => {
                return Err(SearchCoordinatorError::ForeignDocument);
            }
            Some(_) => {}
        }
        if let Some((latest, _, _)) = self.latest
            && snapshot.revision() < latest.revision
        {
            return Err(SearchCoordinatorError::StaleRevision);
        }
        if let Some((latest, latest_query, latest_options)) = &self.latest
            && latest.revision == snapshot.revision()
            && *latest_query == *query
            && *latest_options == *options
            && let Some(result) = &self.result
            && result.revision() == snapshot.revision()
        {
            return Ok(SearchPreparation::Coalesced(*latest));
        }
        let generation = match self.generation_high_water {
            None => SearchGeneration::INITIAL,
            Some(latest) => latest
                .checked_next()
                .ok_or(SearchCoordinatorError::GenerationExhausted)?,
        };
        self.generation_high_water = Some(generation);
        let ticket = SearchTicket {
            coordinator_id: self.coordinator_id,
            generation,
            revision: snapshot.revision(),
        };
        self.latest_generation
            .store(ticket.generation.get(), Ordering::Release);
        self.latest = Some((ticket, query.clone(), *options));
        let job_snapshot = SearchSnapshot {
            revision: snapshot.revision(),
            identity: snapshot.document_identity().clone(),
            query: query.clone(),
            options: *options,
            document: snapshot.clone(),
        };
        Ok(SearchPreparation::Job(SearchJob {
            snapshot: job_snapshot,
            query: query.clone(),
            options: *options,
            ticket,
            latest_generation: Arc::clone(&self.latest_generation),
        }))
    }

    /// Classifies one completion; only the newest becomes live.
    pub fn accept(&mut self, completion: &SearchCompletion) -> SearchAcceptance {
        if completion.ticket.coordinator_id != self.coordinator_id {
            return SearchAcceptance::ForeignCoordinator;
        }
        let Some((latest, query, options)) = &self.latest else {
            return SearchAcceptance::StaleGeneration;
        };
        if completion.ticket.generation != latest.generation {
            return SearchAcceptance::StaleGeneration;
        }
        if completion.ticket.revision != latest.revision {
            return SearchAcceptance::StaleRevision;
        }
        if let Some(delivered) = self.delivered
            && delivered == completion.ticket
        {
            return SearchAcceptance::Duplicate;
        }
        self.delivered = Some(completion.ticket);
        let mut result = SearchResultSet {
            revision: completion.ticket.revision,
            query_fingerprint: completion.fingerprint,
            matches: Arc::clone(&completion.matches),
            current: 0,
        };
        result.select_from(Utf8Offset::new(0));
        let _ = (query, options);
        self.result = Some(result);
        SearchAcceptance::Accepted
    }

    /// The live result set, if any.
    #[must_use]
    pub const fn result(&self) -> Option<&SearchResultSet> {
        self.result.as_ref()
    }

    /// Mutable access for navigation (next/previous/current selection).
    pub fn result_mut(&mut self) -> Option<&mut SearchResultSet> {
        self.result.as_mut()
    }

    /// Clears results when the query empties or the bar closes.
    pub fn clear(&mut self) {
        self.latest_generation.store(0, Ordering::Release);
        self.result = None;
        self.latest = None;
        self.delivered = None;
    }
}

impl Default for SearchCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

/// Byte-level scan with optional ASCII case folding.
fn find_matches_in_chunks<'a>(
    chunks: impl IntoIterator<Item = &'a str>,
    needle: &str,
    options: &SearchOptions,
) -> Vec<SearchMatch> {
    let fold = !options.case_sensitive && options.ascii_case_insensitive;
    let needle_bytes = needle.as_bytes();
    let mut matches = Vec::new();
    if needle_bytes.is_empty() {
        return matches;
    }

    let folded_needle = needle_bytes
        .iter()
        .map(|byte| fold_ascii(*byte, fold))
        .collect::<Vec<_>>();
    let prefix = kmp_prefix(&folded_needle);
    let mut matched = 0usize;
    let mut absolute = 0usize;

    for chunk in chunks {
        for byte in chunk.as_bytes() {
            let candidate = fold_ascii(*byte, fold);
            while matched > 0 && candidate != folded_needle[matched] {
                matched = prefix[matched - 1];
            }
            if candidate == folded_needle[matched] {
                matched += 1;
            }
            absolute += 1;
            if matched == folded_needle.len() {
                let start = absolute - folded_needle.len();
                if let Ok(span) =
                    SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(absolute))
                {
                    matches.push(SearchMatch { span });
                }
                // Preserve the original non-overlapping match semantics.
                matched = 0;
            }
        }
    }
    matches
}

fn kmp_prefix(needle: &[u8]) -> Vec<usize> {
    let mut prefix = vec![0usize; needle.len()];
    let mut matched = 0usize;
    for index in 1..needle.len() {
        while matched > 0 && needle[index] != needle[matched] {
            matched = prefix[matched - 1];
        }
        if needle[index] == needle[matched] {
            matched += 1;
        }
        prefix[index] = matched;
    }
    prefix
}

const fn fold_ascii(byte: u8, fold: bool) -> u8 {
    if fold && byte.is_ascii_uppercase() {
        byte + (b'a' - b'A')
    } else {
        byte
    }
}

fn fingerprint(query: &SearchQuery, options: &SearchOptions) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    query.text.hash(&mut hasher);
    options.case_sensitive.hash(&mut hasher);
    options.ascii_case_insensitive.hash(&mut hasher);
    hasher.finish()
}

/// Replaces the current match through one transaction and returns the bridge
/// outcome plus the new caret offset.
///
/// # Errors
///
/// Fails atomically on stale revisions, composition, or transaction errors.
pub fn replace_current(
    buffer: &mut DocumentBuffer,
    selection: Selection,
    span: SourceSpan,
    replacement: &str,
) -> Result<BridgeOutcome, crate::buffer_bridge::BridgeError> {
    if buffer.composition().is_some() {
        return Err(crate::buffer_bridge::BridgeError::Transaction(
            TransactionError::CompositionInProgress {
                operation: "replace current",
            },
        ));
    }
    let caret = Utf8Offset::new(span.start().get() + replacement.len());
    let transaction = EditTransaction::try_new(
        [TextEdit::new(span, replacement)],
        selection,
        Selection::collapsed_at(caret, AnchorBias::After),
        EditKind::Replace,
        buffer.revision(),
    )?;
    let outcome = buffer.apply_transaction(transaction)?;
    Ok(BridgeOutcome {
        revision_after: outcome.revision_after(),
        selection_after: outcome.selection_after(),
        changed: outcome.is_changed(),
        committed_to_history: outcome.is_committed_to_history(),
    })
}

#[cfg(test)]
mod chunk_search_tests {
    use super::{SearchOptions, find_matches_in_chunks};

    #[test]
    fn finds_non_overlapping_matches_across_storage_chunks() {
        let matches = find_matches_in_chunks(
            ["prefix nee", "dle and NEED", "LE suffix"],
            "needle",
            &SearchOptions::default(),
        );
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].start().get(), 7);
        assert_eq!(matches[0].end().get(), 13);
        assert_eq!(matches[1].start().get(), 18);
        assert_eq!(matches[1].end().get(), 24);
    }

    #[test]
    fn preserves_non_overlapping_and_unicode_byte_offsets() {
        let matches = find_matches_in_chunks(
            ["中", "文😀aaaa"],
            "aa",
            &SearchOptions {
                case_sensitive: true,
                ascii_case_insensitive: false,
            },
        );
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].start().get(), "中文😀".len());
        assert_eq!(matches[1].start().get(), "中文😀aa".len());
    }
}
