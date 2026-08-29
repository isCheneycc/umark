//! Markdown block presentation, estimation, and native GPUI rendering.

use std::collections::HashMap;

use gpui::{
    AnyElement, FontWeight, IntoElement as _, ParentElement as _, Styled as _, div, prelude::*, px,
};
use umark_render_model::{
    HeadingLevel, ListKind, RawBlockKind, RawDisplayHint, RenderBlock, RenderBlockKind,
    RenderInline, RenderInlineKind, RenderNodeId, TaskState,
};
use umark_theme::UmarkTheme;

use crate::code_renderer::{PreviewCodeBlock, render_code};
use crate::heading_geometry::{HeadingLayoutRegistry, MeasuredHeading};
use crate::image_renderer::PreviewImageLoadState;
use crate::inline_renderer::{PreviewInline, color_to_hsla, present_inlines, render_inlines};
use crate::preview::NativePreview;
use crate::table_renderer::{PreviewTable, render_table};
use crate::virtualization::PreviewBlockEstimate;

/// Paragraph text threshold above which bounded presentation is used.
pub const LARGE_PARAGRAPH_BYTES: usize = 1024 * 1024;
/// Descendant-node threshold above which a compound block uses bounded presentation.
pub const LARGE_BLOCK_NODES: usize = 20_000;
const PARAGRAPH_EXCERPT_BYTES: usize = 32 * 1024;
const EXCERPT_NODE_BUDGET: usize = 4_096;
const RAW_EXCERPT_BYTES: usize = 64 * 1024;

/// Renderer-owned presentation of one semantic block.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewBlockPresentation {
    /// Snapshot-local block identity.
    pub node_id: RenderNodeId,
    /// Semantic block content.
    pub content: PreviewBlockContent,
}

/// Every block semantic handled by the native preview.
#[derive(Clone, Debug, PartialEq)]
pub enum PreviewBlockContent {
    /// Ordinary paragraph.
    Paragraph(Vec<PreviewInline>),
    /// Bounded paragraph fallback.
    LargeParagraph {
        /// Safe Unicode prefix.
        excerpt: String,
        /// Bytes observed before bounded traversal stopped; the source has at least this many.
        observed_bytes_at_least: usize,
    },
    /// Bounded fallback for another oversized semantic block.
    LargeBlock {
        /// Safe Unicode plain-text prefix.
        excerpt: String,
        /// Honest fallback label.
        label: &'static str,
    },
    /// Heading with source markers omitted.
    Heading {
        /// H1 through H6.
        level: HeadingLevel,
        /// Unique renderer anchor.
        anchor: String,
        /// Inline heading content.
        inlines: Vec<PreviewInline>,
    },
    /// Nested quote blocks.
    BlockQuote(Vec<PreviewBlockPresentation>),
    /// Bullet or ordered list.
    List {
        /// Marker behavior.
        kind: ListKind,
        /// Tight or loose paragraph spacing.
        tight: bool,
        /// Direction-preserving items.
        items: Vec<PreviewListItem>,
    },
    /// Fenced or indented code.
    Code(PreviewCodeBlock),
    /// GFM table.
    Table(PreviewTable),
    /// Thematic divider.
    ThematicBreak,
    /// Inert raw or unsupported content.
    Raw(PreviewRawBlock),
    /// Metadata intentionally omitted from normal preview output.
    HiddenMetadata,
}

/// Renderer-owned list item with read-only task state.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewListItem {
    /// Snapshot-local item identity.
    pub node_id: RenderNodeId,
    /// Optional read-only task state.
    pub task: Option<TaskState>,
    /// Nested blocks.
    pub blocks: Vec<PreviewBlockPresentation>,
}

/// Inert raw-block presentation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewRawBlock {
    /// Raw classification.
    pub kind: RawBlockKind,
    /// Bounded escaped source.
    pub escaped_source: String,
    /// Whether the source was truncated.
    pub truncated: bool,
    /// User-facing label.
    pub label: &'static str,
}

/// Projects one visible block without accessing source text or parser state.
#[must_use]
pub fn present_block(block: &RenderBlock) -> PreviewBlockPresentation {
    let content = match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => {
            if inlines_exceed_budget(&paragraph.inlines) {
                PreviewBlockContent::LargeParagraph {
                    excerpt: bounded_inline_text(&paragraph.inlines, PARAGRAPH_EXCERPT_BYTES),
                    observed_bytes_at_least: inline_text_bytes_capped(
                        &paragraph.inlines,
                        LARGE_PARAGRAPH_BYTES.saturating_add(1),
                    ),
                }
            } else {
                PreviewBlockContent::Paragraph(present_inlines(&paragraph.inlines))
            }
        }
        RenderBlockKind::Heading(heading) => {
            if block_exceeds_budget(block) {
                PreviewBlockContent::LargeBlock {
                    excerpt: bounded_inline_text(&heading.inlines, PARAGRAPH_EXCERPT_BYTES),
                    label: "Large heading — view in Source",
                }
            } else {
                PreviewBlockContent::Heading {
                    level: heading.level,
                    anchor: heading.anchor.clone(),
                    inlines: present_inlines(&heading.inlines),
                }
            }
        }
        RenderBlockKind::BlockQuote(quote) => {
            if block_exceeds_budget(block) {
                PreviewBlockContent::LargeBlock {
                    excerpt: bounded_block_text(block, PARAGRAPH_EXCERPT_BYTES),
                    label: "Large block quote — view in Source",
                }
            } else {
                PreviewBlockContent::BlockQuote(quote.blocks.iter().map(present_block).collect())
            }
        }
        RenderBlockKind::List(list) => {
            if block_exceeds_budget(block) {
                PreviewBlockContent::LargeBlock {
                    excerpt: bounded_block_text(block, PARAGRAPH_EXCERPT_BYTES),
                    label: "Large list — view in Source",
                }
            } else {
                PreviewBlockContent::List {
                    kind: list.kind,
                    tight: list.tight,
                    items: list
                        .items
                        .iter()
                        .map(|item| PreviewListItem {
                            node_id: item.id,
                            task: item.task,
                            blocks: item.blocks.iter().map(present_block).collect(),
                        })
                        .collect(),
                }
            }
        }
        RenderBlockKind::CodeBlock(code) => {
            PreviewBlockContent::Code(PreviewCodeBlock::from_model(block.id, code))
        }
        RenderBlockKind::Table(table) => {
            PreviewBlockContent::Table(PreviewTable::from_model(block.id, table))
        }
        RenderBlockKind::ThematicBreak => PreviewBlockContent::ThematicBreak,
        RenderBlockKind::Raw(raw) => {
            if raw.display_hint == RawDisplayHint::HiddenMetadata
                || raw.kind == RawBlockKind::FrontMatter
            {
                PreviewBlockContent::HiddenMetadata
            } else {
                let escaped_source = bounded_prefix(&raw.source, RAW_EXCERPT_BYTES);
                PreviewBlockContent::Raw(PreviewRawBlock {
                    kind: raw.kind,
                    truncated: escaped_source.len() < raw.source.len(),
                    escaped_source,
                    label: raw_label(raw.kind),
                })
            }
        }
    };
    PreviewBlockPresentation {
        node_id: block.id,
        content,
    }
}

/// Estimates top-level heights for one width using semantic theme metrics.
#[must_use]
pub fn estimate_blocks(
    blocks: &[RenderBlock],
    width: f32,
    theme: &UmarkTheme,
) -> Vec<PreviewBlockEstimate> {
    blocks
        .iter()
        .map(|block| {
            PreviewBlockEstimate::new(block.id, estimate_block_height(block, width, theme, 0))
        })
        .collect()
}

pub(crate) fn render_block(
    block: &RenderBlock,
    theme: &UmarkTheme,
    image_states: &HashMap<RenderNodeId, PreviewImageLoadState>,
    heading_layouts: &HeadingLayoutRegistry,
    layout_frame: u128,
    request_next_frame: bool,
    cx: &gpui::Context<NativePreview>,
) -> AnyElement {
    match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => {
            if inlines_exceed_budget(&paragraph.inlines) {
                render_large_fallback(
                    bounded_inline_text(&paragraph.inlines, PARAGRAPH_EXCERPT_BYTES),
                    "Large paragraph — view in Source",
                    theme,
                )
            } else {
                render_inlines(&paragraph.inlines, theme, image_states, cx)
            }
        }
        RenderBlockKind::Heading(heading) => {
            let metrics = heading_metrics(heading.level, theme);
            let large = block_exceeds_budget(block);
            let heading_content = if large {
                render_large_fallback(
                    bounded_inline_text(&heading.inlines, PARAGRAPH_EXCERPT_BYTES),
                    "Large heading — view in Source",
                    theme,
                )
            } else {
                render_inlines(&heading.inlines, theme, image_states, cx)
            };
            MeasuredHeading::new(
                div()
                    .id(("preview-heading", block.id.get()))
                    .role(gpui::accesskit::Role::Heading)
                    .aria_level(usize::from(heading.level.number()))
                    .aria_label(bounded_inline_text(
                        &heading.inlines,
                        PARAGRAPH_EXCERPT_BYTES,
                    ))
                    .w_full()
                    .pt(px(theme.typography.markdown.heading_spacing_before))
                    .pb(px(theme.typography.markdown.heading_spacing_after))
                    .text_color(color_to_hsla(theme.markdown.heading_text))
                    .font_weight(font_weight(metrics.weight))
                    .text_size(px(metrics.size_points))
                    .line_height(px(metrics.line_height))
                    .child(heading_content)
                    .into_any_element(),
                block.id,
                heading_layouts.clone(),
                layout_frame,
                request_next_frame,
            )
            .into_any_element()
        }
        RenderBlockKind::BlockQuote(quote) => {
            if block_exceeds_budget(block) {
                return render_large_fallback(
                    bounded_block_text(block, PARAGRAPH_EXCERPT_BYTES),
                    "Large block quote — view in Source",
                    theme,
                );
            }
            let mut quoted_content = div()
                .flex()
                .flex_col()
                .min_w_0()
                .flex_1()
                .gap(px(theme.typography.markdown.paragraph_spacing))
                .text_color(color_to_hsla(theme.markdown.quote_text));
            for nested in &quote.blocks {
                quoted_content = quoted_content.child(render_block(
                    nested,
                    theme,
                    image_states,
                    heading_layouts,
                    layout_frame,
                    request_next_frame,
                    cx,
                ));
            }
            div()
                .w_full()
                .flex()
                .items_stretch()
                .gap(px(12.0))
                .px(px(theme.typography.markdown.quote_indent))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(color_to_hsla(theme.markdown.quote_background))
                .child(
                    div()
                        .w(px(4.0))
                        .flex_none()
                        .self_stretch()
                        .rounded(px(2.0))
                        .bg(color_to_hsla(theme.markdown.quote_bar)),
                )
                .child(quoted_content)
                .into_any_element()
        }
        RenderBlockKind::List(list) => {
            if block_exceeds_budget(block) {
                return render_large_fallback(
                    bounded_block_text(block, PARAGRAPH_EXCERPT_BYTES),
                    "Large list — view in Source",
                    theme,
                );
            }
            let mut content = div()
                .id(("preview-list", block.id.get()))
                .role(gpui::accesskit::Role::List)
                .flex()
                .flex_col()
                .gap(px(if list.tight {
                    2.0
                } else {
                    theme.typography.markdown.paragraph_spacing
                }));
            for (index, item) in list.items.iter().enumerate() {
                let marker = match item.task {
                    Some(TaskState::Unchecked) => "☐".to_owned(),
                    Some(TaskState::Checked) => "☑".to_owned(),
                    None => match list.kind {
                        ListKind::Bullet => "•".to_owned(),
                        ListKind::Ordered { start } => {
                            format!("{}.", start.saturating_add(index as u64))
                        }
                    },
                };
                let marker_color = match item.task {
                    Some(TaskState::Checked) => theme.markdown.task_checked,
                    Some(TaskState::Unchecked) => theme.markdown.task_unchecked,
                    None => theme.markdown.body_text,
                };
                let mut item_content = div()
                    .id(("preview-list-item", item.id.get()))
                    .role(gpui::accesskit::Role::ListItem)
                    .flex()
                    .min_w_0()
                    .gap(px(8.0))
                    .child(
                        div()
                            .min_w(px(theme.typography.markdown.list_indent / 2.0))
                            .text_right()
                            .text_color(color_to_hsla(marker_color))
                            .child(marker),
                    );
                let mut blocks = div().min_w_0().flex_1().flex().flex_col().gap(px(4.0));
                for nested in &item.blocks {
                    blocks = blocks.child(render_block(
                        nested,
                        theme,
                        image_states,
                        heading_layouts,
                        layout_frame,
                        request_next_frame,
                        cx,
                    ));
                }
                item_content = item_content.child(blocks);
                content = content.child(item_content);
            }
            content.into_any_element()
        }
        RenderBlockKind::CodeBlock(code) => render_code(block.id, code, theme, cx),
        RenderBlockKind::Table(table) => render_table(block.id, table, theme, image_states, cx),
        RenderBlockKind::ThematicBreak => div()
            .w_full()
            .h(px(1.0))
            .my(px(theme.typography.markdown.paragraph_spacing))
            .bg(color_to_hsla(theme.markdown.thematic_break))
            .into_any_element(),
        RenderBlockKind::Raw(raw) => {
            if raw.display_hint == RawDisplayHint::HiddenMetadata
                || raw.kind == RawBlockKind::FrontMatter
            {
                div().h(px(0.0)).into_any_element()
            } else {
                let excerpt = bounded_prefix(&raw.source, RAW_EXCERPT_BYTES);
                let truncated = excerpt.len() < raw.source.len();
                div()
                    .id(("preview-raw", block.id.get()))
                    .role(gpui::accesskit::Role::Code)
                    .aria_label(raw_label(raw.kind))
                    .w_full()
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(color_to_hsla(theme.markdown.raw_border))
                    .bg(color_to_hsla(theme.markdown.raw_background))
                    .text_color(color_to_hsla(theme.markdown.raw_text))
                    .font_family("Menlo")
                    .child(excerpt)
                    .when(
                        truncated
                            || matches!(
                                raw.kind,
                                RawBlockKind::UnsupportedExtension
                                    | RawBlockKind::Mermaid
                                    | RawBlockKind::PlantUml
                            ),
                        |element| {
                            element.child(div().pt(px(8.0)).text_size(px(11.0)).child(
                                if matches!(
                                    raw.kind,
                                    RawBlockKind::UnsupportedExtension
                                        | RawBlockKind::Mermaid
                                        | RawBlockKind::PlantUml
                                ) {
                                    "Unsupported extension — view in Source"
                                } else {
                                    "Large raw block — view in Source"
                                },
                            ))
                        },
                    )
                    .into_any_element()
            }
        }
    }
}

fn estimate_block_height(block: &RenderBlock, width: f32, theme: &UmarkTheme, depth: usize) -> f32 {
    let safe_width = if width.is_finite() {
        width.max(120.0)
    } else {
        720.0
    };
    let nested_width = (safe_width - depth as f32 * 20.0).max(120.0);
    let typography = &theme.typography.markdown;
    if matches!(
        block.kind,
        RenderBlockKind::Paragraph(_)
            | RenderBlockKind::Heading(_)
            | RenderBlockKind::BlockQuote(_)
            | RenderBlockKind::List(_)
    ) && block_exceeds_budget(block)
    {
        return estimated_text_height(
            PARAGRAPH_EXCERPT_BYTES,
            nested_width,
            typography.paragraph.size_points,
            typography.paragraph.line_height,
        ) + typography.paragraph_spacing;
    }
    match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => {
            let bytes = inline_text_bytes_capped(&paragraph.inlines, PARAGRAPH_EXCERPT_BYTES);
            let bounded = bytes.min(PARAGRAPH_EXCERPT_BYTES);
            estimated_text_height(
                bounded,
                nested_width,
                typography.paragraph.size_points,
                typography.paragraph.line_height,
            ) + typography.paragraph_spacing
        }
        RenderBlockKind::Heading(heading) => {
            let metrics = heading_metrics(heading.level, theme);
            estimated_text_height(
                inline_text_bytes_capped(&heading.inlines, PARAGRAPH_EXCERPT_BYTES),
                nested_width,
                metrics.size_points,
                metrics.line_height,
            ) + typography.heading_spacing_before
                + typography.heading_spacing_after
        }
        RenderBlockKind::BlockQuote(quote) => quote
            .blocks
            .iter()
            .map(|child| estimate_block_height(child, nested_width, theme, depth + 1))
            .sum::<f32>()
            .max(typography.quote.line_height),
        RenderBlockKind::List(list) => list
            .items
            .iter()
            .map(|item| {
                item.blocks
                    .iter()
                    .map(|child| estimate_block_height(child, nested_width, theme, depth + 1))
                    .sum::<f32>()
                    .max(typography.paragraph.line_height)
            })
            .sum::<f32>()
            .max(typography.paragraph.line_height),
        RenderBlockKind::CodeBlock(code) => {
            let visible_lines = code
                .literal
                .bytes()
                .filter(|byte| *byte == b'\n')
                .take(241)
                .count()
                .saturating_add(1);
            visible_lines as f32 * typography.code_block.line_height
                + typography.code_block_layout.padding_top
                + typography.code_block_layout.padding_bottom
                + typography.code_block_layout.badge_top
                + typography.code_block.line_height
        }
        RenderBlockKind::Table(table) => {
            let rows = table.body.len().min(100).saturating_add(1);
            rows as f32 * (typography.table.line_height + typography.table_cell_padding * 2.0)
                + if table.body.len() > 100 { 32.0 } else { 0.0 }
        }
        RenderBlockKind::ThematicBreak => typography.paragraph_spacing * 2.0 + 1.0,
        RenderBlockKind::Raw(raw) => {
            if raw.display_hint == RawDisplayHint::HiddenMetadata
                || raw.kind == RawBlockKind::FrontMatter
            {
                0.0
            } else {
                estimated_text_height(
                    raw.source.len().min(RAW_EXCERPT_BYTES),
                    nested_width,
                    typography.code_block.size_points,
                    typography.code_block.line_height,
                ) + 24.0
            }
        }
    }
}

fn estimated_text_height(bytes: usize, width: f32, font_size: f32, line_height: f32) -> f32 {
    let average_glyph_width = (font_size * 0.54).max(1.0);
    let bytes_per_line = (width / average_glyph_width).floor().max(1.0);
    let lines = (bytes as f32 / bytes_per_line).ceil().max(1.0);
    lines * line_height
}

fn heading_metrics(level: HeadingLevel, theme: &UmarkTheme) -> &umark_theme::TextMetrics {
    let typography = &theme.typography.markdown;
    match level {
        HeadingLevel::H1 => &typography.heading_1,
        HeadingLevel::H2 => &typography.heading_2,
        HeadingLevel::H3 => &typography.heading_3,
        HeadingLevel::H4 => &typography.heading_4,
        HeadingLevel::H5 => &typography.heading_5,
        HeadingLevel::H6 => &typography.heading_6,
    }
}

fn font_weight(weight: umark_theme::TextWeight) -> FontWeight {
    match weight {
        umark_theme::TextWeight::Regular => FontWeight::NORMAL,
        umark_theme::TextWeight::Medium => FontWeight::MEDIUM,
        umark_theme::TextWeight::Semibold => FontWeight::SEMIBOLD,
        umark_theme::TextWeight::Bold => FontWeight::BOLD,
    }
}

#[derive(Clone, Copy, Debug)]
struct PresentationBudget {
    remaining_bytes: usize,
    remaining_nodes: usize,
}

impl PresentationBudget {
    const fn standard() -> Self {
        Self {
            remaining_bytes: LARGE_PARAGRAPH_BYTES,
            remaining_nodes: LARGE_BLOCK_NODES,
        }
    }

    fn take_node(&mut self) -> bool {
        if self.remaining_nodes == 0 {
            return false;
        }
        self.remaining_nodes -= 1;
        true
    }

    fn take_bytes(&mut self, bytes: usize) -> bool {
        if bytes > self.remaining_bytes {
            return false;
        }
        self.remaining_bytes -= bytes;
        true
    }
}

pub(crate) fn block_exceeds_budget(block: &RenderBlock) -> bool {
    !visit_block_budget(block, &mut PresentationBudget::standard())
}

pub(crate) fn table_exceeds_budget(table: &umark_render_model::TableBlock) -> bool {
    let mut budget = PresentationBudget::standard();
    if !budget.take_node() || !visit_table_row_budget(&table.header, &mut budget) {
        return true;
    }
    for row in &table.body {
        if !visit_table_row_budget(row, &mut budget) {
            return true;
        }
    }
    false
}

fn inlines_exceed_budget(inlines: &[RenderInline]) -> bool {
    !visit_inlines_budget(inlines, &mut PresentationBudget::standard())
}

fn visit_block_budget(block: &RenderBlock, budget: &mut PresentationBudget) -> bool {
    if !budget.take_node() {
        return false;
    }
    match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => visit_inlines_budget(&paragraph.inlines, budget),
        RenderBlockKind::Heading(heading) => {
            budget.take_bytes(heading.anchor.len())
                && visit_inlines_budget(&heading.inlines, budget)
        }
        RenderBlockKind::BlockQuote(quote) => quote
            .blocks
            .iter()
            .all(|nested| visit_block_budget(nested, budget)),
        RenderBlockKind::List(list) => list.items.iter().all(|item| {
            budget.take_node()
                && item
                    .blocks
                    .iter()
                    .all(|nested| visit_block_budget(nested, budget))
        }),
        RenderBlockKind::CodeBlock(code) => {
            budget.take_bytes(code.literal.len())
                && budget.take_bytes(code.info.len())
                && code
                    .language
                    .as_ref()
                    .is_none_or(|language| budget.take_bytes(language.len()))
        }
        RenderBlockKind::Table(table) => {
            visit_table_row_budget(&table.header, budget)
                && table
                    .body
                    .iter()
                    .all(|row| visit_table_row_budget(row, budget))
        }
        RenderBlockKind::ThematicBreak => true,
        RenderBlockKind::Raw(raw) => budget.take_bytes(raw.source.len()),
    }
}

fn visit_table_row_budget(
    row: &umark_render_model::TableRow,
    budget: &mut PresentationBudget,
) -> bool {
    budget.take_node()
        && row
            .cells
            .iter()
            .all(|cell| budget.take_node() && visit_inlines_budget(&cell.inlines, budget))
}

fn visit_inlines_budget(inlines: &[RenderInline], budget: &mut PresentationBudget) -> bool {
    inlines.iter().all(|inline| {
        if !budget.take_node() {
            return false;
        }
        match &inline.kind {
            RenderInlineKind::Text(text) | RenderInlineKind::InlineCode(text) => {
                budget.take_bytes(text.len())
            }
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => visit_inlines_budget(children, budget),
            RenderInlineKind::Link(link) => {
                budget.take_bytes(link.destination.len())
                    && budget.take_bytes(link.title.len())
                    && visit_inlines_budget(&link.children, budget)
            }
            RenderInlineKind::Image(image) => {
                budget.take_bytes(image.destination.len())
                    && budget.take_bytes(image.title.len())
                    && visit_inlines_budget(&image.alt, budget)
            }
            RenderInlineKind::SoftBreak | RenderInlineKind::HardBreak => budget.take_bytes(1),
            RenderInlineKind::Raw(raw) => budget.take_bytes(raw.source.len()),
        }
    })
}

fn inline_text_bytes_capped(inlines: &[RenderInline], cap: usize) -> usize {
    let mut remaining = cap;
    let mut nodes = EXCERPT_NODE_BUDGET;
    consume_inline_text_bytes(inlines, &mut remaining, &mut nodes);
    cap.saturating_sub(remaining)
}

fn consume_inline_text_bytes(inlines: &[RenderInline], remaining: &mut usize, nodes: &mut usize) {
    for inline in inlines {
        if *remaining == 0 || *nodes == 0 {
            break;
        }
        *nodes -= 1;
        match &inline.kind {
            RenderInlineKind::Text(text) | RenderInlineKind::InlineCode(text) => {
                *remaining = remaining.saturating_sub(text.len().min(*remaining));
            }
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => {
                consume_inline_text_bytes(children, remaining, nodes);
            }
            RenderInlineKind::Link(link) => {
                consume_inline_text_bytes(&link.children, remaining, nodes);
            }
            RenderInlineKind::Image(image) => {
                consume_inline_text_bytes(&image.alt, remaining, nodes);
            }
            RenderInlineKind::SoftBreak | RenderInlineKind::HardBreak => {
                *remaining = remaining.saturating_sub(1);
            }
            RenderInlineKind::Raw(raw) => {
                *remaining = remaining.saturating_sub(raw.source.len().min(*remaining));
            }
        }
    }
}

pub(crate) fn bounded_inline_text(inlines: &[RenderInline], limit: usize) -> String {
    let mut output = String::with_capacity(limit.min(8 * 1024));
    let mut nodes = EXCERPT_NODE_BUDGET;
    append_bounded_inlines(inlines, limit, &mut nodes, &mut output);
    output
}

fn append_bounded_inlines(
    inlines: &[RenderInline],
    limit: usize,
    nodes: &mut usize,
    output: &mut String,
) {
    for inline in inlines {
        if output.len() >= limit || *nodes == 0 {
            break;
        }
        *nodes -= 1;
        match &inline.kind {
            RenderInlineKind::Text(text) | RenderInlineKind::InlineCode(text) => {
                append_bounded_str(output, text, limit)
            }
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => {
                append_bounded_inlines(children, limit, nodes, output)
            }
            RenderInlineKind::Link(link) => {
                append_bounded_inlines(&link.children, limit, nodes, output)
            }
            RenderInlineKind::Image(image) => {
                append_bounded_inlines(&image.alt, limit, nodes, output)
            }
            RenderInlineKind::SoftBreak => append_bounded_str(output, " ", limit),
            RenderInlineKind::HardBreak => append_bounded_str(output, "\n", limit),
            RenderInlineKind::Raw(raw) => append_bounded_str(output, &raw.source, limit),
        }
    }
}

fn append_bounded_str(output: &mut String, source: &str, limit: usize) {
    let remaining = limit.saturating_sub(output.len());
    let mut end = source.len().min(remaining);
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    output.push_str(&source[..end]);
}

fn bounded_block_text(block: &RenderBlock, limit: usize) -> String {
    let mut output = String::with_capacity(limit.min(8 * 1024));
    let mut nodes = EXCERPT_NODE_BUDGET;
    append_bounded_block(block, limit, &mut nodes, &mut output);
    output
}

fn append_bounded_block(block: &RenderBlock, limit: usize, nodes: &mut usize, output: &mut String) {
    if output.len() >= limit || *nodes == 0 {
        return;
    }
    *nodes -= 1;
    match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => {
            append_bounded_inlines(&paragraph.inlines, limit, nodes, output);
        }
        RenderBlockKind::Heading(heading) => {
            append_bounded_inlines(&heading.inlines, limit, nodes, output);
        }
        RenderBlockKind::BlockQuote(quote) => {
            for nested in &quote.blocks {
                append_bounded_block(nested, limit, nodes, output);
                append_bounded_str(output, "\n", limit);
                if output.len() >= limit || *nodes == 0 {
                    break;
                }
            }
        }
        RenderBlockKind::List(list) => {
            for item in &list.items {
                if output.len() >= limit || *nodes == 0 {
                    break;
                }
                *nodes -= 1;
                append_bounded_str(output, "• ", limit);
                for nested in &item.blocks {
                    append_bounded_block(nested, limit, nodes, output);
                    if output.len() >= limit || *nodes == 0 {
                        break;
                    }
                }
                append_bounded_str(output, "\n", limit);
            }
        }
        RenderBlockKind::CodeBlock(code) => append_bounded_str(output, &code.literal, limit),
        RenderBlockKind::Table(table) => {
            for row in std::iter::once(&table.header).chain(table.body.iter()) {
                if output.len() >= limit || *nodes == 0 {
                    break;
                }
                *nodes -= 1;
                for cell in &row.cells {
                    if *nodes == 0 {
                        break;
                    }
                    *nodes -= 1;
                    append_bounded_inlines(&cell.inlines, limit, nodes, output);
                    append_bounded_str(output, " | ", limit);
                }
                append_bounded_str(output, "\n", limit);
            }
        }
        RenderBlockKind::ThematicBreak => append_bounded_str(output, "—", limit),
        RenderBlockKind::Raw(raw) => append_bounded_str(output, &raw.source, limit),
    }
}

fn render_large_fallback(excerpt: String, label: &'static str, theme: &UmarkTheme) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(excerpt)
        .child(
            div()
                .text_size(px(11.0))
                .text_color(color_to_hsla(theme.chrome.text_muted))
                .child(label),
        )
        .into_any_element()
}

fn bounded_prefix(source: &str, limit: usize) -> String {
    let mut end = source.len().min(limit);
    while end > 0 && !source.is_char_boundary(end) {
        end -= 1;
    }
    source[..end].to_owned()
}

fn raw_label(kind: RawBlockKind) -> &'static str {
    match kind {
        RawBlockKind::Html => "Escaped raw HTML",
        RawBlockKind::FrontMatter => "Front matter",
        RawBlockKind::UnsupportedExtension => "Unsupported extension",
        RawBlockKind::Mermaid => "Mermaid diagram source",
        RawBlockKind::PlantUml => "PlantUML diagram source",
        RawBlockKind::ParseFallback => "Parse fallback",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use umark_render_model::{
        BlockQuoteBlock, CodeBlock, HeadingBlock, LinkInline, ListBlock, ListItem, ParagraphBlock,
        RawBlock, RenderInline,
    };

    fn id(value: u64) -> RenderNodeId {
        match RenderNodeId::try_new(value) {
            Ok(node_id) => node_id,
            Err(error) => panic!("valid test ID: {error}"),
        }
    }

    fn text(value: u64, source: String) -> RenderInline {
        RenderInline {
            id: id(value),
            kind: RenderInlineKind::Text(source),
        }
    }

    fn block(value: u64, kind: RenderBlockKind) -> RenderBlock {
        RenderBlock {
            id: id(value),
            kind,
        }
    }

    #[test]
    fn presents_paragraph_all_headings_quote_lists_tasks_code_and_break() {
        let paragraph = block(
            1,
            RenderBlockKind::Paragraph(umark_render_model::ParagraphBlock {
                inlines: vec![text(2, "中文 😀\0".to_owned())],
            }),
        );
        assert!(matches!(
            present_block(&paragraph).content,
            PreviewBlockContent::Paragraph(_)
        ));

        for (index, level) in [
            HeadingLevel::H1,
            HeadingLevel::H2,
            HeadingLevel::H3,
            HeadingLevel::H4,
            HeadingLevel::H5,
            HeadingLevel::H6,
        ]
        .into_iter()
        .enumerate()
        {
            let heading = block(
                index as u64 * 2 + 10,
                RenderBlockKind::Heading(HeadingBlock {
                    level,
                    anchor: format!("h{}", index + 1),
                    inlines: vec![text(index as u64 * 2 + 11, "Heading".to_owned())],
                }),
            );
            assert!(matches!(
                present_block(&heading).content,
                PreviewBlockContent::Heading { level: actual, .. } if actual == level
            ));
        }

        let quote = block(
            30,
            RenderBlockKind::BlockQuote(BlockQuoteBlock {
                blocks: vec![paragraph.clone()],
            }),
        );
        assert!(matches!(
            present_block(&quote).content,
            PreviewBlockContent::BlockQuote(_)
        ));

        let list = block(
            40,
            RenderBlockKind::List(ListBlock {
                kind: ListKind::Ordered { start: 7 },
                tight: false,
                items: vec![ListItem {
                    id: id(41),
                    task: Some(TaskState::Checked),
                    blocks: vec![paragraph],
                }],
            }),
        );
        assert!(matches!(
            present_block(&list).content,
            PreviewBlockContent::List {
                kind: ListKind::Ordered { start: 7 },
                ..
            }
        ));

        let code = block(
            50,
            RenderBlockKind::CodeBlock(CodeBlock::new(
                "x".to_owned(),
                "rust".to_owned(),
                true,
                true,
            )),
        );
        assert!(matches!(
            present_block(&code).content,
            PreviewBlockContent::Code(_)
        ));
        assert!(matches!(
            present_block(&block(60, RenderBlockKind::ThematicBreak)).content,
            PreviewBlockContent::ThematicBreak
        ));
    }

    #[test]
    fn front_matter_is_hidden_and_other_raw_is_inert_and_bounded() {
        let front_matter = block(
            1,
            RenderBlockKind::Raw(RawBlock {
                kind: RawBlockKind::FrontMatter,
                source: "---\ntitle: Secret\n---".to_owned(),
                display_hint: RawDisplayHint::HiddenMetadata,
            }),
        );
        assert!(matches!(
            present_block(&front_matter).content,
            PreviewBlockContent::HiddenMetadata
        ));

        let unsupported = block(
            2,
            RenderBlockKind::Raw(RawBlock {
                kind: RawBlockKind::UnsupportedExtension,
                source: format!("```mermaid\n{}\n```", "x".repeat(RAW_EXCERPT_BYTES + 1)),
                display_hint: RawDisplayHint::ReadOnlySource,
            }),
        );
        let PreviewBlockContent::Raw(raw) = present_block(&unsupported).content else {
            panic!("unsupported extension should be inert raw content");
        };
        assert!(raw.truncated);
        assert_eq!(raw.label, "Unsupported extension");
    }

    #[test]
    fn giant_paragraph_uses_unicode_safe_bounded_excerpt() {
        let source = "😀".repeat(LARGE_PARAGRAPH_BYTES);
        let paragraph = block(
            1,
            RenderBlockKind::Paragraph(ParagraphBlock {
                inlines: vec![text(2, source.clone())],
            }),
        );
        let PreviewBlockContent::LargeParagraph {
            excerpt,
            observed_bytes_at_least,
        } = present_block(&paragraph).content
        else {
            panic!("large paragraph must degrade");
        };
        assert_eq!(
            observed_bytes_at_least,
            LARGE_PARAGRAPH_BYTES.saturating_add(1)
        );
        assert!(source.len() >= observed_bytes_at_least);
        assert!(excerpt.len() <= PARAGRAPH_EXCERPT_BYTES);
        assert!(excerpt.is_char_boundary(excerpt.len()));
    }

    #[test]
    fn compound_and_metadata_heavy_blocks_use_one_bounded_budget() {
        let giant_text = "界".repeat(LARGE_PARAGRAPH_BYTES);
        let giant_heading = block(
            1,
            RenderBlockKind::Heading(HeadingBlock {
                level: HeadingLevel::H1,
                anchor: "large".to_owned(),
                inlines: vec![text(2, giant_text.clone())],
            }),
        );
        assert!(matches!(
            present_block(&giant_heading).content,
            PreviewBlockContent::LargeBlock {
                label: "Large heading — view in Source",
                ..
            }
        ));

        let giant_quote = block(
            3,
            RenderBlockKind::BlockQuote(BlockQuoteBlock {
                blocks: vec![block(
                    4,
                    RenderBlockKind::Paragraph(ParagraphBlock {
                        inlines: vec![text(5, giant_text.clone())],
                    }),
                )],
            }),
        );
        assert!(matches!(
            present_block(&giant_quote).content,
            PreviewBlockContent::LargeBlock {
                label: "Large block quote — view in Source",
                ..
            }
        ));

        let giant_list = block(
            6,
            RenderBlockKind::List(ListBlock {
                kind: ListKind::Bullet,
                tight: true,
                items: vec![ListItem {
                    id: id(7),
                    task: None,
                    blocks: vec![block(
                        8,
                        RenderBlockKind::Paragraph(ParagraphBlock {
                            inlines: vec![text(9, giant_text)],
                        }),
                    )],
                }],
            }),
        );
        assert!(matches!(
            present_block(&giant_list).content,
            PreviewBlockContent::LargeBlock {
                label: "Large list — view in Source",
                ..
            }
        ));

        let destination_heavy = block(
            10,
            RenderBlockKind::Paragraph(ParagraphBlock {
                inlines: vec![RenderInline {
                    id: id(11),
                    kind: RenderInlineKind::Link(LinkInline {
                        destination: "x".repeat(LARGE_PARAGRAPH_BYTES + 1),
                        title: String::new(),
                        children: vec![text(12, "bounded label".to_owned())],
                        autolink: false,
                    }),
                }],
            }),
        );
        assert!(matches!(
            present_block(&destination_heavy).content,
            PreviewBlockContent::LargeParagraph { .. }
        ));
    }

    #[test]
    fn low_byte_high_node_paragraph_stops_at_node_budget() {
        let inlines = (0..=LARGE_BLOCK_NODES)
            .map(|index| RenderInline {
                id: id(index as u64 + 2),
                kind: RenderInlineKind::SoftBreak,
            })
            .collect();
        let paragraph = block(1, RenderBlockKind::Paragraph(ParagraphBlock { inlines }));
        let PreviewBlockContent::LargeParagraph { excerpt, .. } = present_block(&paragraph).content
        else {
            panic!("high-node paragraph must degrade");
        };
        assert!(excerpt.len() <= EXCERPT_NODE_BUDGET);
    }
}
