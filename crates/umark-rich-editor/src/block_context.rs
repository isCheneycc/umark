//! Exact accepted-parse evidence used by Rich block-edit commands.
//!
//! These helpers never parse Markdown and never retain source text beyond one
//! explicitly bounded operation. Snapshot-local node IDs are resolved only
//! while the document, parsed result, and projection share one revision.

use umark_document::{DocumentBuffer, LineEnding, SourceSpan, TextAnchor, Utf8Offset};
use umark_markdown::{Editability, MarkerKind, ParsedBlock, ParsedBlockKind, ParsedDocument};
use umark_render_model::{CodeBlock, RenderBlock, RenderBlockKind, RenderNodeId};

use crate::blockquote::{BlockquoteEnterRequest, plan_blockquote_backspace, plan_blockquote_enter};
use crate::code_block::{
    CodeBlockEdit, FencedCodeEvidence, MAX_EDITABLE_CODE_EVIDENCE_BYTES, plan_fenced_code_edit,
};
use crate::input_rules::{BlockEditDecision, BlockPlanIssue};
use crate::list::{
    ListEnterRequest, ListIndentRequest, MAX_LIST_ITEM_EVIDENCE_BYTES, plan_list_enter,
    plan_list_indent, plan_list_outdent,
};
use crate::projection::{RichBlockKind, RichProjection};
use crate::task_list::plan_task_checkbox_toggle;

/// Bounded exact geometry for one editable list item.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ListEditContext {
    pub(crate) block_index: usize,
    pub(crate) prefix_span: SourceSpan,
    pub(crate) prefix_source: String,
    pub(crate) indent_source: String,
    pub(crate) marker_source: String,
    pub(crate) content_span: SourceSpan,
    pub(crate) content_source: String,
    pub(crate) caret: Utf8Offset,
    pub(crate) task: bool,
    pub(crate) depth: u32,
    pub(crate) outdent_span: Option<SourceSpan>,
    pub(crate) outdent_source: Option<String>,
    pub(crate) item_start: Utf8Offset,
    pub(crate) parent_content_indent: String,
    pub(crate) has_legal_parent: bool,
    pub(crate) task_marker: Option<(SourceSpan, String)>,
    pub(crate) requires_subtree_migration: bool,
}

impl ListEditContext {
    pub(crate) fn enter_decision(&self, line_ending: LineEnding) -> BlockEditDecision {
        if self.content_source.is_empty() && self.requires_subtree_migration {
            return crate::input_rules::requires_split(
                "list enter",
                "empty list item owns descendant source and cannot exit by deleting one marker",
                Some(self.prefix_span),
            );
        }
        plan_list_enter(ListEnterRequest {
            prefix_span: self.prefix_span,
            prefix_source: &self.prefix_source,
            indent_source: &self.indent_source,
            marker_source: &self.marker_source,
            content_span: self.content_span,
            content_source: &self.content_source,
            caret: self.caret,
            line_ending,
            task: self.task,
            depth: self.depth,
            outdent_span: self.outdent_span,
            outdent_source: self.outdent_source.as_deref(),
        })
    }

    pub(crate) fn indent_decision(&self) -> BlockEditDecision {
        plan_list_indent(ListIndentRequest {
            item_start: self.item_start,
            parent_content_indent: &self.parent_content_indent,
            has_legal_parent: self.has_legal_parent,
            requires_subtree_migration: self.requires_subtree_migration,
        })
    }

    pub(crate) fn outdent_decision(&self) -> BlockEditDecision {
        plan_list_outdent(
            self.prefix_span,
            self.outdent_span,
            self.outdent_source.as_deref(),
            self.caret,
            self.requires_subtree_migration,
        )
    }

    pub(crate) fn task_toggle_decision(&self, read_only: bool) -> BlockEditDecision {
        let Some((span, source)) = &self.task_marker else {
            return BlockEditDecision::NoOp;
        };
        plan_task_checkbox_toggle(*span, source, read_only, self.content_span.start())
    }
}

/// Bounded exact geometry for one editable quote paragraph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct BlockquoteEditContext {
    pub(crate) block_index: usize,
    pub(crate) prefix_span: SourceSpan,
    pub(crate) prefix_source: String,
    pub(crate) active_layer_span: SourceSpan,
    pub(crate) active_layer_source: String,
    pub(crate) content_span: SourceSpan,
    pub(crate) content_source: String,
    pub(crate) caret: Utf8Offset,
}

impl BlockquoteEditContext {
    pub(crate) fn enter_decision(&self, line_ending: LineEnding) -> BlockEditDecision {
        plan_blockquote_enter(BlockquoteEnterRequest {
            prefix_span: self.prefix_span,
            prefix_source: &self.prefix_source,
            active_layer_span: self.active_layer_span,
            active_layer_source: &self.active_layer_source,
            content_span: self.content_span,
            content_source: &self.content_source,
            caret: self.caret,
            line_ending,
        })
    }

    pub(crate) fn backspace_decision(&self) -> BlockEditDecision {
        plan_blockquote_backspace(
            self.prefix_span,
            &self.prefix_source,
            self.active_layer_span,
            &self.active_layer_source,
            self.content_span.start(),
            self.caret,
        )
    }
}

/// Bounded exact geometry for one closed fenced-code body.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FencedCodeEditContext {
    pub(crate) block_index: usize,
    opening_fence_span: SourceSpan,
    opening_fence_source: String,
    content_span: SourceSpan,
    content_source: String,
    closing_fence_span: SourceSpan,
    closing_fence_source: String,
    info: String,
}

impl FencedCodeEditContext {
    pub(crate) fn edit_decision(&self, edit: CodeBlockEdit<'_>) -> BlockEditDecision {
        plan_fenced_code_edit(
            FencedCodeEvidence {
                opening_fence_span: self.opening_fence_span,
                opening_fence_source: &self.opening_fence_source,
                content_span: self.content_span,
                content_source: &self.content_source,
                closing_fence_span: Some(self.closing_fence_span),
                closing_fence_source: Some(&self.closing_fence_source),
                info: &self.info,
                fenced: true,
                closed: true,
            },
            edit,
        )
    }
}

/// Resolves one exact list item from a revision-matching accepted parse.
pub(crate) fn list_context(
    document: &DocumentBuffer,
    parsed: &ParsedDocument,
    projection: &RichProjection,
    anchor: TextAnchor,
) -> Result<ListEditContext, BlockPlanIssue> {
    let block_index = matching_block_index(document, parsed, projection, anchor, "list edit")?;
    let projected = projection
        .block(block_index)
        .ok_or_else(|| issue("list edit", "projected top-level block is missing", None))?;
    if !matches!(projected.kind, RichBlockKind::List { .. })
        || !projected.permits_identity_editing()
    {
        return Err(issue(
            "list edit",
            "caret is not in a losslessly editable list projection",
            Some(projected.source_span),
        ));
    }
    let top_id = projected.node_id.ok_or_else(|| {
        issue(
            "list edit",
            "list projection has no parser identity",
            Some(projected.source_span),
        )
    })?;
    let item = best_block_at(parsed, top_id, anchor, |block| {
        block.kind == ParsedBlockKind::ListItem
    })
    .or_else(|| empty_list_item_on_line(document, parsed, top_id, anchor))
    .ok_or_else(|| {
        issue(
            "list edit",
            "no exact list item owns the caret",
            Some(projected.source_span),
        )
    })?;
    if item.editability != Editability::LosslessEditable {
        return Err(issue(
            "list edit",
            "list item is not parser-proven lossless",
            Some(item.span),
        ));
    }
    let owning_list_id = parsed
        .source_map
        .parent_of(item.id)
        .ok_or_else(|| issue("list edit", "list item has no owning list", Some(item.span)))?;
    let owning_list = parsed_block(parsed, owning_list_id).ok_or_else(|| {
        issue(
            "list edit",
            "owning list is absent from the block tree",
            Some(item.span),
        )
    })?;
    if owning_list.kind != ParsedBlockKind::List
        || owning_list.editability != Editability::LosslessEditable
    {
        return Err(issue(
            "list edit",
            "owning list is not parser-proven lossless",
            Some(owning_list.span),
        ));
    }
    let marker_span = exact_marker(parsed, item.id, MarkerKind::ListMarker, "list edit")?;
    let task_marker_span =
        optional_exact_marker(parsed, item.id, MarkerKind::TaskCheckbox, "list edit")?;
    let anchor_on_task =
        task_marker_span.is_some_and(|span| span.contains_inclusive_end(anchor.offset));
    let content = if anchor_on_task {
        parsed.block_tree.iter_depth_first().find(|block| {
            block.kind == ParsedBlockKind::Paragraph
                && nearest_list_item_ancestor(parsed, block.id) == Some(item.id)
        })
    } else {
        best_block_at(parsed, item.id, anchor, |block| {
            block.kind == ParsedBlockKind::Paragraph
                && nearest_list_item_ancestor(parsed, block.id) == Some(item.id)
        })
    };
    let content_span = if let Some(content) = content {
        if content.editability != Editability::LosslessEditable {
            return Err(issue(
                "list edit",
                "list paragraph is not parser-proven lossless",
                Some(content.span),
            ));
        }
        content.content_span.unwrap_or(content.span)
    } else if item.children.is_empty() {
        empty_list_content_span(document, marker_span, anchor)?
    } else {
        return Err(issue(
            "list edit",
            "list item has no single exact paragraph and is not structurally empty",
            Some(item.span),
        ));
    };
    if content_span.len_bytes() > MAX_LIST_ITEM_EVIDENCE_BYTES {
        return Err(issue(
            "list edit",
            "list paragraph exceeds bounded edit evidence",
            Some(content_span),
        ));
    }
    let line = document.utf8_to_line(anchor.offset).map_err(|_| {
        issue(
            "list edit",
            "caret does not resolve to a physical line",
            Some(item.span),
        )
    })?;
    let line_start = document.line_start_utf8(line).map_err(|_| {
        issue(
            "list edit",
            "list line start is unavailable",
            Some(item.span),
        )
    })?;
    if line_start > marker_span.start()
        || marker_span.end() > content_span.start()
        || content_span.start() < line_start
    {
        return Err(issue(
            "list edit",
            "list marker/content order is not exact on the active line",
            Some(item.span),
        ));
    }
    let indent_span = SourceSpan::try_new(line_start, marker_span.start()).map_err(|_| {
        issue(
            "list edit",
            "list indentation span is reversed",
            Some(item.span),
        )
    })?;
    let indent_source = bounded_slice(
        document,
        indent_span,
        crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES,
        "list edit",
    )?;
    if !indent_source
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t'))
    {
        return Err(issue(
            "list edit",
            "mixed outer-container prefix requires Split editing",
            Some(indent_span),
        ));
    }
    let prefix_span = SourceSpan::try_new(line_start, content_span.start())
        .map_err(|_| issue("list edit", "list prefix span is reversed", Some(item.span)))?;
    let prefix_source = bounded_slice(
        document,
        prefix_span,
        MAX_LIST_ITEM_EVIDENCE_BYTES,
        "list edit",
    )?;
    let marker_source = bounded_slice(document, marker_span, 16, "list edit")?;
    let content_source = bounded_slice(
        document,
        content_span,
        MAX_LIST_ITEM_EVIDENCE_BYTES,
        "list edit",
    )?;
    let task_marker = task_marker_span
        .map(|span| bounded_slice(document, span, 3, "list edit").map(|source| (span, source)))
        .transpose()?;
    if task_marker.as_ref().is_some_and(|(span, _)| {
        span.start() < marker_span.end() || span.end() > content_span.start()
    }) {
        return Err(issue(
            "list edit",
            "task marker is outside the exact item prefix",
            Some(prefix_span),
        ));
    }

    let list_ancestors = ancestor_blocks(parsed, item.id)
        .into_iter()
        .filter(|block| block.kind == ParsedBlockKind::List)
        .count();
    let depth = u32::try_from(list_ancestors.saturating_sub(1)).map_err(|_| {
        issue(
            "list edit",
            "list nesting depth exceeds u32",
            Some(item.span),
        )
    })?;
    let parent_item = parsed
        .source_map
        .parent_of(owning_list.id)
        .and_then(|id| parsed_block(parsed, id))
        .filter(|block| block.kind == ParsedBlockKind::ListItem);
    let (outdent_span, outdent_source) = if depth == 0 {
        (None, None)
    } else {
        let parent_indent_len = parent_item
            .map(|parent| item_indent_len(document, parsed, parent))
            .transpose()?
            .unwrap_or(0);
        if parent_indent_len >= indent_source.len() {
            return Err(issue(
                "list edit",
                "nested item has no exact additional indentation layer",
                Some(indent_span),
            ));
        }
        let layer_len = indent_source.len() - parent_indent_len;
        let layer_end = line_start.get().checked_add(layer_len).ok_or_else(|| {
            issue(
                "list edit",
                "outdent coordinate overflowed",
                Some(indent_span),
            )
        })?;
        let layer_span = SourceSpan::try_new(line_start, Utf8Offset::new(layer_end))
            .map_err(|_| issue("list edit", "outdent layer is invalid", Some(indent_span)))?;
        let layer_source = bounded_slice(
            document,
            layer_span,
            crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES,
            "list edit",
        )?;
        (Some(layer_span), Some(layer_source))
    };

    let siblings = &owning_list.children;
    let sibling_index = siblings.iter().position(|child| child.id == item.id);
    let previous = sibling_index
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| siblings.get(index));
    let parent_content_indent = previous
        .map(|previous| parent_content_indentation(document, parsed, previous))
        .transpose()?
        .unwrap_or_default();
    let active_line_span = document.line_span(line).map_err(|_| {
        issue(
            "list edit",
            "active list line extent is unavailable",
            Some(item.span),
        )
    })?;
    let requires_subtree_migration = item.children.len() > 1
        || item
            .children
            .first()
            .is_some_and(|child| child.kind != ParsedBlockKind::Paragraph)
        || item.span.end() > active_line_span.end();

    Ok(ListEditContext {
        block_index,
        prefix_span,
        prefix_source,
        indent_source,
        marker_source,
        content_span,
        content_source,
        caret: anchor.offset,
        task: task_marker.is_some(),
        depth,
        outdent_span,
        outdent_source,
        item_start: line_start,
        parent_content_indent,
        has_legal_parent: previous.is_some(),
        task_marker,
        requires_subtree_migration,
    })
}

/// Resolves one exact quote paragraph and its current physical-line markers.
pub(crate) fn blockquote_context(
    document: &DocumentBuffer,
    parsed: &ParsedDocument,
    projection: &RichProjection,
    anchor: TextAnchor,
) -> Result<BlockquoteEditContext, BlockPlanIssue> {
    let block_index =
        matching_block_index(document, parsed, projection, anchor, "blockquote edit")?;
    let projected = projection.block(block_index).ok_or_else(|| {
        issue(
            "blockquote edit",
            "projected top-level block is missing",
            None,
        )
    })?;
    if projected.kind != RichBlockKind::BlockQuote || !projected.permits_identity_editing() {
        return Err(issue(
            "blockquote edit",
            "caret is not in a losslessly editable quote projection",
            Some(projected.source_span),
        ));
    }
    let top_id = projected.node_id.ok_or_else(|| {
        issue(
            "blockquote edit",
            "quote projection has no parser identity",
            Some(projected.source_span),
        )
    })?;
    let content = best_block_at(parsed, top_id, anchor, |block| {
        block.kind == ParsedBlockKind::Paragraph
    });
    if content.is_some_and(|block| block.editability != Editability::LosslessEditable) {
        return Err(issue(
            "blockquote edit",
            "quote paragraph is not parser-proven lossless",
            content.map(|block| block.span),
        ));
    }
    let empty_quote = if content.is_none() {
        empty_quote_on_line(document, parsed, top_id, anchor)
    } else {
        None
    };
    let owner_id = content
        .map(|block| block.id)
        .or_else(|| empty_quote.map(|block| block.id))
        .ok_or_else(|| {
            issue(
                "blockquote edit",
                "quote has neither one exact paragraph nor an exact empty container",
                Some(projected.source_span),
            )
        })?;
    let chain: Vec<_> = ancestor_blocks(parsed, owner_id)
        .into_iter()
        .filter(|block| block.kind == ParsedBlockKind::BlockQuote)
        .collect();
    if chain.is_empty()
        || ancestor_blocks(parsed, chain[0].id).iter().any(|block| {
            matches!(
                block.kind,
                ParsedBlockKind::List | ParsedBlockKind::ListItem
            )
        })
    {
        return Err(issue(
            "blockquote edit",
            "mixed list/quote containers require Split editing",
            content.map_or(Some(projected.source_span), |block| Some(block.span)),
        ));
    }
    let line = document.utf8_to_line(anchor.offset).map_err(|_| {
        issue(
            "blockquote edit",
            "caret line is unavailable",
            content.map_or(Some(projected.source_span), |block| Some(block.span)),
        )
    })?;
    let mut line_markers = Vec::with_capacity(chain.len());
    for quote in &chain {
        let mut matches = parsed
            .marker_map
            .markers_for_owner(quote.id)
            .filter(|marker| marker.kind == MarkerKind::BlockQuoteMarker)
            .filter(|marker| {
                document
                    .utf8_to_line(marker.span.start())
                    .is_ok_and(|marker_line| marker_line == line)
            });
        let first = matches.next().map(|marker| marker.span).ok_or_else(|| {
            issue(
                "blockquote edit",
                "one quote level lacks an exact marker on the active line",
                Some(quote.span),
            )
        })?;
        if matches.next().is_some() {
            return Err(issue(
                "blockquote edit",
                "one quote level has ambiguous markers on the active line",
                Some(quote.span),
            ));
        }
        line_markers.push(first);
    }
    line_markers.sort_by_key(|span| span.start());
    let content_span = if let Some(content) = content {
        content.content_span.unwrap_or(content.span)
    } else {
        let line_content = document.line_content_span(line).map_err(|_| {
            issue(
                "blockquote edit",
                "empty quote physical-line content is unavailable",
                Some(projected.source_span),
            )
        })?;
        SourceSpan::empty_at(line_content.end())
    };
    if content_span.len_bytes() > crate::blockquote::MAX_BLOCKQUOTE_EVIDENCE_BYTES {
        return Err(issue(
            "blockquote edit",
            "quote paragraph exceeds bounded edit evidence",
            Some(content_span),
        ));
    }
    let first = *line_markers.first().ok_or_else(|| {
        issue(
            "blockquote edit",
            "quote marker chain is empty",
            content.map_or(Some(projected.source_span), |block| Some(block.span)),
        )
    })?;
    let active = *line_markers.last().ok_or_else(|| {
        issue(
            "blockquote edit",
            "quote marker chain is empty",
            content.map_or(Some(projected.source_span), |block| Some(block.span)),
        )
    })?;
    if active.end() > content_span.start() {
        return Err(issue(
            "blockquote edit",
            "quote marker overlaps visible content",
            Some(content_span),
        ));
    }
    let prefix_span = SourceSpan::try_new(first.start(), content_span.start()).map_err(|_| {
        issue(
            "blockquote edit",
            "quote prefix is reversed",
            Some(content_span),
        )
    })?;
    let prefix_source = bounded_slice(
        document,
        prefix_span,
        crate::blockquote::MAX_BLOCKQUOTE_EVIDENCE_BYTES,
        "blockquote edit",
    )?;
    if !prefix_source
        .bytes()
        .all(|byte| matches!(byte, b'>' | b' ' | b'\t'))
    {
        return Err(issue(
            "blockquote edit",
            "quote prefix contains an unproved outer container",
            Some(prefix_span),
        ));
    }
    let active_end = if active.end() < content_span.start()
        && source_byte(document, active.end())? == Some(b' ')
    {
        Utf8Offset::new(active.end().get().saturating_add(1))
    } else {
        active.end()
    };
    let active_layer_span = SourceSpan::try_new(active.start(), active_end).map_err(|_| {
        issue(
            "blockquote edit",
            "active quote layer is invalid",
            Some(active),
        )
    })?;
    let active_layer_source = bounded_slice(document, active_layer_span, 2, "blockquote edit")?;
    let content_source = bounded_slice(
        document,
        content_span,
        crate::blockquote::MAX_BLOCKQUOTE_EVIDENCE_BYTES,
        "blockquote edit",
    )?;
    Ok(BlockquoteEditContext {
        block_index,
        prefix_span,
        prefix_source,
        active_layer_span,
        active_layer_source,
        content_span,
        content_source,
        caret: anchor.offset,
    })
}

/// Resolves exact closed-fence evidence without materializing a document.
pub(crate) fn fenced_code_context(
    document: &DocumentBuffer,
    parsed: &ParsedDocument,
    projection: &RichProjection,
    anchor: TextAnchor,
) -> Result<FencedCodeEditContext, BlockPlanIssue> {
    let block_index =
        matching_block_index(document, parsed, projection, anchor, "fenced code edit")?;
    let projected = projection.block(block_index).ok_or_else(|| {
        issue(
            "fenced code edit",
            "projected top-level block is missing",
            None,
        )
    })?;
    if !projected.permits_identity_editing() {
        return Err(issue(
            "fenced code edit",
            "top-level projection is not losslessly editable",
            Some(projected.source_span),
        ));
    }
    let code = best_block_at(
        parsed,
        projected.node_id.ok_or_else(|| {
            issue(
                "fenced code edit",
                "projection has no parser identity",
                Some(projected.source_span),
            )
        })?,
        anchor,
        |block| block.kind == ParsedBlockKind::CodeBlock,
    )
    .ok_or_else(|| {
        issue(
            "fenced code edit",
            "no exact code block owns the caret",
            Some(projected.source_span),
        )
    })?;
    if code.editability != Editability::LosslessEditable {
        return Err(issue(
            "fenced code edit",
            "code block is not parser-proven lossless",
            Some(code.span),
        ));
    }
    let content_span = code.content_span.ok_or_else(|| {
        issue(
            "fenced code edit",
            "code content span is unavailable",
            Some(code.span),
        )
    })?;
    if !content_span.contains_inclusive_end(anchor.offset)
        || content_span.len_bytes() > MAX_EDITABLE_CODE_EVIDENCE_BYTES
    {
        return Err(issue(
            "fenced code edit",
            "caret or content exceeds exact bounded fenced-code evidence",
            Some(content_span),
        ));
    }
    let opening_fence_span = exact_marker(
        parsed,
        code.id,
        MarkerKind::CodeFenceOpen,
        "fenced code edit",
    )?;
    let closing_fence_span = exact_marker(
        parsed,
        code.id,
        MarkerKind::CodeFenceClose,
        "fenced code edit",
    )?;
    let info_span = optional_exact_marker(
        parsed,
        code.id,
        MarkerKind::CodeFenceInfo,
        "fenced code edit",
    )?;
    if opening_fence_span.end() > content_span.start()
        || content_span.end() > closing_fence_span.start()
        || opening_fence_span.start() < code.span.start()
        || closing_fence_span.end() > code.span.end()
    {
        return Err(issue(
            "fenced code edit",
            "fence/content ordering is not exact",
            Some(code.span),
        ));
    }
    let semantic = find_render_code(&parsed.render_document.blocks, code.id).ok_or_else(|| {
        issue(
            "fenced code edit",
            "render code identity is missing",
            Some(code.span),
        )
    })?;
    if !semantic.fenced || !semantic.closed {
        return Err(issue(
            "fenced code edit",
            "code block is indented or unclosed",
            Some(code.span),
        ));
    }
    let opening_fence_source = bounded_slice(document, opening_fence_span, 64, "fenced code edit")?;
    let closing_fence_source = bounded_slice(document, closing_fence_span, 64, "fenced code edit")?;
    let content_source = bounded_slice(
        document,
        content_span,
        MAX_EDITABLE_CODE_EVIDENCE_BYTES,
        "fenced code edit",
    )?;
    let info = match info_span {
        Some(span) => bounded_slice(document, span, 1024, "fenced code edit")?,
        None => String::new(),
    };
    if content_source != semantic.literal || info != semantic.info {
        return Err(issue(
            "fenced code edit",
            "accepted render/source code evidence disagrees",
            Some(code.span),
        ));
    }
    Ok(FencedCodeEditContext {
        block_index,
        opening_fence_span,
        opening_fence_source,
        content_span,
        content_source,
        closing_fence_span,
        closing_fence_source,
        info,
    })
}

fn matching_block_index(
    document: &DocumentBuffer,
    parsed: &ParsedDocument,
    projection: &RichProjection,
    anchor: TextAnchor,
    operation: &'static str,
) -> Result<usize, BlockPlanIssue> {
    if parsed.revision != document.revision() || projection.revision() != document.revision() {
        return Err(issue(
            operation,
            "accepted parse/projection revision is stale",
            None,
        ));
    }
    document.utf8_to_char(anchor.offset).map_err(|_| {
        issue(
            operation,
            "caret is not an exact UTF-8 boundary",
            Some(SourceSpan::empty_at(anchor.offset)),
        )
    })?;
    projection
        .block_for_source(anchor.offset)
        .or_else(|| {
            anchor
                .offset
                .get()
                .checked_sub(1)
                .and_then(|offset| projection.block_for_source(Utf8Offset::new(offset)))
        })
        .ok_or_else(|| {
            issue(
                operation,
                "caret has no projected top-level block",
                Some(SourceSpan::empty_at(anchor.offset)),
            )
        })
}

fn empty_list_item_on_line<'a>(
    document: &DocumentBuffer,
    parsed: &'a ParsedDocument,
    top_id: RenderNodeId,
    anchor: TextAnchor,
) -> Option<&'a ParsedBlock> {
    let anchor_line = document.utf8_to_line(anchor.offset).ok()?;
    parsed
        .block_tree
        .iter_depth_first()
        .filter(|block| {
            block.kind == ParsedBlockKind::ListItem
                && block.children.is_empty()
                && descends_from(parsed, block.id, top_id)
        })
        .filter(|block| {
            parsed
                .marker_map
                .markers_for_owner(block.id)
                .filter(|marker| marker.kind == MarkerKind::ListMarker)
                .any(|marker| {
                    document
                        .utf8_to_line(marker.span.start())
                        .is_ok_and(|line| line == anchor_line)
                        && marker.span.start() <= anchor.offset
                })
        })
        .max_by_key(|block| ancestor_blocks(parsed, block.id).len())
}

fn empty_list_content_span(
    document: &DocumentBuffer,
    marker_span: SourceSpan,
    anchor: TextAnchor,
) -> Result<SourceSpan, BlockPlanIssue> {
    let marker_line = document.utf8_to_line(marker_span.start()).map_err(|_| {
        issue(
            "list edit",
            "empty list marker line is unavailable",
            Some(marker_span),
        )
    })?;
    let anchor_line = document.utf8_to_line(anchor.offset).map_err(|_| {
        issue(
            "list edit",
            "empty list caret line is unavailable",
            Some(SourceSpan::empty_at(anchor.offset)),
        )
    })?;
    if marker_line != anchor_line {
        return Err(issue(
            "list edit",
            "empty list marker and caret are on different physical lines",
            Some(marker_span),
        ));
    }
    let line_content = document.line_content_span(marker_line).map_err(|_| {
        issue(
            "list edit",
            "empty list physical-line content is unavailable",
            Some(marker_span),
        )
    })?;
    if marker_span.end() > line_content.end() {
        return Err(issue(
            "list edit",
            "empty list marker exceeds its physical line",
            Some(marker_span),
        ));
    }
    Ok(SourceSpan::empty_at(line_content.end()))
}

fn empty_quote_on_line<'a>(
    document: &DocumentBuffer,
    parsed: &'a ParsedDocument,
    top_id: RenderNodeId,
    anchor: TextAnchor,
) -> Option<&'a ParsedBlock> {
    let anchor_line = document.utf8_to_line(anchor.offset).ok()?;
    parsed
        .block_tree
        .iter_depth_first()
        .filter(|block| {
            block.kind == ParsedBlockKind::BlockQuote
                && block.editability == Editability::LosslessEditable
                && descends_from(parsed, block.id, top_id)
        })
        .filter(|block| {
            parsed
                .marker_map
                .markers_for_owner(block.id)
                .filter(|marker| marker.kind == MarkerKind::BlockQuoteMarker)
                .any(|marker| {
                    document
                        .utf8_to_line(marker.span.start())
                        .is_ok_and(|line| line == anchor_line)
                        && marker.span.start() <= anchor.offset
                })
        })
        .max_by_key(|block| ancestor_blocks(parsed, block.id).len())
}

fn parsed_block(parsed: &ParsedDocument, id: RenderNodeId) -> Option<&ParsedBlock> {
    parsed
        .block_tree
        .iter_depth_first()
        .find(|block| block.id == id)
}

fn ancestor_blocks(parsed: &ParsedDocument, id: RenderNodeId) -> Vec<&ParsedBlock> {
    let mut ids = Vec::new();
    let mut current = Some(id);
    while let Some(id) = current {
        ids.push(id);
        current = parsed.source_map.parent_of(id);
    }
    ids.reverse();
    ids.into_iter()
        .filter_map(|id| parsed_block(parsed, id))
        .collect()
}

fn nearest_list_item_ancestor(parsed: &ParsedDocument, id: RenderNodeId) -> Option<RenderNodeId> {
    let mut current = Some(id);
    while let Some(id) = current {
        let block = parsed_block(parsed, id)?;
        if block.kind == ParsedBlockKind::ListItem {
            return Some(id);
        }
        current = parsed.source_map.parent_of(id);
    }
    None
}

fn best_block_at(
    parsed: &ParsedDocument,
    top_id: RenderNodeId,
    anchor: TextAnchor,
    predicate: impl Fn(&ParsedBlock) -> bool,
) -> Option<&ParsedBlock> {
    parsed
        .block_tree
        .iter_depth_first()
        .filter(|block| predicate(block) && descends_from(parsed, block.id, top_id))
        .filter_map(|block| {
            affinity_rank(block.span, anchor)
                .map(|rank| (ancestor_blocks(parsed, block.id).len(), rank, block))
        })
        .max_by_key(|(depth, rank, block)| {
            (*depth, *rank, core::cmp::Reverse(block.span.len_bytes()))
        })
        .map(|(_, _, block)| block)
}

fn descends_from(parsed: &ParsedDocument, id: RenderNodeId, ancestor: RenderNodeId) -> bool {
    let mut current = Some(id);
    while let Some(id) = current {
        if id == ancestor {
            return true;
        }
        current = parsed.source_map.parent_of(id);
    }
    false
}

fn affinity_rank(span: SourceSpan, anchor: TextAnchor) -> Option<u8> {
    let offset = anchor.offset;
    if span.is_empty() && span.start() == offset {
        return Some(4);
    }
    if span.contains(offset) && span.start() < offset {
        return Some(4);
    }
    if span.start() == offset && span.end() > offset {
        return Some(if anchor.bias == umark_document::AnchorBias::After {
            4
        } else {
            2
        });
    }
    if span.end() == offset && span.start() < offset {
        return Some(if anchor.bias == umark_document::AnchorBias::Before {
            4
        } else {
            1
        });
    }
    None
}

fn exact_marker(
    parsed: &ParsedDocument,
    owner: RenderNodeId,
    kind: MarkerKind,
    operation: &'static str,
) -> Result<SourceSpan, BlockPlanIssue> {
    optional_exact_marker(parsed, owner, kind, operation)?.ok_or_else(|| {
        issue(
            operation,
            "required parser marker is missing",
            parsed.source_map.span_for_node(owner),
        )
    })
}

fn optional_exact_marker(
    parsed: &ParsedDocument,
    owner: RenderNodeId,
    kind: MarkerKind,
    operation: &'static str,
) -> Result<Option<SourceSpan>, BlockPlanIssue> {
    let mut markers = parsed
        .marker_map
        .markers_for_owner(owner)
        .filter(|marker| marker.kind == kind);
    let first = markers.next().map(|marker| marker.span);
    if markers.next().is_some() {
        Err(issue(
            operation,
            "parser marker ownership is ambiguous",
            parsed.source_map.span_for_node(owner),
        ))
    } else {
        Ok(first)
    }
}

fn item_indent_len(
    document: &DocumentBuffer,
    parsed: &ParsedDocument,
    item: &ParsedBlock,
) -> Result<usize, BlockPlanIssue> {
    let marker = exact_marker(parsed, item.id, MarkerKind::ListMarker, "list edit")?;
    let line = document.utf8_to_line(marker.start()).map_err(|_| {
        issue(
            "list edit",
            "parent list line is unavailable",
            Some(item.span),
        )
    })?;
    let start = document.line_start_utf8(line).map_err(|_| {
        issue(
            "list edit",
            "parent list line start is unavailable",
            Some(item.span),
        )
    })?;
    let span = SourceSpan::try_new(start, marker.start()).map_err(|_| {
        issue(
            "list edit",
            "parent indentation is reversed",
            Some(item.span),
        )
    })?;
    let source = bounded_slice(
        document,
        span,
        crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES,
        "list edit",
    )?;
    if source.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
        Ok(source.len())
    } else {
        Err(issue(
            "list edit",
            "parent indentation includes an unsupported container",
            Some(span),
        ))
    }
}

fn parent_content_indentation(
    document: &DocumentBuffer,
    parsed: &ParsedDocument,
    item: &ParsedBlock,
) -> Result<String, BlockPlanIssue> {
    let marker = exact_marker(parsed, item.id, MarkerKind::ListMarker, "list indent")?;
    let content_start = item
        .children
        .iter()
        .find(|child| child.kind == ParsedBlockKind::Paragraph)
        .and_then(|child| child.content_span.or(Some(child.span)))
        .map(SourceSpan::start)
        .ok_or_else(|| {
            issue(
                "list indent",
                "previous sibling has no exact paragraph content",
                Some(item.span),
            )
        })?;
    let width = content_start
        .get()
        .checked_sub(marker.start().get())
        .ok_or_else(|| {
            issue(
                "list indent",
                "previous sibling content precedes its marker",
                Some(item.span),
            )
        })?;
    if width == 0 || width > crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES {
        return Err(issue(
            "list indent",
            "previous sibling content column is outside bounded policy",
            Some(item.span),
        ));
    }
    let line = document.utf8_to_line(marker.start()).map_err(|_| {
        issue(
            "list indent",
            "previous sibling line is unavailable",
            Some(item.span),
        )
    })?;
    let line_start = document.line_start_utf8(line).map_err(|_| {
        issue(
            "list indent",
            "previous sibling line start is unavailable",
            Some(item.span),
        )
    })?;
    let outer_indent = SourceSpan::try_new(line_start, marker.start()).map_err(|_| {
        issue(
            "list indent",
            "previous sibling indentation is reversed",
            Some(item.span),
        )
    })?;
    let marker_padding = SourceSpan::try_new(marker.end(), content_start).map_err(|_| {
        issue(
            "list indent",
            "previous sibling marker padding is reversed",
            Some(item.span),
        )
    })?;
    let outer_source = bounded_slice(
        document,
        outer_indent,
        crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES,
        "list indent",
    )?;
    let padding_source = bounded_slice(
        document,
        marker_padding,
        crate::input_rules::MAX_BLOCK_RULE_PREFIX_BYTES,
        "list indent",
    )?;
    if padding_source.is_empty()
        || !outer_source.bytes().all(|byte| byte == b' ')
        || !padding_source.bytes().all(|byte| byte == b' ')
    {
        return Err(issue(
            "list indent",
            "tabbed or mixed parent indentation cannot be reproduced losslessly",
            Some(SourceSpan::try_new(line_start, content_start).map_err(|_| {
                issue(
                    "list indent",
                    "parent prefix span is reversed",
                    Some(item.span),
                )
            })?),
        ));
    }
    Ok(" ".repeat(width))
}

fn find_render_code(blocks: &[RenderBlock], id: RenderNodeId) -> Option<&CodeBlock> {
    for block in blocks {
        if block.id == id {
            return match &block.kind {
                RenderBlockKind::CodeBlock(code) => Some(code),
                _ => None,
            };
        }
        let nested = match &block.kind {
            RenderBlockKind::BlockQuote(quote) => find_render_code(&quote.blocks, id),
            RenderBlockKind::List(list) => list
                .items
                .iter()
                .find_map(|item| find_render_code(&item.blocks, id)),
            _ => None,
        };
        if nested.is_some() {
            return nested;
        }
    }
    None
}

fn bounded_slice(
    document: &DocumentBuffer,
    span: SourceSpan,
    maximum: usize,
    operation: &'static str,
) -> Result<String, BlockPlanIssue> {
    if span.len_bytes() > maximum {
        return Err(issue(
            operation,
            "exact source evidence exceeds the operation bound",
            Some(span),
        ));
    }
    document.slice_to_string(span).map_err(|_| {
        issue(
            operation,
            "exact source evidence is not readable",
            Some(span),
        )
    })
}

fn source_byte(
    document: &DocumentBuffer,
    offset: Utf8Offset,
) -> Result<Option<u8>, BlockPlanIssue> {
    if offset.get() >= document.len_bytes() {
        return Ok(None);
    }
    let (chunk, chunk_start) = document.chunk_at_utf8(offset).map_err(|_| {
        issue(
            "blockquote edit",
            "quote separator byte is not readable",
            Some(SourceSpan::empty_at(offset)),
        )
    })?;
    let local = offset.get().checked_sub(chunk_start.get()).ok_or_else(|| {
        issue(
            "blockquote edit",
            "quote separator chunk precedes its coordinate",
            Some(SourceSpan::empty_at(offset)),
        )
    })?;
    Ok(chunk.as_bytes().get(local).copied())
}

const fn issue(
    operation: &'static str,
    reason: &'static str,
    source_span: Option<SourceSpan>,
) -> BlockPlanIssue {
    BlockPlanIssue {
        operation,
        reason,
        source_span,
    }
}
