//! Native GPUI Markdown preview rendering over the renderer-neutral model.
//!
//! The crate accepts [`std::sync::Arc`] snapshots of
//! [`umark_render_model::RenderDocument`]. It never parses Markdown, reads a
//! file, resolves an image, or executes raw content.

#![forbid(unsafe_code)]

pub mod block_renderer;
pub mod code_renderer;
mod heading_geometry;
pub mod image_renderer;
pub mod inline_renderer;
pub mod link_handler;
pub mod preview;
pub mod table_renderer;
pub mod virtualization;

pub use block_renderer::{
    LARGE_PARAGRAPH_BYTES, PreviewBlockContent, PreviewBlockPresentation, PreviewListItem,
    PreviewRawBlock,
};
pub use code_renderer::{
    LARGE_CODE_BYTES, LARGE_CODE_LINES, PreviewCodeBlock, PreviewCodeDisplay, PreviewCodeLineCount,
};
pub use image_renderer::{
    MAX_CACHED_IMAGE_COUNT, MAX_CACHED_IMAGE_PIXELS, MAX_CONCURRENT_IMAGE_REQUESTS,
    PreviewImageLoadState, PreviewImagePlaceholder, PreviewImageResourceUsage,
};
pub use inline_renderer::{PreviewInline, PreviewInlineKind, PreviewInlineStyle};
pub use link_handler::{PreviewLink, PreviewLinkKind};
pub use preview::{NativePreview, PreviewDocumentState, PreviewEvent, PreviewScrollPosition};
pub use table_renderer::{LARGE_TABLE_ROWS, PreviewTable, PreviewTableDisplay};
pub use virtualization::{
    DEFAULT_MEASUREMENT_CACHE_CAPACITY, DEFAULT_OVERSCAN_PIXELS, MAX_MOUNTED_BLOCKS,
    PreviewAnchorAdjustment, PreviewBlockEstimate, PreviewBlockMeasurement, PreviewLayoutCache,
    PreviewLayoutPlanner, PreviewScrollAnchor, PreviewViewport, PreviewVisibleRange,
};
