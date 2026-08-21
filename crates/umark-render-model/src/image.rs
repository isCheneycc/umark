//! Renderer-neutral image semantics.

use crate::inline::RenderInline;

/// An image target and its semantic alternative content.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageInline {
    /// Destination exactly as provided by the parser; renderers enforce URL policy.
    pub destination: String,
    /// Optional Markdown title represented as an owned string.
    pub title: String,
    /// Inline nodes forming the alternative text.
    pub alt: Vec<RenderInline>,
}
