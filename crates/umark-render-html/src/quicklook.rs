//! Public Quick Look HTML input policy and output values.

use std::error::Error;
use std::fmt;

use umark_render_model::RenderNodeId;
use umark_theme::{MarkdownTypography, QuickLookTheme};

use crate::AttachmentManifest;

/// Fixed maximum Markdown bytes accepted by the production Quick Look FFI.
pub const MAX_QUICKLOOK_MARKDOWN_BYTES: usize = 10 * 1024 * 1024;
/// Fixed maximum HTML payload emitted by the renderer.
pub const MAX_QUICKLOOK_HTML_BYTES: usize = 16 * 1024 * 1024;
/// Fixed maximum attachment count.
pub const MAX_QUICKLOOK_ATTACHMENTS: usize = 32;

/// Bounded renderer work and output limits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuickLookRenderLimits {
    /// Maximum complete HTML document bytes.
    pub max_html_bytes: usize,
    /// Maximum top-level semantic blocks.
    pub max_top_level_blocks: usize,
    /// Maximum visible source bytes in one paragraph or heading.
    pub max_paragraph_visible_bytes: usize,
    /// Maximum visible source bytes in one code/raw block.
    pub max_code_visible_bytes: usize,
    /// Maximum body rows in one table.
    pub max_table_rows: usize,
    /// Maximum list items across the document.
    pub max_list_items: usize,
    /// Maximum image attachment requests.
    pub max_attachments: usize,
    /// Maximum recursive block/inline nesting.
    pub max_nesting_depth: usize,
    /// Maximum retained diagnostics.
    pub max_diagnostics: usize,
}

impl Default for QuickLookRenderLimits {
    fn default() -> Self {
        Self {
            max_html_bytes: MAX_QUICKLOOK_HTML_BYTES,
            max_top_level_blocks: 20_000,
            max_paragraph_visible_bytes: 1024 * 1024,
            max_code_visible_bytes: 2 * 1024 * 1024,
            max_table_rows: 2_000,
            max_list_items: 20_000,
            max_attachments: MAX_QUICKLOOK_ATTACHMENTS,
            max_nesting_depth: 128,
            max_diagnostics: 128,
        }
    }
}

impl QuickLookRenderLimits {
    pub(crate) fn validate(&self) -> Result<(), QuickLookRenderError> {
        let values = [
            ("max_html_bytes", self.max_html_bytes),
            ("max_top_level_blocks", self.max_top_level_blocks),
            (
                "max_paragraph_visible_bytes",
                self.max_paragraph_visible_bytes,
            ),
            ("max_code_visible_bytes", self.max_code_visible_bytes),
            ("max_table_rows", self.max_table_rows),
            ("max_list_items", self.max_list_items),
            ("max_attachments", self.max_attachments),
            ("max_nesting_depth", self.max_nesting_depth),
            ("max_diagnostics", self.max_diagnostics),
        ];
        if let Some((field, _)) = values.into_iter().find(|(_, value)| *value == 0) {
            return Err(QuickLookRenderError::InvalidLimit { field });
        }
        if self.max_html_bytes > MAX_QUICKLOOK_HTML_BYTES {
            return Err(QuickLookRenderError::InvalidLimit {
                field: "max_html_bytes",
            });
        }
        if self.max_attachments > MAX_QUICKLOOK_ATTACHMENTS {
            return Err(QuickLookRenderError::InvalidLimit {
                field: "max_attachments",
            });
        }
        let defaults = Self::default();
        let bounded_values = [
            (
                "max_top_level_blocks",
                self.max_top_level_blocks,
                defaults.max_top_level_blocks,
            ),
            (
                "max_paragraph_visible_bytes",
                self.max_paragraph_visible_bytes,
                defaults.max_paragraph_visible_bytes,
            ),
            (
                "max_code_visible_bytes",
                self.max_code_visible_bytes,
                defaults.max_code_visible_bytes,
            ),
            (
                "max_table_rows",
                self.max_table_rows,
                defaults.max_table_rows,
            ),
            (
                "max_list_items",
                self.max_list_items,
                defaults.max_list_items,
            ),
            (
                "max_nesting_depth",
                self.max_nesting_depth,
                defaults.max_nesting_depth,
            ),
            (
                "max_diagnostics",
                self.max_diagnostics,
                defaults.max_diagnostics,
            ),
        ];
        if let Some((field, _, _)) = bounded_values
            .into_iter()
            .find(|(_, value, maximum)| value > maximum)
        {
            return Err(QuickLookRenderError::InvalidLimit { field });
        }
        Ok(())
    }
}

/// Renderer options supplied by a platform-independent caller.
#[derive(Clone, Debug, PartialEq)]
pub struct QuickLookRenderOptions {
    /// Escaped BCP-47 language hint used on the root HTML element.
    pub language: String,
    /// Dark appearance tokens emitted under `prefers-color-scheme: dark`.
    pub dark_theme: QuickLookTheme,
    /// Shared Markdown typography converted to controlled CSS values.
    pub typography: MarkdownTypography,
    /// Work and output limits.
    pub limits: QuickLookRenderLimits,
}

impl Default for QuickLookRenderOptions {
    fn default() -> Self {
        let dark = umark_theme::catppuccin_macchiato::theme();
        let typography = umark_theme::typography::default_typography();
        Self {
            language: String::new(),
            dark_theme: dark.quicklook,
            typography: typography.markdown,
            limits: QuickLookRenderLimits::default(),
        }
    }
}

/// Stable diagnostic categories emitted without document body excerpts.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum QuickLookDiagnosticCode {
    /// Complete HTML byte limit reached.
    HtmlLimit,
    /// Top-level block count reached.
    BlockLimit,
    /// Paragraph or heading visible-byte limit reached.
    ParagraphLimit,
    /// Code or raw-source visible-byte limit reached.
    CodeLimit,
    /// Table row limit reached.
    TableRowLimit,
    /// List item limit reached.
    ListItemLimit,
    /// Attachment count limit reached.
    AttachmentLimit,
    /// Recursive nesting limit reached.
    NestingLimit,
    /// Diagnostic retention limit reached.
    DiagnosticLimit,
    /// A link was deliberately rendered inert.
    UnsafeLink,
    /// An image destination was deliberately rendered as a placeholder.
    UnsafeImage,
    /// An unsupported semantic block was rendered inertly.
    UnsupportedContent,
    /// A bounded title, language, label, or destination was shortened/omitted.
    MetadataLimit,
}

impl QuickLookDiagnosticCode {
    /// Stable lower-kebab-case spelling for versioned payload adapters.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HtmlLimit => "html-limit",
            Self::BlockLimit => "block-limit",
            Self::ParagraphLimit => "paragraph-limit",
            Self::CodeLimit => "code-limit",
            Self::TableRowLimit => "table-row-limit",
            Self::ListItemLimit => "list-item-limit",
            Self::AttachmentLimit => "attachment-limit",
            Self::NestingLimit => "nesting-limit",
            Self::DiagnosticLimit => "diagnostic-limit",
            Self::UnsafeLink => "unsafe-link",
            Self::UnsafeImage => "unsafe-image",
            Self::UnsupportedContent => "unsupported-content",
            Self::MetadataLimit => "metadata-limit",
        }
    }
}

/// Bounded, body-free evidence about a renderer fallback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuickLookDiagnostic {
    /// Stable diagnostic category.
    pub code: QuickLookDiagnosticCode,
    /// Fixed bounded explanation that never embeds Markdown body text.
    pub message: String,
    /// Optional snapshot-local semantic node identity.
    pub node_id: Option<RenderNodeId>,
}

/// Complete, self-contained HTML and its local attachment requests.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QuickLookHtmlDocument {
    /// Bounded display title, if the render model supplied one.
    pub title: Option<String>,
    /// Complete UTF-8 HTML5 document.
    pub html: String,
    /// Ordered `cid:` attachment manifest with no binary bytes.
    pub attachments: AttachmentManifest,
    /// Bounded diagnostics about explicit fallbacks.
    pub diagnostics: Vec<QuickLookDiagnostic>,
    /// Whether any semantic or output limit required a visible fallback.
    pub truncated: bool,
}

/// Failure to establish a safe renderer contract.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuickLookRenderError {
    /// The renderer-neutral document violated its own invariants.
    InvalidRenderDocument,
    /// The supplied typography was not safe to convert to CSS.
    InvalidTypography,
    /// A zero or above-hard-ceiling renderer limit was supplied.
    InvalidLimit {
        /// Rejected field.
        field: &'static str,
    },
    /// Controlled skeleton/CSS cannot fit inside the configured HTML limit.
    HtmlSkeletonTooLarge,
}

impl fmt::Display for QuickLookRenderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRenderDocument => {
                formatter.write_str("Quick Look render document is invalid")
            }
            Self::InvalidTypography => formatter.write_str("Quick Look typography is invalid"),
            Self::InvalidLimit { field } => {
                write!(formatter, "Quick Look render limit {field} is invalid")
            }
            Self::HtmlSkeletonTooLarge => {
                formatter.write_str("Quick Look HTML skeleton exceeds the output limit")
            }
        }
    }
}

impl Error for QuickLookRenderError {}
