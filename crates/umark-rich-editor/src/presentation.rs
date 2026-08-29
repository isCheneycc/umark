//! Renderer-neutral presentation plans for structured Rich Editor blocks.
//!
//! The accepted Markdown projection remains the source of semantic truth. This
//! module turns its bounded descriptors into geometry and semantic palette
//! tokens that a renderer can paint without reading files, loading network
//! resources, or copying the complete document text.

use core::fmt;

use umark_document::{DocumentRevision, SourceSpan};
use umark_render_model::{RenderNodeId, TableAlignment, TaskState};
use umark_theme::CodeBlockMetrics;

use crate::projection::{RichBlockKind, RichProjection};
use crate::projection_map::VisualSegmentKind;
use crate::semantic_projection::{
    BoundedText, ImageSemanticDescriptor, RawSemanticDescriptor, RichSemanticRegion,
    RichSemanticRegionKind, TableCellSemanticDescriptor,
};
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

/// Maximum intrinsic width assigned to one table column.
pub const MAX_TABLE_COLUMN_WIDTH: f32 = 480.0;
/// Minimum intrinsic width assigned to one table column.
pub const MIN_TABLE_COLUMN_WIDTH: f32 = 72.0;
/// Maximum horizontal table extent retained by one plan.
pub const MAX_TABLE_HORIZONTAL_EXTENT: f32 = 64.0 * 1024.0;
/// Maximum bytes retained for an image-loading failure label.
pub const MAX_IMAGE_ERROR_BYTES: usize = 512;

const TABLE_CELL_PADDING_X: f32 = 12.0;
const TABLE_CELL_PADDING_Y: f32 = 7.0;
const TABLE_GRID_WIDTH: f32 = 1.0;
const QUOTE_BAR_WIDTH: f32 = 2.0;
const QUOTE_NESTING_INDENT: f32 = 8.0;
/// Horizontal inset between the editor viewport and quote container.
pub const QUOTE_CONTAINER_OUTER_MARGIN_X: f32 = 8.0;
/// Vertical padding inside the rounded quote container.
pub const QUOTE_CONTAINER_PADDING_Y: f32 = 10.0;
/// Extra horizontal inset between quote rules and projected text.
pub const QUOTE_CONTENT_INSET_X: f32 = 16.0;
/// Extra trailing inset reserved while wrapping quote text.
pub const QUOTE_CONTENT_TRAILING_INSET_X: f32 = 16.0;
const QUOTE_CONTAINER_CORNER_RADIUS: f32 = 8.0;
const BLOCK_BORDER_WIDTH: f32 = 1.0;
const BLOCK_HORIZONTAL_INSET: f32 = 8.0;
const BADGE_PADDING_X: f32 = 7.0;
const BADGE_HEIGHT: f32 = 20.0;
const LIST_BULLET_DIAMETER: f32 = 6.0;
const TASK_CONTROL_SIZE: f32 = 16.0;
const IMAGE_PLACEHOLDER_HEIGHT: f32 = 96.0;

/// A semantic Rich Editor palette entry.
///
/// The plan deliberately stores tokens instead of concrete RGB values. The
/// GPUI adapter resolves every token through [`crate::theme::RichPalette`].
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RichPaletteToken {
    /// Primary Markdown text.
    Body,
    /// Secondary or placeholder text.
    Muted,
    /// Primary interaction accent.
    Accent,
    /// Block quote text.
    QuoteText,
    /// Block quote vertical rule.
    QuoteBar,
    /// Block quote container background.
    QuoteBackground,
    /// Block quote container border.
    QuoteBorder,
    /// Fenced-code text.
    CodeText,
    /// Fenced-code background.
    CodeBackground,
    /// Fenced-code border.
    CodeBorder,
    /// Native table text.
    TableText,
    /// Native table grid.
    TableBorder,
    /// Native table header background.
    TableHeaderBackground,
    /// Native table alternating-row background.
    TableAlternateBackground,
    /// Unchecked task control.
    TaskUnchecked,
    /// Checked task control.
    TaskChecked,
    /// Thematic divider.
    ThematicBreak,
    /// Inert raw-block background.
    RawBackground,
    /// Inert raw-block border.
    RawBorder,
    /// Atomic image placeholder.
    ImagePlaceholder,
}

/// Renderer-neutral text measurement role.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PresentationTextRole {
    /// A fenced-code language badge.
    CodeLanguageBadge,
    /// A native table cell.
    TableCell {
        /// Whether this is a header cell.
        header: bool,
    },
    /// An inert raw-block label or excerpt.
    RawBlock,
    /// An image placeholder label.
    ImagePlaceholder,
}

/// A renderer-neutral rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PresentationRect {
    /// Horizontal origin.
    pub x: f32,
    /// Vertical origin.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

impl PresentationRect {
    const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Mounted-block measurements supplied by the renderer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichPresentationMetrics {
    /// Available content viewport width.
    pub viewport_width: f32,
    /// Height measured for the block's projected text.
    pub block_height: f32,
    /// Active text line height.
    pub line_height: f32,
    /// Shared renderer-neutral fenced-code geometry.
    pub code_block_layout: CodeBlockMetrics,
    /// Horizontal indentation for one semantic list nesting level.
    pub list_indent: f32,
}

impl RichPresentationMetrics {
    /// Creates finite presentation metrics with positive viewport/line height
    /// and a non-negative measured block height.
    pub fn try_new(
        viewport_width: f32,
        block_height: f32,
        line_height: f32,
        code_block_layout: CodeBlockMetrics,
        list_indent: f32,
    ) -> Result<Self, PresentationError> {
        if !viewport_width.is_finite()
            || !block_height.is_finite()
            || !line_height.is_finite()
            || viewport_width <= 0.0
            || block_height < 0.0
            || line_height <= 0.0
            || !list_indent.is_finite()
            || list_indent < 0.0
            || code_block_layout.validate().is_err()
        {
            return Err(PresentationError::InvalidMetrics);
        }
        Ok(Self {
            viewport_width,
            block_height,
            line_height,
            code_block_layout,
            list_indent,
        })
    }
}

/// A vertical quote rule. Its visual range lets the GPUI adapter resolve the
/// exact top and bottom from already-shaped lines.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuoteBarPresentation {
    /// Exact canonical source range represented by this quote level.
    pub source_span: SourceSpan,
    /// Exact block-local visual range represented by this quote level.
    pub visual_range: VisualRange<VisualUtf8Offset>,
    /// Zero-based nesting level.
    pub nesting_level: u32,
    /// Horizontal offset relative to the block content origin.
    pub x: PresentationScalar,
    /// Rule width.
    pub width: PresentationScalar,
    /// Semantic palette token.
    pub color: RichPaletteToken,
    /// Whether this outermost quote level owns the rounded container.
    pub draws_container: bool,
    /// Container background token.
    pub container_background: RichPaletteToken,
    /// Container border token.
    pub container_border: RichPaletteToken,
    /// Container border width.
    pub container_border_width: PresentationScalar,
    /// Container corner radius.
    pub container_corner_radius: PresentationScalar,
    /// Horizontal margin between viewport and container.
    pub container_outer_margin_x: PresentationScalar,
    /// Vertical padding inside the container.
    pub container_padding_y: PresentationScalar,
}

/// A finite logical-pixel scalar stored with total equality.
///
/// Values are constructed only after finite validation and quantized to one
/// 1/64th logical pixel. This keeps presentation descriptors comparable in
/// deterministic tests without exposing floating-point NaN behavior.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PresentationScalar(i32);

impl PresentationScalar {
    const SCALE: f32 = 64.0;

    fn from_f32(value: f32) -> Result<Self, PresentationError> {
        if !value.is_finite() || value < 0.0 || value > (i32::MAX as f32) / Self::SCALE {
            return Err(PresentationError::CoordinateOverflow);
        }
        Ok(Self((value * Self::SCALE).round() as i32))
    }

    /// Returns the logical-pixel value.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0 as f32 / Self::SCALE
    }
}

/// Fenced-code background, border, and optional language badge.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeBlockPresentation {
    /// Exact source range, including hidden fences.
    pub source_span: SourceSpan,
    /// Exact block-local visual body range. Nested fenced code must resolve its
    /// vertical chrome from this range instead of covering the top-level list.
    pub visual_range: VisualRange<VisualUtf8Offset>,
    /// Provisional horizontal chrome bounds. The GPUI adapter replaces the
    /// vertical origin and height from `visual_range` after shaping.
    pub bounds: PresentationRect,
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
    /// Semantic parent indentation already consumed by a containing list.
    pub parent_indent_x: f32,
    /// Active text line height used to exchange resting chrome for visible
    /// source-fence rows without changing the outer block height.
    pub line_height: PresentationScalar,
    /// Whether the focused lossless projection currently exposes both fence
    /// rows as shaped text.
    pub syntax_fences_visible: bool,
    /// Optional bounded language badge.
    pub language_badge: Option<CodeLanguageBadgePresentation>,
}

/// A bounded language badge shown on fenced code.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeLanguageBadgePresentation {
    /// Bounded language token.
    pub label: BoundedText,
    /// Badge bounds.
    pub bounds: PresentationRect,
    /// Badge text token.
    pub text: RichPaletteToken,
    /// Badge background token.
    pub background: RichPaletteToken,
}

/// A thematic divider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThematicBreakPresentation {
    /// Exact canonical marker range.
    pub source_span: SourceSpan,
    /// Thin divider bounds.
    pub bounds: PresentationRect,
    /// Divider palette token.
    pub color: RichPaletteToken,
}

/// One native table cell with exact semantic identity and geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct TableCellPresentation {
    /// Semantic node identity for this accepted parse result.
    pub node_id: RenderNodeId,
    /// Exact canonical cell range.
    pub source_span: SourceSpan,
    /// Exact block-local visual cell range.
    pub visual_range: VisualRange<VisualUtf8Offset>,
    /// Zero-based row.
    pub row: usize,
    /// Zero-based column.
    pub column: usize,
    /// Whether this is a header cell.
    pub header: bool,
    /// Declared Markdown alignment.
    pub alignment: TableAlignment,
    /// Bounded cell text.
    pub text: BoundedText,
    /// Cell bounds within the table.
    pub bounds: PresentationRect,
    /// Text palette token.
    pub text_color: RichPaletteToken,
    /// Optional row background token.
    pub background: Option<RichPaletteToken>,
}

/// A bounded, rectangular, horizontally scrollable table plan.
#[derive(Clone, Debug, PartialEq)]
pub struct TablePresentation {
    /// Exact canonical table range.
    pub source_span: SourceSpan,
    /// Table bounds. Width is the intrinsic horizontal extent.
    pub bounds: PresentationRect,
    /// Intrinsic width of each column.
    pub column_widths: Vec<f32>,
    /// Fixed bounded row height.
    pub row_height: f32,
    /// Row-major native cells.
    pub cells: Vec<TableCellPresentation>,
    /// Grid palette token.
    pub grid: RichPaletteToken,
    /// Grid stroke width.
    pub grid_width: f32,
}

/// An inert raw-source card.
#[derive(Clone, Debug, PartialEq)]
pub struct RawCardPresentation {
    /// Exact canonical raw range.
    pub source_span: SourceSpan,
    /// Card bounds.
    pub bounds: PresentationRect,
    /// Bounded raw descriptor; no source execution is possible.
    pub descriptor: RawSemanticDescriptor,
    /// Text palette token.
    pub text: RichPaletteToken,
    /// Background palette token.
    pub background: RichPaletteToken,
    /// Border palette token.
    pub border: RichPaletteToken,
}

/// Opaque generation assigned by the application image-resource lane.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ImageResourceGeneration(u64);

impl ImageResourceGeneration {
    /// Creates a generation value. Zero is valid for the initial generation.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the numeric generation.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Metadata for a decoded image. Pixel bytes and renderer handles stay in the
/// application resource cache and are never copied into this plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoadedImageMetadata {
    /// Resource-cache generation used to reject stale results.
    pub generation: ImageResourceGeneration,
    /// Intrinsic pixel width.
    pub pixel_width: u32,
    /// Intrinsic pixel height.
    pub pixel_height: u32,
}

impl LoadedImageMetadata {
    /// Creates non-zero intrinsic image metadata.
    pub fn try_new(
        generation: ImageResourceGeneration,
        pixel_width: u32,
        pixel_height: u32,
    ) -> Result<Self, PresentationError> {
        if pixel_width == 0 || pixel_height == 0 {
            return Err(PresentationError::InvalidImageDimensions);
        }
        Ok(Self {
            generation,
            pixel_width,
            pixel_height,
        })
    }
}

/// Resource state used to paint one atomic image placeholder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ImagePresentationState {
    /// No resource request has been scheduled.
    NotRequested,
    /// A bounded local resource request is in flight.
    Loading {
        /// Request generation.
        generation: ImageResourceGeneration,
    },
    /// Metadata is ready; the renderer resolves the matching cache handle.
    Loaded(LoadedImageMetadata),
    /// Loading failed without exposing an unbounded system error.
    Failed {
        /// Request generation.
        generation: ImageResourceGeneration,
        /// Bounded user-facing failure label.
        message: BoundedText,
    },
}

impl ImagePresentationState {
    /// Creates a bounded failure state.
    #[must_use]
    pub fn failed(generation: ImageResourceGeneration, message: &str) -> Self {
        Self::Failed {
            generation,
            message: BoundedText::new(message, MAX_IMAGE_ERROR_BYTES),
        }
    }
}

/// Exact request identity passed to the application resource lane.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImagePresentationRequest {
    /// Accepted document revision.
    pub revision: DocumentRevision,
    /// Snapshot-local image node.
    pub node_id: RenderNodeId,
    /// Exact canonical image syntax range.
    pub source_span: SourceSpan,
    /// Bounded semantic image metadata.
    pub descriptor: ImageSemanticDescriptor,
}

/// A resource-lane result that can be rejected when parse identity is stale.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImagePresentationResult {
    /// Original exact request identity.
    pub request: ImagePresentationRequest,
    /// Loading result or progress state.
    pub state: ImagePresentationState,
}

impl ImagePresentationResult {
    /// Returns whether the result still identifies an image in this projection.
    #[must_use]
    pub fn applies_to(&self, projection: &RichProjection, block_index: usize) -> bool {
        projection.revision() == self.request.revision
            && projection
                .semantic_regions(block_index)
                .is_some_and(|regions| {
                    regions.iter().any(|region| {
                        region.node_id == self.request.node_id
                            && region.source_span == self.request.source_span
                            && matches!(region.kind, RichSemanticRegionKind::Image(_))
                    })
                })
    }
}

/// One atomic image placeholder tied to an exact source range.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImagePresentation {
    /// Resource request identity and bounded metadata.
    pub request: ImagePresentationRequest,
    /// Exact block-local visual range.
    pub visual_range: VisualRange<VisualUtf8Offset>,
    /// Current resource state.
    pub state: ImagePresentationState,
    /// Preferred placeholder height before shaped-line placement.
    pub preferred_height: PresentationScalar,
    /// Placeholder palette token.
    pub color: RichPaletteToken,
}

/// One atomic task control tied to an exact task marker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TaskControlPresentation {
    /// Semantic list-item identity.
    pub node_id: RenderNodeId,
    /// Exact canonical `[ ]`, `[x]`, or `[X]` range.
    pub source_span: SourceSpan,
    /// Exact block-local visual range.
    pub visual_range: VisualRange<VisualUtf8Offset>,
    /// Checked state.
    pub state: TaskState,
    /// Preferred square hit target size.
    pub size: PresentationScalar,
    /// State-specific palette token.
    pub color: RichPaletteToken,
}

/// A native circular marker for one inactive unordered-list item.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ListBulletPresentation {
    /// Exact canonical `-`, `*`, or `+` source range.
    pub source_span: SourceSpan,
    /// Exact block-local semantic marker range, including retained spacing.
    pub visual_range: VisualRange<VisualUtf8Offset>,
    /// Filled circle diameter.
    pub diameter: PresentationScalar,
    /// Marker palette token.
    pub color: RichPaletteToken,
}

/// A structured paint primitive. Inline variants retain a visual range so the
/// GPUI adapter can resolve final bounds from its shaped lines.
#[derive(Clone, Debug, PartialEq)]
pub enum RichPresentationPrimitive {
    /// One quote nesting rule.
    QuoteBar(QuoteBarPresentation),
    /// Fenced-code chrome.
    CodeBlock(CodeBlockPresentation),
    /// A thematic divider.
    ThematicBreak(ThematicBreakPresentation),
    /// A native read-only table.
    Table(TablePresentation),
    /// An inert raw card.
    RawCard(RawCardPresentation),
    /// An atomic image placeholder.
    Image(ImagePresentation),
    /// An atomic task control.
    TaskControl(TaskControlPresentation),
    /// A native unordered-list circle.
    ListBullet(ListBulletPresentation),
}

/// Bounded renderer-neutral plan for one mounted top-level block.
#[derive(Clone, Debug, PartialEq)]
pub struct RichStructuredPresentationPlan {
    /// Accepted document revision.
    pub revision: DocumentRevision,
    /// Top-level block index.
    pub block_index: usize,
    /// Exact canonical top-level block range.
    pub source_span: SourceSpan,
    /// Semantic block kind.
    pub kind: RichBlockKind,
    /// Minimum horizontal extent needed to paint without truncation.
    pub horizontal_extent: f32,
    /// Minimum presentation height after structured chrome is included.
    pub presentation_height: f32,
    /// Bounded paint primitives in back-to-front order.
    pub primitives: Vec<RichPresentationPrimitive>,
}

/// Structured presentation planning failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PresentationError {
    /// Metrics were non-finite, negative, or otherwise unusable.
    InvalidMetrics,
    /// A text measurer returned a non-finite or negative result.
    InvalidTextMeasurement,
    /// Structured semantic regions did not form the promised shape.
    MalformedSemanticRegions {
        /// Human-readable invariant name; never includes document text.
        invariant: &'static str,
    },
    /// A derived logical coordinate exceeded the bounded representation.
    CoordinateOverflow,
    /// Loaded image dimensions were zero.
    InvalidImageDimensions,
}

impl fmt::Display for PresentationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMetrics => {
                formatter.write_str("presentation metrics must be finite and positive")
            }
            Self::InvalidTextMeasurement => {
                formatter.write_str("structured text measurement must be finite and non-negative")
            }
            Self::MalformedSemanticRegions { invariant } => {
                write!(formatter, "structured semantic regions violate {invariant}")
            }
            Self::CoordinateOverflow => {
                formatter.write_str("structured presentation coordinate exceeded its bound")
            }
            Self::InvalidImageDimensions => {
                formatter.write_str("loaded image dimensions must be non-zero")
            }
        }
    }
}

impl std::error::Error for PresentationError {}

/// Builds one bounded structured presentation plan.
///
/// `measure_text` must use the active GPUI text system but may only receive the
/// already-bounded labels supplied here. `image_state` is a pure cache lookup;
/// this function performs no filesystem or network I/O.
///
/// `Ok(None)` means that the block has no structured chrome and can use the
/// normal shaped-text path.
pub fn plan_structured_presentation<M, I>(
    projection: &RichProjection,
    block_index: usize,
    metrics: RichPresentationMetrics,
    measure_text: M,
    image_state: I,
) -> Result<Option<RichStructuredPresentationPlan>, PresentationError>
where
    M: FnMut(&str, PresentationTextRole) -> f32,
    I: FnMut(&ImagePresentationRequest) -> ImagePresentationState,
{
    validate_metrics(metrics)?;
    let Some(block) = projection.block(block_index) else {
        return Ok(None);
    };
    let Some(regions) = projection.semantic_regions(block_index) else {
        return Ok(None);
    };
    if regions.is_empty() {
        return Ok(None);
    }
    let block_visible_range = block
        .visual_map
        .segments()
        .iter()
        .filter(|segment| segment.kind() != VisualSegmentKind::BlockSeparator)
        .map(|segment| segment.visual_utf8_range())
        .fold(
            None,
            |range: Option<(VisualUtf8Offset, VisualUtf8Offset)>, segment| match range {
                Some((start, end)) => Some((start.min(segment.start()), end.max(segment.end()))),
                None => Some((segment.start(), segment.end())),
            },
        );
    let mut planner = PresentationPlanner {
        projection,
        metrics,
        measure_text,
        image_state,
        primitives: Vec::with_capacity(regions.len().min(32)),
        horizontal_extent: metrics.viewport_width,
        presentation_height: metrics.block_height,
        block_visible_range,
    };
    planner.plan_regions(regions)?;
    if planner.primitives.is_empty() {
        return Ok(None);
    }
    Ok(Some(RichStructuredPresentationPlan {
        revision: projection.revision(),
        block_index,
        source_span: block.source_span,
        kind: block.kind,
        horizontal_extent: planner.horizontal_extent,
        presentation_height: planner.presentation_height,
        primitives: planner.primitives,
    }))
}

fn validate_metrics(metrics: RichPresentationMetrics) -> Result<(), PresentationError> {
    RichPresentationMetrics::try_new(
        metrics.viewport_width,
        metrics.block_height,
        metrics.line_height,
        metrics.code_block_layout,
        metrics.list_indent,
    )
    .map(|_| ())
}

struct PresentationPlanner<'a, M, I> {
    projection: &'a RichProjection,
    metrics: RichPresentationMetrics,
    measure_text: M,
    image_state: I,
    primitives: Vec<RichPresentationPrimitive>,
    horizontal_extent: f32,
    presentation_height: f32,
    block_visible_range: Option<(VisualUtf8Offset, VisualUtf8Offset)>,
}

impl<M, I> PresentationPlanner<'_, M, I>
where
    M: FnMut(&str, PresentationTextRole) -> f32,
    I: FnMut(&ImagePresentationRequest) -> ImagePresentationState,
{
    fn plan_regions(&mut self, regions: &[RichSemanticRegion]) -> Result<(), PresentationError> {
        let mut table_planned = false;
        for region in regions {
            match &region.kind {
                RichSemanticRegionKind::List { .. }
                | RichSemanticRegionKind::ListItem { .. }
                | RichSemanticRegionKind::QuoteParagraph
                | RichSemanticRegionKind::FencedCodeInfo(_)
                | RichSemanticRegionKind::TableCell(_) => {}
                RichSemanticRegionKind::BulletMarker => {
                    self.primitives.push(RichPresentationPrimitive::ListBullet(
                        ListBulletPresentation {
                            source_span: region.source_span,
                            visual_range: region.visual_range,
                            diameter: PresentationScalar::from_f32(LIST_BULLET_DIAMETER)?,
                            color: RichPaletteToken::Muted,
                        },
                    ));
                }
                RichSemanticRegionKind::TaskCheckbox(state) => {
                    self.primitives.push(RichPresentationPrimitive::TaskControl(
                        TaskControlPresentation {
                            node_id: region.node_id,
                            source_span: region.source_span,
                            visual_range: region.visual_range,
                            state: *state,
                            size: PresentationScalar::from_f32(TASK_CONTROL_SIZE)?,
                            color: match state {
                                TaskState::Checked => RichPaletteToken::TaskChecked,
                                TaskState::Unchecked => RichPaletteToken::TaskUnchecked,
                            },
                        },
                    ));
                }
                RichSemanticRegionKind::BlockQuote => {
                    self.primitives.push(RichPresentationPrimitive::QuoteBar(
                        QuoteBarPresentation {
                            source_span: region.source_span,
                            visual_range: region.visual_range,
                            nesting_level: region.depth,
                            x: PresentationScalar::from_f32(
                                region.depth as f32 * QUOTE_NESTING_INDENT,
                            )?,
                            width: PresentationScalar::from_f32(QUOTE_BAR_WIDTH)?,
                            color: RichPaletteToken::QuoteBar,
                            draws_container: region.depth == 0,
                            container_background: RichPaletteToken::QuoteBackground,
                            container_border: RichPaletteToken::QuoteBorder,
                            container_border_width: PresentationScalar::from_f32(
                                BLOCK_BORDER_WIDTH,
                            )?,
                            container_corner_radius: PresentationScalar::from_f32(
                                QUOTE_CONTAINER_CORNER_RADIUS,
                            )?,
                            container_outer_margin_x: PresentationScalar::from_f32(
                                QUOTE_CONTAINER_OUTER_MARGIN_X,
                            )?,
                            container_padding_y: PresentationScalar::from_f32(
                                QUOTE_CONTAINER_PADDING_Y,
                            )?,
                        },
                    ));
                }
                RichSemanticRegionKind::FencedCode(code) => {
                    let code_layout = self.metrics.code_block_layout;
                    let parent_indent_x = (region.depth / 2) as f32 * self.metrics.list_indent;
                    let code_width = (self.metrics.viewport_width
                        - parent_indent_x
                        - code_layout.outer_margin_x * 2.0)
                        .max(1.0);
                    let language_badge = match &code.language {
                        Some(language) if !language.as_str().is_empty() => {
                            let measured = self.measure(
                                language.as_str(),
                                PresentationTextRole::CodeLanguageBadge,
                            )?;
                            let width = (measured + BADGE_PADDING_X * 2.0)
                                .min((code_width - code_layout.badge_right * 2.0).max(1.0));
                            Some(CodeLanguageBadgePresentation {
                                label: language.clone(),
                                bounds: PresentationRect::new(0.0, 0.0, width, BADGE_HEIGHT),
                                text: RichPaletteToken::CodeText,
                                background: RichPaletteToken::CodeBorder,
                            })
                        }
                        Some(_) | None => None,
                    };
                    self.primitives.push(RichPresentationPrimitive::CodeBlock(
                        CodeBlockPresentation {
                            source_span: region.source_span,
                            visual_range: region.visual_range,
                            bounds: PresentationRect::new(
                                code_layout.outer_margin_x,
                                0.0,
                                code_width,
                                self.metrics.block_height.max(self.metrics.line_height),
                            ),
                            background: RichPaletteToken::CodeBackground,
                            border: RichPaletteToken::CodeBorder,
                            text: RichPaletteToken::CodeText,
                            border_width: BLOCK_BORDER_WIDTH,
                            corner_radius: code_layout.corner_radius,
                            layout: code_layout,
                            parent_indent_x,
                            line_height: PresentationScalar::from_f32(self.metrics.line_height)?,
                            syntax_fences_visible: code.syntax_fences_visible,
                            language_badge,
                        },
                    ));
                }
                RichSemanticRegionKind::ThematicBreak => {
                    self.primitives
                        .push(RichPresentationPrimitive::ThematicBreak(
                            ThematicBreakPresentation {
                                source_span: region.source_span,
                                bounds: PresentationRect::new(
                                    BLOCK_HORIZONTAL_INSET,
                                    (self.metrics.block_height - TABLE_GRID_WIDTH).max(0.0) / 2.0,
                                    (self.metrics.viewport_width - BLOCK_HORIZONTAL_INSET * 2.0)
                                        .max(1.0),
                                    TABLE_GRID_WIDTH,
                                ),
                                color: RichPaletteToken::ThematicBreak,
                            },
                        ));
                }
                RichSemanticRegionKind::Table { rows, columns } => {
                    if table_planned {
                        return Err(PresentationError::MalformedSemanticRegions {
                            invariant: "one table container per top-level block",
                        });
                    }
                    let table = self.plan_table(region, *rows, *columns, regions)?;
                    self.horizontal_extent = self.horizontal_extent.max(table.bounds.width);
                    self.presentation_height = self.presentation_height.max(table.bounds.height);
                    self.primitives
                        .push(RichPresentationPrimitive::Table(table));
                    table_planned = true;
                }
                RichSemanticRegionKind::Raw(descriptor) => {
                    let _ =
                        self.measure(descriptor.excerpt.as_str(), PresentationTextRole::RawBlock)?;
                    let height = self
                        .metrics
                        .block_height
                        .max(self.metrics.line_height * 2.0);
                    self.presentation_height = self.presentation_height.max(height);
                    self.primitives
                        .push(RichPresentationPrimitive::RawCard(RawCardPresentation {
                            source_span: region.source_span,
                            bounds: PresentationRect::new(
                                0.0,
                                0.0,
                                self.metrics.viewport_width,
                                height,
                            ),
                            descriptor: descriptor.clone(),
                            text: RichPaletteToken::Muted,
                            background: RichPaletteToken::RawBackground,
                            border: RichPaletteToken::RawBorder,
                        }));
                }
                RichSemanticRegionKind::Image(descriptor) => {
                    let request = ImagePresentationRequest {
                        revision: self.projection.revision(),
                        node_id: region.node_id,
                        source_span: region.source_span,
                        descriptor: descriptor.clone(),
                    };
                    let state = (self.image_state)(&request);
                    if self.block_visible_range.is_some_and(|(start, end)| {
                        region.visual_range.start() == start && region.visual_range.end() == end
                    }) {
                        self.presentation_height =
                            self.presentation_height.max(IMAGE_PLACEHOLDER_HEIGHT);
                    }
                    self.primitives
                        .push(RichPresentationPrimitive::Image(ImagePresentation {
                            request,
                            visual_range: region.visual_range,
                            state,
                            preferred_height: PresentationScalar::from_f32(
                                IMAGE_PLACEHOLDER_HEIGHT,
                            )?,
                            color: RichPaletteToken::ImagePlaceholder,
                        }));
                }
            }
        }
        Ok(())
    }

    fn plan_table(
        &mut self,
        table_region: &RichSemanticRegion,
        rows: usize,
        columns: usize,
        regions: &[RichSemanticRegion],
    ) -> Result<TablePresentation, PresentationError> {
        if rows == 0 || columns == 0 {
            return Err(PresentationError::MalformedSemanticRegions {
                invariant: "non-empty table dimensions",
            });
        }
        let expected = rows
            .checked_mul(columns)
            .ok_or(PresentationError::CoordinateOverflow)?;
        let descriptors = regions
            .iter()
            .filter_map(|region| match &region.kind {
                RichSemanticRegionKind::TableCell(cell) => Some((region, cell)),
                _ => None,
            })
            .collect::<Vec<_>>();
        if descriptors.len() != expected {
            return Err(PresentationError::MalformedSemanticRegions {
                invariant: "rectangular table cell count",
            });
        }
        let mut occupied = vec![false; expected];
        let mut widths = vec![MIN_TABLE_COLUMN_WIDTH; columns];
        for (_, cell) in &descriptors {
            let Some(slot) = cell
                .row
                .checked_mul(columns)
                .and_then(|base| base.checked_add(cell.column))
            else {
                return Err(PresentationError::CoordinateOverflow);
            };
            if cell.row >= rows
                || cell.column >= columns
                || occupied.get(slot).copied() != Some(false)
            {
                return Err(PresentationError::MalformedSemanticRegions {
                    invariant: "unique in-bounds table coordinates",
                });
            }
            occupied[slot] = true;
            let measured = self.measure(
                cell.text.as_str(),
                PresentationTextRole::TableCell {
                    header: cell.header,
                },
            )?;
            widths[cell.column] = widths[cell.column]
                .max(measured + TABLE_CELL_PADDING_X * 2.0)
                .min(MAX_TABLE_COLUMN_WIDTH);
        }
        if occupied.iter().any(|occupied| !occupied) {
            return Err(PresentationError::MalformedSemanticRegions {
                invariant: "complete rectangular table coordinates",
            });
        }
        let horizontal_extent = widths.iter().try_fold(0.0_f32, |total, width| {
            let next = total + *width + TABLE_GRID_WIDTH;
            (next.is_finite() && next <= MAX_TABLE_HORIZONTAL_EXTENT)
                .then_some(next)
                .ok_or(PresentationError::CoordinateOverflow)
        })?;
        let row_height = (self.metrics.line_height + TABLE_CELL_PADDING_Y * 2.0).max(28.0);
        let table_height = row_height * rows as f32 + TABLE_GRID_WIDTH;
        if !table_height.is_finite() {
            return Err(PresentationError::CoordinateOverflow);
        }
        let mut column_origins = Vec::with_capacity(columns);
        let mut x = TABLE_GRID_WIDTH;
        for width in &widths {
            column_origins.push(x);
            x += *width + TABLE_GRID_WIDTH;
        }
        let mut cells = Vec::with_capacity(expected);
        let mut ordered = descriptors;
        ordered.sort_by_key(|(_, cell)| (cell.row, cell.column));
        for (region, cell) in ordered {
            cells.push(self.table_cell(
                region,
                cell,
                column_origins[cell.column],
                TABLE_GRID_WIDTH + row_height * cell.row as f32,
                widths[cell.column],
                row_height,
            ));
        }
        Ok(TablePresentation {
            source_span: table_region.source_span,
            bounds: PresentationRect::new(0.0, 0.0, horizontal_extent, table_height),
            column_widths: widths,
            row_height,
            cells,
            grid: RichPaletteToken::TableBorder,
            grid_width: TABLE_GRID_WIDTH,
        })
    }

    fn table_cell(
        &self,
        region: &RichSemanticRegion,
        descriptor: &TableCellSemanticDescriptor,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> TableCellPresentation {
        TableCellPresentation {
            node_id: region.node_id,
            source_span: region.source_span,
            visual_range: region.visual_range,
            row: descriptor.row,
            column: descriptor.column,
            header: descriptor.header,
            alignment: descriptor.alignment,
            text: descriptor.text.clone(),
            bounds: PresentationRect::new(x, y, width, height),
            text_color: RichPaletteToken::TableText,
            background: if descriptor.header {
                Some(RichPaletteToken::TableHeaderBackground)
            } else if descriptor.row.is_multiple_of(2) {
                Some(RichPaletteToken::TableAlternateBackground)
            } else {
                None
            },
        }
    }

    fn measure(
        &mut self,
        text: &str,
        role: PresentationTextRole,
    ) -> Result<f32, PresentationError> {
        let measured = (self.measure_text)(text, role);
        if !measured.is_finite() || measured < 0.0 {
            return Err(PresentationError::InvalidTextMeasurement);
        }
        Ok(measured)
    }
}
