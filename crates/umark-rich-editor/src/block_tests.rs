use umark_document::{
    AnchorBias, DocumentBuffer, DocumentRevision, EditKind, EditTransaction, LineEnding, Selection,
    SourceSpan, TextAnchor, TextEdit, Utf8Offset,
};
use umark_markdown::{MarkdownOptions, ParsedDocument, parse_snapshot};

use crate::blockquote::{BlockquoteEnterRequest, plan_blockquote_backspace, plan_blockquote_enter};
use crate::code_block::{
    CodeBlockEdit, FencedCodeEvidence, MAX_EDITABLE_CODE_EVIDENCE_BYTES,
    fenced_code_allows_block_input_rules, plan_fenced_code_edit,
};
use crate::input_rules::{
    BlockEditDecision, BlockEditPlan, BlockInputContainer, BlockInputContext, BlockInputEvent,
    BlockInputRuleCandidate, BlockInputRuleDecision, MAX_BLOCK_RULE_PREFIX_BYTES,
    block_input_rule_candidate, plan_code_fence_enter, plan_thematic_break_enter,
};
use crate::list::{
    BulletMarker, ListEnterRequest, ListIndentRequest, ListMarker, MAX_LIST_ITEM_EVIDENCE_BYTES,
    OrderedDelimiter, parse_list_marker, plan_list_enter, plan_list_indent, plan_list_outdent,
};
use crate::projection::RichProjection;
use crate::raw_block::{
    MAX_RAW_EXCERPT_BYTES, RichFallbackKind, describe_raw_fallback, request_raw_fallback_edit,
};
use crate::task_list::{TaskCheckboxState, plan_task_checkbox_toggle};
use crate::thematic_break::{
    ThematicBreakMarker, request_thematic_break_edit, thematic_break_marker,
};

fn span(start: usize, end: usize) -> SourceSpan {
    let Ok(span) = SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) else {
        panic!("test span must be ordered");
    };
    span
}

fn applied(decision: BlockEditDecision) -> BlockEditPlan {
    let BlockEditDecision::Apply(plan) = decision else {
        panic!("expected an exact block edit plan");
    };
    plan
}

fn apply_plan(source: &str, base: usize, plan: &BlockEditPlan) -> String {
    let mut result = source.to_owned();
    for edit in plan.edits().iter().rev() {
        let Some(start) = edit.range().start().get().checked_sub(base) else {
            panic!("edit starts before test fixture");
        };
        let Some(end) = edit.range().end().get().checked_sub(base) else {
            panic!("edit ends before test fixture");
        };
        result.replace_range(start..end, edit.replacement());
    }
    result
}

fn paragraph_context(thematic_safe: bool) -> BlockInputContext {
    BlockInputContext {
        thematic_break_safe: thematic_safe,
        ..BlockInputContext::paragraph()
    }
}

fn list_request<'a>(
    prefix_start: usize,
    prefix: &'a str,
    indent: &'a str,
    marker: &'a str,
    content: &'a str,
    line_ending: LineEnding,
) -> ListEnterRequest<'a> {
    let content_start = prefix_start + prefix.len();
    let content_end = content_start + content.len();
    ListEnterRequest {
        prefix_span: span(prefix_start, content_start),
        prefix_source: prefix,
        indent_source: indent,
        marker_source: marker,
        content_span: span(content_start, content_end),
        content_source: content,
        caret: Utf8Offset::new(content_end),
        line_ending,
        task: false,
        depth: 0,
        outdent_span: None,
        outdent_source: None,
    }
}

fn quote_request<'a>(
    prefix_start: usize,
    prefix: &'a str,
    active_start: usize,
    active: &'a str,
    content: &'a str,
    line_ending: LineEnding,
) -> BlockquoteEnterRequest<'a> {
    let content_start = prefix_start + prefix.len();
    let content_end = content_start + content.len();
    BlockquoteEnterRequest {
        prefix_span: span(prefix_start, content_start),
        prefix_source: prefix,
        active_layer_span: span(active_start, active_start + active.len()),
        active_layer_source: active,
        content_span: span(content_start, content_end),
        content_source: content,
        caret: Utf8Offset::new(content_end),
        line_ending,
    }
}

fn code_evidence<'a>(content: &'a str, info: &'a str) -> FencedCodeEvidence<'a> {
    let content_start = 4;
    let content_end = content_start + content.len();
    FencedCodeEvidence {
        opening_fence_span: span(0, 3),
        opening_fence_source: "```",
        content_span: span(content_start, content_end),
        content_source: content,
        closing_fence_span: Some(span(content_end + 1, content_end + 4)),
        closing_fence_source: Some("```"),
        info,
        fenced: true,
        closed: true,
    }
}

fn parse(document: &DocumentBuffer) -> ParsedDocument {
    match parse_snapshot(&document.snapshot(), &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("test Markdown must parse: {error}"),
    }
}

fn project(document: &DocumentBuffer, parsed: &ParsedDocument) -> RichProjection {
    match RichProjection::build(document, parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test Rich projection must build: {error}"),
    }
}

fn apply_exact_block_plan_once(
    document: &mut DocumentBuffer,
    projection: &RichProjection,
    block_index: usize,
    selection: Selection,
    plan: &BlockEditPlan,
    expected: &str,
    original: &str,
) {
    let revision = document.revision();
    let outcome =
        crate::input::apply_block_plan(document, projection, block_index, selection, plan);
    assert!(outcome.is_ok());
    assert_eq!(document.materialize_text(), expected);
    assert_eq!(document.revision().get(), revision.get() + 1);
    assert_eq!(document.undo_history().undo_len(), 1);

    assert!(matches!(document.undo(), Ok(Some(_))));
    assert_eq!(document.materialize_text(), original);
    assert_eq!(document.undo_history().undo_len(), 0);
}

#[test]
fn a_block_plan_is_representable_as_one_transaction() {
    let plan = applied(plan_task_checkbox_toggle(
        span(10, 13),
        "[ ]",
        false,
        Utf8Offset::new(14),
    ));
    let before = Selection::collapsed(TextAnchor::after(Utf8Offset::new(11)));
    let transaction = plan.try_transaction(before, EditKind::Rich, DocumentRevision::INITIAL);
    let Ok(transaction) = transaction else {
        panic!("single exact edit must form one transaction");
    };
    assert_eq!(transaction.edits().len(), 1);
    assert_eq!(transaction.selection_before(), before);
    assert_eq!(transaction.selection_after(), plan.selection_after());
}

#[test]
fn bullet_space_candidates_preserve_all_three_markers() {
    for (prefix, marker) in [("- ", '-'), ("* ", '*'), ("+ ", '+')] {
        assert_eq!(
            block_input_rule_candidate(
                prefix,
                BlockInputEvent::CommittedSpace,
                paragraph_context(false),
            ),
            BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::Bullet { marker })
        );
    }
}

#[test]
fn ordered_candidates_retain_number_and_delimiter() {
    for (prefix, number, delimiter) in [("1. ", 1, '.'), ("42) ", 42, ')'), ("0007. ", 7, '.')] {
        assert_eq!(
            block_input_rule_candidate(
                prefix,
                BlockInputEvent::CommittedSpace,
                paragraph_context(false),
            ),
            BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::Ordered {
                number,
                delimiter,
            })
        );
    }
    assert_eq!(
        block_input_rule_candidate(
            "1234567890. ",
            BlockInputEvent::CommittedSpace,
            paragraph_context(false),
        ),
        BlockInputRuleDecision::NoMatch
    );
}

#[test]
fn task_and_quote_candidates_are_exact() {
    assert_eq!(
        block_input_rule_candidate(
            "- ",
            BlockInputEvent::CommittedSpace,
            paragraph_context(false),
        ),
        BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::Bullet { marker: '-' })
    );
    for (prefix, checked) in [("- [ ] ", false), ("- [x] ", true), ("- [X] ", true)] {
        assert_eq!(
            block_input_rule_candidate(
                prefix,
                BlockInputEvent::CommittedSpace,
                paragraph_context(false),
            ),
            BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::Task { checked })
        );
    }
    assert_eq!(
        block_input_rule_candidate(
            "> ",
            BlockInputEvent::CommittedSpace,
            paragraph_context(false),
        ),
        BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::BlockQuote)
    );
    assert_eq!(
        block_input_rule_candidate(
            ">> ",
            BlockInputEvent::CommittedSpace,
            paragraph_context(false),
        ),
        BlockInputRuleDecision::NoMatch
    );
}

#[test]
fn block_rules_never_run_midline_in_code_or_during_marked_text() {
    let mut context = paragraph_context(true);
    context.at_line_start = false;
    assert_eq!(
        block_input_rule_candidate("- ", BlockInputEvent::CommittedSpace, context),
        BlockInputRuleDecision::NoMatch
    );
    context = paragraph_context(true);
    context.container = BlockInputContainer::Code;
    assert_eq!(
        block_input_rule_candidate("```", BlockInputEvent::Enter, context),
        BlockInputRuleDecision::NoMatch
    );
    assert_eq!(
        block_input_rule_candidate(
            "- ",
            BlockInputEvent::TransientComposition,
            paragraph_context(true),
        ),
        BlockInputRuleDecision::NoMatch
    );
}

#[test]
fn thematic_candidates_require_explicit_ambiguity_proof() {
    for (source, marker) in [("---", '-'), ("***", '*'), ("___", '_')] {
        assert!(matches!(
            block_input_rule_candidate(source, BlockInputEvent::Enter, paragraph_context(false),),
            BlockInputRuleDecision::RequiresSplit(_)
        ));
        assert_eq!(
            block_input_rule_candidate(source, BlockInputEvent::Enter, paragraph_context(true),),
            BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::ThematicBreak { marker })
        );
    }
    assert_eq!(
        block_input_rule_candidate(
            "---",
            BlockInputEvent::CommittedSpace,
            paragraph_context(true),
        ),
        BlockInputRuleDecision::NoMatch
    );
}

#[test]
fn code_fence_candidate_has_a_deterministic_three_backtick_policy() {
    assert_eq!(
        block_input_rule_candidate(
            "```rust no_run",
            BlockInputEvent::Enter,
            paragraph_context(false),
        ),
        BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::CodeFence {
            info: "rust no_run".to_owned(),
        })
    );
    assert!(matches!(
        block_input_rule_candidate("````", BlockInputEvent::Enter, paragraph_context(false),),
        BlockInputRuleDecision::RequiresSplit(_)
    ));
    assert_eq!(
        block_input_rule_candidate(
            "```rust no_run  ",
            BlockInputEvent::Enter,
            paragraph_context(false),
        ),
        BlockInputRuleDecision::Candidate(BlockInputRuleCandidate::CodeFence {
            info: "rust no_run  ".to_owned(),
        })
    );
    for multiline in ["```rust\n", "```rust\r", "```rust\r\n"] {
        assert!(matches!(
            block_input_rule_candidate(multiline, BlockInputEvent::Enter, paragraph_context(false),),
            BlockInputRuleDecision::RequiresSplit(_)
        ));
    }
    assert_eq!(
        block_input_rule_candidate("~~~", BlockInputEvent::Enter, paragraph_context(false),),
        BlockInputRuleDecision::NoMatch
    );
}

#[test]
fn accepted_task_toggle_is_one_document_history_unit() {
    let original = "- [ ] task\n";
    let mut document = DocumentBuffer::from_text(original);
    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let anchor = TextAnchor::after(Utf8Offset::new(3));
    let context = match crate::block_context::list_context(&document, &parsed, &projection, anchor)
    {
        Ok(context) => context,
        Err(issue) => panic!("exact task context: {issue:?}"),
    };
    let plan = applied(context.task_toggle_decision(false));
    apply_exact_block_plan_once(
        &mut document,
        &projection,
        context.block_index,
        Selection::collapsed(anchor),
        &plan,
        "- [x] task\n",
        original,
    );
}

#[test]
fn accepted_task_toggle_places_typing_at_real_content_boundary() {
    let original = "- [ ] task\n";
    let mut document = DocumentBuffer::from_text(original);
    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let marker_anchor = TextAnchor::after(Utf8Offset::new(3));
    let context =
        match crate::block_context::list_context(&document, &parsed, &projection, marker_anchor) {
            Ok(context) => context,
            Err(issue) => panic!("exact task context: {issue:?}"),
        };
    let marker_span = match context.task_marker.as_ref() {
        Some((span, _)) => *span,
        None => panic!("task context must retain the parser marker"),
    };
    let plan = applied(context.task_toggle_decision(false));
    let typing_selection = plan.selection_after();
    assert_eq!(typing_selection.head.offset, context.content_span.start());
    assert!(!marker_span.contains_inclusive_end(typing_selection.head.offset));
    assert!(
        crate::input::apply_block_plan(
            &mut document,
            &projection,
            context.block_index,
            Selection::collapsed(marker_anchor),
            &plan,
        )
        .is_ok()
    );
    assert_eq!(document.materialize_text(), "- [x] task\n");

    let insertion = "new ";
    let caret = typing_selection.head.offset;
    let after_offset = Utf8Offset::new(caret.get() + insertion.len());
    let typing_after = Selection::collapsed_at(after_offset, AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(SourceSpan::empty_at(caret), insertion)],
        typing_selection,
        typing_after,
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("content-boundary typing transaction: {error}"),
    };
    assert!(document.apply_transaction(transaction).is_ok());
    assert_eq!(document.materialize_text(), "- [x] new task\n");
    assert_eq!(document.undo_history().undo_len(), 2);
}

#[test]
fn accepted_list_enter_is_one_document_history_unit() {
    let original = "- item";
    let mut document = DocumentBuffer::from_text(original);
    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let anchor = TextAnchor::before(Utf8Offset::new(original.len()));
    let context = match crate::block_context::list_context(&document, &parsed, &projection, anchor)
    {
        Ok(context) => context,
        Err(issue) => panic!("exact list context: {issue:?}"),
    };
    let plan = applied(context.enter_decision(LineEnding::Lf));
    apply_exact_block_plan_once(
        &mut document,
        &projection,
        context.block_index,
        Selection::collapsed(anchor),
        &plan,
        "- item\n- ",
        original,
    );
}

#[test]
fn accepted_second_enter_exits_a_real_empty_list_item() {
    let original = "- item";
    let mut document = DocumentBuffer::from_text(original);
    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let first_anchor = TextAnchor::before(Utf8Offset::new(original.len()));
    let first_context =
        match crate::block_context::list_context(&document, &parsed, &projection, first_anchor) {
            Ok(context) => context,
            Err(issue) => panic!("first exact list context: {issue:?}"),
        };
    let first_plan = applied(first_context.enter_decision(LineEnding::Lf));
    assert!(
        crate::input::apply_block_plan(
            &mut document,
            &projection,
            first_context.block_index,
            Selection::collapsed(first_anchor),
            &first_plan,
        )
        .is_ok()
    );
    assert_eq!(document.materialize_text(), "- item\n- ");

    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let second_anchor = first_plan.selection_after().head;
    let second_context =
        match crate::block_context::list_context(&document, &parsed, &projection, second_anchor) {
            Ok(context) => context,
            Err(issue) => panic!("empty list context after accepted reparse: {issue:?}"),
        };
    assert!(second_context.content_span.is_empty());
    let second_plan = applied(second_context.enter_decision(LineEnding::Lf));
    assert!(
        crate::input::apply_block_plan(
            &mut document,
            &projection,
            second_context.block_index,
            Selection::collapsed(second_anchor),
            &second_plan,
        )
        .is_ok()
    );
    assert_eq!(document.materialize_text(), "- item\n");
    assert_eq!(document.revision().get(), 2);
    assert_eq!(document.undo_history().undo_len(), 2);
    assert!(matches!(document.undo(), Ok(Some(_))));
    assert_eq!(document.materialize_text(), "- item\n- ");
    assert!(matches!(document.undo(), Ok(Some(_))));
    assert_eq!(document.materialize_text(), original);
}

#[test]
fn accepted_quote_enter_is_one_document_history_unit() {
    let original = "> quote";
    let mut document = DocumentBuffer::from_text(original);
    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let anchor = TextAnchor::before(Utf8Offset::new(original.len()));
    let context =
        match crate::block_context::blockquote_context(&document, &parsed, &projection, anchor) {
            Ok(context) => context,
            Err(issue) => panic!("exact quote context: {issue:?}"),
        };
    let plan = applied(context.enter_decision(LineEnding::Lf));
    apply_exact_block_plan_once(
        &mut document,
        &projection,
        context.block_index,
        Selection::collapsed(anchor),
        &plan,
        "> quote\n> ",
        original,
    );
}

#[test]
fn accepted_second_enter_exits_one_real_empty_nested_quote_layer() {
    let original = "> > quote";
    let mut document = DocumentBuffer::from_text(original);
    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let first_anchor = TextAnchor::before(Utf8Offset::new(original.len()));
    let first_context = match crate::block_context::blockquote_context(
        &document,
        &parsed,
        &projection,
        first_anchor,
    ) {
        Ok(context) => context,
        Err(issue) => panic!("first exact nested quote context: {issue:?}"),
    };
    let first_plan = applied(first_context.enter_decision(LineEnding::Lf));
    assert!(
        crate::input::apply_block_plan(
            &mut document,
            &projection,
            first_context.block_index,
            Selection::collapsed(first_anchor),
            &first_plan,
        )
        .is_ok()
    );
    assert_eq!(document.materialize_text(), "> > quote\n> > ");

    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let second_anchor = first_plan.selection_after().head;
    let second_context = match crate::block_context::blockquote_context(
        &document,
        &parsed,
        &projection,
        second_anchor,
    ) {
        Ok(context) => context,
        Err(issue) => panic!("empty nested quote context after accepted reparse: {issue:?}"),
    };
    assert!(second_context.content_span.is_empty());
    let second_plan = applied(second_context.enter_decision(LineEnding::Lf));
    assert!(
        crate::input::apply_block_plan(
            &mut document,
            &projection,
            second_context.block_index,
            Selection::collapsed(second_anchor),
            &second_plan,
        )
        .is_ok()
    );
    assert_eq!(document.materialize_text(), "> > quote\n> ");
    assert_eq!(document.revision().get(), 2);
    assert_eq!(document.undo_history().undo_len(), 2);
}

#[test]
fn accepted_fenced_code_replace_is_one_document_history_unit() {
    let original = "```rust\nlet x = 1;\n```\n";
    let mut document = DocumentBuffer::from_text(original);
    let parsed = parse(&document);
    let projection = project(&document, &parsed);
    let start = match original.find('x') {
        Some(start) => start,
        None => panic!("test code must contain x"),
    };
    let range = span(start, start + 1);
    let anchor = TextAnchor::after(range.start());
    let context =
        match crate::block_context::fenced_code_context(&document, &parsed, &projection, anchor) {
            Ok(context) => context,
            Err(issue) => panic!("exact fenced-code context: {issue:?}"),
        };
    let plan = applied(context.edit_decision(CodeBlockEdit::Replace {
        range,
        replacement: "value",
    }));
    apply_exact_block_plan_once(
        &mut document,
        &projection,
        context.block_index,
        Selection::new(
            TextAnchor::before(range.start()),
            TextAnchor::after(range.end()),
        ),
        &plan,
        "```rust\nlet value = 1;\n```\n",
        original,
    );
}

#[test]
fn giant_input_rule_prefix_is_declined_before_classification() {
    let giant = "a".repeat(MAX_BLOCK_RULE_PREFIX_BYTES + 1);
    assert!(matches!(
        block_input_rule_candidate(&giant, BlockInputEvent::Enter, paragraph_context(true),),
        BlockInputRuleDecision::RequiresSplit(_)
    ));
}

#[test]
fn code_fence_enter_is_one_crlf_edit_with_caret_inside() {
    let prefix = "```rust";
    let prefix_span = span(8, 8 + prefix.len());
    let plan = applied(plan_code_fence_enter(
        prefix_span,
        prefix,
        LineEnding::CrLf,
        paragraph_context(false),
    ));
    assert_eq!(plan.edits().len(), 1);
    assert_eq!(
        plan.edits()[0].range(),
        SourceSpan::empty_at(prefix_span.end())
    );
    assert_eq!(plan.edits()[0].replacement(), "\r\n\r\n```");
    assert_eq!(apply_plan(prefix, 8, &plan), "```rust\r\n\r\n```");
    assert_eq!(
        plan.selection_after(),
        Selection::collapsed_at(Utf8Offset::new(17), AnchorBias::After)
    );
}

#[test]
fn thematic_enter_preserves_marker_and_inserts_only_newline() {
    let plan = applied(plan_thematic_break_enter(
        span(20, 23),
        "***",
        LineEnding::Lf,
        paragraph_context(true),
    ));
    assert_eq!(apply_plan("***", 20, &plan), "***\n");
    assert_eq!(plan.edits()[0].replacement(), "\n");
}

#[test]
fn all_list_markers_parse_without_aliasing_style() {
    assert_eq!(
        parse_list_marker("-"),
        Some(ListMarker::Bullet(BulletMarker::Hyphen))
    );
    assert_eq!(
        parse_list_marker("*"),
        Some(ListMarker::Bullet(BulletMarker::Asterisk))
    );
    assert_eq!(
        parse_list_marker("+"),
        Some(ListMarker::Bullet(BulletMarker::Plus))
    );
    assert_eq!(
        parse_list_marker("007)"),
        Some(ListMarker::Ordered {
            number: 7,
            digit_width: 3,
            delimiter: OrderedDelimiter::Parenthesis,
        })
    );
    assert_eq!(parse_list_marker("1234567890."), None);
}

#[test]
fn bullet_enter_preserves_marker_indent_and_unicode_content() {
    for marker in ["-", "*", "+"] {
        let prefix = format!("\t{marker} ");
        let request = list_request(5, &prefix, "\t", marker, "中文😀", LineEnding::CrLf);
        let plan = applied(plan_list_enter(request));
        assert_eq!(plan.edits()[0].replacement(), format!("\r\n\t{marker} "));
        let source = format!("{prefix}中文😀");
        let expected = format!("{prefix}中文😀\r\n\t{marker} ");
        assert_eq!(apply_plan(&source, 5, &plan), expected);
    }
}

#[test]
fn ordered_enter_increments_without_normalizing_delimiter_or_zero_padding() {
    for (prefix, marker, expected) in [("009. ", "009.", "010. "), ("41) ", "41)", "42) ")] {
        let request = list_request(0, prefix, "", marker, "item", LineEnding::Lf);
        let plan = applied(plan_list_enter(request));
        assert_eq!(plan.edits()[0].replacement(), format!("\n{expected}"));
    }
}

#[test]
fn task_enter_always_creates_an_unchecked_sibling() {
    let mut request = list_request(0, "- [X] ", "", "-", "done", LineEnding::Lf);
    request.task = true;
    let plan = applied(plan_list_enter(request));
    assert_eq!(plan.edits()[0].replacement(), "\n- [ ] ");
}

#[test]
fn top_level_empty_list_enter_removes_only_the_exact_prefix() {
    let request = list_request(10, "* ", "", "*", "", LineEnding::Lf);
    let plan = applied(plan_list_enter(request));
    assert_eq!(plan.edits()[0].range(), span(10, 12));
    assert_eq!(plan.edits()[0].replacement(), "");
    assert_eq!(apply_plan("* ", 10, &plan), "");
}

#[test]
fn nested_empty_list_enter_outdents_exactly_one_layer() {
    let mut request = list_request(10, "  - ", "  ", "-", "", LineEnding::Lf);
    request.depth = 1;
    request.outdent_span = Some(span(10, 12));
    request.outdent_source = Some("  ");
    let plan = applied(plan_list_enter(request));
    assert_eq!(apply_plan("  - ", 10, &plan), "- ");
    assert_eq!(
        plan.selection_after(),
        Selection::collapsed_at(Utf8Offset::new(12), AnchorBias::After)
    );
}

#[test]
fn nested_empty_item_without_exact_indent_routes_to_split() {
    let mut request = list_request(10, "  - ", "  ", "-", "", LineEnding::Lf);
    request.depth = 1;
    assert!(matches!(
        plan_list_enter(request),
        BlockEditDecision::RequiresSplit(_)
    ));
}

#[test]
fn mid_item_and_multiline_list_enter_are_conservative() {
    let mut middle = list_request(0, "- ", "", "-", "abc", LineEnding::Lf);
    middle.caret = Utf8Offset::new(3);
    assert!(matches!(
        plan_list_enter(middle),
        BlockEditDecision::RequiresSplit(_)
    ));
    let multiline = list_request(0, "- ", "", "-", "a\nb", LineEnding::Lf);
    assert!(matches!(
        plan_list_enter(multiline),
        BlockEditDecision::RequiresSplit(_)
    ));
}

#[test]
fn tab_uses_exact_parent_content_indent_and_never_a_global_width() {
    let plan = applied(plan_list_indent(ListIndentRequest {
        item_start: Utf8Offset::new(30),
        parent_content_indent: "\t  ",
        has_legal_parent: true,
        requires_subtree_migration: false,
    }));
    assert_eq!(plan.edits()[0].replacement(), "\t  ");
    assert_eq!(plan.edits()[0].range(), span(30, 30));
    assert_eq!(
        plan_list_indent(ListIndentRequest {
            item_start: Utf8Offset::new(30),
            parent_content_indent: "  ",
            has_legal_parent: false,
            requires_subtree_migration: false,
        }),
        BlockEditDecision::NoOp
    );
}

#[test]
fn tab_and_shift_tab_decline_real_items_with_descendant_source() {
    let indent_source = "- first\n- parent\n  - child\n";
    let indent_document = DocumentBuffer::from_text(indent_source);
    let indent_parsed = parse(&indent_document);
    let indent_projection = project(&indent_document, &indent_parsed);
    let parent_end = match indent_source.find("parent") {
        Some(start) => start + "parent".len(),
        None => panic!("fixture must contain parent"),
    };
    let indent_anchor = TextAnchor::before(Utf8Offset::new(parent_end));
    let indent_context = match crate::block_context::list_context(
        &indent_document,
        &indent_parsed,
        &indent_projection,
        indent_anchor,
    ) {
        Ok(context) => context,
        Err(issue) => panic!("nested-source indent context: {issue:?}"),
    };
    let BlockEditDecision::RequiresSplit(indent_issue) = indent_context.indent_decision() else {
        panic!("Tab must not migrate only the parent marker line");
    };
    assert_eq!(indent_issue.operation, "list indent");
    assert!(indent_issue.reason.contains("subtree migration"));

    let outdent_source = "- root\n  - parent\n    - child\n";
    let outdent_document = DocumentBuffer::from_text(outdent_source);
    let outdent_parsed = parse(&outdent_document);
    let outdent_projection = project(&outdent_document, &outdent_parsed);
    let parent_end = match outdent_source.find("parent") {
        Some(start) => start + "parent".len(),
        None => panic!("fixture must contain parent"),
    };
    let outdent_anchor = TextAnchor::before(Utf8Offset::new(parent_end));
    let outdent_context = match crate::block_context::list_context(
        &outdent_document,
        &outdent_parsed,
        &outdent_projection,
        outdent_anchor,
    ) {
        Ok(context) => context,
        Err(issue) => panic!("nested-source outdent context: {issue:?}"),
    };
    let BlockEditDecision::RequiresSplit(outdent_issue) = outdent_context.outdent_decision() else {
        panic!("Shift+Tab must not migrate only the parent marker line");
    };
    assert_eq!(outdent_issue.operation, "list outdent");
    assert!(outdent_issue.reason.contains("subtree migration"));
}

#[test]
fn shift_tab_deletes_one_exact_indent_and_top_level_is_noop() {
    let plan = applied(plan_list_outdent(
        span(5, 12),
        Some(span(5, 7)),
        Some("  "),
        Utf8Offset::new(12),
        false,
    ));
    assert_eq!(apply_plan("  - abc", 5, &plan), "- abc");
    assert_eq!(
        plan_list_outdent(span(5, 10), None, None, Utf8Offset::new(10), false),
        BlockEditDecision::NoOp
    );
}

#[test]
fn invalid_outdent_and_giant_item_evidence_route_to_split() {
    assert!(matches!(
        plan_list_outdent(
            span(5, 10),
            Some(span(6, 8)),
            Some("  "),
            Utf8Offset::new(10),
            false,
        ),
        BlockEditDecision::RequiresSplit(_)
    ));
    let giant = "a".repeat(MAX_LIST_ITEM_EVIDENCE_BYTES + 1);
    let request = list_request(0, "- ", "", "-", &giant, LineEnding::Lf);
    assert!(matches!(
        plan_list_enter(request),
        BlockEditDecision::RequiresSplit(_)
    ));
}

#[test]
fn checkbox_toggle_replaces_only_the_middle_byte() {
    for (source, replacement) in [("[ ]", "x"), ("[x]", " "), ("[X]", " ")] {
        let plan = applied(plan_task_checkbox_toggle(
            span(100, 103),
            source,
            false,
            Utf8Offset::new(104),
        ));
        assert_eq!(plan.edits()[0].range(), span(101, 102));
        assert_eq!(plan.edits()[0].replacement(), replacement);
        let expected = if replacement == "x" { "[x]" } else { "[ ]" };
        assert_eq!(apply_plan(source, 100, &plan), expected);
    }
}

#[test]
fn checkbox_state_is_exact_and_read_only_click_is_noop() {
    assert_eq!(
        TaskCheckboxState::from_source("[ ]"),
        Some(TaskCheckboxState::Unchecked)
    );
    assert_eq!(
        TaskCheckboxState::from_source("[X]"),
        Some(TaskCheckboxState::CheckedUppercase)
    );
    assert_eq!(TaskCheckboxState::from_source("[✓]"), None);
    assert_eq!(
        plan_task_checkbox_toggle(span(0, 3), "[ ]", true, Utf8Offset::new(4)),
        BlockEditDecision::NoOp
    );
}

#[test]
fn malformed_checkbox_marker_never_mutates_adjacent_source() {
    for (marker_span, source) in [(span(0, 4), "[ ]"), (span(0, 3), "[y]")] {
        assert!(matches!(
            plan_task_checkbox_toggle(marker_span, source, false, marker_span.end()),
            BlockEditDecision::RequiresSplit(_)
        ));
    }
}

#[test]
fn nested_quote_enter_preserves_every_marker_and_crlf() {
    let request = quote_request(10, "> > ", 12, "> ", "中文😀", LineEnding::CrLf);
    let plan = applied(plan_blockquote_enter(request));
    assert_eq!(plan.edits()[0].replacement(), "\r\n> > ");
    assert_eq!(apply_plan("> > 中文😀", 10, &plan), "> > 中文😀\r\n> > ");
}

#[test]
fn empty_nested_quote_removes_only_the_innermost_layer() {
    let request = quote_request(20, "> > ", 22, "> ", "", LineEnding::Lf);
    let plan = applied(plan_blockquote_enter(request));
    assert_eq!(plan.edits()[0].range(), span(22, 24));
    assert_eq!(apply_plan("> > ", 20, &plan), "> ");
}

#[test]
fn quote_backspace_only_runs_at_visible_content_start() {
    let plan = applied(plan_blockquote_backspace(
        span(0, 2),
        "> ",
        span(0, 2),
        "> ",
        Utf8Offset::new(2),
        Utf8Offset::new(2),
    ));
    assert_eq!(apply_plan("> abc", 0, &plan), "abc");
    assert_eq!(
        plan_blockquote_backspace(
            span(0, 2),
            "> ",
            span(0, 2),
            "> ",
            Utf8Offset::new(2),
            Utf8Offset::new(3),
        ),
        BlockEditDecision::NoOp
    );
}

#[test]
fn malformed_or_multiline_quote_evidence_routes_to_split() {
    let malformed = quote_request(0, ">x", 0, ">", "a", LineEnding::Lf);
    assert!(matches!(
        plan_blockquote_enter(malformed),
        BlockEditDecision::RequiresSplit(_)
    ));
    let multiline = quote_request(0, "> ", 0, "> ", "a\nb", LineEnding::Lf);
    assert!(matches!(
        plan_blockquote_enter(multiline),
        BlockEditDecision::RequiresSplit(_)
    ));
}

#[test]
fn fenced_code_enter_and_tab_preserve_both_fences() {
    let evidence = code_evidence("let x = 1;", "rust");
    let enter = applied(plan_fenced_code_edit(
        evidence,
        CodeBlockEdit::Enter {
            caret: evidence.content_span.end(),
            line_ending: LineEnding::CrLf,
        },
    ));
    assert_eq!(enter.edits()[0].replacement(), "\r\n");
    let tab = applied(plan_fenced_code_edit(
        evidence,
        CodeBlockEdit::Tab {
            caret: evidence.content_span.start(),
            spaces: 4,
        },
    ));
    assert_eq!(tab.edits()[0].replacement(), "    ");
    assert_eq!(
        tab.edits()[0].range(),
        SourceSpan::empty_at(span(4, 4).start())
    );
}

#[test]
fn fenced_code_accepts_unicode_and_final_ime_replacement() {
    let evidence = code_evidence("abc", "text");
    let plan = applied(plan_fenced_code_edit(
        evidence,
        CodeBlockEdit::Replace {
            range: span(4, 7),
            replacement: "中文😀",
        },
    ));
    assert_eq!(plan.edits()[0].replacement(), "中文😀");
    assert_eq!(
        plan.selection_after().head.offset,
        Utf8Offset::new(4 + "中文😀".len())
    );
}

#[test]
fn fenced_code_disables_inner_markdown_rules() {
    assert!(!fenced_code_allows_block_input_rules());
}

#[test]
fn indented_unclosed_mermaid_and_plantuml_code_require_split() {
    let mut evidence = code_evidence("graph TD", "mermaid");
    assert!(matches!(
        plan_fenced_code_edit(
            evidence,
            CodeBlockEdit::Enter {
                caret: evidence.content_span.end(),
                line_ending: LineEnding::Lf,
            },
        ),
        BlockEditDecision::RequiresSplit(_)
    ));
    evidence.info = "PlantUML diagram";
    assert!(matches!(
        plan_fenced_code_edit(
            evidence,
            CodeBlockEdit::Replace {
                range: evidence.content_span,
                replacement: "x",
            },
        ),
        BlockEditDecision::RequiresSplit(_)
    ));
    evidence.info = "rust";
    evidence.closed = false;
    assert!(matches!(
        plan_fenced_code_edit(
            evidence,
            CodeBlockEdit::Enter {
                caret: evidence.content_span.end(),
                line_ending: LineEnding::Lf,
            },
        ),
        BlockEditDecision::RequiresSplit(_)
    ));
    evidence.closed = true;
    evidence.fenced = false;
    assert!(matches!(
        plan_fenced_code_edit(
            evidence,
            CodeBlockEdit::Enter {
                caret: evidence.content_span.end(),
                line_ending: LineEnding::Lf,
            },
        ),
        BlockEditDecision::RequiresSplit(_)
    ));
}

#[test]
fn code_edit_that_creates_or_reveals_a_closing_fence_is_declined() {
    let evidence = code_evidence("abc\n", "");
    assert!(matches!(
        plan_fenced_code_edit(
            evidence,
            CodeBlockEdit::Replace {
                range: SourceSpan::empty_at(evidence.content_span.end()),
                replacement: "```\n",
            },
        ),
        BlockEditDecision::RequiresSplit(_)
    ));

    let split_fence = code_evidence("``x`\n", "");
    assert!(matches!(
        plan_fenced_code_edit(
            split_fence,
            CodeBlockEdit::Replace {
                range: span(6, 7),
                replacement: "",
            },
        ),
        BlockEditDecision::RequiresSplit(_)
    ));
}

#[test]
fn code_edit_outside_literal_and_giant_literal_are_bounded_fallbacks() {
    let evidence = code_evidence("abc", "");
    assert!(matches!(
        plan_fenced_code_edit(
            evidence,
            CodeBlockEdit::Replace {
                range: span(0, 1),
                replacement: "x",
            },
        ),
        BlockEditDecision::RequiresSplit(_)
    ));
    let giant = "a".repeat(MAX_EDITABLE_CODE_EVIDENCE_BYTES + 1);
    let giant_evidence = code_evidence(&giant, "");
    assert!(matches!(
        plan_fenced_code_edit(
            giant_evidence,
            CodeBlockEdit::Enter {
                caret: giant_evidence.content_span.end(),
                line_ending: LineEnding::Lf,
            },
        ),
        BlockEditDecision::RequiresSplit(_)
    ));
}

#[test]
fn exact_tilde_fences_are_editable_without_marker_rewrite() {
    let mut evidence = code_evidence("abc", "rust");
    evidence.opening_fence_source = "~~~~";
    evidence.opening_fence_span = span(0, 4);
    evidence.content_span = span(5, 8);
    evidence.closing_fence_span = Some(span(9, 13));
    evidence.closing_fence_source = Some("~~~~");
    let plan = applied(plan_fenced_code_edit(
        evidence,
        CodeBlockEdit::Replace {
            range: span(6, 7),
            replacement: "Z",
        },
    ));
    assert_eq!(plan.edits()[0].range(), span(6, 7));
    assert_eq!(plan.edits()[0].replacement(), "Z");
}

#[test]
fn thematic_break_is_exact_and_always_requests_split_for_editing() {
    assert_eq!(
        thematic_break_marker(span(2, 5), "___"),
        Some(ThematicBreakMarker::Underscores)
    );
    assert_eq!(thematic_break_marker(span(2, 6), "___"), None);
    assert!(matches!(
        request_thematic_break_edit(span(2, 5), "___"),
        BlockEditDecision::RequiresSplit(_)
    ));
}

#[test]
fn every_raw_structured_fallback_is_inert_and_non_caret_bearing() {
    for kind in [
        RichFallbackKind::Table,
        RichFallbackKind::Html,
        RichFallbackKind::FrontMatter,
        RichFallbackKind::Mermaid,
        RichFallbackKind::PlantUml,
        RichFallbackKind::UnsupportedExtension,
        RichFallbackKind::ParseFallback,
        RichFallbackKind::Image,
    ] {
        let descriptor = describe_raw_fallback(kind, span(0, 8), "<b>x</b>");
        let Ok(descriptor) = descriptor else {
            panic!("exact fallback source must be describable");
        };
        assert_eq!(descriptor.kind(), kind);
        assert!(!descriptor.allows_caret());
        assert!(!kind.label().is_empty());
        assert!(matches!(
            request_raw_fallback_edit(kind, span(0, 8)),
            BlockEditDecision::RequiresSplit(_)
        ));
    }
}

#[test]
fn ten_mib_raw_source_retains_only_a_bounded_unicode_excerpt() {
    let source = "😀".repeat((10 * 1024 * 1024) / "😀".len());
    let descriptor = describe_raw_fallback(RichFallbackKind::Html, span(0, source.len()), &source);
    let Ok(descriptor) = descriptor else {
        panic!("large exact fallback should retain bounded metadata");
    };
    assert!(descriptor.is_truncated());
    assert!(descriptor.excerpt().len() <= MAX_RAW_EXCERPT_BYTES);
    assert!(
        descriptor
            .excerpt()
            .is_char_boundary(descriptor.excerpt().len())
    );
    assert_eq!(descriptor.source_span(), span(0, source.len()));
}

#[test]
fn fallback_span_mismatch_is_observable() {
    assert!(describe_raw_fallback(RichFallbackKind::Html, span(0, 2), "abc").is_err());
}
