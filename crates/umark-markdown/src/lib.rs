//! Owned CommonMark/GFM parsing, typed source maps, and revision-aware parse jobs.

#![forbid(unsafe_code)]

pub mod block_tree;
pub mod incremental;
pub mod inline_tree;
pub mod marker_map;
pub mod options;
pub mod outline;
pub mod parsed_document;
pub mod parser;
pub mod raw_block;
pub mod source_map;
pub mod to_render_model;

pub use block_tree::{BlockTree, Editability, ParsedBlock, ParsedBlockKind};
pub use incremental::{
    AcceptedParseError, ParseAcceptance, ParseCompletion, ParseCoordinator, ParseCoordinatorError,
    ParseGeneration, ParseInvalidation, ParseJob, ParsePreparation, ParseTicket,
};
pub use inline_tree::{ParsedInline, ParsedInlineKind};
pub use marker_map::{MarkerKind, MarkerMap, MarkerSpan};
pub use options::{CommonMarkVersion, MarkdownOptions};
pub use outline::{Outline, OutlineItem};
pub use parsed_document::{
    MarkdownDiagnostic, MarkdownDiagnosticCode, MarkdownDiagnosticSeverity, ParsedDocument,
};
pub use parser::{MarkdownError, MarkdownTextError, parse_snapshot, parse_text};
pub use source_map::{SourceMap, SourceMapEntry};
