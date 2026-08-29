//! Bounded semantic regions for structured Rich Editor blocks.
//!
//! The projection keeps canonical Markdown in [`umark_document::DocumentBuffer`]. Descriptors
//! in this module retain only typed source geometry and small, explicitly
//! bounded labels needed by the presentation layer.

use umark_document::{AnchorBias, DocumentBuffer, SourceSpan, TextAnchor, Utf8Offset};
use umark_markdown::{
    Editability, MarkerKind, MarkerMap, ParsedBlock, ParsedBlockKind, ParsedDocument, ParsedInline,
    ParsedInlineKind, SourceMap,
};
use umark_render_model::{
    CodeBlock, ListBlock, ListKind, RawBlock, RawBlockKind, RawDisplayHint, RenderBlock,
    RenderBlockKind, RenderInline, RenderInlineKind, RenderNodeId, TableAlignment, TableBlock,
    TaskState,
};

use crate::paragraph::project_inline_extent_into;
use crate::projection::{
    ProjectionError, RichBlockKind, RichBlockProjection, RichStyleKind, RichStyleRun,
};
use crate::projection_map::{
    VisualSegmentKind, VisualSource, VisualSourceMap, VisualSourceMapBuilder,
};
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

/// Maximum bytes retained by one semantic descriptor label.
pub const MAX_SEMANTIC_LABEL_BYTES: usize = 512;
/// Maximum bytes retained for an inert raw-source excerpt.
pub const MAX_RAW_EXCERPT_BYTES: usize = 4 * 1024;
/// Maximum table columns projected into the native read-only surface.
pub const MAX_TABLE_COLUMNS: usize = 128;
/// Maximum table rows projected into the native read-only surface.
pub const MAX_TABLE_ROWS: usize = 1_024;
/// Maximum table cells projected into the native read-only surface.
pub const MAX_TABLE_CELLS: usize = 4_096;
/// Maximum aggregate cell-label bytes retained for one projected table.
pub const MAX_TABLE_TEXT_BYTES: usize = 1024 * 1024;
/// Maximum semantic regions retained for one top-level structured block.
pub const MAX_SEMANTIC_REGIONS_PER_BLOCK: usize = 8_192;
/// Maximum supported visual list nesting before bounded Split fallback.
pub const MAX_LIST_DEPTH: usize = 128;

/// A small UTF-8 label with explicit truncation state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoundedText {
    text: String,
    truncated: bool,
}

impl BoundedText {
    /// Copies at most `limit` bytes, always stopping on a UTF-8 boundary.
    #[must_use]
    pub fn new(value: &str, limit: usize) -> Self {
        if value.len() <= limit {
            return Self {
                text: value.to_owned(),
                truncated: false,
            };
        }
        let mut end = limit.min(value.len());
        while end > 0 && !value.is_char_boundary(end) {
            end -= 1;
        }
        Self {
            text: value[..end].to_owned(),
            truncated: true,
        }
    }

    /// Returns the bounded UTF-8 value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Returns whether bytes were omitted.
    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.truncated
    }
}

/// How an image destination may be handled by a later resource loader.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ImageResourceKind {
    /// No destination was supplied.
    Empty,
    /// A relative local resource may be resolved by the workspace layer later.
    LocalRelative,
    /// An absolute local path is present but is not read by the Rich Editor.
    LocalAbsolute,
    /// A Recovery-bound Umark internal URI resolved only by the application.
    Temporary,
    /// A network URL is deliberately not loaded by the Rich Editor.
    Remote,
    /// An embedded data URL is deliberately not decoded by the Rich Editor.
    Data,
    /// A non-file scheme or otherwise unsupported target.
    Unsupported,
}

/// Bounded image metadata; it never contains decoded image bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageSemanticDescriptor {
    /// Resource-lane classification without I/O.
    pub resource: ImageResourceKind,
    /// Bounded destination spelling.
    pub destination: BoundedText,
    /// Bounded optional title.
    pub title: BoundedText,
    /// Bounded plain alternative text.
    pub alt: BoundedText,
}

/// Bounded fenced-code metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodeSemanticDescriptor {
    /// Complete info string, bounded for presentation.
    pub info: BoundedText,
    /// First language token, when present.
    pub language: Option<BoundedText>,
    /// Whether the lossless opening and closing fences are currently visible.
    ///
    /// The presentation layer uses this explicit projection fact to exchange
    /// the resting chrome insets for the two source fence rows without
    /// changing the code block's outer geometry.
    pub syntax_fences_visible: bool,
}

/// Bounded inert-raw metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RawSemanticDescriptor {
    /// Parser classification; raw source remains inert.
    pub kind: RawBlockKind,
    /// Bounded, explicit presentation label derived from accepted parser facts.
    pub label: BoundedText,
    /// Parser-supplied display policy.
    pub display_hint: RawDisplayHint,
    /// Small source excerpt for diagnostics or a collapsed card.
    pub excerpt: BoundedText,
}

/// Bounded table-cell presentation metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableCellSemanticDescriptor {
    /// Zero-based row, including header at row zero.
    pub row: usize,
    /// Zero-based column.
    pub column: usize,
    /// Whether this cell belongs to the header.
    pub header: bool,
    /// Declared column alignment.
    pub alignment: TableAlignment,
    /// Bounded semantic cell text.
    pub text: BoundedText,
}

/// Typed semantic meaning for one bounded visual/source region.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RichSemanticRegionKind {
    /// Ordered or bullet list container.
    List {
        /// List marker behavior.
        kind: ListKind,
        /// Tight versus loose paragraph spacing.
        tight: bool,
    },
    /// One list item.
    ListItem {
        /// Zero-based item position within its list.
        index: usize,
    },
    /// One inactive unordered-list marker rendered as a native circle.
    BulletMarker,
    /// One atomic task checkbox.
    TaskCheckbox(TaskState),
    /// One quote level.
    BlockQuote,
    /// One losslessly editable paragraph inside a quote.
    QuoteParagraph,
    /// A closed exact fenced-code body.
    FencedCode(CodeSemanticDescriptor),
    /// Zero-width presentation anchor for a fenced-code info badge.
    FencedCodeInfo(CodeSemanticDescriptor),
    /// A non-editable thematic divider.
    ThematicBreak,
    /// A bounded native table container.
    Table {
        /// Total row count, including the header.
        rows: usize,
        /// Declared column count.
        columns: usize,
    },
    /// One atomic table cell.
    TableCell(TableCellSemanticDescriptor),
    /// Inert raw, front-matter, or unsupported source.
    Raw(RawSemanticDescriptor),
    /// Atomic image placeholder metadata.
    Image(ImageSemanticDescriptor),
}

/// One typed semantic region within a top-level projected block.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RichSemanticRegion {
    /// Snapshot-local semantic identity.
    pub node_id: RenderNodeId,
    /// Exact canonical source geometry.
    pub source_span: SourceSpan,
    /// Block-local visual UTF-8 geometry.
    pub visual_range: VisualRange<VisualUtf8Offset>,
    /// Semantic nesting depth below the top-level block.
    pub depth: u32,
    /// Bounded semantic payload.
    pub kind: RichSemanticRegionKind,
}

#[derive(Clone, Debug)]
struct RegionDraft {
    node_id: RenderNodeId,
    source_span: SourceSpan,
    depth: u32,
    kind: RichSemanticRegionKind,
}

/// One structured block plus its bounded semantic regions.
pub(crate) struct StructuredProjection {
    pub(crate) block: RichBlockProjection,
    pub(crate) regions: Vec<RichSemanticRegion>,
}

/// Projects a non-paragraph/non-heading top-level block when its exact proof is
/// supported. `None` requests the caller's whole-block inert fallback.
pub(crate) fn project_structured_block(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    render: &RenderBlock,
    parsed_document: &ParsedDocument,
) -> Result<Option<StructuredProjection>, ProjectionError> {
    let result = match (&parsed.kind, &render.kind) {
        (ParsedBlockKind::List, RenderBlockKind::List(list)) => {
            project_list(document, parsed, list, &parsed_document.marker_map)?
        }
        (ParsedBlockKind::BlockQuote, RenderBlockKind::BlockQuote(quote)) => {
            project_quote(document, parsed, &quote.blocks, &parsed_document.marker_map)?
        }
        (ParsedBlockKind::CodeBlock, RenderBlockKind::CodeBlock(code)) => {
            project_code(document, parsed, code, &parsed_document.marker_map)?
        }
        (ParsedBlockKind::Table, RenderBlockKind::Table(table)) => {
            project_table(document, parsed, table, &parsed_document.source_map)?
        }
        (ParsedBlockKind::ThematicBreak, RenderBlockKind::ThematicBreak) => {
            project_thematic(document, parsed, &parsed_document.marker_map)?
        }
        (ParsedBlockKind::FrontMatter | ParsedBlockKind::Raw, RenderBlockKind::Raw(raw)) => {
            project_raw(document, parsed, raw)?
        }
        _ => None,
    };
    Ok(result)
}

/// Collects image regions after a paragraph or heading has built its exact
/// inline map. A zipper mismatch fails closed for the entire top-level block.
pub(crate) fn image_regions_for_block(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    render_inlines: &[RenderInline],
    map: &VisualSourceMap,
) -> Result<Option<Vec<RichSemanticRegion>>, ProjectionError> {
    let mut drafts = Vec::new();
    if !collect_image_drafts(&parsed.inlines, render_inlines, 0, &mut drafts) {
        return Ok(None);
    }
    finalize_regions(document, map, drafts).map(Some)
}

fn project_list(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    list: &ListBlock,
    markers: &MarkerMap,
) -> Result<Option<StructuredProjection>, ProjectionError> {
    if parsed.editability != Editability::LosslessEditable
        || parsed.children.len() != list.items.len()
    {
        return Ok(None);
    }
    let mut builder = VisualSourceMapBuilder::new();
    let mut styles = Vec::new();
    let mut drafts = Vec::new();
    if !project_list_into(
        document,
        parsed,
        list,
        markers,
        0,
        &mut builder,
        &mut styles,
        &mut drafts,
    )? {
        return Ok(None);
    }
    let visual_map = builder.finish();
    let regions = finalize_regions(document, &visual_map, drafts)?;
    Ok(Some(StructuredProjection {
        block: RichBlockProjection {
            node_id: Some(parsed.id),
            source_anchor: TextAnchor::before(parsed.span.start()),
            source_span: parsed.span,
            content_span: parsed.content_span,
            kind: RichBlockKind::List {
                kind: list.kind,
                tight: list.tight,
            },
            editability: Editability::LosslessEditable,
            visual_map,
            style_runs: styles,
        },
        regions,
    }))
}

#[allow(clippy::too_many_arguments)]
fn project_list_into(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    list: &ListBlock,
    markers: &MarkerMap,
    depth: u32,
    builder: &mut VisualSourceMapBuilder,
    styles: &mut Vec<RichStyleRun>,
    drafts: &mut Vec<RegionDraft>,
) -> Result<bool, ProjectionError> {
    if parsed.kind != ParsedBlockKind::List
        || parsed.editability != Editability::LosslessEditable
        || parsed.children.len() != list.items.len()
        || drafts.len() >= MAX_SEMANTIC_REGIONS_PER_BLOCK
    {
        return Ok(false);
    }
    drafts.push(RegionDraft {
        node_id: parsed.id,
        source_span: parsed.span,
        depth,
        kind: RichSemanticRegionKind::List {
            kind: list.kind,
            tight: list.tight,
        },
    });
    let mut cursor = parsed.span.start();
    for (index, (parsed_item, render_item)) in parsed.children.iter().zip(&list.items).enumerate() {
        if parsed_item.id != render_item.id
            || parsed_item.kind != ParsedBlockKind::ListItem
            || parsed_item.editability != Editability::LosslessEditable
            || parsed_item.span.start() < cursor
            || parsed_item.span.end() > parsed.span.end()
            || drafts.len() >= MAX_SEMANTIC_REGIONS_PER_BLOCK
        {
            return Ok(false);
        }
        if !push_structural_gap(
            document,
            SourceSpan::try_new(cursor, parsed_item.span.start())?,
            builder,
        )? {
            return Ok(false);
        }
        let Some(list_marker) = unique_marker(markers, parsed_item.id, MarkerKind::ListMarker)?
        else {
            return Ok(false);
        };
        if list_marker.start() < parsed_item.span.start()
            || list_marker.end() > parsed_item.span.end()
        {
            return Ok(false);
        }
        if !push_structural_gap(
            document,
            SourceSpan::try_new(parsed_item.span.start(), list_marker.start())?,
            builder,
        )? {
            return Ok(false);
        }
        let Ok(nesting) = usize::try_from(depth / 2) else {
            return Ok(false);
        };
        if nesting > MAX_LIST_DEPTH {
            return Ok(false);
        }
        if nesting != 0 {
            let indentation = "  ".repeat(nesting);
            let _ = builder.push_owned(
                VisualSource::Anchor(TextAnchor::before(list_marker.start())),
                VisualSegmentKind::AtomicSemantic,
                &indentation,
            )?;
        }
        let marker_text = match list.kind {
            ListKind::Bullet => "• ".to_owned(),
            ListKind::Ordered { .. } => {
                let mut value = bounded_source_text(document, list_marker, 16)?.text;
                value.push(' ');
                value
            }
        };
        let marker_visual = builder.push_owned(
            VisualSource::Span(list_marker),
            VisualSegmentKind::AtomicSemantic,
            &marker_text,
        )?;
        styles.push(RichStyleRun {
            range: marker_visual,
            kind: RichStyleKind::ListMarker,
        });
        if matches!(list.kind, ListKind::Bullet) {
            drafts.push(RegionDraft {
                node_id: parsed_item.id,
                source_span: list_marker,
                depth: depth.saturating_add(2),
                kind: RichSemanticRegionKind::BulletMarker,
            });
        }
        let mut item_cursor = list_marker.end();
        match render_item.task {
            Some(task) => {
                let Some(task_marker) =
                    unique_marker(markers, parsed_item.id, MarkerKind::TaskCheckbox)?
                else {
                    return Ok(false);
                };
                if task_marker.start() < item_cursor || task_marker.end() > parsed_item.span.end() {
                    return Ok(false);
                }
                if !push_structural_gap(
                    document,
                    SourceSpan::try_new(item_cursor, task_marker.start())?,
                    builder,
                )? {
                    return Ok(false);
                }
                let task_visual = builder.push_owned(
                    VisualSource::Span(task_marker),
                    VisualSegmentKind::AtomicSemantic,
                    match task {
                        TaskState::Checked => "☑ ",
                        TaskState::Unchecked => "☐ ",
                    },
                )?;
                styles.push(RichStyleRun {
                    range: task_visual,
                    kind: RichStyleKind::TaskCheckbox,
                });
                drafts.push(RegionDraft {
                    node_id: parsed_item.id,
                    source_span: task_marker,
                    depth: depth.saturating_add(2),
                    kind: RichSemanticRegionKind::TaskCheckbox(task),
                });
                item_cursor = task_marker.end();
            }
            None => {
                if unique_marker(markers, parsed_item.id, MarkerKind::TaskCheckbox)?.is_some() {
                    return Ok(false);
                }
            }
        }
        if parsed_item.children.len() != render_item.blocks.len() {
            return Ok(false);
        }
        for (parsed_child, render_child) in parsed_item.children.iter().zip(&render_item.blocks) {
            if parsed_child.id != render_child.id
                || parsed_child.span.start() < item_cursor
                || parsed_child.span.end() > parsed_item.span.end()
            {
                return Ok(false);
            }
            if !push_structural_gap(
                document,
                SourceSpan::try_new(item_cursor, parsed_child.span.start())?,
                builder,
            )? {
                return Ok(false);
            }
            if !project_nested_block(
                document,
                parsed_child,
                render_child,
                markers,
                depth.saturating_add(2),
                builder,
                styles,
                drafts,
            )? {
                return Ok(false);
            }
            item_cursor = parsed_child.span.end();
        }
        if !push_structural_gap(
            document,
            SourceSpan::try_new(item_cursor, parsed_item.span.end())?,
            builder,
        )? {
            return Ok(false);
        }
        drafts.push(RegionDraft {
            node_id: parsed_item.id,
            source_span: parsed_item.span,
            depth: depth.saturating_add(1),
            kind: RichSemanticRegionKind::ListItem { index },
        });
        cursor = parsed_item.span.end();
    }
    push_structural_gap(
        document,
        SourceSpan::try_new(cursor, parsed.span.end())?,
        builder,
    )
}

#[allow(clippy::too_many_arguments)]
fn project_nested_block(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    render: &RenderBlock,
    markers: &MarkerMap,
    depth: u32,
    builder: &mut VisualSourceMapBuilder,
    styles: &mut Vec<RichStyleRun>,
    drafts: &mut Vec<RegionDraft>,
) -> Result<bool, ProjectionError> {
    match (&parsed.kind, &render.kind) {
        (ParsedBlockKind::Paragraph, RenderBlockKind::Paragraph(paragraph)) => {
            if parsed.editability != Editability::LosslessEditable {
                return Ok(false);
            }
            let first_style = styles.len();
            let start = builder.current_utf8();
            project_inline_extent_into(
                document,
                parsed.span,
                &parsed.inlines,
                &paragraph.inlines,
                markers,
                true,
                builder,
                styles,
            )?;
            let end = builder.current_utf8();
            if start < end {
                styles.insert(
                    first_style,
                    RichStyleRun {
                        range: VisualRange::try_new(start, end)?,
                        kind: RichStyleKind::Paragraph,
                    },
                );
            }
            if !collect_image_drafts(&parsed.inlines, &paragraph.inlines, depth, drafts) {
                return Ok(false);
            }
            Ok(true)
        }
        (ParsedBlockKind::List, RenderBlockKind::List(list)) => project_list_into(
            document, parsed, list, markers, depth, builder, styles, drafts,
        ),
        (ParsedBlockKind::CodeBlock, RenderBlockKind::CodeBlock(code)) => project_code_into(
            document, parsed, code, markers, depth, builder, styles, drafts,
        ),
        _ => Ok(false),
    }
}

fn project_quote(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    render_blocks: &[RenderBlock],
    markers: &MarkerMap,
) -> Result<Option<StructuredProjection>, ProjectionError> {
    if parsed.editability != Editability::LosslessEditable
        || !quote_subtree_is_plain(document, parsed, render_blocks)?
    {
        return Ok(None);
    }
    let mut drafts = Vec::new();
    collect_quote_drafts(document, parsed, render_blocks, 0, &mut drafts)?;
    if drafts.len() > MAX_SEMANTIC_REGIONS_PER_BLOCK {
        return Ok(None);
    }
    let mut quote_markers = Vec::new();
    collect_quote_markers(parsed, markers, &mut quote_markers);
    quote_markers.sort_by_key(|span| (span.start(), span.end()));
    if quote_markers.is_empty()
        || quote_markers
            .windows(2)
            .any(|pair| pair[0].end() > pair[1].start())
    {
        return Ok(None);
    }
    let mut builder = VisualSourceMapBuilder::new();
    let mut styles = Vec::new();
    let mut cursor = parsed.span.start();
    for marker in quote_markers {
        if marker.start() < cursor || marker.end() > parsed.span.end() {
            return Ok(None);
        }
        if cursor < marker.start() {
            push_quote_text_and_line_prefix(
                document,
                SourceSpan::try_new(cursor, marker.start())?,
                &mut builder,
            )?;
        }
        let bar = builder.push_owned(
            VisualSource::Span(marker),
            VisualSegmentKind::AtomicSemantic,
            "│",
        )?;
        styles.push(RichStyleRun {
            range: bar,
            kind: RichStyleKind::BlockQuote,
        });
        cursor = marker.end();
        if cursor < parsed.span.end() && source_byte(document, cursor)? == Some(b' ') {
            let end = Utf8Offset::new(cursor.get().saturating_add(1));
            builder.push_hidden(SourceSpan::try_new(cursor, end)?)?;
            cursor = end;
        }
    }
    if cursor < parsed.span.end() {
        push_quote_text_and_line_prefix(
            document,
            SourceSpan::try_new(cursor, parsed.span.end())?,
            &mut builder,
        )?;
    }
    let visual_map = builder.finish();
    let full = VisualRange::try_new(VisualUtf8Offset::new(0), visual_map.len_utf8())?;
    if !full.is_empty() {
        styles.insert(
            0,
            RichStyleRun {
                range: full,
                kind: RichStyleKind::BlockQuote,
            },
        );
    }
    let regions = finalize_regions(document, &visual_map, drafts)?;
    Ok(Some(StructuredProjection {
        block: RichBlockProjection {
            node_id: Some(parsed.id),
            source_anchor: TextAnchor::before(parsed.span.start()),
            source_span: parsed.span,
            content_span: parsed.content_span,
            kind: RichBlockKind::BlockQuote,
            editability: Editability::LosslessEditable,
            visual_map,
            style_runs: styles,
        },
        regions,
    }))
}

fn project_code(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    code: &CodeBlock,
    markers: &MarkerMap,
) -> Result<Option<StructuredProjection>, ProjectionError> {
    let mut builder = VisualSourceMapBuilder::new();
    let mut styles = Vec::new();
    let mut drafts = Vec::new();
    if !project_code_into(
        document,
        parsed,
        code,
        markers,
        0,
        &mut builder,
        &mut styles,
        &mut drafts,
    )? {
        return Ok(Some(project_inert_code(document, parsed, code)?));
    }
    let visual_map = builder.finish();
    let regions = finalize_regions(document, &visual_map, drafts)?;
    Ok(Some(StructuredProjection {
        block: RichBlockProjection {
            node_id: Some(parsed.id),
            source_anchor: TextAnchor::before(parsed.span.start()),
            source_span: parsed.span,
            content_span: parsed.content_span,
            kind: RichBlockKind::FencedCode,
            editability: Editability::LosslessEditable,
            visual_map,
            style_runs: styles,
        },
        regions,
    }))
}

fn project_inert_code(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    code: &CodeBlock,
) -> Result<StructuredProjection, ProjectionError> {
    let label = if !code.fenced {
        "Indented Code"
    } else if !code.closed {
        "Unclosed Fenced Code"
    } else {
        "Ambiguous Fenced Code"
    };
    let excerpt = bounded_source_text(document, parsed.span, MAX_RAW_EXCERPT_BYTES)?;
    let mut display = String::with_capacity(
        label
            .len()
            .saturating_add(1)
            .saturating_add(excerpt.as_str().len())
            .saturating_add(1),
    );
    display.push_str(label);
    if !excerpt.as_str().is_empty() {
        display.push('\n');
        display.push_str(excerpt.as_str());
    }
    if excerpt.is_truncated() {
        display.push('…');
    }
    let mut builder = VisualSourceMapBuilder::new();
    let visual = builder.push_owned(
        VisualSource::Span(parsed.span),
        VisualSegmentKind::AtomicSemantic,
        &display,
    )?;
    let visual_map = builder.finish();
    let regions = finalize_regions(
        document,
        &visual_map,
        vec![RegionDraft {
            node_id: parsed.id,
            source_span: parsed.span,
            depth: 0,
            kind: RichSemanticRegionKind::Raw(RawSemanticDescriptor {
                kind: RawBlockKind::ParseFallback,
                label: BoundedText::new(label, MAX_SEMANTIC_LABEL_BYTES),
                display_hint: RawDisplayHint::ReadOnlySource,
                excerpt,
            }),
        }],
    )?;
    Ok(StructuredProjection {
        block: RichBlockProjection {
            node_id: Some(parsed.id),
            source_anchor: TextAnchor::before(parsed.span.start()),
            source_span: parsed.span,
            content_span: None,
            kind: RichBlockKind::Raw(RawBlockKind::ParseFallback),
            editability: Editability::ReadOnlyStructured,
            visual_map,
            style_runs: vec![RichStyleRun {
                range: visual,
                kind: RichStyleKind::RawBlock,
            }],
        },
        regions,
    })
}

#[allow(clippy::too_many_arguments)]
fn project_code_into(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    code: &CodeBlock,
    markers: &MarkerMap,
    depth: u32,
    builder: &mut VisualSourceMapBuilder,
    styles: &mut Vec<RichStyleRun>,
    drafts: &mut Vec<RegionDraft>,
) -> Result<bool, ProjectionError> {
    if parsed.kind != ParsedBlockKind::CodeBlock
        || parsed.editability != Editability::LosslessEditable
        || !code.fenced
        || !code.closed
        || drafts.len() >= MAX_SEMANTIC_REGIONS_PER_BLOCK
    {
        return Ok(false);
    }
    let Some(content) = parsed.content_span else {
        return Ok(false);
    };
    let Some(open) = unique_marker(markers, parsed.id, MarkerKind::CodeFenceOpen)? else {
        return Ok(false);
    };
    let Some(close) = unique_marker(markers, parsed.id, MarkerKind::CodeFenceClose)? else {
        return Ok(false);
    };
    let info_marker = unique_marker(markers, parsed.id, MarkerKind::CodeFenceInfo)?;
    if open.start() < parsed.span.start()
        || open.end() > content.start()
        || content.end() > close.start()
        || close.end() > parsed.span.end()
        || !source_span_equals(document, content, &code.literal)?
    {
        return Ok(false);
    }
    match (code.info.is_empty(), info_marker) {
        (true, Some(_)) | (false, None) => return Ok(false),
        (false, Some(info)) => {
            if info.start() < open.end()
                || info.end() > content.start()
                || !source_span_equals(document, info, &code.info)?
            {
                return Ok(false);
            }
            drafts.push(RegionDraft {
                node_id: parsed.id,
                source_span: info,
                depth: depth.saturating_add(1),
                kind: RichSemanticRegionKind::FencedCodeInfo(CodeSemanticDescriptor {
                    info: BoundedText::new(&code.info, MAX_SEMANTIC_LABEL_BYTES),
                    language: code
                        .language
                        .as_deref()
                        .map(|value| BoundedText::new(value, MAX_SEMANTIC_LABEL_BYTES)),
                    syntax_fences_visible: false,
                }),
            });
        }
        (true, None) => {}
    }
    builder.push_hidden(SourceSpan::try_new(parsed.span.start(), open.start())?)?;
    builder.push_hidden_marker(open, MarkerKind::CodeFenceOpen)?;
    builder.push_hidden(SourceSpan::try_new(open.end(), content.start())?)?;
    let start = builder.current_utf8();
    if content.is_empty() {
        builder.push_empty_identity(TextAnchor::before(content.start()));
    } else {
        let _ = builder.push_source(document, content, VisualSegmentKind::EditableIdentity)?;
    }
    let end = builder.current_utf8();
    builder.push_hidden(SourceSpan::try_new(content.end(), close.start())?)?;
    builder.push_hidden_marker(close, MarkerKind::CodeFenceClose)?;
    builder.push_hidden(SourceSpan::try_new(close.end(), parsed.span.end())?)?;
    if start < end {
        styles.push(RichStyleRun {
            range: VisualRange::try_new(start, end)?,
            kind: RichStyleKind::CodeBlock,
        });
    }
    drafts.push(RegionDraft {
        node_id: parsed.id,
        source_span: parsed.span,
        depth,
        kind: RichSemanticRegionKind::FencedCode(CodeSemanticDescriptor {
            info: BoundedText::new(&code.info, MAX_SEMANTIC_LABEL_BYTES),
            language: code
                .language
                .as_deref()
                .map(|value| BoundedText::new(value, MAX_SEMANTIC_LABEL_BYTES)),
            syntax_fences_visible: false,
        }),
    });
    Ok(true)
}

fn project_thematic(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    markers: &MarkerMap,
) -> Result<Option<StructuredProjection>, ProjectionError> {
    let Some(marker) = unique_marker(markers, parsed.id, MarkerKind::ThematicBreak)? else {
        return Ok(None);
    };
    if marker.start() < parsed.span.start() || marker.end() > parsed.span.end() {
        return Ok(None);
    }
    let mut builder = VisualSourceMapBuilder::new();
    builder.push_hidden(SourceSpan::try_new(parsed.span.start(), marker.start())?)?;
    let visual = builder.push_owned(
        VisualSource::Span(marker),
        VisualSegmentKind::AtomicSemantic,
        "────────",
    )?;
    builder.push_hidden(SourceSpan::try_new(marker.end(), parsed.span.end())?)?;
    let visual_map = builder.finish();
    let drafts = vec![RegionDraft {
        node_id: parsed.id,
        source_span: marker,
        depth: 0,
        kind: RichSemanticRegionKind::ThematicBreak,
    }];
    let regions = finalize_regions(document, &visual_map, drafts)?;
    Ok(Some(StructuredProjection {
        block: RichBlockProjection {
            node_id: Some(parsed.id),
            source_anchor: TextAnchor::before(parsed.span.start()),
            source_span: parsed.span,
            content_span: None,
            kind: RichBlockKind::ThematicBreak,
            editability: Editability::ReadOnlyStructured,
            visual_map,
            style_runs: vec![RichStyleRun {
                range: visual,
                kind: RichStyleKind::ThematicBreak,
            }],
        },
        regions,
    }))
}

fn project_table(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    table: &TableBlock,
    source_map: &SourceMap,
) -> Result<Option<StructuredProjection>, ProjectionError> {
    if table.validate().is_err()
        || table.alignments.len() > MAX_TABLE_COLUMNS
        || table.body.len().saturating_add(1) > MAX_TABLE_ROWS
    {
        return Ok(None);
    }
    let rows = core::iter::once(&table.header).chain(&table.body);
    let cell_count = rows.clone().map(|row| row.cells.len()).sum::<usize>();
    if cell_count > MAX_TABLE_CELLS {
        return Ok(None);
    }
    let mut builder = VisualSourceMapBuilder::new();
    let mut drafts = Vec::with_capacity(cell_count.saturating_add(1));
    let mut cursor = parsed.span.start();
    let mut total_text = 0usize;
    for (row_index, row) in rows.enumerate() {
        for (column, cell) in row.cells.iter().enumerate() {
            let Some(cell_span) = source_map.span_for_node(cell.id) else {
                return Ok(None);
            };
            if cell_span.start() < cursor || cell_span.end() > parsed.span.end() {
                return Ok(None);
            }
            builder.push_hidden(SourceSpan::try_new(cursor, cell_span.start())?)?;
            if row_index != 0 || column != 0 {
                let separator = if column == 0 { "\n" } else { "\t" };
                let _ = builder.push_owned(
                    VisualSource::Anchor(TextAnchor::before(cell_span.start())),
                    VisualSegmentKind::AtomicSemantic,
                    separator,
                )?;
            }
            let Some(text) = bounded_inline_text(&cell.inlines, MAX_SEMANTIC_LABEL_BYTES) else {
                return Ok(None);
            };
            if text.is_truncated() {
                return Ok(None);
            }
            total_text = total_text.saturating_add(text.as_str().len());
            if total_text > MAX_TABLE_TEXT_BYTES {
                return Ok(None);
            }
            let _ = builder.push_owned(
                VisualSource::Span(cell_span),
                VisualSegmentKind::AtomicSemantic,
                text.as_str(),
            )?;
            drafts.push(RegionDraft {
                node_id: cell.id,
                source_span: cell_span,
                depth: 2,
                kind: RichSemanticRegionKind::TableCell(TableCellSemanticDescriptor {
                    row: row_index,
                    column,
                    header: row_index == 0,
                    alignment: table.alignments[column],
                    text,
                }),
            });
            cursor = cell_span.end();
        }
    }
    builder.push_hidden(SourceSpan::try_new(cursor, parsed.span.end())?)?;
    drafts.insert(
        0,
        RegionDraft {
            node_id: parsed.id,
            source_span: parsed.span,
            depth: 0,
            kind: RichSemanticRegionKind::Table {
                rows: table.body.len().saturating_add(1),
                columns: table.alignments.len(),
            },
        },
    );
    let visual_map = builder.finish();
    let full = VisualRange::try_new(VisualUtf8Offset::new(0), visual_map.len_utf8())?;
    let style_runs = (!full.is_empty())
        .then_some(RichStyleRun {
            range: full,
            kind: RichStyleKind::Table,
        })
        .into_iter()
        .collect();
    let regions = finalize_regions(document, &visual_map, drafts)?;
    Ok(Some(StructuredProjection {
        block: RichBlockProjection {
            node_id: Some(parsed.id),
            source_anchor: TextAnchor::before(parsed.span.start()),
            source_span: parsed.span,
            content_span: None,
            kind: RichBlockKind::Table,
            editability: Editability::ReadOnlyStructured,
            visual_map,
            style_runs,
        },
        regions,
    }))
}

fn project_raw(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    raw: &RawBlock,
) -> Result<Option<StructuredProjection>, ProjectionError> {
    if !source_span_equals(document, parsed.span, &raw.source)? {
        return Ok(None);
    }
    let excerpt = bounded_source_text(document, parsed.span, MAX_RAW_EXCERPT_BYTES)?;
    let label = match raw.kind {
        RawBlockKind::Html => "HTML",
        RawBlockKind::UnsupportedExtension => "Unsupported Markdown",
        RawBlockKind::Mermaid => "Mermaid",
        RawBlockKind::PlantUml => "PlantUML",
        RawBlockKind::ParseFallback => "Unsupported Source",
        RawBlockKind::FrontMatter => "Front Matter",
    };
    let mut builder = VisualSourceMapBuilder::new();
    let visual = if raw.kind == RawBlockKind::FrontMatter
        || raw.display_hint == RawDisplayHint::HiddenMetadata
    {
        builder.push_owned(
            VisualSource::Span(parsed.span),
            VisualSegmentKind::AtomicSemantic,
            "Front Matter",
        )?
    } else {
        let mut display = String::with_capacity(
            label
                .len()
                .saturating_add(1)
                .saturating_add(excerpt.as_str().len())
                .saturating_add(1),
        );
        display.push_str(label);
        if !excerpt.as_str().is_empty() {
            display.push('\n');
            display.push_str(excerpt.as_str());
        }
        if excerpt.is_truncated() {
            display.push('…');
        }
        builder.push_owned(
            VisualSource::Span(parsed.span),
            VisualSegmentKind::AtomicSemantic,
            &display,
        )?
    };
    let visual_map = builder.finish();
    let regions = finalize_regions(
        document,
        &visual_map,
        vec![RegionDraft {
            node_id: parsed.id,
            source_span: parsed.span,
            depth: 0,
            kind: RichSemanticRegionKind::Raw(RawSemanticDescriptor {
                kind: raw.kind,
                label: BoundedText::new(label, MAX_SEMANTIC_LABEL_BYTES),
                display_hint: raw.display_hint,
                excerpt,
            }),
        }],
    )?;
    Ok(Some(StructuredProjection {
        block: RichBlockProjection {
            node_id: Some(parsed.id),
            source_anchor: TextAnchor::before(parsed.span.start()),
            source_span: parsed.span,
            content_span: None,
            kind: RichBlockKind::Raw(raw.kind),
            editability: parsed.editability,
            visual_map,
            style_runs: (!visual.is_empty())
                .then_some(RichStyleRun {
                    range: visual,
                    kind: RichStyleKind::RawBlock,
                })
                .into_iter()
                .collect(),
        },
        regions,
    }))
}

fn quote_subtree_is_plain(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    render: &[RenderBlock],
) -> Result<bool, ProjectionError> {
    if parsed.children.len() != render.len() {
        return Ok(false);
    }
    for (parsed_child, render_child) in parsed.children.iter().zip(render) {
        if parsed_child.id != render_child.id
            || parsed_child.editability != Editability::LosslessEditable
        {
            return Ok(false);
        }
        match (&parsed_child.kind, &render_child.kind) {
            (ParsedBlockKind::Paragraph, RenderBlockKind::Paragraph(paragraph)) => {
                if !plain_inline_zipper(document, &parsed_child.inlines, &paragraph.inlines)? {
                    return Ok(false);
                }
            }
            (ParsedBlockKind::BlockQuote, RenderBlockKind::BlockQuote(quote)) => {
                if !quote_subtree_is_plain(document, parsed_child, &quote.blocks)? {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

fn plain_inline_zipper(
    document: &DocumentBuffer,
    parsed: &[ParsedInline],
    render: &[RenderInline],
) -> Result<bool, ProjectionError> {
    if parsed.len() != render.len() {
        return Ok(false);
    }
    for (left, right) in parsed.iter().zip(render) {
        if left.id != right.id {
            return Ok(false);
        }
        match (&left.kind, &right.kind) {
            (ParsedInlineKind::Text, RenderInlineKind::Text(text)) => {
                if !source_span_equals(document, left.span, text)? {
                    return Ok(false);
                }
            }
            (ParsedInlineKind::SoftBreak, RenderInlineKind::SoftBreak)
            | (ParsedInlineKind::HardBreak, RenderInlineKind::HardBreak) => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

fn collect_quote_drafts(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    render: &[RenderBlock],
    depth: u32,
    drafts: &mut Vec<RegionDraft>,
) -> Result<(), ProjectionError> {
    drafts.push(RegionDraft {
        node_id: parsed.id,
        source_span: parsed.span,
        depth,
        kind: RichSemanticRegionKind::BlockQuote,
    });
    for (parsed_child, render_child) in parsed.children.iter().zip(render) {
        match &render_child.kind {
            RenderBlockKind::BlockQuote(quote) => collect_quote_drafts(
                document,
                parsed_child,
                &quote.blocks,
                depth.saturating_add(1),
                drafts,
            )?,
            RenderBlockKind::Paragraph(_) => {
                let line = document.utf8_to_line(parsed_child.span.start())?;
                let line_start = document.line_start_utf8(line)?;
                drafts.push(RegionDraft {
                    node_id: parsed_child.id,
                    source_span: SourceSpan::try_new(line_start, parsed_child.span.end())?,
                    depth: depth.saturating_add(1),
                    kind: RichSemanticRegionKind::QuoteParagraph,
                });
            }
            _ => {}
        }
    }
    Ok(())
}

fn collect_quote_markers(parsed: &ParsedBlock, markers: &MarkerMap, output: &mut Vec<SourceSpan>) {
    output.extend(
        markers
            .markers_for_owner(parsed.id)
            .filter(|marker| marker.kind == MarkerKind::BlockQuoteMarker)
            .map(|marker| marker.span),
    );
    for child in &parsed.children {
        if child.kind == ParsedBlockKind::BlockQuote {
            collect_quote_markers(child, markers, output);
        }
    }
}

fn collect_image_drafts(
    parsed: &[ParsedInline],
    render: &[RenderInline],
    depth: u32,
    drafts: &mut Vec<RegionDraft>,
) -> bool {
    if parsed.len() != render.len() {
        return false;
    }
    for (left, right) in parsed.iter().zip(render) {
        if left.id != right.id || drafts.len() >= MAX_SEMANTIC_REGIONS_PER_BLOCK {
            return false;
        }
        match (&left.kind, &right.kind) {
            (ParsedInlineKind::Image, RenderInlineKind::Image(image)) => {
                let Some(alt) = bounded_inline_text(&image.alt, MAX_SEMANTIC_LABEL_BYTES) else {
                    return false;
                };
                drafts.push(RegionDraft {
                    node_id: left.id,
                    source_span: left.span,
                    depth,
                    kind: RichSemanticRegionKind::Image(ImageSemanticDescriptor {
                        resource: classify_image_resource(&image.destination),
                        destination: BoundedText::new(&image.destination, MAX_SEMANTIC_LABEL_BYTES),
                        title: BoundedText::new(&image.title, MAX_SEMANTIC_LABEL_BYTES),
                        alt,
                    }),
                });
            }
            (ParsedInlineKind::Emphasis, RenderInlineKind::Emphasis(children))
            | (ParsedInlineKind::Strong, RenderInlineKind::Strong(children))
            | (ParsedInlineKind::Strikethrough, RenderInlineKind::Strikethrough(children)) => {
                if !collect_image_drafts(&left.children, children, depth.saturating_add(1), drafts)
                {
                    return false;
                }
            }
            (ParsedInlineKind::Link, RenderInlineKind::Link(link)) => {
                if !collect_image_drafts(
                    &left.children,
                    &link.children,
                    depth.saturating_add(1),
                    drafts,
                ) {
                    return false;
                }
            }
            (ParsedInlineKind::Text, RenderInlineKind::Text(_))
            | (ParsedInlineKind::InlineCode, RenderInlineKind::InlineCode(_))
            | (ParsedInlineKind::SoftBreak, RenderInlineKind::SoftBreak)
            | (ParsedInlineKind::HardBreak, RenderInlineKind::HardBreak)
            | (ParsedInlineKind::Raw, RenderInlineKind::Raw(_)) => {}
            _ => return false,
        }
    }
    true
}

pub(crate) fn image_placeholder(inlines: &[RenderInline]) -> String {
    let Some(alt) = bounded_inline_text(inlines, 96) else {
        return "Image".to_owned();
    };
    if alt.as_str().is_empty() {
        "Image".to_owned()
    } else {
        format!("Image: {}", alt.as_str())
    }
}

fn classify_image_resource(destination: &str) -> ImageResourceKind {
    if destination.is_empty() {
        ImageResourceKind::Empty
    } else if destination.starts_with("data:") {
        ImageResourceKind::Data
    } else if destination.starts_with("http://") || destination.starts_with("https://") {
        ImageResourceKind::Remote
    } else if destination.starts_with("umark-temp-asset://") {
        ImageResourceKind::Temporary
    } else if destination.starts_with('/') || destination.starts_with("file://") {
        ImageResourceKind::LocalAbsolute
    } else if destination.contains(':') {
        ImageResourceKind::Unsupported
    } else {
        ImageResourceKind::LocalRelative
    }
}

fn bounded_inline_text(inlines: &[RenderInline], limit: usize) -> Option<BoundedText> {
    let mut value = String::new();
    let mut truncated = false;
    append_bounded_inlines(inlines, limit, &mut value, &mut truncated)?;
    Some(BoundedText {
        text: value,
        truncated,
    })
}

fn append_bounded_inlines(
    inlines: &[RenderInline],
    limit: usize,
    output: &mut String,
    truncated: &mut bool,
) -> Option<()> {
    for inline in inlines {
        match &inline.kind {
            RenderInlineKind::Text(text) | RenderInlineKind::InlineCode(text) => {
                append_bounded_str(output, text, limit, truncated);
            }
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => {
                append_bounded_inlines(children, limit, output, truncated)?;
            }
            RenderInlineKind::Link(link) => {
                append_bounded_inlines(&link.children, limit, output, truncated)?;
            }
            RenderInlineKind::Image(image) => {
                append_bounded_inlines(&image.alt, limit, output, truncated)?;
            }
            RenderInlineKind::SoftBreak | RenderInlineKind::HardBreak => {
                append_bounded_str(output, "\n", limit, truncated);
            }
            RenderInlineKind::Raw(_) => return None,
        }
    }
    Some(())
}

fn append_bounded_str(output: &mut String, value: &str, limit: usize, truncated: &mut bool) {
    let remaining = limit.saturating_sub(output.len());
    if value.len() <= remaining {
        output.push_str(value);
        return;
    }
    let mut end = remaining.min(value.len());
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    output.push_str(&value[..end]);
    *truncated = true;
}

fn finalize_regions(
    document: &DocumentBuffer,
    map: &VisualSourceMap,
    drafts: Vec<RegionDraft>,
) -> Result<Vec<RichSemanticRegion>, ProjectionError> {
    if drafts.len() > MAX_SEMANTIC_REGIONS_PER_BLOCK {
        return Err(zipper(None, "semantic region limit exceeded"));
    }
    drafts
        .into_iter()
        .map(|draft| {
            Ok(RichSemanticRegion {
                node_id: draft.node_id,
                source_span: draft.source_span,
                visual_range: visual_range_for_source_span(document, map, draft.source_span)?,
                depth: draft.depth,
                kind: draft.kind,
            })
        })
        .collect()
}

/// Recomputes one semantic source span against patched visual geometry.
pub(crate) fn visual_range_for_source_span(
    document: &DocumentBuffer,
    map: &VisualSourceMap,
    source_span: SourceSpan,
) -> Result<VisualRange<VisualUtf8Offset>, ProjectionError> {
    let mut contained = map.segments().iter().filter_map(|segment| {
        let VisualSource::Span(segment_span) = segment.source() else {
            return None;
        };
        (source_span.start() <= segment_span.start() && segment_span.end() <= source_span.end())
            .then_some(segment.visual_utf8_range())
    });
    let first = contained.next();
    let (start, end) = if let Some(first) = first {
        contained.fold((first.start(), first.end()), |(start, end), range| {
            (start.min(range.start()), end.max(range.end()))
        })
    } else {
        (
            map.source_anchor_to_visual_utf8(
                document,
                TextAnchor::new(source_span.start(), AnchorBias::After),
            )?,
            map.source_anchor_to_visual_utf8(
                document,
                TextAnchor::new(source_span.end(), AnchorBias::After),
            )?,
        )
    };
    if start <= end {
        Ok(VisualRange::try_new(start, end)?)
    } else {
        Ok(VisualRange::empty_at(start))
    }
}

fn unique_marker(
    markers: &MarkerMap,
    owner: RenderNodeId,
    kind: MarkerKind,
) -> Result<Option<SourceSpan>, ProjectionError> {
    let mut matching = markers
        .markers_for_owner(owner)
        .filter(|marker| marker.kind == kind);
    let first = matching.next().map(|marker| marker.span);
    if matching.next().is_some() {
        Err(zipper(
            Some(owner),
            format!("multiple {kind:?} markers owned by one semantic node"),
        ))
    } else {
        Ok(first)
    }
}

fn push_structural_gap(
    document: &DocumentBuffer,
    span: SourceSpan,
    builder: &mut VisualSourceMapBuilder,
) -> Result<bool, ProjectionError> {
    if span.is_empty() {
        return Ok(true);
    }
    let Some(line_breaks) = whitespace_line_breaks(document, span)? else {
        return Ok(false);
    };
    if line_breaks == 0 {
        builder.push_hidden(span)?;
    } else {
        let text = if line_breaks > 1 { "\n\n" } else { "\n" };
        let _ = builder.push_owned(
            VisualSource::Span(span),
            VisualSegmentKind::AtomicSemantic,
            text,
        )?;
    }
    Ok(true)
}

fn whitespace_line_breaks(
    document: &DocumentBuffer,
    span: SourceSpan,
) -> Result<Option<usize>, ProjectionError> {
    let mut cursor = span.start().get();
    let mut breaks = 0usize;
    let mut previous_cr = false;
    while cursor < span.end().get() {
        let offset = Utf8Offset::new(cursor);
        let (chunk, chunk_start) = document
            .chunk_beginning_at_utf8(offset)
            .unwrap_or(document.chunk_at_utf8(offset)?);
        let local = cursor
            .checked_sub(chunk_start.get())
            .ok_or_else(|| zipper(None, "chunk begins after structural gap"))?;
        let available = chunk.len().saturating_sub(local);
        if available == 0 {
            return Err(zipper(None, "structural gap scan made no progress"));
        }
        let length = available.min(span.end().get() - cursor);
        for byte in &chunk.as_bytes()[local..local + length] {
            match *byte {
                b' ' | b'\t' => previous_cr = false,
                b'\r' => {
                    breaks = breaks.saturating_add(1);
                    previous_cr = true;
                }
                b'\n' => {
                    if !previous_cr {
                        breaks = breaks.saturating_add(1);
                    }
                    previous_cr = false;
                }
                _ => return Ok(None),
            }
        }
        cursor += length;
    }
    Ok(Some(breaks))
}

fn push_quote_text_and_line_prefix(
    document: &DocumentBuffer,
    span: SourceSpan,
    builder: &mut VisualSourceMapBuilder,
) -> Result<(), ProjectionError> {
    if span.is_empty() {
        return Ok(());
    }
    let mut structural_start = span.end().get();
    while structural_start > span.start().get()
        && matches!(
            source_byte(document, Utf8Offset::new(structural_start - 1))?,
            Some(b' ' | b'\t')
        )
    {
        structural_start -= 1;
    }
    if structural_start > span.start().get() {
        let preceding = source_byte(document, Utf8Offset::new(structural_start - 1))?;
        match preceding {
            Some(b'\n') => {
                structural_start -= 1;
                if structural_start > span.start().get()
                    && source_byte(document, Utf8Offset::new(structural_start - 1))? == Some(b'\r')
                {
                    structural_start -= 1;
                }
            }
            Some(b'\r') => structural_start -= 1,
            _ => structural_start = span.end().get(),
        }
    }
    let structural_start = Utf8Offset::new(structural_start);
    if span.start() < structural_start {
        let _ = builder.push_source(
            document,
            SourceSpan::try_new(span.start(), structural_start)?,
            VisualSegmentKind::EditableIdentity,
        )?;
    }
    if structural_start < span.end() {
        let _ = builder.push_source(
            document,
            SourceSpan::try_new(structural_start, span.end())?,
            VisualSegmentKind::SyntheticReadOnly,
        )?;
    }
    Ok(())
}

fn source_span_equals(
    document: &DocumentBuffer,
    span: SourceSpan,
    value: &str,
) -> Result<bool, ProjectionError> {
    if span.len_bytes() != value.len() {
        return Ok(false);
    }
    let mut cursor = span.start().get();
    let mut value_cursor = 0usize;
    while cursor < span.end().get() {
        let offset = Utf8Offset::new(cursor);
        let (chunk, chunk_start) = document
            .chunk_beginning_at_utf8(offset)
            .unwrap_or(document.chunk_at_utf8(offset)?);
        let local = cursor
            .checked_sub(chunk_start.get())
            .ok_or_else(|| zipper(None, "chunk begins after source comparison"))?;
        let available = chunk.len().saturating_sub(local);
        if available == 0 {
            return Err(zipper(None, "source comparison made no progress"));
        }
        let length = available.min(span.end().get() - cursor);
        if chunk.as_bytes().get(local..local + length)
            != value.as_bytes().get(value_cursor..value_cursor + length)
        {
            return Ok(false);
        }
        cursor += length;
        value_cursor += length;
    }
    Ok(true)
}

fn bounded_source_text(
    document: &DocumentBuffer,
    span: SourceSpan,
    limit: usize,
) -> Result<BoundedText, ProjectionError> {
    let desired = span
        .start()
        .get()
        .saturating_add(limit)
        .min(span.end().get());
    let mut end = desired;
    while end > span.start().get() && document.utf8_to_char(Utf8Offset::new(end)).is_err() {
        end -= 1;
    }
    let text =
        document.slice_to_string(SourceSpan::try_new(span.start(), Utf8Offset::new(end))?)?;
    Ok(BoundedText {
        text,
        truncated: end < span.end().get(),
    })
}

fn source_byte(
    document: &DocumentBuffer,
    offset: Utf8Offset,
) -> Result<Option<u8>, ProjectionError> {
    if offset.get() >= document.len_bytes() {
        return Ok(None);
    }
    let (chunk, chunk_start) = document.chunk_at_utf8(offset)?;
    let local = offset
        .get()
        .checked_sub(chunk_start.get())
        .ok_or_else(|| zipper(None, "chunk begins after requested byte"))?;
    Ok(chunk.as_bytes().get(local).copied())
}

fn zipper(node_id: Option<RenderNodeId>, reason: impl Into<String>) -> ProjectionError {
    ProjectionError::ZipperMismatch {
        node_id,
        reason: reason.into(),
    }
}
