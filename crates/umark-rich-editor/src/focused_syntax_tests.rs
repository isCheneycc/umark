use umark_document::{AnchorBias, DocumentBuffer, TextAnchor, Utf8Offset};
use umark_markdown::{MarkdownOptions, parse_snapshot};

use crate::focused_syntax::{
    FocusedSyntaxActivation, FocusedSyntaxUnitKind, focused_syntax_activation_at_head,
    focused_syntax_activation_at_source, focused_syntax_unit_at_source,
};
use crate::projection::{RichBlockKind, RichProjection, RichStyleKind};
use crate::projection_map::{VisualSegmentKind, VisualSource};
use crate::semantic_projection::RichSemanticRegionKind;
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

fn project(source: &str) -> (DocumentBuffer, RichProjection) {
    let document = DocumentBuffer::from_text(source);
    let parsed = parse_snapshot(&document.snapshot(), &MarkdownOptions::default())
        .unwrap_or_else(|error| panic!("focused syntax test parse: {error}"));
    let projection = RichProjection::build(&document, &parsed)
        .unwrap_or_else(|error| panic!("focused syntax test projection: {error}"));
    (document, projection)
}

fn block_text(
    document: &DocumentBuffer,
    projection: &RichProjection,
    block_index: usize,
) -> String {
    let block = projection
        .block(block_index)
        .unwrap_or_else(|| panic!("focused syntax test block {block_index}"));
    let visible_end = block
        .visual_map
        .segments()
        .iter()
        .filter(|segment| segment.kind() != VisualSegmentKind::BlockSeparator)
        .map(|segment| segment.visual_utf8_range().end())
        .max()
        .unwrap_or(VisualUtf8Offset::new(0));
    block
        .visual_map
        .text_for_utf8_range(
            document,
            VisualRange::try_new(VisualUtf8Offset::new(0), visible_end)
                .unwrap_or_else(|error| panic!("focused syntax visual range: {error}")),
        )
        .unwrap_or_else(|error| panic!("focused syntax text: {error}"))
}

fn offset(source: &str, needle: &str) -> Utf8Offset {
    Utf8Offset::new(
        source
            .find(needle)
            .unwrap_or_else(|| panic!("missing focused syntax needle {needle:?}")),
    )
}

#[test]
fn heading_reveal_retains_heading_kind_and_styles() {
    let source = "## Heading **bold**\n";
    let (document, mut projection) = project(source);
    let before = projection
        .block(0)
        .unwrap_or_else(|| panic!("heading before"))
        .clone();
    let unit = focused_syntax_unit_at_source(&projection, offset(source, "Heading"))
        .unwrap_or_else(|error| panic!("heading unit: {error}"));
    assert_eq!(unit.unit_kind, FocusedSyntaxUnitKind::Heading);
    let (_restore, patch) = projection
        .activate_focused_syntax(&document, unit)
        .unwrap_or_else(|error| panic!("heading syntax patch: {error}"));
    let after = projection
        .block(0)
        .unwrap_or_else(|| panic!("heading after"));

    assert_eq!(after.kind, before.kind);
    assert!(matches!(after.kind, RichBlockKind::Heading(_)));
    assert_eq!(block_text(&document, &projection, 0), source.trim_end());
    assert!(!patch.visible_markers.is_empty());
    assert!(
        after
            .style_runs
            .iter()
            .any(|run| matches!(run.kind, RichStyleKind::Heading(_)))
    );
    assert!(
        after
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::Strong)
    );
    assert!(
        after
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::SyntaxMarker)
    );

    let theme = umark_theme::umark_light();
    let unfocused_metrics = crate::editor::metrics_for_block(&theme, before.kind).clone();
    let focused_metrics = crate::editor::metrics_for_block(&theme, after.kind).clone();
    assert_eq!(focused_metrics, unfocused_metrics);
    assert_eq!(
        (focused_metrics.size_points, focused_metrics.line_height),
        (26.0, 34.0)
    );
}

#[test]
fn inline_reveal_keeps_semantic_styles_and_exact_source_spelling() {
    let source = "**bold** *italic* ~~strike~~ `code` [link](dest)\\* &amp;\n";
    let (document, mut projection) = project(source);
    let unit = focused_syntax_unit_at_source(&projection, offset(source, "bold"))
        .unwrap_or_else(|error| panic!("paragraph unit: {error}"));
    let (_restore, patch) = projection
        .activate_focused_syntax(&document, unit)
        .unwrap_or_else(|error| panic!("inline syntax patch: {error}"));
    let block = projection
        .block(0)
        .unwrap_or_else(|| panic!("inline block"));

    assert_eq!(block_text(&document, &projection, 0), source.trim_end());
    for kind in [
        RichStyleKind::Strong,
        RichStyleKind::Emphasis,
        RichStyleKind::Strikethrough,
        RichStyleKind::InlineCode,
        RichStyleKind::Link,
    ] {
        assert!(
            block.style_runs.iter().any(|run| run.kind == kind),
            "missing retained {kind:?} style"
        );
    }
    assert!(!patch.visible_markers.is_empty());
    assert!(!patch.source_overrides.is_empty());
    assert_eq!(document.materialize_text(), source);
}

#[test]
fn list_reveal_is_limited_to_the_deepest_selected_item() {
    let source = "- first **bold**\n- second `code`\n";
    let (document, mut projection) = project(source);
    let unit = focused_syntax_unit_at_source(&projection, offset(source, "second"))
        .unwrap_or_else(|error| panic!("list item unit: {error}"));
    assert_eq!(unit.unit_kind, FocusedSyntaxUnitKind::ListItem);
    assert!(
        !unit
            .source_span
            .contains_inclusive_end(offset(source, "first"))
    );
    let (_restore, _patch) = projection
        .activate_focused_syntax(&document, unit)
        .unwrap_or_else(|error| panic!("list syntax patch: {error}"));
    let text = block_text(&document, &projection, 0);
    let block = projection.block(0).unwrap_or_else(|| panic!("list block"));

    assert!(
        text.contains("• first bold"),
        "first item must stay Rich: {text:?}"
    );
    assert!(
        text.contains("- second `code`"),
        "selected item must reveal syntax: {text:?}"
    );
    assert!(!text.contains("- first **bold**"));
    let bullet_regions = projection
        .semantic_regions(0)
        .into_iter()
        .flatten()
        .filter(|region| matches!(region.kind, RichSemanticRegionKind::BulletMarker))
        .collect::<Vec<_>>();
    assert_eq!(bullet_regions.len(), 1);
    assert_eq!(bullet_regions[0].source_span.start(), Utf8Offset::new(0));
    assert_eq!(bullet_regions[0].source_span.end(), Utf8Offset::new(1));
    assert!(
        block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::InlineCode)
    );
}

#[test]
fn task_reveal_suppresses_only_the_active_native_checkbox() {
    let source = "- [ ] first\n- [x] second\n";
    let (document, mut projection) = project(source);
    let unit = focused_syntax_unit_at_source(&projection, offset(source, "second"))
        .unwrap_or_else(|error| panic!("task item unit: {error}"));
    let (_restore, _patch) = projection
        .activate_focused_syntax(&document, unit)
        .unwrap_or_else(|error| panic!("task syntax patch: {error}"));
    let text = block_text(&document, &projection, 0);
    let task_regions = projection
        .semantic_regions(0)
        .into_iter()
        .flatten()
        .filter(|region| matches!(region.kind, RichSemanticRegionKind::TaskCheckbox(_)))
        .count();

    assert!(
        text.contains("☐ first"),
        "inactive task must stay native: {text:?}"
    );
    assert!(
        text.contains("- [x] second"),
        "active task source: {text:?}"
    );
    assert_eq!(task_regions, 1);
}

#[test]
fn quote_reveal_keeps_quote_regions_and_limits_source_to_one_paragraph() {
    let source = "> first\n>\n> second\n";
    let (document, mut projection) = project(source);
    let unit = focused_syntax_unit_at_source(&projection, offset(source, "second"))
        .unwrap_or_else(|error| panic!("quote paragraph unit: {error}"));
    assert_eq!(unit.unit_kind, FocusedSyntaxUnitKind::QuoteParagraph);
    let (_restore, _patch) = projection
        .activate_focused_syntax(&document, unit)
        .unwrap_or_else(|error| panic!("quote syntax patch: {error}"));
    let text = block_text(&document, &projection, 0);

    assert!(
        text.contains("│first"),
        "inactive quote paragraph: {text:?}"
    );
    assert!(
        text.contains("> second"),
        "active quote paragraph: {text:?}"
    );
    assert!(
        projection
            .semantic_regions(0)
            .into_iter()
            .flatten()
            .any(|region| matches!(region.kind, RichSemanticRegionKind::BlockQuote))
    );
}

#[test]
fn fenced_code_reveal_keeps_code_style_and_removes_duplicate_language_badge() {
    let source = "```rust\nlet value = 1;\n```\n";
    let (document, mut projection) = project(source);
    let unit = focused_syntax_unit_at_source(&projection, offset(source, "value"))
        .unwrap_or_else(|error| panic!("fenced code unit: {error}"));
    assert_eq!(unit.unit_kind, FocusedSyntaxUnitKind::FencedCode);
    let (_restore, _patch) = projection
        .activate_focused_syntax(&document, unit)
        .unwrap_or_else(|error| panic!("fenced syntax patch: {error}"));
    let block = projection
        .block(0)
        .unwrap_or_else(|| panic!("fenced code block"));

    assert_eq!(block_text(&document, &projection, 0), source.trim_end());
    assert!(
        block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::CodeBlock)
    );
    assert!(
        projection
            .semantic_regions(0)
            .into_iter()
            .flatten()
            .any(|region| matches!(
                &region.kind,
                RichSemanticRegionKind::FencedCode(code)
                    if code.language.is_none() && code.syntax_fences_visible
            ))
    );
}

#[test]
fn thematic_break_reveal_replaces_the_divider_with_exact_source() {
    let source = "before\n\n---\n\nafter\n";
    let (document, mut projection) = project(source);
    let unit = focused_syntax_unit_at_source(&projection, offset(source, "---"))
        .unwrap_or_else(|error| panic!("thematic unit: {error}"));
    assert_eq!(unit.unit_kind, FocusedSyntaxUnitKind::ThematicBreak);
    assert_eq!(
        document
            .slice_to_string(unit.source_span)
            .unwrap_or_else(|error| panic!("thematic marker slice: {error}")),
        "---"
    );
    assert_eq!(
        block_text(&document, &projection, unit.owner_block_index),
        "────────"
    );
    let (_restore, patch) = projection
        .activate_focused_syntax(&document, unit)
        .unwrap_or_else(|error| panic!("thematic syntax patch: {error}"));
    assert_eq!(
        block_text(&document, &projection, unit.owner_block_index),
        "---"
    );
    assert!(!patch.source_overrides.is_empty());
    assert!(
        projection
            .semantic_regions(unit.owner_block_index)
            .into_iter()
            .flatten()
            .all(|region| !matches!(region.kind, RichSemanticRegionKind::ThematicBreak)),
        "focused thematic break must drop the divider region so source text can paint"
    );
}

#[test]
fn fifty_activate_restore_cycles_do_not_drift_projection_or_document() {
    let source = "## Heading\n\nParagraph **bold**.\n";
    let (document, mut projection) = project(source);
    let original = projection.clone();
    for index in 0..50 {
        let target = if index % 2 == 0 {
            "Heading"
        } else {
            "Paragraph"
        };
        let unit = focused_syntax_unit_at_source(&projection, offset(source, target))
            .unwrap_or_else(|error| panic!("cycle unit {index}: {error}"));
        let (restore, _patch) = projection
            .activate_focused_syntax(&document, unit)
            .unwrap_or_else(|error| panic!("cycle activation {index}: {error}"));
        projection
            .restore_focused_syntax(unit.owner_block_index, restore)
            .unwrap_or_else(|error| panic!("cycle restore {index}: {error}"));
        assert_eq!(projection, original, "projection drift after cycle {index}");
    }
    assert_eq!(document.materialize_text(), source);
    assert_eq!(document.undo_history().undo_len(), 0);
}

#[test]
fn focused_unit_resolution_is_revision_local_and_uses_no_render_identity() {
    let source = "Paragraph\n";
    let (_document, projection) = project(source);
    let unit = focused_syntax_unit_at_source(&projection, offset(source, "Paragraph"))
        .unwrap_or_else(|error| panic!("paragraph unit: {error}"));
    assert_eq!(unit.owner_block_index, 0);
    assert_eq!(unit.unit_kind, FocusedSyntaxUnitKind::Paragraph);
    assert_eq!(
        unit.source_span,
        projection
            .block(0)
            .unwrap_or_else(|| panic!("paragraph block"))
            .source_span
    );
    assert_eq!(
        TextAnchor::before(unit.source_span.start()).offset,
        unit.source_span.start()
    );
}

#[test]
fn activation_distinguishes_editable_units_from_explicit_split_structures() {
    let paragraph = "Paragraph\n";
    let (_document, projection) = project(paragraph);
    assert!(matches!(
        focused_syntax_activation_at_source(&projection, offset(paragraph, "Paragraph")),
        FocusedSyntaxActivation::Activate(unit)
            if unit.unit_kind == FocusedSyntaxUnitKind::Paragraph
    ));

    let thematic = "---\n";
    let (_document, projection) = project(thematic);
    assert!(matches!(
        focused_syntax_activation_at_source(&projection, offset(thematic, "---")),
        FocusedSyntaxActivation::Activate(unit)
            if unit.unit_kind == FocusedSyntaxUnitKind::ThematicBreak
    ));

    for source in [
        "| A |\n|---|\n| B |\n",
        "<div>raw</div>\n",
        "---\ntitle: x\n---\n",
    ] {
        let (_document, projection) = project(source);
        let expected = projection
            .block(0)
            .unwrap_or_else(|| panic!("unsupported activation block for {source:?}"))
            .source_span;
        assert_eq!(
            focused_syntax_activation_at_source(&projection, expected.start()),
            FocusedSyntaxActivation::RequiresSplit {
                source_span: expected
            }
        );
    }
}

#[test]
fn activation_treats_list_semantic_gaps_as_no_editable_unit() {
    let source = "- first\n  continuation\n\n- second\n";
    let (_document, projection) = project(source);
    let block = projection
        .block(0)
        .unwrap_or_else(|| panic!("list activation block"));
    let regions = projection
        .semantic_regions(0)
        .unwrap_or_else(|| panic!("list activation regions"));
    let gap = (block.source_span.start().get()..=block.source_span.end().get())
        .map(Utf8Offset::new)
        .find(|candidate| {
            !regions.iter().any(|region| {
                matches!(region.kind, RichSemanticRegionKind::ListItem { .. })
                    && region.source_span.contains_inclusive_end(*candidate)
            })
        })
        .unwrap_or_else(|| panic!("parser-backed list semantic gap"));
    assert_eq!(
        focused_syntax_activation_at_source(&projection, gap),
        FocusedSyntaxActivation::NoEditableUnit
    );
}

#[test]
fn adjacent_block_gaps_never_activate_the_following_syntax_unit() {
    for line_ending in ["\n", "\r\n"] {
        for (first, second, expected_kind) in [
            ("paragraph", "# heading", FocusedSyntaxUnitKind::Heading),
            ("# heading", "paragraph", FocusedSyntaxUnitKind::Paragraph),
            ("> quote", "paragraph", FocusedSyntaxUnitKind::Paragraph),
            (
                "paragraph",
                "```rust\ncode\n```",
                FocusedSyntaxUnitKind::FencedCode,
            ),
        ] {
            let first = first.replace('\n', line_ending);
            let second = second.replace('\n', line_ending);
            let source = format!("{first}{line_ending}{line_ending}{second}{line_ending}");
            let (_document, projection) = project(&source);
            assert!(projection.blocks().len() >= 2, "fixture: {source:?}");
            let first_span = projection.blocks()[0].source_span;
            let second_span = projection.blocks()[1].source_span;

            for raw in first_span.end().get()..second_span.start().get() {
                assert_eq!(
                    focused_syntax_activation_at_source(&projection, Utf8Offset::new(raw)),
                    FocusedSyntaxActivation::NoEditableUnit,
                    "gap offset {raw} must not activate the second block in {source:?}"
                );
            }
            assert!(matches!(
                focused_syntax_activation_at_source(&projection, second_span.start()),
                FocusedSyntaxActivation::Activate(unit) if unit.unit_kind == expected_kind
            ));
        }
    }
}

#[test]
fn virtual_block_separator_anchor_does_not_activate_the_next_block() {
    let source = "paragraph\n\n# heading\n";
    let (_document, projection) = project(source);
    let separator = projection.blocks()[0]
        .visual_map
        .segments()
        .last()
        .unwrap_or_else(|| panic!("first block must end with a virtual separator"));
    assert_eq!(separator.kind(), VisualSegmentKind::BlockSeparator);
    let VisualSource::Anchor(anchor) = separator.source() else {
        panic!("block separator must be source anchored");
    };
    assert_ne!(
        projection.block_for_focused_source(anchor.offset),
        Some(1),
        "virtual separator must never inherit the following block"
    );
    assert_eq!(
        focused_syntax_activation_at_source(&projection, anchor.offset),
        FocusedSyntaxActivation::NoEditableUnit
    );
}

#[test]
fn semantic_unit_end_prefers_the_previous_unit_until_the_next_unit_starts() {
    for source in [
        "- first\n- second\n",
        "- first\r\n- second\r\n",
        "> first\n>\n> second\n",
        "> first\r\n>\r\n> second\r\n",
    ] {
        let (_document, projection) = project(source);
        let accepted = projection
            .semantic_regions(0)
            .unwrap_or_default()
            .iter()
            .filter(|region| {
                matches!(
                    region.kind,
                    RichSemanticRegionKind::ListItem { .. }
                        | RichSemanticRegionKind::QuoteParagraph
                )
            })
            .collect::<Vec<_>>();
        assert!(accepted.len() >= 2, "fixture: {source:?}");
        let first = accepted[0];
        let second = accepted[1];
        assert!(first.source_span.end() <= second.source_span.start());

        let unit = focused_syntax_unit_at_source(&projection, first.source_span.end())
            .unwrap_or_else(|error| panic!("previous unit endpoint must stay previous: {error}"));
        assert_eq!(unit.source_span, first.source_span);
        for raw in first.source_span.end().get().saturating_add(1)..second.source_span.start().get()
        {
            assert_eq!(
                focused_syntax_activation_at_source(&projection, Utf8Offset::new(raw)),
                FocusedSyntaxActivation::NoEditableUnit,
                "semantic gap offset {raw} must stay inactive in {source:?}"
            );
        }
        let next = focused_syntax_unit_at_source(&projection, second.source_span.start())
            .unwrap_or_else(|error| panic!("next unit start must activate next: {error}"));
        assert_eq!(next.source_span, second.source_span);
    }
}

#[test]
fn selection_head_affinity_cannot_activate_the_next_block_from_the_previous_line() {
    for line_ending in ["\n", "\r\n"] {
        let source = format!("paragraph{line_ending}{line_ending}# heading{line_ending}");
        let (_document, projection) = project(&source);
        let first = projection.blocks()[0].source_span;
        let second = projection.blocks()[1].source_span;

        assert!(!matches!(
            focused_syntax_activation_at_head(&projection, TextAnchor::after(first.end())),
            FocusedSyntaxActivation::Activate(unit)
                if unit.owner_block_index == 1
        ));
        for raw in first.end().get()..second.start().get() {
            for bias in [AnchorBias::Before, AnchorBias::After] {
                assert!(!matches!(
                    focused_syntax_activation_at_head(
                        &projection,
                        TextAnchor::new(Utf8Offset::new(raw), bias),
                    ),
                    FocusedSyntaxActivation::Activate(unit)
                        if unit.owner_block_index == 1
                ));
            }
        }
        assert_eq!(
            focused_syntax_activation_at_head(&projection, TextAnchor::before(second.start())),
            FocusedSyntaxActivation::NoEditableUnit
        );
        assert!(matches!(
            focused_syntax_activation_at_head(&projection, TextAnchor::after(second.start())),
            FocusedSyntaxActivation::Activate(unit)
                if unit.owner_block_index == 1
                    && unit.unit_kind == FocusedSyntaxUnitKind::Heading
        ));

        let separator = projection.blocks()[0]
            .visual_map
            .segments()
            .last()
            .unwrap_or_else(|| panic!("first block must retain a separator"));
        let VisualSource::Anchor(separator_head) = separator.source() else {
            panic!("block separator must retain a source anchor");
        };
        assert!(!matches!(
            focused_syntax_activation_at_head(&projection, separator_head),
            FocusedSyntaxActivation::Activate(unit)
                if unit.owner_block_index == 1
        ));
    }
}

#[test]
fn selection_head_affinity_preserves_semantic_exclusive_end_ownership() {
    for line_ending in ["\n", "\r\n"] {
        let source = format!("- first{line_ending}- second{line_ending}");
        let (_document, projection) = project(&source);
        let items = projection
            .semantic_regions(0)
            .unwrap_or_default()
            .iter()
            .filter(|region| matches!(region.kind, RichSemanticRegionKind::ListItem { .. }))
            .collect::<Vec<_>>();
        assert_eq!(items.len(), 2);
        let first = items[0].source_span;
        let second = items[1].source_span;

        assert!(matches!(
            focused_syntax_activation_at_head(&projection, TextAnchor::before(first.end())),
            FocusedSyntaxActivation::Activate(unit) if unit.source_span == first
        ));
        assert!(!matches!(
            focused_syntax_activation_at_head(&projection, TextAnchor::after(first.end())),
            FocusedSyntaxActivation::Activate(unit) if unit.source_span == second
        ));
        assert!(!matches!(
            focused_syntax_activation_at_head(&projection, TextAnchor::new(
                second.start(),
                AnchorBias::Before,
            )),
            FocusedSyntaxActivation::Activate(unit) if unit.source_span == second
        ));
        assert!(matches!(
            focused_syntax_activation_at_head(&projection, TextAnchor::after(second.start())),
            FocusedSyntaxActivation::Activate(unit) if unit.source_span == second
        ));
    }
}
