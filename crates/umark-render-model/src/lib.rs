//! Renderer-neutral, fully owned semantic document model for Umark.
//!
//! This crate deliberately contains neither source locations nor parser-specific
//! values. `umark-markdown` keeps source geometry in a separate source map.

#![forbid(unsafe_code)]

pub mod block;
pub mod code;
pub mod document;
pub mod image;
pub mod inline;
pub mod table;

pub use block::{
    BlockQuoteBlock, HeadingBlock, HeadingLevel, ListBlock, ListItem, ListKind, ParagraphBlock,
    RawBlock, RawBlockKind, RawDisplayHint, RenderBlock, RenderBlockKind, TaskState,
};
pub use code::CodeBlock;
pub use document::{
    MAX_ORDERED_LIST_START, RenderDocument, RenderDocumentMetadata, RenderModelError, RenderNodeId,
};
pub use image::ImageInline;
pub use inline::{
    BreakText, LinkInline, PlainTextOptions, RawInline, RawInlineKind, RawTextPolicy, RenderInline,
    RenderInlineKind,
};
pub use table::{TableAlignment, TableBlock, TableCell, TableRow, TableValidationError};

#[cfg(test)]
mod tests;
