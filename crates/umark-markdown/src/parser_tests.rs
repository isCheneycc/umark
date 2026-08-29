use comrak::nodes::Sourcepos;
use umark_document::{DocumentBuffer, DocumentSnapshot, SourceSpan, Utf8Offset};
use umark_render_model::{
    HeadingLevel, RawBlockKind, RenderBlock, RenderBlockKind, RenderInline, RenderInlineKind,
    TableAlignment,
};

use super::{Converter, MarkdownError, NodeIdAllocator, parse_snapshot, sourcepos_to_span};
use crate::block_tree::{Editability, ParsedBlock, ParsedBlockKind};
use crate::marker_map::MarkerKind;
use crate::options::MarkdownOptions;
use crate::parsed_document::{MarkdownDiagnosticCode, ParsedDocument};

const COMMONMARK: &str = include_str!("../../../resources/fixtures/commonmark.md");
const GFM: &str = include_str!("../../../resources/fixtures/gfm.md");
const CJK: &str = include_str!("../../../resources/fixtures/cjk.md");
const EMOJI: &str = include_str!("../../../resources/fixtures/emoji.md");
const RAW_HTML: &str = include_str!("../../../resources/fixtures/raw-html.md");
const FRONT_MATTER: &str = include_str!("../../../resources/fixtures/front-matter.md");
const UNSUPPORTED: &str = include_str!("../../../resources/fixtures/unsupported.md");
const TABLES: &str = include_str!("../../../resources/fixtures/tables.md");
const MARKERS: &str = include_str!("../../../resources/fixtures/markers.md");

fn parse(source: &str) -> (DocumentSnapshot, ParsedDocument) {
    let document = DocumentBuffer::from_text(source);
    let snapshot = match document.committed_snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => panic!("test document must produce committed snapshot: {error}"),
    };
    let parsed = match parse_snapshot(&snapshot, &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("test Markdown must parse: {error}"),
    };
    (snapshot, parsed)
}

fn slice(snapshot: &DocumentSnapshot, span: SourceSpan) -> String {
    match snapshot.slice_to_string(span) {
        Ok(source) => source,
        Err(error) => panic!("mapped test span must slice: {error}"),
    }
}

fn collect_inlines<'a>(blocks: &'a [RenderBlock], output: &mut Vec<&'a RenderInline>) {
    for block in blocks {
        match &block.kind {
            RenderBlockKind::Paragraph(paragraph) => {
                collect_inline_children(&paragraph.inlines, output);
            }
            RenderBlockKind::Heading(heading) => {
                collect_inline_children(&heading.inlines, output);
            }
            RenderBlockKind::BlockQuote(quote) => collect_inlines(&quote.blocks, output),
            RenderBlockKind::List(list) => {
                for item in &list.items {
                    collect_inlines(&item.blocks, output);
                }
            }
            RenderBlockKind::Table(table) => {
                for cell in &table.header.cells {
                    collect_inline_children(&cell.inlines, output);
                }
                for row in &table.body {
                    for cell in &row.cells {
                        collect_inline_children(&cell.inlines, output);
                    }
                }
            }
            RenderBlockKind::CodeBlock(_)
            | RenderBlockKind::ThematicBreak
            | RenderBlockKind::Raw(_) => {}
        }
    }
}

fn collect_inline_children<'a>(inlines: &'a [RenderInline], output: &mut Vec<&'a RenderInline>) {
    for inline in inlines {
        output.push(inline);
        match &inline.kind {
            RenderInlineKind::Emphasis(children)
            | RenderInlineKind::Strong(children)
            | RenderInlineKind::Strikethrough(children) => {
                collect_inline_children(children, output);
            }
            RenderInlineKind::Link(link) => collect_inline_children(&link.children, output),
            RenderInlineKind::Image(image) => collect_inline_children(&image.alt, output),
            RenderInlineKind::Text(_)
            | RenderInlineKind::InlineCode(_)
            | RenderInlineKind::SoftBreak
            | RenderInlineKind::HardBreak
            | RenderInlineKind::Raw(_) => {}
        }
    }
}

fn parsed_subtree_any(block: &ParsedBlock, predicate: &impl Fn(&ParsedBlock) -> bool) -> bool {
    predicate(block)
        || block
            .children
            .iter()
            .any(|child| parsed_subtree_any(child, predicate))
}

#[test]
fn options_reject_character_columns_and_disabled_extensions() {
    let document = DocumentBuffer::from_text("text");
    let snapshot = match document.committed_snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => panic!("snapshot failed: {error}"),
    };
    let mut options = MarkdownOptions {
        sourcepos_chars: true,
        ..MarkdownOptions::default()
    };
    assert_eq!(
        parse_snapshot(&snapshot, &options),
        Err(MarkdownError::UnsupportedOption {
            option: "sourcepos_chars=true",
        })
    );
    options.sourcepos_chars = false;
    options.math = true;
    assert_eq!(
        parse_snapshot(&snapshot, &options),
        Err(MarkdownError::UnsupportedOption { option: "math" })
    );
}

#[test]
fn empty_snapshot_produces_owned_empty_result() {
    let (snapshot, parsed) = parse("");
    assert_eq!(parsed.revision, snapshot.revision());
    assert!(parsed.render_document.blocks.is_empty());
    assert!(parsed.block_tree.blocks.is_empty());
    assert!(parsed.source_map.is_empty());
    assert!(parsed.outline.items.is_empty());
}

#[test]
fn commonmark_fixture_builds_semantics_source_and_markers() {
    let (_, parsed) = parse(COMMONMARK);
    assert_eq!(
        parsed.render_document.metadata.title.as_deref(),
        Some("CommonMark")
    );
    assert!(parsed.render_document.validate().is_ok());
    for required in [
        MarkerKind::HeadingPrefix,
        MarkerKind::SetextUnderline,
        MarkerKind::ThematicBreak,
    ] {
        assert!(
            parsed
                .marker_map
                .all()
                .iter()
                .any(|marker| marker.kind == required),
            "missing marker {required:?}"
        );
    }
}

#[test]
fn h1_through_h6_are_represented_without_invalid_levels() {
    let source = "# 1\n## 2\n### 3\n#### 4\n##### 5\n###### 6\n";
    let (_, parsed) = parse(source);
    let levels = parsed
        .render_document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            RenderBlockKind::Heading(heading) => Some(heading.level),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        levels,
        vec![
            HeadingLevel::H1,
            HeadingLevel::H2,
            HeadingLevel::H3,
            HeadingLevel::H4,
            HeadingLevel::H5,
            HeadingLevel::H6,
        ]
    );
}

#[test]
fn cjk_emoji_combining_and_nul_spans_are_exact_utf8_slices() {
    let source = "中文 😀 e\u{301} \0";
    let (snapshot, parsed) = parse(source);
    let mut inlines = Vec::new();
    collect_inlines(&parsed.render_document.blocks, &mut inlines);
    let text = inlines
        .into_iter()
        .find(|inline| matches!(inline.kind, RenderInlineKind::Text(_)));
    let text = match text {
        Some(text) => text,
        None => panic!("expected semantic text inline"),
    };
    let span = match parsed.source_map.span_for_node(text.id) {
        Some(span) => span,
        None => panic!("text ID must be source mapped"),
    };
    assert_eq!(slice(&snapshot, span), source);
    assert!(snapshot.utf8_to_char(span.start()).is_ok());
    assert!(snapshot.utf8_to_char(span.end()).is_ok());

    let (_, cjk) = parse(CJK);
    let (_, emoji) = parse(EMOJI);
    assert!(cjk.render_document.validate().is_ok());
    assert!(emoji.render_document.validate().is_ok());
}

#[test]
fn lf_crlf_cr_and_mixed_break_spans_preserve_physical_bytes() {
    for source in ["a\nb", "a\r\nb", "a\rb", "a\r\nb\rc\nd"] {
        let (snapshot, parsed) = parse(source);
        let mut inlines = Vec::new();
        collect_inlines(&parsed.render_document.blocks, &mut inlines);
        let break_slices = inlines
            .into_iter()
            .filter(|inline| {
                matches!(
                    inline.kind,
                    RenderInlineKind::SoftBreak | RenderInlineKind::HardBreak
                )
            })
            .map(|inline| {
                let span = match parsed.source_map.span_for_node(inline.id) {
                    Some(span) => span,
                    None => panic!("break must be mapped"),
                };
                slice(&snapshot, span)
            })
            .collect::<Vec<_>>();
        let expected = if source.contains("\r\n") {
            "\r\n"
        } else if source.contains('\r') {
            "\r"
        } else {
            "\n"
        };
        assert!(break_slices.iter().any(|source| source == expected));
    }
}

#[test]
fn nested_emphasis_strong_strike_and_code_markers_are_source_derived() {
    let (_, parsed) = parse("***nested _inner_*** ~~strike~~ ``code ` span``");
    let kinds = parsed
        .marker_map
        .all()
        .iter()
        .map(|marker| marker.kind)
        .collect::<Vec<_>>();
    for required in [
        MarkerKind::EmphasisOpen,
        MarkerKind::EmphasisClose,
        MarkerKind::StrongOpen,
        MarkerKind::StrongClose,
        MarkerKind::StrikethroughOpen,
        MarkerKind::StrikethroughClose,
        MarkerKind::InlineCodeOpen,
        MarkerKind::InlineCodeClose,
    ] {
        assert!(kinds.contains(&required), "missing marker {required:?}");
    }
}

#[test]
fn inline_link_image_and_autolink_use_conservative_marker_policy() {
    let (_, parsed) = parse(
        "[label *nested*](https://example.com/a_(b) \"t\") ![alt](image.png) https://example.org",
    );
    let kinds = parsed
        .marker_map
        .all()
        .iter()
        .map(|marker| marker.kind)
        .collect::<Vec<_>>();
    for required in [
        MarkerKind::LinkLabelOpen,
        MarkerKind::LinkLabelClose,
        MarkerKind::LinkDestinationOpen,
        MarkerKind::LinkDestinationClose,
        MarkerKind::ImageBang,
    ] {
        assert!(kinds.contains(&required), "missing marker {required:?}");
    }
    assert!(
        parsed
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == MarkdownDiagnosticCode::MarkerNotFound)
    );
}

#[test]
fn escaped_markers_and_entities_keep_semantic_text_and_original_spans() {
    let (snapshot, parsed) = parse("\\*literal\\* &amp;");
    let mut inlines = Vec::new();
    collect_inlines(&parsed.render_document.blocks, &mut inlines);
    let semantic = inlines
        .iter()
        .filter_map(|inline| match &inline.kind {
            RenderInlineKind::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<String>();
    assert_eq!(semantic, "*literal* &");
    assert!(
        parsed
            .source_map
            .entries()
            .all(|entry| slice(&snapshot, entry.span).len() == entry.span.len_bytes())
    );
}

#[test]
fn gfm_lists_tasks_nested_lists_and_blockquotes_retain_markers() {
    let source = "- [x] done\n  - [ ] nested\n\n> quoted\n";
    let (_, parsed) = parse(source);
    let kinds = parsed
        .marker_map
        .all()
        .iter()
        .map(|marker| marker.kind)
        .collect::<Vec<_>>();
    assert!(kinds.contains(&MarkerKind::ListMarker));
    assert!(kinds.contains(&MarkerKind::TaskCheckbox));
    assert!(kinds.contains(&MarkerKind::BlockQuoteMarker));

    let (_, gfm) = parse(GFM);
    assert!(gfm.render_document.validate().is_ok());
}

#[test]
fn list_marker_spellings_are_exact_and_containers_inherit_child_safety() {
    for (source, expected_marker) in [
        ("- dash\n", "-"),
        ("* star\n", "*"),
        ("+ plus\n", "+"),
        ("1. period\n", "1."),
        ("23) paren\n", "23)"),
    ] {
        let (snapshot, parsed) = parse(source);
        let list = &parsed.block_tree.blocks[0];
        assert_eq!(list.kind, ParsedBlockKind::List);
        assert_eq!(list.editability, Editability::LosslessEditable);
        let item = &list.children[0];
        assert_eq!(item.kind, ParsedBlockKind::ListItem);
        assert_eq!(item.editability, Editability::LosslessEditable);
        let markers = parsed
            .marker_map
            .markers_for_owner(item.id)
            .filter(|marker| marker.kind == MarkerKind::ListMarker)
            .collect::<Vec<_>>();
        assert_eq!(markers.len(), 1);
        assert_eq!(slice(&snapshot, markers[0].span), expected_marker);
        assert_eq!(snapshot.materialize_text(), source);
    }

    let source = "- item\n\n  ```\n  unclosed\n";
    let (snapshot, parsed) = parse(source);
    let list = &parsed.block_tree.blocks[0];
    assert_eq!(list.kind, ParsedBlockKind::List);
    assert_eq!(list.editability, Editability::ReadOnlyStructured);
    assert!(list.children.iter().any(|item| {
        parsed_subtree_any(item, &|block| {
            block.kind == ParsedBlockKind::CodeBlock
                && block.editability == Editability::ReadOnlyStructured
        })
    }));
    assert_eq!(snapshot.materialize_text(), source);
}

#[test]
fn list_terminated_by_a_structural_block_keeps_lossless_items() {
    // Comrak reports the final item one line ending past the list extent
    // when a blank line and a following structural block close the list.
    // The clamped item must stay inside its parent so the whole list keeps
    // its rich, editable projection.
    for source in [
        "- a\n- b\n\n---\n",
        "- a\n- b\n\n# heading\n",
        "- a\n- b\n\n```\ncode\n```\n",
        "1. a\n2. b\n\n---\n",
    ] {
        let (snapshot, parsed) = parse(source);
        let list = &parsed.block_tree.blocks[0];
        assert_eq!(list.kind, ParsedBlockKind::List, "{source:?}");
        assert_eq!(
            list.editability,
            Editability::LosslessEditable,
            "list before a structural block must stay lossless for {source:?}"
        );
        let last = list
            .children
            .last()
            .unwrap_or_else(|| panic!("items for {source:?}"));
        assert_eq!(
            last.editability,
            Editability::LosslessEditable,
            "{source:?}"
        );
        assert!(
            last.span.end() <= list.span.end(),
            "the final item must not escape its list for {source:?}"
        );
        assert!(
            parsed.diagnostics.is_empty(),
            "no detached-mapping diagnostics expected for {source:?}: {:?}",
            parsed.diagnostics
        );
        assert_eq!(snapshot.materialize_text(), source);
    }
}

#[test]
fn multiline_and_nested_block_quotes_require_every_exact_marker() {
    let source = "> first\n> second\n";
    let (snapshot, parsed) = parse(source);
    let quote = &parsed.block_tree.blocks[0];
    assert_eq!(quote.kind, ParsedBlockKind::BlockQuote);
    assert_eq!(quote.editability, Editability::LosslessEditable);
    let markers = parsed
        .marker_map
        .markers_for_owner(quote.id)
        .filter(|marker| marker.kind == MarkerKind::BlockQuoteMarker)
        .collect::<Vec<_>>();
    assert_eq!(markers.len(), 2);
    assert!(
        markers
            .iter()
            .all(|marker| slice(&snapshot, marker.span) == ">")
    );
    assert_eq!(snapshot.materialize_text(), source);

    let nested_source = "> > first\n> > second\n";
    let (nested_snapshot, nested) = parse(nested_source);
    let outer = &nested.block_tree.blocks[0];
    let inner = &outer.children[0];
    assert_eq!(outer.kind, ParsedBlockKind::BlockQuote);
    assert_eq!(inner.kind, ParsedBlockKind::BlockQuote);
    assert_eq!(outer.editability, Editability::LosslessEditable);
    assert_eq!(inner.editability, Editability::LosslessEditable);
    for quote in [outer, inner] {
        let owned = nested
            .marker_map
            .markers_for_owner(quote.id)
            .filter(|marker| marker.kind == MarkerKind::BlockQuoteMarker)
            .collect::<Vec<_>>();
        assert_eq!(owned.len(), 2);
        assert!(
            owned
                .iter()
                .all(|marker| slice(&nested_snapshot, marker.span) == ">")
        );
    }
    assert_eq!(nested_snapshot.materialize_text(), nested_source);

    let lazy_source = "> first\nlazy continuation\n";
    let (lazy_snapshot, lazy) = parse(lazy_source);
    assert_eq!(
        lazy.block_tree.blocks[0].editability,
        Editability::ReadOnlyStructured
    );
    assert_eq!(lazy_snapshot.materialize_text(), lazy_source);

    let nested_lazy_source = "> > first\n> lazy nested continuation\n";
    let (nested_lazy_snapshot, nested_lazy) = parse(nested_lazy_source);
    let outer = &nested_lazy.block_tree.blocks[0];
    let inner = &outer.children[0];
    assert_eq!(inner.kind, ParsedBlockKind::BlockQuote);
    assert_eq!(inner.editability, Editability::ReadOnlyStructured);
    assert_eq!(outer.editability, Editability::ReadOnlyStructured);
    assert_eq!(nested_lazy_snapshot.materialize_text(), nested_lazy_source);
}

#[test]
fn block_quotes_preserve_utf8_boundaries_for_multilingual_line_endings() {
    for line_ending in ["\n", "\r\n"] {
        for body in [
            "中文结尾。",
            "Emoji 😀",
            "日本語",
            "한글",
            "combining e\u{301}",
        ] {
            let source = format!("> {body}{line_ending}");
            let (snapshot, parsed) = parse(&source);
            let quote = &parsed.block_tree.blocks[0];
            let markers = parsed
                .marker_map
                .markers_for_owner(quote.id)
                .filter(|marker| marker.kind == MarkerKind::BlockQuoteMarker)
                .collect::<Vec<_>>();
            assert_eq!(markers.len(), 1, "source={source:?}");
            assert_eq!(slice(&snapshot, markers[0].span), ">");
            assert_eq!(snapshot.materialize_text(), source);
        }
    }
}

#[test]
fn unicode_block_quotes_parse_in_multiline_nested_and_followed_layouts() {
    for line_ending in ["\n", "\r\n"] {
        let multiline = [
            "> 中文结尾。",
            "> Emoji 😀",
            "> 日本語",
            "> 한글",
            "> combining e\u{301}",
        ]
        .join(line_ending)
            + line_ending;
        let (snapshot, parsed) = parse(&multiline);
        assert_eq!(snapshot.materialize_text(), multiline);
        assert!(parsed.render_document.validate().is_ok());

        let nested = [
            "> > 中文结尾。",
            "> > Emoji 😀",
            "",
            "后续段落",
            "",
            "- 后续列表",
        ]
        .join(line_ending)
            + line_ending;
        let (nested_snapshot, nested_parsed) = parse(&nested);
        assert_eq!(nested_snapshot.materialize_text(), nested);
        assert!(nested_parsed.render_document.validate().is_ok());
        let outer = &nested_parsed.block_tree.blocks[0];
        let inner = &outer.children[0];
        for quote in [outer, inner] {
            assert_eq!(
                nested_parsed
                    .marker_map
                    .markers_for_owner(quote.id)
                    .filter(|marker| marker.kind == MarkerKind::BlockQuoteMarker)
                    .count(),
                2
            );
        }
    }
}

#[test]
fn fenced_indented_unclosed_and_unsupported_code_are_distinct() {
    let source = "``` rust extra\ncode\n```\n\n    indented\n\n```mermaid\ngraph TD\n```\n\n~~~swift\nunclosed\n";
    let (_, parsed) = parse(source);
    let code_blocks = parsed
        .render_document
        .blocks
        .iter()
        .filter_map(|block| match &block.kind {
            RenderBlockKind::CodeBlock(code) => Some(code),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        code_blocks
            .iter()
            .any(|code| { code.fenced && code.closed && code.language.as_deref() == Some("rust") })
    );
    assert!(code_blocks.iter().any(|code| !code.fenced && code.closed));
    assert!(code_blocks.iter().any(|code| code.fenced && !code.closed));
    assert!(parsed.render_document.blocks.iter().any(|block| {
        matches!(
            &block.kind,
            RenderBlockKind::Raw(raw) if raw.kind == RawBlockKind::Mermaid
        )
    }));
    let fence_markers = parsed
        .marker_map
        .all()
        .iter()
        .filter(|marker| marker.kind == MarkerKind::CodeFenceOpen)
        .count();
    assert!(fence_markers >= 2);

    let (_, fixture) = parse(UNSUPPORTED);
    assert!(fixture.render_document.blocks.iter().any(|block| {
        matches!(
            &block.kind,
            RenderBlockKind::Raw(raw)
                if matches!(raw.kind, RawBlockKind::Mermaid | RawBlockKind::PlantUml)
        )
    }));
}

#[test]
fn only_closed_fences_with_exact_literal_bytes_are_losslessly_editable() {
    for source in [
        "```rust\nalpha\n```\n",
        "~~~\n中文 😀\n~~~",
        "```\n```\n",
        "```\r\nCRLF content\r\n```\r\n",
    ] {
        let (snapshot, parsed) = parse(source);
        let block = &parsed.block_tree.blocks[0];
        assert_eq!(block.kind, ParsedBlockKind::CodeBlock);
        assert_eq!(block.editability, Editability::LosslessEditable);
        let content_span = match block.content_span {
            Some(span) => span,
            None => panic!("closed exact fence must expose an exact content span"),
        };
        let literal = match &parsed.render_document.blocks[0].kind {
            RenderBlockKind::CodeBlock(code) => code.literal.as_str(),
            other => panic!("expected code block, got {other:?}"),
        };
        assert_eq!(slice(&snapshot, content_span), literal);
        assert_eq!(snapshot.materialize_text(), source);
    }
    let (_, indented_fence) = parse("  ```rust\n  indented content\n  ```\n");
    assert!(
        indented_fence.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == MarkdownDiagnosticCode::SourceBoundaryMismatch
        })
    );

    for source in [
        "```rust\nunclosed\n",
        "    indented\n",
        "  ```rust\n  indented content\n  ```\n",
    ] {
        let (snapshot, parsed) = parse(source);
        let block = &parsed.block_tree.blocks[0];
        assert_eq!(block.kind, ParsedBlockKind::CodeBlock);
        assert_eq!(block.editability, Editability::ReadOnlyStructured);
        assert_eq!(block.content_span, None);
        assert_eq!(snapshot.materialize_text(), source);
    }

    for (source, expected_kind) in [
        ("```mermaid\ngraph TD\n```\n", RawBlockKind::Mermaid),
        ("```plantuml\nAlice -> Bob\n```\n", RawBlockKind::PlantUml),
        ("```puml\nAlice -> Bob\n```\n", RawBlockKind::PlantUml),
    ] {
        let (snapshot, parsed) = parse(source);
        let block = &parsed.block_tree.blocks[0];
        assert_eq!(block.kind, ParsedBlockKind::Raw);
        assert_eq!(block.editability, Editability::RawFallback);
        assert!(matches!(
            &parsed.render_document.blocks[0].kind,
            RenderBlockKind::Raw(raw) if raw.kind == expected_kind
        ));
        assert_eq!(snapshot.materialize_text(), source);
    }
}

#[test]
fn thematic_break_markers_are_exact_but_blocks_are_always_read_only() {
    for source in ["---\n", "* * *\n", "___\n"] {
        let (snapshot, parsed) = parse(source);
        let block = &parsed.block_tree.blocks[0];
        assert_eq!(block.kind, ParsedBlockKind::ThematicBreak);
        assert_eq!(block.editability, Editability::ReadOnlyStructured);
        let markers = parsed
            .marker_map
            .markers_for_owner(block.id)
            .filter(|marker| marker.kind == MarkerKind::ThematicBreak)
            .collect::<Vec<_>>();
        assert_eq!(markers.len(), 1);
        assert_eq!(slice(&snapshot, markers[0].span), source.trim_end());
        assert_eq!(snapshot.materialize_text(), source);
    }
}

#[test]
fn table_alignment_widths_and_delimiter_marker_are_retained() {
    let (_, parsed) = parse(TABLES);
    let table = parsed.render_document.blocks.iter().find_map(|block| {
        if let RenderBlockKind::Table(table) = &block.kind {
            Some(table)
        } else {
            None
        }
    });
    let table = match table {
        Some(table) => table,
        None => panic!("expected GFM table"),
    };
    assert_eq!(
        table.alignments,
        vec![
            TableAlignment::Left,
            TableAlignment::Center,
            TableAlignment::Right,
            TableAlignment::None,
        ]
    );
    assert!(table.validate().is_ok());
    assert!(
        parsed
            .marker_map
            .all()
            .iter()
            .any(|marker| marker.kind == MarkerKind::TableDelimiterRow)
    );
}

#[test]
fn raw_html_front_matter_and_mermaid_preserve_exact_snapshot_slices() {
    for source in [RAW_HTML, FRONT_MATTER, UNSUPPORTED] {
        let (snapshot, parsed) = parse(source);
        for block in &parsed.render_document.blocks {
            if let RenderBlockKind::Raw(raw) = &block.kind {
                let span = match parsed.source_map.span_for_node(block.id) {
                    Some(span) => span,
                    None => panic!("raw block must be mapped"),
                };
                assert_eq!(raw.source, slice(&snapshot, span));
            }
        }
    }
    let (_, front_matter) = parse(FRONT_MATTER);
    assert!(matches!(
        &front_matter.render_document.blocks[0].kind,
        RenderBlockKind::Raw(raw) if raw.kind == RawBlockKind::FrontMatter
    ));

    let (snapshot, inline_html) = parse("Text <kbd>raw</kbd> end");
    let mut inlines = Vec::new();
    collect_inlines(&inline_html.render_document.blocks, &mut inlines);
    let raw_inline = inlines.into_iter().find(|inline| {
        matches!(&inline.kind, RenderInlineKind::Raw(raw) if raw.kind == umark_render_model::RawInlineKind::Html)
    });
    let raw_inline = match raw_inline {
        Some(inline) => inline,
        None => panic!("expected raw HTML inline"),
    };
    let raw_span = match inline_html.source_map.span_for_node(raw_inline.id) {
        Some(span) => span,
        None => panic!("raw inline must be mapped"),
    };
    assert_eq!(slice(&snapshot, raw_span), "<kbd>");
}

#[test]
fn outline_handles_level_jumps_duplicate_anchors_chinese_and_emoji() {
    let source = "# Same\n### child\n## Same\n#### 中文 😀\n# 😀\n# 😀\n";
    let (_, parsed) = parse(source);
    assert_eq!(parsed.outline.items.len(), 3);
    assert_eq!(parsed.outline.items[0].anchor, "same");
    assert_eq!(parsed.outline.items[0].children[1].anchor, "same-2");
    assert_eq!(parsed.outline.items[1].anchor, "section");
    assert_eq!(parsed.outline.items[2].anchor, "section-2");
    assert_eq!(
        parsed.outline.items[0].children[1].children[0].title,
        "中文 😀"
    );
}

#[test]
fn source_map_queries_return_parent_deepest_and_top_level() {
    let (_, parsed) = parse("# heading\n\nparagraph *inner* end\n");
    let paragraph = &parsed.block_tree.blocks[1];
    let emphasis = paragraph
        .inlines
        .iter()
        .find(|inline| matches!(inline.kind, crate::inline_tree::ParsedInlineKind::Emphasis));
    let emphasis = match emphasis {
        Some(inline) => inline,
        None => panic!("expected parsed emphasis"),
    };
    assert_eq!(parsed.source_map.parent_of(emphasis.id), Some(paragraph.id));
    let children = match parsed.source_map.children_of(emphasis.id) {
        Some(children) => children,
        None => panic!("mapped emphasis must have children query"),
    };
    assert!(!children.is_empty());
    let offset = Utf8Offset::new(emphasis.span.start().get() + 1);
    assert!(
        parsed
            .source_map
            .nodes_containing(offset)
            .contains(&paragraph.id)
    );
    assert_eq!(
        parsed.source_map.top_level_block_at(offset),
        Some(paragraph.id)
    );
    assert!(parsed.source_map.deepest_node_at(offset).is_some());
}

#[test]
fn invalid_mapping_is_observable_and_detached_without_guessing() {
    let document = DocumentBuffer::from_text("0123456789");
    let snapshot = match document.committed_snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => panic!("snapshot failed: {error}"),
    };
    let source = snapshot.materialize_text();
    let mut converter = Converter::new(&snapshot, &source);
    let parent = match converter.ids.allocate() {
        Ok(id) => id,
        Err(error) => panic!("ID allocation failed: {error}"),
    };
    let child = match converter.ids.allocate() {
        Ok(id) => id,
        Err(error) => panic!("ID allocation failed: {error}"),
    };
    let parent_span = match SourceSpan::try_new(Utf8Offset::new(2), Utf8Offset::new(4)) {
        Ok(span) => span,
        Err(error) => panic!("span failed: {error}"),
    };
    let child_span = match SourceSpan::try_new(Utf8Offset::new(5), Utf8Offset::new(6)) {
        Ok(span) => span,
        Err(error) => panic!("span failed: {error}"),
    };
    assert_eq!(
        converter.add_mapping(parent, parent_span, None, None),
        Ok(true)
    );
    assert_eq!(
        converter.add_mapping(child, child_span, Some(parent), Some(parent)),
        Ok(false)
    );
    assert_eq!(converter.source_map.finish().parent_of(child), None);
    assert!(
        converter
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == MarkdownDiagnosticCode::ChildOutsideParent)
    );
}

#[test]
fn invalid_source_positions_and_id_exhaustion_fail_explicitly() {
    let document = DocumentBuffer::from_text("中");
    let snapshot = match document.committed_snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => panic!("snapshot failed: {error}"),
    };
    let interior = Sourcepos::from((1, 2, 1, 2));
    assert!(matches!(
        sourcepos_to_span(&snapshot, interior),
        Err(MarkdownError::InvalidSourcePosition { .. })
    ));

    let sentinel_document = DocumentBuffer::from_text("a\r\nb");
    let sentinel_snapshot = match sentinel_document.committed_snapshot() {
        Ok(snapshot) => snapshot,
        Err(error) => panic!("snapshot failed: {error}"),
    };
    let sentinel = Sourcepos::from((1, 1, 2, 0));
    assert_eq!(
        sourcepos_to_span(&sentinel_snapshot, sentinel),
        SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(3))
            .map_err(MarkdownError::DocumentBoundary)
    );

    let mut allocator = NodeIdAllocator { next: None };
    assert_eq!(allocator.allocate(), Err(MarkdownError::NodeIdExhausted));
}

#[test]
fn parser_does_not_modify_snapshot_and_result_outlives_input_string() {
    let parsed = {
        let source = String::from("# temporary 中文 😀\n");
        let (snapshot, parsed) = parse(&source);
        assert_eq!(snapshot.materialize_text(), source);
        parsed
    };
    assert_eq!(
        parsed.render_document.metadata.title.as_deref(),
        Some("temporary 中文 😀")
    );
    fn assert_send_sync_static<T: Send + Sync + 'static>() {}
    assert_send_sync_static::<ParsedDocument>();
}

#[test]
fn one_mebibyte_snapshot_parses_without_fixture_or_time_threshold() {
    let mut source = String::with_capacity(1024 * 1024 + 16);
    source.push_str("# One MiB\n\n");
    source.extend(std::iter::repeat_n('a', 1024 * 1024));
    let (snapshot, parsed) = parse(&source);
    assert!(snapshot.len_bytes() >= 1024 * 1024);
    assert_eq!(parsed.outline.items[0].title, "One MiB");
    assert!(parsed.render_document.validate().is_ok());
}

#[test]
fn ten_mebibyte_snapshot_parses_maps_and_builds_outline() {
    let mut source = String::with_capacity(10 * 1024 * 1024 + 32);
    source.push_str("# Ten MiB 中文 😀\n\n");
    source.extend(std::iter::repeat_n('z', 10 * 1024 * 1024));
    let (snapshot, parsed) = parse(&source);
    assert!(snapshot.len_bytes() >= 10 * 1024 * 1024);
    assert_eq!(parsed.outline.items[0].title, "Ten MiB 中文 😀");
    assert!(
        parsed
            .source_map
            .top_level_block_at(Utf8Offset::new(0))
            .is_some()
    );
    let middle = Utf8Offset::new(snapshot.len_bytes() / 2);
    assert!(parsed.source_map.deepest_node_at(middle).is_some());
    assert!(parsed.render_document.validate().is_ok());
}

#[test]
fn complete_marker_fixture_and_thematic_break_are_parseable() {
    let (_, parsed) = parse(MARKERS);
    assert!(parsed.render_document.validate().is_ok());
    assert!(parsed.marker_map.len() >= 12);
    assert!(
        parsed
            .block_tree
            .iter_depth_first()
            .all(|block| block.editability != Editability::RawFallback)
    );
}
