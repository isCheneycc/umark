//! Bounded, renderer-neutral HTML generation for Umark export surfaces.

#![forbid(unsafe_code)]

pub mod attachment_manifest;
mod css;
pub mod escaping;
pub mod links;
pub mod quicklook;
pub mod renderer;

pub use attachment_manifest::{AttachmentManifest, QuickLookAttachmentRequest};
pub use quicklook::{
    QuickLookDiagnostic, QuickLookDiagnosticCode, QuickLookHtmlDocument, QuickLookRenderError,
    QuickLookRenderLimits, QuickLookRenderOptions,
};
pub use renderer::{render_quicklook, render_quicklook_default};

#[cfg(test)]
mod tests;
