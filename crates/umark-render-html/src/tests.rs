use std::collections::HashSet;

use umark_render_model::{
    BlockQuoteBlock, CodeBlock, HeadingBlock, HeadingLevel, ImageInline, LinkInline, ListBlock,
    ListItem, ListKind, ParagraphBlock, RawBlock, RawBlockKind, RawDisplayHint, RawInline,
    RawInlineKind, RenderBlock, RenderBlockKind, RenderDocument, RenderDocumentMetadata,
    RenderInline, RenderInlineKind, RenderNodeId, TableAlignment, TableBlock, TableCell, TableRow,
    TaskState,
};

use crate::escaping::{escape_html_attribute, escape_html_text};
use crate::links::{QuickLookLinkKind, classify_link, encode_url_attribute};
use crate::quicklook::{
    MAX_QUICKLOOK_HTML_BYTES, QuickLookDiagnosticCode, QuickLookHtmlDocument, QuickLookRenderError,
    QuickLookRenderOptions,
};
use crate::render_quicklook;

fn node_id(value: u64) -> RenderNodeId {
    match RenderNodeId::try_new(value) {
        Ok(id) => id,
        Err(error) => panic!("test node id must be valid: {error}"),
    }
}

fn text(id: u64, value: impl Into<String>) -> RenderInline {
    RenderInline {
        id: node_id(id),
        kind: RenderInlineKind::Text(value.into()),
    }
}

fn paragraph(block_id: u64, inline_id: u64, value: impl Into<String>) -> RenderBlock {
    RenderBlock {
        id: node_id(block_id),
        kind: RenderBlockKind::Paragraph(ParagraphBlock {
            inlines: vec![text(inline_id, value)],
        }),
    }
}

fn document(blocks: Vec<RenderBlock>) -> RenderDocument {
    RenderDocument::new(RenderDocumentMetadata::default(), blocks)
}

fn render(document: &RenderDocument) -> QuickLookHtmlDocument {
    let light = umark_theme::umark_light::theme();
    match render_quicklook(
        document,
        &light.quicklook,
        &QuickLookRenderOptions::default(),
    ) {
        Ok(rendered) => rendered,
        Err(error) => panic!("test render must succeed: {error}"),
    }
}

#[test]
fn empty_document_is_complete_html5_with_strict_csp() {
    let rendered = render(&RenderDocument::default());
    assert!(rendered.html.starts_with("<!doctype html><html"));
    assert!(rendered.html.ends_with("</main></body></html>"));
    assert!(rendered.html.contains("default-src &#39;none&#39;"));
    assert!(rendered.html.contains("script-src &#39;none&#39;"));
    assert!(rendered.html.contains("connect-src &#39;none&#39;"));
    assert!(rendered.html.contains("img-src cid:"));
    assert!(rendered.html.contains("base-uri &#39;none&#39;"));
    assert!(!rendered.html.contains("<script"));
    assert!(!rendered.html.contains("<base"));
    assert!(!rendered.truncated);
    assert!(rendered.attachments.is_empty());
}

#[test]
fn text_escaping_preserves_cjk_emoji_and_makes_nul_visible() {
    let rendered = render(&document(vec![paragraph(1, 2, "中文 👩🏽‍💻 & < > \" ' \0")]));
    assert!(rendered.html.contains("中文 👩🏽‍💻"));
    assert!(rendered.html.contains("&amp; &lt; &gt; &quot; &#39; ␀"));
    assert!(!rendered.html.as_bytes().contains(&0));
    assert_eq!(escape_html_text("&<>\"'\0"), "&amp;&lt;&gt;&quot;&#39;␀");
    assert_eq!(escape_html_attribute("\"'"), "&quot;&#39;");
}

#[test]
fn all_heading_levels_render_unique_escaped_anchors_without_markers() {
    let levels = [
        HeadingLevel::H1,
        HeadingLevel::H2,
        HeadingLevel::H3,
        HeadingLevel::H4,
        HeadingLevel::H5,
        HeadingLevel::H6,
    ];
    let blocks = levels
        .into_iter()
        .enumerate()
        .map(|(index, level)| RenderBlock {
            id: node_id(index as u64 * 2 + 1),
            kind: RenderBlockKind::Heading(HeadingBlock {
                level,
                anchor: format!("heading-{}-\"<&", index + 1),
                inlines: vec![text(index as u64 * 2 + 2, format!("标题 {}", index + 1))],
            }),
        })
        .collect();
    let rendered = render(&document(blocks));
    for level in 1..=6 {
        assert!(rendered.html.contains(&format!("<h{level} id=\"")));
        assert!(rendered.html.contains(&format!("</h{level}>")));
    }
    assert!(rendered.html.contains("&quot;&lt;&amp;"));
    assert!(!rendered.html.contains("# 标题"));
}

#[test]
fn nested_inline_semantics_are_structural_and_raw_inline_is_inert() {
    let inline = RenderInline {
        id: node_id(2),
        kind: RenderInlineKind::Emphasis(vec![RenderInline {
            id: node_id(3),
            kind: RenderInlineKind::Strong(vec![RenderInline {
                id: node_id(4),
                kind: RenderInlineKind::Strikethrough(vec![RenderInline {
                    id: node_id(5),
                    kind: RenderInlineKind::InlineCode("<&\0".to_owned()),
                }]),
            }]),
        }]),
    };
    let raw = RenderInline {
        id: node_id(6),
        kind: RenderInlineKind::Raw(RawInline {
            kind: RawInlineKind::Html,
            source: "<img src=x onerror=alert(1)>".to_owned(),
        }),
    };
    let rendered = render(&document(vec![RenderBlock {
        id: node_id(1),
        kind: RenderBlockKind::Paragraph(ParagraphBlock {
            inlines: vec![inline, raw],
        }),
    }]));
    assert!(
        rendered
            .html
            .contains("<em><strong><del><code>&lt;&amp;␀</code></del></strong></em>")
    );
    assert!(rendered.html.contains("&lt;img src=x onerror=alert(1)&gt;"));
    assert!(!rendered.html.contains("<img src=x"));
}

#[test]
fn links_allow_only_external_and_local_anchor_navigation() {
    let destinations = [
        ("https://example.com/a b", false),
        ("https://example.com/path?q=one&x=two", true),
        ("mailto:test@example.com", true),
        ("#本地", true),
        ("guide.md", false),
        ("javascript:alert(1)", false),
        ("data:text/html,<script>", false),
        ("file:///etc/passwd", false),
        ("custom:value", false),
    ];
    let mut next = 2u64;
    let mut inlines = Vec::new();
    for (destination, _) in destinations {
        let link_id = next;
        let text_id = next + 1;
        next += 2;
        inlines.push(RenderInline {
            id: node_id(link_id),
            kind: RenderInlineKind::Link(LinkInline {
                destination: destination.to_owned(),
                title: String::new(),
                children: vec![text(text_id, format!("link-{link_id}"))],
                autolink: false,
            }),
        });
    }
    let rendered = render(&document(vec![RenderBlock {
        id: node_id(1),
        kind: RenderBlockKind::Paragraph(ParagraphBlock { inlines }),
    }]));
    assert!(
        rendered.html.contains(
            "href=\"https://example.com/path?q=one&amp;x=two\" rel=\"noopener noreferrer\""
        )
    );
    assert!(rendered.html.contains("href=\"mailto:test@example.com\""));
    assert!(rendered.html.contains("href=\"#%E6%9C%AC%E5%9C%B0\""));
    assert!(!rendered.html.contains("href=\"javascript:"));
    assert!(!rendered.html.contains("href=\"data:"));
    assert!(!rendered.html.contains("href=\"file:"));
    assert!(rendered.html.contains("aria-label=\"Relative link\""));
    assert!(rendered.html.contains("aria-label=\"Unsupported link\""));
    assert!(
        rendered
            .diagnostics
            .iter()
            .any(|item| item.code == QuickLookDiagnosticCode::UnsafeLink)
    );
}

#[test]
fn link_classifier_and_url_encoder_are_context_specific() {
    assert_eq!(
        classify_link("HTTPS://example.com"),
        QuickLookLinkKind::External
    );
    assert_eq!(classify_link("#anchor"), QuickLookLinkKind::LocalAnchor);
    assert_eq!(
        classify_link("notes/file.md"),
        QuickLookLinkKind::RelativeInert
    );
    assert_eq!(
        classify_link("javascript:alert(1)"),
        QuickLookLinkKind::Unsupported
    );
    assert_eq!(
        encode_url_attribute("#中文 \""),
        "#%E4%B8%AD%E6%96%87%20%22"
    );
}

#[test]
fn local_images_receive_unique_generated_cids_and_media_hints() {
    let images = [
        (2, 3, "./assets/文 件.PNG", "中文 Emoji 🖼"),
        (4, 5, "images/photo.jpeg", "photo"),
        (6, 7, "images/static.webp", "webp"),
    ];
    let inlines = images
        .into_iter()
        .map(|(image_id, alt_id, destination, alt)| RenderInline {
            id: node_id(image_id),
            kind: RenderInlineKind::Image(ImageInline {
                destination: destination.to_owned(),
                title: String::new(),
                alt: vec![text(alt_id, alt)],
            }),
        })
        .collect();
    let rendered = render(&document(vec![RenderBlock {
        id: node_id(1),
        kind: RenderBlockKind::Paragraph(ParagraphBlock { inlines }),
    }]));
    assert_eq!(rendered.attachments.len(), 3);
    let requests = rendered.attachments.requests();
    assert_eq!(requests[0].content_id, "umark-image-1");
    assert_eq!(requests[1].content_id, "umark-image-2");
    assert_eq!(requests[2].content_id, "umark-image-3");
    assert_eq!(requests[0].destination, "./assets/文 件.PNG");
    assert_eq!(requests[0].alt_text, "中文 Emoji 🖼");
    assert_eq!(requests[0].media_type_hint.as_deref(), Some("image/png"));
    assert_eq!(requests[1].media_type_hint.as_deref(), Some("image/jpeg"));
    assert_eq!(requests[2].media_type_hint.as_deref(), Some("image/webp"));
    assert!(rendered.html.contains("src=\"cid:umark-image-1\""));
}

#[test]
fn unsafe_image_destinations_are_placeholders_without_manifest_entries() {
    let destinations = [
        "https://example.com/image.png",
        "/tmp/image.png",
        "../secret.png",
        "assets/../../secret.png",
        "assets/%2e%2e/secret.png",
        "assets/%2Fetc/passwd.png",
        "file:///etc/passwd",
        "umark-temp-asset://session/id",
        "data:image/png;base64,AAAA",
        "assets/image.png?query",
    ];
    let mut inlines = Vec::new();
    let mut next = 2u64;
    for destination in destinations {
        inlines.push(RenderInline {
            id: node_id(next),
            kind: RenderInlineKind::Image(ImageInline {
                destination: destination.to_owned(),
                title: String::new(),
                alt: vec![text(next + 1, "blocked")],
            }),
        });
        next += 2;
    }
    let rendered = render(&document(vec![RenderBlock {
        id: node_id(1),
        kind: RenderBlockKind::Paragraph(ParagraphBlock { inlines }),
    }]));
    assert!(rendered.attachments.is_empty());
    assert_eq!(
        rendered.html.matches("role=\"img\"").count(),
        destinations.len()
    );
    assert!(!rendered.html.contains("https://example.com/image.png"));
    assert!(
        rendered
            .diagnostics
            .iter()
            .all(|item| item.message.len() < 128)
    );
    assert!(rendered.html.contains("Remote image not loaded"));
    assert!(rendered.html.contains("Traversal image rejected"));
    assert!(rendered.html.contains("Temporary asset unavailable"));
    assert!(
        rendered
            .html
            .contains("Image rejected by Quick Look safety policy")
    );
    assert!(rendered.html.contains("umark-image-placeholder-icon"));
}

#[test]
fn list_tasks_quote_code_table_and_thematic_break_are_supported() {
    let list = RenderBlock {
        id: node_id(1),
        kind: RenderBlockKind::List(ListBlock {
            kind: ListKind::Ordered { start: 7 },
            tight: false,
            items: vec![ListItem {
                id: node_id(2),
                task: Some(TaskState::Checked),
                blocks: vec![paragraph(3, 4, "done")],
            }],
        }),
    };
    let quote = RenderBlock {
        id: node_id(5),
        kind: RenderBlockKind::BlockQuote(BlockQuoteBlock {
            blocks: vec![paragraph(6, 7, "quoted")],
        }),
    };
    let code = RenderBlock {
        id: node_id(8),
        kind: RenderBlockKind::CodeBlock(CodeBlock::new(
            " let x = \"中文\";\n\0".to_owned(),
            "rust extra".to_owned(),
            true,
            true,
        )),
    };
    let table = RenderBlock {
        id: node_id(9),
        kind: RenderBlockKind::Table(
            match TableBlock::try_new(
                vec![
                    TableAlignment::Left,
                    TableAlignment::Center,
                    TableAlignment::Right,
                ],
                TableRow {
                    id: node_id(10),
                    cells: vec![
                        TableCell {
                            id: node_id(11),
                            inlines: vec![text(12, "A")],
                        },
                        TableCell {
                            id: node_id(13),
                            inlines: vec![text(14, "B")],
                        },
                        TableCell {
                            id: node_id(15),
                            inlines: vec![text(16, "C")],
                        },
                    ],
                },
                vec![TableRow {
                    id: node_id(17),
                    cells: vec![
                        TableCell {
                            id: node_id(18),
                            inlines: vec![text(19, "1")],
                        },
                        TableCell {
                            id: node_id(20),
                            inlines: vec![text(21, "2")],
                        },
                        TableCell {
                            id: node_id(22),
                            inlines: vec![text(23, "3")],
                        },
                    ],
                }],
            ) {
                Ok(table) => table,
                Err(error) => panic!("test table must validate: {error}"),
            },
        ),
    };
    let rendered = render(&document(vec![
        list,
        quote,
        code,
        table,
        RenderBlock {
            id: node_id(24),
            kind: RenderBlockKind::ThematicBreak,
        },
    ]));
    assert!(rendered.html.contains("<ol start=\"7\">"));
    assert!(rendered.html.contains("Checked task"));
    assert!(rendered.html.contains("<blockquote>"));
    assert!(rendered.html.contains("umark-code-label\">rust"));
    assert!(rendered.html.contains(" let x = &quot;中文&quot;;\n␀"));
    assert!(rendered.html.contains("class=\"align-center\""));
    assert!(rendered.html.contains("class=\"align-right\""));
    assert!(rendered.html.contains("<hr>"));
    assert!(!rendered.html.contains("<input"));
}

#[test]
fn raw_html_is_escaped_front_matter_hidden_and_diagrams_inert() {
    let blocks = vec![
        RenderBlock {
            id: node_id(1),
            kind: RenderBlockKind::Raw(RawBlock {
                kind: RawBlockKind::Html,
                source: "</style><script>alert(1)</script>".to_owned(),
                display_hint: RawDisplayHint::EscapedSource,
            }),
        },
        RenderBlock {
            id: node_id(2),
            kind: RenderBlockKind::Raw(RawBlock {
                kind: RawBlockKind::FrontMatter,
                source: "---\nsecret: value\n---".to_owned(),
                display_hint: RawDisplayHint::HiddenMetadata,
            }),
        },
        RenderBlock {
            id: node_id(3),
            kind: RenderBlockKind::Raw(RawBlock {
                kind: RawBlockKind::Mermaid,
                source: "graph TD; A-->B".to_owned(),
                display_hint: RawDisplayHint::ReadOnlySource,
            }),
        },
    ];
    let rendered = render(&document(blocks));
    assert!(
        rendered
            .html
            .contains("&lt;/style&gt;&lt;script&gt;alert(1)&lt;/script&gt;")
    );
    assert!(!rendered.html.contains("<script>alert"));
    assert!(!rendered.html.contains("secret: value"));
    assert!(
        rendered
            .html
            .contains("Mermaid is unsupported in Quick Look")
    );
    assert!(rendered.html.contains("graph TD; A--&gt;B"));
}

#[test]
fn css_uses_semantic_light_dark_tokens_and_system_fonts() {
    let rendered = render(&RenderDocument::default());
    assert!(
        rendered
            .html
            .contains("@media (prefers-color-scheme: dark)")
    );
    assert!(rendered.html.contains("--page:#f5f5f7"));
    assert!(rendered.html.contains("--page:#24273a"));
    assert!(rendered.html.contains("max-width:860px"));
    assert!(rendered.html.contains("-apple-system"));
    assert!(rendered.html.contains("ui-monospace"));
    assert!(!rendered.html.contains("@font-face"));
    assert!(!rendered.html.contains("http://"));
    assert!(!rendered.html.contains("https://"));
}

#[test]
fn malicious_text_anchor_title_and_destinations_never_create_executable_context() {
    let malicious = "\"><img src=x onerror=alert(1)>";
    let block = RenderBlock {
        id: node_id(1),
        kind: RenderBlockKind::Heading(HeadingBlock {
            level: HeadingLevel::H1,
            anchor: malicious.to_owned(),
            inlines: vec![RenderInline {
                id: node_id(2),
                kind: RenderInlineKind::Link(LinkInline {
                    destination: "javascript:alert(1)".to_owned(),
                    title: "</style><script>alert(1)</script>".to_owned(),
                    children: vec![text(3, malicious)],
                    autolink: false,
                }),
            }],
        }),
    };
    let rendered = render(&document(vec![block]));
    assert!(!rendered.html.contains("<img src=x"));
    assert!(!rendered.html.contains("<script>alert"));
    assert!(!rendered.html.contains("href=\"javascript:"));
    assert!(!rendered.html.contains("</style><script"));
    assert!(rendered.html.contains("&quot;&gt;&lt;img"));
}

#[test]
fn attachment_limit_is_visible_and_cids_cannot_duplicate() {
    let mut options = QuickLookRenderOptions::default();
    options.limits.max_attachments = 2;
    let mut inlines = Vec::new();
    for index in 0..4u64 {
        inlines.push(RenderInline {
            id: node_id(index * 2 + 2),
            kind: RenderInlineKind::Image(ImageInline {
                destination: format!("images/{index}.png"),
                title: String::new(),
                alt: vec![text(index * 2 + 3, format!("image {index}"))],
            }),
        });
    }
    let light = umark_theme::umark_light::theme();
    let rendered = match render_quicklook(
        &document(vec![RenderBlock {
            id: node_id(1),
            kind: RenderBlockKind::Paragraph(ParagraphBlock { inlines }),
        }]),
        &light.quicklook,
        &options,
    ) {
        Ok(rendered) => rendered,
        Err(error) => panic!("attachment-limit render must succeed: {error}"),
    };
    let ids: HashSet<_> = rendered
        .attachments
        .requests()
        .iter()
        .map(|request| request.content_id.as_str())
        .collect();
    assert_eq!(rendered.attachments.len(), 2);
    assert_eq!(ids.len(), 2);
    assert!(rendered.truncated);
    assert_eq!(rendered.html.matches(TRUNCATION_TEXT).count(), 1);
}

const TRUNCATION_TEXT: &str = "Preview truncated — open in Umark to view the complete document.";

#[test]
fn ten_mib_paragraph_has_bounded_valid_utf8_output() {
    let source = "中".repeat((10 * 1024 * 1024) / 3);
    let rendered = render(&document(vec![paragraph(1, 2, source)]));
    assert!(rendered.truncated);
    assert!(rendered.html.len() <= MAX_QUICKLOOK_HTML_BYTES);
    assert!(rendered.html.ends_with("</main></body></html>"));
    assert_eq!(rendered.html.matches(TRUNCATION_TEXT).count(), 1);
    assert!(std::str::from_utf8(rendered.html.as_bytes()).is_ok());
}

#[test]
fn giant_paragraph_code_and_table_each_truncate_without_broken_markup() {
    let mut options = QuickLookRenderOptions::default();
    options.limits.max_paragraph_visible_bytes = 7;
    options.limits.max_code_visible_bytes = 9;
    options.limits.max_table_rows = 1;
    let table = match TableBlock::try_new(
        vec![TableAlignment::None],
        TableRow {
            id: node_id(6),
            cells: vec![TableCell {
                id: node_id(7),
                inlines: vec![text(8, "head")],
            }],
        },
        vec![
            TableRow {
                id: node_id(9),
                cells: vec![TableCell {
                    id: node_id(10),
                    inlines: vec![text(11, "first")],
                }],
            },
            TableRow {
                id: node_id(12),
                cells: vec![TableCell {
                    id: node_id(13),
                    inlines: vec![text(14, "second")],
                }],
            },
        ],
    ) {
        Ok(table) => table,
        Err(error) => panic!("test table must validate: {error}"),
    };
    let doc = document(vec![
        paragraph(1, 2, "中文 paragraph that is too large"),
        RenderBlock {
            id: node_id(3),
            kind: RenderBlockKind::CodeBlock(CodeBlock::new(
                "0123456789abcdef".to_owned(),
                String::new(),
                true,
                true,
            )),
        },
        RenderBlock {
            id: node_id(5),
            kind: RenderBlockKind::Table(table),
        },
    ]);
    let light = umark_theme::umark_light::theme();
    let rendered = match render_quicklook(&doc, &light.quicklook, &options) {
        Ok(rendered) => rendered,
        Err(error) => panic!("bounded render must succeed: {error}"),
    };
    assert!(rendered.truncated);
    assert!(rendered.html.contains("</p>"));
    assert!(rendered.html.contains("</code></pre></section>"));
    assert!(rendered.html.contains("</tbody></table></div>"));
    assert!(
        rendered
            .diagnostics
            .iter()
            .any(|item| item.code == QuickLookDiagnosticCode::ParagraphLimit)
    );
    assert!(
        rendered
            .diagnostics
            .iter()
            .any(|item| item.code == QuickLookDiagnosticCode::CodeLimit)
    );
    assert!(
        rendered
            .diagnostics
            .iter()
            .any(|item| item.code == QuickLookDiagnosticCode::TableRowLimit)
    );
}

#[test]
fn global_html_limit_stops_before_a_block_and_keeps_document_closed() {
    let mut options = QuickLookRenderOptions::default();
    options.limits.max_html_bytes = 16 * 1024;
    options.limits.max_paragraph_visible_bytes = 8 * 1024;
    let doc = document(vec![
        paragraph(1, 2, "a".repeat(7 * 1024)),
        paragraph(3, 4, "b".repeat(7 * 1024)),
    ]);
    let light = umark_theme::umark_light::theme();
    let rendered = match render_quicklook(&doc, &light.quicklook, &options) {
        Ok(rendered) => rendered,
        Err(error) => panic!("global-bound render must succeed: {error}"),
    };
    assert!(rendered.truncated);
    assert!(rendered.html.len() <= options.limits.max_html_bytes);
    assert!(rendered.html.ends_with("</main></body></html>"));
    assert_eq!(rendered.html.matches(TRUNCATION_TEXT).count(), 1);
    assert!(
        rendered
            .diagnostics
            .iter()
            .any(|item| item.code == QuickLookDiagnosticCode::HtmlLimit)
    );
}

#[test]
fn invalid_render_model_and_invalid_limits_fail_before_output() {
    let duplicate = document(vec![paragraph(1, 2, "one"), paragraph(1, 3, "two")]);
    let light = umark_theme::umark_light::theme();
    assert_eq!(
        render_quicklook(
            &duplicate,
            &light.quicklook,
            &QuickLookRenderOptions::default()
        ),
        Err(QuickLookRenderError::InvalidRenderDocument)
    );
    let mut options = QuickLookRenderOptions::default();
    options.limits.max_attachments = 33;
    assert_eq!(
        render_quicklook(&RenderDocument::default(), &light.quicklook, &options),
        Err(QuickLookRenderError::InvalidLimit {
            field: "max_attachments"
        })
    );
}

#[test]
fn quicklook_html_document_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<QuickLookHtmlDocument>();
}
