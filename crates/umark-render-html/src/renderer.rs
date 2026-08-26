//! Bounded semantic `RenderDocument` to complete Quick Look HTML conversion.

use std::path::{Component, Path};

use umark_render_model::{
    HeadingLevel, ImageInline, ListKind, RawBlock, RawBlockKind, RawDisplayHint, RenderBlock,
    RenderBlockKind, RenderDocument, RenderInline, RenderInlineKind, RenderNodeId, TableAlignment,
    TableCell, TableRow, TaskState,
};
use umark_theme::QuickLookTheme;

use crate::attachment_manifest::AttachmentManifest;
use crate::css::quicklook_css;
use crate::escaping::{escape_html_attribute, escaped_fragment};
use crate::links::{QuickLookLinkKind, classify_link, encode_url_attribute};
use crate::quicklook::{
    QuickLookDiagnostic, QuickLookDiagnosticCode, QuickLookHtmlDocument, QuickLookRenderError,
    QuickLookRenderOptions,
};

const CSP: &str = "default-src 'none'; script-src 'none'; connect-src 'none'; object-src 'none'; frame-src 'none'; media-src 'none'; font-src 'none'; form-action 'none'; base-uri 'none'; img-src cid:; style-src 'unsafe-inline'";
const TRUNCATION_NOTICE: &str = "<aside class=\"umark-truncation\" role=\"note\">Preview truncated — open in Umark to view the complete document.</aside>";
const DOCUMENT_SUFFIX: &str = "</main></body></html>";
const MAX_TITLE_BYTES: usize = 4 * 1024;
const MAX_DESTINATION_BYTES: usize = 4 * 1024;
const MAX_ALT_TEXT_BYTES: usize = 4 * 1024;
const MAX_LABEL_BYTES: usize = 256;

/// Renders one validated semantic document into a complete, bounded HTML5 value.
///
/// The function performs no parsing, filesystem access, network access, or
/// platform calls. Local image candidates become `cid:` attachment requests.
pub fn render_quicklook(
    document: &RenderDocument,
    light_theme: &QuickLookTheme,
    options: &QuickLookRenderOptions,
) -> Result<QuickLookHtmlDocument, QuickLookRenderError> {
    document
        .validate()
        .map_err(|_| QuickLookRenderError::InvalidRenderDocument)?;
    options.limits.validate()?;
    options
        .typography
        .validate()
        .map_err(|_| QuickLookRenderError::InvalidTypography)?;

    let mut context = RenderContext::new(options);
    let language = bounded_visible_string(&options.language, MAX_LABEL_BYTES);
    if language.truncated {
        context.mark_truncated(
            QuickLookDiagnosticCode::MetadataLimit,
            "HTML language metadata exceeded its byte limit",
            None,
        );
    }
    let css = quicklook_css(light_theme, &options.dark_theme, &options.typography);
    let prefix = format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta http-equiv=\"Content-Security-Policy\" content=\"{}\"><style>{}</style></head><body><main class=\"umark-document\">",
        escape_html_attribute(&language.value),
        escape_html_attribute(CSP),
        css,
    );
    let reserved = prefix
        .len()
        .checked_add(DOCUMENT_SUFFIX.len())
        .and_then(|value| value.checked_add(TRUNCATION_NOTICE.len()))
        .ok_or(QuickLookRenderError::HtmlSkeletonTooLarge)?;
    if reserved > options.limits.max_html_bytes {
        return Err(QuickLookRenderError::HtmlSkeletonTooLarge);
    }
    let body_limit = options.limits.max_html_bytes - reserved;
    let mut body = String::with_capacity(body_limit.min(64 * 1024));

    for (index, block) in document.blocks.iter().enumerate() {
        if index >= options.limits.max_top_level_blocks {
            context.mark_truncated(
                QuickLookDiagnosticCode::BlockLimit,
                "top-level block limit reached",
                Some(block.id),
            );
            break;
        }
        let remaining = body_limit.saturating_sub(body.len());
        let attachment_checkpoint = context.attachments.checkpoint();
        let diagnostic_checkpoint = context.diagnostics.len();
        let list_item_checkpoint = context.list_items_rendered;
        let truncated_checkpoint = context.truncated;
        let diagnostic_limit_checkpoint = context.diagnostic_limit_reported;
        let mut block_writer = HtmlWriter::new(remaining);
        if render_block(block, 0, &mut block_writer, &mut context).is_err() {
            context.attachments.rollback_to(attachment_checkpoint);
            context.diagnostics.truncate(diagnostic_checkpoint);
            context.list_items_rendered = list_item_checkpoint;
            context.truncated = truncated_checkpoint;
            context.diagnostic_limit_reported = diagnostic_limit_checkpoint;
            context.mark_truncated(
                QuickLookDiagnosticCode::HtmlLimit,
                "complete HTML byte limit reached",
                Some(block.id),
            );
            break;
        }
        body.push_str(&block_writer.output);
    }

    let title = document.metadata.title.as_deref().map(|title| {
        let bounded = bounded_visible_string(title, MAX_TITLE_BYTES);
        if bounded.truncated {
            context.mark_truncated(
                QuickLookDiagnosticCode::MetadataLimit,
                "document title exceeded its byte limit",
                None,
            );
        }
        bounded.value
    });

    let notice = if context.truncated {
        TRUNCATION_NOTICE
    } else {
        ""
    };
    let final_capacity = prefix
        .len()
        .saturating_add(body.len())
        .saturating_add(notice.len())
        .saturating_add(DOCUMENT_SUFFIX.len());
    let mut html = String::with_capacity(final_capacity);
    html.push_str(&prefix);
    html.push_str(&body);
    html.push_str(notice);
    html.push_str(DOCUMENT_SUFFIX);
    if html.len() > options.limits.max_html_bytes {
        return Err(QuickLookRenderError::HtmlSkeletonTooLarge);
    }

    Ok(QuickLookHtmlDocument {
        title,
        html,
        attachments: context.attachments,
        diagnostics: context.diagnostics,
        truncated: context.truncated,
    })
}

/// Renders with Umark's fixed light/dark Quick Look theme pair.
///
/// Platform bridges use this entry point when they do not expose theme
/// selection across their ABI. The semantic renderer and all limits remain
/// identical to [`render_quicklook`].
pub fn render_quicklook_default(
    document: &RenderDocument,
) -> Result<QuickLookHtmlDocument, QuickLookRenderError> {
    let light_theme = umark_theme::umark_light::theme();
    render_quicklook(
        document,
        &light_theme.quicklook,
        &QuickLookRenderOptions::default(),
    )
}

struct RenderContext<'a> {
    options: &'a QuickLookRenderOptions,
    attachments: AttachmentManifest,
    diagnostics: Vec<QuickLookDiagnostic>,
    list_items_rendered: usize,
    truncated: bool,
    diagnostic_limit_reported: bool,
}

impl<'a> RenderContext<'a> {
    fn new(options: &'a QuickLookRenderOptions) -> Self {
        Self {
            options,
            attachments: AttachmentManifest::default(),
            diagnostics: Vec::new(),
            list_items_rendered: 0,
            truncated: false,
            diagnostic_limit_reported: false,
        }
    }

    fn mark_truncated(
        &mut self,
        code: QuickLookDiagnosticCode,
        message: &'static str,
        node_id: Option<RenderNodeId>,
    ) {
        self.truncated = true;
        self.diagnostic(code, message, node_id);
    }

    fn diagnostic(
        &mut self,
        code: QuickLookDiagnosticCode,
        message: &'static str,
        node_id: Option<RenderNodeId>,
    ) {
        if self.diagnostics.len() < self.options.limits.max_diagnostics {
            self.diagnostics.push(QuickLookDiagnostic {
                code,
                message: message.to_owned(),
                node_id,
            });
        } else if !self.diagnostic_limit_reported {
            self.diagnostic_limit_reported = true;
            self.truncated = true;
            if let Some(last) = self.diagnostics.last_mut() {
                *last = QuickLookDiagnostic {
                    code: QuickLookDiagnosticCode::DiagnosticLimit,
                    message: "additional renderer diagnostics were omitted".to_owned(),
                    node_id: None,
                };
            }
        }
    }
}

#[derive(Debug)]
struct HtmlLimit;

type HtmlResult = Result<(), HtmlLimit>;

struct HtmlWriter {
    output: String,
    limit: usize,
}

impl HtmlWriter {
    fn new(limit: usize) -> Self {
        Self {
            output: String::with_capacity(limit.min(16 * 1024)),
            limit,
        }
    }

    fn push(&mut self, value: &str) -> HtmlResult {
        let next = self
            .output
            .len()
            .checked_add(value.len())
            .ok_or(HtmlLimit)?;
        if next > self.limit {
            return Err(HtmlLimit);
        }
        self.output.push_str(value);
        Ok(())
    }

    fn escaped_attribute(&mut self, value: &str) -> HtmlResult {
        self.escaped(value, None)
    }

    fn escaped_visible(&mut self, value: &str, budget: &mut VisibleBudget) -> HtmlResult {
        self.escaped(value, Some(budget))
    }

    fn escaped(&mut self, value: &str, mut budget: Option<&mut VisibleBudget>) -> HtmlResult {
        for character in value.chars() {
            if let Some(visible) = budget.as_deref_mut()
                && !visible.take(character.len_utf8())
            {
                break;
            }
            let escaped = escaped_fragment(character);
            if escaped.is_empty() {
                let mut encoded = [0u8; 4];
                self.push(character.encode_utf8(&mut encoded))?;
            } else {
                self.push(escaped)?;
            }
        }
        Ok(())
    }
}

struct VisibleBudget {
    remaining: usize,
    truncated: bool,
}

impl VisibleBudget {
    const fn new(remaining: usize) -> Self {
        Self {
            remaining,
            truncated: false,
        }
    }

    fn take(&mut self, bytes: usize) -> bool {
        if bytes > self.remaining {
            self.truncated = true;
            false
        } else {
            self.remaining -= bytes;
            true
        }
    }
}

fn render_block(
    block: &RenderBlock,
    depth: usize,
    writer: &mut HtmlWriter,
    context: &mut RenderContext<'_>,
) -> HtmlResult {
    if depth >= context.options.limits.max_nesting_depth {
        context.mark_truncated(
            QuickLookDiagnosticCode::NestingLimit,
            "semantic nesting limit reached",
            Some(block.id),
        );
        writer.push("<p class=\"umark-unsupported-label\">Nested content omitted</p>")?;
        return Ok(());
    }
    match &block.kind {
        RenderBlockKind::Paragraph(paragraph) => {
            writer.push("<p>")?;
            let mut budget = VisibleBudget::new(context.options.limits.max_paragraph_visible_bytes);
            render_inlines(&paragraph.inlines, depth + 1, &mut budget, writer, context)?;
            finish_visible_budget(&budget, block.id, writer, context, false)?;
            writer.push("</p>")?;
        }
        RenderBlockKind::Heading(heading) => {
            let tag = heading_tag(heading.level);
            writer.push("<")?;
            writer.push(tag)?;
            writer.push(" id=\"")?;
            let anchor = bounded_anchor(&heading.anchor, block.id);
            if anchor.truncated {
                context.mark_truncated(
                    QuickLookDiagnosticCode::MetadataLimit,
                    "heading anchor exceeded its byte limit",
                    Some(block.id),
                );
            }
            writer.escaped_attribute(&anchor.value)?;
            writer.push("\">")?;
            let mut budget = VisibleBudget::new(context.options.limits.max_paragraph_visible_bytes);
            render_inlines(&heading.inlines, depth + 1, &mut budget, writer, context)?;
            finish_visible_budget(&budget, block.id, writer, context, false)?;
            writer.push("</")?;
            writer.push(tag)?;
            writer.push(">")?;
        }
        RenderBlockKind::BlockQuote(quote) => {
            writer.push("<blockquote>")?;
            for child in &quote.blocks {
                render_block(child, depth + 1, writer, context)?;
            }
            writer.push("</blockquote>")?;
        }
        RenderBlockKind::List(list) => {
            let (tag, start) = match list.kind {
                ListKind::Bullet => ("ul", None),
                ListKind::Ordered { start } => ("ol", Some(start)),
            };
            writer.push("<")?;
            writer.push(tag)?;
            if let Some(start) = start {
                writer.push(" start=\"")?;
                writer.push(&start.to_string())?;
                writer.push("\"")?;
            }
            writer.push(">")?;
            for item in &list.items {
                if context.list_items_rendered >= context.options.limits.max_list_items {
                    context.mark_truncated(
                        QuickLookDiagnosticCode::ListItemLimit,
                        "list item limit reached",
                        Some(item.id),
                    );
                    writer.push("<li class=\"umark-unsupported-label\">…</li>")?;
                    break;
                }
                context.list_items_rendered += 1;
                if item.task.is_some() {
                    writer.push("<li class=\"umark-task-item\">")?;
                    render_task_marker(item.task, writer)?;
                } else {
                    writer.push("<li>")?;
                }
                for child in &item.blocks {
                    render_block(child, depth + 1, writer, context)?;
                }
                writer.push("</li>")?;
            }
            writer.push("</")?;
            writer.push(tag)?;
            writer.push(">")?;
        }
        RenderBlockKind::CodeBlock(code) => {
            writer.push("<section class=\"umark-code\">")?;
            if let Some(language) = &code.language {
                writer.push("<div class=\"umark-code-label\">")?;
                let label = bounded_visible_string(language, MAX_LABEL_BYTES);
                writer.escaped_attribute(&label.value)?;
                if label.truncated {
                    writer.push("…")?;
                    context.mark_truncated(
                        QuickLookDiagnosticCode::MetadataLimit,
                        "code language label exceeded its byte limit",
                        Some(block.id),
                    );
                }
                writer.push("</div>")?;
            }
            writer.push("<pre><code>")?;
            let mut budget = VisibleBudget::new(context.options.limits.max_code_visible_bytes);
            writer.escaped_visible(&code.literal, &mut budget)?;
            finish_visible_budget(&budget, block.id, writer, context, true)?;
            writer.push("</code></pre></section>")?;
        }
        RenderBlockKind::Table(table) => {
            writer.push("<div class=\"umark-table-scroll\"><table><thead>")?;
            render_table_row(
                &table.header,
                &table.alignments,
                true,
                depth,
                writer,
                context,
            )?;
            writer.push("</thead><tbody>")?;
            for (row_index, row) in table.body.iter().enumerate() {
                if row_index >= context.options.limits.max_table_rows {
                    context.mark_truncated(
                        QuickLookDiagnosticCode::TableRowLimit,
                        "table row limit reached",
                        Some(row.id),
                    );
                    writer.push("<tr><td colspan=\"")?;
                    writer.push(&table.alignments.len().to_string())?;
                    writer.push("\">…</td></tr>")?;
                    break;
                }
                render_table_row(row, &table.alignments, false, depth, writer, context)?;
            }
            writer.push("</tbody></table></div>")?;
        }
        RenderBlockKind::ThematicBreak => writer.push("<hr>")?,
        RenderBlockKind::Raw(raw) => render_raw_block(raw, block.id, writer, context)?,
    }
    Ok(())
}

fn render_task_marker(task: Option<TaskState>, writer: &mut HtmlWriter) -> HtmlResult {
    match task {
        Some(TaskState::Checked) => writer.push(
            "<span class=\"umark-task-marker checked\" aria-hidden=\"true\"></span><span class=\"visually-hidden\">Checked task. </span>",
        ),
        Some(TaskState::Unchecked) => writer.push(
            "<span class=\"umark-task-marker\" aria-hidden=\"true\"></span><span class=\"visually-hidden\">Unchecked task. </span>",
        ),
        None => Ok(()),
    }
}

fn render_table_row(
    row: &TableRow,
    alignments: &[TableAlignment],
    header: bool,
    depth: usize,
    writer: &mut HtmlWriter,
    context: &mut RenderContext<'_>,
) -> HtmlResult {
    writer.push("<tr>")?;
    for (cell, alignment) in row.cells.iter().zip(alignments) {
        render_table_cell(cell, *alignment, header, depth, writer, context)?;
    }
    writer.push("</tr>")
}

fn render_table_cell(
    cell: &TableCell,
    alignment: TableAlignment,
    header: bool,
    depth: usize,
    writer: &mut HtmlWriter,
    context: &mut RenderContext<'_>,
) -> HtmlResult {
    let tag = if header { "th" } else { "td" };
    writer.push("<")?;
    writer.push(tag)?;
    if let Some(class) = alignment_class(alignment) {
        writer.push(" class=\"")?;
        writer.push(class)?;
        writer.push("\"")?;
    }
    writer.push(">")?;
    let mut budget = VisibleBudget::new(context.options.limits.max_paragraph_visible_bytes);
    render_inlines(&cell.inlines, depth + 1, &mut budget, writer, context)?;
    finish_visible_budget(&budget, cell.id, writer, context, false)?;
    writer.push("</")?;
    writer.push(tag)?;
    writer.push(">")
}

fn render_raw_block(
    raw: &RawBlock,
    id: RenderNodeId,
    writer: &mut HtmlWriter,
    context: &mut RenderContext<'_>,
) -> HtmlResult {
    if raw.display_hint == RawDisplayHint::HiddenMetadata || raw.kind == RawBlockKind::FrontMatter {
        return Ok(());
    }
    let label = match raw.kind {
        RawBlockKind::Html => "Raw HTML — displayed as inert source",
        RawBlockKind::Mermaid => "Mermaid is unsupported in Quick Look",
        RawBlockKind::PlantUml => "PlantUML is unsupported in Quick Look",
        RawBlockKind::UnsupportedExtension => "Unsupported extension",
        RawBlockKind::ParseFallback => "Unstructured Markdown fallback",
        RawBlockKind::FrontMatter => return Ok(()),
    };
    context.diagnostic(
        QuickLookDiagnosticCode::UnsupportedContent,
        "unsupported content was rendered inertly",
        Some(id),
    );
    writer.push(
        "<section class=\"umark-raw umark-unsupported\"><div class=\"umark-unsupported-label\">",
    )?;
    writer.push(label)?;
    writer.push("</div><pre><code>")?;
    let mut budget = VisibleBudget::new(context.options.limits.max_code_visible_bytes);
    writer.escaped_visible(&raw.source, &mut budget)?;
    finish_visible_budget(&budget, id, writer, context, true)?;
    writer.push("</code></pre></section>")
}

fn render_inlines(
    inlines: &[RenderInline],
    depth: usize,
    budget: &mut VisibleBudget,
    writer: &mut HtmlWriter,
    context: &mut RenderContext<'_>,
) -> HtmlResult {
    if depth >= context.options.limits.max_nesting_depth {
        budget.truncated = true;
        context.mark_truncated(
            QuickLookDiagnosticCode::NestingLimit,
            "inline nesting limit reached",
            inlines.first().map(|inline| inline.id),
        );
        return Ok(());
    }
    for inline in inlines {
        if budget.truncated {
            break;
        }
        match &inline.kind {
            RenderInlineKind::Text(text) => writer.escaped_visible(text, budget)?,
            RenderInlineKind::Emphasis(children) => {
                writer.push("<em>")?;
                render_inlines(children, depth + 1, budget, writer, context)?;
                writer.push("</em>")?;
            }
            RenderInlineKind::Strong(children) => {
                writer.push("<strong>")?;
                render_inlines(children, depth + 1, budget, writer, context)?;
                writer.push("</strong>")?;
            }
            RenderInlineKind::Strikethrough(children) => {
                writer.push("<del>")?;
                render_inlines(children, depth + 1, budget, writer, context)?;
                writer.push("</del>")?;
            }
            RenderInlineKind::InlineCode(code) => {
                writer.push("<code>")?;
                writer.escaped_visible(code, budget)?;
                writer.push("</code>")?;
            }
            RenderInlineKind::Link(link) => {
                render_link(inline.id, link, depth, budget, writer, context)?;
            }
            RenderInlineKind::Image(image) => {
                render_image(inline.id, image, writer, context)?;
            }
            RenderInlineKind::SoftBreak => writer.push("\n")?,
            RenderInlineKind::HardBreak => writer.push("<br>")?,
            RenderInlineKind::Raw(raw) => {
                writer.push("<span class=\"umark-link-unsupported\">")?;
                writer.escaped_visible(&raw.source, budget)?;
                writer.push("</span>")?;
            }
        }
    }
    Ok(())
}

fn render_link(
    id: RenderNodeId,
    link: &umark_render_model::LinkInline,
    depth: usize,
    budget: &mut VisibleBudget,
    writer: &mut HtmlWriter,
    context: &mut RenderContext<'_>,
) -> HtmlResult {
    let destination_bounded = link.destination.len() <= MAX_DESTINATION_BYTES;
    let kind = if destination_bounded {
        classify_link(&link.destination)
    } else {
        QuickLookLinkKind::Unsupported
    };
    match kind {
        QuickLookLinkKind::External | QuickLookLinkKind::LocalAnchor => {
            writer.push("<a href=\"")?;
            let encoded = encode_url_attribute(&link.destination);
            writer.escaped_attribute(&encoded)?;
            writer.push("\" rel=\"noopener noreferrer\"")?;
            if !link.title.is_empty() && link.title.len() <= MAX_LABEL_BYTES {
                writer.push(" title=\"")?;
                writer.escaped_attribute(&link.title)?;
                writer.push("\"")?;
            } else if link.title.len() > MAX_LABEL_BYTES {
                context.mark_truncated(
                    QuickLookDiagnosticCode::MetadataLimit,
                    "link title exceeded its byte limit",
                    Some(id),
                );
            }
            writer.push(">")?;
            render_inlines(&link.children, depth + 1, budget, writer, context)?;
            writer.push("</a>")?;
        }
        QuickLookLinkKind::RelativeInert => {
            writer.push("<span class=\"umark-link-inert\" aria-label=\"Relative link\">")?;
            render_inlines(&link.children, depth + 1, budget, writer, context)?;
            writer.push("</span>")?;
        }
        QuickLookLinkKind::Unsupported => {
            context.diagnostic(
                QuickLookDiagnosticCode::UnsafeLink,
                "unsafe or unsupported link destination was rendered inertly",
                Some(id),
            );
            writer.push("<span class=\"umark-link-inert umark-link-unsupported\" aria-label=\"Unsupported link\">")?;
            render_inlines(&link.children, depth + 1, budget, writer, context)?;
            writer.push("</span>")?;
        }
    }
    Ok(())
}

fn render_image(
    id: RenderNodeId,
    image: &ImageInline,
    writer: &mut HtmlWriter,
    context: &mut RenderContext<'_>,
) -> HtmlResult {
    let alt = collect_plain_text(&image.alt, MAX_ALT_TEXT_BYTES);
    if alt.truncated {
        context.mark_truncated(
            QuickLookDiagnosticCode::MetadataLimit,
            "image alternative text exceeded its byte limit",
            Some(id),
        );
    }
    let destination_safe = image.destination.len() <= MAX_DESTINATION_BYTES
        && is_safe_attachment_destination(&image.destination);
    if destination_safe && context.attachments.len() < context.options.limits.max_attachments {
        let media_type_hint = media_type_hint(&image.destination).map(str::to_owned);
        let content_id = context.attachments.push(
            image.destination.clone(),
            alt.value.clone(),
            media_type_hint,
        );
        writer.push("<figure><img src=\"cid:")?;
        writer.push(&content_id)?;
        writer.push("\" alt=\"")?;
        writer.escaped_attribute(&alt.value)?;
        writer.push("\"")?;
        if !image.title.is_empty() && image.title.len() <= MAX_LABEL_BYTES {
            writer.push(" title=\"")?;
            writer.escaped_attribute(&image.title)?;
            writer.push("\"")?;
        } else if image.title.len() > MAX_LABEL_BYTES {
            context.mark_truncated(
                QuickLookDiagnosticCode::MetadataLimit,
                "image title exceeded its byte limit",
                Some(id),
            );
        }
        writer.push(">")?;
        if !alt.value.is_empty() {
            writer.push("<figcaption>")?;
            writer.escaped_attribute(&alt.value)?;
            writer.push("</figcaption>")?;
        }
        writer.push("</figure>")?;
    } else {
        if destination_safe {
            context.mark_truncated(
                QuickLookDiagnosticCode::AttachmentLimit,
                "attachment count limit reached",
                Some(id),
            );
        } else {
            context.diagnostic(
                QuickLookDiagnosticCode::UnsafeImage,
                "unsafe or unsupported image destination was rendered as a placeholder",
                Some(id),
            );
        }
        let message = unsafe_image_placeholder_message(&image.destination);
        render_image_placeholder(writer, &alt.value, message)?;
    }
    Ok(())
}

fn render_image_placeholder(writer: &mut HtmlWriter, alt: &str, message: &str) -> HtmlResult {
    let visible_alt = if alt.is_empty() { "Image" } else { alt };
    writer.push("<span class=\"umark-image-placeholder\" role=\"img\" aria-label=\"")?;
    writer.escaped_attribute(visible_alt)?;
    writer.push(" — ")?;
    writer.escaped_attribute(message)?;
    writer.push("\"><span class=\"umark-image-placeholder-icon\" aria-hidden=\"true\">▧</span><span class=\"umark-image-placeholder-copy\"><strong>")?;
    writer.escaped_attribute(visible_alt)?;
    writer.push("</strong><span>")?;
    writer.escaped_attribute(message)?;
    writer.push("</span></span></span>")
}

fn unsafe_image_placeholder_message(destination: &str) -> &'static str {
    let lowercase = destination.to_ascii_lowercase();
    if lowercase.starts_with("http:") || lowercase.starts_with("https:") {
        "Remote image not loaded"
    } else if lowercase.starts_with("umark-temp-asset:") {
        "Temporary asset unavailable"
    } else if destination
        .split('/')
        .any(|component| component == ".." || component.eq_ignore_ascii_case("%2e%2e"))
    {
        "Traversal image rejected"
    } else {
        "Image rejected by Quick Look safety policy"
    }
}

fn finish_visible_budget(
    budget: &VisibleBudget,
    id: RenderNodeId,
    writer: &mut HtmlWriter,
    context: &mut RenderContext<'_>,
    code: bool,
) -> HtmlResult {
    if budget.truncated {
        writer.push("…")?;
        context.mark_truncated(
            if code {
                QuickLookDiagnosticCode::CodeLimit
            } else {
                QuickLookDiagnosticCode::ParagraphLimit
            },
            if code {
                "code or raw-source visible-byte limit reached"
            } else {
                "paragraph or heading visible-byte limit reached"
            },
            Some(id),
        );
    }
    Ok(())
}

fn heading_tag(level: HeadingLevel) -> &'static str {
    match level {
        HeadingLevel::H1 => "h1",
        HeadingLevel::H2 => "h2",
        HeadingLevel::H3 => "h3",
        HeadingLevel::H4 => "h4",
        HeadingLevel::H5 => "h5",
        HeadingLevel::H6 => "h6",
    }
}

fn alignment_class(alignment: TableAlignment) -> Option<&'static str> {
    match alignment {
        TableAlignment::None | TableAlignment::Left => None,
        TableAlignment::Center => Some("align-center"),
        TableAlignment::Right => Some("align-right"),
    }
}

fn is_safe_attachment_destination(destination: &str) -> bool {
    if destination.is_empty()
        || destination.contains('\0')
        || destination.contains('?')
        || destination.contains('#')
        || destination.contains('\\')
        || destination.starts_with('/')
    {
        return false;
    }
    let Some(decoded) = percent_decode_destination(destination) else {
        return false;
    };
    if decoded.contains('\0')
        || decoded.contains('?')
        || decoded.contains('#')
        || decoded.contains('\\')
        || decoded.starts_with('/')
        || has_uri_scheme(&decoded)
    {
        return false;
    }
    let mut has_normal = false;
    for component in Path::new(&decoded).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(_) => has_normal = true,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_normal
}

fn percent_decode_destination(destination: &str) -> Option<String> {
    let bytes = destination.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            let decoded = hex_value(high)?
                .checked_mul(16)?
                .checked_add(hex_value(low)?)?;
            if matches!(decoded, 0 | b'/' | b'\\') {
                return None;
            }
            output.push(decoded);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn has_uri_scheme(destination: &str) -> bool {
    let Some(colon) = destination.find(':') else {
        return false;
    };
    if destination[..colon].contains('/') {
        return false;
    }
    let mut characters = destination[..colon].chars();
    let Some(first) = characters.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
}

fn media_type_hint(destination: &str) -> Option<&'static str> {
    let extension = Path::new(destination).extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("png") {
        Some("image/png")
    } else if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") {
        Some("image/jpeg")
    } else if extension.eq_ignore_ascii_case("webp") {
        Some("image/webp")
    } else {
        None
    }
}

struct BoundedString {
    value: String,
    truncated: bool,
}

fn bounded_visible_string(value: &str, max_bytes: usize) -> BoundedString {
    let mut output = String::with_capacity(value.len().min(max_bytes));
    let mut consumed = 0usize;
    let mut truncated = false;
    for character in value.chars() {
        let length = character.len_utf8();
        if consumed.saturating_add(length) > max_bytes {
            truncated = true;
            break;
        }
        consumed += length;
        if character == '\0' {
            output.push('␀');
        } else {
            output.push(character);
        }
    }
    BoundedString {
        value: output,
        truncated,
    }
}

fn bounded_anchor(anchor: &str, id: RenderNodeId) -> BoundedString {
    let bounded = bounded_visible_string(anchor, MAX_LABEL_BYTES);
    if bounded.truncated {
        BoundedString {
            value: format!("umark-heading-{id}"),
            truncated: true,
        }
    } else {
        bounded
    }
}

fn collect_plain_text(inlines: &[RenderInline], max_bytes: usize) -> BoundedString {
    let mut output = String::with_capacity(max_bytes.min(1024));
    let mut remaining = max_bytes;
    let mut truncated = false;
    append_plain_text(inlines, &mut output, &mut remaining, &mut truncated, 0);
    BoundedString {
        value: output,
        truncated,
    }
}

fn append_plain_text(
    inlines: &[RenderInline],
    output: &mut String,
    remaining: &mut usize,
    truncated: &mut bool,
    depth: usize,
) {
    if depth >= 128 {
        *truncated = true;
        return;
    }
    for inline in inlines {
        if *truncated {
            return;
        }
        match &inline.kind {
            RenderInlineKind::Text(text) | RenderInlineKind::InlineCode(text) => {
                append_bounded_plain(text, output, remaining, truncated);
            }
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => {
                append_plain_text(children, output, remaining, truncated, depth + 1);
            }
            RenderInlineKind::Link(link) => {
                append_plain_text(&link.children, output, remaining, truncated, depth + 1);
            }
            RenderInlineKind::Image(image) => {
                append_plain_text(&image.alt, output, remaining, truncated, depth + 1);
            }
            RenderInlineKind::SoftBreak | RenderInlineKind::HardBreak => {
                append_bounded_plain(" ", output, remaining, truncated);
            }
            RenderInlineKind::Raw(_) => {}
        }
    }
}

fn append_bounded_plain(
    value: &str,
    output: &mut String,
    remaining: &mut usize,
    truncated: &mut bool,
) {
    for character in value.chars() {
        let bytes = character.len_utf8();
        if bytes > *remaining {
            *truncated = true;
            return;
        }
        *remaining -= bytes;
        if character == '\0' {
            output.push('␀');
        } else {
            output.push(character);
        }
    }
}
