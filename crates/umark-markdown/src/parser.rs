//! Synchronous CommonMark/GFM parsing and owned Umark conversion.

use std::sync::Arc;

use comrak::nodes::{
    ListDelimType as ComrakListDelimType, ListType as ComrakListType, Node, NodeCodeBlock,
    NodeHeading, NodeList, NodeTaskItem, NodeValue, Sourcepos,
    TableAlignment as ComrakTableAlignment,
};
use comrak::{Arena, Options, parse_document};
use thiserror::Error;
use umark_document::{
    DocumentBuffer, DocumentError, DocumentSnapshot, LineIndex, SourceSpan, TransactionError,
    Utf8Offset,
};
use umark_render_model::{
    BlockQuoteBlock, BreakText, CodeBlock, HeadingBlock, HeadingLevel, ImageInline, LinkInline,
    ListBlock, ListItem, ListKind, ParagraphBlock, PlainTextOptions, RawBlock, RawBlockKind,
    RawDisplayHint, RawInline, RawInlineKind, RawTextPolicy, RenderBlock, RenderBlockKind,
    RenderDocument, RenderDocumentMetadata, RenderInline, RenderInlineKind, RenderModelError,
    RenderNodeId, TableAlignment, TableBlock, TableCell, TableRow, TaskState,
};

use crate::block_tree::{BlockTree, Editability, ParsedBlock, ParsedBlockKind};
use crate::inline_tree::{ParsedInline, ParsedInlineKind};
use crate::marker_map::{MarkerKind, MarkerMap, MarkerMapError, MarkerSpan};
use crate::options::MarkdownOptions;
use crate::outline::{Outline, OutlineHeadingSeed};
use crate::parsed_document::{
    MarkdownDiagnostic, MarkdownDiagnosticCode, MarkdownDiagnosticSeverity, ParsedDocument,
};
use crate::raw_block::{UnsupportedFencedLanguage, classify_unsupported_fenced_language};
use crate::source_map::{SourceMapBuildError, SourceMapBuilder};
use crate::to_render_model::{AnchorError, Anchorizer};

/// Creates a committed in-memory document and parses its immutable snapshot.
///
/// This is the narrow adapter for byte-oriented process boundaries that
/// already own validated UTF-8 text, including the Quick Look FFI. It keeps
/// `DocumentBuffer` construction inside the Markdown crate so consumers do not
/// need a second dependency edge to the document model.
pub fn parse_text(
    text: &str,
    options: &MarkdownOptions,
) -> Result<ParsedDocument, MarkdownTextError> {
    let document = DocumentBuffer::from_text(text);
    let snapshot = document
        .committed_snapshot()
        .map_err(MarkdownTextError::Snapshot)?;
    parse_snapshot(&snapshot, options).map_err(MarkdownTextError::Parse)
}

/// Failure at the text-to-committed-snapshot adapter boundary.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum MarkdownTextError {
    /// A committed in-memory snapshot could not be created.
    #[error("document snapshot transaction failed: {0}")]
    Snapshot(TransactionError),
    /// The committed snapshot could not be parsed safely.
    #[error(transparent)]
    Parse(MarkdownError),
}

/// Parses one immutable committed snapshot into a completely owned result.
///
/// This function deliberately calls `DocumentSnapshot::materialize_text` once,
/// allocating O(n) UTF-8 text for the synchronous parser boundary. Callers must
/// run it away from keystroke, layout, and render paths. No Comrak arena, Ropey
/// value, or source borrow escapes the call.
pub fn parse_snapshot(
    snapshot: &DocumentSnapshot,
    options: &MarkdownOptions,
) -> Result<ParsedDocument, MarkdownError> {
    validate_options(options)?;
    let source = snapshot.materialize_text();
    let mut comrak_options = build_comrak_options(options);
    let leading_text_bom = source.starts_with('\u{feff}');
    if leading_text_bom {
        comrak_options.extension.front_matter_delimiter = None;
    }

    let arena = Arena::new();
    let root = parse_document(&arena, &source, &comrak_options);
    let mut converter = Converter::new(snapshot, &source);
    if leading_text_bom && options.front_matter_delimiter.is_some() {
        converter.diagnostics.push(MarkdownDiagnostic::new(
            MarkdownDiagnosticSeverity::Warning,
            MarkdownDiagnosticCode::UnsupportedSyntax,
            "front matter is disabled when document text begins with U+FEFF; the character remains ordinary source text",
            None,
            None,
        ));
    }

    let mut render_blocks = Vec::new();
    let mut parsed_blocks = Vec::new();
    for child in root.children() {
        let converted = converter.convert_block(child, None, None)?;
        render_blocks.push(converted.render);
        parsed_blocks.push(converted.parsed);
    }

    let mut render_document = RenderDocument::new(RenderDocumentMetadata::default(), render_blocks);
    let plain_text_options = PlainTextOptions::new(BreakText::Newline, RawTextPolicy::Omit);
    render_document.metadata.title = render_document.first_heading_text(plain_text_options);
    render_document.validate()?;

    let outline = Outline::from_headings(converter.outline_headings);
    Ok(ParsedDocument {
        revision: snapshot.revision(),
        render_document: Arc::new(render_document),
        block_tree: BlockTree::new(parsed_blocks),
        source_map: converter.source_map.finish(),
        marker_map: converter.marker_map,
        outline,
        diagnostics: converter.diagnostics,
    })
}

/// Fatal failure that prevents construction of a safe complete parse result.
#[derive(Clone, Debug, Eq, Error, PartialEq)]
pub enum MarkdownError {
    /// An option would violate the byte-position or supported-dialect contract.
    #[error("Markdown option {option} is not supported by Umark's current parser policy")]
    UnsupportedOption {
        /// Rejected option name.
        option: &'static str,
    },
    /// Snapshot-local node ID allocation reached `u64::MAX`.
    #[error("Markdown render node ID allocation is exhausted")]
    NodeIdExhausted,
    /// Comrak returned a coordinate that cannot become an exact typed span.
    #[error("invalid parser source position {source_position}: {reason}")]
    InvalidSourcePosition {
        /// Original parser coordinate formatted without exposing its type.
        source_position: String,
        /// Exact validation failure.
        reason: String,
    },
    /// An exact snapshot boundary operation failed.
    #[error("document source boundary validation failed: {0}")]
    DocumentBoundary(#[from] DocumentError),
    /// The renderer-neutral semantic model failed its own invariant check.
    #[error("render model validation failed: {0}")]
    RenderModel(#[from] RenderModelError),
    /// Source-map construction found conflicting or out-of-order geometry.
    #[error("source map invariant failed: {message}")]
    SourceMapInvariant {
        /// Observable invariant description.
        message: String,
    },
    /// Marker-map construction found an internal duplicate or empty span.
    #[error("marker map invariant failed: {message}")]
    MarkerMapInvariant {
        /// Observable invariant description.
        message: String,
    },
    /// Heading-anchor allocation exhausted its checked duplicate counter.
    #[error("heading anchor allocation failed: {message}")]
    AnchorInvariant {
        /// Observable invariant description.
        message: String,
    },
    /// A Comrak tree shape contradicted the enabled CommonMark/GFM contract.
    #[error("parser adapter invariant failed: {message}")]
    InternalInvariant {
        /// Observable invariant description.
        message: String,
    },
}

impl From<AnchorError> for MarkdownError {
    fn from(error: AnchorError) -> Self {
        Self::AnchorInvariant {
            message: error.to_string(),
        }
    }
}

fn validate_options(options: &MarkdownOptions) -> Result<(), MarkdownError> {
    if options.sourcepos_chars {
        return Err(MarkdownError::UnsupportedOption {
            option: "sourcepos_chars=true",
        });
    }

    let unsupported = [
        (options.math, "math"),
        (options.footnotes, "footnotes"),
        (options.inline_footnotes, "inline_footnotes"),
        (options.wikilinks, "wikilinks"),
        (options.alerts, "alerts"),
        (options.description_lists, "description_lists"),
        (options.multiline_block_quotes, "multiline_block_quotes"),
        (options.superscript, "superscript"),
        (options.subscript, "subscript"),
        (options.underline, "underline"),
        (options.highlight, "highlight"),
        (options.insert, "insert"),
        (options.spoiler, "spoiler"),
        (options.shortcodes, "shortcodes"),
        (options.block_directives, "block_directives"),
        (options.cjk_friendly_emphasis, "cjk_friendly_emphasis"),
    ];
    if let Some((_, option)) = unsupported.into_iter().find(|(enabled, _)| *enabled) {
        return Err(MarkdownError::UnsupportedOption { option });
    }
    Ok(())
}

fn build_comrak_options(options: &MarkdownOptions) -> Options<'static> {
    let mut converted = Options::default();
    converted.extension.table = options.gfm_table;
    converted.extension.tasklist = options.gfm_tasklist;
    converted.extension.strikethrough = options.gfm_strikethrough;
    converted.extension.autolink = options.gfm_autolink;
    converted.extension.tagfilter = options.gfm_tagfilter;
    converted.extension.front_matter_delimiter = options.front_matter_delimiter.clone();
    converted.parse.escaped_char_spans = options.escaped_char_spans;
    converted.parse.sourcepos_chars = false;
    converted.parse.smart = options.smart_punctuation;
    converted.parse.relaxed_autolinks = options.relaxed_autolinks;
    converted.parse.relaxed_tasklist_matching = options.relaxed_tasklist;
    converted.parse.tasklist_in_table = options.tasklist_in_table;
    converted
}

#[derive(Debug, Default)]
struct NodeIdAllocator {
    next: Option<u64>,
}

impl NodeIdAllocator {
    fn new() -> Self {
        Self { next: Some(1) }
    }

    fn allocate(&mut self) -> Result<RenderNodeId, MarkdownError> {
        let value = self.next.ok_or(MarkdownError::NodeIdExhausted)?;
        let id = RenderNodeId::try_new(value)?;
        self.next = value.checked_add(1);
        Ok(id)
    }
}

struct Converter<'snapshot, 'source> {
    snapshot: &'snapshot DocumentSnapshot,
    source: &'source str,
    ids: NodeIdAllocator,
    source_map: SourceMapBuilder,
    marker_map: MarkerMap,
    anchorizer: Anchorizer,
    outline_headings: Vec<OutlineHeadingSeed>,
    diagnostics: Vec<MarkdownDiagnostic>,
}

impl<'snapshot, 'source> Converter<'snapshot, 'source> {
    fn new(snapshot: &'snapshot DocumentSnapshot, source: &'source str) -> Self {
        Self {
            snapshot,
            source,
            ids: NodeIdAllocator::new(),
            source_map: SourceMapBuilder::new(),
            marker_map: MarkerMap::new(),
            anchorizer: Anchorizer::new(),
            outline_headings: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    fn convert_block(
        &mut self,
        node: Node<'_>,
        parent: Option<RenderNodeId>,
        top_level: Option<RenderNodeId>,
    ) -> Result<BlockConversion, MarkdownError> {
        let (value, sourcepos) = node_value_and_sourcepos(node);
        let id = self.ids.allocate()?;
        let span = self.span_for_value(&value, sourcepos)?;
        let effective_top_level = top_level.or(Some(id));
        let mapping_exact = self.add_mapping(id, span, parent, top_level)?;

        match value {
            NodeValue::Paragraph => {
                let inlines = self.convert_inlines(node, id, effective_top_level)?;
                let (render_inlines, parsed_inlines) = split_inlines(inlines);
                Ok(BlockConversion {
                    render: RenderBlock {
                        id,
                        kind: RenderBlockKind::Paragraph(ParagraphBlock {
                            inlines: render_inlines,
                        }),
                    },
                    parsed: ParsedBlock {
                        id,
                        kind: ParsedBlockKind::Paragraph,
                        span,
                        content_span: inline_content_span(&parsed_inlines),
                        editability: exact_or_read_only(mapping_exact),
                        children: Vec::new(),
                        inlines: parsed_inlines,
                    },
                })
            }
            NodeValue::Heading(heading) => {
                self.convert_heading(node, id, span, heading, effective_top_level, mapping_exact)
            }
            NodeValue::BlockQuote => {
                let mut render_children = Vec::new();
                let mut parsed_children = Vec::new();
                for child in node.children() {
                    let converted = self.convert_block(child, Some(id), effective_top_level)?;
                    render_children.push(converted.render);
                    parsed_children.push(converted.parsed);
                }
                let markers_exact = self.extract_block_quote_markers(id, span)?;
                let children_exact = parsed_children
                    .iter()
                    .all(parsed_block_subtree_is_losslessly_editable);
                Ok(BlockConversion {
                    render: RenderBlock {
                        id,
                        kind: RenderBlockKind::BlockQuote(BlockQuoteBlock {
                            blocks: render_children,
                        }),
                    },
                    parsed: ParsedBlock {
                        id,
                        kind: ParsedBlockKind::BlockQuote,
                        span,
                        content_span: block_content_span(&parsed_children),
                        editability: if mapping_exact && markers_exact && children_exact {
                            Editability::LosslessEditable
                        } else {
                            Editability::ReadOnlyStructured
                        },
                        children: parsed_children,
                        inlines: Vec::new(),
                    },
                })
            }
            NodeValue::List(list) => {
                self.convert_list(node, id, span, list, effective_top_level, mapping_exact)
            }
            NodeValue::CodeBlock(code) => self.convert_code_block(id, span, &code, mapping_exact),
            NodeValue::HtmlBlock(_) => self.raw_block(
                id,
                span,
                RawBlockKind::Html,
                RawDisplayHint::EscapedSource,
                ParsedBlockKind::Raw,
                "raw HTML block retained as inert source",
            ),
            NodeValue::FrontMatter(_) => self.raw_block(
                id,
                span,
                RawBlockKind::FrontMatter,
                RawDisplayHint::HiddenMetadata,
                ParsedBlockKind::FrontMatter,
                "front matter retained as inert metadata source",
            ),
            NodeValue::ThematicBreak => {
                let _markers_exact = self.extract_thematic_break(id, span)?;
                Ok(BlockConversion {
                    render: RenderBlock {
                        id,
                        kind: RenderBlockKind::ThematicBreak,
                    },
                    parsed: ParsedBlock {
                        id,
                        kind: ParsedBlockKind::ThematicBreak,
                        span,
                        content_span: None,
                        editability: Editability::ReadOnlyStructured,
                        children: Vec::new(),
                        inlines: Vec::new(),
                    },
                })
            }
            NodeValue::Table(table) => {
                self.convert_table(node, id, span, &table.alignments, effective_top_level)
            }
            NodeValue::Item(_) | NodeValue::TaskItem(_) => Err(MarkdownError::InternalInvariant {
                message: "list item appeared outside a list conversion".to_owned(),
            }),
            unsupported => self.raw_fallback_block(node, id, span, unsupported),
        }
    }

    fn convert_heading(
        &mut self,
        node: Node<'_>,
        id: RenderNodeId,
        span: SourceSpan,
        heading: NodeHeading,
        top_level: Option<RenderNodeId>,
        mapping_exact: bool,
    ) -> Result<BlockConversion, MarkdownError> {
        let level = heading_level(heading.level)?;
        let inlines = self.convert_inlines(node, id, top_level)?;
        let (render_inlines, parsed_inlines) = split_inlines(inlines);
        let temporary = HeadingBlock {
            level,
            anchor: String::new(),
            inlines: render_inlines,
        };
        let title = temporary.plain_text(PlainTextOptions::new(
            BreakText::Newline,
            RawTextPolicy::Omit,
        ));
        let anchor = self.anchorizer.anchor_for(&title)?;
        let markers_exact = self.extract_heading_markers(id, span, heading)?;
        self.outline_headings.push(OutlineHeadingSeed {
            heading_id: id,
            level,
            title,
            anchor: anchor.clone(),
            span,
        });
        Ok(BlockConversion {
            render: RenderBlock {
                id,
                kind: RenderBlockKind::Heading(HeadingBlock {
                    level,
                    anchor,
                    inlines: temporary.inlines,
                }),
            },
            parsed: ParsedBlock {
                id,
                kind: ParsedBlockKind::Heading { level },
                span,
                content_span: inline_content_span(&parsed_inlines),
                editability: if mapping_exact && markers_exact {
                    Editability::LosslessEditable
                } else {
                    Editability::ReadOnlyStructured
                },
                children: Vec::new(),
                inlines: parsed_inlines,
            },
        })
    }

    fn convert_list(
        &mut self,
        node: Node<'_>,
        id: RenderNodeId,
        span: SourceSpan,
        list: NodeList,
        top_level: Option<RenderNodeId>,
        mapping_exact: bool,
    ) -> Result<BlockConversion, MarkdownError> {
        let kind = match list.list_type {
            ComrakListType::Bullet => ListKind::Bullet,
            ComrakListType::Ordered => ListKind::Ordered {
                start: u64::try_from(list.start).map_err(|_| MarkdownError::InternalInvariant {
                    message: "ordered-list start does not fit u64".to_owned(),
                })?,
            },
        };
        let mut render_items = Vec::new();
        let mut parsed_items = Vec::new();
        for child in node.children() {
            let (child_value, child_sourcepos) = node_value_and_sourcepos(child);
            let item_id = self.ids.allocate()?;
            let item_span = self.span_for_value(&child_value, child_sourcepos)?;
            // Comrak reports the final item one line ending past the list's
            // own extent when a blank line and a following structural block
            // (thematic break, heading, fence) terminate the list. The list
            // extent is authoritative: clamping keeps the item mapping inside
            // its parent instead of degrading the entire list to read-only.
            let item_span = if item_span.end() > span.end() && item_span.start() < span.end() {
                SourceSpan::try_new(item_span.start(), span.end())?
            } else {
                item_span
            };
            let item_mapping = self.add_mapping(item_id, item_span, Some(id), top_level)?;
            let (task, task_metadata, item_list) = match child_value {
                NodeValue::Item(item_list) => (None, None, item_list),
                NodeValue::TaskItem(task) => (
                    Some(if task.symbol.is_some() {
                        TaskState::Checked
                    } else {
                        TaskState::Unchecked
                    }),
                    Some(task),
                    list,
                ),
                other => {
                    return Err(MarkdownError::InternalInvariant {
                        message: format!("list contains non-item node {other:?}"),
                    });
                }
            };
            let mut render_blocks = Vec::new();
            let mut parsed_blocks = Vec::new();
            for item_child in child.children() {
                let converted = self.convert_block(item_child, Some(item_id), top_level)?;
                render_blocks.push(converted.render);
                parsed_blocks.push(converted.parsed);
            }
            let list_marker_exact = self.extract_list_marker(item_id, item_span, item_list)?;
            let task_marker_exact = if let Some(task_metadata) = task_metadata {
                self.extract_task_checkbox(item_id, item_span, task_metadata)?
            } else {
                true
            };
            let children_exact = parsed_blocks
                .iter()
                .all(parsed_block_subtree_is_losslessly_editable);
            render_items.push(ListItem {
                id: item_id,
                task,
                blocks: render_blocks,
            });
            parsed_items.push(ParsedBlock {
                id: item_id,
                kind: ParsedBlockKind::ListItem,
                span: item_span,
                content_span: block_content_span(&parsed_blocks),
                editability: if item_mapping
                    && list_marker_exact
                    && task_marker_exact
                    && children_exact
                {
                    Editability::LosslessEditable
                } else {
                    Editability::ReadOnlyStructured
                },
                children: parsed_blocks,
                inlines: Vec::new(),
            });
        }
        let items_exact = parsed_items
            .iter()
            .all(parsed_block_subtree_is_losslessly_editable);
        Ok(BlockConversion {
            render: RenderBlock {
                id,
                kind: RenderBlockKind::List(ListBlock {
                    kind,
                    tight: list.tight,
                    items: render_items,
                }),
            },
            parsed: ParsedBlock {
                id,
                kind: ParsedBlockKind::List,
                span,
                content_span: block_content_span(&parsed_items),
                editability: exact_or_read_only(mapping_exact && items_exact),
                children: parsed_items,
                inlines: Vec::new(),
            },
        })
    }

    fn convert_code_block(
        &mut self,
        id: RenderNodeId,
        span: SourceSpan,
        code: &NodeCodeBlock,
        mapping_exact: bool,
    ) -> Result<BlockConversion, MarkdownError> {
        if code.fenced
            && let Some(language) = classify_unsupported_fenced_language(&code.info)
        {
            let raw_kind = match language {
                UnsupportedFencedLanguage::Mermaid => RawBlockKind::Mermaid,
                UnsupportedFencedLanguage::PlantUml | UnsupportedFencedLanguage::Puml => {
                    RawBlockKind::PlantUml
                }
            };
            return self.raw_block(
                id,
                span,
                raw_kind,
                RawDisplayHint::ReadOnlySource,
                ParsedBlockKind::Raw,
                "unsupported diagram fence retained as inert raw source",
            );
        }

        let content_span = if code.fenced {
            self.extract_code_fence_markers(id, span, code)?
        } else {
            None
        };
        Ok(BlockConversion {
            render: RenderBlock {
                id,
                kind: RenderBlockKind::CodeBlock(CodeBlock::new(
                    code.literal.clone(),
                    code.info.clone(),
                    code.fenced,
                    code.closed,
                )),
            },
            parsed: ParsedBlock {
                id,
                kind: ParsedBlockKind::CodeBlock,
                span,
                content_span,
                editability: if code.fenced
                    && code.closed
                    && mapping_exact
                    && content_span.is_some()
                {
                    Editability::LosslessEditable
                } else {
                    Editability::ReadOnlyStructured
                },
                children: Vec::new(),
                inlines: Vec::new(),
            },
        })
    }

    fn convert_table(
        &mut self,
        node: Node<'_>,
        id: RenderNodeId,
        span: SourceSpan,
        alignments: &[ComrakTableAlignment],
        top_level: Option<RenderNodeId>,
    ) -> Result<BlockConversion, MarkdownError> {
        let converted_alignments = alignments
            .iter()
            .map(|alignment| match alignment {
                ComrakTableAlignment::None => TableAlignment::None,
                ComrakTableAlignment::Left => TableAlignment::Left,
                ComrakTableAlignment::Center => TableAlignment::Center,
                ComrakTableAlignment::Right => TableAlignment::Right,
            })
            .collect::<Vec<_>>();
        let mut header = None;
        let mut body = Vec::new();
        let mut header_span = None;

        for row_node in node.children() {
            let (row_value, row_sourcepos) = node_value_and_sourcepos(row_node);
            let is_header = match row_value {
                NodeValue::TableRow(is_header) => is_header,
                other => {
                    return Err(MarkdownError::InternalInvariant {
                        message: format!("table contains non-row node {other:?}"),
                    });
                }
            };
            let row_id = self.ids.allocate()?;
            let row_span = self.span_for_sourcepos(row_sourcepos)?;
            let _ = self.add_mapping(row_id, row_span, Some(id), top_level)?;
            let mut cells = Vec::new();
            for cell_node in row_node.children() {
                let (cell_value, cell_sourcepos) = node_value_and_sourcepos(cell_node);
                if !matches!(cell_value, NodeValue::TableCell) {
                    return Err(MarkdownError::InternalInvariant {
                        message: format!("table row contains non-cell node {cell_value:?}"),
                    });
                }
                let cell_id = self.ids.allocate()?;
                let cell_span = self.span_for_sourcepos(cell_sourcepos)?;
                let _ = self.add_mapping(cell_id, cell_span, Some(row_id), top_level)?;
                let inline_results = self.convert_inlines(cell_node, cell_id, top_level)?;
                let (render_inlines, _) = split_inlines(inline_results);
                cells.push(TableCell {
                    id: cell_id,
                    inlines: render_inlines,
                });
            }
            let row = TableRow { id: row_id, cells };
            if is_header {
                if header.replace(row).is_some() {
                    return Err(MarkdownError::InternalInvariant {
                        message: "table contains multiple header rows".to_owned(),
                    });
                }
                header_span = Some(row_span);
            } else {
                body.push(row);
            }
        }

        let header = header.ok_or_else(|| MarkdownError::InternalInvariant {
            message: "table does not contain a header row".to_owned(),
        })?;
        let table = TableBlock::try_new(converted_alignments, header, body)
            .map_err(RenderModelError::from)?;
        if let Some(header_span) = header_span {
            let _ = self.extract_table_delimiter(id, span, header_span, table.alignments.len())?;
        }
        Ok(BlockConversion {
            render: RenderBlock {
                id,
                kind: RenderBlockKind::Table(table),
            },
            parsed: ParsedBlock {
                id,
                kind: ParsedBlockKind::Table,
                span,
                content_span: None,
                editability: Editability::ReadOnlyStructured,
                children: Vec::new(),
                inlines: Vec::new(),
            },
        })
    }

    fn convert_inlines(
        &mut self,
        node: Node<'_>,
        parent: RenderNodeId,
        top_level: Option<RenderNodeId>,
    ) -> Result<Vec<InlineConversion>, MarkdownError> {
        node.children()
            .map(|child| self.convert_inline(child, parent, top_level))
            .collect()
    }

    fn convert_inline(
        &mut self,
        node: Node<'_>,
        parent: RenderNodeId,
        top_level: Option<RenderNodeId>,
    ) -> Result<InlineConversion, MarkdownError> {
        let (value, sourcepos) = node_value_and_sourcepos(node);
        let id = self.ids.allocate()?;
        let span = self.span_for_value(&value, sourcepos)?;
        let mapping_exact = self.add_mapping(id, span, Some(parent), top_level)?;

        let (render_kind, parsed_kind, parsed_children, marker_exact, forced_editability) =
            match value {
                NodeValue::Text(text) => (
                    RenderInlineKind::Text(text.into_owned()),
                    ParsedInlineKind::Text,
                    Vec::new(),
                    true,
                    None,
                ),
                NodeValue::Emph => {
                    let children = self.convert_inlines(node, id, top_level)?;
                    let (render, parsed) = split_inlines(children);
                    let exact = self.extract_delimiter_pair(
                        id,
                        span,
                        MarkerKind::EmphasisOpen,
                        MarkerKind::EmphasisClose,
                        1,
                        b"*_",
                    )?;
                    (
                        RenderInlineKind::Emphasis(render),
                        ParsedInlineKind::Emphasis,
                        parsed,
                        exact,
                        None,
                    )
                }
                NodeValue::Strong => {
                    let children = self.convert_inlines(node, id, top_level)?;
                    let (render, parsed) = split_inlines(children);
                    let exact = self.extract_delimiter_pair(
                        id,
                        span,
                        MarkerKind::StrongOpen,
                        MarkerKind::StrongClose,
                        2,
                        b"*_",
                    )?;
                    (
                        RenderInlineKind::Strong(render),
                        ParsedInlineKind::Strong,
                        parsed,
                        exact,
                        None,
                    )
                }
                NodeValue::Strikethrough => {
                    let children = self.convert_inlines(node, id, top_level)?;
                    let (render, parsed) = split_inlines(children);
                    let exact = self.extract_strikethrough(id, span)?;
                    (
                        RenderInlineKind::Strikethrough(render),
                        ParsedInlineKind::Strikethrough,
                        parsed,
                        exact,
                        None,
                    )
                }
                NodeValue::Code(code) => {
                    let exact = self.extract_delimiter_pair(
                        id,
                        span,
                        MarkerKind::InlineCodeOpen,
                        MarkerKind::InlineCodeClose,
                        code.num_backticks,
                        b"`",
                    )?;
                    (
                        RenderInlineKind::InlineCode(code.literal),
                        ParsedInlineKind::InlineCode,
                        Vec::new(),
                        exact,
                        None,
                    )
                }
                NodeValue::Link(link) => {
                    let children = self.convert_inlines(node, id, top_level)?;
                    let (render, parsed) = split_inlines(children);
                    let exact = self.extract_link_markers(id, span, false)?;
                    let autolink = !self.slice(span)?.trim_start().starts_with('[');
                    (
                        RenderInlineKind::Link(LinkInline {
                            destination: link.url,
                            title: link.title,
                            children: render,
                            autolink,
                        }),
                        ParsedInlineKind::Link,
                        parsed,
                        exact,
                        None,
                    )
                }
                NodeValue::Image(link) => {
                    let children = self.convert_inlines(node, id, top_level)?;
                    let (render, parsed) = split_inlines(children);
                    let exact = self.extract_link_markers(id, span, true)?;
                    (
                        RenderInlineKind::Image(ImageInline {
                            destination: link.url,
                            title: link.title,
                            alt: render,
                        }),
                        ParsedInlineKind::Image,
                        parsed,
                        exact,
                        None,
                    )
                }
                NodeValue::SoftBreak => (
                    RenderInlineKind::SoftBreak,
                    ParsedInlineKind::SoftBreak,
                    Vec::new(),
                    true,
                    None,
                ),
                NodeValue::LineBreak => (
                    RenderInlineKind::HardBreak,
                    ParsedInlineKind::HardBreak,
                    Vec::new(),
                    true,
                    None,
                ),
                NodeValue::HtmlInline(_) => (
                    RenderInlineKind::Raw(RawInline {
                        kind: RawInlineKind::Html,
                        source: self.slice(span)?.to_owned(),
                    }),
                    ParsedInlineKind::Raw,
                    Vec::new(),
                    true,
                    Some(Editability::RawFallback),
                ),
                NodeValue::Escaped => (
                    RenderInlineKind::Text(semantic_text(node)),
                    ParsedInlineKind::Text,
                    Vec::new(),
                    true,
                    Some(Editability::ReadOnlyStructured),
                ),
                unsupported => {
                    self.diagnostics.push(MarkdownDiagnostic::new(
                        MarkdownDiagnosticSeverity::Warning,
                        MarkdownDiagnosticCode::RawFallback,
                        format!("unsupported inline node {unsupported:?} retained as raw source"),
                        Some(span),
                        Some(id),
                    ));
                    (
                        RenderInlineKind::Raw(RawInline {
                            kind: RawInlineKind::ParseFallback,
                            source: self.slice(span)?.to_owned(),
                        }),
                        ParsedInlineKind::Raw,
                        Vec::new(),
                        true,
                        Some(Editability::RawFallback),
                    )
                }
            };

        let editability = forced_editability.unwrap_or({
            if mapping_exact && marker_exact {
                Editability::LosslessEditable
            } else {
                Editability::ReadOnlyStructured
            }
        });
        Ok(InlineConversion {
            render: RenderInline {
                id,
                kind: render_kind,
            },
            parsed: ParsedInline {
                id,
                kind: parsed_kind,
                span,
                editability,
                children: parsed_children,
            },
        })
    }

    fn raw_block(
        &mut self,
        id: RenderNodeId,
        span: SourceSpan,
        raw_kind: RawBlockKind,
        display_hint: RawDisplayHint,
        parsed_kind: ParsedBlockKind,
        message: &'static str,
    ) -> Result<BlockConversion, MarkdownError> {
        self.diagnostics.push(MarkdownDiagnostic::new(
            MarkdownDiagnosticSeverity::Info,
            if matches!(
                raw_kind,
                RawBlockKind::UnsupportedExtension | RawBlockKind::Mermaid | RawBlockKind::PlantUml
            ) {
                MarkdownDiagnosticCode::UnsupportedSyntax
            } else {
                MarkdownDiagnosticCode::RawFallback
            },
            message,
            Some(span),
            Some(id),
        ));
        Ok(BlockConversion {
            render: RenderBlock {
                id,
                kind: RenderBlockKind::Raw(RawBlock {
                    kind: raw_kind,
                    source: self.slice(span)?.to_owned(),
                    display_hint,
                }),
            },
            parsed: ParsedBlock {
                id,
                kind: parsed_kind,
                span,
                content_span: None,
                editability: Editability::RawFallback,
                children: Vec::new(),
                inlines: Vec::new(),
            },
        })
    }

    fn raw_fallback_block(
        &mut self,
        _node: Node<'_>,
        id: RenderNodeId,
        span: SourceSpan,
        value: NodeValue,
    ) -> Result<BlockConversion, MarkdownError> {
        self.raw_block(
            id,
            span,
            RawBlockKind::ParseFallback,
            RawDisplayHint::ReadOnlySource,
            ParsedBlockKind::Raw,
            match value {
                NodeValue::DescriptionList
                | NodeValue::DescriptionItem(_)
                | NodeValue::DescriptionTerm
                | NodeValue::DescriptionDetails
                | NodeValue::FootnoteDefinition(_)
                | NodeValue::MultilineBlockQuote(_)
                | NodeValue::Alert(_)
                | NodeValue::Subtext
                | NodeValue::BlockDirective(_) => {
                    "disabled block extension retained as raw fallback"
                }
                _ => "unrecognized parser block retained as raw fallback",
            },
        )
    }

    fn span_for_value(
        &self,
        value: &NodeValue,
        sourcepos: Sourcepos,
    ) -> Result<SourceSpan, MarkdownError> {
        if let NodeValue::FrontMatter(literal) = value {
            let ordinary = self.span_for_sourcepos(sourcepos)?;
            let end = ordinary
                .start()
                .get()
                .checked_add(literal.len())
                .ok_or_else(|| MarkdownError::InvalidSourcePosition {
                    source_position: sourcepos.to_string(),
                    reason: "front-matter literal length overflowed UTF-8 offset".to_owned(),
                })?;
            let span = SourceSpan::try_new(ordinary.start(), Utf8Offset::new(end))?;
            self.snapshot.utf8_to_char(span.end())?;
            if self.slice(span)? != literal {
                return Err(MarkdownError::InvalidSourcePosition {
                    source_position: sourcepos.to_string(),
                    reason: "front-matter literal does not match the exact snapshot slice"
                        .to_owned(),
                });
            }
            Ok(span)
        } else {
            self.span_for_sourcepos(sourcepos)
        }
    }

    fn span_for_sourcepos(&self, sourcepos: Sourcepos) -> Result<SourceSpan, MarkdownError> {
        sourcepos_to_span(self.snapshot, sourcepos)
    }

    fn slice(&self, span: SourceSpan) -> Result<&'source str, MarkdownError> {
        self.source
            .get(span.start().get()..span.end().get())
            .ok_or_else(|| MarkdownError::InvalidSourcePosition {
                source_position: format!("{:?}", span),
                reason: "validated typed span could not slice the materialized snapshot".to_owned(),
            })
    }

    fn add_mapping(
        &mut self,
        id: RenderNodeId,
        span: SourceSpan,
        parent: Option<RenderNodeId>,
        top_level: Option<RenderNodeId>,
    ) -> Result<bool, MarkdownError> {
        match self.source_map.add(id, span, parent, top_level) {
            Ok(()) => Ok(true),
            Err(SourceMapBuildError::ChildOutsideParent { child, parent, .. })
            | Err(SourceMapBuildError::OutsideTopLevel {
                id: child,
                top_level: parent,
                ..
            }) => {
                self.diagnostics.push(MarkdownDiagnostic::new(
                    MarkdownDiagnosticSeverity::Error,
                    MarkdownDiagnosticCode::ChildOutsideParent,
                    format!("node {child} lies outside mapped ancestor {parent}; mapping detached"),
                    Some(span),
                    Some(id),
                ));
                self.source_map
                    .add(id, span, None, None)
                    .map_err(source_map_error)?;
                Ok(false)
            }
            Err(error) => Err(source_map_error(error)),
        }
    }

    fn push_marker(
        &mut self,
        owner: RenderNodeId,
        kind: MarkerKind,
        start: usize,
        end: usize,
        owner_span: SourceSpan,
    ) -> Result<(), MarkdownError> {
        let span = SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end))?;
        self.snapshot.utf8_to_char(span.start())?;
        self.snapshot.utf8_to_char(span.end())?;
        if start < owner_span.start().get() || end > owner_span.end().get() {
            return Err(MarkdownError::MarkerMapInvariant {
                message: format!("marker {kind:?} for node {owner} lies outside owner span"),
            });
        }
        self.marker_map
            .push(MarkerSpan { owner, kind, span })
            .map_err(marker_map_error)
    }

    fn marker_missing(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
        marker: &'static str,
    ) -> bool {
        self.diagnostics.push(MarkdownDiagnostic::new(
            MarkdownDiagnosticSeverity::Warning,
            MarkdownDiagnosticCode::MarkerNotFound,
            format!("could not prove exact {marker} marker from snapshot bytes"),
            Some(span),
            Some(owner),
        ));
        false
    }
}

struct BlockConversion {
    render: RenderBlock,
    parsed: ParsedBlock,
}

struct InlineConversion {
    render: RenderInline,
    parsed: ParsedInline,
}

fn node_value_and_sourcepos(node: Node<'_>) -> (NodeValue, Sourcepos) {
    let data = node.data();
    (data.value.clone(), data.sourcepos)
}

fn split_inlines(inlines: Vec<InlineConversion>) -> (Vec<RenderInline>, Vec<ParsedInline>) {
    let mut render = Vec::with_capacity(inlines.len());
    let mut parsed = Vec::with_capacity(inlines.len());
    for inline in inlines {
        render.push(inline.render);
        parsed.push(inline.parsed);
    }
    (render, parsed)
}

fn semantic_text(node: Node<'_>) -> String {
    let mut text = String::new();
    for descendant in node.descendants().skip(1) {
        let data = descendant.data();
        match &data.value {
            NodeValue::Text(value) => text.push_str(value),
            NodeValue::Code(value) => text.push_str(&value.literal),
            NodeValue::SoftBreak | NodeValue::LineBreak => text.push('\n'),
            _ => {}
        }
    }
    text
}

fn exact_or_read_only(exact: bool) -> Editability {
    if exact {
        Editability::LosslessEditable
    } else {
        Editability::ReadOnlyStructured
    }
}

fn parsed_block_subtree_is_losslessly_editable(block: &ParsedBlock) -> bool {
    block.editability == Editability::LosslessEditable
        && block
            .children
            .iter()
            .all(parsed_block_subtree_is_losslessly_editable)
}

fn inline_content_span(inlines: &[ParsedInline]) -> Option<SourceSpan> {
    let first = inlines.first()?;
    let last = inlines.last()?;
    SourceSpan::try_new(first.span.start(), last.span.end()).ok()
}

fn block_content_span(blocks: &[ParsedBlock]) -> Option<SourceSpan> {
    let first = blocks.first()?;
    let last = blocks.last()?;
    SourceSpan::try_new(first.span.start(), last.span.end()).ok()
}

fn heading_level(level: u8) -> Result<HeadingLevel, MarkdownError> {
    match level {
        1 => Ok(HeadingLevel::H1),
        2 => Ok(HeadingLevel::H2),
        3 => Ok(HeadingLevel::H3),
        4 => Ok(HeadingLevel::H4),
        5 => Ok(HeadingLevel::H5),
        6 => Ok(HeadingLevel::H6),
        _ => Err(MarkdownError::InternalInvariant {
            message: format!("Comrak returned invalid heading level {level}"),
        }),
    }
}

fn sourcepos_to_span(
    snapshot: &DocumentSnapshot,
    sourcepos: Sourcepos,
) -> Result<SourceSpan, MarkdownError> {
    let start_line = sourcepos
        .start
        .line
        .checked_sub(1)
        .ok_or_else(|| invalid_sourcepos(sourcepos, "start line is zero"))?;
    let end_line = sourcepos
        .end
        .line
        .checked_sub(1)
        .ok_or_else(|| invalid_sourcepos(sourcepos, "end line is zero"))?;
    let start_column = sourcepos
        .start
        .column
        .checked_sub(1)
        .ok_or_else(|| invalid_sourcepos(sourcepos, "start column is zero"))?;
    let zero_column_end_sentinel = sourcepos.end.column == 0;
    if zero_column_end_sentinel && sourcepos.end.line <= sourcepos.start.line {
        return Err(invalid_sourcepos(
            sourcepos,
            "zero end-column sentinel does not advance to a later line",
        ));
    }

    let start_line_index = LineIndex::new(start_line);
    let end_line_index = LineIndex::new(end_line);
    let start_line_span = snapshot.line_span(start_line_index)?;
    let end_line_span = snapshot.line_span(end_line_index)?;
    let start = snapshot
        .line_start_utf8(start_line_index)?
        .get()
        .checked_add(start_column)
        .ok_or_else(|| invalid_sourcepos(sourcepos, "start offset overflowed"))?;
    let end_line_start = snapshot.line_start_utf8(end_line_index)?.get();
    let end = if zero_column_end_sentinel {
        end_line_start
    } else {
        end_line_start
            .checked_add(sourcepos.end.column)
            .ok_or_else(|| invalid_sourcepos(sourcepos, "exclusive end offset overflowed"))?
    };

    if start > start_line_span.end().get() {
        return Err(invalid_sourcepos(
            sourcepos,
            "start column lies beyond its physical line span",
        ));
    }
    if end > end_line_span.end().get() {
        return Err(invalid_sourcepos(
            sourcepos,
            "inclusive end column lies beyond its physical line span",
        ));
    }
    let start = Utf8Offset::new(start);
    let end = Utf8Offset::new(end);
    snapshot.utf8_to_char(start).map_err(|error| {
        invalid_sourcepos(
            sourcepos,
            &format!("start is not an exact UTF-8 boundary: {error}"),
        )
    })?;
    snapshot.utf8_to_char(end).map_err(|error| {
        invalid_sourcepos(
            sourcepos,
            &format!("end is not an exact UTF-8 boundary: {error}"),
        )
    })?;
    SourceSpan::try_new(start, end)
        .map_err(|error| invalid_sourcepos(sourcepos, &format!("range is reversed: {error}")))
}

fn invalid_sourcepos(sourcepos: Sourcepos, reason: &str) -> MarkdownError {
    MarkdownError::InvalidSourcePosition {
        source_position: sourcepos.to_string(),
        reason: reason.to_owned(),
    }
}

fn source_map_error(error: SourceMapBuildError) -> MarkdownError {
    MarkdownError::SourceMapInvariant {
        message: error.to_string(),
    }
}

fn marker_map_error(error: MarkerMapError) -> MarkdownError {
    MarkdownError::MarkerMapInvariant {
        message: error.to_string(),
    }
}

impl Converter<'_, '_> {
    fn extract_heading_markers(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
        heading: NodeHeading,
    ) -> Result<bool, MarkdownError> {
        if heading.setext {
            let marker = {
                let raw = self.slice(span)?;
                let bytes = raw.as_bytes();
                let separator = bytes
                    .iter()
                    .rposition(|byte| matches!(*byte, b'\n' | b'\r'));
                let line_start = separator.map_or(0, |index| index + 1);
                let (start, end) = trim_ascii_space_tabs(bytes, line_start, bytes.len());
                let expected = if heading.level == 1 { b'=' } else { b'-' };
                if start < end && bytes[start..end].iter().all(|byte| *byte == expected) {
                    Some((span.start().get() + start, span.start().get() + end))
                } else {
                    None
                }
            };
            if let Some((start, end)) = marker {
                self.push_marker(owner, MarkerKind::SetextUnderline, start, end, span)?;
                return Ok(true);
            }
            return Ok(self.marker_missing(owner, span, "Setext underline"));
        }

        let markers = {
            let raw = self.slice(span)?;
            let bytes = raw.as_bytes();
            let mut prefix_start = 0;
            while prefix_start < bytes.len() && matches!(bytes[prefix_start], b' ' | b'\t') {
                prefix_start += 1;
            }
            let prefix_end = prefix_start + usize::from(heading.level);
            let prefix_valid = prefix_end <= bytes.len()
                && bytes[prefix_start..prefix_end]
                    .iter()
                    .all(|byte| *byte == b'#');

            let closing = if heading.closed {
                let (_, trimmed_end) = trim_ascii_space_tabs(bytes, 0, bytes.len());
                let mut closing_start = trimmed_end;
                while closing_start > 0 && bytes[closing_start - 1] == b'#' {
                    closing_start -= 1;
                }
                if closing_start < trimmed_end
                    && closing_start > 0
                    && matches!(bytes[closing_start - 1], b' ' | b'\t')
                {
                    Some((closing_start, trimmed_end))
                } else {
                    None
                }
            } else {
                Some((0, 0))
            };
            (prefix_start, prefix_end, prefix_valid, closing)
        };

        if !markers.2 {
            return Ok(self.marker_missing(owner, span, "ATX heading prefix"));
        }
        self.push_marker(
            owner,
            MarkerKind::HeadingPrefix,
            span.start().get() + markers.0,
            span.start().get() + markers.1,
            span,
        )?;
        if heading.closed {
            if let Some((start, end)) = markers.3 {
                self.push_marker(
                    owner,
                    MarkerKind::HeadingClosingSequence,
                    span.start().get() + start,
                    span.start().get() + end,
                    span,
                )?;
            } else {
                return Ok(self.marker_missing(owner, span, "ATX heading closing sequence"));
            }
        }
        Ok(true)
    }

    fn extract_delimiter_pair(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
        open_kind: MarkerKind,
        close_kind: MarkerKind,
        width: usize,
        allowed: &[u8],
    ) -> Result<bool, MarkdownError> {
        let delimiter = {
            let raw = self.slice(span)?.as_bytes();
            if width == 0 || raw.len() < width.saturating_mul(2) {
                None
            } else {
                let candidate = raw[0];
                if allowed.contains(&candidate)
                    && raw[..width].iter().all(|byte| *byte == candidate)
                    && raw[raw.len() - width..]
                        .iter()
                        .all(|byte| *byte == candidate)
                {
                    Some((span.start().get(), span.end().get() - width))
                } else {
                    None
                }
            }
        };
        let Some((open_start, close_start)) = delimiter else {
            return Ok(self.marker_missing(owner, span, "paired inline delimiter"));
        };
        self.push_marker(owner, open_kind, open_start, open_start + width, span)?;
        self.push_marker(owner, close_kind, close_start, close_start + width, span)?;
        Ok(true)
    }

    fn extract_strikethrough(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
    ) -> Result<bool, MarkdownError> {
        let width = {
            let raw = self.slice(span)?.as_bytes();
            let opening = raw.iter().take_while(|byte| **byte == b'~').count();
            let closing = raw.iter().rev().take_while(|byte| **byte == b'~').count();
            if opening == closing && matches!(opening, 1 | 2) {
                opening
            } else {
                0
            }
        };
        if width == 0 {
            return Ok(self.marker_missing(owner, span, "strikethrough delimiter"));
        }
        self.extract_delimiter_pair(
            owner,
            span,
            MarkerKind::StrikethroughOpen,
            MarkerKind::StrikethroughClose,
            width,
            b"~",
        )
    }

    fn extract_link_markers(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
        image: bool,
    ) -> Result<bool, MarkdownError> {
        let markers = {
            let raw = self.slice(span)?.as_bytes();
            let label_open = usize::from(image);
            let prefix_valid = if image {
                raw.starts_with(b"![")
            } else {
                raw.starts_with(b"[")
            };
            if !prefix_valid || raw.last().copied() != Some(b')') {
                None
            } else {
                find_inline_link_markers(raw, label_open).map(
                    |(label_close, destination_open, destination_close)| {
                        (label_open, label_close, destination_open, destination_close)
                    },
                )
            }
        };
        let Some((label_open, label_close, destination_open, destination_close)) = markers else {
            return Ok(self.marker_missing(owner, span, "inline link/image delimiter"));
        };
        let base = span.start().get();
        if image {
            self.push_marker(owner, MarkerKind::ImageBang, base, base + 1, span)?;
        }
        self.push_marker(
            owner,
            MarkerKind::LinkLabelOpen,
            base + label_open,
            base + label_open + 1,
            span,
        )?;
        self.push_marker(
            owner,
            MarkerKind::LinkLabelClose,
            base + label_close,
            base + label_close + 1,
            span,
        )?;
        self.push_marker(
            owner,
            MarkerKind::LinkDestinationOpen,
            base + destination_open,
            base + destination_open + 1,
            span,
        )?;
        self.push_marker(
            owner,
            MarkerKind::LinkDestinationClose,
            base + destination_close,
            base + destination_close + 1,
            span,
        )?;
        Ok(true)
    }

    fn extract_list_marker(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
        list: NodeList,
    ) -> Result<bool, MarkdownError> {
        let range = {
            let raw = self.slice(span)?.as_bytes();
            // Comrak's item source position begins at the first marker byte.
            // Requiring that exact coordinate avoids guessing across container
            // indentation or partially consumed tabs.
            let start = 0;
            match list.list_type {
                ComrakListType::Bullet => {
                    let end = start + 1;
                    if matches!(list.bullet_char, b'-' | b'+' | b'*')
                        && raw.get(start).copied() == Some(list.bullet_char)
                        && list_marker_has_valid_suffix(raw, end)
                    {
                        Some((start, end))
                    } else {
                        None
                    }
                }
                ComrakListType::Ordered => {
                    let mut end = start;
                    while raw.get(end).is_some_and(u8::is_ascii_digit) {
                        end += 1;
                    }
                    let digits = end.saturating_sub(start);
                    let expected_delimiter = match list.delimiter {
                        ComrakListDelimType::Period => b'.',
                        ComrakListDelimType::Paren => b')',
                    };
                    if (1..=9).contains(&digits)
                        && raw.get(end).copied() == Some(expected_delimiter)
                        && list_marker_has_valid_suffix(raw, end + 1)
                    {
                        Some((start, end + 1))
                    } else {
                        None
                    }
                }
            }
        };
        let Some((start, end)) = range else {
            return Ok(self.marker_missing(owner, span, "list"));
        };
        self.push_marker(
            owner,
            MarkerKind::ListMarker,
            span.start().get() + start,
            span.start().get() + end,
            span,
        )?;
        Ok(true)
    }

    fn extract_task_checkbox(
        &mut self,
        owner: RenderNodeId,
        owner_span: SourceSpan,
        task: NodeTaskItem,
    ) -> Result<bool, MarkdownError> {
        let symbol = match self.span_for_sourcepos(task.symbol_sourcepos) {
            Ok(span) => span,
            Err(_) => return Ok(self.marker_missing(owner, owner_span, "task checkbox")),
        };
        let Some(start) = symbol.start().get().checked_sub(1) else {
            return Ok(self.marker_missing(owner, owner_span, "task checkbox"));
        };
        let Some(end) = symbol.end().get().checked_add(1) else {
            return Ok(self.marker_missing(owner, owner_span, "task checkbox"));
        };
        let checkbox = self
            .source
            .get(start..end)
            .is_some_and(|source| matches!(source.as_bytes(), b"[ ]" | b"[x]" | b"[X]"));
        if !checkbox {
            return Ok(self.marker_missing(owner, owner_span, "task checkbox"));
        }
        self.push_marker(owner, MarkerKind::TaskCheckbox, start, end, owner_span)?;
        Ok(true)
    }

    fn extract_block_quote_markers(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
    ) -> Result<bool, MarkdownError> {
        let start_line = self.snapshot.utf8_to_line(span.start())?;
        let end_probe = if span.is_empty() {
            span.start()
        } else {
            self.snapshot.previous_utf8_boundary(span.end())?
        };
        let end_line = self.snapshot.utf8_to_line(end_probe)?;
        let first_line_span = self.snapshot.line_content_span(start_line)?;
        let first_line_markers =
            block_quote_prefix_markers(self.slice(first_line_span)?.as_bytes());
        let owner_depth = first_line_markers
            .iter()
            .position(|(start, _)| first_line_span.start().get() + *start == span.start().get());
        let Some(owner_depth) = owner_depth else {
            return Ok(self.marker_missing(owner, span, "block quote depth"));
        };

        let mut exact_markers = Vec::new();
        for line in start_line.get()..=end_line.get() {
            let line_span = self.snapshot.line_content_span(LineIndex::new(line))?;
            let line_markers = block_quote_prefix_markers(self.slice(line_span)?.as_bytes());
            let Some((relative_start, relative_end)) = line_markers.get(owner_depth).copied()
            else {
                return Ok(self.marker_missing(owner, span, "block quote continuation"));
            };
            let start = line_span.start().get() + relative_start;
            let end = line_span.start().get() + relative_end;
            if start < span.start().get() || end > span.end().get() {
                return Ok(self.marker_missing(owner, span, "block quote extent"));
            }
            exact_markers.push((start, end));
        }

        for (start, end) in exact_markers {
            self.push_marker(owner, MarkerKind::BlockQuoteMarker, start, end, span)?;
        }
        Ok(true)
    }

    fn extract_code_fence_markers(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
        code: &NodeCodeBlock,
    ) -> Result<Option<SourceSpan>, MarkdownError> {
        let markers = {
            let raw = self.slice(span)?.as_bytes();
            let opening_line_end = raw
                .iter()
                .position(|byte| matches!(*byte, b'\n' | b'\r'))
                .unwrap_or(raw.len());
            let content_start = if opening_line_end == raw.len() {
                None
            } else if raw.get(opening_line_end..opening_line_end + 2) == Some(b"\r\n") {
                Some(opening_line_end + 2)
            } else {
                Some(opening_line_end + 1)
            };
            let mut opening_start = 0;
            while opening_start < opening_line_end && matches!(raw[opening_start], b' ' | b'\t') {
                opening_start += 1;
            }
            let opening_end = opening_start.saturating_add(code.fence_length);
            let open_valid = opening_end <= opening_line_end
                && raw[opening_start..opening_end]
                    .iter()
                    .all(|byte| *byte == code.fence_char);
            let (info_start, info_end) =
                trim_ascii_space_tabs(raw, opening_end.min(opening_line_end), opening_line_end);

            let closing = if code.closed {
                let mut physical_end = raw.len();
                while physical_end > 0 && matches!(raw[physical_end - 1], b'\n' | b'\r') {
                    physical_end -= 1;
                }
                let line_start = raw[..physical_end]
                    .iter()
                    .rposition(|byte| matches!(*byte, b'\n' | b'\r'))
                    .map_or(0, |index| index + 1);
                let mut fence_start = line_start;
                while fence_start < physical_end && matches!(raw[fence_start], b' ' | b'\t') {
                    fence_start += 1;
                }
                let mut fence_end = fence_start;
                while fence_end < physical_end && raw[fence_end] == code.fence_char {
                    fence_end += 1;
                }
                let rest_valid = raw[fence_end..physical_end]
                    .iter()
                    .all(|byte| matches!(*byte, b' ' | b'\t'));
                if fence_end.saturating_sub(fence_start) >= code.fence_length && rest_valid {
                    Some((fence_start, fence_end))
                } else {
                    None
                }
            } else {
                Some((0, 0))
            };
            (
                opening_start,
                opening_end,
                open_valid,
                info_start,
                info_end,
                closing,
                content_start,
            )
        };
        if !markers.2 {
            self.marker_missing(owner, span, "opening code fence");
            return Ok(None);
        }
        let base = span.start().get();
        self.push_marker(
            owner,
            MarkerKind::CodeFenceOpen,
            base + markers.0,
            base + markers.1,
            span,
        )?;
        if markers.3 < markers.4 {
            self.push_marker(
                owner,
                MarkerKind::CodeFenceInfo,
                base + markers.3,
                base + markers.4,
                span,
            )?;
        }
        if code.closed {
            let Some((start, end)) = markers.5 else {
                self.marker_missing(owner, span, "closing code fence");
                return Ok(None);
            };
            self.push_marker(
                owner,
                MarkerKind::CodeFenceClose,
                base + start,
                base + end,
                span,
            )?;
            let Some(content_start) = markers.6 else {
                self.marker_missing(owner, span, "fenced code content start");
                return Ok(None);
            };
            if content_start > start {
                self.marker_missing(owner, span, "fenced code content extent");
                return Ok(None);
            }
            let content_span = SourceSpan::try_new(
                Utf8Offset::new(base + content_start),
                Utf8Offset::new(base + start),
            )?;
            if self.slice(content_span)? != code.literal {
                self.diagnostics.push(MarkdownDiagnostic::new(
                    MarkdownDiagnosticSeverity::Warning,
                    MarkdownDiagnosticCode::SourceBoundaryMismatch,
                    "fenced code literal differs from exact snapshot bytes; block remains read-only",
                    Some(content_span),
                    Some(owner),
                ));
                return Ok(None);
            }
            return Ok(Some(content_span));
        }
        Ok(None)
    }

    fn extract_thematic_break(
        &mut self,
        owner: RenderNodeId,
        span: SourceSpan,
    ) -> Result<bool, MarkdownError> {
        let marker = {
            let raw = self.slice(span)?.as_bytes();
            let (start, end) = trim_ascii_whitespace(raw, 0, raw.len());
            let symbol = raw.get(start).copied();
            let symbol_count = raw[start..end]
                .iter()
                .filter(|byte| Some(**byte) == symbol)
                .count();
            let valid = symbol.is_some_and(|byte| matches!(byte, b'*' | b'-' | b'_'))
                && symbol_count >= 3
                && raw[start..end]
                    .iter()
                    .all(|byte| Some(*byte) == symbol || matches!(*byte, b' ' | b'\t'));
            valid.then_some((start, end))
        };
        let Some((start, end)) = marker else {
            return Ok(self.marker_missing(owner, span, "thematic break"));
        };
        self.push_marker(
            owner,
            MarkerKind::ThematicBreak,
            span.start().get() + start,
            span.start().get() + end,
            span,
        )?;
        Ok(true)
    }

    fn extract_table_delimiter(
        &mut self,
        owner: RenderNodeId,
        table_span: SourceSpan,
        header_span: SourceSpan,
        columns: usize,
    ) -> Result<bool, MarkdownError> {
        let header_line = self.snapshot.utf8_to_line(header_span.start())?;
        let Some(delimiter_line_value) = header_line.get().checked_add(1) else {
            return Ok(self.marker_missing(owner, table_span, "table delimiter row"));
        };
        let delimiter_span = match self
            .snapshot
            .line_content_span(LineIndex::new(delimiter_line_value))
        {
            Ok(span) => span,
            Err(_) => return Ok(self.marker_missing(owner, table_span, "table delimiter row")),
        };
        if delimiter_span.start().get() < table_span.start().get()
            || delimiter_span.end().get() > table_span.end().get()
        {
            return Ok(self.marker_missing(owner, table_span, "table delimiter row"));
        }
        let range = {
            let raw = self.slice(delimiter_span)?.as_bytes();
            let (start, end) = trim_ascii_space_tabs(raw, 0, raw.len());
            let candidate = &raw[start..end];
            let allowed = candidate
                .iter()
                .all(|byte| matches!(*byte, b'|' | b':' | b'-' | b' ' | b'\t'));
            let has_rule = candidate.contains(&b'-');
            let inner = candidate
                .strip_prefix(b"|")
                .unwrap_or(candidate)
                .strip_suffix(b"|")
                .unwrap_or(candidate);
            let cell_count = if inner.is_empty() {
                0
            } else {
                inner.split(|byte| *byte == b'|').count()
            };
            (allowed && has_rule && cell_count == columns).then_some((start, end))
        };
        let Some((start, end)) = range else {
            return Ok(self.marker_missing(owner, table_span, "table delimiter row"));
        };
        self.push_marker(
            owner,
            MarkerKind::TableDelimiterRow,
            delimiter_span.start().get() + start,
            delimiter_span.start().get() + end,
            table_span,
        )?;
        Ok(true)
    }
}

fn trim_ascii_space_tabs(bytes: &[u8], mut start: usize, mut end: usize) -> (usize, usize) {
    while start < end && matches!(bytes[start], b' ' | b'\t') {
        start += 1;
    }
    while end > start && matches!(bytes[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    (start, end)
}

fn list_marker_has_valid_suffix(bytes: &[u8], marker_end: usize) -> bool {
    bytes
        .get(marker_end)
        .is_none_or(|byte| matches!(*byte, b' ' | b'\t' | b'\n' | b'\r'))
}

fn block_quote_prefix_markers(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut markers = Vec::new();
    let mut index = 0;
    let mut spaces = 0;
    while bytes.get(index).copied() == Some(b' ') && spaces < 3 {
        index += 1;
        spaces += 1;
    }
    if bytes.get(index).copied() == Some(b' ') || bytes.get(index).copied() == Some(b'\t') {
        return markers;
    }

    while bytes.get(index).copied() == Some(b'>') {
        markers.push((index, index + 1));
        index += 1;

        let mut separator_spaces = 0;
        while bytes.get(index).copied() == Some(b' ') && separator_spaces < 3 {
            index += 1;
            separator_spaces += 1;
        }
        if bytes.get(index).copied() == Some(b'\t') {
            break;
        }
        if bytes.get(index).copied() == Some(b' ') {
            break;
        }
    }
    markers
}

fn trim_ascii_whitespace(bytes: &[u8], mut start: usize, mut end: usize) -> (usize, usize) {
    while start < end && matches!(bytes[start], b' ' | b'\t' | b'\n' | b'\r') {
        start += 1;
    }
    while end > start && matches!(bytes[end - 1], b' ' | b'\t' | b'\n' | b'\r') {
        end -= 1;
    }
    (start, end)
}

fn find_inline_link_markers(raw: &[u8], label_open: usize) -> Option<(usize, usize, usize)> {
    let mut bracket_depth = 1_usize;
    let mut escaped = false;
    let mut candidate = None;
    for index in label_open + 1..raw.len() {
        let byte = raw[index];
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        match byte {
            b'[' => bracket_depth = bracket_depth.checked_add(1)?,
            b']' => {
                bracket_depth = bracket_depth.checked_sub(1)?;
                if bracket_depth == 0 {
                    if raw.get(index + 1).copied() != Some(b'(') || candidate.is_some() {
                        return None;
                    }
                    candidate = Some((index, index + 1));
                    break;
                }
            }
            _ => {}
        }
    }
    let (label_close, destination_open) = candidate?;
    let mut depth = 1_usize;
    escaped = false;
    for index in destination_open + 1..raw.len() {
        let byte = raw[index];
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        match byte {
            b'(' => depth = depth.checked_add(1)?,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (index + 1 == raw.len()).then_some((
                        label_close,
                        destination_open,
                        index,
                    ));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
#[path = "parser_tests.rs"]
mod tests;
