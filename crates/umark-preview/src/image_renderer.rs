//! Inert image placeholders and resource-request state.

use umark_render_model::{ImageInline, PlainTextOptions, RenderNodeId};

const IMAGE_ERROR_MESSAGE_BYTES: usize = 512;

/// Preview-side state for an image whose bytes are owned by an upper layer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreviewImageLoadState {
    /// No request has been emitted yet.
    AwaitingRequest,
    /// The application is resolving the resource asynchronously.
    Loading,
    /// Resource resolution failed with a user-facing message.
    Failed(String),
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
}
