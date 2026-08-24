//! Inert image placeholders and resource-request state.

use std::fmt;
use std::sync::Arc;

use gpui::RenderImage;
use umark_render_model::{ImageInline, PlainTextOptions, RenderNodeId};

const IMAGE_ERROR_MESSAGE_BYTES: usize = 512;

/// Maximum local-image jobs emitted concurrently by one Preview document.
pub const MAX_CONCURRENT_IMAGE_REQUESTS: usize = 2;

/// Maximum decoded images retained by one Preview document.
pub const MAX_CACHED_IMAGE_COUNT: usize = 32;

/// Maximum decoded pixels retained by one Preview document (128 MiB BGRA).
pub const MAX_CACHED_IMAGE_PIXELS: u64 = 32 * 1024 * 1024;

/// Observable current resource use for one native Preview document.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PreviewImageResourceUsage {
    /// Image resource jobs currently waiting on the application layer.
    pub loading_count: usize,
    /// Decoded native images retained by this Preview entity.
    pub cached_count: usize,
    /// Total decoded pixels retained by this Preview entity.
    pub cached_pixels: u64,
}

/// Preview-side state for an image whose bytes are owned by an upper layer.
#[derive(Clone, Eq, PartialEq)]
pub enum PreviewImageLoadState {
    /// No request has been emitted yet.
    AwaitingRequest,
    /// The application is resolving the resource asynchronously.
    Loading,
    /// Validated and decoded local pixels supplied by the application boundary.
    Loaded(Arc<RenderImage>),
    /// Resource resolution failed with a user-facing message.
    Failed(String),
}

impl fmt::Debug for PreviewImageLoadState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AwaitingRequest => formatter.write_str("AwaitingRequest"),
            Self::Loading => formatter.write_str("Loading"),
            Self::Loaded(image) => formatter
                .debug_struct("Loaded")
                .field("frame_count", &image.frame_count())
                .field("first_frame_size", &image.size(0))
                .finish(),
            Self::Failed(message) => formatter.debug_tuple("Failed").field(message).finish(),
        }
    }
}

/// An inert semantic image placeholder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewImagePlaceholder {
    /// Inline render-node identity.
    pub node_id: RenderNodeId,
    /// Plain alternative text shown to the user and accessibility clients.
    pub alt_text: String,
    /// Destination retained for an application-level resource request.
    pub destination: String,
    /// Optional Markdown title.
    pub title: String,
    /// Current request state; this crate never performs the request itself.
    pub state: PreviewImageLoadState,
}

impl PreviewImagePlaceholder {
    /// Builds a placeholder without reading or decoding the destination.
    #[must_use]
    pub fn from_model(
        node_id: RenderNodeId,
        image: &ImageInline,
        text_options: PlainTextOptions,
        state: PreviewImageLoadState,
    ) -> Self {
        let mut alt_text = String::new();
        for inline in &image.alt {
            inline.append_plain_text(&mut alt_text, text_options);
        }
        Self {
            node_id,
            alt_text,
            destination: image.destination.clone(),
            title: image.title.clone(),
            state,
        }
    }
}

pub(crate) fn bounded_failure_message(message: String) -> String {
    let mut end = message.len().min(IMAGE_ERROR_MESSAGE_BYTES);
    while end > 0 && !message.is_char_boundary(end) {
        end -= 1;
    }
    message[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_failure_message_is_unicode_safe_and_bounded() {
        let message = "失败😀".repeat(1_000);
        let bounded = bounded_failure_message(message);
        assert!(bounded.len() <= IMAGE_ERROR_MESSAGE_BYTES);
        assert!(bounded.is_char_boundary(bounded.len()));
    }

    #[test]
    fn loaded_image_debug_output_never_contains_resource_bytes() {
        let encoded = gpui::Image::from_bytes(gpui::ImageFormat::Png, valid_png().to_vec());
        let decoded = match encoded.to_image_data(gpui::SvgRenderer::new(Arc::new(()))) {
            Ok(decoded) => decoded,
            Err(error) => panic!("valid PNG fixture failed to decode: {error}"),
        };
        let state = PreviewImageLoadState::Loaded(decoded);
        let debug = format!("{state:?}");
        assert!(debug.contains("frame_count: 1"));
        assert!(!debug.contains("137, 80, 78, 71"));
    }

    fn valid_png() -> &'static [u8] {
        &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00,
            0x00, 0xb5, 0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x64, 0xf8, 0x0f, 0x00, 0x01, 0x05, 0x01, 0x01, 0x27, 0x18, 0xe3, 0x66,
            0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ]
    }
}
