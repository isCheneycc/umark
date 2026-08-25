use std::cell::Cell;

use umark_document::{
    AnchorBias, DocumentBuffer, DocumentMetadata, EditKind, HistoryDirection, LineEnding,
    Selection, TextAnchor, TextEncoding, Utf8Bom, Utf8Offset,
};
use umark_markdown::{MarkdownOptions, ParsedDocument, parse_snapshot};

use crate::input::{RichInputError, RichInputOutcome};
use crate::projection::{RichBlockKind, RichProjection};
use crate::reconciliation::{
    OptimisticProjectionOutcome, apply_heading_trigger, apply_optimistic_edit,
    apply_optimistic_edit_with_evidence,
};

fn parse(document: &DocumentBuffer) -> ParsedDocument {
    match parse_snapshot(&document.snapshot(), &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("test markdown must parse: {error}"),
    }
}

fn project(document: &DocumentBuffer) -> RichProjection {
    match RichProjection::build(document, &parse(document)) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection must build: {error}"),
    }
}

fn collapsed(offset: usize) -> Selection {
    Selection::collapsed_at(Utf8Offset::new(offset), AnchorBias::After)
}

fn transaction_parts(
    outcome: RichInputOutcome,
) -> (
    umark_document::SourceSpan,
    umark_document::TransactionOutcome,
) {
    match outcome {
        RichInputOutcome::Transaction {
            edited_before,
            outcome,
            ..
        } => (edited_before, outcome),
        other => panic!("expected transaction outcome, got {other:?}"),
    }
}

fn apply_platform_outcome(
    projection: &RichProjection,
    document: &DocumentBuffer,
    outcome: RichInputOutcome,
) -> OptimisticProjectionOutcome {
    match outcome {
        RichInputOutcome::Transaction {
            evidence, outcome, ..
        } => match apply_optimistic_edit_with_evidence(projection, document, evidence, &outcome) {
            Ok(value) => value,
            Err(error) => panic!("optimistic input outcome: {error}"),
        },
        other => panic!("expected transaction outcome, got {other:?}"),
    }
}

#[test]
fn platform_bridge_uses_visual_utf16_not_source_bytes() {
    let mut document = DocumentBuffer::from_text("A😀中");
    let projection = project(&document);
    let outcome = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(0),
        Some(1..3),
        "🙂",
        EditKind::Rich,
    );
    assert!(outcome.is_ok());
    assert_eq!(document.materialize_text(), "A🙂中");
}

#[test]
fn optimistic_patch_requires_non_structural_empty_insertion() {
    let mut plain = DocumentBuffer::from_text("abc");
    let plain_projection = project(&plain);
    let inserted = crate::input::replace_committed(
        &mut plain,
        &plain_projection,
        collapsed(1),
        Some(1..1),
        "z",
        EditKind::Rich,
    );
    let inserted = match inserted {
        Ok(value) => value,
        Err(error) => panic!("plain insert: {error}"),
    };
    assert!(matches!(
        apply_platform_outcome(&plain_projection, &plain, inserted),
        OptimisticProjectionOutcome::Patched { .. }
    ));

    for (source, range, replacement) in [
        ("abc", 1..2, ""),
        ("abc", 1..1, "\n"),
        ("abc", 1..1, "&"),
        ("abc", 1..1, "."),
    ] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let result = crate::input::replace_committed(
            &mut document,
            &projection,
            collapsed(range.start),
            Some(range),
            replacement,
            EditKind::Rich,
        );
        let outcome = match result {
            Ok(value) => value,
            Err(error) => panic!("structure-sensitive input: {error}"),
        };
        assert!(matches!(
            apply_platform_outcome(&projection, &document, outcome),
            OptimisticProjectionOutcome::PendingReparse { .. }
        ));
    }
}

#[test]
fn ime_heading_rule_runs_only_after_explicit_commit() {
    let mut document = DocumentBuffer::new();
    let projection = project(&document);
    let marked = crate::input::replace_marked(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..0),
        "## ",
        Some(3..3),
    );
    let marked = match marked {
        Ok(value) => value,
        Err(error) => panic!("marked heading: {error}"),
    };
    let projection = apply_platform_outcome(&projection, &document, marked).into_projection();
    assert_eq!(projection.blocks()[0].kind, RichBlockKind::Paragraph);
    assert!(document.composition().is_some());

    let committed =
        crate::input::commit_marked(&mut document, &projection, collapsed(3), None, "## ");
    let committed = match committed {
        Ok(value) => value,
        Err(error) => panic!("commit heading: {error}"),
    };
    let caret = match &committed {
        RichInputOutcome::Transaction { outcome, .. } => outcome.selection_after().head,
        other => panic!("expected commit transaction, got {other:?}"),
    };
    let projection = apply_platform_outcome(&projection, &document, committed).into_projection();
    assert_eq!(projection.blocks()[0].kind, RichBlockKind::Paragraph);
    let triggered = match apply_heading_trigger(&projection, &document, caret) {
        Ok(Some(value)) => value,
        Ok(None) => panic!("commit must activate exact heading rule"),
        Err(error) => panic!("heading projection: {error}"),
    };
    assert_eq!(
        triggered.projection.blocks()[0].kind,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H2)
    );
}

#[test]
fn candidate_ranges_reject_grapheme_and_surrogate_interiors() {
    for (source, interior) in [("e\u{301}", 1usize), ("👨‍👩‍👧‍👦", 2usize), ("😀", 1usize)]
    {
        let document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        assert!(
            crate::input_handler::validate_candidate_range(
                &document,
                &projection,
                interior..interior,
            )
            .is_err(),
            "{source:?} interior must fail closed"
        );
    }
}

#[test]
fn soft_wrap_candidates_never_split_extended_graphemes() {
    let text = "Ae\u{301}👨‍👩‍👧‍👦B";
    let slices = crate::editor::soft_wrap_slices_from_boundaries(text, &[(2, 0), (7, 0)]);
    assert!(slices.len() >= 2);
    for slice in slices {
        assert!(text.is_char_boundary(slice.start_utf8));
        assert!(text.is_char_boundary(slice.end_utf8));
        assert!(
            unicode_segmentation::UnicodeSegmentation::grapheme_indices(text, true)
                .map(|(offset, _)| offset)
                .chain(core::iter::once(text.len()))
                .any(|offset| offset == slice.start_utf8)
        );
        assert!(
            unicode_segmentation::UnicodeSegmentation::grapheme_indices(text, true)
                .map(|(offset, _)| offset)
                .chain(core::iter::once(text.len()))
                .any(|offset| offset == slice.end_utf8)
        );
    }
}

#[test]
fn atomic_image_visual_range_cannot_mutate_source() {
    let mut document = DocumentBuffer::from_text("![alt](asset.png)");
    let projection = project(&document);
    let revision = document.revision();
    let visual_len = projection.visual_index().len_utf16().get();
    let result = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..visual_len),
        "changed",
        EditKind::Rich,
    );
    assert!(matches!(
        result,
        Err(RichInputError::SourceSpanNotEditable { .. }) | Err(RichInputError::Projection(_))
    ));
    assert_eq!(document.revision(), revision);
    assert_eq!(document.materialize_text(), "![alt](asset.png)");
}

#[test]
fn raw_and_closed_heading_fallbacks_reject_mutation() {
    for source in ["<div>raw</div>", "## title ##"] {
        let mut document = DocumentBuffer::from_text(source);
        let projection = project(&document);
        let revision = document.revision();
        let result = crate::input::replace_committed(
            &mut document,
            &projection,
            collapsed(0),
            Some(0..projection.visual_index().len_utf16().get()),
            "x",
            EditKind::Rich,
        );
        assert!(result.is_err(), "{source} must remain read-only");
        assert_eq!(document.revision(), revision);
        assert_eq!(document.materialize_text(), source);
    }
}

#[test]
fn giant_identity_block_fails_closed_before_mutation() {
    let source = "x".repeat(crate::virtualization::MAX_INTERACTIVE_BLOCK_BYTES + 1);
    let mut document = DocumentBuffer::from_text(&source);
    let projection = project(&document);
    let revision = document.revision();
    let result = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..0),
        "y",
        EditKind::Rich,
    );
    assert!(matches!(
        result,
        Err(RichInputError::SourceSpanNotEditable { .. })
    ));
    assert_eq!(document.revision(), revision);
    assert_eq!(document.len_bytes(), source.len());
}

#[test]
fn marked_text_begin_update_cancel_is_transient_and_exact() {
    let mut document = DocumentBuffer::from_text("abc");
    let mut projection = project(&document);
    let before = document.revision();
    let begin = crate::input::replace_marked(
        &mut document,
        &projection,
        collapsed(0),
        Some(0..0),
        "中",
        Some(1..1),
    );
    let (range, begin) = transaction_parts(match begin {
        Ok(value) => value,
        Err(error) => panic!("begin composition: {error}"),
    });
    assert!(!begin.should_parse());
    assert_eq!(document.materialize_text(), "中abc");
    projection = match apply_optimistic_edit(&projection, &document, range, &begin) {
        Ok(value) => value.into_projection(),
        Err(error) => panic!("optimistic marked projection: {error}"),
    };

    let update = crate::input::replace_marked(
        &mut document,
        &projection,
        begin.selection_after(),
        None,
        "中文",
        Some(2..2),
    );
    let (range, update) = transaction_parts(match update {
        Ok(value) => value,
        Err(error) => panic!("update composition: {error}"),
    });
    assert_eq!(document.materialize_text(), "中文abc");
    projection = match apply_optimistic_edit(&projection, &document, range, &update) {
        Ok(value) => value.into_projection(),
        Err(error) => panic!("optimistic marked update: {error}"),
    };

    let cancel = crate::input::replace_marked(
        &mut document,
        &projection,
        update.selection_after(),
        None,
        "",
        None,
    );
    let (_, cancel) = transaction_parts(match cancel {
        Ok(value) => value,
        Err(error) => panic!("cancel composition: {error}"),
    });
    assert!(!cancel.should_parse());
    assert!(document.composition().is_none());
    assert_eq!(document.materialize_text(), "abc");
    assert!(document.revision() > before);
    assert_eq!(document.undo_history().undo_len(), 0);
}

#[test]
fn heading_space_rule_is_immediate_and_undo_removes_only_space() {
    for count in 1..=6 {
        let hashes = "#".repeat(count);
        let mut document = DocumentBuffer::new();
        let mut projection = project(&document);
        let mut selection = collapsed(0);
        for _ in 0..count {
            let hash = crate::input::replace_committed(
                &mut document,
                &projection,
                selection,
                None,
                "#",
                EditKind::Rich,
            );
            let (edited, outcome) = transaction_parts(match hash {
                Ok(value) => value,
                Err(error) => panic!("optimistic hash insertion: {error}"),
            });
            selection = outcome.selection_after();
            projection = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
                Ok(value) => value.into_projection(),
                Err(error) => panic!("optimistic hash projection: {error}"),
            };
        }
        assert_eq!(document.materialize_text(), hashes);
        assert_eq!(projection.blocks()[0].kind, RichBlockKind::Paragraph);
        let result = crate::input::replace_committed(
            &mut document,
            &projection,
            selection,
            None,
            " ",
            EditKind::Rich,
        );
        let (edited, outcome) = transaction_parts(match result {
            Ok(value) => value,
            Err(error) => panic!("heading trigger insertion: {error}"),
        });
        let optimistic = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
            Ok(value) => value.into_projection(),
            Err(error) => panic!("heading optimistic projection: {error}"),
        };
        let triggered =
            match apply_heading_trigger(&optimistic, &document, outcome.selection_after().head) {
                Ok(Some(value)) => value,
                Ok(None) => panic!("valid heading trigger was ignored"),
                Err(error) => panic!("heading trigger projection: {error}"),
            };
        assert!(matches!(
            triggered.projection.blocks()[0].kind,
            RichBlockKind::Heading(_)
        ));
        let undo = document.undo();
        assert!(matches!(undo, Ok(Some(_))));
        assert_eq!(document.materialize_text(), hashes);
    }
}

#[test]
fn seven_hashes_never_trigger_heading_rule() {
    let mut document = DocumentBuffer::from_text("#######");
    let projection = project(&document);
    let result = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(7),
        Some(7..7),
        " ",
        EditKind::Rich,
    );
    let (edited, outcome) = transaction_parts(match result {
        Ok(value) => value,
        Err(error) => panic!("literal hashes insertion: {error}"),
    });
    let optimistic = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
        Ok(value) => value.into_projection(),
        Err(error) => panic!("literal hashes optimistic projection: {error}"),
    };
    assert!(matches!(
        apply_heading_trigger(&optimistic, &document, outcome.selection_after().head),
        Ok(None)
    ));
    assert_eq!(document.materialize_text(), "####### ");
}

#[test]
fn committed_history_undo_and_redo_preserve_exact_unicode() {
    let mut document = DocumentBuffer::from_text("中😀");
    let projection = project(&document);
    let end = document.len_bytes();
    let inserted = crate::input::replace_committed(
        &mut document,
        &projection,
        collapsed(end),
        None,
        "🇨🇳",
        EditKind::Rich,
    );
    assert!(inserted.is_ok());
    assert_eq!(document.materialize_text(), "中😀🇨🇳");

    let undo = crate::input::history(&mut document, HistoryDirection::Undo);
    assert!(matches!(undo, Ok(RichInputOutcome::History { .. })));
    assert_eq!(document.materialize_text(), "中😀");

    let redo = crate::input::history(&mut document, HistoryDirection::Redo);
    assert!(matches!(redo, Ok(RichInputOutcome::History { .. })));
    assert_eq!(document.materialize_text(), "中😀🇨🇳");
}

struct FailingClipboard {
    writes: Cell<usize>,
}

impl crate::clipboard::ClipboardWrite for FailingClipboard {
    fn write_plain_text(&self, _: String) -> Result<(), String> {
        self.writes.set(self.writes.get().saturating_add(1));
        Err(String::from("test clipboard unavailable"))
    }
}

#[test]
fn clipboard_copy_is_marker_free_and_failed_cut_write_never_mutates() {
    let document = DocumentBuffer::from_text("**bold**");
    let projection = project(&document);
    let selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(document.len_bytes())),
    );
    let copy = crate::clipboard::stage_copy(&document, &projection, selection);
    match copy {
        Ok(Some(staged)) => assert_eq!(staged.text(), "bold"),
        other => panic!("visible marker-free copy must stage: {other:?}"),
    }

    let cut_document = DocumentBuffer::from_text("plain");
    let cut_projection = project(&cut_document);
    let cut_selection = Selection::new(
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(cut_document.len_bytes())),
    );
    let cut = crate::clipboard::stage_cut(&cut_document, &cut_projection, cut_selection);
    let staged = match cut {
        Ok(Some(staged)) => staged,
        other => panic!("editable cut must stage: {other:?}"),
    };
    let revision = cut_document.revision();
    let writer = FailingClipboard {
        writes: Cell::new(0),
    };
    assert!(crate::clipboard::write_staged_cut(&writer, &staged).is_err());
    assert_eq!(writer.writes.get(), 1);
    assert_eq!(cut_document.revision(), revision);
    assert_eq!(cut_document.materialize_text(), "plain");
}

#[test]
fn heading_enter_and_backspace_apply_exact_source_outcomes() {
    let metadata = DocumentMetadata::new(TextEncoding::Utf8, Utf8Bom::Absent, LineEnding::CrLf);
    let mut middle = DocumentBuffer::from_text_with_metadata("## Hello", metadata);
    let middle_projection = project(&middle);
    let middle_block = &middle_projection.blocks()[0];
    let middle_content = match middle_block.content_span {
        Some(span) => span,
        None => panic!("ATX heading must expose content"),
    };
    let middle_caret = Utf8Offset::new(middle_content.start().get() + 2);
    let middle_plan = crate::input_rules::plan_heading_enter(
        middle_block.source_span,
        span(
            middle_block.source_span.start().get(),
            middle_content.start().get(),
        ),
        middle_content,
        middle_caret,
        umark_render_model::HeadingLevel::H2,
        LineEnding::CrLf,
    );
    let (range, replacement) = match middle_plan {
        Some(crate::input_rules::HeadingEnterPlan::Split { caret, insertion }) => {
            (caret, insertion)
        }
        other => panic!("middle heading Enter plan: {other:?}"),
    };
    let middle_outcome = crate::input::replace_source_span(
        &mut middle,
        &middle_projection,
        0,
        collapsed(middle_caret.get()),
        range,
        replacement,
        EditKind::Rich,
    );
    assert!(middle_outcome.is_ok());
    assert_eq!(middle.materialize_text(), "## He\r\nllo");

    let mut end = DocumentBuffer::from_text("## Hello");
    let end_projection = project(&end);
    let end_block = &end_projection.blocks()[0];
    let end_content = match end_block.content_span {
        Some(span) => span,
        None => panic!("ATX heading must expose content"),
    };
    let end_plan = crate::input_rules::plan_heading_enter(
        end_block.source_span,
        span(
            end_block.source_span.start().get(),
            end_content.start().get(),
        ),
        end_content,
        end_content.end(),
        umark_render_model::HeadingLevel::H2,
        LineEnding::Lf,
    );
    let (range, replacement) = match end_plan {
        Some(crate::input_rules::HeadingEnterPlan::ParagraphAfter { caret, insertion }) => {
            (caret, insertion)
        }
        other => panic!("end heading Enter plan: {other:?}"),
    };
    let end_outcome = crate::input::replace_source_span(
        &mut end,
        &end_projection,
        0,
        collapsed(end_content.end().get()),
        range,
        replacement,
        EditKind::Rich,
    );
    assert!(end_outcome.is_ok());
    assert_eq!(end.materialize_text(), "## Hello\n");

    let mut empty = DocumentBuffer::from_text("## ");
    let empty_projection = project(&empty);
    let empty_block = &empty_projection.blocks()[0];
    assert!(empty_block.content_span.is_none());
    let empty_content = umark_document::SourceSpan::empty_at(empty_block.source_span.end());
    let empty_marker = span(
        empty_block.source_span.start().get(),
        empty_content.start().get(),
    );
    let empty_plan = crate::input_rules::plan_heading_enter(
        empty_block.source_span,
        empty_marker,
        empty_content,
        empty_content.start(),
        umark_render_model::HeadingLevel::H2,
        LineEnding::Lf,
    );
    let removal = match empty_plan {
        Some(crate::input_rules::HeadingEnterPlan::ExitEmpty { marker_span }) => marker_span,
        other => panic!("empty heading Enter plan: {other:?}"),
    };
    let empty_outcome = crate::input::replace_source_span(
        &mut empty,
        &empty_projection,
        0,
        collapsed(empty_content.start().get()),
        removal,
        "",
        EditKind::Rich,
    );
    assert!(empty_outcome.is_ok());
    assert_eq!(empty.materialize_text(), "");

    let mut backspace = DocumentBuffer::from_text("## Hello");
    let backspace_projection = project(&backspace);
    let block = &backspace_projection.blocks()[0];
    let content = match block.content_span {
        Some(span) => span,
        None => panic!("ATX heading must expose content"),
    };
    let marker = span(block.source_span.start().get(), content.start().get());
    let removal = match crate::input_rules::heading_backspace_span(marker, content, content.start())
    {
        Some(span) => span,
        None => panic!("heading-start backspace must remove marker"),
    };
    let backspace_outcome = crate::input::replace_source_span(
        &mut backspace,
        &backspace_projection,
        0,
        collapsed(content.start().get()),
        removal,
        "",
        EditKind::Rich,
    );
    assert!(backspace_outcome.is_ok());
    assert_eq!(backspace.materialize_text(), "Hello");
}

fn span(start: usize, end: usize) -> umark_document::SourceSpan {
    match umark_document::SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
        Ok(span) => span,
        Err(error) => panic!("test span: {error}"),
    }
}

#[test]
fn candidate_range_validation_rejects_malformed_utf16_without_mutation() {
    let document = DocumentBuffer::from_text("A😀中");
    let projection = project(&document);
    let revision = document.revision();
    let reversed_start = projection.visual_index().len_utf16().get();
    let reversed_end = 1;
    assert!(crate::input_handler::validate_candidate_range(&document, &projection, 1..3).is_ok());
    assert!(
        crate::input_handler::validate_candidate_range(
            &document,
            &projection,
            reversed_start..reversed_end,
        )
        .is_err()
    );
    assert!(crate::input_handler::validate_candidate_range(&document, &projection, 2..2).is_err());
    assert!(crate::input_handler::validate_candidate_range(&document, &projection, 0..99).is_err());
    assert_eq!(document.revision(), revision);
}

#[test]
fn semantic_inline_style_runs_reach_gpui_text_runs() {
    let document = DocumentBuffer::from_text("*em* **strong** ~~strike~~ [link](dest) `code`");
    let projection = project(&document);
    let block = &projection.blocks()[0];
    let theme = umark_theme::umark_light();
    let palette = crate::theme::RichPalette::new(&theme);
    let runs = crate::editor::text_runs_for_line(
        &theme,
        block,
        0,
        block.visual_map.len_utf8().get(),
        gpui::Font::default(),
        palette.body,
    );
    assert!(runs.len() > 5);
    assert!(
        runs.iter()
            .any(|run| run.font.style == gpui::FontStyle::Italic)
    );
    assert!(
        runs.iter()
            .any(|run| run.font.weight == gpui::FontWeight::BOLD)
    );
    assert!(runs.iter().any(|run| run.strikethrough.is_some()));
    assert!(
        runs.iter()
            .any(|run| run.background_color == Some(palette.inline_code_background))
    );
    assert!(runs.iter().any(|run| run.color == palette.link));
    assert_eq!(
        runs.iter().map(|run| run.len).sum::<usize>(),
        block.visual_map.len_utf8().get()
    );
}

#[test]
fn entity_input_handler_is_implemented_for_rich_editor() {
    fn assert_handler<T: gpui::EntityInputHandler>() {}
    assert_handler::<crate::RichEditor>();
}

#[test]
fn word_selection_is_unicode_bounded() {
    let text = "中文 hello 👨‍👩‍👧‍👦";
    let span = match umark_document::SourceSpan::try_new(
        Utf8Offset::new(10),
        Utf8Offset::new(10 + text.len()),
    ) {
        Ok(span) => span,
        Err(error) => panic!("test span: {error}"),
    };
    let word = crate::selection::word_span_at(text, span, Utf8Offset::new(17));
    assert_eq!(
        word,
        umark_document::SourceSpan::try_new(Utf8Offset::new(17), Utf8Offset::new(22)).ok()
    );
}
