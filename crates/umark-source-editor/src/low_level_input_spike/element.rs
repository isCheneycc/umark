use gpui::{
    App, BorderStyle, Bounds, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, GlobalElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, PaintQuad, Pixels,
    Render, ShapedLine, StatefulInteractiveElement as _, Style, TextRun, UnderlineStyle, Window,
    div, fill, hsla, outline, point, prelude::*, px, relative, rgba,
};

use super::{
    EDITOR_VIEWPORT_HEIGHT, KEY_CONTEXT, LowLevelInputSpike, StoredLineLayout,
    geometry::{line_origin_y, range_bounds},
    offset::{Utf8Offset, Utf8Range},
    selection::SpikeSelection,
    trace::{ImeTraceEventKind, ImeTracePayload},
};

pub(super) struct LowLevelInputElement {
    input: Entity<LowLevelInputSpike>,
}

impl LowLevelInputElement {
    pub fn new(input: Entity<LowLevelInputSpike>) -> Self {
        Self { input }
    }
}

impl LowLevelInputSpike {
    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.trace_snapshot();
        let mut payload = ImeTracePayload {
            note: Some("Mouse caret update".to_string()),
            ..ImeTracePayload::default()
        };
        if let Some(offset) = self.caret_for_point(event.position) {
            self.last_ime_requested_range = None;
            payload.resolved_utf8_range = Some(Utf8Range {
                start: offset,
                end: offset,
            });
            if let Err(error) = self.buffer.set_caret(offset) {
                payload.note = Some(format!("Mouse caret rejected: {error}"));
                self.record_error("mouse caret", error);
            }
        }
        self.focus_handle.focus(window, cx);
        self.record_trace(ImeTraceEventKind::SelectionUpdated, before, payload);
        cx.notify();
    }
}

impl Render for LowLevelInputSpike {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("umark-low-level-input-spike")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .role(gpui::accesskit::Role::TextInput)
            .aria_label("Umark low-level GPUI input and owned Undo proof")
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .w_full()
            .h(EDITOR_VIEWPORT_HEIGHT)
            .p_2()
            .border_1()
            .border_color(hsla(0., 0., 0.68, 1.))
            .rounded_md()
            .bg(hsla(0., 0., 0.98, 1.))
            .overflow_hidden()
            .child(LowLevelInputElement::new(cx.entity()))
    }
}

pub(super) struct SpikePrepaintState {
    layouts: Vec<StoredLineLayout>,
    selection_quads: Vec<PaintQuad>,
    cursor_quad: Option<PaintQuad>,
    debug_caret_quad: Option<PaintQuad>,
    caret_bounds: Option<Bounds<Pixels>>,
}

impl IntoElement for LowLevelInputElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for LowLevelInputElement {
    type RequestLayoutState = ();
    type PrepaintState = SpikePrepaintState;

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
        style.size.height = relative(1.).into();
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
        let (text, selection, marked_range, scroll_offset, ime_requested_range) = {
            let input = self.input.read(cx);
            (
                input.buffer.text().to_string(),
                input.buffer.selection(),
                input.buffer.marked_range(),
                input.scroll_offset,
                input.last_ime_requested_range,
            )
        };
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let ranges = visual_line_ranges(&text);
        let mut layouts = Vec::with_capacity(ranges.len());
        let mut selection_quads = Vec::new();

        for (line_index, range) in ranges.into_iter().enumerate() {
            let line_text = text[range.as_std()].to_string();
            let shared: gpui::SharedString = line_text.clone().into();
            let base_run = TextRun {
                len: shared.len(),
                font: style.font(),
                color: style.color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let runs = marked_runs(base_run, range, marked_range);
            let line = window
                .text_system()
                .shape_line(shared, font_size, &runs, None);
            let origin = point(
                bounds.left(),
                line_origin_y(bounds.top(), line_height, line_index, scroll_offset),
            );

            add_selection_quad(
                &mut selection_quads,
                selection,
                range,
                &line,
                origin,
                line_height,
            );
            layouts.push(StoredLineLayout {
                range,
                line,
                origin,
                line_height,
            });
        }

        let cursor_bounds = selection
            .is_empty()
            .then(|| {
                range_bounds(
                    &layouts,
                    Utf8Range {
                        start: selection.head,
                        end: selection.head,
                    },
                )
            })
            .flatten();
        let cursor_quad = cursor_bounds.map(|caret| fill(caret, hsla(0.61, 0.75, 0.48, 1.)));
        let marker_range = ime_requested_range.unwrap_or(Utf8Range {
            start: selection.head,
            end: selection.head,
        });
        let caret_bounds = range_bounds(&layouts, marker_range);
        let debug_caret_quad = caret_bounds
            .map(|caret| outline(caret, hsla(0.02, 0.9, 0.55, 1.), BorderStyle::Dashed));

        SpikePrepaintState {
            layouts,
            selection_quads,
            cursor_quad,
            debug_caret_quad,
            caret_bounds,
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

        for quad in prepaint.selection_quads.drain(..) {
            window.paint_quad(quad);
        }
        for layout in &prepaint.layouts {
            if layout.origin.y + layout.line_height < bounds.top()
                || layout.origin.y > bounds.bottom()
            {
                continue;
            }
            if let Err(error) = layout.line.paint(
                layout.origin,
                layout.line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            ) {
                eprintln!("failed to paint Umark low-level input Spike line: {error:#}");
            }
        }
        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor_quad.take()
        {
            window.paint_quad(cursor);
        }
        if let Some(marker) = prepaint.debug_caret_quad.take()
            && marker.bounds.bottom() >= bounds.top()
            && marker.bounds.top() <= bounds.bottom()
        {
            window.paint_quad(marker);
        }

        let layouts = std::mem::take(&mut prepaint.layouts);
        let caret_bounds = prepaint.caret_bounds;
        let line_height = window.line_height();
        self.input.update(cx, |input, cx| {
            let previous_scroll = input.scroll_offset;
            input.last_layout = layouts;
            let line_count = input.last_layout.len();
            input.update_layout_metrics(bounds, line_count, line_height);
            input.last_caret_bounds = caret_bounds;
            if input.scroll_offset != previous_scroll {
                cx.notify();
            }
        });
    }
}

pub(super) fn visual_line_ranges(text: &str) -> Vec<Utf8Range> {
    let mut ranges = Vec::new();
    let mut start = 0;
    for (offset, character) in text.char_indices() {
        if character == '\n' {
            ranges.push(Utf8Range {
                start: Utf8Offset::new(start),
                end: Utf8Offset::new(offset),
            });
            start = offset + character.len_utf8();
        }
    }
    ranges.push(Utf8Range {
        start: Utf8Offset::new(start),
        end: Utf8Offset::new(text.len()),
    });
    ranges
}

fn marked_runs(base_run: TextRun, line: Utf8Range, marked: Option<Utf8Range>) -> Vec<TextRun> {
    let Some(marked) = marked else {
        return vec![base_run];
    };
    let start = marked.start.max(line.start).get() - line.start.get();
    let end = marked
        .end
        .min(line.end)
        .get()
        .saturating_sub(line.start.get());
    if start >= end {
        return vec![base_run];
    }

    [
        TextRun {
            len: start,
            ..base_run.clone()
        },
        TextRun {
            len: end - start,
            underline: Some(UnderlineStyle {
                color: Some(base_run.color),
                thickness: px(1.),
                wavy: false,
            }),
            ..base_run.clone()
        },
        TextRun {
            len: base_run.len.saturating_sub(end),
            ..base_run
        },
    ]
    .into_iter()
    .filter(|run| run.len > 0)
    .collect()
}

fn add_selection_quad(
    quads: &mut Vec<PaintQuad>,
    selection: SpikeSelection,
    line_range: Utf8Range,
    line: &ShapedLine,
    origin: gpui::Point<Pixels>,
    line_height: Pixels,
) {
    let selection = selection.ordered_range();
    let start = selection.start.max(line_range.start);
    let end = selection.end.min(line_range.end);
    if start >= end {
        return;
    }
    let local_start = start.get() - line_range.start.get();
    let local_end = end.get() - line_range.start.get();
    quads.push(fill(
        Bounds::from_corners(
            point(origin.x + line.x_for_index(local_start), origin.y),
            point(
                origin.x + line.x_for_index(local_end),
                origin.y + line_height,
            ),
        ),
        rgba(0x4f7cff40),
    ));
}
