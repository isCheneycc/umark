use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, Selection, SourceSpan, TextAnchor, Utf8Offset,
};
use umark_markdown::{MarkdownOptions, ParsedDocument, parse_snapshot};

use crate::formatting::{
    FormattingCommand, FormattingDecision, FormattingPlan, FormattingPlanner,
    InlineProjectionPatchKind, PendingCompositionPreparation, PendingFormatInputKind,
    apply_inline_projection_patch, formatting_proof_visit_counts_for_test,
    selection_source_identity_compared_bytes_for_test,
};
use crate::pending_format::{PendingInlineFormat, PendingInlineFormatKind};
use crate::projection::{RichBlockKind, RichProjection, RichStyleKind};
use crate::projection_map::VisualSegmentKind;
use crate::visual_text_index::{VisualRange, VisualUtf8Offset};

fn parse(document: &DocumentBuffer) -> ParsedDocument {
    match parse_snapshot(&document.snapshot(), &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("test parse failed: {error}"),
    }
}

fn span(start: usize, end: usize) -> SourceSpan {
    match SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
        Ok(span) => span,
        Err(error) => panic!("test span failed: {error}"),
    }
}

fn selection(start: usize, end: usize) -> Selection {
    Selection::new(
        TextAnchor::new(Utf8Offset::new(start), AnchorBias::Before),
        TextAnchor::new(Utf8Offset::new(end), AnchorBias::After),
    )
}

fn applicable(decision: FormattingDecision) -> FormattingPlan {
    match decision {
        FormattingDecision::Applicable(plan) => plan,
        other => panic!("expected applicable formatting plan, got {other:?}"),
    }
}

fn block_text(projection: &RichProjection, document: &DocumentBuffer) -> String {
    let Some(block) = projection.block(0) else {
        panic!("expected first projected block");
    };
    let range = match VisualRange::try_new(VisualUtf8Offset::new(0), block.visual_map.len_utf8()) {
        Ok(range) => range,
        Err(error) => panic!("test visual range failed: {error}"),
    };
    match block.visual_map.text_for_utf8_range(document, range) {
        Ok(text) => text,
        Err(error) => panic!("test visual text failed: {error}"),
    }
}

fn planned_source(
    source: &str,
    selected: Selection,
    command: FormattingCommand,
) -> (String, Selection) {
    let mut document = DocumentBuffer::from_text(source);
    let parsed = parse(&document);
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selected,
        command,
    ));
    let selection_after = plan.selection_after;
    match document.apply_transaction(plan.transaction) {
        Ok(_) => (document.materialize_text(), selection_after),
        Err(error) => panic!("test formatting transaction failed: {error}"),
    }
}

#[test]
fn bold_plan_is_pure_and_patch_hides_new_markers() {
    let mut document = DocumentBuffer::from_text("hello");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection failed: {error}"),
    };
    let revision = document.revision();
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(0, 5),
        FormattingCommand::ToggleBold,
    ));
    assert_eq!(document.materialize_text(), "hello");
    assert_eq!(document.revision(), revision);
    assert_eq!(plan.transaction.edits().len(), 2);
    assert_eq!(
        plan.optimistic_patch.kind(),
        InlineProjectionPatchKind::Add(crate::PendingInlineFormatKind::Bold)
    );

    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test formatting transaction failed: {error}"),
    };
    assert_eq!(document.materialize_text(), "**hello**");
    let patched = match apply_inline_projection_patch(&projection, &document, &patch, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test formatting patch failed: {error}"),
    };
    assert_eq!(block_text(&patched, &document), "hello");
    let Some(block) = patched.block(0) else {
        panic!("expected patched block");
    };
    assert!(
        block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::Strong)
    );
}

#[test]
fn formatting_patch_preserves_unaffected_semantic_regions() {
    let mut document = DocumentBuffer::from_text("hello\r\n\r\n- [x] task");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("semantic formatting projection failed: {error}"),
    };
    let list_regions = projection.semantic_regions(1).unwrap_or_default().to_vec();
    assert!(!list_regions.is_empty());
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(0, 5),
        FormattingCommand::ToggleBold,
    ));
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("semantic formatting transaction failed: {error}"),
    };
    let patched = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("semantic formatting patch failed: {error}"),
    };

    assert!(patched.semantic_regions(0).unwrap_or_default().is_empty());
    let migrated = patched.semantic_regions(1).unwrap_or_default();
    assert_eq!(migrated.len(), list_regions.len());
    for (before_region, after_region) in list_regions.iter().zip(migrated) {
        assert_eq!(after_region.node_id, before_region.node_id);
        assert_eq!(after_region.kind, before_region.kind);
        assert_eq!(after_region.depth, before_region.depth);
        assert_eq!(after_region.visual_range, before_region.visual_range);
        assert_eq!(
            after_region.source_span.start().get(),
            before_region.source_span.start().get() + 4
        );
        assert_eq!(
            after_region.source_span.end().get(),
            before_region.source_span.end().get() + 4
        );
    }
}

#[test]
fn exact_underscore_strong_removal_preserves_label_bytes() {
    let mut document = DocumentBuffer::from_text("__bold__");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(2, 6),
        FormattingCommand::ToggleBold,
    ));
    assert_eq!(plan.transaction.edits()[0].range(), span(0, 2));
    assert_eq!(plan.transaction.edits()[1].range(), span(6, 8));
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test formatting transaction failed: {error}"),
    };
    let patched = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test formatting patch failed: {error}"),
    };
    assert_eq!(document.materialize_text(), "bold");
    assert_eq!(block_text(&patched, &document), "bold");
    let Some(block) = patched.block(0) else {
        panic!("expected patched block");
    };
    assert!(
        !block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::Strong)
    );
}

#[test]
fn wrapper_removal_coalesces_adjacent_identity_text_like_fresh_projection() {
    for (source, selected, command) in [
        ("*a*b", selection(1, 2), FormattingCommand::ToggleItalic),
        ("**a**b", selection(2, 3), FormattingCommand::ToggleBold),
        ("a *b* c", selection(3, 4), FormattingCommand::ToggleItalic),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test unwrap sibling projection failed: {error}"),
        };
        let plan = applicable(FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            command,
        ));
        let patch = plan.optimistic_patch.clone();
        let outcome = match document.apply_transaction(plan.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test unwrap sibling transaction failed: {error}"),
        };
        let optimistic = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test unwrap sibling patch failed: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh unwrap sibling projection failed: {error}"),
        };
        assert_eq!(optimistic, fresh);
    }
}

#[test]
fn nested_same_kind_removal_drops_exactly_one_visual_style() {
    let mut document = DocumentBuffer::from_text("****word****");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test nested-strong projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(4, 8),
        FormattingCommand::ToggleBold,
    ));
    let selection_after = plan.selection_after;
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test nested-strong removal failed: {error}"),
    };
    let patched = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test nested-strong patch failed: {error}"),
    };
    assert_eq!(document.materialize_text(), "**word**");
    let Some(block) = patched.block(0) else {
        panic!("expected nested-strong block");
    };
    assert_eq!(
        block
            .style_runs
            .iter()
            .filter(|run| run.kind == RichStyleKind::Strong)
            .count(),
        1
    );
    let accepted = parse(&document);
    let reconciled = match crate::reconciliation::reconcile_projection(
        &patched,
        &document,
        &accepted,
        selection_after,
        None,
    ) {
        Ok(reconciled) => reconciled,
        Err(error) => panic!("test nested-strong reconciliation failed: {error}"),
    };
    let fresh = match RichProjection::build(&document, &accepted) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh nested-strong projection failed: {error}"),
    };
    assert_eq!(reconciled.projection, fresh);
}

#[test]
fn bold_add_remove_handles_unicode_and_nul_without_normalizing() {
    for source in ["ASCII", "中文", "😀", "e\u{301}", "a\0b"] {
        let (marked, _) = planned_source(
            source,
            selection(0, source.len()),
            FormattingCommand::ToggleBold,
        );
        assert_eq!(marked, format!("**{source}**"));
        let (plain, _) = planned_source(
            &marked,
            selection(2, 2 + source.len()),
            FormattingCommand::ToggleBold,
        );
        assert_eq!(plain, source);
    }
}

#[test]
fn italic_strike_and_nested_bold_are_single_transactions() {
    let (italic, _) = planned_source("word", selection(0, 4), FormattingCommand::ToggleItalic);
    assert_eq!(italic, "*word*");
    let (plain, _) = planned_source("_word_", selection(1, 5), FormattingCommand::ToggleItalic);
    assert_eq!(plain, "word");
    let (strike, _) = planned_source(
        "word",
        selection(0, 4),
        FormattingCommand::ToggleStrikethrough,
    );
    assert_eq!(strike, "~~word~~");
    let (nested, _) = planned_source("*word*", selection(1, 5), FormattingCommand::ToggleBold);
    assert_eq!(nested, "***word***");
}

#[test]
fn reversed_selection_direction_survives_marker_insertion() {
    let reversed = Selection::new(
        TextAnchor::after(Utf8Offset::new(4)),
        TextAnchor::before(Utf8Offset::new(0)),
    );
    let (source, after) = planned_source("word", reversed, FormattingCommand::ToggleBold);
    assert_eq!(source, "**word**");
    assert!(after.is_reversed());
    assert_eq!(after.anchor.offset, Utf8Offset::new(6));
    assert_eq!(after.head.offset, Utf8Offset::new(2));
}

#[test]
fn conservative_delimiter_and_structure_boundaries_fail_closed() {
    let document = DocumentBuffer::from_text("\\word");
    let parsed = parse(&document);
    assert!(matches!(
        FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(1, 5),
            FormattingCommand::ToggleItalic,
        ),
        FormattingDecision::RequiresSplit(_)
    ));

    for (source, selected) in [
        ("a\nb", selection(0, 3)),
        ("`code`", selection(1, 5)),
        ("| a |\n| --- |", selection(2, 3)),
        ("<span>x</span>", selection(0, 6)),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let decision = FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            FormattingCommand::ToggleBold,
        );
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "source {source:?} returned {decision:?}"
        );
    }
}

#[test]
fn inline_code_chooses_dynamic_fences_and_commonmark_padding() {
    let (backticks, _) =
        planned_source("a``b", selection(0, 4), FormattingCommand::ToggleInlineCode);
    assert_eq!(backticks, "```a``b```");
    let pending = PendingInlineFormat::new(PendingInlineFormatKind::InlineCode, Utf8Offset::new(0));
    let (edge_ticks, _) = planned_source(
        "",
        selection(0, 0),
        FormattingCommand::ApplyPending {
            pending,
            replacement: "`x`".to_owned(),
            input_kind: PendingFormatInputKind::Ordinary,
        },
    );
    assert_eq!(edge_ticks, "`` `x` ``");
    let (spaces, _) = planned_source(
        "",
        selection(0, 0),
        FormattingCommand::ApplyPending {
            pending,
            replacement: " code ".to_owned(),
            input_kind: PendingFormatInputKind::Ordinary,
        },
    );
    assert_eq!(spaces, "`  code  `");
    for (source, selected) in [
        ("\\word", selection(1, 5)),
        ("`word", selection(1, 5)),
        ("word`", selection(0, 4)),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test inline-code-boundary projection failed: {error}"),
        };
        assert!(matches!(
            FormattingPlanner::plan(
                &document.snapshot(),
                &parsed,
                selected,
                FormattingCommand::ToggleInlineCode,
            ),
            FormattingDecision::RequiresSplit(_)
        ));
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh inline-code-boundary projection failed: {error}"),
        };
        assert_eq!(projection, fresh);
    }
    let dynamic = DocumentBuffer::from_text("`` `x` ``");
    let parsed = parse(&dynamic);
    assert!(matches!(
        FormattingPlanner::plan(
            &dynamic.snapshot(),
            &parsed,
            selection(3, 6),
            FormattingCommand::ToggleInlineCode,
        ),
        FormattingDecision::RequiresSplit(_)
    ));
}

#[test]
fn inline_code_add_patch_matches_fresh_padding_geometry() {
    for (source, selected, expected) in [
        ("word", selection(0, 4), "`word`"),
        ("a code z", selection(1, 7), "a`  code  `z"),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test inline-code add projection failed: {error}"),
        };
        let plan = applicable(FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            FormattingCommand::ToggleInlineCode,
        ));
        let patch = plan.optimistic_patch.clone();
        let outcome = match document.apply_transaction(plan.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test inline-code add failed: {error}"),
        };
        let optimistic = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test inline-code add patch failed: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh inline-code add projection failed: {error}"),
        };
        assert_eq!(document.materialize_text(), expected);
        assert_eq!(optimistic, fresh, "source {source:?}");
        assert_eq!(block_text(&optimistic, &document), source);
        let Some(block) = optimistic.block(0) else {
            panic!("expected inline-code block");
        };
        assert!(
            block
                .visual_map
                .segments()
                .iter()
                .any(|segment| { segment.kind() == VisualSegmentKind::EditableIdentity })
        );
        assert!(
            !block
                .visual_map
                .segments()
                .iter()
                .any(|segment| { segment.kind() == VisualSegmentKind::AtomicSemantic })
        );
    }
}

#[test]
fn active_inline_code_rejects_interior_edits_that_can_change_padding_semantics() {
    let mut document = DocumentBuffer::new();
    let parsed = parse(&document);
    let pending = PendingInlineFormat::new(PendingInlineFormatKind::InlineCode, Utf8Offset::new(0));
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(0, 0),
        FormattingCommand::ApplyPending {
            pending,
            replacement: "  ".to_owned(),
            input_kind: PendingFormatInputKind::Ordinary,
        },
    ));
    let Some(active) = plan.pending_after else {
        panic!("all-space inline code did not activate");
    };
    match document.apply_transaction(plan.transaction) {
        Ok(_) => {}
        Err(error) => panic!("test all-space inline-code activation failed: {error}"),
    }
    assert_eq!(document.materialize_text(), "`  `");
    assert!(matches!(
        FormattingPlanner::plan_active_pending_replacement(
            active,
            span(2, 2),
            span(2, 2),
            selection(2, 2),
            document.revision(),
            "a",
            PendingFormatInputKind::Ordinary,
        ),
        FormattingDecision::RequiresSplit(_)
    ));
    assert_eq!(document.materialize_text(), "`  `");
}

#[test]
fn padded_pending_inline_code_first_and_extension_match_fresh_projection() {
    for input_kind in [
        PendingFormatInputKind::Ordinary,
        PendingFormatInputKind::Paste,
        PendingFormatInputKind::CompositionCommit,
    ] {
        let mut document = DocumentBuffer::from_text("a");
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test pending-inline-code projection failed: {error}"),
        };
        let pending =
            PendingInlineFormat::new(PendingInlineFormatKind::InlineCode, Utf8Offset::new(1));
        let plan = applicable(FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(1, 1),
            FormattingCommand::ApplyPending {
                pending,
                replacement: "`x`".to_owned(),
                input_kind,
            },
        ));
        let Some(active) = plan.pending_after else {
            panic!("pending inline code did not activate");
        };
        let caret = plan.selection_after.head.offset.get();
        let patch = plan.optimistic_patch.clone();
        let outcome = match document.apply_transaction(plan.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test pending-inline-code activation failed: {error}"),
        };
        let optimistic = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test pending-inline-code activation patch failed: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh pending-inline-code projection failed: {error}"),
        };
        assert_eq!(optimistic, fresh, "first input {input_kind:?}");
        assert_eq!(document.materialize_text(), "a`` `x` ``");
        assert_eq!(block_text(&optimistic, &document), "a`x`");
        let visual_caret = match optimistic
            .source_anchor_to_visual_utf8(&document, TextAnchor::after(Utf8Offset::new(caret)))
        {
            Ok(offset) => offset,
            Err(error) => panic!("test padded inline-code caret mapping failed: {error}"),
        };
        let source_caret = match optimistic.visual_utf8_to_source_anchor(
            &document,
            visual_caret,
            AnchorBias::Before,
        ) {
            Ok(anchor) => anchor,
            Err(error) => panic!("test padded inline-code caret roundtrip failed: {error}"),
        };
        assert_eq!(source_caret.offset, Utf8Offset::new(caret));

        let extension = applicable(FormattingPlanner::plan_active_pending_replacement(
            active,
            span(caret, caret),
            span(caret, caret),
            selection(caret, caret),
            document.revision(),
            "y",
            input_kind,
        ));
        let extension_patch = extension.optimistic_patch.clone();
        let outcome = match document.apply_transaction(extension.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test pending-inline-code extension failed: {error}"),
        };
        let optimistic = match extension_patch.apply(&optimistic, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test pending-inline-code extension patch failed: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh pending-inline-code extension failed: {error}"),
        };
        assert_eq!(optimistic, fresh, "extension input {input_kind:?}");
        assert_eq!(document.materialize_text(), "a`` `x`y ``");
        assert_eq!(block_text(&optimistic, &document), "a`x`y");
    }
}

#[test]
fn padded_pending_inline_code_composition_commit_and_extension_match_fresh() {
    let mut document = DocumentBuffer::from_text("a");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test inline-code composition projection failed: {error}"),
    };
    let pending = PendingInlineFormat::new(PendingInlineFormatKind::InlineCode, Utf8Offset::new(1));
    let template = match FormattingPlanner::begin_pending_composition(
        &document.snapshot(),
        &parsed,
        selection(1, 1),
        pending,
    ) {
        PendingCompositionPreparation::Prepared(template) => template,
        other => panic!("expected inline-code composition template, got {other:?}"),
    };
    let begin = umark_document::TransientEdit::new(
        umark_document::TextEdit::new(span(1, 1), "ni"),
        selection(3, 3),
        document.revision(),
    );
    let begin_outcome = match document.begin_composition(begin, selection(1, 1)) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test inline-code composition begin failed: {error}"),
    };
    let marked_projection = match crate::reconciliation::apply_optimistic_edit(
        &projection,
        &document,
        span(1, 1),
        &begin_outcome,
    ) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test inline-code marked projection failed: {error}"),
    };
    let plan =
        applicable(template.finalize(span(1, 3), selection(3, 3), document.revision(), "`x`"));
    let Some(active) = plan.pending_after else {
        panic!("inline-code composition did not activate pending state");
    };
    let caret = plan.selection_after.head.offset.get();
    let patch = plan.optimistic_patch.clone();
    let [planned] = plan.transaction.edits() else {
        panic!("inline-code composition must contain one edit");
    };
    let commit = umark_document::TransientEdit::new(
        planned.clone(),
        plan.selection_after,
        document.revision(),
    );
    let outcome = match document.commit_composition(commit) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test inline-code composition commit failed: {error}"),
    };
    let optimistic = match patch.apply(&marked_projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test inline-code composition patch failed: {error}"),
    };
    let fresh = match RichProjection::build(&document, &parse(&document)) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh inline-code composition projection failed: {error}"),
    };
    assert_eq!(optimistic, fresh);
    assert_eq!(document.materialize_text(), "a`` `x` ``");

    let extension = applicable(FormattingPlanner::plan_active_pending_replacement(
        active,
        span(caret, caret),
        span(caret, caret),
        selection(caret, caret),
        document.revision(),
        "y",
        PendingFormatInputKind::CompositionCommit,
    ));
    let extension_patch = extension.optimistic_patch.clone();
    let outcome = match document.apply_transaction(extension.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test inline-code composition extension failed: {error}"),
    };
    let optimistic = match extension_patch.apply(&optimistic, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test inline-code composition extension patch failed: {error}"),
    };
    let fresh = match RichProjection::build(&document, &parse(&document)) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh inline-code composition extension failed: {error}"),
    };
    assert_eq!(optimistic, fresh);
}

#[test]
fn inline_code_remove_preserves_padded_source_and_patches_editable_identity() {
    let mut document = DocumentBuffer::from_text("a ` foo ` b");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(4, 7),
        FormattingCommand::ToggleInlineCode,
    ));
    let selection_after = plan.selection_after;
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test inline-code removal failed: {error}"),
    };
    let patched = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test inline-code removal patch failed: {error}"),
    };
    assert_eq!(document.materialize_text(), "a  foo  b");
    assert_eq!(block_text(&patched, &document), "a  foo  b");
    let Some(block) = patched.block(0) else {
        panic!("expected inline-code block");
    };
    assert!(
        !block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::InlineCode)
    );
    assert!(block.visual_map.segments().iter().all(|segment| {
        matches!(
            segment.kind(),
            VisualSegmentKind::EditableIdentity | VisualSegmentKind::BlockSeparator
        )
    }));
    let accepted = parse(&document);
    let fresh = match RichProjection::build(&document, &accepted) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh inline-code removal projection failed: {error}"),
    };
    let reconciled = match crate::reconciliation::reconcile_projection(
        &patched,
        &document,
        &accepted,
        selection_after,
        None,
    ) {
        Ok(reconciled) => reconciled,
        Err(error) => panic!("test inline-code removal reconciliation failed: {error}"),
    };
    assert_eq!(reconciled.projection, fresh);
    assert_eq!(reconciled.selection, selection_after);
}

#[test]
fn inline_code_remove_coalesces_adjacent_plain_text_like_fresh_projection() {
    for (source, selected) in [
        ("x``a``", selection(3, 4)),
        ("``a``x", selection(2, 3)),
        ("`ab`x", selection(1, 3)),
        ("x`a b`", selection(2, 5)),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test adjacent inline-code projection failed: {error}"),
        };
        let plan = applicable(FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            FormattingCommand::ToggleInlineCode,
        ));
        let patch = plan.optimistic_patch.clone();
        let outcome = match document.apply_transaction(plan.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test adjacent inline-code transaction failed: {error}"),
        };
        let optimistic = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test adjacent inline-code patch failed for {source:?}: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh adjacent inline-code projection failed: {error}"),
        };
        assert_eq!(optimistic, fresh, "source {source:?}");
    }
}

#[test]
fn inline_code_removal_rejects_markdown_block_triggers_at_line_start() {
    for (source, selected) in [
        ("`# heading`", selection(1, 10)),
        ("`- item`", selection(1, 7)),
        ("`---`", selection(1, 4)),
        ("`1. item`", selection(1, 8)),
        ("`    foo`", selection(1, 8)),
        ("`   `", selection(1, 4)),
        ("foo\n`===`", selection(5, 8)),
        ("a\n`|---|`", selection(3, 8)),
        ("` a `", selection(2, 3)),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let decision = FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            FormattingCommand::ToggleInlineCode,
        );
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "block-trigger source {source:?} returned {decision:?}"
        );
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn inline_code_removal_rejects_multiline_content() {
    for (source, selected) in [("`a\nb`", selection(1, 4)), ("`a\r\nb`", selection(1, 5))] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let decision = FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            FormattingCommand::ToggleInlineCode,
        );
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "multiline inline-code source {source:?} returned {decision:?}"
        );
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn inline_code_removal_rejects_gfm_autolink_literals() {
    for literal in ["https://example.com", "www.example.com", "me@example.com"] {
        let source = format!("a `{literal}`");
        let content_start = 3;
        let content_end = content_start + literal.len();
        let document = DocumentBuffer::from_text(&source);
        let parsed = parse(&document);
        assert!(matches!(
            FormattingPlanner::plan(
                &document.snapshot(),
                &parsed,
                selection(content_start, content_end),
                FormattingCommand::ToggleInlineCode,
            ),
            FormattingDecision::RequiresSplit(_)
        ));
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn wrapper_removal_rejects_fragments_that_join_into_gfm_autolinks() {
    for (source, selected, command) in [
        (
            "**foo@bar**.com",
            selection(2, 9),
            FormattingCommand::ToggleBold,
        ),
        (
            "**www**.example.com",
            selection(2, 5),
            FormattingCommand::ToggleBold,
        ),
        (
            "**https**://example.com",
            selection(2, 7),
            FormattingCommand::ToggleBold,
        ),
        (
            "[foo@bar](u).com",
            selection(1, 8),
            FormattingCommand::RemoveLink,
        ),
        (
            "[www](u).example.com",
            selection(1, 4),
            FormattingCommand::RemoveLink,
        ),
        (
            "[https](u)://example.com",
            selection(1, 6),
            FormattingCommand::RemoveLink,
        ),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let decision = FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command);
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "autolink-joining source {source:?} returned {decision:?}"
        );
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn wrapper_add_and_pending_reject_new_gfm_autolink_semantics() {
    for (source, selected, command) in [
        (
            "xwww.example.com",
            selection(1, 16),
            FormattingCommand::ToggleBold,
        ),
        (
            "xhttps://example.com",
            selection(1, 20),
            FormattingCommand::ToggleItalic,
        ),
        (
            "xwww.example.com",
            selection(1, 16),
            FormattingCommand::CreateLink {
                destination: "u".to_owned(),
            },
        ),
        (
            "xwww.example.com",
            selection(0, 1),
            FormattingCommand::ToggleBold,
        ),
        (
            "xhttps://example.com",
            selection(0, 1),
            FormattingCommand::ToggleItalic,
        ),
        (
            "xwww.example.com",
            selection(0, 1),
            FormattingCommand::CreateLink {
                destination: "u".to_owned(),
            },
        ),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        assert!(matches!(
            FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command),
            FormattingDecision::RequiresSplit(_)
        ));
        assert_eq!(document.materialize_text(), source);
    }

    for source in ["xwww.example.com", "xhttps://example.com"] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let pending = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(1));
        for input_kind in [
            PendingFormatInputKind::Ordinary,
            PendingFormatInputKind::Paste,
            PendingFormatInputKind::CompositionCommit,
        ] {
            assert!(matches!(
                FormattingPlanner::plan(
                    &document.snapshot(),
                    &parsed,
                    selection(1, 1),
                    FormattingCommand::ApplyPending {
                        pending,
                        replacement: "z".to_owned(),
                        input_kind,
                    },
                ),
                FormattingDecision::RequiresSplit(_)
            ));
        }
        assert!(matches!(
            FormattingPlanner::begin_pending_composition(
                &document.snapshot(),
                &parsed,
                selection(1, 1),
                pending,
            ),
            PendingCompositionPreparation::RequiresSplit(_)
        ));
    }

    for input_kind in [
        PendingFormatInputKind::Ordinary,
        PendingFormatInputKind::Paste,
        PendingFormatInputKind::CompositionCommit,
    ] {
        for replacement in ["www.example.com", "https://example.com", "me@example.com"] {
            let document = DocumentBuffer::new();
            let parsed = parse(&document);
            let pending =
                PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0));
            assert!(matches!(
                FormattingPlanner::plan(
                    &document.snapshot(),
                    &parsed,
                    selection(0, 0),
                    FormattingCommand::ApplyPending {
                        pending,
                        replacement: replacement.to_owned(),
                        input_kind,
                    },
                ),
                FormattingDecision::RequiresSplit(_)
            ));
        }
    }

    let mut literal = DocumentBuffer::from_text("xwww.example.com");
    let parsed = parse(&literal);
    let projection = match RichProjection::build(&literal, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test literal URL projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &literal.snapshot(),
        &parsed,
        selection(1, 16),
        FormattingCommand::ToggleInlineCode,
    ));
    let patch = plan.optimistic_patch.clone();
    let outcome = match literal.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test literal URL inline-code transaction failed: {error}"),
    };
    let optimistic = match patch.apply(&projection, &literal, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test literal URL inline-code patch failed: {error}"),
    };
    let fresh = match RichProjection::build(&literal, &parse(&literal)) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh literal URL inline-code projection failed: {error}"),
    };
    assert_eq!(optimistic, fresh);
}

#[test]
fn every_wrapper_removal_rejects_exposed_block_syntax() {
    for (source, selected, command) in [
        ("**# h**", selection(2, 5), FormattingCommand::ToggleBold),
        ("*# h*", selection(1, 4), FormattingCommand::ToggleItalic),
        (
            "~~# h~~",
            selection(2, 5),
            FormattingCommand::ToggleStrikethrough,
        ),
        ("[# h](url)", selection(1, 4), FormattingCommand::RemoveLink),
        ("**<div>**", selection(2, 7), FormattingCommand::ToggleBold),
        (
            "**[x]: /url**",
            selection(2, 11),
            FormattingCommand::ToggleBold,
        ),
        ("**```**", selection(2, 5), FormattingCommand::ToggleBold),
        ("**~~~**", selection(2, 5), FormattingCommand::ToggleBold),
        ("**___**", selection(2, 5), FormattingCommand::ToggleBold),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test wrapper projection failed: {error}"),
        };
        let decision = FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command);
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "wrapper source {source:?} returned {decision:?}"
        );
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh wrapper projection failed: {error}"),
        };
        assert_eq!(projection, fresh);
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn inline_format_adds_reject_semantic_atomic_source_without_projection_drift() {
    for (source, selected) in [("&amp;", selection(0, 5)), ("\\*", selection(0, 2))] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test atomic projection failed: {error}"),
        };
        for command in [
            FormattingCommand::ToggleBold,
            FormattingCommand::ToggleItalic,
            FormattingCommand::ToggleStrikethrough,
            FormattingCommand::ToggleInlineCode,
            FormattingCommand::CreateLink {
                destination: "url".to_owned(),
            },
        ] {
            let decision =
                FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command);
            assert!(
                matches!(decision, FormattingDecision::RequiresSplit(_)),
                "atomic source {source:?} returned {decision:?}"
            );
        }
        assert_eq!(document.materialize_text(), source);
        let accepted = parse(&document);
        let fresh = match RichProjection::build(&document, &accepted) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh atomic projection failed: {error}"),
        };
        assert_eq!(accepted, parsed);
        assert_eq!(fresh, projection);
    }
}

#[test]
fn simple_link_create_update_remove_preserves_visible_label() {
    let mut document = DocumentBuffer::from_text("label");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(0, 5),
        FormattingCommand::CreateLink {
            destination: "https://example.com".to_owned(),
        },
    ));
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test link transaction failed: {error}"),
    };
    let projection = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test link patch failed: {error}"),
    };
    assert_eq!(block_text(&projection, &document), "label");
    assert_eq!(document.materialize_text(), "[label](https://example.com)");

    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test updated-link projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(1, 6),
        FormattingCommand::UpdateLinkDestination {
            destination: "new".to_owned(),
        },
    ));
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test link update failed: {error}"),
    };
    let projection = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test link update patch failed: {error}"),
    };
    assert_eq!(document.materialize_text(), "[label](new)");
    assert_eq!(block_text(&projection, &document), "label");
    let fresh_after_update = match RichProjection::build(&document, &parse(&document)) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh updated-link projection failed: {error}"),
    };
    assert_eq!(projection, fresh_after_update);

    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test removable-link projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(1, 6),
        FormattingCommand::RemoveLink,
    ));
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test link removal failed: {error}"),
    };
    let projection = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test link removal patch failed: {error}"),
    };
    assert_eq!(document.materialize_text(), "label");
    assert_eq!(block_text(&projection, &document), "label");
    let Some(block) = projection.block(0) else {
        panic!("expected unlinked block");
    };
    assert!(
        !block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::Link)
    );
}

#[test]
fn nested_link_destination_update_preserves_outer_marker_geometry() {
    for (source, selected) in [
        ("**[?](u)**", selection(3, 4)),
        ("*[?](u)*", selection(2, 3)),
        ("~~[?](u)~~", selection(3, 4)),
        ("[**?**](u)", selection(3, 4)),
        ("[*?*](u)", selection(2, 3)),
        ("[~~?~~](u)", selection(3, 4)),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test nested-link update projection failed: {error}"),
        };
        let plan = applicable(FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            FormattingCommand::UpdateLinkDestination {
                destination: "v".to_owned(),
            },
        ));
        let patch = plan.optimistic_patch.clone();
        let outcome = match document.apply_transaction(plan.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test nested-link update transaction failed: {error}"),
        };
        let optimistic = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test nested-link update patch failed: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh nested-link update projection failed: {error}"),
        };
        assert_eq!(optimistic, fresh);
    }
}

#[test]
fn link_remove_rejects_labels_that_gain_inline_semantics_when_exposed() {
    for (source, selected) in [
        ("a [[x]](outer)\n\n[x]: /inner", selection(3, 6)),
        ("a[*?*](u)", selection(2, 5)),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test nested-link projection failed: {error}"),
        };
        let decision = FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            FormattingCommand::RemoveLink,
        );
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "link source {source:?} returned {decision:?}"
        );
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh nested-link projection failed: {error}"),
        };
        assert_eq!(projection, fresh);
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn nested_patch_preserves_existing_style_and_adds_new_style() {
    let mut document = DocumentBuffer::from_text("*word*");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(1, 5),
        FormattingCommand::ToggleBold,
    ));
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test nested transaction failed: {error}"),
    };
    let projection = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test nested patch failed: {error}"),
    };
    assert_eq!(block_text(&projection, &document), "word");
    let Some(block) = projection.block(0) else {
        panic!("expected nested patched block");
    };
    assert!(
        block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::Emphasis)
    );
    assert!(
        block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::Strong)
    );
    let fresh = match RichProjection::build(&document, &parse(&document)) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh nested projection failed: {error}"),
    };
    assert_eq!(projection, fresh);
}

#[test]
fn nested_partial_wrapper_patches_keep_fresh_postorder_style_order() {
    for command in [
        FormattingCommand::ToggleBold,
        FormattingCommand::ToggleStrikethrough,
        FormattingCommand::ToggleInlineCode,
        FormattingCommand::CreateLink {
            destination: "u".to_owned(),
        },
    ] {
        let mut document = DocumentBuffer::from_text("*aa*");
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test partial nested projection failed: {error}"),
        };
        let plan = applicable(FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(2, 3),
            command,
        ));
        let patch = plan.optimistic_patch.clone();
        let outcome = match document.apply_transaction(plan.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test partial nested transaction failed: {error}"),
        };
        let optimistic = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test partial nested patch failed: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh partial nested projection failed: {error}"),
        };
        assert_eq!(optimistic, fresh);
    }
}

#[test]
fn wrapper_add_rejects_sibling_delimiter_topologies_outside_the_ancestor_chain() {
    for (source, selected, command) in [
        (
            "*ab*~~cd~~",
            selection(1, 3),
            FormattingCommand::ToggleInlineCode,
        ),
        (
            "*ab*~~cd~~",
            selection(1, 3),
            FormattingCommand::CreateLink {
                destination: "u".to_owned(),
            },
        ),
        (
            "*ab***cd**",
            selection(1, 3),
            FormattingCommand::ToggleInlineCode,
        ),
        (
            "*ab***cd**",
            selection(1, 3),
            FormattingCommand::CreateLink {
                destination: "u".to_owned(),
            },
        ),
        (
            "**ab**~~cd~~",
            selection(2, 4),
            FormattingCommand::ToggleItalic,
        ),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let decision = FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command);
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "sibling topology {source:?} returned {decision:?}"
        );
    }
}

#[test]
fn equal_range_wrapper_adds_follow_commonmark_canonical_order() {
    for (source, selected, command) in [
        ("**aa**", selection(2, 4), FormattingCommand::ToggleItalic),
        ("__aa__", selection(2, 4), FormattingCommand::ToggleItalic),
        ("*aa*", selection(1, 3), FormattingCommand::ToggleBold),
        (
            "**aa**",
            selection(2, 4),
            FormattingCommand::ToggleStrikethrough,
        ),
        ("~~aa~~", selection(2, 4), FormattingCommand::ToggleBold),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test equal-range projection failed: {error}"),
        };
        let plan = applicable(FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selected,
            command,
        ));
        let patch = plan.optimistic_patch.clone();
        let outcome = match document.apply_transaction(plan.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test equal-range transaction failed: {error}"),
        };
        let optimistic = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test equal-range patch failed: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh equal-range projection failed: {error}"),
        };
        assert_eq!(optimistic, fresh);
    }
}

#[test]
fn wrapper_add_rejects_long_asterisk_runs_that_can_reassociate() {
    for (source, selected) in [
        ("****aa****", selection(4, 5)),
        ("****aa****", selection(4, 6)),
        ("******aa******", selection(6, 7)),
        ("******aa******", selection(6, 8)),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        assert!(matches!(
            FormattingPlanner::plan(
                &document.snapshot(),
                &parsed,
                selected,
                FormattingCommand::ToggleItalic,
            ),
            FormattingDecision::RequiresSplit(_)
        ));
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn formatting_rejects_unproved_stacked_ancestor_and_marker_bridge_changes() {
    for command in [
        FormattingCommand::ToggleInlineCode,
        FormattingCommand::CreateLink {
            destination: "u".to_owned(),
        },
    ] {
        let document = DocumentBuffer::from_text("**_**ab**_**");
        let parsed = parse(&document);
        assert!(matches!(
            FormattingPlanner::plan(&document.snapshot(), &parsed, selection(5, 7), command,),
            FormattingDecision::RequiresSplit(_)
        ));
    }

    for (source, selected, command) in [
        ("*__*ab*__*", selection(4, 6), FormattingCommand::ToggleBold),
        (
            "**~~*ab*~~**",
            selection(5, 7),
            FormattingCommand::ToggleStrikethrough,
        ),
        (
            "**__*ab*__**",
            selection(5, 7),
            FormattingCommand::ToggleBold,
        ),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        assert!(matches!(
            FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command),
            FormattingDecision::RequiresSplit(_)
        ));
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn optimistic_patch_reconciles_to_fresh_parse_and_undo_is_one_unit() {
    let mut document = DocumentBuffer::from_text("word");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(0, 4),
        FormattingCommand::ToggleBold,
    ));
    let selection_after = plan.selection_after;
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test formatting transaction failed: {error}"),
    };
    assert_eq!(document.undo_history().undo_len(), 1);
    let optimistic = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test optimistic patch failed: {error}"),
    };
    let accepted = parse(&document);
    let reconciled = match crate::reconciliation::reconcile_projection(
        &optimistic,
        &document,
        &accepted,
        selection_after,
        None,
    ) {
        Ok(reconciled) => reconciled,
        Err(error) => panic!("test reconciliation failed: {error}"),
    };
    let fresh = match RichProjection::build(&document, &accepted) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh projection failed: {error}"),
    };
    assert_eq!(reconciled.projection, fresh);
    assert_eq!(reconciled.selection, selection_after);
    assert_eq!(block_text(&reconciled.projection, &document), "word");

    assert!(matches!(document.undo(), Ok(Some(_))));
    assert_eq!(document.materialize_text(), "word");
    assert!(matches!(document.redo(), Ok(Some(_))));
    assert_eq!(document.materialize_text(), "**word**");
}

#[test]
fn literal_delimiter_adjacency_fails_closed() {
    let document = DocumentBuffer::from_text("*word");
    let parsed = parse(&document);
    assert!(matches!(
        FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(1, 5),
            FormattingCommand::ToggleBold,
        ),
        FormattingDecision::RequiresSplit(_)
    ));

    for (source, selected, command) in [
        ("a**b", selection(0, 4), FormattingCommand::ToggleBold),
        ("a*b", selection(0, 3), FormattingCommand::ToggleItalic),
        (
            "a~~b",
            selection(0, 4),
            FormattingCommand::ToggleStrikethrough,
        ),
        (
            "a*?*",
            selection(1, 4),
            FormattingCommand::ToggleStrikethrough,
        ),
        ("a~~?~~", selection(1, 6), FormattingCommand::ToggleBold),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test delimiter projection failed: {error}"),
        };
        let decision = FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command);
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "internal delimiter source {source:?} returned {decision:?}"
        );
        assert_eq!(document.materialize_text(), source);
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh delimiter projection failed: {error}"),
        };
        assert_eq!(projection, fresh);
    }
}

#[test]
fn wrapper_add_rejects_external_semantic_changes_and_sibling_markers() {
    for (source, selected, command) in [
        ("a~(", selection(2, 3), FormattingCommand::ToggleBold),
        ("(~a", selection(0, 1), FormattingCommand::ToggleBold),
        ("a*aa", selection(3, 4), FormattingCommand::ToggleItalic),
        ("a`aa", selection(3, 4), FormattingCommand::ToggleInlineCode),
        ("a~a~", selection(2, 3), FormattingCommand::ToggleBold),
        (
            "a*?*",
            selection(0, 1),
            FormattingCommand::CreateLink {
                destination: "u".to_owned(),
            },
        ),
        (
            "*?*a",
            selection(3, 4),
            FormattingCommand::CreateLink {
                destination: "u".to_owned(),
            },
        ),
        (
            "a*a*",
            selection(2, 3),
            FormattingCommand::CreateLink {
                destination: "u".to_owned(),
            },
        ),
        ("*x*y", selection(3, 4), FormattingCommand::ToggleBold),
        ("x*y*", selection(0, 1), FormattingCommand::ToggleBold),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test external-add projection failed: {error}"),
        };
        let decision = FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command);
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "external-add source {source:?} returned {decision:?}"
        );
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh external-add projection failed: {error}"),
        };
        assert_eq!(projection, fresh);
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn wrapper_remove_rejects_external_or_nonidentity_semantic_changes() {
    for (source, selected, command) in [
        (
            "**me@x.y**a",
            selection(2, 8),
            FormattingCommand::ToggleBold,
        ),
        (
            "**me@x.y**_",
            selection(2, 8),
            FormattingCommand::ToggleBold,
        ),
        ("**&amp;***", selection(2, 7), FormattingCommand::ToggleBold),
        ("[a](u)*?*", selection(1, 2), FormattingCommand::RemoveLink),
        ("**a*b**a*", selection(2, 5), FormattingCommand::ToggleBold),
        (
            "~~a*b~~a*",
            selection(2, 5),
            FormattingCommand::ToggleStrikethrough,
        ),
        ("**a~b**a~", selection(2, 5), FormattingCommand::ToggleBold),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test external-remove projection failed: {error}"),
        };
        let decision = FormattingPlanner::plan(&document.snapshot(), &parsed, selected, command);
        assert!(
            matches!(decision, FormattingDecision::RequiresSplit(_)),
            "external-remove source {source:?} returned {decision:?}"
        );
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh external-remove projection failed: {error}"),
        };
        assert_eq!(projection, fresh);
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn sibling_inline_styles_keep_fresh_canonical_order_after_link_add() {
    let mut document = DocumentBuffer::from_text("aa*a*");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test sibling-style projection failed: {error}"),
    };
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(0, 1),
        FormattingCommand::CreateLink {
            destination: "u".to_owned(),
        },
    ));
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test sibling-style link add failed: {error}"),
    };
    let optimistic = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test sibling-style patch failed: {error}"),
    };
    let fresh = match RichProjection::build(&document, &parse(&document)) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh sibling-style projection failed: {error}"),
    };
    assert_eq!(optimistic, fresh);
}

#[test]
fn unicode_symbol_is_not_guessed_to_be_commonmark_punctuation() {
    let document = DocumentBuffer::from_text("😀.x");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test unicode-boundary projection failed: {error}"),
    };
    let decision = FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection("😀".len(), "😀.x".len()),
        FormattingCommand::ToggleItalic,
    );
    assert!(matches!(decision, FormattingDecision::RequiresSplit(_)));
    let fresh = match RichProjection::build(&document, &parse(&document)) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh unicode-boundary projection failed: {error}"),
    };
    assert_eq!(projection, fresh);
}

#[test]
fn link_fallbacks_and_empty_destination_do_not_guess() {
    let document = DocumentBuffer::from_text("[label][ref]\n\n[ref]: /url");
    let parsed = parse(&document);
    assert!(matches!(
        FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(1, 6),
            FormattingCommand::RemoveLink,
        ),
        FormattingDecision::RequiresSplit(_)
    ));

    let plain = DocumentBuffer::from_text("label");
    let parsed = parse(&plain);
    assert_eq!(
        FormattingPlanner::plan(
            &plain.snapshot(),
            &parsed,
            selection(0, 5),
            FormattingCommand::CreateLink {
                destination: String::new(),
            },
        ),
        FormattingDecision::NoOp
    );
    assert!(matches!(
        FormattingPlanner::plan(
            &plain.snapshot(),
            &parsed,
            selection(0, 5),
            FormattingCommand::CreateLink {
                destination: "a(b)".to_owned(),
            },
        ),
        FormattingDecision::RequiresSplit(_)
    ));
    for destination in ["a\0b", "a\u{001f}b", "a\u{007f}b"] {
        assert!(matches!(
            FormattingPlanner::plan(
                &plain.snapshot(),
                &parsed,
                selection(0, 5),
                FormattingCommand::CreateLink {
                    destination: destination.to_owned(),
                },
            ),
            FormattingDecision::RequiresSplit(_)
        ));
    }

    for (source, selected, destination) in [
        ("label\\", selection(0, 6), "url"),
        ("!label", selection(1, 6), "url"),
        ("\\label", selection(1, 6), "url"),
        ("label", selection(0, 5), "path\\"),
        ("a*?*", selection(1, 4), "url"),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test link-fallback projection failed: {error}"),
        };
        assert!(matches!(
            FormattingPlanner::plan(
                &document.snapshot(),
                &parsed,
                selected,
                FormattingCommand::CreateLink {
                    destination: destination.to_owned(),
                },
            ),
            FormattingDecision::RequiresSplit(_)
        ));
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh link-fallback projection failed: {error}"),
        };
        assert_eq!(projection, fresh);
    }

    let linked = DocumentBuffer::from_text("[label](old)");
    let parsed = parse(&linked);
    assert!(matches!(
        FormattingPlanner::plan(
            &linked.snapshot(),
            &parsed,
            selection(1, 6),
            FormattingCommand::UpdateLinkDestination {
                destination: "new\\".to_owned(),
            },
        ),
        FormattingDecision::RequiresSplit(_)
    ));
    assert!(matches!(
        FormattingPlanner::plan(
            &linked.snapshot(),
            &parsed,
            selection(1, 6),
            FormattingCommand::UpdateLinkDestination {
                destination: "new\0destination".to_owned(),
            },
        ),
        FormattingDecision::RequiresSplit(_)
    ));
}

#[test]
fn stale_parse_is_rejected_without_mutation() {
    let mut document = DocumentBuffer::from_text("word");
    let parsed = parse(&document);
    let transaction = match umark_document::EditTransaction::try_new(
        [umark_document::TextEdit::new(span(4, 4), "!")],
        selection(4, 4),
        selection(5, 5),
        umark_document::EditKind::Insert,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("test transaction failed: {error}"),
    };
    match document.apply_transaction(transaction) {
        Ok(_) => {}
        Err(error) => panic!("test mutation failed: {error}"),
    }
    assert!(matches!(
        FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(0, 4),
            FormattingCommand::ToggleBold,
        ),
        FormattingDecision::InvalidSelection(_)
    ));
    assert_eq!(document.materialize_text(), "word!");
}

#[test]
fn empty_document_pending_format_installs_paragraph_projection_for_every_input_kind() {
    for pending_kind in [
        PendingInlineFormatKind::Bold,
        PendingInlineFormatKind::Italic,
        PendingInlineFormatKind::Strikethrough,
        PendingInlineFormatKind::InlineCode,
    ] {
        for input_kind in [
            PendingFormatInputKind::Ordinary,
            PendingFormatInputKind::Paste,
            PendingFormatInputKind::CompositionCommit,
        ] {
            let mut document = DocumentBuffer::new();
            let parsed = parse(&document);
            let projection = match RichProjection::build(&document, &parsed) {
                Ok(projection) => projection,
                Err(error) => panic!("test projection failed: {error}"),
            };
            let pending = PendingInlineFormat::new(pending_kind, Utf8Offset::new(0));
            let plan = applicable(FormattingPlanner::plan(
                &document.snapshot(),
                &parsed,
                selection(0, 0),
                FormattingCommand::ApplyPending {
                    pending,
                    replacement: "中".to_owned(),
                    input_kind,
                },
            ));
            assert!(plan.pending_after.is_some());
            let selection_after = plan.selection_after;
            let patch = plan.optimistic_patch.clone();
            let outcome = match document.apply_transaction(plan.transaction) {
                Ok(outcome) => outcome,
                Err(error) => panic!("test pending transaction failed: {error}"),
            };
            let patched = match patch.apply(&projection, &document, &outcome) {
                Ok(outcome) => outcome.into_projection(),
                Err(error) => panic!("test pending patch failed: {error}"),
            };
            assert_eq!(block_text(&patched, &document), "中");
            let accepted = parse(&document);
            let fresh = match RichProjection::build(&document, &accepted) {
                Ok(projection) => projection,
                Err(error) => panic!(
                    "test fresh {pending_kind:?}/{input_kind:?} pending projection failed: {error}; parsed={accepted:#?}"
                ),
            };
            let Some(patched_block) = patched.block(0) else {
                panic!("expected patched pending block")
            };
            let Some(fresh_block) = fresh.block(0) else {
                panic!("expected fresh pending block")
            };
            assert_eq!(patched_block.kind, RichBlockKind::Paragraph);
            assert_eq!(patched_block.kind, fresh_block.kind);
            assert_eq!(patched_block.source_span, fresh_block.source_span);
            assert_eq!(patched_block.content_span, fresh_block.content_span);
            assert_eq!(patched_block.editability, fresh_block.editability);
            assert_eq!(patched_block.visual_map, fresh_block.visual_map);
            assert_eq!(patched_block.style_runs, fresh_block.style_runs);
            let reconciled = match crate::reconciliation::reconcile_projection(
                &patched,
                &document,
                &accepted,
                selection_after,
                None,
            ) {
                Ok(reconciled) => reconciled,
                Err(error) => panic!("test empty pending reconciliation failed: {error}"),
            };
            assert_eq!(reconciled.projection, fresh);
        }
    }
}

#[test]
fn pending_activation_keeps_fresh_sibling_style_order() {
    for source in ["x *y*", "x ~~y~~"] {
        let mut document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test pending sibling projection failed: {error}"),
        };
        let pending = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0));
        let plan = applicable(FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(0, 0),
            FormattingCommand::ApplyPending {
                pending,
                replacement: "z".to_owned(),
                input_kind: PendingFormatInputKind::Ordinary,
            },
        ));
        let patch = plan.optimistic_patch.clone();
        let outcome = match document.apply_transaction(plan.transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test pending sibling transaction failed: {error}"),
        };
        let optimistic = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test pending sibling patch failed: {error}"),
        };
        let fresh = match RichProjection::build(&document, &parse(&document)) {
            Ok(projection) => projection,
            Err(error) => panic!("test fresh pending sibling projection failed: {error}"),
        };
        assert_eq!(optimistic, fresh);
    }
}

#[test]
fn multi_format_pending_activation_uses_parser_postorder() {
    for include_strike in [false, true] {
        for input_kind in [
            PendingFormatInputKind::Ordinary,
            PendingFormatInputKind::Paste,
            PendingFormatInputKind::CompositionCommit,
        ] {
            let mut document = DocumentBuffer::from_text("x *y*");
            let parsed = parse(&document);
            let projection = match RichProjection::build(&document, &parsed) {
                Ok(projection) => projection,
                Err(error) => panic!("test multi-pending projection failed: {error}"),
            };
            let bold = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0));
            let bold_italic =
                match bold.toggled(PendingInlineFormatKind::Italic, Utf8Offset::new(0)) {
                    Ok(Some(pending)) => pending,
                    other => panic!("test must arm bold+italic, got {other:?}"),
                };
            let pending = if include_strike {
                match bold_italic
                    .toggled(PendingInlineFormatKind::Strikethrough, Utf8Offset::new(0))
                {
                    Ok(Some(pending)) => pending,
                    other => panic!("test must arm bold+italic+strike, got {other:?}"),
                }
            } else {
                bold_italic
            };
            let plan = applicable(FormattingPlanner::plan(
                &document.snapshot(),
                &parsed,
                selection(0, 0),
                FormattingCommand::ApplyPending {
                    pending,
                    replacement: "z".to_owned(),
                    input_kind,
                },
            ));
            let patch = plan.optimistic_patch.clone();
            let outcome = match document.apply_transaction(plan.transaction) {
                Ok(outcome) => outcome,
                Err(error) => panic!("test multi-pending transaction failed: {error}"),
            };
            let optimistic = match patch.apply(&projection, &document, &outcome) {
                Ok(outcome) => outcome.into_projection(),
                Err(error) => panic!("test multi-pending patch failed: {error}"),
            };
            let fresh = match RichProjection::build(&document, &parse(&document)) {
                Ok(projection) => projection,
                Err(error) => panic!("test fresh multi-pending projection failed: {error}"),
            };
            assert_eq!(optimistic, fresh);
        }
    }
}

#[test]
fn armed_pending_delimiters_fail_closed_on_whitespace_and_escape_context() {
    let empty = DocumentBuffer::new();
    let parsed = parse(&empty);
    let pending = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0));
    assert!(matches!(
        FormattingPlanner::plan(
            &empty.snapshot(),
            &parsed,
            selection(0, 0),
            FormattingCommand::ApplyPending {
                pending,
                replacement: " ".to_owned(),
                input_kind: PendingFormatInputKind::Ordinary,
            },
        ),
        FormattingDecision::RequiresSplit(_)
    ));
    for replacement in ["&amp;", "<tag>", "[label](url)", "\\*"] {
        assert!(matches!(
            FormattingPlanner::plan(
                &empty.snapshot(),
                &parsed,
                selection(0, 0),
                FormattingCommand::ApplyPending {
                    pending,
                    replacement: replacement.to_owned(),
                    input_kind: PendingFormatInputKind::Ordinary,
                },
            ),
            FormattingDecision::RequiresSplit(_)
        ));
    }

    let escaped = DocumentBuffer::from_text("\\");
    let parsed = parse(&escaped);
    let pending = PendingInlineFormat::new(PendingInlineFormatKind::Italic, Utf8Offset::new(1));
    assert!(matches!(
        FormattingPlanner::plan(
            &escaped.snapshot(),
            &parsed,
            selection(1, 1),
            FormattingCommand::ApplyPending {
                pending,
                replacement: "x".to_owned(),
                input_kind: PendingFormatInputKind::Ordinary,
            },
        ),
        FormattingDecision::RequiresSplit(_)
    ));
}

#[test]
fn armed_pending_rejects_remote_literal_delimiter_capture_for_all_input_kinds() {
    for (source, caret, format) in [
        ("a*aa", 4usize, PendingInlineFormatKind::Italic),
        ("a`aa", 4usize, PendingInlineFormatKind::InlineCode),
        ("a**aa", 5usize, PendingInlineFormatKind::Bold),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let pending = PendingInlineFormat::new(format, Utf8Offset::new(caret));
        for input_kind in [
            PendingFormatInputKind::Ordinary,
            PendingFormatInputKind::Paste,
            PendingFormatInputKind::CompositionCommit,
        ] {
            let decision = FormattingPlanner::plan(
                &document.snapshot(),
                &parsed,
                selection(caret, caret),
                FormattingCommand::ApplyPending {
                    pending,
                    replacement: "b".to_owned(),
                    input_kind,
                },
            );
            assert!(
                matches!(decision, FormattingDecision::RequiresSplit(_)),
                "pending source {source:?}, input {input_kind:?} returned {decision:?}"
            );
        }
        assert!(matches!(
            FormattingPlanner::begin_pending_composition(
                &document.snapshot(),
                &parsed,
                selection(caret, caret),
                pending,
            ),
            PendingCompositionPreparation::RequiresSplit(_)
        ));
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn armed_pending_rejects_matching_and_conflicting_ambient_inline_styles() {
    for (source, caret, kind) in [
        ("**a**", 3, PendingInlineFormatKind::Bold),
        ("*a*", 2, PendingInlineFormatKind::Italic),
        ("~~a~~", 3, PendingInlineFormatKind::Strikethrough),
        ("`a`", 2, PendingInlineFormatKind::InlineCode),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        let pending = PendingInlineFormat::new(kind, Utf8Offset::new(caret));
        assert!(matches!(
            FormattingPlanner::plan(
                &document.snapshot(),
                &parsed,
                selection(caret, caret),
                FormattingCommand::ApplyPending {
                    pending,
                    replacement: "x".to_owned(),
                    input_kind: PendingFormatInputKind::Ordinary,
                },
            ),
            FormattingDecision::RequiresSplit(_)
        ));
    }

    let document = DocumentBuffer::from_text("*ab*");
    let parsed = parse(&document);
    let pending =
        PendingInlineFormat::new(PendingInlineFormatKind::Strikethrough, Utf8Offset::new(3));
    assert!(matches!(
        FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(3, 3),
            FormattingCommand::ApplyPending {
                pending,
                replacement: "X".to_owned(),
                input_kind: PendingFormatInputKind::Ordinary,
            },
        ),
        FormattingDecision::RequiresSplit(_)
    ));
}

#[test]
fn armed_pending_rejects_ambient_style_content_boundaries() {
    for (source, carets, kind) in [
        ("**ab**", [2usize, 3, 4], PendingInlineFormatKind::Italic),
        ("[ab](url)", [1usize, 2, 3], PendingInlineFormatKind::Bold),
    ] {
        let document = DocumentBuffer::from_text(source);
        let parsed = parse(&document);
        for caret in carets {
            let pending = PendingInlineFormat::new(kind, Utf8Offset::new(caret));
            assert!(matches!(
                FormattingPlanner::plan(
                    &document.snapshot(),
                    &parsed,
                    selection(caret, caret),
                    FormattingCommand::ApplyPending {
                        pending,
                        replacement: "x".to_owned(),
                        input_kind: PendingFormatInputKind::Ordinary,
                    },
                ),
                FormattingDecision::RequiresSplit(_)
            ));
        }
    }
}

#[test]
fn active_pending_planner_preserves_real_block_markers_and_rejects_unsafe_extensions() {
    let mut document = DocumentBuffer::from_text("**a**");
    let parsed = parse(&document);
    let projection = match RichProjection::build(&document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test active projection failed: {error}"),
    };
    let armed = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0));
    let active = match armed.activated(Utf8Offset::new(0), span(2, 3)) {
        Some(active) => active,
        None => panic!("test pending state must activate"),
    };
    for (point, replacement) in [(2, " "), (3, " "), (3, "*"), (3, "\\")] {
        assert!(matches!(
            FormattingPlanner::plan_active_pending_replacement(
                active,
                span(point, point),
                span(point, point),
                selection(point, point),
                document.revision(),
                replacement,
                PendingFormatInputKind::Ordinary,
            ),
            FormattingDecision::RequiresSplit(_)
        ));
    }
    for input_kind in [
        PendingFormatInputKind::Ordinary,
        PendingFormatInputKind::Paste,
        PendingFormatInputKind::CompositionCommit,
    ] {
        for replacement in ["&amp;", "<tag>", "[x](y)"] {
            assert!(matches!(
                FormattingPlanner::plan_active_pending_replacement(
                    active,
                    span(3, 3),
                    span(3, 3),
                    selection(3, 3),
                    document.revision(),
                    replacement,
                    input_kind,
                ),
                FormattingDecision::RequiresSplit(_)
            ));
        }
    }

    let plan = applicable(FormattingPlanner::plan_active_pending_replacement(
        active,
        span(3, 3),
        span(3, 3),
        selection(3, 3),
        document.revision(),
        "b",
        PendingFormatInputKind::Paste,
    ));
    assert_eq!(plan.transaction.kind(), EditKind::Paste);
    let selection_after = plan.selection_after;
    let patch = plan.optimistic_patch.clone();
    let outcome = match document.apply_transaction(plan.transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test active pending edit failed: {error}"),
    };
    let patched = match patch.apply(&projection, &document, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("test active pending patch failed: {error}"),
    };
    assert_eq!(document.materialize_text(), "**ab**");
    assert_eq!(block_text(&patched, &document), "ab");
    let Some(block) = patched.block(0) else {
        panic!("expected active pending block");
    };
    assert!(block.style_runs.iter().any(|run| {
        run.kind == RichStyleKind::Strong
            && run.range
                == match VisualRange::try_new(VisualUtf8Offset::new(0), VisualUtf8Offset::new(2)) {
                    Ok(range) => range,
                    Err(error) => panic!("test active style range failed: {error}"),
                }
    }));
    let accepted = parse(&document);
    let reconciled = match crate::reconciliation::reconcile_projection(
        &patched,
        &document,
        &accepted,
        selection_after,
        None,
    ) {
        Ok(reconciled) => reconciled,
        Err(error) => panic!("test active pending reconciliation failed: {error}"),
    };
    let fresh = match RichProjection::build(&document, &accepted) {
        Ok(projection) => projection,
        Err(error) => panic!("test fresh active pending projection failed: {error}"),
    };
    assert_eq!(reconciled.projection, fresh);
    assert_eq!(reconciled.selection, selection_after);
}

#[test]
fn active_pending_planner_validates_selection_and_inline_code_fence_changes() {
    let bold = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(0));
    let bold = match bold.activated(Utf8Offset::new(0), span(2, 3)) {
        Some(active) => active,
        None => panic!("test bold state must activate"),
    };
    assert!(matches!(
        FormattingPlanner::plan_active_pending_replacement(
            bold,
            span(3, 3),
            span(3, 3),
            selection(4, 4),
            umark_document::DocumentRevision::INITIAL,
            "x",
            PendingFormatInputKind::Ordinary,
        ),
        FormattingDecision::InvalidSelection(_)
    ));

    let code = PendingInlineFormat::new(PendingInlineFormatKind::InlineCode, Utf8Offset::new(0));
    let code = match code.activated(Utf8Offset::new(0), span(1, 2)) {
        Some(active) => active,
        None => panic!("test inline-code state must activate"),
    };
    assert!(matches!(
        FormattingPlanner::plan_active_pending_replacement(
            code,
            span(2, 2),
            span(2, 2),
            selection(2, 2),
            umark_document::DocumentRevision::INITIAL,
            "`",
            PendingFormatInputKind::CompositionCommit,
        ),
        FormattingDecision::RequiresSplit(_)
    ));
}

#[test]
fn active_pending_rejects_punctuation_that_breaks_delimiter_flanking_at_either_edge() {
    for (source, content, point) in [("a**b**", span(3, 4), 3), ("**b**a", span(2, 3), 3)] {
        let document = DocumentBuffer::from_text(source);
        let pending = PendingInlineFormat::new(PendingInlineFormatKind::Bold, content.start());
        let active = match pending.activated(content.start(), content) {
            Some(active) => active,
            None => panic!("test pending state must activate"),
        };
        assert!(matches!(
            FormattingPlanner::plan_active_pending_replacement(
                active,
                span(point, point),
                span(point, point),
                selection(point, point),
                document.revision(),
                ".",
                PendingFormatInputKind::Ordinary,
            ),
            FormattingDecision::RequiresSplit(_)
        ));
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn composition_template_is_bounded_and_uses_final_text_fence() {
    let document = DocumentBuffer::from_text("x");
    let parsed = parse(&document);
    let pending = PendingInlineFormat::new(PendingInlineFormatKind::InlineCode, Utf8Offset::new(1));
    let template = match FormattingPlanner::begin_pending_composition(
        &document.snapshot(),
        &parsed,
        selection(1, 1),
        pending,
    ) {
        PendingCompositionPreparation::Prepared(template) => template,
        other => panic!("expected pending composition template, got {other:?}"),
    };
    let plan =
        applicable(template.finalize(span(1, 1), selection(1, 1), document.revision(), "a``b"));
    assert_eq!(plan.transaction.edits().len(), 1);
    assert_eq!(plan.transaction.edits()[0].replacement(), "```a``b```");
    assert_eq!(plan.transaction.edits()[0].range(), span(1, 1));
}

#[test]
fn composition_patch_handles_growing_and_shrinking_final_utf8() {
    for (marked, final_text) in [("ni", "中文"), ("longer", "你")] {
        let mut document = DocumentBuffer::from_text("x");
        let parsed = parse(&document);
        let projection = match RichProjection::build(&document, &parsed) {
            Ok(projection) => projection,
            Err(error) => panic!("test projection failed: {error}"),
        };
        let pending = PendingInlineFormat::new(PendingInlineFormatKind::Bold, Utf8Offset::new(1));
        let template = match FormattingPlanner::begin_pending_composition(
            &document.snapshot(),
            &parsed,
            selection(1, 1),
            pending,
        ) {
            PendingCompositionPreparation::Prepared(template) => template,
            other => panic!("expected pending composition template, got {other:?}"),
        };
        let marked_end = 1 + marked.len();
        let begin = umark_document::TransientEdit::new(
            umark_document::TextEdit::new(span(1, 1), marked),
            selection(marked_end, marked_end),
            document.revision(),
        );
        let begin_outcome = match document.begin_composition(begin, selection(1, 1)) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test composition begin failed: {error}"),
        };
        let projection = match crate::reconciliation::apply_optimistic_edit(
            &projection,
            &document,
            span(1, 1),
            &begin_outcome,
        ) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test marked projection failed: {error}"),
        };
        let current_range = span(1, marked_end);
        let plan = applicable(template.finalize(
            current_range,
            selection(marked_end, marked_end),
            document.revision(),
            final_text,
        ));
        let patch = plan.optimistic_patch.clone();
        let [planned] = plan.transaction.edits() else {
            panic!("composition format must contain exactly one edit");
        };
        let commit = umark_document::TransientEdit::new(
            planned.clone(),
            plan.selection_after,
            document.revision(),
        );
        let outcome = match document.commit_composition(commit) {
            Ok(outcome) => outcome,
            Err(error) => panic!("test composition commit failed: {error}"),
        };
        assert!(outcome.is_committed_to_history());
        let projection = match patch.apply(&projection, &document, &outcome) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("test composition formatting patch failed: {error}"),
        };
        assert_eq!(block_text(&projection, &document), format!("x{final_text}"));
        assert_eq!(document.materialize_text(), format!("x**{final_text}**"));
    }
}

#[test]
fn sibling_rich_formatting_proofs_visit_each_inline_once() {
    let sibling_count = 2_000usize;
    let source = format!("{}zz", "*a* ".repeat(sibling_count));
    let selected = span(source.len() - 2, source.len());
    let document = DocumentBuffer::from_text(&source);
    let parsed = parse(&document);
    let Some(block) = parsed.block_tree.blocks.first() else {
        panic!("expected sibling-rich paragraph");
    };
    let expected_inline_visits = block
        .inlines
        .iter()
        .flat_map(umark_markdown::ParsedInline::iter_depth_first)
        .count();
    let Some((pair_visits, topology_visits, marker_visits)) =
        formatting_proof_visit_counts_for_test(&parsed, selected)
    else {
        panic!("expected structurally matching formatting proof trees");
    };
    assert_eq!(pair_visits, expected_inline_visits);
    assert_eq!(topology_visits, expected_inline_visits);
    assert_eq!(marker_visits, 0);
    assert!(matches!(
        FormattingPlanner::plan(
            &document.snapshot(),
            &parsed,
            selection(selected.start().get(), selected.end().get()),
            FormattingCommand::ToggleBold,
        ),
        FormattingDecision::Applicable(_)
    ));
}

#[test]
fn ten_mib_planning_keeps_patch_payload_bounded() {
    let source = "a".repeat(10 * 1024 * 1024);
    let document = DocumentBuffer::from_text(&source);
    let parsed = parse(&document);
    let middle = source.len() / 2;
    assert_eq!(
        selection_source_identity_compared_bytes_for_test(
            &document.snapshot(),
            &parsed,
            span(middle, middle + 8),
        ),
        Some(8)
    );
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(middle, middle + 8),
        FormattingCommand::ToggleBold,
    ));
    assert_eq!(plan.transaction.edits().len(), 2);
    assert_eq!(
        plan.transaction
            .edits()
            .iter()
            .map(umark_document::TextEdit::replacement_len_bytes)
            .sum::<usize>(),
        4
    );
    assert_eq!(document.len_bytes(), 10 * 1024 * 1024);
}

#[test]
fn ten_mib_inline_code_removal_keeps_transaction_payload_bounded() {
    let literal = "a".repeat(10 * 1024 * 1024);
    let source = format!("`{literal}`");
    let document = DocumentBuffer::from_text(&source);
    let parsed = parse(&document);
    let plan = applicable(FormattingPlanner::plan(
        &document.snapshot(),
        &parsed,
        selection(1, source.len() - 1),
        FormattingCommand::ToggleInlineCode,
    ));
    assert_eq!(plan.transaction.edits().len(), 2);
    assert_eq!(
        plan.transaction
            .edits()
            .iter()
            .map(umark_document::TextEdit::replacement_len_bytes)
            .sum::<usize>(),
        0
    );
    assert_eq!(document.len_bytes(), 10 * 1024 * 1024 + 2);
}
