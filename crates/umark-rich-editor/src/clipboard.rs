//! Plain visual clipboard staging for the source-driven Rich Editor.
//!
//! Copy exports projected text, not hidden Markdown markers. Cut is split into
//! an immutable staging phase and a later transaction; callers must complete
//! the single clipboard write before applying deletion.

use umark_document::{DocumentBuffer, Selection, SourceSpan, TransactionError};

use crate::projection::{ProjectionError, RichProjection};

/// A fallible clipboard writer used to prove cut atomicity in tests.
pub trait ClipboardWrite {
    /// Writes one plain-text payload exactly once.
    fn write_plain_text(&self, text: String) -> Result<(), String>;
}

/// A plain-text clipboard reader.
pub trait ClipboardRead {
    /// Reads a platform plain-text payload.
    fn read_plain_text(&self) -> Option<String>;
}

/// GPUI clipboard adapter.
pub struct GpuiClipboard<'a> {
    app: &'a gpui::App,
}

impl<'a> GpuiClipboard<'a> {
    /// Binds the adapter to the current application context.
    #[must_use]
    pub const fn new(app: &'a gpui::App) -> Self {
        Self { app }
    }
}

impl ClipboardWrite for GpuiClipboard<'_> {
    fn write_plain_text(&self, text: String) -> Result<(), String> {
        self.app
            .write_to_clipboard(gpui::ClipboardItem::new_string(text));
        Ok(())
    }
}

impl ClipboardRead for GpuiClipboard<'_> {
    fn read_plain_text(&self) -> Option<String> {
        self.app.read_from_clipboard().and_then(|item| item.text())
    }
}

/// Clipboard preparation failure.
#[derive(Debug)]
pub enum RichClipboardError {
    /// Projection mapping was stale or not exact.
    Projection(ProjectionError),
    /// Marked text owns mutation/selection until explicitly resolved.
    CompositionActive,
    /// Cut crossed hidden, atomic, or read-only source geometry.
    CutNotIdentityEditable {
        /// Requested canonical source span.
        span: SourceSpan,
    },
    /// The platform clipboard write failed before any source mutation.
    WriteFailed(String),
    /// Unified transaction validation failed after staging.
    Transaction(TransactionError),
}

impl core::fmt::Display for RichClipboardError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Projection(error) => error.fmt(formatter),
            Self::CompositionActive => {
                formatter.write_str("clipboard operation unavailable during composition")
            }
            Self::CutNotIdentityEditable { span } => {
                write!(
                    formatter,
                    "cut range {span:?} is not wholly identity-editable"
                )
            }
            Self::WriteFailed(error) => write!(formatter, "clipboard write failed: {error}"),
            Self::Transaction(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for RichClipboardError {}

impl From<ProjectionError> for RichClipboardError {
    fn from(error: ProjectionError) -> Self {
        Self::Projection(error)
    }
}

impl From<TransactionError> for RichClipboardError {
    fn from(error: TransactionError) -> Self {
        Self::Transaction(error)
    }
}

/// Prepared visual text for a clipboard write.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagedCopy {
    text: String,
}

impl StagedCopy {
    /// Plain visual text without hidden Markdown markers.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Consumes the staged payload for exactly one platform write.
    #[must_use]
    pub fn into_text(self) -> String {
        self.text
    }
}

/// Prepared cut retaining only affected text and source geometry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagedCut {
    copy: StagedCopy,
    source_span: SourceSpan,
}

impl StagedCut {
    /// Visual plain text to write before deletion.
    #[must_use]
    pub fn text(&self) -> &str {
        self.copy.text()
    }

    /// Exact source span eligible for deletion after the write succeeds.
    #[must_use]
    pub const fn source_span(&self) -> SourceSpan {
        self.source_span
    }
}

/// Stages visual plain text for Copy without touching the platform clipboard.
pub fn stage_copy(
    document: &DocumentBuffer,
    projection: &RichProjection,
    selection: Selection,
) -> Result<Option<StagedCopy>, RichClipboardError> {
    if document.composition().is_some() {
        return Err(RichClipboardError::CompositionActive);
    }
    if selection.is_collapsed() {
        return Ok(None);
    }
    let visual = projection.source_selection_to_visual_utf16(document, selection)?;
    let text = projection.text_for_visual_utf16_range(document, visual)?;
    Ok(Some(StagedCopy { text }))
}

/// Stages a Cut and proves its complete source range is identity-editable.
///
/// This function performs no clipboard write and no mutation.
pub fn stage_cut(
    document: &DocumentBuffer,
    projection: &RichProjection,
    selection: Selection,
) -> Result<Option<StagedCut>, RichClipboardError> {
    let Some(copy) = stage_copy(document, projection, selection)? else {
        return Ok(None);
    };
    let source_span = selection.ordered_span();
    let editable = projection.blocks().iter().any(|block| {
        block.permits_identity_editing()
            && crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
                .is_none()
            && block.visual_map.contains_editable_source_span(source_span)
    });
    if !editable {
        return Err(RichClipboardError::CutNotIdentityEditable { span: source_span });
    }
    Ok(Some(StagedCut { copy, source_span }))
}

/// Writes a prepared payload once. Cut callers invoke this before applying
/// their deletion transaction.
pub fn write_staged<W: ClipboardWrite>(
    writer: &W,
    staged: &StagedCopy,
) -> Result<(), RichClipboardError> {
    writer
        .write_plain_text(staged.text.clone())
        .map_err(RichClipboardError::WriteFailed)
}

/// Writes the visual payload of a staged Cut exactly once before deletion.
pub fn write_staged_cut<W: ClipboardWrite>(
    writer: &W,
    staged: &StagedCut,
) -> Result<(), RichClipboardError> {
    writer
        .write_plain_text(staged.copy.text.clone())
        .map_err(RichClipboardError::WriteFailed)
}
