//! `EntityInputHandler` implementation bridging macOS input into the shared
//! document.
//!
//! Every callback follows the verified Step 3C rules: UTF-16 ranges convert
//! through the document's checked APIs (mid-surrogate and out-of-bounds fail
//! without touching the text), committed input becomes one
//! [`umark_document::EditTransaction`], and marked updates follow the exact
//! begin/update/commit/cancel state machine. Nothing infers commit or cancel
//! from keys, focus, timers, or content.

use std::ops::Range;

use gpui::{Bounds, Context, EntityInputHandler, Pixels, Point, UTF16Selection, Window};

use crate::buffer_bridge;
use crate::editor::SourceEditor;

impl EntityInputHandler for SourceEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let document = self.document().read(cx);
        let span = buffer_bridge::utf16_range_to_span(document, &range_utf16).ok()?;
        let actual = buffer_bridge::span_to_utf16_range(document, span).ok()?;
        adjusted_range.replace(actual);
        document.slice_to_string(span).ok()
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.state_ref().selection;
        let document = self.document().read(cx);
        let range = buffer_bridge::span_to_utf16_range(document, selection.ordered_span()).ok()?;
        Some(UTF16Selection {
            range,
            reversed: selection.is_reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let document = self.document().read(cx);
        let composition = document.composition()?;
        let span = composition.current_range();
        buffer_bridge::span_to_utf16_range(document, span).ok()
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        SourceEditor::unmark(self, cx);
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document().read(cx).composition().is_some() {
            SourceEditor::commit_composition(self, range_utf16, new_text, cx);
        } else {
            SourceEditor::replace_committed(self, range_utf16, new_text, cx);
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
        SourceEditor::replace_marked(self, range_utf16, new_text, new_selected_range_utf16, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let document = self.document().read(cx);
        let span = buffer_bridge::utf16_range_to_span(document, &range_utf16).ok()?;
        let caret = crate::selection_geometry::caret_bounds(
            &self.state_ref().last_layouts,
            span.start().get(),
        )?;
        let _ = element_bounds;
        Some(caret)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let viewport_origin = self.state_ref().viewport_bounds?.origin;
        let local_y = point.y - viewport_origin.y;
        let line_index = crate::layout::line_index_for_y(
            local_y,
            self.state_ref().scroll_offset,
            self.state_ref().editor_line_height(),
            // The caller only needs a UTF-16 index; an upper-bound line count
            // keeps the clamp harmless because laid-out lines bound reality.
            usize::MAX,
        );
        let layouts = &self.state_ref().last_layouts;
        let line = layouts
            .iter()
            .find(|laid| laid.line_index == line_index.get())?;
        let local_x = point.x - line.origin.x - crate::selection_geometry::TEXT_INSET_X;
        let content_len = line.content_end_utf8 - line.content_start_utf8;
        let local = crate::selection_geometry::index_for_x(&line.shaped, local_x, content_len);
        Some(line.content_start_utf8 + local)
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let converted = {
            let document = self.document().read(cx);
            buffer_bridge::utf16_range_to_span(document, &range_utf16)
        };
        match converted {
            Ok(span) => {
                let anchor = umark_document::TextAnchor::before(span.start());
                let head = umark_document::TextAnchor::after(span.end());
                SourceEditor::set_selection(self, umark_document::Selection::new(anchor, head), cx);
            }
            Err(error) => {
                self.state_mut()
                    .record_error("set_selected_text_range", error);
                cx.notify();
            }
        }
    }

    fn text_length_utf16(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        Some(self.document().read(cx).len_utf16())
    }
}
