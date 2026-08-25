//! GPUI `EntityInputHandler` over Rich Editor virtual UTF-16 text.

use std::ops::Range;

use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};
use umark_document::{AnchorBias, Selection, TextAnchor};

use crate::editor::RichEditor;
use crate::visual_text_index::{VisualRange, VisualUtf16Offset};

/// Validates both edges of a platform candidate range through exact visual to
/// source mapping before any on-demand layout is attempted.
pub(crate) fn validate_candidate_range(
    document: &umark_document::DocumentBuffer,
    projection: &crate::projection::RichProjection,
    range_utf16: Range<usize>,
) -> Result<VisualRange<VisualUtf16Offset>, crate::editor::RichEditorError> {
    let range = VisualRange::try_new(
        VisualUtf16Offset::new(range_utf16.start),
        VisualUtf16Offset::new(range_utf16.end),
    )
    .map_err(crate::projection::ProjectionError::from)?;
    let selection = projection.visual_utf16_range_to_source(
        document,
        range,
        AnchorBias::Before,
        AnchorBias::After,
    )?;
    for edge in [selection.anchor.offset, selection.head.offset] {
        let Some(block_index) = projection.block_for_source(edge) else {
            continue;
        };
        let Some(block) = projection.block(block_index) else {
            continue;
        };
        if !block.permits_identity_editing()
            || crate::virtualization::fallback_for_source_len(block.source_span.len_bytes())
                .is_some()
        {
            continue;
        }
        let fragment = document.slice_to_string(block.source_span)?;
        if let Some(requested) = crate::selection::first_invalid_grapheme_edge(
            &fragment,
            block.source_span,
            umark_document::SourceSpan::empty_at(edge),
        ) {
            return Err(crate::editor::RichEditorError::Cursor(
                crate::cursor::CursorError::InvalidGraphemeBoundary { requested },
            ));
        }
    }
    Ok(range)
}

impl EntityInputHandler for RichEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let result = (|| {
            let range = VisualRange::try_new(
                VisualUtf16Offset::new(range_utf16.start),
                VisualUtf16Offset::new(range_utf16.end),
            )
            .map_err(crate::projection::ProjectionError::from)?;
            let projection = self
                .projection()
                .ok_or(crate::editor::RichEditorError::ProjectionPending)?;
            Ok::<String, crate::editor::RichEditorError>(
                projection.text_for_visual_utf16_range(self.document().read(cx), range)?,
            )
        })();
        match result {
            Ok(text) => {
                adjusted_range.replace(range_utf16);
                Some(text)
            }
            Err(error) => {
                self.record_input_handler_error("text for range", error, cx);
                None
            }
        }
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let result = self
            .projection()
            .ok_or(crate::editor::RichEditorError::ProjectionPending)
            .and_then(|projection| {
                Ok(projection
                    .source_selection_to_visual_utf16(self.document().read(cx), self.selection())?)
            });
        match result {
            Ok(visual) => Some(UTF16Selection {
                range: visual.start().get()..visual.end().get(),
                reversed: self.selection().is_reversed(),
            }),
            Err(error) => {
                self.record_input_handler_error("selected text range", error, cx);
                None
            }
        }
    }

    fn marked_text_range(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let projection = self.projection()?;
        let document = self.document().read(cx);
        let span = document.composition()?.current_range();
        let selection = Selection::new(
            TextAnchor::before(span.start()),
            TextAnchor::after(span.end()),
        );
        let visual = projection
            .source_selection_to_visual_utf16(document, selection)
            .ok()?;
        Some(visual.start().get()..visual.end().get())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        RichEditor::unmark(self, cx);
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document().read(cx).composition().is_some() {
            RichEditor::commit_composition(self, range_utf16, new_text, cx);
        } else {
            RichEditor::replace_committed(self, range_utf16, new_text, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        RichEditor::replace_marked(self, range_utf16, new_text, new_selected_range_utf16, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let validation = (|| {
            let projection = self
                .projection()
                .ok_or(crate::editor::RichEditorError::ProjectionPending)?;
            validate_candidate_range(self.document().read(cx), projection, range_utf16)
        })();
        let range = match validation {
            Ok(range) => range,
            Err(error) => {
                self.record_input_handler_error("candidate range validation", error, cx);
                return None;
            }
        };
        let _ = self.candidate_bounds(range.start(), element_bounds, window, cx)?;
        if range.is_empty() {
            crate::selection_geometry::caret_bounds(&self.state_ref().layouts, range.start())
        } else {
            let bounds =
                crate::selection_geometry::visual_range_bounds(&self.state_ref().layouts, range);
            if bounds.is_none() {
                self.record_input_handler_error(
                    "candidate range geometry",
                    "validated range has no mounted exact geometry",
                    cx,
                );
            }
            bounds
        }
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        crate::selection_geometry::visual_utf16_for_point(&self.state_ref().layouts, point)
            .map(VisualUtf16Offset::get)
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = (|| {
            let range = VisualRange::try_new(
                VisualUtf16Offset::new(range_utf16.start),
                VisualUtf16Offset::new(range_utf16.end),
            )
            .map_err(crate::projection::ProjectionError::from)?;
            let projection = self
                .projection()
                .ok_or(crate::editor::RichEditorError::ProjectionPending)?;
            let selection = projection.visual_utf16_range_to_source(
                self.document().read(cx),
                range,
                AnchorBias::Before,
                AnchorBias::After,
            )?;
            self.set_selection(selection, cx)
        })();
        if let Err(error) = result {
            self.record_input_handler_error("set selected text range", error, cx);
        }
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.projection()?.visual_index().len_utf16().get())
    }
}
