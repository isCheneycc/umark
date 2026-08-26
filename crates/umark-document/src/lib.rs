#![forbid(unsafe_code)]
#![doc = "Umark's UTF-8 document model with typed positions and a private rope backend."]

/// Stable anchor values and checked edit migration.
pub mod anchor;
/// Rope-backed document buffers and immutable snapshots.
pub mod buffer;
/// Text encoding, BOM, and document metadata value types.
pub mod encoding;
/// Strict UTF-8 loading, content revisions, and atomic persistence.
pub mod file_io;
/// Preferred line-ending metadata.
pub mod line_ending;
/// Typed positions and document position errors.
pub mod offset;
/// Versioned, integrity-checked document Recovery storage.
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
pub use buffer::{
    DocumentBuffer, DocumentIdentity, DocumentReloadOutcome, DocumentRevision, DocumentSnapshot,
    InternalMigrationToken,
};
pub use encoding::{DocumentMetadata, TextEncoding, Utf8Bom};
pub use file_io::{
    AtomicSaveOutcome, FileContentHash, FileIoError, FileRevision, LoadedDocument,
    MAX_UTF8_FILE_BYTES, SavePrecondition, load_utf8_file_blocking, read_file_revision_blocking,
    read_file_revision_capped_blocking, save_snapshot_atomic_blocking,
};
pub use line_ending::LineEnding;
pub use offset::{CharOffset, DocumentError, LineIndex, OffsetEncoding, Utf8Offset, Utf16Offset};
pub use recovery::{
    MAX_RECOVERY_PAYLOAD_BYTES, RecoveredDocument, RecoveryError, RecoveryId, RecoveryListing,
    RecoveryRemovalOutcome, RecoveryRevision, RecoveryStore, RecoveryWritePrecondition,
};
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
#[cfg(test)]
mod stability_soak;
