//! Bounded CommonMark inline-code fence planning.

use umark_document::{DocumentError, DocumentSnapshot, SourceSpan, Utf8Offset};

/// Exact marker strings used to wrap literal inline-code source.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct InlineCodeFencePlan {
    pub(crate) opening: String,
    pub(crate) closing: String,
}

/// Failure while inspecting a bounded selection for a code-span fence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum InlineCodePlanError {
    EmptySelection,
    MultilineSelection,
    CoordinateOverflow,
    Document(DocumentError),
}

impl From<DocumentError> for InlineCodePlanError {
    fn from(error: DocumentError) -> Self {
        Self::Document(error)
    }
}

/// Chooses one backtick longer than the longest run in `selection` without
/// materializing the selected source or complete document.
pub(crate) fn plan_inline_code_fence(
    snapshot: &DocumentSnapshot,
    selection: SourceSpan,
) -> Result<InlineCodeFencePlan, InlineCodePlanError> {
    if selection.is_empty() {
        return Err(InlineCodePlanError::EmptySelection);
    }
    snapshot.utf8_to_char(selection.start())?;
    snapshot.utf8_to_char(selection.end())?;

    let mut cursor = selection.start().get();
    let mut longest_run = 0usize;
    let mut current_run = 0usize;
    let mut first = None;
    let mut last = None;
    let mut all_spaces = true;
    while cursor < selection.end().get() {
        let (chunk, chunk_start) = snapshot.chunk_at_utf8(Utf8Offset::new(cursor))?;
        let local_start = cursor
            .checked_sub(chunk_start.get())
            .ok_or(InlineCodePlanError::CoordinateOverflow)?;
        let available_end = chunk_start
            .get()
            .checked_add(chunk.len())
            .ok_or(InlineCodePlanError::CoordinateOverflow)?;
        let source_end = available_end.min(selection.end().get());
        let local_end = source_end
            .checked_sub(chunk_start.get())
            .ok_or(InlineCodePlanError::CoordinateOverflow)?;
        let Some(fragment) = chunk.get(local_start..local_end) else {
            return Err(InlineCodePlanError::Document(
                DocumentError::InvalidUtf8Boundary {
                    requested: cursor,
                    valid_length: snapshot.len_bytes(),
                },
            ));
        };
        if fragment.is_empty() {
            return Err(InlineCodePlanError::CoordinateOverflow);
        }
        for byte in fragment.bytes() {
            first.get_or_insert(byte);
            last = Some(byte);
            if matches!(byte, b'\n' | b'\r') {
                return Err(InlineCodePlanError::MultilineSelection);
            }
            all_spaces &= byte == b' ';
            if byte == b'`' {
                current_run = current_run
                    .checked_add(1)
                    .ok_or(InlineCodePlanError::CoordinateOverflow)?;
                longest_run = longest_run.max(current_run);
            } else {
                current_run = 0;
            }
        }
        cursor = source_end;
    }

    finish_fence_plan(longest_run, first, last, all_spaces)
}

/// Chooses a fence for one already-bounded committed input replacement.
pub(crate) fn plan_inline_code_fence_for_text(
    replacement: &str,
) -> Result<InlineCodeFencePlan, InlineCodePlanError> {
    if replacement.is_empty() {
        return Err(InlineCodePlanError::EmptySelection);
    }
    let mut longest_run = 0usize;
    let mut current_run = 0usize;
    let mut first = None;
    let mut last = None;
    let mut all_spaces = true;
    for byte in replacement.bytes() {
        first.get_or_insert(byte);
        last = Some(byte);
        if matches!(byte, b'\n' | b'\r') {
            return Err(InlineCodePlanError::MultilineSelection);
        }
        all_spaces &= byte == b' ';
        if byte == b'`' {
            current_run = current_run
                .checked_add(1)
                .ok_or(InlineCodePlanError::CoordinateOverflow)?;
            longest_run = longest_run.max(current_run);
        } else {
            current_run = 0;
        }
    }
    finish_fence_plan(longest_run, first, last, all_spaces)
}

fn finish_fence_plan(
    longest_run: usize,
    first: Option<u8>,
    last: Option<u8>,
    all_spaces: bool,
) -> Result<InlineCodeFencePlan, InlineCodePlanError> {
    let fence_length = longest_run
        .checked_add(1)
        .ok_or(InlineCodePlanError::CoordinateOverflow)?;
    let fence = "`".repeat(fence_length);
    let pad = matches!(first, Some(b'`'))
        || matches!(last, Some(b'`'))
        || (matches!(first, Some(b' ')) && matches!(last, Some(b' ')) && !all_spaces);
    let opening = if pad {
        format!("{fence} ")
    } else {
        fence.clone()
    };
    let closing = if pad { format!(" {fence}") } else { fence };
    Ok(InlineCodeFencePlan { opening, closing })
}
