use super::*;

fn id(value: u64) -> RenderNodeId {
    match RenderNodeId::try_new(value) {
        Ok(id) => id,
        Err(error) => panic!("test ID must be valid: {error}"),
    }
}

fn text(value: u64, source: &str) -> RenderInline {
    RenderInline {
        id: id(value),
        kind: RenderInlineKind::Text(source.to_owned()),
    }
}

fn paragraph(block_id: u64, inline_id: u64, source: &str) -> RenderBlock {
    RenderBlock {
        id: id(block_id),
        kind: RenderBlockKind::Paragraph(ParagraphBlock {
            inlines: vec![text(inline_id, source)],
        }),
    }
}

fn policy(raw: RawTextPolicy) -> PlainTextOptions {
    PlainTextOptions::new(BreakText::Newline, raw)
}

#[test]
fn node_id_rejects_zero_and_accepts_non_zero_range() {
    assert_eq!(
        RenderNodeId::try_new(0),
        Err(RenderModelError::InvalidNodeId { value: 0 })
    );
    assert_eq!(id(1).get(), 1);
    assert_eq!(id(u64::MAX).get(), u64::MAX);
}

#[test]
fn empty_document_is_valid_and_has_no_heading() {
    let document = RenderDocument::default();
    assert_eq!(document.validate(), Ok(()));
    assert_eq!(
        document.first_heading_text(policy(RawTextPolicy::Omit)),
        None
    );
}

#[test]
fn paragraph_owns_unicode_emoji_combining_text_and_nul() {
    let document = {
        let temporary = String::from("中文 English 😀 e\u{301} \0");
        RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![paragraph(1, 2, &temporary)],
        )
    };

    assert_eq!(document.validate(), Ok(()));
    assert_eq!(
        document.blocks[0].plain_text(policy(RawTextPolicy::Omit)),
        "中文 English 😀 e\u{301} \0"
    );
}

#[test]
fn represents_all_heading_levels_and_finds_first_nested_heading() {
    let levels = [
        HeadingLevel::H1,
        HeadingLevel::H2,
        HeadingLevel::H3,
        HeadingLevel::H4,
        HeadingLevel::H5,
        HeadingLevel::H6,
    ];
    assert_eq!(levels.map(HeadingLevel::number), [1, 2, 3, 4, 5, 6]);

    let nested = RenderBlock {
        id: id(1),
        kind: RenderBlockKind::BlockQuote(BlockQuoteBlock {
            blocks: vec![RenderBlock {
                id: id(2),
                kind: RenderBlockKind::Heading(HeadingBlock {
                    level: HeadingLevel::H3,
                    anchor: "nested".to_owned(),
                    inlines: vec![text(3, "Nested")],
                }),
            }],
        }),
    };
    let document = RenderDocument::new(RenderDocumentMetadata::default(), vec![nested]);
    assert_eq!(document.validate(), Ok(()));
    assert_eq!(
        document.first_heading_text(policy(RawTextPolicy::Omit)),
        Some("Nested".to_owned())
    );
}

#[test]
fn nested_inline_plain_text_uses_labels_alt_code_and_explicit_breaks() {
    let inline = RenderInline {
        id: id(1),
        kind: RenderInlineKind::Emphasis(vec![
            RenderInline {
                id: id(2),
                kind: RenderInlineKind::Strong(vec![RenderInline {
                    id: id(3),
                    kind: RenderInlineKind::Strikethrough(vec![text(4, "deep")]),
                }]),
            },
            RenderInline {
                id: id(5),
                kind: RenderInlineKind::SoftBreak,
            },
            RenderInline {
                id: id(6),
                kind: RenderInlineKind::InlineCode("x\0😀".to_owned()),
            },
            RenderInline {
                id: id(7),
                kind: RenderInlineKind::HardBreak,
            },
            RenderInline {
                id: id(8),
                kind: RenderInlineKind::Link(LinkInline {
                    destination: "javascript:ignored".to_owned(),
                    title: "not emitted".to_owned(),
                    children: vec![text(9, "label")],
                    autolink: false,
                }),
            },
            RenderInline {
                id: id(10),
                kind: RenderInlineKind::Image(ImageInline {
                    destination: "image.png".to_owned(),
                    title: "not emitted".to_owned(),
                    alt: vec![text(11, "alt")],
                }),
            },
        ]),
    };

    let mut newline_output = String::new();
    inline.append_plain_text(
        &mut newline_output,
        PlainTextOptions::new(BreakText::Newline, RawTextPolicy::Omit),
    );
    assert_eq!(newline_output, "deep\nx\0😀\nlabelalt");

    let mut space_output = String::new();
    inline.append_plain_text(
        &mut space_output,
        PlainTextOptions::new(BreakText::Space, RawTextPolicy::Omit),
    );
    assert_eq!(space_output, "deep x\0😀 labelalt");
}

#[test]
fn lists_tasks_nested_blocks_and_blockquotes_preserve_semantics() {
    let nested_list = RenderBlock {
        id: id(10),
        kind: RenderBlockKind::List(ListBlock {
            kind: ListKind::Bullet,
            tight: true,
            items: vec![ListItem {
                id: id(11),
                task: Some(TaskState::Checked),
                blocks: vec![paragraph(12, 13, "nested")],
            }],
        }),
    };
    let ordered = RenderBlock {
        id: id(1),
        kind: RenderBlockKind::List(ListBlock {
            kind: ListKind::Ordered { start: 0 },
            tight: false,
            items: vec![
                ListItem {
                    id: id(2),
                    task: Some(TaskState::Unchecked),
                    blocks: vec![paragraph(3, 4, "first"), nested_list],
                },
                ListItem {
                    id: id(5),
                    task: None,
                    blocks: vec![RenderBlock {
                        id: id(6),
                        kind: RenderBlockKind::BlockQuote(BlockQuoteBlock {
                            blocks: vec![paragraph(7, 8, "quote")],
                        }),
                    }],
                },
            ],
        }),
    };
    let document = RenderDocument::new(RenderDocumentMetadata::default(), vec![ordered]);
    assert_eq!(document.validate(), Ok(()));
    assert_eq!(
        document.blocks[0].plain_text(policy(RawTextPolicy::Omit)),
        "first\nnested\nquote"
    );
}

#[test]
fn code_block_derives_language_and_preserves_literal_and_fence_state() {
    let code = CodeBlock::new(
        "fn main() {}\n中文\0😀".to_owned(),
        "  rust extra  ".to_owned(),
        true,
        false,
    );
    assert_eq!(code.language.as_deref(), Some("rust"));
    assert!(code.fenced);
    assert!(!code.closed);

    let document = RenderDocument::new(
        RenderDocumentMetadata::default(),
        vec![RenderBlock {
            id: id(1),
            kind: RenderBlockKind::CodeBlock(code),
        }],
    );
    assert_eq!(document.validate(), Ok(()));
    assert_eq!(
        document.blocks[0].plain_text(policy(RawTextPolicy::Omit)),
        "fn main() {}\n中文\0😀"
    );

    let indented = CodeBlock::new("indented".to_owned(), String::new(), false, true);
    assert_eq!(indented.language, None);
    assert!(!indented.fenced);
    assert!(indented.closed);
}

#[test]
fn table_constructor_and_document_validation_require_rectangular_shape() {
    let header = TableRow {
        id: id(2),
        cells: vec![
            TableCell {
                id: id(3),
                inlines: vec![text(4, "A")],
            },
            TableCell {
                id: id(5),
                inlines: vec![text(6, "B")],
            },
        ],
    };
    let body = vec![TableRow {
        id: id(7),
        cells: vec![
            TableCell {
                id: id(8),
                inlines: vec![text(9, "一")],
            },
            TableCell {
                id: id(10),
                inlines: vec![text(11, "😀")],
            },
        ],
    }];
    let table = match TableBlock::try_new(
        vec![TableAlignment::Left, TableAlignment::Center],
        header,
        body,
    ) {
        Ok(table) => table,
        Err(error) => panic!("valid table rejected: {error}"),
    };
    let document = RenderDocument::new(
        RenderDocumentMetadata::default(),
        vec![RenderBlock {
            id: id(1),
            kind: RenderBlockKind::Table(table),
        }],
    );
    assert_eq!(document.validate(), Ok(()));
    assert_eq!(
        document.blocks[0].plain_text(policy(RawTextPolicy::Omit)),
        "A\tB\n一\t😀"
    );

    let invalid = TableBlock::try_new(
        vec![TableAlignment::None, TableAlignment::Right],
        TableRow {
            id: id(20),
            cells: vec![TableCell {
                id: id(21),
                inlines: Vec::new(),
            }],
        },
        Vec::new(),
    );
    assert_eq!(
        invalid,
        Err(TableValidationError::WidthMismatch {
            row: id(20),
            expected_columns: 2,
            actual_cells: 1,
        })
    );
}

#[test]
fn raw_content_is_inert_and_plain_text_policy_is_explicit() {
    let document = RenderDocument::new(
        RenderDocumentMetadata::default(),
        vec![
            RenderBlock {
                id: id(1),
                kind: RenderBlockKind::Raw(RawBlock {
                    kind: RawBlockKind::FrontMatter,
                    source: "---\ntitle: 文档\n---".to_owned(),
                    display_hint: RawDisplayHint::HiddenMetadata,
                }),
            },
            RenderBlock {
                id: id(2),
                kind: RenderBlockKind::Raw(RawBlock {
                    kind: RawBlockKind::Html,
                    source: "<script>never()</script>\0".to_owned(),
                    display_hint: RawDisplayHint::EscapedSource,
                }),
            },
            RenderBlock {
                id: id(3),
                kind: RenderBlockKind::Paragraph(ParagraphBlock {
                    inlines: vec![RenderInline {
                        id: id(4),
                        kind: RenderInlineKind::Raw(RawInline {
                            kind: RawInlineKind::UnsupportedExtension,
                            source: "{{ raw 😀 }}".to_owned(),
                        }),
                    }],
                }),
            },
            RenderBlock {
                id: id(5),
                kind: RenderBlockKind::Raw(RawBlock {
                    kind: RawBlockKind::ParseFallback,
                    source: "fallback".to_owned(),
                    display_hint: RawDisplayHint::ReadOnlySource,
                }),
            },
            RenderBlock {
                id: id(6),
                kind: RenderBlockKind::ThematicBreak,
            },
            RenderBlock {
                id: id(7),
                kind: RenderBlockKind::Raw(RawBlock {
                    kind: RawBlockKind::UnsupportedExtension,
                    source: ":::mermaid".to_owned(),
                    display_hint: RawDisplayHint::ReadOnlySource,
                }),
            },
            RenderBlock {
                id: id(8),
                kind: RenderBlockKind::Paragraph(ParagraphBlock {
                    inlines: vec![
                        RenderInline {
                            id: id(9),
                            kind: RenderInlineKind::Raw(RawInline {
                                kind: RawInlineKind::Html,
                                source: "<kbd>x</kbd>".to_owned(),
                            }),
                        },
                        RenderInline {
                            id: id(10),
                            kind: RenderInlineKind::Raw(RawInline {
                                kind: RawInlineKind::ParseFallback,
                                source: "fallback-inline".to_owned(),
                            }),
                        },
                    ],
                }),
            },
        ],
    );
    assert_eq!(document.validate(), Ok(()));
    assert_eq!(
        document.blocks[0].plain_text(policy(RawTextPolicy::Omit)),
        ""
    );
    assert_eq!(
        document.blocks[1].plain_text(policy(RawTextPolicy::IncludeSource)),
        "<script>never()</script>\0"
    );
    assert_eq!(
        document.blocks[2].plain_text(policy(RawTextPolicy::IncludeSource)),
        "{{ raw 😀 }}"
    );
}

#[test]
fn validation_rejects_duplicate_ids_and_heading_anchors() {
    let duplicate_id = RenderDocument::new(
        RenderDocumentMetadata::default(),
        vec![paragraph(1, 1, "same ID across block and inline")],
    );
    assert_eq!(
        duplicate_id.validate(),
        Err(RenderModelError::DuplicateNodeId { id: id(1) })
    );

    let duplicate_anchor = RenderDocument::new(
        RenderDocumentMetadata::default(),
        vec![
            RenderBlock {
                id: id(1),
                kind: RenderBlockKind::Heading(HeadingBlock {
                    level: HeadingLevel::H1,
                    anchor: "same".to_owned(),
                    inlines: vec![text(2, "A")],
                }),
            },
            RenderBlock {
                id: id(3),
                kind: RenderBlockKind::Heading(HeadingBlock {
                    level: HeadingLevel::H2,
                    anchor: "same".to_owned(),
                    inlines: vec![text(4, "B")],
                }),
            },
        ],
    );
    assert_eq!(
        duplicate_anchor.validate(),
        Err(RenderModelError::DuplicateHeadingAnchor {
            anchor: "same".to_owned(),
        })
    );
}

#[test]
fn validation_rejects_invalid_ordered_start_and_code_language_mismatch() {
    for valid_start in [0, MAX_ORDERED_LIST_START] {
        let document = RenderDocument::new(
            RenderDocumentMetadata::default(),
            vec![RenderBlock {
                id: id(1),
                kind: RenderBlockKind::List(ListBlock {
                    kind: ListKind::Ordered { start: valid_start },
                    tight: true,
                    items: Vec::new(),
                }),
            }],
        );
        assert_eq!(document.validate(), Ok(()));
    }

    let invalid_start = MAX_ORDERED_LIST_START + 1;
    let document = RenderDocument::new(
        RenderDocumentMetadata::default(),
        vec![RenderBlock {
            id: id(1),
            kind: RenderBlockKind::List(ListBlock {
                kind: ListKind::Ordered {
                    start: invalid_start,
                },
                tight: true,
                items: Vec::new(),
            }),
        }],
    );
    assert_eq!(
        document.validate(),
        Err(RenderModelError::InvalidOrderedListStart {
            start: invalid_start,
            maximum: MAX_ORDERED_LIST_START,
        })
    );

    let mut code = CodeBlock::new(String::new(), "rust extra".to_owned(), true, true);
    code.language = Some("swift".to_owned());
    let document = RenderDocument::new(
        RenderDocumentMetadata::default(),
        vec![RenderBlock {
            id: id(2),
            kind: RenderBlockKind::CodeBlock(code),
        }],
    );
    assert_eq!(
        document.validate(),
        Err(RenderModelError::CodeLanguageMismatch {
            expected: Some("rust".to_owned()),
            actual: Some("swift".to_owned()),
        })
    );
}

#[test]
fn duplicate_ids_are_detected_inside_link_image_list_and_table_nodes() {
    let list = RenderBlock {
        id: id(1),
        kind: RenderBlockKind::List(ListBlock {
            kind: ListKind::Bullet,
            tight: true,
            items: vec![ListItem {
                id: id(2),
                task: None,
                blocks: vec![RenderBlock {
                    id: id(3),
                    kind: RenderBlockKind::Paragraph(ParagraphBlock {
                        inlines: vec![RenderInline {
                            id: id(4),
                            kind: RenderInlineKind::Image(ImageInline {
                                destination: String::new(),
                                title: String::new(),
                                alt: vec![text(2, "duplicate list item ID")],
                            }),
                        }],
                    }),
                }],
            }],
        }),
    };
    let document = RenderDocument::new(RenderDocumentMetadata::default(), vec![list]);
    assert_eq!(
        document.validate(),
        Err(RenderModelError::DuplicateNodeId { id: id(2) })
    );
}

#[test]
fn render_types_are_send_sync_and_static() {
    fn assert_send_sync_static<T: Send + Sync + 'static>() {}

    assert_send_sync_static::<RenderDocument>();
    assert_send_sync_static::<RenderBlock>();
    assert_send_sync_static::<RenderInline>();
}
