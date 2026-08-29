//! Window-space geometry for renderer-neutral structured presentation plans.
//!
//! Planning and geometry resolution are deliberately separate. The planner
//! retains bounded Markdown semantics, while this adapter consumes only the
//! mounted shaped lines needed to place those semantics in the current frame.
//! It performs no document materialization, parsing, filesystem access, image
//! loading, or network access.

use core::fmt;

use gpui::{Bounds, Pixels};
use umark_document::SourceSpan;
use umark_render_model::{RenderNodeId, TableAlignment, TaskState};
use umark_theme::CodeBlockMetrics;

use crate::editor_state::{LaidOutRichBlock, LaidOutRichLine};
use crate::presentation::{
    CodeBlockPresentation, ImagePresentationRequest, ImagePresentationState, PresentationRect,
    QUOTE_CONTENT_INSET_X, RichPaletteToken, RichPresentationPrimitive,
    RichStructuredPresentationPlan,
};
use crate::selection_geometry::TEXT_INSET_X;
use crate::semantic_projection::{BoundedText, RawSemanticDescriptor};
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

const MIN_PAINT_EXTENT: f32 = 1.0;
const TABLE_TEXT_PADDING_X: f32 = 12.0;
const MAX_GEOMETRY_COORDINATE: f32 = 1_000_000_000.0;
const MAX_RESOLVED_TABLE_COLUMNS: usize = 128;
const MAX_RESOLVED_TABLE_ROWS: usize = 1_024;
const MAX_RESOLVED_TABLE_CELLS: usize = 4_096;
const CODE_BADGE_TEXT_GAP: f32 = 8.0;

/// A finite rectangle in window-space logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ResolvedPresentationRect {
    /// Window-space horizontal origin.
    pub x: f32,
    /// Window-space vertical origin.
    pub y: f32,
    /// Non-negative width.
    pub width: f32,
    /// Non-negative height.
    pub height: f32,
}

impl ResolvedPresentationRect {
    fn try_new(x: f32, y: f32, width: f32, height: f32) -> Result<Self, GeometryError> {
        if !coordinate_is_valid(x)
            || !coordinate_is_valid(y)
            || !extent_is_valid(width)
            || !extent_is_valid(height)
        {
            return Err(GeometryError::CoordinateOverflow);
        }
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }

    fn from_gpui(bounds: Bounds<Pixels>) -> Result<Self, GeometryError> {
        Self::try_new(
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        )
    }

    fn right(self) -> Result<f32, GeometryError> {
        checked_add(self.x, self.width)
    }

    fn bottom(self) -> Result<f32, GeometryError> {
        checked_add(self.y, self.height)
    }

    fn intersection(self, other: Self) -> Result<Option<Self>, GeometryError> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = self.right()?.min(other.right()?);
        let bottom = self.bottom()?.min(other.bottom()?);
        if right <= left || bottom <= top {
            Ok(None)
        } else {
            Ok(Some(Self::try_new(left, top, right - left, bottom - top)?))
        }
    }
}

/// Paint bounds together with the viewport clip resolved for the current frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedPaintBounds {
    /// Complete window-space primitive bounds, which may extend offscreen.
    pub bounds: ResolvedPresentationRect,
    /// Stable viewport clip that the painter must apply.
    pub viewport_clip: ResolvedPresentationRect,
    /// Visible intersection. `None` means the primitive is fully clipped.
    pub visible_bounds: Option<ResolvedPresentationRect>,
}

impl ResolvedPaintBounds {
    fn try_new(
        bounds: ResolvedPresentationRect,
        viewport_clip: ResolvedPresentationRect,
    ) -> Result<Self, GeometryError> {
        Ok(Self {
            bounds,
            viewport_clip,
            visible_bounds: bounds.intersection(viewport_clip)?,
        })
    }
}

/// A resolved quote rule whose vertical extent follows only its semantic lines.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedQuoteBar {
    /// Exact source identity.
    pub source_span: SourceSpan,
    /// Zero-based quote nesting level.
    pub nesting_level: u32,
    /// Rule geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// Semantic color token.
    pub color: RichPaletteToken,
    /// Rounded outer-container geometry, present only for the outer quote level.
    pub container_paint: Option<ResolvedPaintBounds>,
    /// Container background token.
    pub container_background: RichPaletteToken,
    /// Container border token.
    pub container_border: RichPaletteToken,
    /// Container border width.
    pub container_border_width: f32,
    /// Container corner radius.
    pub container_corner_radius: f32,
}

/// A resolved fenced-code language badge.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedCodeBadge {
    /// Bounded language label.
    pub label: BoundedText,
    /// Badge geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// Text palette token.
    pub text: RichPaletteToken,
    /// Background palette token.
    pub background: RichPaletteToken,
}

/// Resolved fenced-code chrome.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedCodeBlock {
    /// Exact canonical source range.
    pub source_span: SourceSpan,
    /// Exact block-local visual body range.
    pub visual_range: VisualRange<VisualUtf8Offset>,
    /// Chrome geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// Background palette token.
    pub background: RichPaletteToken,
    /// Border palette token.
    pub border: RichPaletteToken,
    /// Code text palette token.
    pub text: RichPaletteToken,
    /// Border width.
    pub border_width: f32,
    /// Corner radius.
    pub corner_radius: f32,
    /// Shared renderer-neutral box geometry.
    pub layout: CodeBlockMetrics,
    /// Optional language badge kept inside the resolved code bounds.
    pub language_badge: Option<ResolvedCodeBadge>,
}

/// A resolved thematic divider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedThematicBreak {
    /// Exact marker source range.
    pub source_span: SourceSpan,
    /// Divider geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// Divider palette token.
    pub color: RichPaletteToken,
}

/// One resolved table cell, including native text-alignment geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedTableCell {
    /// Accepted semantic identity.
    pub node_id: RenderNodeId,
    /// Exact canonical source range.
    pub source_span: SourceSpan,
    /// Zero-based row.
    pub row: usize,
    /// Zero-based column.
    pub column: usize,
    /// Whether this cell belongs to the header row.
    pub header: bool,
    /// Declared Markdown alignment.
    pub alignment: TableAlignment,
    /// Bounded cell text.
    pub text: BoundedText,
    /// Cell background/border clip geometry.
    pub paint: ResolvedPaintBounds,
    /// Window-space text origin before GPUI alignment is applied.
    pub text_origin_x: f32,
    /// Window-space vertical text origin.
    pub text_origin_y: f32,
    /// Width supplied to the painter for center/right alignment.
    pub text_align_width: f32,
    /// Text palette token.
    pub text_color: RichPaletteToken,
    /// Optional semantic row background.
    pub background: Option<RichPaletteToken>,
}

/// Axis of one native table grid stroke.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResolvedGridAxis {
    /// Horizontal row boundary.
    Horizontal,
    /// Vertical column boundary.
    Vertical,
}

/// One table grid stroke.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedTableGridLine {
    /// Stroke orientation.
    pub axis: ResolvedGridAxis,
    /// Stroke geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// Grid palette token.
    pub color: RichPaletteToken,
}

/// A resolved native table that scrolls horizontally beneath a stable clip.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedTable {
    /// Exact canonical table range.
    pub source_span: SourceSpan,
    /// Intrinsic table extent after horizontal scrolling.
    pub paint: ResolvedPaintBounds,
    /// Row-major cells.
    pub cells: Vec<ResolvedTableCell>,
    /// Bounded row/column grid strokes.
    pub grid_lines: Vec<ResolvedTableGridLine>,
    /// Grid stroke width.
    pub grid_width: f32,
}

/// A resolved inert raw-source card.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedRawCard {
    /// Exact canonical raw range.
    pub source_span: SourceSpan,
    /// Card geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// Bounded inert descriptor.
    pub descriptor: RawSemanticDescriptor,
    /// Text palette token.
    pub text: RichPaletteToken,
    /// Background palette token.
    pub background: RichPaletteToken,
    /// Border palette token.
    pub border: RichPaletteToken,
}

/// A resolved atomic image placeholder.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedImage {
    /// Exact resource-lane identity.
    pub request: ImagePresentationRequest,
    /// Current resource state; no image bytes or handles are retained here.
    pub state: ImagePresentationState,
    /// Placeholder geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// Placeholder palette token.
    pub color: RichPaletteToken,
}

/// A resolved atomic task checkbox hit target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedTaskControl {
    /// Semantic list-item identity.
    pub node_id: RenderNodeId,
    /// Exact task marker source range.
    pub source_span: SourceSpan,
    /// Checked state.
    pub state: TaskState,
    /// Square control geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// State-specific palette token.
    pub color: RichPaletteToken,
}

/// A resolved native unordered-list circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedListBullet {
    /// Exact canonical list-marker source range.
    pub source_span: SourceSpan,
    /// Circular marker geometry and clip.
    pub paint: ResolvedPaintBounds,
    /// Marker palette token.
    pub color: RichPaletteToken,
}

/// A paint-ready structured primitive.
#[derive(Clone, Debug, PartialEq)]
pub enum ResolvedPresentationPrimitive {
    /// Quote nesting rule.
    QuoteBar(ResolvedQuoteBar),
    /// Fenced-code chrome.
    CodeBlock(ResolvedCodeBlock),
    /// Thematic divider.
    ThematicBreak(ResolvedThematicBreak),
    /// Native read-only table.
    Table(ResolvedTable),
    /// Inert raw-source card.
    RawCard(ResolvedRawCard),
    /// Atomic image placeholder.
    Image(ResolvedImage),
    /// Atomic task checkbox.
    TaskControl(ResolvedTaskControl),
    /// Native unordered-list circle.
    ListBullet(ResolvedListBullet),
}

/// Paint-ready geometry for one mounted structured block.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedStructuredPresentation {
    /// Projected block index.
    pub block_index: usize,
    /// Stable viewport clip shared by every primitive.
    pub viewport_clip: ResolvedPresentationRect,
    /// Bounded paint primitives in planner order.
    pub primitives: Vec<ResolvedPresentationPrimitive>,
}

/// Geometry-resolution failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GeometryError {
    /// The viewport is empty or contains non-finite geometry.
    InvalidViewport,
    /// Horizontal scroll must be finite and non-negative.
    InvalidHorizontalScroll,
    /// The presentation plan and mounted block have different identities.
    PlanLayoutMismatch,
    /// A visual range did not fit the mounted block's shaped lines.
    VisualRangeOutsideLayout {
        /// Block-local range start.
        start: usize,
        /// Block-local range end.
        end: usize,
    },
    /// Mounted line geometry was non-finite or internally reversed.
    InvalidLayoutGeometry,
    /// The native table plan was non-rectangular or exceeded bounded limits.
    InvalidTableGeometry,
    /// A checked coordinate operation overflowed the bounded representation.
    CoordinateOverflow,
}

impl fmt::Display for GeometryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidViewport => {
                formatter.write_str("structured viewport must be finite and non-empty")
            }
            Self::InvalidHorizontalScroll => {
                formatter.write_str("structured horizontal scroll must be finite and non-negative")
            }
            Self::PlanLayoutMismatch => {
                formatter.write_str("structured presentation plan does not match mounted block")
            }
            Self::VisualRangeOutsideLayout { start, end } => write!(
                formatter,
                "block-local visual range [{start}, {end}) is outside mounted shaped geometry"
            ),
            Self::InvalidLayoutGeometry => {
                formatter.write_str("mounted structured layout contains invalid geometry")
            }
            Self::InvalidTableGeometry => {
                formatter.write_str("native table geometry is malformed or exceeds its bound")
            }
            Self::CoordinateOverflow => {
                formatter.write_str("structured window-space coordinate exceeded its bound")
            }
        }
    }
}

impl std::error::Error for GeometryError {}

/// Resolves one bounded presentation plan against mounted shaped geometry.
///
/// `visual_range` values in the plan are block-local UTF-8 coordinates. The
/// adapter converts them to the mounted block's global coordinates using
/// checked arithmetic, then derives exact vertical bounds from the touched
/// shaped lines. Table cells use `horizontal_scroll` beneath the unchanged
/// viewport clip. Other line-attached primitives use the shaped line origins,
/// which are already authoritative for hit testing, selection, and IME.
pub fn resolve_structured_presentation(
    plan: &RichStructuredPresentationPlan,
    layout: &LaidOutRichBlock,
    viewport: Bounds<Pixels>,
    horizontal_scroll: Pixels,
) -> Result<ResolvedStructuredPresentation, GeometryError> {
    if plan.block_index != layout.block_index || plan.source_span != layout.source_span {
        return Err(GeometryError::PlanLayoutMismatch);
    }
    let viewport_clip = ResolvedPresentationRect::from_gpui(viewport)
        .map_err(|_| GeometryError::InvalidViewport)?;
    if viewport_clip.width <= 0.0 || viewport_clip.height <= 0.0 {
        return Err(GeometryError::InvalidViewport);
    }
    let horizontal_scroll = f32::from(horizontal_scroll);
    if !horizontal_scroll.is_finite() || horizontal_scroll < 0.0 {
        return Err(GeometryError::InvalidHorizontalScroll);
    }
    validate_layout(layout)?;

    let mut primitives = Vec::with_capacity(plan.primitives.len());
    for primitive in &plan.primitives {
        primitives.push(resolve_primitive(
            primitive,
            layout,
            viewport_clip,
            horizontal_scroll,
        )?);
    }
    Ok(ResolvedStructuredPresentation {
        block_index: plan.block_index,
        viewport_clip,
        primitives,
    })
}

/// Reserves stable vertical chrome required by mounted structured primitives.
///
/// A resting fenced-code block reserves the exact configured top and bottom
/// padding around its content. When focused source syntax exposes the fences,
/// the opening and closing rows become those same padding bands. Resting and
/// focused code therefore share one outer box and do not move following text.
/// Language badges overlay the first content row and never allocate a header.
pub fn apply_structured_layout_insets(
    plan: &RichStructuredPresentationPlan,
    layout: &mut LaidOutRichBlock,
) -> Result<(), GeometryError> {
    if plan.block_index != layout.block_index || plan.source_span != layout.source_span {
        return Err(GeometryError::PlanLayoutMismatch);
    }
    validate_layout(layout)?;

    let quote_containers = plan
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            RichPresentationPrimitive::QuoteBar(quote) if quote.draws_container => Some(quote),
            _ => None,
        })
        .collect::<Vec<_>>();
    if quote_containers.len() > 1 {
        return Err(GeometryError::InvalidLayoutGeometry);
    }
    if let Some(quote) = quote_containers.first().copied() {
        let padding_y = quote.container_padding_y.get();
        if !extent_is_valid(padding_y) {
            return Err(GeometryError::InvalidLayoutGeometry);
        }
        let (first_touched, last_touched) = touched_line_range(layout, quote.visual_range)?;
        for line in &mut layout.lines[first_touched..=last_touched] {
            line.origin.y += gpui::px(padding_y);
            line.text_inset_x += gpui::px(QUOTE_CONTENT_INSET_X);
        }
        let total_padding = checked_add(padding_y, padding_y)?;
        for line in &mut layout.lines[last_touched.saturating_add(1)..] {
            line.origin.y += gpui::px(total_padding);
        }
        layout.height += gpui::px(total_padding);
    }

    let mut code_blocks = plan
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            RichPresentationPrimitive::CodeBlock(code) => Some(code),
            _ => None,
        })
        .collect::<Vec<_>>();
    code_blocks.sort_by_key(|code| (code.visual_range.start(), code.visual_range.end()));

    let mut height_delta = 0.0_f32;
    for code in code_blocks {
        if !extent_is_valid(code.layout.padding_top)
            || !extent_is_valid(code.layout.padding_bottom)
            || !extent_is_valid(code.layout.outer_margin_x)
            || !extent_is_valid(code.layout.padding_x)
        {
            return Err(GeometryError::InvalidLayoutGeometry);
        }
        let (first_touched, last_touched) = touched_line_range(layout, code.visual_range)?;
        let text_inset = checked_add(
            checked_add(code.layout.outer_margin_x, code.parent_indent_x)?,
            code.layout.padding_x,
        )?;
        for line in &mut layout.lines[first_touched..=last_touched] {
            line.text_inset_x = gpui::px(text_inset);
        }

        let code_delta = if code.syntax_fences_visible {
            if first_touched >= last_touched
                || code.layout.padding_top <= 0.0
                || code.layout.padding_bottom <= 0.0
            {
                return Err(GeometryError::InvalidLayoutGeometry);
            }

            let opening_delta = checked_sub(
                code.layout.padding_top,
                f32::from(layout.lines[first_touched].height),
            )?;
            layout.lines[first_touched].height = gpui::px(code.layout.padding_top);
            for line in &mut layout.lines[first_touched.saturating_add(1)..] {
                line.origin.y += gpui::px(opening_delta);
            }

            let closing_delta = checked_sub(
                code.layout.padding_bottom,
                f32::from(layout.lines[last_touched].height),
            )?;
            layout.lines[last_touched].height = gpui::px(code.layout.padding_bottom);
            for line in &mut layout.lines[last_touched.saturating_add(1)..] {
                line.origin.y += gpui::px(closing_delta);
            }
            checked_add(opening_delta, closing_delta)?
        } else {
            for line in &mut layout.lines[first_touched..=last_touched] {
                line.origin.y += gpui::px(code.layout.padding_top);
            }
            let total_padding = checked_add(code.layout.padding_top, code.layout.padding_bottom)?;
            for line in &mut layout.lines[last_touched.saturating_add(1)..] {
                line.origin.y += gpui::px(total_padding);
            }

            // The resting projection retains one unpainted logical fence row
            // in its base block height. Replace that row with the real padding
            // bands instead of stacking padding on top of phantom geometry.
            checked_sub(total_padding, code.line_height.get())?
        };
        height_delta = checked_add(height_delta, code_delta)?;
    }
    let resolved_height = checked_add(f32::from(layout.height), height_delta)?;
    if !extent_is_valid(resolved_height) || resolved_height <= 0.0 {
        return Err(GeometryError::InvalidLayoutGeometry);
    }
    layout.height = gpui::px(resolved_height);
    validate_layout(layout)
}

/// Installs final fenced-code clipping and pointer bounds on the exact shaped
/// lines used by paint, caret, selection, hit testing, and IME.
pub fn apply_resolved_code_line_bounds(
    resolved: &ResolvedStructuredPresentation,
    layout: &mut LaidOutRichBlock,
) -> Result<(), GeometryError> {
    if resolved.block_index != layout.block_index {
        return Err(GeometryError::PlanLayoutMismatch);
    }
    for primitive in &resolved.primitives {
        let ResolvedPresentationPrimitive::CodeBlock(code) = primitive else {
            continue;
        };
        let (first, last) = touched_line_range(layout, code.visual_range)?;
        let bounds = code.paint.bounds;
        let inner_left = checked_add(bounds.x, code.layout.padding_x)?;
        let inner_right = checked_sub(bounds.right()?, code.layout.padding_x)?;
        if inner_right <= inner_left {
            return Err(GeometryError::InvalidLayoutGeometry);
        }
        let interaction = Bounds::new(
            gpui::point(gpui::px(bounds.x), gpui::px(bounds.y)),
            gpui::size(gpui::px(bounds.width), gpui::px(bounds.height)),
        );
        for (line_index, line) in layout.lines[first..=last].iter_mut().enumerate() {
            let line_right = if line_index == 0 {
                code.language_badge.as_ref().map_or(inner_right, |badge| {
                    (badge.paint.bounds.x - CODE_BADGE_TEXT_GAP).min(inner_right)
                })
            } else {
                inner_right
            };
            if line_right <= inner_left {
                return Err(GeometryError::InvalidLayoutGeometry);
            }
            line.interaction_bounds = Some(interaction);
            line.text_clip_bounds = Some(Bounds::new(
                gpui::point(gpui::px(inner_left), line.origin.y),
                gpui::size(gpui::px(line_right - inner_left), line.height),
            ));
        }
    }
    Ok(())
}

pub(crate) fn touched_line_range(
    layout: &LaidOutRichBlock,
    range: VisualRange<VisualUtf8Offset>,
) -> Result<(usize, usize), GeometryError> {
    let global_start = layout
        .visual_utf8_start
        .get()
        .checked_add(range.start().get())
        .ok_or(GeometryError::CoordinateOverflow)?;
    let global_end = layout
        .visual_utf8_start
        .get()
        .checked_add(range.end().get())
        .ok_or(GeometryError::CoordinateOverflow)?;
    let available_end = layout
        .lines
        .last()
        .and_then(line_content_end)
        .ok_or(GeometryError::InvalidLayoutGeometry)?;
    if global_start > available_end || global_end > available_end || global_end < global_start {
        return Err(GeometryError::VisualRangeOutsideLayout {
            start: range.start().get(),
            end: range.end().get(),
        });
    }
    let mut first = None;
    let mut last = None;
    for (index, line) in layout.lines.iter().enumerate() {
        let line_start = line.visual_utf8_start.get();
        let content_end = line_content_end(line).ok_or(GeometryError::InvalidLayoutGeometry)?;
        let ownership_end = layout
            .lines
            .get(index.saturating_add(1))
            .map_or(content_end, |next| next.visual_utf8_start.get());
        let touches = if global_start == global_end {
            line_start <= global_start && global_start <= ownership_end
        } else {
            global_start < ownership_end && global_end > line_start
        };
        if touches {
            first.get_or_insert(index);
            last = Some(index);
        }
    }
    first
        .zip(last)
        .ok_or(GeometryError::VisualRangeOutsideLayout {
            start: range.start().get(),
            end: range.end().get(),
        })
}

fn resolve_primitive(
    primitive: &RichPresentationPrimitive,
    layout: &LaidOutRichBlock,
    viewport: ResolvedPresentationRect,
    horizontal_scroll: f32,
) -> Result<ResolvedPresentationPrimitive, GeometryError> {
    match primitive {
        RichPresentationPrimitive::QuoteBar(bar) => {
            let range = resolve_visual_range(layout, bar.visual_range)?;
            let x = checked_add(
                viewport.x,
                checked_add(f32::from(TEXT_INSET_X), bar.x.get())?,
            )?;
            let bounds = ResolvedPresentationRect::try_new(
                x,
                range.top,
                bar.width.get(),
                range.bottom - range.top,
            )?;
            let container_paint = if bar.draws_container {
                let margin = bar.container_outer_margin_x.get();
                let padding_y = bar.container_padding_y.get();
                let x = checked_add(viewport.x, margin)?;
                let right = checked_sub(viewport.right()?, margin)?;
                let top = checked_sub(range.top, padding_y)?;
                let container = ResolvedPresentationRect::try_new(
                    x,
                    top,
                    checked_sub(right, x)?,
                    checked_add(range.bottom - range.top, checked_add(padding_y, padding_y)?)?,
                )?;
                Some(ResolvedPaintBounds::try_new(container, viewport)?)
            } else {
                None
            };
            Ok(ResolvedPresentationPrimitive::QuoteBar(ResolvedQuoteBar {
                source_span: bar.source_span,
                nesting_level: bar.nesting_level,
                paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
                color: bar.color,
                container_paint,
                container_background: bar.container_background,
                container_border: bar.container_border,
                container_border_width: bar.container_border_width.get(),
                container_corner_radius: bar.container_corner_radius.get(),
            }))
        }
        RichPresentationPrimitive::CodeBlock(code) => {
            let range = resolve_visual_range(layout, code.visual_range)?;
            let minimum_x = checked_add(
                checked_add(viewport.x, code.layout.outer_margin_x)?,
                code.parent_indent_x,
            )?;
            let content_x = checked_sub(range.left, code.layout.padding_x)?;
            let x = minimum_x.max(content_x);
            let right = checked_sub(viewport.right()?, code.layout.outer_margin_x)?;
            let width = checked_sub(right, x)?.max(MIN_PAINT_EXTENT);
            let (before, after) = code_chrome_insets(code);
            let chrome_top = checked_sub(range.top, before)?;
            let bounds = ResolvedPresentationRect::try_new(
                x,
                chrome_top,
                width,
                checked_add(checked_add(range.bottom - range.top, before)?, after)?
                    .max(MIN_PAINT_EXTENT),
            )?;
            let language_badge = code
                .language_badge
                .as_ref()
                .map(|badge| {
                    let desired_x = checked_sub(
                        checked_sub(bounds.right()?, code.layout.badge_right)?,
                        badge.bounds.width,
                    )?
                    .max(bounds.x);
                    let badge_bounds = ResolvedPresentationRect::try_new(
                        desired_x,
                        checked_add(chrome_top, code.layout.badge_top)?,
                        badge.bounds.width.min(bounds.width),
                        badge.bounds.height,
                    )?;
                    Ok(ResolvedCodeBadge {
                        label: badge.label.clone(),
                        paint: ResolvedPaintBounds::try_new(badge_bounds, viewport)?,
                        text: badge.text,
                        background: badge.background,
                    })
                })
                .transpose()?;
            Ok(ResolvedPresentationPrimitive::CodeBlock(
                ResolvedCodeBlock {
                    source_span: code.source_span,
                    visual_range: code.visual_range,
                    paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
                    background: code.background,
                    border: code.border,
                    text: code.text,
                    border_width: code.border_width,
                    corner_radius: code.corner_radius,
                    layout: code.layout,
                    language_badge,
                },
            ))
        }
        RichPresentationPrimitive::ThematicBreak(divider) => {
            let bounds = translate_rect(divider.bounds, viewport.x, f32::from(layout.origin.y))?;
            Ok(ResolvedPresentationPrimitive::ThematicBreak(
                ResolvedThematicBreak {
                    source_span: divider.source_span,
                    paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
                    color: divider.color,
                },
            ))
        }
        RichPresentationPrimitive::Table(table) => Ok(ResolvedPresentationPrimitive::Table(
            resolve_table(table, layout, viewport, horizontal_scroll)?,
        )),
        RichPresentationPrimitive::RawCard(card) => {
            let bounds = translate_rect(card.bounds, viewport.x, f32::from(layout.origin.y))?;
            Ok(ResolvedPresentationPrimitive::RawCard(ResolvedRawCard {
                source_span: card.source_span,
                paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
                descriptor: card.descriptor.clone(),
                text: card.text,
                background: card.background,
                border: card.border,
            }))
        }
        RichPresentationPrimitive::Image(image) => {
            let range = resolve_visual_range(layout, image.visual_range)?;
            let available_end = layout
                .lines
                .last()
                .and_then(line_content_end)
                .ok_or(GeometryError::InvalidLayoutGeometry)?;
            let local_available_end = available_end
                .checked_sub(layout.visual_utf8_start.get())
                .ok_or(GeometryError::InvalidLayoutGeometry)?;
            let standalone = image.visual_range.start().get() == 0
                && image.visual_range.end().get() == local_available_end;
            let (width, height) = if standalone {
                (
                    (viewport.right()? - range.left)
                        .max(MIN_PAINT_EXTENT)
                        .min(viewport.width),
                    image.preferred_height.get(),
                )
            } else {
                (
                    (range.right - range.left).max(MIN_PAINT_EXTENT),
                    (range.bottom - range.top).max(MIN_PAINT_EXTENT),
                )
            };
            let bounds = ResolvedPresentationRect::try_new(
                range.left.max(viewport.x),
                range.top,
                width,
                height,
            )?;
            Ok(ResolvedPresentationPrimitive::Image(ResolvedImage {
                request: image.request.clone(),
                state: image.state.clone(),
                paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
                color: image.color,
            }))
        }
        RichPresentationPrimitive::TaskControl(control) => {
            let range = resolve_visual_range(layout, control.visual_range)?;
            let size = control.size.get();
            let y = range.top + ((range.bottom - range.top - size) / 2.0).max(0.0);
            let bounds = ResolvedPresentationRect::try_new(range.left, y, size, size)?;
            Ok(ResolvedPresentationPrimitive::TaskControl(
                ResolvedTaskControl {
                    node_id: control.node_id,
                    source_span: control.source_span,
                    state: control.state,
                    paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
                    color: control.color,
                },
            ))
        }
        RichPresentationPrimitive::ListBullet(bullet) => {
            let range = resolve_visual_range(layout, bullet.visual_range)?;
            let diameter = bullet.diameter.get();
            let y = range.top + ((range.bottom - range.top - diameter) / 2.0).max(0.0);
            let bounds =
                ResolvedPresentationRect::try_new(range.left + 1.0, y, diameter, diameter)?;
            Ok(ResolvedPresentationPrimitive::ListBullet(
                ResolvedListBullet {
                    source_span: bullet.source_span,
                    paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
                    color: bullet.color,
                },
            ))
        }
    }
}

fn code_chrome_insets(code: &CodeBlockPresentation) -> (f32, f32) {
    if code.syntax_fences_visible {
        (0.0, 0.0)
    } else {
        (code.layout.padding_top, code.layout.padding_bottom)
    }
}

fn resolve_table(
    table: &crate::presentation::TablePresentation,
    layout: &LaidOutRichBlock,
    viewport: ResolvedPresentationRect,
    horizontal_scroll: f32,
) -> Result<ResolvedTable, GeometryError> {
    let columns = table.column_widths.len();
    if columns == 0 || columns > MAX_RESOLVED_TABLE_COLUMNS || table.cells.is_empty() {
        return Err(GeometryError::InvalidTableGeometry);
    }
    let rows = table
        .cells
        .iter()
        .map(|cell| cell.row)
        .max()
        .and_then(|row| row.checked_add(1))
        .ok_or(GeometryError::InvalidTableGeometry)?;
    let expected = rows
        .checked_mul(columns)
        .ok_or(GeometryError::InvalidTableGeometry)?;
    if rows > MAX_RESOLVED_TABLE_ROWS
        || expected > MAX_RESOLVED_TABLE_CELLS
        || table.cells.len() != expected
        || !extent_is_valid(table.grid_width)
        || table.grid_width <= 0.0
    {
        return Err(GeometryError::InvalidTableGeometry);
    }
    let table_x = checked_sub(viewport.x, horizontal_scroll)?;
    let table_y = f32::from(layout.origin.y);
    let table_bounds = translate_rect(table.bounds, table_x, table_y)?;
    let mut occupied = vec![false; expected];
    let mut cells = Vec::with_capacity(expected);
    for cell in &table.cells {
        let slot = cell
            .row
            .checked_mul(columns)
            .and_then(|base| base.checked_add(cell.column))
            .ok_or(GeometryError::InvalidTableGeometry)?;
        if cell.column >= columns || occupied.get(slot).copied() != Some(false) {
            return Err(GeometryError::InvalidTableGeometry);
        }
        occupied[slot] = true;
        let bounds = translate_rect(cell.bounds, table_x, table_y)?;
        let text_origin_x = checked_add(bounds.x, TABLE_TEXT_PADDING_X)?;
        let text_align_width = (bounds.width - TABLE_TEXT_PADDING_X * 2.0).max(0.0);
        cells.push(ResolvedTableCell {
            node_id: cell.node_id,
            source_span: cell.source_span,
            row: cell.row,
            column: cell.column,
            header: cell.header,
            alignment: cell.alignment,
            text: cell.text.clone(),
            paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
            text_origin_x,
            text_origin_y: bounds.y,
            text_align_width,
            text_color: cell.text_color,
            background: cell.background,
        });
    }
    if occupied.iter().any(|occupied| !occupied) {
        return Err(GeometryError::InvalidTableGeometry);
    }
    cells.sort_by_key(|cell| (cell.row, cell.column));

    let mut grid_lines = Vec::with_capacity(columns.saturating_add(rows).saturating_add(2));
    let mut x = table_bounds.x;
    push_grid_line(
        &mut grid_lines,
        ResolvedGridAxis::Vertical,
        ResolvedPresentationRect::try_new(
            x,
            table_bounds.y,
            table.grid_width,
            table_bounds.height,
        )?,
        viewport,
        table.grid,
    )?;
    for width in &table.column_widths {
        if !extent_is_valid(*width) || *width <= 0.0 {
            return Err(GeometryError::InvalidTableGeometry);
        }
        x = checked_add(x, checked_add(*width, table.grid_width)?)?;
        push_grid_line(
            &mut grid_lines,
            ResolvedGridAxis::Vertical,
            ResolvedPresentationRect::try_new(
                x - table.grid_width,
                table_bounds.y,
                table.grid_width,
                table_bounds.height,
            )?,
            viewport,
            table.grid,
        )?;
    }
    let mut y = table_bounds.y;
    for _ in 0..=rows {
        push_grid_line(
            &mut grid_lines,
            ResolvedGridAxis::Horizontal,
            ResolvedPresentationRect::try_new(
                table_bounds.x,
                y,
                table_bounds.width,
                table.grid_width,
            )?,
            viewport,
            table.grid,
        )?;
        y = checked_add(y, table.row_height)?;
    }

    Ok(ResolvedTable {
        source_span: table.source_span,
        paint: ResolvedPaintBounds::try_new(table_bounds, viewport)?,
        cells,
        grid_lines,
        grid_width: table.grid_width,
    })
}

fn push_grid_line(
    lines: &mut Vec<ResolvedTableGridLine>,
    axis: ResolvedGridAxis,
    bounds: ResolvedPresentationRect,
    viewport: ResolvedPresentationRect,
    color: RichPaletteToken,
) -> Result<(), GeometryError> {
    lines.push(ResolvedTableGridLine {
        axis,
        paint: ResolvedPaintBounds::try_new(bounds, viewport)?,
        color,
    });
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ResolvedVisualRange {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

fn resolve_visual_range(
    layout: &LaidOutRichBlock,
    local: VisualRange<VisualUtf8Offset>,
) -> Result<ResolvedVisualRange, GeometryError> {
    let global_start = layout
        .visual_utf8_start
        .get()
        .checked_add(local.start().get())
        .ok_or(GeometryError::CoordinateOverflow)?;
    let global_end = layout
        .visual_utf8_start
        .get()
        .checked_add(local.end().get())
        .ok_or(GeometryError::CoordinateOverflow)?;
    let available_end = layout
        .lines
        .last()
        .and_then(line_content_end)
        .ok_or(GeometryError::InvalidLayoutGeometry)?;
    if global_start > available_end || global_end > available_end || global_end < global_start {
        return Err(GeometryError::VisualRangeOutsideLayout {
            start: local.start().get(),
            end: local.end().get(),
        });
    }

    let mut left: Option<f32> = None;
    let mut right: Option<f32> = None;
    let mut top: Option<f32> = None;
    let mut bottom: Option<f32> = None;
    for (index, line) in layout.lines.iter().enumerate() {
        let line_start = line.visual_utf8_start.get();
        let content_end = line_content_end(line).ok_or(GeometryError::InvalidLayoutGeometry)?;
        let ownership_end = layout
            .lines
            .get(index.saturating_add(1))
            .map_or(content_end, |next| next.visual_utf8_start.get());
        let touches = if global_start == global_end {
            line_start <= global_start && global_start <= ownership_end
        } else {
            global_start < ownership_end && global_end > line_start
        };
        if !touches {
            continue;
        }
        let local_start = global_start.max(line_start).min(content_end) - line_start;
        let local_end = global_end.min(content_end).max(line_start) - line_start;
        let x_index = if local_end > local_start {
            local_start
        } else {
            local_start.min(line.boundaries.len_utf8())
        };
        if line.boundaries.utf8_to_utf16(x_index).is_none()
            || line.boundaries.utf8_to_utf16(local_end).is_none()
        {
            return Err(GeometryError::InvalidLayoutGeometry);
        }
        let line_left = checked_add(
            checked_add(f32::from(line.origin.x), f32::from(line.text_inset_x))?,
            f32::from(line.shaped.x_for_index(x_index)),
        )?;
        let line_right = checked_add(
            checked_add(f32::from(line.origin.x), f32::from(line.text_inset_x))?,
            f32::from(line.shaped.x_for_index(local_end)),
        )?;
        left = Some(left.map_or(line_left, |left| left.min(line_left)));
        right = Some(right.map_or(line_right, |right| right.max(line_right)));
        let line_top = f32::from(line.origin.y);
        let line_bottom = checked_add(line_top, f32::from(line.height))?;
        top = Some(top.map_or(line_top, |top| top.min(line_top)));
        bottom = Some(bottom.map_or(line_bottom, |bottom| bottom.max(line_bottom)));
    }
    match (left, right, top, bottom) {
        (Some(left), Some(right), Some(top), Some(bottom)) if right >= left && bottom >= top => {
            Ok(ResolvedVisualRange {
                left,
                right,
                top,
                bottom,
            })
        }
        _ => Err(GeometryError::VisualRangeOutsideLayout {
            start: local.start().get(),
            end: local.end().get(),
        }),
    }
}

fn validate_layout(layout: &LaidOutRichBlock) -> Result<(), GeometryError> {
    if layout.lines.is_empty()
        || !coordinate_is_valid(f32::from(layout.origin.x))
        || !coordinate_is_valid(f32::from(layout.origin.y))
        || !extent_is_valid(f32::from(layout.height))
    {
        return Err(GeometryError::InvalidLayoutGeometry);
    }
    let mut previous_start = None;
    for line in &layout.lines {
        let start = line.visual_utf8_start.get();
        if previous_start.is_some_and(|previous| previous > start)
            || !coordinate_is_valid(f32::from(line.origin.x))
            || !coordinate_is_valid(f32::from(line.origin.y))
            || !extent_is_valid(f32::from(line.height))
            || line.height <= Pixels::ZERO
        {
            return Err(GeometryError::InvalidLayoutGeometry);
        }
        line_content_end(line).ok_or(GeometryError::InvalidLayoutGeometry)?;
        previous_start = Some(start);
    }
    Ok(())
}

fn line_content_end(line: &LaidOutRichLine) -> Option<usize> {
    line.visual_utf8_start
        .get()
        .checked_add(line.boundaries.len_utf8())
}

fn translate_rect(
    local: PresentationRect,
    origin_x: f32,
    origin_y: f32,
) -> Result<ResolvedPresentationRect, GeometryError> {
    ResolvedPresentationRect::try_new(
        checked_add(origin_x, local.x)?,
        checked_add(origin_y, local.y)?,
        local.width,
        local.height,
    )
}

fn coordinate_is_valid(value: f32) -> bool {
    value.is_finite() && value.abs() <= MAX_GEOMETRY_COORDINATE
}

fn extent_is_valid(value: f32) -> bool {
    value.is_finite() && (0.0..=MAX_GEOMETRY_COORDINATE).contains(&value)
}

fn checked_add(left: f32, right: f32) -> Result<f32, GeometryError> {
    let result = left + right;
    if coordinate_is_valid(result) {
        Ok(result)
    } else {
        Err(GeometryError::CoordinateOverflow)
    }
}

fn checked_sub(left: f32, right: f32) -> Result<f32, GeometryError> {
    checked_add(left, -right)
}
