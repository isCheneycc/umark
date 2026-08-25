//! ATX heading projection with conservative Setext/closing-marker fallback.

use umark_document::{DocumentBuffer, SourceSpan, TextAnchor};
use umark_markdown::{Editability, MarkerKind, MarkerMap, MarkerSpan, ParsedBlock};
use umark_render_model::{HeadingBlock, RenderNodeId};

use crate::paragraph::project_inline_extent_into;
use crate::projection::{
    ProjectionError, RichBlockKind, RichBlockProjection, RichStyleKind, RichStyleRun,
};
use crate::projection_map::{VisualSegmentKind, VisualSourceMapBuilder};
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

pub(crate) fn project_heading(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    heading: &HeadingBlock,
    marker_map: &MarkerMap,
) -> Result<RichBlockProjection, ProjectionError> {
    let prefix = unique_marker(marker_map, parsed.id, MarkerKind::HeadingPrefix)?;
    let setext = unique_marker(marker_map, parsed.id, MarkerKind::SetextUnderline)?;
    let closing = unique_marker(marker_map, parsed.id, MarkerKind::HeadingClosingSequence)?;
    let is_atx = prefix.is_some() && setext.is_none();
    let structurally_editable =
        is_atx && closing.is_none() && parsed.editability == Editability::LosslessEditable;

    // Marker-incomplete headings must not hide bytes inferred from typography.
    // They remain visible as inert source until a future accepted parse can
    // prove exact structure.
    if prefix.is_none() && setext.is_none() {
        return raw_heading(document, parsed, heading);
    }

    let mut builder = VisualSourceMapBuilder::new();
    let mut style_runs = Vec::new();
    let content = parsed.content_span;
    if let Some(content) = content {
        if !heading_marker_geometry_is_valid(parsed.span, content, prefix, setext, closing) {
            return raw_heading(document, parsed, heading);
        }
        push_heading_opening(&mut builder, parsed.span.start(), content.start(), prefix)?;
        project_inline_extent_into(
            document,
            content,
            &parsed.inlines,
            &heading.inlines,
            marker_map,
            structurally_editable,
            &mut builder,
            &mut style_runs,
        )?;
        if content.end() < parsed.span.end() {
            builder.push_hidden(SourceSpan::try_new(content.end(), parsed.span.end())?)?;
        }
    } else if structurally_editable {
        // An exact empty ATX heading has no inline content. The parser-proven
        // marker is retained separately from indentation/trailing whitespace,
        // and the insertion point remains canonical.
        push_heading_opening(&mut builder, parsed.span.start(), parsed.span.end(), prefix)?;
        builder.push_empty_identity(TextAnchor::after(parsed.span.end()));
    } else {
        return raw_heading(document, parsed, heading);
    }

    let visible_end = builder.current_utf8();
    if visible_end.get() != 0 {
        style_runs.insert(
            0,
            RichStyleRun {
                range: VisualRange::try_new(VisualUtf8Offset::new(0), visible_end)?,
                kind: RichStyleKind::Heading(heading.level),
            },
        );
    }

    Ok(RichBlockProjection {
        node_id: Some(parsed.id),
        source_anchor: TextAnchor::before(parsed.span.start()),
        source_span: parsed.span,
        content_span: parsed.content_span,
        kind: RichBlockKind::Heading(heading.level),
        editability: if structurally_editable {
            Editability::LosslessEditable
        } else {
            Editability::ReadOnlyStructured
        },
        visual_map: builder.finish(),
        style_runs,
    })
}

fn push_heading_opening(
    builder: &mut VisualSourceMapBuilder,
    block_start: umark_document::Utf8Offset,
    content_start: umark_document::Utf8Offset,
    prefix: Option<MarkerSpan>,
) -> Result<(), ProjectionError> {
    let Some(prefix) = prefix else {
        if block_start < content_start {
            builder.push_hidden(SourceSpan::try_new(block_start, content_start)?)?;
        }
        return Ok(());
    };

    if block_start < prefix.span.start() {
        builder.push_hidden(SourceSpan::try_new(block_start, prefix.span.start())?)?;
    }
    builder.push_hidden_marker(prefix.span, MarkerKind::HeadingPrefix)?;
    if prefix.span.end() < content_start {
        builder.push_hidden(SourceSpan::try_new(prefix.span.end(), content_start)?)?;
    }
    Ok(())
}

fn heading_marker_geometry_is_valid(
    block: SourceSpan,
    content: SourceSpan,
    prefix: Option<MarkerSpan>,
    setext: Option<MarkerSpan>,
    closing: Option<MarkerSpan>,
) -> bool {
    if content.start() < block.start() || content.end() > block.end() {
        return false;
    }
    let prefix_valid = prefix.is_none_or(|marker| {
        marker.span.start() >= block.start() && marker.span.end() <= content.start()
    });
    let setext_valid = setext.is_none_or(|marker| {
        marker.span.start() >= content.end() && marker.span.end() <= block.end()
    });
    let closing_valid = closing.is_none_or(|marker| {
        marker.span.start() >= content.end() && marker.span.end() <= block.end()
    });
    prefix_valid && setext_valid && closing_valid
}

fn raw_heading(
    document: &DocumentBuffer,
    parsed: &ParsedBlock,
    heading: &HeadingBlock,
) -> Result<RichBlockProjection, ProjectionError> {
    let mut builder = VisualSourceMapBuilder::new();
    if parsed.span.is_empty() {
        builder.push_empty_identity(TextAnchor::before(parsed.span.start()));
    } else {
        let _ = builder.push_source(document, parsed.span, VisualSegmentKind::SyntheticReadOnly)?;
    }
    let visual_map = builder.finish();
    let style_runs = if visual_map.len_utf8().get() == 0 {
        Vec::new()
    } else {
        vec![RichStyleRun {
            range: VisualRange::try_new(VisualUtf8Offset::new(0), visual_map.len_utf8())?,
            kind: RichStyleKind::Heading(heading.level),
        }]
    };
    Ok(RichBlockProjection {
        node_id: Some(parsed.id),
        source_anchor: TextAnchor::before(parsed.span.start()),
        source_span: parsed.span,
        content_span: parsed.content_span,
        kind: RichBlockKind::Heading(heading.level),
        editability: Editability::ReadOnlyStructured,
        visual_map,
        style_runs,
    })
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
        Err(ProjectionError::ZipperMismatch {
            node_id: Some(owner),
            reason: format!("multiple {kind:?} markers exist for one heading"),
        })
    } else {
        Ok(first)
    }
}
