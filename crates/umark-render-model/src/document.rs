//! Whole-document identity, metadata, and validation.

use std::collections::HashSet;
use std::error::Error;
use std::fmt;
use std::num::NonZeroU64;

use crate::block::{HeadingBlock, ListKind, RenderBlock, RenderBlockKind};
use crate::inline::{PlainTextOptions, RenderInline, RenderInlineKind};
use crate::table::TableValidationError;

/// Largest ordered-list start accepted by CommonMark's nine-digit marker grammar.
pub const MAX_ORDERED_LIST_START: u64 = 999_999_999;

/// Snapshot-local identity for a semantic render node.
///
/// An ID is stable only within one `RenderDocument` / parsed result. It is not a
/// persistent identity across document revisions; future rich-editor reconciliation
/// is responsible for coordinating nodes between parse results.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RenderNodeId(NonZeroU64);

impl RenderNodeId {
    /// Creates an ID, rejecting the reserved zero value.
    pub fn try_new(value: u64) -> Result<Self, RenderModelError> {
        NonZeroU64::new(value)
            .map(Self)
            .ok_or(RenderModelError::InvalidNodeId { value })
    }

    /// Returns the non-zero integer representation.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

impl fmt::Display for RenderNodeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.get().fmt(formatter)
    }
}

/// Renderer-neutral document metadata.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RenderDocumentMetadata {
    /// Optional display title derived or supplied by the parse layer.
    pub title: Option<String>,
}

/// A fully owned semantic document suitable for any renderer.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RenderDocument {
    /// Renderer-neutral document metadata.
    pub metadata: RenderDocumentMetadata,
    /// Top-level semantic blocks in source order.
    pub blocks: Vec<RenderBlock>,
}

impl RenderDocument {
    /// Creates a render document from owned metadata and blocks.
    #[must_use]
    pub const fn new(metadata: RenderDocumentMetadata, blocks: Vec<RenderBlock>) -> Self {
        Self { metadata, blocks }
    }

    /// Extracts plain text from the first heading in tree order.
    ///
    /// The caller must explicitly choose break and raw-content handling.
    #[must_use]
    pub fn first_heading_text(&self, options: PlainTextOptions) -> Option<String> {
        self.blocks
            .iter()
            .find_map(|block| first_heading(block).map(|heading| heading.plain_text(options)))
    }

    /// Validates document-wide identity and semantic invariants without I/O.
    pub fn validate(&self) -> Result<(), RenderModelError> {
        let mut node_ids = HashSet::new();
        let mut heading_anchors = HashSet::new();

        for block in &self.blocks {
            validate_block(block, &mut node_ids, &mut heading_anchors)?;
        }

        Ok(())
    }
}

/// Failure returned when constructing or validating a render model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RenderModelError {
    /// Zero is reserved and cannot identify a node.
    InvalidNodeId {
        /// Rejected integer value.
        value: u64,
    },
    /// Two nodes in the same document use the same identity.
    DuplicateNodeId {
        /// Repeated ID.
        id: RenderNodeId,
    },
    /// Two headings in the same document use the same anchor.
    DuplicateHeadingAnchor {
        /// Repeated anchor.
        anchor: String,
    },
    /// An ordered-list start cannot be represented by CommonMark marker syntax.
    InvalidOrderedListStart {
        /// Rejected start value.
        start: u64,
        /// Largest accepted value.
        maximum: u64,
    },
    /// A code block's cached language disagrees with its complete info string.
    CodeLanguageMismatch {
        /// Language derived from the info string.
        expected: Option<String>,
        /// Language stored in the model.
        actual: Option<String>,
    },
    /// A table violates its rectangular shape invariant.
    InvalidTable(TableValidationError),
}

impl fmt::Display for RenderModelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidNodeId { value } => {
                write!(formatter, "render node ID must be non-zero, got {value}")
            }
            Self::DuplicateNodeId { id } => write!(formatter, "duplicate render node ID {id}"),
            Self::DuplicateHeadingAnchor { anchor } => {
                write!(formatter, "duplicate heading anchor {anchor:?}")
            }
            Self::InvalidOrderedListStart { start, maximum } => write!(
                formatter,
                "ordered-list start {start} exceeds the maximum {maximum}"
            ),
            Self::CodeLanguageMismatch { expected, actual } => write!(
                formatter,
                "code language {actual:?} does not match the info string token {expected:?}"
            ),
            Self::InvalidTable(error) => error.fmt(formatter),
        }
    }
}

impl Error for RenderModelError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidTable(error) => Some(error),
            _ => None,
        }
    }
}

impl From<TableValidationError> for RenderModelError {
    fn from(error: TableValidationError) -> Self {
        Self::InvalidTable(error)
    }
}

fn first_heading(block: &RenderBlock) -> Option<&HeadingBlock> {
    match &block.kind {
        RenderBlockKind::Heading(heading) => Some(heading),
        RenderBlockKind::BlockQuote(quote) => quote.blocks.iter().find_map(first_heading),
        RenderBlockKind::List(list) => list
            .items
            .iter()
            .flat_map(|item| item.blocks.iter())
            .find_map(first_heading),
        _ => None,
    }
}

fn record_id(
    id: RenderNodeId,
    node_ids: &mut HashSet<RenderNodeId>,
) -> Result<(), RenderModelError> {
    if node_ids.insert(id) {
        Ok(())
    } else {
        Err(RenderModelError::DuplicateNodeId { id })
    }
}

fn validate_block(
    block: &RenderBlock,
    node_ids: &mut HashSet<RenderNodeId>,
    heading_anchors: &mut HashSet<String>,
) -> Result<(), RenderModelError> {
    record_id(block.id, node_ids)?;

    match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => {
            validate_inlines(&paragraph.inlines, node_ids)?;
        }
        RenderBlockKind::Heading(heading) => {
            if !heading_anchors.insert(heading.anchor.clone()) {
                return Err(RenderModelError::DuplicateHeadingAnchor {
                    anchor: heading.anchor.clone(),
                });
            }
            validate_inlines(&heading.inlines, node_ids)?;
        }
        RenderBlockKind::BlockQuote(quote) => {
            for child in &quote.blocks {
                validate_block(child, node_ids, heading_anchors)?;
            }
        }
        RenderBlockKind::List(list) => {
            if let ListKind::Ordered { start } = list.kind
                && start > MAX_ORDERED_LIST_START
            {
                return Err(RenderModelError::InvalidOrderedListStart {
                    start,
                    maximum: MAX_ORDERED_LIST_START,
                });
            }
            for item in &list.items {
                record_id(item.id, node_ids)?;
                for child in &item.blocks {
                    validate_block(child, node_ids, heading_anchors)?;
                }
            }
        }
        RenderBlockKind::CodeBlock(code) => {
            let expected = code.derived_language();
            if code.language != expected {
                return Err(RenderModelError::CodeLanguageMismatch {
                    expected,
                    actual: code.language.clone(),
                });
            }
        }
        RenderBlockKind::Table(table) => {
            table.validate()?;
            record_id(table.header.id, node_ids)?;
            for cell in &table.header.cells {
                record_id(cell.id, node_ids)?;
                validate_inlines(&cell.inlines, node_ids)?;
            }
            for row in &table.body {
                record_id(row.id, node_ids)?;
                for cell in &row.cells {
                    record_id(cell.id, node_ids)?;
                    validate_inlines(&cell.inlines, node_ids)?;
                }
            }
        }
        RenderBlockKind::ThematicBreak | RenderBlockKind::Raw(_) => {}
    }

    Ok(())
}

fn validate_inlines(
    inlines: &[RenderInline],
    node_ids: &mut HashSet<RenderNodeId>,
) -> Result<(), RenderModelError> {
    for inline in inlines {
        record_id(inline.id, node_ids)?;
        match &inline.kind {
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => validate_inlines(children, node_ids)?,
            RenderInlineKind::Link(link) => validate_inlines(&link.children, node_ids)?,
            RenderInlineKind::Image(image) => validate_inlines(&image.alt, node_ids)?,
            RenderInlineKind::Text(_)
            | RenderInlineKind::InlineCode(_)
            | RenderInlineKind::SoftBreak
            | RenderInlineKind::HardBreak
            | RenderInlineKind::Raw(_) => {}
        }
    }
    Ok(())
}
