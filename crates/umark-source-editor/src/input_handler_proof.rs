use std::ops::Range;

use gpui::{
    App, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, GlobalElementId, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, PaintQuad, Pixels, Point, Render, ShapedLine,
    StatefulInteractiveElement as _, Style, TextRun, UTF16Selection, UnderlineStyle, Window, div,
    fill, hsla, point, prelude::*, px, relative, rgba, size,
};

const PROOF_INITIAL_TEXT: &str = "Own buffer: ";

#[derive(Clone)]
pub struct InputHandlerProofDiagnostics {
    pub focused: bool,
    pub text_bytes: usize,
    pub selection: Range<usize>,
    pub marked_range: Option<Range<usize>>,
    pub callback_count: u64,
    pub last_callback: String,
    pub last_replacement_range: String,
    pub last_replacement_bytes: usize,
}

#[derive(Default)]
struct ProofBuffer {
    text: String,
    selection: Range<usize>,
    marked_range: Option<Range<usize>>,
}

impl ProofBuffer {
    fn with_text(text: &str) -> Self {
        Self {
            text: text.to_string(),
            selection: text.len()..text.len(),
            marked_range: None,
        }
    }

    fn resolve_replacement_range(&self, range_utf16: Option<&Range<usize>>) -> Range<usize> {
        range_utf16
            .map(|range| utf16_range_to_utf8(&self.text, range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selection.clone())
    }

    fn replace(&mut self, range: Range<usize>, new_text: &str) {
        let range = clipped_utf8_range(&self.text, range);
        self.text.replace_range(range.clone(), new_text);
        let cursor = range.start + new_text.len();
        self.selection = cursor..cursor;
    }
}

pub struct InputHandlerProof {
    focus_handle: FocusHandle,
    buffer: ProofBuffer,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    callback_count: u64,
    last_callback: String,
    last_replacement_range: String,
    last_replacement_bytes: usize,
}

impl InputHandlerProof {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            buffer: ProofBuffer::with_text(PROOF_INITIAL_TEXT),
            last_layout: None,
            last_bounds: None,
            callback_count: 0,
            last_callback: "None".to_string(),
            last_replacement_range: "None".to_string(),
            last_replacement_bytes: 0,
        }
    }

    pub fn diagnostics(&self, window: &Window) -> InputHandlerProofDiagnostics {
        InputHandlerProofDiagnostics {
            focused: self.focus_handle.is_focused(window),
            text_bytes: self.buffer.text.len(),
            selection: self.buffer.selection.clone(),
            marked_range: self.buffer.marked_range.clone(),
            callback_count: self.callback_count,
            last_callback: self.last_callback.clone(),
            last_replacement_range: self.last_replacement_range.clone(),
            last_replacement_bytes: self.last_replacement_bytes,
        }
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn cursor(&self) -> usize {
        self.buffer
            .marked_range
            .as_ref()
            .map_or(self.buffer.selection.end, |range| range.end)
    }

    fn record_replacement(
        &mut self,
        callback: &'static str,
        requested_range_utf16: Option<&Range<usize>>,
        resolved_range_utf8: &Range<usize>,
        new_text: &str,
    ) {
        self.callback_count += 1;
        self.last_callback = callback.to_string();
        self.last_replacement_range = requested_range_utf16.map_or_else(
            || {
                format!(
                    "implicit -> {}..{} UTF-8",
                    resolved_range_utf8.start, resolved_range_utf8.end
                )
            },
            |range| {
                format!(
                    "{}..{} UTF-16 -> {}..{} UTF-8",
                    range.start, range.end, resolved_range_utf8.start, resolved_range_utf8.end
                )
            },
        );
        self.last_replacement_bytes = new_text.len();
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let end = self.buffer.text.len();
        self.buffer.selection = end..end;
        self.focus(window, cx);
    }
}

impl Focusable for InputHandlerProof {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for InputHandlerProof {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = utf16_range_to_utf8(&self.buffer.text, &range_utf16);
        actual_range.replace(utf8_range_to_utf16(&self.buffer.text, &range));
        self.buffer.text.get(range).map(ToOwned::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: utf8_range_to_utf16(&self.buffer.text, &self.buffer.selection),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer
            .marked_range
            .as_ref()
            .map(|range| utf8_range_to_utf16(&self.buffer.text, range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.buffer.marked_range = None;
        self.callback_count += 1;
        self.last_callback = "unmark_text".to_string();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.buffer.resolve_replacement_range(range_utf16.as_ref());
        self.record_replacement(
            "replace_text_in_range (commit)",
            range_utf16.as_ref(),
            &range,
            new_text,
        );
        self.buffer.replace(range, new_text);
        self.buffer.marked_range = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.buffer.resolve_replacement_range(range_utf16.as_ref());
        self.record_replacement(
            "replace_and_mark_text_in_range (composition)",
            range_utf16.as_ref(),
            &range,
            new_text,
        );

        let replacement_start = range.start;
        self.buffer.replace(range, new_text);
        self.buffer.marked_range = if new_text.is_empty() {
            None
        } else {
            Some(replacement_start..replacement_start + new_text.len())
        };

        if let Some(relative_selection) = new_selected_range_utf16 {
            let selection = utf16_range_to_utf8(new_text, &relative_selection);
            self.buffer.selection =
                replacement_start + selection.start..replacement_start + selection.end;
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        let range = utf16_range_to_utf8(&self.buffer.text, &range_utf16);
        Some(Bounds::from_corners(
            point(
                element_bounds.left() + line.x_for_index(range.start),
                element_bounds.top(),
            ),
            point(
                element_bounds.left() + line.x_for_index(range.end),
                element_bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let line = self.last_layout.as_ref()?;
        let index = line.index_for_x(point.x - bounds.left())?;
        Some(utf8_offset_to_utf16(&self.buffer.text, index))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.selection = utf16_range_to_utf8(&self.buffer.text, &range_utf16);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.text.encode_utf16().count())
    }
}

impl Render for InputHandlerProof {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("umark-low-level-input-proof")
            .key_context("UmarkLowLevelInputProof")
            .track_focus(&self.focus_handle(cx))
            .role(gpui::accesskit::Role::TextInput)
            .aria_label("Umark public GPUI input-handler proof")
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .h(px(38.))
            .px_2()
            .py_1()
            .border_1()
            .border_color(hsla(0., 0., 0.72, 1.))
            .rounded_md()
            .child(InputHandlerProofElement { input: cx.entity() })
    }
}

struct InputHandlerProofElement {
    input: Entity<InputHandlerProof>,
}

struct ProofPrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl IntoElement for InputHandlerProofElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for InputHandlerProofElement {
    type RequestLayoutState = ();
    type PrepaintState = ProofPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let text: gpui::SharedString = if input.buffer.text.is_empty() {
            "Type English or Chinese here".into()
        } else {
            input.buffer.text.clone().into()
        };
        let style = window.text_style();
        let base_run = TextRun {
            len: text.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = input.buffer.marked_range.as_ref().map_or_else(
            || vec![base_run.clone()],
            |marked| {
                [
                    TextRun {
                        len: marked.start,
                        ..base_run.clone()
                    },
                    TextRun {
                        len: marked.end.saturating_sub(marked.start),
                        underline: Some(UnderlineStyle {
                            color: Some(base_run.color),
                            thickness: px(1.),
                            wavy: false,
                        }),
                        ..base_run.clone()
                    },
                    TextRun {
                        len: text.len().saturating_sub(marked.end),
                        ..base_run.clone()
                    },
                ]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect()
            },
        );
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(text, font_size, &runs, None);

        let selection = input.buffer.selection.clone();
        let cursor_offset = input.cursor();
        let cursor_x = line.x_for_index(cursor_offset);
        let (selection_quad, cursor_quad) = if selection.is_empty() {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_x, bounds.top()),
                        size(px(1.5), bounds.size.height),
                    ),
                    hsla(0.61, 0.75, 0.48, 1.),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selection.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selection.end),
                            bounds.bottom(),
                        ),
                    ),
                    rgba(0x4f7cff40),
                )),
                None,
            )
        };

        ProofPrepaintState {
            line: Some(line),
            cursor: cursor_quad,
            selection: selection_quad,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection);
        }

        if let Some(line) = prepaint.line.take() {
            if let Err(error) = line.paint(
                bounds.origin,
                window.line_height(),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            ) {
                eprintln!("failed to paint the low-level GPUI input proof: {error:#}");
            }

            self.input.update(cx, |input, _| {
                input.last_layout = Some(line);
                input.last_bounds = Some(bounds);
            });
        }

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
    }
}

fn utf16_offset_to_utf8(text: &str, offset: usize) -> usize {
    let mut utf8_offset = 0;
    let mut utf16_offset = 0;
    for character in text.chars() {
        if utf16_offset >= offset {
            break;
        }
        utf16_offset += character.len_utf16();
        utf8_offset += character.len_utf8();
    }
    utf8_offset
}

fn utf8_offset_to_utf16(text: &str, offset: usize) -> usize {
    let clipped = clip_utf8_offset(text, offset);
    text[..clipped].encode_utf16().count()
}

fn utf16_range_to_utf8(text: &str, range: &Range<usize>) -> Range<usize> {
    let start = utf16_offset_to_utf8(text, range.start);
    let end = utf16_offset_to_utf8(text, range.end).max(start);
    start..end
}

fn utf8_range_to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let range = clipped_utf8_range(text, range.clone());
    utf8_offset_to_utf16(text, range.start)..utf8_offset_to_utf16(text, range.end)
}

fn clipped_utf8_range(text: &str, range: Range<usize>) -> Range<usize> {
    let start = clip_utf8_offset(text, range.start);
    let end = clip_utf8_offset(text, range.end).max(start);
    start..end
}

fn clip_utf8_offset(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset = offset.saturating_sub(1);
    }
    offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_ranges_map_to_owned_utf8_buffer_ranges() {
        let text = "A😀中";
        assert_eq!(utf16_range_to_utf8(text, &(1..3)), 1..5);
        assert_eq!(utf16_range_to_utf8(text, &(3..4)), 5..8);
        assert_eq!(utf8_range_to_utf16(text, &(1..5)), 1..3);
    }

    #[test]
    fn replacement_is_applied_to_the_owned_buffer() {
        let mut buffer = ProofBuffer::with_text("A😀中");
        let range = buffer.resolve_replacement_range(Some(&(1..3)));
        buffer.replace(range, "文");

        assert_eq!(buffer.text, "A文中");
        assert_eq!(buffer.selection, 4..4);
    }
}
