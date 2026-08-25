//! Lossless paragraph and inline projection.

use umark_document::{DocumentBuffer, SourceSpan, TextAnchor, Utf8Offset};
use umark_markdown::{
    Editability, MarkerKind, MarkerMap, MarkerSpan, ParsedBlock, ParsedInline, ParsedInlineKind,
};
use umark_render_model::{RenderInline, RenderInlineKind, RenderNodeId};

use crate::projection::{
    ProjectionError, RichBlockKind, RichBlockProjection, RichStyleKind, RichStyleRun,
};
use crate::projection_map::{
    VisualSegmentKind, VisualSource, VisualSourceMap, VisualSourceMapBuilder,
};
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

pub(crate) fn project_paragraph(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    render_inlines: &[RenderInline],
    marker_map: &MarkerMap,
) -> Result<RichBlockProjection, ProjectionError> {
    let body = project_inline_body(
        document,
        parsed.span,
        &parsed.inlines,
        render_inlines,
        marker_map,
        parsed.editability == Editability::LosslessEditable,
    )?;
    let mut style_runs = body.style_runs;
    if body.visual_map.len_utf8().get() != 0 {
        style_runs.insert(
            0,
            RichStyleRun {
                range: VisualRange::try_new(VisualUtf8Offset::new(0), body.visual_map.len_utf8())?,
                kind: RichStyleKind::Paragraph,
            },
        );
    }
    Ok(RichBlockProjection {
        node_id: Some(parsed.id),
        source_anchor: TextAnchor::before(parsed.span.start()),
        source_span: parsed.span,
        content_span: parsed.content_span,
        kind: RichBlockKind::Paragraph,
        editability: parsed.editability,
        visual_map: body.visual_map,
        style_runs,
    })
}

pub(crate) struct InlineProjectionBody {
    pub(crate) visual_map: VisualSourceMap,
    pub(crate) style_runs: Vec<RichStyleRun>,
}

pub(crate) fn project_inline_body(
    document: &DocumentBuffer,
    source_span: SourceSpan,
    parsed_inlines: &[ParsedInline],
    render_inlines: &[RenderInline],
    marker_map: &MarkerMap,
    block_editable: bool,
) -> Result<InlineProjectionBody, ProjectionError> {
    let mut builder = VisualSourceMapBuilder::new();
    let mut style_runs = Vec::new();

    project_inline_extent_into(
        document,
        source_span,
        parsed_inlines,
        render_inlines,
        marker_map,
        block_editable,
        &mut builder,
        &mut style_runs,
    )?;

    Ok(InlineProjectionBody {
        visual_map: builder.finish(),
        style_runs,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn project_inline_extent_into(
    document: &DocumentBuffer,
    source_span: SourceSpan,
    parsed_inlines: &[ParsedInline],
    render_inlines: &[RenderInline],
    marker_map: &MarkerMap,
    block_editable: bool,
    builder: &mut VisualSourceMapBuilder,
    style_runs: &mut Vec<RichStyleRun>,
) -> Result<(), ProjectionError> {
    if parsed_inlines.is_empty() {
        if source_span.is_empty() {
            builder.push_empty_identity(TextAnchor::before(source_span.start()));
        } else {
            let _ = builder.push_source(
                document,
                source_span,
                if block_editable {
                    VisualSegmentKind::EditableIdentity
                } else {
                    VisualSegmentKind::SyntheticReadOnly
                },
            )?;
        }
        Ok(())
    } else {
        project_inline_sequence(
            document,
            source_span,
            parsed_inlines,
            render_inlines,
            marker_map,
            block_editable,
            builder,
            style_runs,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn project_inline_sequence(
    document: &DocumentBuffer,
    extent: SourceSpan,
    parsed_inlines: &[ParsedInline],
    render_inlines: &[RenderInline],
    marker_map: &MarkerMap,
    block_editable: bool,
    builder: &mut VisualSourceMapBuilder,
    style_runs: &mut Vec<RichStyleRun>,
) -> Result<(), ProjectionError> {
    if parsed_inlines.len() != render_inlines.len() {
        return Err(zipper_error(
            None,
            format!(
                "inline parsed/render counts differ: {} versus {}",
                parsed_inlines.len(),
                render_inlines.len()
            ),
        ));
    }

    let mut cursor = extent.start();
    for (parsed, render) in parsed_inlines.iter().zip(render_inlines) {
        if parsed.id != render.id {
            return Err(zipper_error(
                Some(parsed.id),
                format!(
                    "parsed inline {} was paired with render inline {}",
                    parsed.id, render.id
                ),
            ));
        }
        if parsed.span.start() < cursor || parsed.span.end() > extent.end() {
            return Err(zipper_error(
                Some(parsed.id),
                "inline source span lies outside its ordered parent extent".to_owned(),
            ));
        }
        if cursor < parsed.span.start() {
            let gap = SourceSpan::try_new(cursor, parsed.span.start())?;
            let _ = builder.push_source(
                document,
                gap,
                if block_editable {
                    VisualSegmentKind::EditableIdentity
                } else {
                    VisualSegmentKind::SyntheticReadOnly
                },
            )?;
        }
        project_inline(
            document,
            parsed,
            render,
            marker_map,
            block_editable,
            builder,
            style_runs,
        )?;
        cursor = parsed.span.end();
    }
    if cursor < extent.end() {
        let trailing = SourceSpan::try_new(cursor, extent.end())?;
        let _ = builder.push_source(
            document,
            trailing,
            if block_editable {
                VisualSegmentKind::EditableIdentity
            } else {
                VisualSegmentKind::SyntheticReadOnly
            },
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn project_inline(
    document: &DocumentBuffer,
    parsed: &ParsedInline,
    render: &RenderInline,
    marker_map: &MarkerMap,
    block_editable: bool,
    builder: &mut VisualSourceMapBuilder,
    style_runs: &mut Vec<RichStyleRun>,
) -> Result<(), ProjectionError> {
    let editable = block_editable && parsed.editability == Editability::LosslessEditable;
    match (&parsed.kind, &render.kind) {
        (ParsedInlineKind::Text, RenderInlineKind::Text(text)) => {
            project_semantic_leaf(document, parsed.span, text, editable, builder)?;
        }
        (ParsedInlineKind::InlineCode, RenderInlineKind::InlineCode(text)) => {
            project_delimited_leaf(
                document,
                parsed,
                text,
                marker_map,
                MarkerKind::InlineCodeOpen,
                MarkerKind::InlineCodeClose,
                editable,
                RichStyleKind::InlineCode,
                builder,
                style_runs,
            )?;
        }
        (ParsedInlineKind::SoftBreak, RenderInlineKind::SoftBreak)
        | (ParsedInlineKind::HardBreak, RenderInlineKind::HardBreak) => {
            project_semantic_leaf(document, parsed.span, "\n", editable, builder)?;
        }
        (ParsedInlineKind::Raw, RenderInlineKind::Raw(_)) => {
            let start = builder.current_utf8();
            let _ =
                builder.push_source(document, parsed.span, VisualSegmentKind::SyntheticReadOnly)?;
            push_style(
                style_runs,
                start,
                builder.current_utf8(),
                RichStyleKind::Raw,
            )?;
        }
        (ParsedInlineKind::Emphasis, RenderInlineKind::Emphasis(children)) => {
            project_container(
                document,
                parsed,
                children,
                marker_map,
                &[MarkerKind::EmphasisOpen, MarkerKind::EmphasisClose],
                editable,
                RichStyleKind::Emphasis,
                builder,
                style_runs,
            )?;
        }
        (ParsedInlineKind::Strong, RenderInlineKind::Strong(children)) => {
            project_container(
                document,
                parsed,
                children,
                marker_map,
                &[MarkerKind::StrongOpen, MarkerKind::StrongClose],
                editable,
                RichStyleKind::Strong,
                builder,
                style_runs,
            )?;
        }
        (ParsedInlineKind::Strikethrough, RenderInlineKind::Strikethrough(children)) => {
            project_container(
                document,
                parsed,
                children,
                marker_map,
                &[
                    MarkerKind::StrikethroughOpen,
                    MarkerKind::StrikethroughClose,
                ],
                editable,
                RichStyleKind::Strikethrough,
                builder,
                style_runs,
            )?;
        }
        (ParsedInlineKind::Link, RenderInlineKind::Link(link)) => {
            project_container(
                document,
                parsed,
                &link.children,
                marker_map,
                &[
                    MarkerKind::LinkLabelOpen,
                    MarkerKind::LinkLabelClose,
                    MarkerKind::LinkDestinationOpen,
                    MarkerKind::LinkDestinationClose,
                ],
                editable,
                RichStyleKind::Link,
                builder,
                style_runs,
            )?;
        }
        (ParsedInlineKind::Image, RenderInlineKind::Image(image)) => {
            project_container(
                document,
                parsed,
                &image.alt,
                marker_map,
                &[
                    MarkerKind::ImageBang,
                    MarkerKind::LinkLabelOpen,
                    MarkerKind::LinkLabelClose,
                    MarkerKind::LinkDestinationOpen,
                    MarkerKind::LinkDestinationClose,
                ],
                false,
                RichStyleKind::Link,
                builder,
                style_runs,
            )?;
        }
        _ => {
            return Err(zipper_error(
                Some(parsed.id),
                "parsed and render inline kinds disagree".to_owned(),
            ));
        }
    }
    Ok(())
}

fn project_semantic_leaf(
    document: &DocumentBuffer,
    span: SourceSpan,
    semantic: &str,
    editable: bool,
    builder: &mut VisualSourceMapBuilder,
) -> Result<(), ProjectionError> {
    if source_span_equals(document, span, semantic)? {
        let _ = builder.push_source(
            document,
            span,
            if editable {
                VisualSegmentKind::EditableIdentity
            } else {
                VisualSegmentKind::SyntheticReadOnly
            },
        )?;
    } else {
        let _ = builder.push_owned(
            VisualSource::Span(span),
            VisualSegmentKind::AtomicSemantic,
            semantic,
        )?;
    }
    Ok(())
}

fn source_span_equals(
    document: &DocumentBuffer,
    span: SourceSpan,
    semantic: &str,
) -> Result<bool, ProjectionError> {
    if span.len_bytes() != semantic.len() {
        return Ok(false);
    }
    let mut source_cursor = span.start().get();
    let mut semantic_cursor = 0usize;
    while source_cursor < span.end().get() {
        let source_offset = umark_document::Utf8Offset::new(source_cursor);
        let (chunk, chunk_start) = match document.chunk_beginning_at_utf8(source_offset) {
            Some(chunk) => chunk,
            None => document.chunk_at_utf8(source_offset)?,
        };
        let local_start = source_cursor
            .checked_sub(chunk_start.get())
            .ok_or_else(|| {
                zipper_error(
                    None,
                    "document chunk begins after requested source".to_owned(),
                )
            })?;
        let available = chunk.len().checked_sub(local_start).ok_or_else(|| {
            zipper_error(
                None,
                "document chunk offset exceeded chunk length".to_owned(),
            )
        })?;
        if available == 0 {
            return Err(zipper_error(
                None,
                "document chunk made no progress while comparing inline source".to_owned(),
            ));
        }
        let remaining = span.end().get() - source_cursor;
        let length = available.min(remaining);
        let source_end = local_start
            .checked_add(length)
            .ok_or_else(|| zipper_error(None, "source comparison offset overflowed".to_owned()))?;
        let semantic_end = semantic_cursor.checked_add(length).ok_or_else(|| {
            zipper_error(None, "semantic comparison offset overflowed".to_owned())
        })?;
        let source_bytes = chunk
            .as_bytes()
            .get(local_start..source_end)
            .ok_or_else(|| {
                zipper_error(None, "source comparison range left its chunk".to_owned())
            })?;
        let semantic_bytes = semantic
            .as_bytes()
            .get(semantic_cursor..semantic_end)
            .ok_or_else(|| {
                zipper_error(None, "semantic comparison range left its text".to_owned())
            })?;
        if source_bytes != semantic_bytes {
            return Ok(false);
        }
        source_cursor = source_cursor
            .checked_add(length)
            .ok_or_else(|| zipper_error(None, "source comparison cursor overflowed".to_owned()))?;
        semantic_cursor = semantic_end;
    }
    Ok(semantic_cursor == semantic.len())
}

#[allow(clippy::too_many_arguments)]
fn project_delimited_leaf(
    document: &DocumentBuffer,
    parsed: &ParsedInline,
    semantic: &str,
    marker_map: &MarkerMap,
    open_kind: MarkerKind,
    close_kind: MarkerKind,
    editable: bool,
    style: RichStyleKind,
    builder: &mut VisualSourceMapBuilder,
    style_runs: &mut Vec<RichStyleRun>,
) -> Result<(), ProjectionError> {
    let Some(open) = unique_marker(marker_map, parsed.id, open_kind)? else {
        return project_raw_inline(document, parsed.span, builder, style_runs);
    };
    let Some(close) = unique_marker(marker_map, parsed.id, close_kind)? else {
        return project_raw_inline(document, parsed.span, builder, style_runs);
    };
    if open.span.start() != parsed.span.start()
        || close.span.end() != parsed.span.end()
        || open.span.end() > close.span.start()
    {
        return project_raw_inline(document, parsed.span, builder, style_runs);
    }
    let content = SourceSpan::try_new(open.span.end(), close.span.start())?;
    let padded_identity = inline_code_padded_identity_span(document, content, semantic)?;
    if let Some(identity) = padded_identity {
        builder.push_hidden(SourceSpan::try_new(open.span.start(), identity.start())?)?;
        let start = builder.current_utf8();
        project_semantic_leaf(document, identity, semantic, editable, builder)?;
        let end = builder.current_utf8();
        builder.push_hidden(SourceSpan::try_new(identity.end(), close.span.end())?)?;
        push_style(style_runs, start, end, style)?;
        return Ok(());
    }
    builder.push_hidden(open.span)?;
    let start = builder.current_utf8();
    project_semantic_leaf(document, content, semantic, editable, builder)?;
    let end = builder.current_utf8();
    builder.push_hidden(close.span)?;
    push_style(style_runs, start, end, style)?;
    Ok(())
}

fn inline_code_padded_identity_span(
    document: &DocumentBuffer,
    content: SourceSpan,
    semantic: &str,
) -> Result<Option<SourceSpan>, ProjectionError> {
    if content.len_bytes() < 2 {
        return Ok(None);
    }
    if !source_edge_is_ascii_space(document, content, true)?
        || !source_edge_is_ascii_space(document, content, false)?
    {
        return Ok(None);
    }
    let Some(start) = content.start().get().checked_add(1) else {
        return Err(ProjectionError::CoordinateOverflow);
    };
    let Some(end) = content.end().get().checked_sub(1) else {
        return Err(ProjectionError::CoordinateUnderflow);
    };
    let identity = SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end))?;
    let leading =
        document.slice_to_string(SourceSpan::try_new(content.start(), identity.start())?)?;
    let trailing = document.slice_to_string(SourceSpan::try_new(identity.end(), content.end())?)?;
    if leading == " " && trailing == " " && source_span_equals(document, identity, semantic)? {
        Ok(Some(identity))
    } else {
        Ok(None)
    }
}

fn source_edge_is_ascii_space(
    document: &DocumentBuffer,
    span: SourceSpan,
    leading: bool,
) -> Result<bool, ProjectionError> {
    let boundary = if leading {
        document.utf8_to_char(span.start())?
    } else {
        document.utf8_to_char(span.end())?
    };
    let character = if leading {
        boundary
    } else {
        let Some(previous) = boundary.get().checked_sub(1) else {
            return Ok(false);
        };
        umark_document::CharOffset::new(previous)
    };
    let start = document.char_to_utf8(character)?;
    let next = character
        .get()
        .checked_add(1)
        .ok_or(ProjectionError::CoordinateOverflow)?;
    let end = document.char_to_utf8(umark_document::CharOffset::new(next))?;
    Ok(document.slice_to_string(SourceSpan::try_new(start, end)?)? == " ")
}

#[allow(clippy::too_many_arguments)]
fn project_container(
    document: &DocumentBuffer,
    parsed: &ParsedInline,
    render_children: &[RenderInline],
    marker_map: &MarkerMap,
    required_markers: &[MarkerKind],
    editable: bool,
    style: RichStyleKind,
    builder: &mut VisualSourceMapBuilder,
    style_runs: &mut Vec<RichStyleRun>,
) -> Result<(), ProjectionError> {
    let optional_markers = required_markers
        .iter()
        .map(|kind| unique_marker(marker_map, parsed.id, *kind))
        .collect::<Result<Vec<_>, _>>()?;
    if optional_markers.iter().any(Option::is_none) {
        return project_raw_inline(document, parsed.span, builder, style_runs);
    }
    let exact_markers = optional_markers.into_iter().flatten().collect::<Vec<_>>();
    if exact_markers.iter().any(|marker| {
        marker.span.start() < parsed.span.start() || marker.span.end() > parsed.span.end()
    }) {
        return project_raw_inline(document, parsed.span, builder, style_runs);
    }
    let label_bounds = label_content_bounds(parsed, marker_map)?;
    let content = if let Some(bounds) = label_bounds {
        bounds
    } else {
        let Some(open) = exact_markers.first() else {
            return project_raw_inline(document, parsed.span, builder, style_runs);
        };
        let Some(close) = exact_markers.last() else {
            return project_raw_inline(document, parsed.span, builder, style_runs);
        };
        SourceSpan::try_new(open.span.end(), close.span.start())?
    };
    if content.start() < parsed.span.start() || content.end() > parsed.span.end() {
        return project_raw_inline(document, parsed.span, builder, style_runs);
    }
    if parsed.span.start() < content.start() {
        builder.push_hidden(SourceSpan::try_new(parsed.span.start(), content.start())?)?;
    }
    let start = builder.current_utf8();
    if parsed.children.is_empty() {
        builder.push_empty_identity(TextAnchor::before(content.start()));
    } else {
        project_inline_sequence(
            document,
            content,
            &parsed.children,
            render_children,
            marker_map,
            editable,
            builder,
            style_runs,
        )?;
    }
    let end = builder.current_utf8();
    if content.end() < parsed.span.end() {
        builder.push_hidden(SourceSpan::try_new(content.end(), parsed.span.end())?)?;
    }
    push_style(style_runs, start, end, style)?;
    Ok(())
}

fn label_content_bounds(
    parsed: &ParsedInline,
    marker_map: &MarkerMap,
) -> Result<Option<SourceSpan>, ProjectionError> {
    if !matches!(
        parsed.kind,
        ParsedInlineKind::Link | ParsedInlineKind::Image
    ) {
        return Ok(None);
    }
    let Some(open) = unique_marker(marker_map, parsed.id, MarkerKind::LinkLabelOpen)? else {
        return Ok(None);
    };
    let Some(close) = unique_marker(marker_map, parsed.id, MarkerKind::LinkLabelClose)? else {
        return Ok(None);
    };
    Ok(Some(SourceSpan::try_new(
        open.span.end(),
        close.span.start(),
    )?))
}

fn project_raw_inline(
    document: &DocumentBuffer,
    span: SourceSpan,
    builder: &mut VisualSourceMapBuilder,
    style_runs: &mut Vec<RichStyleRun>,
) -> Result<(), ProjectionError> {
    let start = builder.current_utf8();
    let _ = builder.push_source(document, span, VisualSegmentKind::SyntheticReadOnly)?;
    push_style(
        style_runs,
        start,
        builder.current_utf8(),
        RichStyleKind::Raw,
    )
}

fn unique_marker(
    marker_map: &MarkerMap,
    owner: RenderNodeId,
    kind: MarkerKind,
) -> Result<Option<MarkerSpan>, ProjectionError> {
    let mut matches = marker_map
        .markers_for_owner(owner)
        .filter(|marker| marker.kind == kind);
    let first = matches.next().copied();
    if matches.next().is_some() {
        Err(zipper_error(
            Some(owner),
            format!("multiple {kind:?} markers exist for one inline"),
        ))
    } else {
        Ok(first)
    }
}

fn push_style(
    runs: &mut Vec<RichStyleRun>,
    start: VisualUtf8Offset,
    end: VisualUtf8Offset,
    kind: RichStyleKind,
) -> Result<(), ProjectionError> {
    if start < end {
        runs.push(RichStyleRun {
            range: VisualRange::try_new(start, end)?,
            kind,
        });
    }
    Ok(())
}

fn zipper_error(node_id: Option<RenderNodeId>, reason: String) -> ProjectionError {
    ProjectionError::ZipperMismatch { node_id, reason }
}
