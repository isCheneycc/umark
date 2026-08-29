use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection, SourceSpan, TextAnchor,
    TextEdit, Utf8Offset,
};
use umark_markdown::{Editability, MarkdownOptions, ParsedDocument, parse_snapshot};

use crate::block_view::{RichBlockInteraction, RichBlockPresentation, RichBlockViewModel};
use crate::projection::{ProjectionError, RichBlockKind, RichProjection, RichStyleKind};
use crate::projection_map::{VisualMapError, VisualSegmentKind};
use crate::reconciliation::{
    OptimisticProjectionOutcome, ParseFailureDisposition, ProjectionScrollAnchor,
    apply_heading_trigger, apply_optimistic_edit, reconcile_projection,
    retain_last_good_after_parse_failure,
};
use crate::visual_text_index::{
    VisualDocumentIndex, VisualRange, VisualUtf8Offset, VisualUtf16Offset,
};
use crate::{ImageResourceKind, RichSemanticRegionKind};

fn must_parse(document: &DocumentBuffer) -> ParsedDocument {
    match parse_snapshot(&document.snapshot(), &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("test Markdown must parse: {error}"),
    }
}

fn must_project(document: &DocumentBuffer) -> RichProjection {
    let parsed = must_parse(document);
    match RichProjection::build(document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test projection must build: {error}"),
    }
}

fn all_visual_text(document: &DocumentBuffer, projection: &RichProjection) -> String {
    let range = match VisualRange::try_new(
        VisualUtf16Offset::new(0),
        projection.visual_index().len_utf16(),
    ) {
        Ok(range) => range,
        Err(error) => panic!("test visual range must be ordered: {error}"),
    };
    match projection.text_for_visual_utf16_range(document, range) {
        Ok(text) => text,
        Err(error) => panic!("test visual text must materialize: {error}"),
    }
}

fn block_visual_text(
    document: &DocumentBuffer,
    projection: &RichProjection,
    index: usize,
) -> String {
    let block = &projection.blocks()[index];
    let semantic_end = if block.visual_map.has_block_separator() {
        VisualUtf16Offset::new(block.visual_map.len_utf16().get().saturating_sub(1))
    } else {
        block.visual_map.len_utf16()
    };
    let range = match VisualRange::try_new(VisualUtf16Offset::new(0), semantic_end) {
        Ok(range) => range,
        Err(error) => panic!("test block visual range must be ordered: {error}"),
    };
    match block.visual_map.text_for_utf16_range(document, range) {
        Ok(text) => text,
        Err(error) => panic!("test block visual text must materialize: {error}"),
    }
}

fn span(start: usize, end: usize) -> SourceSpan {
    match SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
        Ok(span) => span,
        Err(error) => panic!("test source span must be ordered: {error}"),
    }
}

#[test]
fn empty_document_has_one_zero_width_insertion_block() {
    let document = DocumentBuffer::new();
    let projection = must_project(&document);
    assert_eq!(projection.blocks().len(), 1);
    assert_eq!(projection.blocks()[0].kind, RichBlockKind::SyntheticEmpty);
    assert_eq!(
        projection.visual_index().len_utf8(),
        VisualUtf8Offset::new(0)
    );
    assert_eq!(all_visual_text(&document, &projection), "");
}

#[test]
fn paragraph_preserves_unicode_and_exact_utf16_boundaries() {
    let document = DocumentBuffer::from_text("中文 😀 🇨🇳 e\u{301}");
    let projection = must_project(&document);
    assert_eq!(projection.blocks()[0].kind, RichBlockKind::Paragraph);
    assert_eq!(
        all_visual_text(&document, &projection),
        "中文 😀 🇨🇳 e\u{301}"
    );

    for (byte, _) in "中文 😀 🇨🇳 e\u{301}".char_indices() {
        let source = TextAnchor::after(Utf8Offset::new(byte));
        let visual = match projection.source_anchor_to_visual_utf16(&document, source) {
            Ok(offset) => offset,
            Err(error) => panic!("source boundary must map: {error}"),
        };
        let roundtrip =
            match projection.visual_utf16_to_source_anchor(&document, visual, AnchorBias::After) {
                Ok(anchor) => anchor,
                Err(error) => panic!("visual boundary must map: {error}"),
            };
        assert_eq!(roundtrip.offset, source.offset);
    }
}

#[test]
fn visual_utf8_roundtrip_rejects_scalar_interiors() {
    let document = DocumentBuffer::from_text("中😀a");
    let projection = must_project(&document);
    for byte in [0, 3, 7, 8] {
        let source = TextAnchor::after(Utf8Offset::new(byte));
        let visual = match projection.source_anchor_to_visual_utf8(&document, source) {
            Ok(offset) => offset,
            Err(error) => panic!("source UTF-8 boundary must map: {error}"),
        };
        let roundtrip =
            match projection.visual_utf8_to_source_anchor(&document, visual, AnchorBias::After) {
                Ok(anchor) => anchor,
                Err(error) => panic!("visual UTF-8 boundary must map: {error}"),
            };
        assert_eq!(roundtrip.offset, source.offset);
    }
    assert!(
        projection
            .visual_utf8_to_source_anchor(&document, VisualUtf8Offset::new(1), AnchorBias::After,)
            .is_err()
    );
}

#[test]
fn all_atx_heading_levels_hide_prefixes() {
    for level in 1..=6 {
        let source = format!("{} Title", "#".repeat(level));
        let document = DocumentBuffer::from_text(&source);
        let projection = must_project(&document);
        assert!(matches!(
            projection.blocks()[0].kind,
            RichBlockKind::Heading(_)
        ));
        assert_eq!(
            projection.blocks()[0].editability,
            Editability::LosslessEditable
        );
        assert_eq!(all_visual_text(&document, &projection), "Title");
        assert!(
            projection.blocks()[0]
                .visual_map
                .segments()
                .iter()
                .any(|segment| segment.kind() == VisualSegmentKind::HiddenMarker)
        );
    }
}

#[test]
fn indented_atx_heading_retains_exact_prefix_without_indentation() {
    let document = DocumentBuffer::from_text("  ## Title");
    let projection = must_project(&document);
    let block = &projection.blocks()[0];
    assert_eq!(block.heading_prefix_span(), Some(span(2, 4)));
    assert_eq!(block.heading_prefix_edit_span(), Some(span(2, 5)));
    assert_eq!(all_visual_text(&document, &projection), "Title");
}

#[test]
fn setext_and_closed_atx_headings_are_read_only_but_semantic() {
    for source in ["Title\n=====", "## Title ##"] {
        let document = DocumentBuffer::from_text(source);
        let projection = must_project(&document);
        assert!(matches!(
            projection.blocks()[0].kind,
            RichBlockKind::Heading(_)
        ));
        assert_eq!(
            projection.blocks()[0].editability,
            Editability::ReadOnlyStructured
        );
        assert_eq!(all_visual_text(&document, &projection), "Title");
    }
}

#[test]
fn entities_and_escapes_are_atomic_without_diff_mapping() {
    let document = DocumentBuffer::from_text("&amp; \\* &#x1F600;");
    let projection = must_project(&document);
    assert_eq!(all_visual_text(&document, &projection), "& * 😀");
    let atomic: Vec<_> = projection.blocks()[0]
        .visual_map
        .segments()
        .iter()
        .filter(|segment| segment.kind() == VisualSegmentKind::AtomicSemantic)
        .collect();
    assert_eq!(atomic.len(), 3);
    let emoji = atomic[2];
    let inside_surrogate = VisualUtf16Offset::new(emoji.visual_utf16_range().start().get() + 1);
    assert!(matches!(
        projection.blocks()[0]
            .visual_map
            .visual_utf16_to_source_anchor(&document, inside_surrogate, AnchorBias::After,),
        Err(VisualMapError::AtomicInterior { .. })
    ));
}

#[test]
fn inline_markers_hide_while_label_breaks_and_raw_source_remain_safe() {
    let source = "A *soft* [label](https://example.com)  \nnext <b>raw</b>";
    let document = DocumentBuffer::from_text(source);
    let projection = must_project(&document);
    let visual = all_visual_text(&document, &projection);
    assert!(visual.starts_with("A soft label\nnext"));
    assert!(visual.contains("<b>raw</b>"));
    assert!(!visual.contains("https://example.com"));
}

#[test]
fn hidden_marker_affinity_resolves_to_exact_source_edges() {
    let document = DocumentBuffer::from_text("## 标题");
    let projection = must_project(&document);
    let visual_start = VisualUtf16Offset::new(0);
    let before =
        match projection.visual_utf16_to_source_anchor(&document, visual_start, AnchorBias::Before)
        {
            Ok(anchor) => anchor,
            Err(error) => panic!("hidden before edge must map: {error}"),
        };
    let after = match projection.visual_utf16_to_source_anchor(
        &document,
        visual_start,
        AnchorBias::After,
    ) {
        Ok(anchor) => anchor,
        Err(error) => panic!("hidden after edge must map: {error}"),
    };
    assert_eq!(before.offset, Utf8Offset::new(0));
    assert_eq!(after.offset, Utf8Offset::new(3));
}

#[test]
fn collapsed_visual_ranges_choose_one_editable_side_of_hidden_markers() {
    let heading = DocumentBuffer::from_text("## Title");
    let heading_projection = must_project(&heading);
    let heading_caret = match heading_projection.visual_utf16_range_to_source(
        &heading,
        VisualRange::empty_at(VisualUtf16Offset::new(0)),
        AnchorBias::Before,
        AnchorBias::After,
    ) {
        Ok(selection) => selection,
        Err(error) => panic!("collapsed heading caret must map: {error}"),
    };
    assert!(heading_caret.is_collapsed());
    assert_eq!(heading_caret.head.offset, Utf8Offset::new(3));

    let inline = DocumentBuffer::from_text("*soft*");
    let inline_projection = must_project(&inline);
    for (visual, source) in [(0, 1), (4, 5)] {
        let caret = match inline_projection.visual_utf16_range_to_source(
            &inline,
            VisualRange::empty_at(VisualUtf16Offset::new(visual)),
            AnchorBias::Before,
            AnchorBias::After,
        ) {
            Ok(selection) => selection,
            Err(error) => panic!("collapsed inline caret must map: {error}"),
        };
        assert!(caret.is_collapsed());
        assert_eq!(caret.head.offset, Utf8Offset::new(source));
    }
}

#[test]
fn nested_zero_width_markers_resolve_across_the_complete_hidden_run() {
    let document = DocumentBuffer::from_text("***x***");
    let projection = must_project(&document);
    assert_eq!(all_visual_text(&document, &projection), "x");
    let map = &projection.blocks()[0].visual_map;
    let opening_before = match map.visual_utf16_to_source_anchor(
        &document,
        VisualUtf16Offset::new(0),
        AnchorBias::Before,
    ) {
        Ok(anchor) => anchor,
        Err(error) => panic!("nested opening marker must map before: {error}"),
    };
    let opening_after = match map.visual_utf16_to_source_anchor(
        &document,
        VisualUtf16Offset::new(0),
        AnchorBias::After,
    ) {
        Ok(anchor) => anchor,
        Err(error) => panic!("nested opening marker must map after: {error}"),
    };
    let closing_before = match map.visual_utf16_to_source_anchor(
        &document,
        VisualUtf16Offset::new(1),
        AnchorBias::Before,
    ) {
        Ok(anchor) => anchor,
        Err(error) => panic!("nested closing marker must map before: {error}"),
    };
    let closing_after = match map.visual_utf16_to_source_anchor(
        &document,
        VisualUtf16Offset::new(1),
        AnchorBias::After,
    ) {
        Ok(anchor) => anchor,
        Err(error) => panic!("nested closing marker must map after: {error}"),
    };
    assert_eq!(opening_before.offset, Utf8Offset::new(0));
    assert_eq!(opening_after.offset, Utf8Offset::new(3));
    assert_eq!(closing_before.offset, Utf8Offset::new(4));
    assert_eq!(closing_after.offset, Utf8Offset::new(7));
}

#[test]
fn block_separator_is_virtual_and_source_anchored() {
    let document = DocumentBuffer::from_text("one\n\ntwo");
    let projection = must_project(&document);
    assert_eq!(projection.blocks().len(), 2);
    assert_eq!(all_visual_text(&document, &projection), "one\ntwo");
    assert_eq!(
        projection.blocks()[0]
            .visual_map
            .segments()
            .last()
            .map(|segment| segment.kind()),
        Some(VisualSegmentKind::BlockSeparator)
    );
}

#[test]
fn bounded_text_query_reads_only_a_late_prefix_window() {
    let mut source = String::new();
    for index in 0..2_048 {
        source.push_str(&format!("paragraph-{index}\n\n"));
    }
    let document = DocumentBuffer::from_text(&source);
    let projection = must_project(&document);
    let target = 2_000;
    let prefix = match projection.visual_index().block(target) {
        Some(prefix) => prefix,
        None => panic!("late block prefix must exist"),
    };
    let range = match VisualRange::try_new(prefix.utf16_start(), prefix.utf16_end()) {
        Ok(range) => range,
        Err(error) => panic!("late prefix range must be ordered: {error}"),
    };
    assert_eq!(
        projection.text_for_visual_utf16_range(&document, range),
        Ok(format!("paragraph-{target}\n"))
    );
}

#[test]
fn trailing_line_endings_create_an_editable_terminal_eof_surface() {
    for line_ending in ["\n", "\r\n", "\r"] {
        let source = format!("alpha{line_ending}");
        let mut document = DocumentBuffer::from_text(&source);
        let projection = must_project(&document);
        let terminal = match projection.blocks().last() {
            Some(block) => block,
            None => panic!("terminal projection block must exist"),
        };
        assert_eq!(terminal.kind, RichBlockKind::SyntheticEmpty);
        assert_eq!(
            terminal.source_span,
            SourceSpan::empty_at(Utf8Offset::new(source.len()))
        );
        assert_eq!(all_visual_text(&document, &projection), "alpha\n");

        let visual_end = projection.visual_index().len_utf16().get();
        let outcome = crate::input::replace_committed(
            &mut document,
            &projection,
            Selection::collapsed_at(Utf8Offset::new(source.len()), AnchorBias::After),
            Some(visual_end..visual_end),
            "next",
            EditKind::Rich,
        );
        assert!(outcome.is_ok(), "EOF input after {line_ending:?} must work");
        assert_eq!(document.materialize_text(), format!("{source}next"));
    }
}

#[test]
fn newline_only_documents_retain_start_and_terminal_insertion_surfaces() {
    for source in ["\n", "\r\n", "\r"] {
        let document = DocumentBuffer::from_text(source);
        let projection = must_project(&document);
        assert_eq!(projection.blocks().len(), 2);
        assert!(
            projection
                .blocks()
                .iter()
                .all(|block| block.kind == RichBlockKind::SyntheticEmpty)
        );
        assert_eq!(all_visual_text(&document, &projection), "\n");
        assert_eq!(
            projection.blocks()[1].source_span,
            SourceSpan::empty_at(Utf8Offset::new(source.len()))
        );
    }
}

#[test]
fn reversed_source_selection_keeps_canonical_direction() {
    let document = DocumentBuffer::from_text("中文abc");
    let projection = must_project(&document);
    let selection = Selection::new(
        TextAnchor::after(Utf8Offset::new(document.len_bytes())),
        TextAnchor::before(Utf8Offset::new(0)),
    );
    let visual = match projection.source_selection_to_visual_utf16(&document, selection) {
        Ok(range) => range,
        Err(error) => panic!("reversed selection must map: {error}"),
    };
    assert_eq!(visual.start(), VisualUtf16Offset::new(0));
    assert_eq!(visual.end().get(), document.len_utf16());
    assert!(selection.is_reversed());
}

#[test]
fn stale_parse_is_rejected_before_projection() {
    let mut document = DocumentBuffer::from_text("old");
    let parsed = must_parse(&document);
    let selection = Selection::collapsed_at(Utf8Offset::new(3), AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(SourceSpan::empty_at(Utf8Offset::new(3)), "!")],
        selection,
        Selection::collapsed_at(Utf8Offset::new(4), AnchorBias::After),
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("test transaction must build: {error}"),
    };
    if let Err(error) = document.apply_transaction(transaction) {
        panic!("test transaction must apply: {error}");
    }
    assert!(matches!(
        RichProjection::build(&document, &parsed),
        Err(ProjectionError::RevisionMismatch { .. })
    ));
}

#[test]
fn single_identity_edit_patches_only_affected_block() {
    let mut document = DocumentBuffer::from_text("abc\n\ndef");
    let projection = must_project(&document);
    let edited = SourceSpan::empty_at(Utf8Offset::new(1));
    let before = Selection::collapsed_at(Utf8Offset::new(1), AnchorBias::After);
    let after = Selection::collapsed_at(Utf8Offset::new(2), AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(edited, "X")],
        before,
        after,
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("test transaction must build: {error}"),
    };
    let outcome = match document.apply_transaction(transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test transaction must apply: {error}"),
    };
    let updated = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
        Ok(OptimisticProjectionOutcome::Patched {
            projection,
            block_index,
        }) => {
            assert_eq!(block_index, 0);
            projection
        }
        Ok(other) => panic!("identity edit should patch, got {other:?}"),
        Err(error) => panic!("identity edit should reconcile: {error}"),
    };
    assert_eq!(all_visual_text(&document, &updated), "aXbc\ndef");
    assert_eq!(updated.revision(), document.revision());
}

#[test]
fn marker_edit_uses_safe_pending_reparse_fallback() {
    let mut document = DocumentBuffer::from_text("# title");
    let projection = must_project(&document);
    let edited = span(0, 1);
    let before = Selection::new(
        TextAnchor::before(edited.start()),
        TextAnchor::after(edited.end()),
    );
    let after = Selection::collapsed_at(Utf8Offset::new(2), AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(edited, "##")],
        before,
        after,
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("test transaction must build: {error}"),
    };
    let outcome = match document.apply_transaction(transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test transaction must apply: {error}"),
    };
    let updated = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
        Ok(OptimisticProjectionOutcome::PendingReparse { projection, .. }) => projection,
        Ok(other) => panic!("marker edit should await parse, got {other:?}"),
        Err(error) => panic!("marker fallback must build: {error}"),
    };
    assert_eq!(updated.blocks()[0].kind, RichBlockKind::PendingReparse);
    assert_eq!(all_visual_text(&document, &updated), "## title");
}

#[test]
fn visual_block_prefix_lookup_is_logarithmic_and_left_affine() {
    let index = match VisualDocumentIndex::try_from_block_lengths([
        (VisualUtf8Offset::new(3), VisualUtf16Offset::new(3)),
        (VisualUtf8Offset::new(4), VisualUtf16Offset::new(4)),
        (VisualUtf8Offset::new(2), VisualUtf16Offset::new(2)),
    ]) {
        Ok(index) => index,
        Err(error) => panic!("test index must build: {error}"),
    };
    assert_eq!(
        index
            .block_at_utf16(VisualUtf16Offset::new(3))
            .map(|prefix| prefix.block_index()),
        Some(0)
    );
    assert_eq!(
        index
            .block_at_utf16(VisualUtf16Offset::new(4))
            .map(|prefix| prefix.block_index()),
        Some(1)
    );
}

#[test]
fn empty_surface_accepts_first_optimistic_insertion() {
    let mut document = DocumentBuffer::new();
    let projection = must_project(&document);
    let edited = SourceSpan::empty_at(Utf8Offset::new(0));
    let before = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
    let after = Selection::collapsed_at(Utf8Offset::new(1), AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(edited, "a")],
        before,
        after,
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("test transaction must build: {error}"),
    };
    let outcome = match document.apply_transaction(transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("test transaction must apply: {error}"),
    };
    let updated = match apply_optimistic_edit(&projection, &document, edited, &outcome) {
        Ok(OptimisticProjectionOutcome::Patched { projection, .. }) => projection,
        Ok(other) => panic!("first insertion should patch: {other:?}"),
        Err(error) => panic!("first insertion should reconcile: {error}"),
    };
    assert_eq!(updated.blocks()[0].kind, RichBlockKind::Paragraph);
    assert_eq!(all_visual_text(&document, &updated), "a");
}

#[test]
fn exact_heading_triggers_apply_for_one_through_six_hashes_only() {
    for hash_count in 1..=7 {
        let mut document = DocumentBuffer::new();
        let initial = must_project(&document);
        let hashes = "#".repeat(hash_count);
        let hash_span = SourceSpan::empty_at(Utf8Offset::new(0));
        let hash_before = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
        let hash_after = Selection::collapsed_at(Utf8Offset::new(hashes.len()), AnchorBias::After);
        let hash_transaction = match EditTransaction::try_new(
            [TextEdit::new(hash_span, hashes.clone())],
            hash_before,
            hash_after,
            EditKind::Rich,
            document.revision(),
        ) {
            Ok(transaction) => transaction,
            Err(error) => panic!("hash transaction must build: {error}"),
        };
        let hash_outcome = match document.apply_transaction(hash_transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("hash transaction must apply: {error}"),
        };
        let hashes_projection =
            match apply_optimistic_edit(&initial, &document, hash_span, &hash_outcome) {
                Ok(outcome) => outcome.into_projection(),
                Err(error) => panic!("hash projection must update: {error}"),
            };

        let space_at = Utf8Offset::new(hashes.len());
        let space_span = SourceSpan::empty_at(space_at);
        let space_before = Selection::collapsed_at(space_at, AnchorBias::After);
        let caret = TextAnchor::after(Utf8Offset::new(hashes.len() + 1));
        let space_transaction = match EditTransaction::try_new(
            [TextEdit::new(space_span, " ")],
            space_before,
            Selection::collapsed(caret),
            EditKind::Rich,
            document.revision(),
        ) {
            Ok(transaction) => transaction,
            Err(error) => panic!("space transaction must build: {error}"),
        };
        let space_outcome = match document.apply_transaction(space_transaction) {
            Ok(outcome) => outcome,
            Err(error) => panic!("space transaction must apply: {error}"),
        };
        let paragraph = match apply_optimistic_edit(
            &hashes_projection,
            &document,
            space_span,
            &space_outcome,
        ) {
            Ok(outcome) => outcome.into_projection(),
            Err(error) => panic!("space projection must update: {error}"),
        };
        let triggered = match apply_heading_trigger(&paragraph, &document, caret) {
            Ok(result) => result,
            Err(error) => panic!("heading trigger must classify safely: {error}"),
        };

        if hash_count <= 6 {
            let Some(triggered) = triggered else {
                panic!("{hash_count} hashes must trigger a heading");
            };
            assert!(matches!(
                triggered.projection.blocks()[0].kind,
                RichBlockKind::Heading(_)
            ));
            assert_eq!(all_visual_text(&document, &triggered.projection), "");
        } else {
            assert!(triggered.is_none());
            assert_eq!(all_visual_text(&document, &paragraph), "####### ");
        }
    }
}

#[test]
fn ten_mib_identity_block_maps_by_span_and_uses_split_fallback() {
    const TEN_MIB: usize = 10 * 1024 * 1024;
    let text = "a".repeat(TEN_MIB);
    let document = DocumentBuffer::from_text(&text);
    let projection = must_project(&document);
    let block = &projection.blocks()[0];
    assert_eq!(block.visual_map.segments().len(), 1);
    assert_eq!(
        block.visual_map.segments()[0].kind(),
        VisualSegmentKind::EditableIdentity
    );
    let view = RichBlockViewModel::from_projection(0, block);
    assert_eq!(
        view.presentation,
        RichBlockPresentation::EditInSplitFallback
    );
    let middle = TextAnchor::after(Utf8Offset::new(TEN_MIB / 2));
    assert_eq!(
        projection.source_anchor_to_visual_utf16(&document, middle),
        Ok(VisualUtf16Offset::new(TEN_MIB / 2))
    );
}

#[test]
fn ten_mib_many_block_projection_and_viewport_plan_remain_bounded() {
    const TEN_MIB: usize = 10 * 1024 * 1024;
    const BLOCK_BYTES: usize = 1024;
    let mut unit = "x".repeat(BLOCK_BYTES - 2);
    unit.push_str("\n\n");
    let mut text = String::with_capacity(TEN_MIB);
    for _ in 0..(TEN_MIB / BLOCK_BYTES) {
        text.push_str(&unit);
    }
    assert_eq!(text.len(), TEN_MIB);

    let document = DocumentBuffer::from_text(&text);
    let projection = must_project(&document);
    assert!(projection.blocks().len() >= 10_000);
    let index = match crate::virtualization::BlockViewportIndex::with_estimate(
        projection.blocks().len(),
        crate::virtualization::DEFAULT_BLOCK_HEIGHT,
    ) {
        Ok(index) => index,
        Err(error) => panic!("many-block viewport must build: {error}"),
    };
    let plan = index.plan(index.total_height() / 2.0, 760.0, None);
    assert!(plan.indices().count() <= crate::virtualization::MAX_MOUNTED_BLOCKS);
    let middle = Utf8Offset::new(TEN_MIB / 2);
    assert!(projection.block_for_source(middle).is_some());
}

#[test]
fn accepted_reconciliation_retains_source_selection_and_scroll_identity() {
    let mut document = DocumentBuffer::from_text("one\n\ntwo");
    let current = must_project(&document);
    let inserted = "# new\n\n";
    let edited = SourceSpan::empty_at(Utf8Offset::new(0));
    let selection_before = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
    let selection_after =
        Selection::collapsed_at(Utf8Offset::new(inserted.len() + 1), AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(edited, inserted)],
        selection_before,
        selection_after,
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("reconciliation transaction must build: {error}"),
    };
    let outcome = match document.apply_transaction(transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("reconciliation transaction must apply: {error}"),
    };
    let parsed = must_parse(&document);
    let source_anchor = match outcome
        .anchor_transform()
        .transform_anchor(TextAnchor::after(Utf8Offset::new(5)))
    {
        Ok(anchor) => anchor,
        Err(error) => panic!("scroll anchor must transform: {error}"),
    };
    let reconciled = match reconcile_projection(
        &current,
        &document,
        &parsed,
        selection_after,
        Some(ProjectionScrollAnchor {
            source_anchor,
            visual_utf16_within_block: VisualUtf16Offset::new(1),
        }),
    ) {
        Ok(reconciled) => reconciled,
        Err(error) => panic!("matching parse must reconcile: {error}"),
    };
    assert_eq!(reconciled.projection.revision(), document.revision());
    assert_eq!(reconciled.selection, selection_after);
    assert!(reconciled.block_identity_changed);
    let Some(scroll) = reconciled.scroll_anchor else {
        panic!("source scroll anchor must survive reconciliation");
    };
    assert_eq!(
        reconciled
            .projection
            .source_anchor_to_visual_utf16(&document, source_anchor,),
        Ok(scroll.visual_utf16)
    );
}

#[test]
fn parse_failure_retains_last_good_and_ignores_stale_failure() {
    let mut document = DocumentBuffer::from_text("text");
    let current = must_project(&document);
    assert_eq!(
        retain_last_good_after_parse_failure(&current, document.revision()),
        ParseFailureDisposition::RetainLastGood {
            last_good_revision: document.revision(),
            failed_revision: document.revision(),
        }
    );

    let edited = SourceSpan::empty_at(Utf8Offset::new(4));
    let before = Selection::collapsed_at(Utf8Offset::new(4), AnchorBias::After);
    let after = Selection::collapsed_at(Utf8Offset::new(5), AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(edited, "!")],
        before,
        after,
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("parse-failure transaction must build: {error}"),
    };
    let outcome = match document.apply_transaction(transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("parse-failure transaction must apply: {error}"),
    };
    let updated = match apply_optimistic_edit(&current, &document, edited, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("parse-failure projection must update: {error}"),
    };
    assert_eq!(
        retain_last_good_after_parse_failure(&updated, current.revision()),
        ParseFailureDisposition::StaleIgnored
    );
}

#[test]
fn optimistic_edit_preserves_and_migrates_unaffected_semantic_regions() {
    let mut document = DocumentBuffer::from_text("lead ![alt](pic.png)\r\n\r\n- [x] task");
    let current = must_project(&document);
    assert!(!current.semantic_regions(0).unwrap_or_default().is_empty());
    let before_regions = current.semantic_regions(1).unwrap_or_default().to_vec();
    assert!(!before_regions.is_empty());

    let edited = SourceSpan::empty_at(Utf8Offset::new(0));
    let before = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
    let after = Selection::collapsed_at(Utf8Offset::new(2), AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(edited, "ZZ")],
        before,
        after,
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("semantic migration transaction must build: {error}"),
    };
    let outcome = match document.apply_transaction(transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("semantic migration transaction must apply: {error}"),
    };
    let projection = match apply_optimistic_edit(&current, &document, edited, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("semantic migration projection must update: {error}"),
    };

    assert!(
        projection
            .semantic_regions(0)
            .unwrap_or_default()
            .is_empty()
    );
    let after_regions = projection.semantic_regions(1).unwrap_or_default();
    assert_eq!(after_regions.len(), before_regions.len());
    for (before_region, after_region) in before_regions.iter().zip(after_regions) {
        assert_eq!(after_region.node_id, before_region.node_id);
        assert_eq!(after_region.kind, before_region.kind);
        assert_eq!(after_region.depth, before_region.depth);
        assert_eq!(after_region.visual_range, before_region.visual_range);
        assert_eq!(
            after_region.source_span.start().get(),
            before_region.source_span.start().get() + 2
        );
        assert_eq!(
            after_region.source_span.end().get(),
            before_region.source_span.end().get() + 2
        );
    }
}

#[test]
fn heading_trigger_clears_only_affected_block_semantics() {
    let mut document = DocumentBuffer::from_text("text\n\n- [x] task");
    let initial = must_project(&document);
    let list_regions = initial.semantic_regions(1).unwrap_or_default().to_vec();
    assert!(!list_regions.is_empty());

    let edited = SourceSpan::empty_at(Utf8Offset::new(0));
    let before = Selection::collapsed_at(Utf8Offset::new(0), AnchorBias::After);
    let after = Selection::collapsed_at(Utf8Offset::new(2), AnchorBias::After);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(edited, "# ")],
        before,
        after,
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("heading semantic transaction must build: {error}"),
    };
    let outcome = match document.apply_transaction(transaction) {
        Ok(outcome) => outcome,
        Err(error) => panic!("heading semantic transaction must apply: {error}"),
    };
    let optimistic = match apply_optimistic_edit(&initial, &document, edited, &outcome) {
        Ok(outcome) => outcome.into_projection(),
        Err(error) => panic!("heading semantic projection must update: {error}"),
    };
    let triggered = match apply_heading_trigger(
        &optimistic,
        &document,
        TextAnchor::after(Utf8Offset::new(2)),
    ) {
        Ok(Some(triggered)) => triggered,
        Ok(None) => panic!("exact heading trigger must apply"),
        Err(error) => panic!("heading trigger must preserve unrelated semantics: {error}"),
    };

    assert!(matches!(
        triggered.projection.blocks()[0].kind,
        RichBlockKind::Heading(umark_render_model::HeadingLevel::H1)
    ));
    assert!(
        triggered
            .projection
            .semantic_regions(0)
            .unwrap_or_default()
            .is_empty()
    );
    let migrated = triggered.projection.semantic_regions(1).unwrap_or_default();
    assert_eq!(migrated.len(), list_regions.len());
    for (before_region, after_region) in list_regions.iter().zip(migrated) {
        assert_eq!(after_region.kind, before_region.kind);
        assert_eq!(
            after_region.source_span.start().get(),
            before_region.source_span.start().get() + 2
        );
        assert_eq!(
            after_region.source_span.end().get(),
            before_region.source_span.end().get() + 2
        );
    }
}

#[test]
fn exact_lists_project_markers_tasks_nesting_and_tightness() {
    let document = DocumentBuffer::from_text(
        "- [x] first\n  - nested\n\n- second paragraph\n\n  continuation",
    );
    let projection = must_project(&document);
    let block = &projection.blocks()[0];
    assert!(matches!(
        block.kind,
        RichBlockKind::List {
            kind: umark_render_model::ListKind::Bullet,
            tight: false
        }
    ));
    assert!(block.permits_identity_editing());
    let visual = block_visual_text(&document, &projection, 0);
    assert!(visual.contains("• ☑ first"));
    assert!(visual.contains("\n  • nested"));
    assert!(!visual.contains("[x]"));

    let regions = projection.semantic_regions(0).unwrap_or_default();
    assert_eq!(
        regions
            .iter()
            .filter(|region| matches!(region.kind, RichSemanticRegionKind::BulletMarker))
            .count(),
        3
    );
    assert!(regions.iter().any(|region| matches!(
        region.kind,
        RichSemanticRegionKind::TaskCheckbox(umark_render_model::TaskState::Checked)
    )));
    assert!(regions.iter().any(|region| {
        matches!(region.kind, RichSemanticRegionKind::List { .. }) && region.depth > 0
    }));
    assert!(
        regions
            .iter()
            .filter(|region| matches!(region.kind, RichSemanticRegionKind::ListItem { .. }))
            .count()
            >= 3
    );
    assert!(
        block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::TaskCheckbox)
    );
}

#[test]
fn ordered_list_uses_exact_number_and_marker_is_atomic() {
    let document = DocumentBuffer::from_text("23) 中文 😀");
    let projection = must_project(&document);
    assert!(matches!(
        projection.blocks()[0].kind,
        RichBlockKind::List {
            kind: umark_render_model::ListKind::Ordered { start: 23 },
            tight: true
        }
    ));
    assert_eq!(block_visual_text(&document, &projection, 0), "23) 中文 😀");
    let map = &projection.blocks()[0].visual_map;
    assert!(matches!(
        map.visual_utf16_to_source_anchor(&document, VisualUtf16Offset::new(1), AnchorBias::After,),
        Err(VisualMapError::AtomicInterior { .. })
    ));
}

#[test]
fn every_list_marker_spelling_and_task_state_keeps_exact_source() {
    for marker in ["-", "*", "+"] {
        let source = format!("{marker} item");
        let document = DocumentBuffer::from_text(&source);
        let projection = must_project(&document);
        assert_eq!(block_visual_text(&document, &projection, 0), "• item");
        assert_eq!(document.snapshot().materialize_text(), source);
    }
    for marker in ["7.", "7)"] {
        let source = format!("{marker} item");
        let document = DocumentBuffer::from_text(&source);
        let projection = must_project(&document);
        assert_eq!(
            block_visual_text(&document, &projection, 0),
            format!("{marker} item")
        );
        assert_eq!(document.snapshot().materialize_text(), source);
    }
    for (checkbox, glyph, state) in [
        ("[ ]", "☐", umark_render_model::TaskState::Unchecked),
        ("[x]", "☑", umark_render_model::TaskState::Checked),
        ("[X]", "☑", umark_render_model::TaskState::Checked),
    ] {
        let source = format!("- {checkbox} task");
        let document = DocumentBuffer::from_text(&source);
        let projection = must_project(&document);
        assert_eq!(
            block_visual_text(&document, &projection, 0),
            format!("• {glyph} task")
        );
        assert!(projection.semantic_regions(0).unwrap_or_default().iter().any(
            |region| matches!(region.kind, RichSemanticRegionKind::TaskCheckbox(value) if value == state)
        ));
        assert_eq!(document.snapshot().materialize_text(), source);
    }
}

#[test]
fn exact_nested_quotes_hide_markers_and_retain_editable_text() {
    let document = DocumentBuffer::from_text("> > first\n> > second");
    let projection = must_project(&document);
    let block = &projection.blocks()[0];
    assert_eq!(block.kind, RichBlockKind::BlockQuote);
    assert!(block.permits_identity_editing());
    let visual = block_visual_text(&document, &projection, 0);
    assert_eq!(visual, "││first\n││second");
    assert!(!visual.contains('>'));
    let quotes = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .filter(|region| matches!(region.kind, RichSemanticRegionKind::BlockQuote))
        .collect::<Vec<_>>();
    assert_eq!(quotes.len(), 2);
    assert!(quotes.iter().any(|region| region.depth == 1));
}

#[test]
fn quote_line_endings_and_next_markers_are_never_editable_identity() {
    let source = "> a\r\n> b\r\n";
    let document = DocumentBuffer::from_text(source);
    let projection = must_project(&document);
    let block = &projection.blocks()[0];
    assert_eq!(block.kind, RichBlockKind::BlockQuote);
    assert_eq!(block_visual_text(&document, &projection, 0), "│a\r\n│b");
    for segment in block.visual_map.segments() {
        let crate::projection_map::VisualSource::Span(source_span) = segment.source() else {
            continue;
        };
        let source_text = match document.slice_to_string(source_span) {
            Ok(text) => text,
            Err(error) => panic!("quote segment source must materialize: {error}"),
        };
        if source_text.contains('\r') || source_text.contains('\n') {
            assert_eq!(segment.kind(), VisualSegmentKind::SyntheticReadOnly);
        }
        if segment.kind() == VisualSegmentKind::EditableIdentity {
            assert!(!source_text.contains('>'));
        }
    }
    assert_eq!(document.snapshot().materialize_text(), source);
}

#[test]
fn lazy_quote_fails_closed_as_one_read_only_top_level_block() {
    let document = DocumentBuffer::from_text("> first\nlazy continuation\n");
    let projection = must_project(&document);
    assert_eq!(
        projection.blocks()[0].kind,
        RichBlockKind::ReadOnlyStructured
    );
    assert!(!projection.blocks()[0].permits_identity_editing());
    assert!(
        projection
            .semantic_regions(0)
            .unwrap_or_default()
            .is_empty()
    );
}

#[test]
fn closed_exact_fence_hides_chrome_and_exposes_only_code_identity() {
    let document = DocumentBuffer::from_text("```rust extra\nlet x = \"中文 😀\";\n```\n");
    let projection = must_project(&document);
    let block = &projection.blocks()[0];
    assert_eq!(block.kind, RichBlockKind::FencedCode);
    assert!(block.permits_identity_editing());
    assert_eq!(
        block_visual_text(&document, &projection, 0),
        "let x = \"中文 😀\";\n"
    );
    assert!(block.visual_map.segments().iter().any(|segment| {
        segment.kind() == VisualSegmentKind::HiddenMarker
            && segment.marker_kind() == Some(umark_markdown::MarkerKind::CodeFenceOpen)
    }));
    assert!(
        block
            .style_runs
            .iter()
            .any(|run| run.kind == RichStyleKind::CodeBlock)
    );
    let region = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .find_map(|region| match &region.kind {
            RichSemanticRegionKind::FencedCode(code) => Some(code),
            _ => None,
        })
        .unwrap_or_else(|| panic!("closed code must expose a semantic descriptor"));
    assert_eq!(
        region.language.as_ref().map(|value| value.as_str()),
        Some("rust")
    );
    assert_eq!(region.info.as_str(), "rust extra");
    let info_region = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .find(|region| matches!(region.kind, RichSemanticRegionKind::FencedCodeInfo(_)))
        .unwrap_or_else(|| panic!("code info must have a badge presentation anchor"));
    assert!(info_region.visual_range.is_empty());
}

#[test]
fn indented_unclosed_crlf_and_unsupported_code_fail_closed() {
    for (source, expected_label) in [
        ("    indented\n", "Indented Code"),
        ("```rust\nunclosed\n", "Unclosed Fenced Code"),
        ("```mermaid\ngraph TD\n```\n", "Mermaid"),
    ] {
        let document = DocumentBuffer::from_text(source);
        let projection = must_project(&document);
        assert!(
            !projection.blocks()[0].permits_identity_editing(),
            "{source:?}"
        );
        assert!(!matches!(
            projection.blocks()[0].kind,
            RichBlockKind::FencedCode
        ));
        assert!(
            projection.blocks()[0]
                .visual_map
                .segments()
                .iter()
                .all(|segment| segment.kind() != VisualSegmentKind::EditableIdentity)
        );
        let raw = projection
            .semantic_regions(0)
            .unwrap_or_default()
            .iter()
            .find_map(|region| match &region.kind {
                RichSemanticRegionKind::Raw(raw) => Some(raw),
                _ => None,
            })
            .unwrap_or_else(|| panic!("inert code must use the actual Raw presentation lane"));
        assert_eq!(raw.label.as_str(), expected_label);
        assert!(raw.excerpt.as_str().len() <= crate::semantic_projection::MAX_RAW_EXCERPT_BYTES);
        assert_eq!(document.snapshot().materialize_text(), source);
    }
}

#[test]
fn exact_crlf_and_nul_code_literal_bytes_are_preserved() {
    for source in ["```\r\na\0b\r\n```\r\n", "~~~\n中文 😀\0\n~~~"] {
        let document = DocumentBuffer::from_text(source);
        let projection = must_project(&document);
        if projection.blocks()[0].kind == RichBlockKind::FencedCode {
            let visual = block_visual_text(&document, &projection, 0);
            assert!(visual.contains("a\0b") || visual.contains("中文 😀\0"));
            assert!(projection.blocks()[0].permits_identity_editing());
        } else {
            assert!(!projection.blocks()[0].permits_identity_editing());
        }
        assert_eq!(document.snapshot().materialize_text(), source);
    }
}

#[test]
fn thematic_break_is_one_atomic_read_only_semantic_region() {
    let document = DocumentBuffer::from_text("* * *\n");
    let projection = must_project(&document);
    let block = &projection.blocks()[0];
    assert_eq!(block.kind, RichBlockKind::ThematicBreak);
    assert!(!block.permits_identity_editing());
    assert_eq!(block_visual_text(&document, &projection, 0), "────────");
    assert!(
        block
            .visual_map
            .segments()
            .iter()
            .any(|segment| segment.kind() == VisualSegmentKind::AtomicSemantic)
    );
    assert!(
        projection
            .semantic_regions(0)
            .unwrap_or_default()
            .iter()
            .any(|region| matches!(region.kind, RichSemanticRegionKind::ThematicBreak))
    );
}

#[test]
fn table_is_bounded_rectangular_atomic_and_alignment_aware() {
    let document = DocumentBuffer::from_text(
        "| Name | Value |\n| :--- | ---: |\n| 中文 | 42 |\n| emoji | 😀 |",
    );
    let projection = must_project(&document);
    let block = &projection.blocks()[0];
    assert_eq!(block.kind, RichBlockKind::Table);
    assert!(!block.permits_identity_editing());
    assert_eq!(
        block_visual_text(&document, &projection, 0),
        "Name\tValue\n中文\t42\nemoji\t😀"
    );
    let cells = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .filter_map(|region| match &region.kind {
            RichSemanticRegionKind::TableCell(cell) => Some(cell),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(cells.len(), 6);
    assert_eq!(cells[0].alignment, umark_render_model::TableAlignment::Left);
    assert_eq!(
        cells[1].alignment,
        umark_render_model::TableAlignment::Right
    );
    let first_atomic = block
        .visual_map
        .segments()
        .iter()
        .find(|segment| segment.kind() == VisualSegmentKind::AtomicSemantic)
        .unwrap_or_else(|| panic!("table must expose atomic cells"));
    let interior = VisualUtf16Offset::new(first_atomic.visual_utf16_range().start().get() + 1);
    assert!(matches!(
        block
            .visual_map
            .visual_utf16_to_source_anchor(&document, interior, AnchorBias::After),
        Err(VisualMapError::AtomicInterior { .. })
    ));
    let first_cell_region = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .find(|region| matches!(region.kind, RichSemanticRegionKind::TableCell(_)))
        .unwrap_or_else(|| panic!("table must expose its first cell region"));
    assert_eq!(
        first_cell_region.visual_range.start(),
        VisualUtf8Offset::new(0)
    );
}

#[test]
fn overwide_table_falls_back_as_one_read_only_source_block() {
    let columns = crate::semantic_projection::MAX_TABLE_COLUMNS + 1;
    let header = (0..columns)
        .map(|index| format!("h{index}"))
        .collect::<Vec<_>>();
    let mut source = format!("| {} |\n", header.join(" | "));
    source.push_str(&format!("| {} |\n", vec!["---"; columns].join(" | ")));
    source.push_str(&format!("| {} |", vec!["x"; columns].join(" | ")));
    let document = DocumentBuffer::from_text(&source);
    let projection = must_project(&document);
    assert_eq!(
        projection.blocks()[0].kind,
        RichBlockKind::ReadOnlyStructured
    );
    assert!(
        projection
            .semantic_regions(0)
            .unwrap_or_default()
            .is_empty()
    );
    assert_eq!(document.snapshot().materialize_text(), source);
}

#[test]
fn table_cell_text_over_descriptor_limit_falls_back_without_truncation() {
    let cell = "x".repeat(crate::semantic_projection::MAX_SEMANTIC_LABEL_BYTES + 1);
    let source = format!("| value |\n| --- |\n| {cell} |");
    let document = DocumentBuffer::from_text(&source);
    let projection = must_project(&document);
    assert_eq!(
        projection.blocks()[0].kind,
        RichBlockKind::ReadOnlyStructured
    );
    assert!(
        projection
            .semantic_regions(0)
            .unwrap_or_default()
            .is_empty()
    );
    assert_eq!(document.snapshot().materialize_text(), source);
}

#[test]
fn raw_html_frontmatter_and_unsupported_source_stay_inert_and_bounded() {
    let html = DocumentBuffer::from_text("<div onclick=\"bad()\">raw</div>\n");
    let html_projection = must_project(&html);
    assert_eq!(
        html_projection.blocks()[0].kind,
        RichBlockKind::Raw(umark_render_model::RawBlockKind::Html)
    );
    assert_eq!(
        block_visual_text(&html, &html_projection, 0),
        "HTML\n<div onclick=\"bad()\">raw</div>"
    );
    assert!(
        html_projection.blocks()[0]
            .visual_map
            .segments()
            .iter()
            .all(|segment| segment.kind() != VisualSegmentKind::EditableIdentity)
    );
    let raw_view = RichBlockViewModel::from_rich_projection(0, &html_projection)
        .unwrap_or_else(|| panic!("raw block must have a view model"));
    assert_eq!(raw_view.interaction, RichBlockInteraction::EditInSplit);

    let frontmatter = DocumentBuffer::from_text("---\ntitle: Umark\n---\n\nbody");
    let frontmatter_projection = must_project(&frontmatter);
    assert_eq!(
        frontmatter_projection.blocks()[0].kind,
        RichBlockKind::Raw(umark_render_model::RawBlockKind::FrontMatter)
    );
    assert_eq!(
        block_visual_text(&frontmatter, &frontmatter_projection, 0),
        "Front Matter"
    );

    let unsupported = DocumentBuffer::from_text("```mermaid\ngraph TD\n```\n");
    let unsupported_projection = must_project(&unsupported);
    assert_eq!(
        unsupported_projection.blocks()[0].kind,
        RichBlockKind::Raw(umark_render_model::RawBlockKind::Mermaid)
    );
    assert!(block_visual_text(&unsupported, &unsupported_projection, 0).starts_with("Mermaid\n"));
    assert!(!unsupported_projection.blocks()[0].permits_identity_editing());
}

#[test]
fn image_is_one_atomic_placeholder_with_local_only_resource_descriptor() {
    let document = DocumentBuffer::from_text("before ![替代 😀](images/pic.png \"title\") after");
    let projection = must_project(&document);
    assert_eq!(
        block_visual_text(&document, &projection, 0),
        "before Image: 替代 😀 after"
    );
    let images = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .filter_map(|region| match &region.kind {
            RichSemanticRegionKind::Image(image) => Some((region, image)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].1.resource, ImageResourceKind::LocalRelative);
    assert_eq!(images[0].1.destination.as_str(), "images/pic.png");
    assert_eq!(images[0].1.alt.as_str(), "替代 😀");
    assert_eq!(
        projection
            .semantic_region_at_source(0, images[0].0.source_span.start())
            .map(|region| region.node_id),
        Some(images[0].0.node_id)
    );
    assert!(
        projection
            .semantic_region_at_source(0, images[0].0.source_span.end())
            .is_none()
    );
    let atomic = projection.blocks()[0]
        .visual_map
        .segments()
        .iter()
        .find(|segment| segment.kind() == VisualSegmentKind::AtomicSemantic)
        .unwrap_or_else(|| panic!("image placeholder must be atomic"));
    let interior = VisualUtf16Offset::new(atomic.visual_utf16_range().start().get() + 1);
    assert!(matches!(
        projection.blocks()[0]
            .visual_map
            .visual_utf16_to_source_anchor(&document, interior, AnchorBias::After),
        Err(VisualMapError::AtomicInterior { .. })
    ));
}

#[test]
fn remote_image_is_described_but_never_loaded_by_projection() {
    let document = DocumentBuffer::from_text("![remote](https://example.com/image.png)");
    let projection = must_project(&document);
    let resource = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .find_map(|region| match &region.kind {
            RichSemanticRegionKind::Image(image) => Some(image.resource),
            _ => None,
        });
    assert_eq!(resource, Some(ImageResourceKind::Remote));
}

#[test]
fn temporary_image_uses_the_application_resource_lane_not_a_network_lane() {
    let document =
        DocumentBuffer::from_text("![temp](umark-temp-asset://aaaaaaaaaaaaaaaa/1111111111111111)");
    let projection = must_project(&document);
    let resource = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .find_map(|region| match &region.kind {
            RichSemanticRegionKind::Image(image) => Some(image.resource),
            _ => None,
        });
    assert_eq!(resource, Some(ImageResourceKind::Temporary));
}

#[test]
fn giant_structured_source_routes_to_split_without_copying_for_view_planning() {
    let mut source = String::from("<pre>\n");
    source.extend(core::iter::repeat_n(
        'x',
        crate::block_view::GIANT_RICH_BLOCK_UTF8_BYTES + 1,
    ));
    source.push_str("\n</pre>\n");
    let document = DocumentBuffer::from_text(&source);
    let projection = must_project(&document);
    let view = RichBlockViewModel::from_rich_projection(0, &projection)
        .unwrap_or_else(|| panic!("giant raw block must have a view model"));
    assert_eq!(
        view.presentation,
        RichBlockPresentation::EditInSplitFallback
    );
    assert_eq!(view.interaction, RichBlockInteraction::EditInSplit);
    let excerpt = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .find_map(|region| match &region.kind {
            RichSemanticRegionKind::Raw(raw) => Some(&raw.excerpt),
            _ => None,
        })
        .unwrap_or_else(|| panic!("raw block must expose a bounded excerpt"));
    assert!(excerpt.as_str().len() <= crate::semantic_projection::MAX_RAW_EXCERPT_BYTES);
    assert!(excerpt.is_truncated());
}
