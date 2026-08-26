//! Attachment requests emitted by the pure HTML renderer.

/// One local image that the platform Quick Look layer may resolve and attach.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuickLookAttachmentRequest {
    /// Renderer-generated, document-local Content-ID.
    pub content_id: String,
    /// Relative Markdown image destination; never an absolute disk path.
    pub destination: String,
    /// Bounded visible alternative text.
    pub alt_text: String,
    /// Best-effort media type derived only from the destination extension.
    pub media_type_hint: Option<String>,
}

/// Ordered image requests referenced by `cid:` URLs in the generated HTML.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AttachmentManifest {
    requests: Vec<QuickLookAttachmentRequest>,
}

impl AttachmentManifest {
    /// Returns requests in first-appearance order.
    #[must_use]
    pub fn requests(&self) -> &[QuickLookAttachmentRequest] {
        &self.requests
    }

    /// Consumes the manifest and returns its ordered requests.
    #[must_use]
    pub fn into_requests(self) -> Vec<QuickLookAttachmentRequest> {
        self.requests
    }

    /// Returns the number of requested attachments.
    #[must_use]
    pub fn len(&self) -> usize {
        self.requests.len()
    }

    /// Reports whether no image attachment was requested.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }

    pub(crate) fn checkpoint(&self) -> usize {
        self.requests.len()
    }

    pub(crate) fn rollback_to(&mut self, checkpoint: usize) {
        self.requests.truncate(checkpoint);
    }

    pub(crate) fn push(
        &mut self,
        destination: String,
        alt_text: String,
        media_type_hint: Option<String>,
    ) -> String {
        let content_id = format!("umark-image-{}", self.requests.len() + 1);
        self.requests.push(QuickLookAttachmentRequest {
            content_id: content_id.clone(),
            destination,
            alt_text,
            media_type_hint,
        });
        content_id
    }
}
