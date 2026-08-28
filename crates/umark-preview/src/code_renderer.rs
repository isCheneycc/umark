//! Bounded code-block presentation and native rendering.

use gpui::{
    AnyElement, ClipboardItem, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use umark_render_model::{CodeBlock, RenderNodeId};
use umark_theme::{CodeBlockMetrics, UmarkTheme};

use crate::inline_renderer::color_to_hsla;
use crate::preview::NativePreview;

/// Code byte threshold above which bounded fallback presentation is used.
pub const LARGE_CODE_BYTES: usize = 2 * 1024 * 1024;
/// Code line threshold above which bounded fallback presentation is used.
pub const LARGE_CODE_LINES: usize = 20_000;
const CODE_EXCERPT_BYTES: usize = 64 * 1024;
const CODE_EXCERPT_LINES: usize = 240;
const CODE_INFO_EXCERPT_BYTES: usize = 1_024;

/// Whether the full code literal or a bounded excerpt is presented.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PreviewCodeDisplay {
    /// Full code is safe to shape.
    Full,
    /// Only a bounded prefix is presented; Source remains authoritative.
    BoundedExcerpt,
}

/// Bounded knowledge of a code literal's line count.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PreviewCodeLineCount {
    /// The complete literal was scanned and has this exact line count.
    Exact(usize),
    /// Scanning stopped after proving the literal has at least this many lines.
    AtLeast(usize),
    /// The byte threshold already required fallback, so no line scan was performed.
    NotCountedByteLimit,
}

/// Pure horizontal geometry shared by Preview assertions and renderer styles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewCodeGeometry {
    /// Code chrome left relative to its semantic parent content bounds.
    pub box_left: f32,
    /// Code chrome right relative to its semantic parent content bounds.
    pub box_right: f32,
    /// Code text left relative to its semantic parent content bounds.
    pub text_left: f32,
    /// Width available to the no-wrap code body.
    pub text_width: f32,
}

impl PreviewCodeGeometry {
    /// Resolves finite code geometry for one parent width.
    pub fn try_new(parent_width: f32, metrics: CodeBlockMetrics) -> Result<Self, &'static str> {
        if !parent_width.is_finite() || parent_width <= 0.0 || metrics.validate().is_err() {
            return Err("preview code geometry requires finite validated metrics");
        }
        let box_right = parent_width - metrics.outer_margin_x;
        let box_left = metrics.outer_margin_x;
        let text_width = box_right - box_left - metrics.padding_x * 2.0;
        if box_right <= box_left || text_width <= 0.0 {
            return Err("preview code geometry has no positive content width");
        }
        Ok(Self {
            box_left,
            box_right,
            text_left: box_left + metrics.padding_x,
            text_width,
        })
    }
}

/// Renderer-owned code-block presentation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewCodeBlock {
    /// Snapshot-local block identity.
    pub node_id: RenderNodeId,
    /// Full literal for ordinary blocks or bounded excerpt for large blocks.
    pub visible_literal: String,
    /// Original byte length.
    pub original_bytes: usize,
    /// Exact or deliberately bounded knowledge of the original line count.
    pub line_count: PreviewCodeLineCount,
    /// Unicode-safe bounded fence info string.
    pub info: String,
    /// Language badge derived by Markdown Core.
    pub language: Option<String>,
    /// Whether the presentation is degraded.
    pub display: PreviewCodeDisplay,
}

impl PreviewCodeBlock {
    /// Builds a bounded presentation without executing or parsing the literal.
    #[must_use]
    pub fn from_model(node_id: RenderNodeId, code: &CodeBlock) -> Self {
        let original_bytes = code.literal.len();
        let byte_large = original_bytes > LARGE_CODE_BYTES;
        let line_count = if byte_large {
            PreviewCodeLineCount::NotCountedByteLimit
        } else {
            capped_line_count(&code.literal, LARGE_CODE_LINES.saturating_add(1))
        };
        let metadata_large = code.info.len() > CODE_INFO_EXCERPT_BYTES
            || code
                .language
                .as_ref()
                .is_some_and(|language| language.len() > CODE_INFO_EXCERPT_BYTES);
        let large =
            byte_large || matches!(line_count, PreviewCodeLineCount::AtLeast(_)) || metadata_large;
        let visible_literal = if large {
            bounded_code_excerpt(&code.literal)
        } else {
            code.literal.clone()
        };
        Self {
            node_id,
            visible_literal,
            original_bytes,
            line_count,
            info: bounded_prefix(&code.info, CODE_INFO_EXCERPT_BYTES),
            language: code
                .language
                .as_deref()
                .map(|language| bounded_prefix(language, CODE_INFO_EXCERPT_BYTES)),
            display: if large {
                PreviewCodeDisplay::BoundedExcerpt
            } else {
                PreviewCodeDisplay::Full
            },
        }
    }

    /// Returns the exact copy payload when the full literal is present.
    ///
    /// Giant-block fallbacks deliberately return `None` so rendering and
    /// interaction never clone the complete multi-megabyte model value.
    #[must_use]
    pub fn copy_text(&self) -> Option<&str> {
        (self.display == PreviewCodeDisplay::Full).then_some(self.visible_literal.as_str())
    }
}

pub(crate) fn render_code(
    node_id: RenderNodeId,
    code: &CodeBlock,
    theme: &UmarkTheme,
    cx: &gpui::Context<NativePreview>,
) -> AnyElement {
    let presentation = PreviewCodeBlock::from_model(node_id, code);
    let layout = theme.typography.markdown.code_block_layout;
    let mut header = div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(layout.badge_right))
        .pt(px(layout.badge_top))
        .pb(px(layout.padding_top / 2.0))
        .border_b_1()
        .border_color(color_to_hsla(theme.markdown.code_border))
        .text_size(px(11.0))
        .text_color(color_to_hsla(theme.chrome.text_muted));
    let mut metadata = div().flex().items_center().gap(px(8.0));
    if let Some(language) = &presentation.language {
        metadata = metadata.child(
            div()
                .px(px(5.0))
                .py(px(2.0))
                .rounded(px(3.0))
                .bg(color_to_hsla(theme.chrome.hover))
                .child(language.clone()),
        );
    }
    if !presentation.info.is_empty() {
        metadata = metadata.child(presentation.info.clone());
    }
    if presentation.language.is_none() && presentation.info.is_empty() {
        metadata = metadata.child("Code");
    }
    header = header.child(metadata);
    if let Some(copy_text) = presentation.copy_text() {
        let copy_text = copy_text.to_owned();
        let click_text = copy_text.clone();
        let keyboard_text = copy_text;
        header = header.child(
            div()
                .id(("copy-preview-code", node_id.get()))
                .role(gpui::accesskit::Role::Button)
                .aria_label("Copy code")
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .hover(|style| style.bg(color_to_hsla(theme.chrome.hover)))
                .on_click(cx.listener(move |preview, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(click_text.clone()));
                    preview.copy_code_requested(click_text.clone(), cx);
                }))
                .on_key_down(
                    cx.listener(move |preview, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.write_to_clipboard(ClipboardItem::new_string(keyboard_text.clone()));
                            preview.copy_code_requested(keyboard_text.clone(), cx);
                            cx.stop_propagation();
                        }
                    }),
                )
                .child("Copy"),
        );
    } else {
        header = header.child("Copy available in Source");
    }

    let mut container = div()
        .id(("preview-code", node_id.get()))
        .role(gpui::accesskit::Role::Code)
        .aria_label("Markdown code block")
        .w_full()
        .overflow_hidden()
        .rounded(px(layout.corner_radius))
        .border_1()
        .border_color(color_to_hsla(theme.markdown.code_border))
        .bg(color_to_hsla(theme.markdown.code_background))
        .text_color(color_to_hsla(theme.markdown.code_text))
        .child(header)
        .child(
            div()
                .id(("preview-code-scroll", node_id.get()))
                .overflow_x_scroll()
                .px(px(layout.padding_x))
                .pt(px(layout.padding_top))
                .pb(px(layout.padding_bottom))
                .font_family("Menlo")
                .text_size(px(theme.typography.markdown.code_block.size_points))
                .line_height(px(theme.typography.markdown.code_block.line_height))
                .whitespace_nowrap()
                .child(presentation.visible_literal),
        );
    if presentation.display == PreviewCodeDisplay::BoundedExcerpt {
        container = container.child(
            div()
                .px(px(layout.padding_x))
                .pb(px(layout.padding_bottom))
                .text_size(px(11.0))
                .text_color(color_to_hsla(theme.chrome.text_muted))
                .child("Large code block — view in Source"),
        );
    }
    div()
        .w_full()
        .px(px(layout.outer_margin_x))
        .child(container)
        .into_any_element()
}

fn capped_line_count(source: &str, cap: usize) -> PreviewCodeLineCount {
    let mut lines = 1usize;
    for byte in source.bytes() {
        if byte == b'\n' {
            lines = lines.saturating_add(1);
            if lines >= cap {
                return PreviewCodeLineCount::AtLeast(cap);
            }
        }
    }
    PreviewCodeLineCount::Exact(lines)
}

fn bounded_code_excerpt(source: &str) -> String {
    let mut byte_end = source.len().min(CODE_EXCERPT_BYTES);
    while byte_end > 0 && !source.is_char_boundary(byte_end) {
        byte_end -= 1;
    }
    let prefix = &source[..byte_end];
    let line_end = prefix
        .char_indices()
        .filter(|(_, character)| *character == '\n')
        .nth(CODE_EXCERPT_LINES)
        .map_or(prefix.len(), |(index, _)| index);
    prefix[..line_end].to_owned()
}

fn bounded_prefix(source: &str, limit: usize) -> String {
    let mut end = source.len().min(limit);
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    source[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> RenderNodeId {
        match RenderNodeId::try_new(1) {
            Ok(node_id) => node_id,
            Err(error) => panic!("valid test ID: {error}"),
        }
    }

    #[test]
    fn ordinary_code_preserves_info_spaces_unicode_and_nul() {
        let model = CodeBlock::new(
            "  中文 😀\0\nnext\n".to_owned(),
            "rust extra".to_owned(),
            true,
            true,
        );
        let preview = PreviewCodeBlock::from_model(id(), &model);
        assert_eq!(preview.display, PreviewCodeDisplay::Full);
        assert_eq!(preview.visible_literal, model.literal);
        assert_eq!(preview.language.as_deref(), Some("rust"));
        assert_eq!(preview.line_count, PreviewCodeLineCount::Exact(3));
        assert_eq!(preview.copy_text(), Some(model.literal.as_str()));
    }

    #[test]
    fn giant_code_is_bounded_by_bytes_and_lines() {
        let by_bytes = CodeBlock::new("😀".repeat(LARGE_CODE_BYTES), String::new(), true, true);
        let preview = PreviewCodeBlock::from_model(id(), &by_bytes);
        assert_eq!(preview.display, PreviewCodeDisplay::BoundedExcerpt);
        assert_eq!(
            preview.line_count,
            PreviewCodeLineCount::NotCountedByteLimit
        );
        assert!(preview.visible_literal.len() <= CODE_EXCERPT_BYTES);
        assert_eq!(preview.copy_text(), None);
        assert!(
            preview
                .visible_literal
                .is_char_boundary(preview.visible_literal.len())
        );

        let by_lines = CodeBlock::new(
            "x\n".repeat(LARGE_CODE_LINES + 1),
            String::new(),
            true,
            true,
        );
        let preview = PreviewCodeBlock::from_model(id(), &by_lines);
        assert_eq!(preview.display, PreviewCodeDisplay::BoundedExcerpt);
        assert_eq!(
            preview.line_count,
            PreviewCodeLineCount::AtLeast(LARGE_CODE_LINES + 1)
        );
        assert!(preview.visible_literal.lines().count() <= CODE_EXCERPT_LINES + 1);

        let metadata_heavy = CodeBlock::new(
            "safe".to_owned(),
            "r".repeat(CODE_INFO_EXCERPT_BYTES + 1),
            true,
            true,
        );
        let preview = PreviewCodeBlock::from_model(id(), &metadata_heavy);
        assert_eq!(preview.display, PreviewCodeDisplay::BoundedExcerpt);
        assert!(preview.info.len() <= CODE_INFO_EXCERPT_BYTES);
    }

    #[test]
    fn shared_metrics_resolve_preview_box_and_text_columns() {
        let metrics = umark_theme::umark_light()
            .typography
            .markdown
            .code_block_layout;
        let geometry = PreviewCodeGeometry::try_new(400.0, metrics)
            .unwrap_or_else(|error| panic!("preview code geometry: {error}"));
        assert_eq!(geometry.box_left, 20.0);
        assert_eq!(geometry.box_right, 380.0);
        assert_eq!(geometry.text_left, 36.0);
        assert_eq!(geometry.text_width, 328.0);
    }
}
