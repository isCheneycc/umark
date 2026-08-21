#![forbid(unsafe_code)]
#![doc = "Umark's UTF-8 document model with typed positions and a private rope backend."]

/// Stable anchor value types used by selections and future transactions.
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
/// Transaction support reserved for Step 4C.
pub mod transaction;
/// Undo support reserved for Step 4C.
pub mod undo;

pub use anchor::{AnchorBias, TextAnchor};
pub use buffer::{DocumentBuffer, DocumentRevision, DocumentSnapshot};
pub use encoding::{DocumentMetadata, TextEncoding, Utf8Bom};
pub use line_ending::LineEnding;
pub use offset::{CharOffset, DocumentError, LineIndex, OffsetEncoding, Utf8Offset, Utf16Offset};
pub use selection::Selection;
pub use span::SourceSpan;
