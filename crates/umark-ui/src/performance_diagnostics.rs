//! Opt-in, per-window performance diagnostics.
//!
//! This module is present in debug builds or when the explicit
//! `performance-diagnostics` feature is enabled. It owns no global state,
//! document text, image bytes, or background work. Production release builds
//! do not collect these counters by default.

use std::error::Error;
use std::fmt;

use umark_document::DocumentRevision;

/// A point-in-time copy suitable for the debug Performance Lab.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PerformanceDiagnosticsSnapshot {
    /// Parse jobs issued but not yet completed.
    pub active_parse_jobs: usize,
    /// Parse completions rejected as obsolete.
    pub stale_parse_completions: u64,
    /// Source physical lines in the latest visible-plus-overscan plan.
    pub visible_source_lines: usize,
    /// Rich blocks in the latest mounted plan.
    pub mounted_rich_blocks: usize,
    /// Preview blocks in the latest mounted plan.
    pub mounted_preview_blocks: usize,
    /// Entries retained by visible layout caches.
    pub layout_cache_entries: usize,
    /// Estimated decoded image bytes retained by renderer caches.
    pub image_cache_bytes: usize,
    /// Latest parse request generation.
    pub parse_generation: u64,
    /// Latest accepted committed parse revision.
    pub accepted_parse_revision: Option<DocumentRevision>,
    /// Search jobs issued but not yet completed.
    pub active_search_jobs: usize,
    /// Highlight jobs issued but not yet completed.
    pub active_highlight_jobs: usize,
    /// Explicit whole-document materialization boundaries observed.
    pub full_materialization_count: u64,
}

/// Counter misuse remains observable instead of being saturated or ignored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PerformanceDiagnosticError {
    /// A completion was recorded without a corresponding active job.
    CounterUnderflow { counter: &'static str },
    /// A monotonic diagnostic count exhausted its integer representation.
    CounterOverflow { counter: &'static str },
}

impl fmt::Display for PerformanceDiagnosticError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CounterUnderflow { counter } => {
                write!(formatter, "performance counter underflow: {counter}")
            }
            Self::CounterOverflow { counter } => {
                write!(formatter, "performance counter overflow: {counter}")
            }
        }
    }
}

impl Error for PerformanceDiagnosticError {}

/// Per-owner counter set. Callers retain one beside the window/session whose
/// work is being measured; no synchronization is required or hidden.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PerformanceDiagnostics {
    snapshot: PerformanceDiagnosticsSnapshot,
}

impl PerformanceDiagnostics {
    /// Returns a cheap value copy without document content.
    #[must_use]
    pub const fn snapshot(&self) -> PerformanceDiagnosticsSnapshot {
        self.snapshot
    }

    /// Records a newly issued parse generation.
    pub fn parse_job_started(&mut self, generation: u64) -> Result<(), PerformanceDiagnosticError> {
        self.snapshot.active_parse_jobs =
            checked_increment_usize(self.snapshot.active_parse_jobs, "active_parse_jobs")?;
        self.snapshot.parse_generation = generation;
        Ok(())
    }

    /// Records a parse completion and optional stale rejection.
    pub fn parse_job_finished(
        &mut self,
        stale: bool,
        accepted_revision: Option<DocumentRevision>,
    ) -> Result<(), PerformanceDiagnosticError> {
        self.snapshot.active_parse_jobs = self.snapshot.active_parse_jobs.checked_sub(1).ok_or(
            PerformanceDiagnosticError::CounterUnderflow {
                counter: "active_parse_jobs",
            },
        )?;
        if stale {
            self.snapshot.stale_parse_completions = checked_increment_u64(
                self.snapshot.stale_parse_completions,
                "stale_parse_completions",
            )?;
        }
        if let Some(revision) = accepted_revision {
            self.snapshot.accepted_parse_revision = Some(revision);
        }
        Ok(())
    }

    /// Replaces the latest renderer/planner resource observations.
    pub fn record_layout(
        &mut self,
        visible_source_lines: usize,
        mounted_rich_blocks: usize,
        mounted_preview_blocks: usize,
        layout_cache_entries: usize,
        image_cache_bytes: usize,
    ) {
        self.snapshot.visible_source_lines = visible_source_lines;
        self.snapshot.mounted_rich_blocks = mounted_rich_blocks;
        self.snapshot.mounted_preview_blocks = mounted_preview_blocks;
        self.snapshot.layout_cache_entries = layout_cache_entries;
        self.snapshot.image_cache_bytes = image_cache_bytes;
    }

    /// Records one search scheduling transition.
    pub fn search_job_started(&mut self) -> Result<(), PerformanceDiagnosticError> {
        self.snapshot.active_search_jobs =
            checked_increment_usize(self.snapshot.active_search_jobs, "active_search_jobs")?;
        Ok(())
    }

    /// Records one search completion.
    pub fn search_job_finished(&mut self) -> Result<(), PerformanceDiagnosticError> {
        self.snapshot.active_search_jobs = self.snapshot.active_search_jobs.checked_sub(1).ok_or(
            PerformanceDiagnosticError::CounterUnderflow {
                counter: "active_search_jobs",
            },
        )?;
        Ok(())
    }

    /// Records one highlight scheduling transition.
    pub fn highlight_job_started(&mut self) -> Result<(), PerformanceDiagnosticError> {
        self.snapshot.active_highlight_jobs =
            checked_increment_usize(self.snapshot.active_highlight_jobs, "active_highlight_jobs")?;
        Ok(())
    }

    /// Records one highlight completion.
    pub fn highlight_job_finished(&mut self) -> Result<(), PerformanceDiagnosticError> {
        self.snapshot.active_highlight_jobs =
            self.snapshot.active_highlight_jobs.checked_sub(1).ok_or(
                PerformanceDiagnosticError::CounterUnderflow {
                    counter: "active_highlight_jobs",
                },
            )?;
        Ok(())
    }

    /// Records one intentional O(n) document materialization boundary.
    pub fn full_materialization(&mut self) -> Result<(), PerformanceDiagnosticError> {
        self.snapshot.full_materialization_count = checked_increment_u64(
            self.snapshot.full_materialization_count,
            "full_materialization_count",
        )?;
        Ok(())
    }
}

fn checked_increment_usize(
    value: usize,
    counter: &'static str,
) -> Result<usize, PerformanceDiagnosticError> {
    value
        .checked_add(1)
        .ok_or(PerformanceDiagnosticError::CounterOverflow { counter })
}

fn checked_increment_u64(
    value: u64,
    counter: &'static str,
) -> Result<u64, PerformanceDiagnosticError> {
    value
        .checked_add(1)
        .ok_or(PerformanceDiagnosticError::CounterOverflow { counter })
}

#[cfg(test)]
mod tests {
    use super::{PerformanceDiagnosticError, PerformanceDiagnostics};
    use umark_document::DocumentRevision;

    #[test]
    fn snapshot_observes_jobs_layout_and_materialization_without_content() {
        let mut diagnostics = PerformanceDiagnostics::default();
        assert!(diagnostics.parse_job_started(7).is_ok());
        assert!(diagnostics.search_job_started().is_ok());
        assert!(diagnostics.highlight_job_started().is_ok());
        assert!(diagnostics.full_materialization().is_ok());
        diagnostics.record_layout(24, 18, 14, 128, 4096);
        assert!(
            diagnostics
                .parse_job_finished(true, Some(DocumentRevision::INITIAL))
                .is_ok()
        );
        assert!(diagnostics.search_job_finished().is_ok());
        assert!(diagnostics.highlight_job_finished().is_ok());

        let snapshot = diagnostics.snapshot();
        assert_eq!(snapshot.active_parse_jobs, 0);
        assert_eq!(snapshot.stale_parse_completions, 1);
        assert_eq!(snapshot.visible_source_lines, 24);
        assert_eq!(snapshot.mounted_rich_blocks, 18);
        assert_eq!(snapshot.mounted_preview_blocks, 14);
        assert_eq!(snapshot.layout_cache_entries, 128);
        assert_eq!(snapshot.image_cache_bytes, 4096);
        assert_eq!(snapshot.parse_generation, 7);
        assert_eq!(snapshot.full_materialization_count, 1);
    }

    #[test]
    fn completion_without_active_job_is_an_observable_error() {
        let mut diagnostics = PerformanceDiagnostics::default();
        assert_eq!(
            diagnostics.parse_job_finished(false, None),
            Err(PerformanceDiagnosticError::CounterUnderflow {
                counter: "active_parse_jobs"
            })
        );
    }
}
