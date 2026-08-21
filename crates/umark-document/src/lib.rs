#![forbid(unsafe_code)]
#![doc = "Umark's UTF-8 document model with typed positions and a private rope backend."]

/// Stable anchor values and checked edit migration.
pub mod anchor;
/// Rope-backed document buffers and immutable snapshots.
pub mod buffer;
/// Text encoding, BOM, and document metadata value types.
pub mod encoding;
/// File lifecycle support reserved for Step 4D.
pub mod file_io;
/// Preferred line-ending metadata.
pub mod line_ending;
/// Typed positions and document position errors.
pub mod offset;
/// Recovery support reserved for Step 4D.
pub mod recovery;
/// Direction-preserving selection values.
pub mod selection;
/// Ordered UTF-8 source spans.
pub mod span;
/// Unified edit, composition, and transaction values.
pub mod transaction;
/// Document-owned undo history and save-point identity.
pub mod undo;

pub use anchor::{AnchorBias, AnchorTransform, AnchorTransformError, TextAnchor};
pub use buffer::{DocumentBuffer, DocumentRevision, DocumentSnapshot};
pub use encoding::{DocumentMetadata, TextEncoding, Utf8Bom};
pub use line_ending::LineEnding;
pub use offset::{CharOffset, DocumentError, LineIndex, OffsetEncoding, Utf8Offset, Utf16Offset};
pub use selection::Selection;
pub use span::SourceSpan;
pub use transaction::{
    CompositionTransaction, CompositionUnmarkOutcome, EditKind, EditTransaction, HistoryDirection,
    HistoryOutcome, TextEdit, TransactionError, TransactionGroup, TransactionOutcome,
    TransientEdit,
};
pub use undo::{DocumentSavePoint, UndoHistory};

#[cfg(test)]
mod property_tests;
