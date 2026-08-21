//! The Source Editor's custom GPUI element: visible-line layout and native
//! text painting.
//!
//! Only the planned visible lines (plus overscan) are read from the document
//! and shaped each frame; nothing materializes the whole document. The same
//! shaped geometry paints the caret, selection, marked underline, and feeds
//! the IME candidate-window rectangle.

use gpui::{
    App, Bounds, Element, ElementId, ElementInputHandler, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, PaintQuad, Pixels, Style, TextRun, UnderlineStyle, Window, fill, point,
    px, relative,
};

use umark_document::{LineIndex, Utf8Offset};

use crate::editor::SourceEditor;
use crate::editor_state::LaidOutLine;
use crate::layout::{LayoutKey, VisibleLineRange, plan_visible_lines};
use crate::selection_geometry::{
    TEXT_INSET_X, caret_bounds, composition_underline_quad, current_line_bounds,
    find_layout_for_offset, local_offset_in_line, selection_quad_from_shaped,
};

/// One line's text captured before shaping.
struct LineText {
    line_index: usize,
    content_start_utf8: usize,
    content_end_utf8: usize,
    text: String,
}

/// Prepainted frame data consumed by `paint`.
pub(crate) struct EditorPrepaintState {
    /// Background quad.
    background: Option<PaintQuad>,
    /// Current-line highlight quad.
    current_line: Option<PaintQuad>,
    /// Selection quads.
    selection: Vec<PaintQuad>,
    /// Composition underline quads.
    marked_underline: Vec<PaintQuad>,
    /// Caret quad.
    caret: Option<PaintQuad>,
}

/// The custom element wrapping one [`SourceEditor`] entity.
pub(crate) struct SourceEditorElement {
    editor: gpui::Entity<SourceEditor>,
}

impl SourceEditorElement {
    pub(crate) fn new(editor: gpui::Entity<SourceEditor>) -> Self {
        Self { editor }
    }
}

struct FrameInputs {
    revision: umark_document::DocumentRevision,
    theme_id_hash: u64,
    font_size_points: f32,
    line_height: Pixels,
    scroll_offset: Pixels,
    focused: bool,
    head_utf8: usize,
    selection_collapsed: bool,
    selection_range: std::ops::Range<usize>,
    marked_range: Option<std::ops::Range<usize>>,
}

impl IntoElement for SourceEditorElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for SourceEditorElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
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
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Phase 1: snapshot every input that shapes this frame.
        let (palette, inputs, total_lines) = {
            let editor = self.editor.read(cx);
            let theme = &editor.state_ref().theme;
            let palette = crate::theme::EditorPalette::new(theme);
            let selection = editor.selection();
            let marked_range = editor.document().read(cx).composition().map(|composition| {
                let range = composition.current_range();
                range.start().get()..range.end().get()
            });
            (
                palette,
                FrameInputs {
                    revision: editor.observed_revision(cx),
                    theme_id_hash: hash_theme_id(&theme.id),
                    font_size_points: theme.typography.editor.text.size_points,
                    line_height: editor.state_ref().editor_line_height(),
                    scroll_offset: editor.scroll_offset(),
                    focused: editor.is_focused(window),
                    head_utf8: selection.head.offset.get(),
                    selection_collapsed: selection.is_collapsed(),
                    selection_range: selection.ordered_span().start().get()
                        ..selection.ordered_span().end().get(),
                    marked_range,
                },
                editor.document().read(cx).len_lines(),
            )
        };

        let planned = plan_visible_lines(
            inputs.scroll_offset,
            bounds.size.height,
            inputs.line_height,
            total_lines,
        );

        // Phase 2: read only the planned lines from the shared document.
        let line_texts = read_visible_lines(self.editor.read(cx).document().read(cx), &planned);

        // Phase 3: shape with caching and build frame geometry.
        let base_font = window.text_style().font().clone();
        let font_size_px = window.rem_size() * (inputs.font_size_points / 16.0);
        let mut laid_out: Vec<LaidOutLine> = Vec::with_capacity(line_texts.len());
        let mut selection_quads: Vec<PaintQuad> = Vec::new();
        let mut marked_underline: Vec<PaintQuad> = Vec::new();

        for line in line_texts {
            let key = LayoutKey::new(
                inputs.revision,
                line.line_index,
                inputs.font_size_points as u16,
                inputs.theme_id_hash,
            );
            let cached = self.editor.read(cx).state_ref().layout_cache.get(&key);
            let shaped = cached.unwrap_or_else(|| {
                let base_run = TextRun {
                    len: line.text.len(),
                    font: base_font.clone(),
                    color: palette.foreground,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let runs = inputs.marked_range.as_ref().and_then(|marked| {
                    marked_runs_for_line(
                        marked,
                        line.content_start_utf8,
                        line.content_end_utf8,
                        &line.text,
                        base_run.clone(),
                    )
                });
                let runs = runs.unwrap_or_else(|| vec![base_run]);
                window
                    .text_system()
                    .shape_line(line.text.clone().into(), font_size_px, &runs, None)
            });

            let origin_y = crate::selection_geometry::line_origin_y(
                bounds.origin.y,
                inputs.line_height,
                line.line_index,
                inputs.scroll_offset,
            );
            let laid = LaidOutLine {
                key,
                line_index: line.line_index,
                content_start_utf8: line.content_start_utf8,
                content_end_utf8: line.content_end_utf8,
                origin: point(bounds.origin.x, origin_y),
                line_height: inputs.line_height,
                shaped,
            };

            if inputs.selection_range.end > inputs.selection_range.start {
                let start = inputs.selection_range.start.max(laid.content_start_utf8);
                let end = inputs.selection_range.end.min(laid.content_end_utf8);
                if end > start
                    && let (Some(local_start), Some(local_end)) = (
                        local_offset_in_line(&laid, start),
                        local_offset_in_line(&laid, end),
                    )
                    && let Some(quad) = selection_quad_from_shaped(&laid, local_start, local_end)
                {
                    let color = if inputs.focused {
                        palette.selection_active
                    } else {
                        palette.selection_inactive
                    };
                    selection_quads.push(fill(quad, color));
                }
            }

            if let Some(marked) = &inputs.marked_range {
                let start = marked.start.max(laid.content_start_utf8);
                let end = marked.end.min(laid.content_end_utf8);
                if end > start
                    && let (Some(local_start), Some(local_end)) = (
                        local_offset_in_line(&laid, start),
                        local_offset_in_line(&laid, end),
                    )
                    && let Some(underline) =
                        composition_underline_quad(&laid, local_start, local_end)
                {
                    marked_underline.push(fill(underline, palette.composition_underline));
                }
            }

            self.editor.update(cx, |editor, _| {
                editor
                    .state_mut()
                    .layout_cache
                    .insert(key, laid.shaped.clone());
            });
            laid_out.push(laid);
        }

        // Phase 4: publish frame geometry for hit testing and IME bounds.
        self.editor.update(cx, |editor, _| {
            let state = editor.state_mut();
            state.last_layouts = laid_out.clone();
            state.visible_range = planned;
            state.last_layout_revision = inputs.revision;
            state.viewport_bounds = Some(bounds);
        });

        let current_line = inputs
            .focused
            .then(|| {
                find_layout_for_offset(&laid_out, inputs.head_utf8).map(|line| {
                    fill(
                        current_line_bounds(bounds.size.width, line),
                        palette.current_line,
                    )
                })
            })
            .flatten();
        let caret = inputs
            .focused
            .then(|| caret_bounds(&laid_out, inputs.head_utf8))
            .flatten()
            .filter(|_| inputs.selection_collapsed)
            .map(|caret_rect| fill(caret_rect, palette.caret));

        EditorPrepaintState {
            background: Some(fill(bounds, palette.background)),
            current_line,
            selection: selection_quads,
            marked_underline,
            caret,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.editor.read(cx).focus_handle();
        let element_bounds = self
            .editor
            .read(cx)
            .state_ref()
            .viewport_bounds
            .unwrap_or_default();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(element_bounds, self.editor.clone()),
            cx,
        );

        if let Some(background) = prepaint.background.take() {
            window.paint_quad(background);
        }
        if let Some(current_line) = prepaint.current_line.take() {
            window.paint_quad(current_line);
        }
        for quad in prepaint.selection.drain(..) {
            window.paint_quad(quad);
        }

        let layouts = self.editor.read(cx).state_ref().last_layouts.clone();
        for laid in &layouts {
            if let Err(error) = laid.shaped.paint(
                point(laid.origin.x + TEXT_INSET_X, laid.origin.y),
                laid.line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            ) {
                eprintln!("failed to paint a source editor line: {error:#}");
            }
        }

        for underline in prepaint.marked_underline.drain(..) {
            window.paint_quad(underline);
        }

        if focus_handle.is_focused(window)
            && let Some(caret) = prepaint.caret.take()
        {
            window.paint_quad(caret);
            let head = self.editor.read(cx).selection().head.offset.get();
            if let Some(caret_rect) = caret_bounds(&layouts, head) {
                self.editor.update(cx, |editor, _| {
                    editor.state_mut().caret_bounds = Some(caret_rect);
                });
            }
        }
    }
}

fn read_visible_lines(
    document: &umark_document::DocumentBuffer,
    planned: &VisibleLineRange,
) -> Vec<LineText> {
    let mut lines = Vec::with_capacity(planned.len());
    for line_index in planned.iter() {
        let index = LineIndex::new(line_index);
        let Ok(content_span) = document.line_content_span(index) else {
            continue;
        };
        let Ok(text) = document.slice_to_string(content_span) else {
            continue;
        };
        lines.push(LineText {
            line_index,
            content_start_utf8: content_span.start().get(),
            content_end_utf8: content_span.end().get(),
            text,
        });
    }
    lines
}

/// Builds decoration runs splitting one line around the marked span.
///
/// Returns `None` when the marked range does not intersect the line.
fn marked_runs_for_line(
    marked: &std::ops::Range<usize>,
    content_start_utf8: usize,
    content_end_utf8: usize,
    text: &str,
    base_run: TextRun,
) -> Option<Vec<TextRun>> {
    let start = marked.start.max(content_start_utf8);
    let end = marked.end.min(content_end_utf8);
    if end <= start {
        return None;
    }
    let local_start = start - content_start_utf8;
    let local_end = (end - content_start_utf8).min(text.len());
    if local_start >= text.len() {
        return None;
    }
    let underlined = TextRun {
        len: local_end - local_start,
        underline: Some(UnderlineStyle {
            color: Some(base_run.color),
            thickness: px(1.),
            wavy: false,
        }),
        ..base_run.clone()
    };
    let runs = vec![
        TextRun {
            len: local_start,
            ..base_run.clone()
        },
        underlined,
        TextRun {
            len: text.len().saturating_sub(local_end),
            ..base_run
        },
    ];
    Some(runs.into_iter().filter(|run| run.len > 0).collect())
}

fn hash_theme_id(id: &umark_theme::ThemeId) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut hasher);
    hasher.finish()
}

/// Hit-tests one click position into an absolute UTF-8 offset.
///
/// Returns `None` when no laid-out line covers the position yet.
#[must_use]
pub fn clicked_offset(editor: &SourceEditor, position: gpui::Point<Pixels>) -> Option<Utf8Offset> {
    let state = editor.state_ref();
    let viewport = state.viewport_bounds?;
    let layouts = &state.last_layouts;
    let total_lines = layouts.last().map_or(1, |last| last.line_index + 1);
    crate::selection_geometry::hit_test(
        layouts,
        viewport.origin,
        state.scroll_offset,
        state.editor_line_height(),
        total_lines,
        position,
    )
}
