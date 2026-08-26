use umark_test_support::performance::{MIB, normal_markdown_with_seed};

use crate::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, LineIndex, Selection, SourceSpan,
    TextAnchor, TextEdit, TransactionGroup, Utf8Offset,
};

const DEFAULT_SOAK_SEED: u64 = 0x554d_4152_4b14_0003;
const EDIT_GROUP: TransactionGroup = TransactionGroup::new(0x140c_0001);

#[derive(Clone, Copy)]
struct SoakCase {
    bytes: usize,
    quick_operations: usize,
    full_operations: usize,
}

fn soak_seed() -> u64 {
    std::env::var("UMARK_SOAK_SEED")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_SOAK_SEED)
}

fn requested_operations(case: SoakCase) -> usize {
    match std::env::var("UMARK_SOAK_MODE").as_deref() {
        Ok("full") => case.full_operations,
        _ => case.quick_operations,
    }
}

fn next_random(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn collapsed(offset: usize) -> Selection {
    Selection::collapsed_at(Utf8Offset::new(offset), AnchorBias::After)
}

fn assert_exact_text(actual: &str, expected: &str, seed: u64, stage: &str) {
    assert!(
        actual == expected,
        "seed={seed} stage={stage} exact text mismatch: actual_bytes={} expected_bytes={}",
        actual.len(),
        expected.len()
    );
}

fn run_edit_soak(case: SoakCase) {
    let seed = soak_seed();
    let operations = requested_operations(case);
    let initial = normal_markdown_with_seed(case.bytes, seed);
    let mut document = DocumentBuffer::from_text(&initial);
    let mut random = seed;
    let mut anchors = [
        TextAnchor::before(Utf8Offset::new(0)),
        TextAnchor::after(Utf8Offset::new(case.bytes / 3)),
        TextAnchor::before(Utf8Offset::new(case.bytes / 2)),
        TextAnchor::after(Utf8Offset::new(case.bytes)),
    ];

    for operation in 0..operations {
        // Undo/redo is part of the generated sequence, but deliberately sparse:
        // replaying a growing grouped history on every random branch would test
        // Rope copying rather than ordinary editing.
        if operation > 0 && operation % 997 == 0 {
            let before_replay = document.materialize_text();
            let undone = document
                .undo()
                .unwrap_or_else(|error| {
                    panic!("seed={seed} operation={operation} undo failed: {error}")
                })
                .unwrap_or_else(|| panic!("seed={seed} operation={operation}: empty undo"));
            for anchor in &mut anchors {
                *anchor = undone
                    .anchor_transform()
                    .transform_anchor(*anchor)
                    .unwrap_or_else(|error| {
                        panic!("seed={seed} operation={operation} undo anchor: {error}")
                    });
            }
            assert!(
                document.materialize_text() != before_replay,
                "seed={seed} operation={operation}: undo did not change text"
            );
            let redone = document
                .redo()
                .unwrap_or_else(|error| {
                    panic!("seed={seed} operation={operation} redo failed: {error}")
                })
                .unwrap_or_else(|| panic!("seed={seed} operation={operation}: empty redo"));
            for anchor in &mut anchors {
                *anchor = redone
                    .anchor_transform()
                    .transform_anchor(*anchor)
                    .unwrap_or_else(|error| {
                        panic!("seed={seed} operation={operation} redo anchor: {error}")
                    });
                assert!(anchor.offset.get() <= document.len_bytes());
            }
            let after_replay = document.materialize_text();
            assert_exact_text(
                &after_replay,
                &before_replay,
                seed,
                "intermediate undo/redo",
            );
            continue;
        }

        let line_count = document.len_lines();
        let line = usize::try_from(next_random(&mut random)).unwrap_or(usize::MAX) % line_count;
        let line_span = document
            .line_content_span(LineIndex::new(line))
            .unwrap_or_else(|error| {
                panic!("seed={seed} operation={operation} line lookup failed: {error}")
            });
        let start = line_span.start().get();
        let line_text = document.slice_to_string(line_span).unwrap_or_else(|error| {
            panic!("seed={seed} operation={operation} line slice failed: {error}")
        });
        let first_char_bytes = line_text.chars().next().map_or(0, char::len_utf8);
        let variant = usize::try_from(next_random(&mut random)).unwrap_or(0) % 10;
        let (end, replacement, kind) = match variant {
            0 => (start, "x".to_owned(), EditKind::Insert),
            1 => (
                start.saturating_add(first_char_bytes),
                String::new(),
                EditKind::Delete,
            ),
            2 => (
                start.saturating_add(first_char_bytes),
                "R".to_owned(),
                EditKind::Replace,
            ),
            3 => (
                start.saturating_add(first_char_bytes),
                "selection 中文".to_owned(),
                EditKind::Replace,
            ),
            4 => (start, "中文".to_owned(), EditKind::Insert),
            5 => (start, "😀".to_owned(), EditKind::Insert),
            6 => (start, "\r\n".to_owned(), EditKind::Insert),
            7 => (start, "# ".to_owned(), EditKind::Format),
            8 => (start, "**format** ".to_owned(), EditKind::Format),
            _ => (start, "- ".to_owned(), EditKind::Format),
        };
        let replaced = SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end))
            .unwrap_or_else(|error| {
                panic!("seed={seed} operation={operation} span failed: {error}")
            });
        let selection_before = if variant == 3 {
            Selection::new(
                TextAnchor::after(Utf8Offset::new(end)),
                TextAnchor::before(Utf8Offset::new(start)),
            )
        } else {
            collapsed(start)
        };
        let selection_after = collapsed(start.saturating_add(replacement.len()));
        let transaction = EditTransaction::try_new(
            [TextEdit::new(replaced, replacement)],
            selection_before,
            selection_after,
            kind,
            document.revision(),
        )
        .unwrap_or_else(|error| {
            panic!("seed={seed} operation={operation} transaction failed: {error}")
        })
        .with_group(EDIT_GROUP);
        let outcome = document
            .apply_transaction(transaction)
            .unwrap_or_else(|error| panic!("seed={seed} operation={operation}: {error}"));

        for anchor in &mut anchors {
            *anchor = outcome
                .anchor_transform()
                .transform_anchor(*anchor)
                .unwrap_or_else(|error| panic!("seed={seed} operation={operation}: {error}"));
            assert!(anchor.offset.get() <= document.len_bytes());
            document
                .chunk_at_utf8(anchor.offset)
                .unwrap_or_else(|error| panic!("seed={seed} operation={operation}: {error}"));
        }
        assert!(selection_after.head.offset.get() <= document.len_bytes());
    }

    let final_text = document.materialize_text();
    assert_ne!(final_text, initial, "soak must exercise changed bytes");
    let undo_units = document.undo_history().undo_len();
    assert!(undo_units > 0);
    while document.can_undo() {
        let outcome = document
            .undo()
            .unwrap_or_else(|error| panic!("seed={seed} final undo failed: {error}"));
        assert!(outcome.is_some(), "seed={seed}: final undo was empty");
    }
    let after_undo = document.materialize_text();
    assert_exact_text(&after_undo, &initial, seed, "final undo");
    let mut redo_units = 0usize;
    while document.can_redo() {
        let outcome = document
            .redo()
            .unwrap_or_else(|error| panic!("seed={seed} final redo failed: {error}"));
        assert!(outcome.is_some(), "seed={seed}: final redo was empty");
        redo_units += 1;
    }
    assert_eq!(redo_units, undo_units);
    let after_redo = document.materialize_text();
    assert_exact_text(&after_redo, &final_text, seed, "final redo");

    eprintln!(
        "EditSoakF1 seed={seed} bytes={} operations={operations} undo=exact redo=exact",
        case.bytes
    );
}

#[test]
#[ignore = "run through scripts/run-stability-soak.sh"]
fn deterministic_edit_soak_1_mib() {
    run_edit_soak(SoakCase {
        bytes: MIB,
        quick_operations: 1_000,
        full_operations: 10_000,
    });
}

#[test]
#[ignore = "run through scripts/run-stability-soak.sh"]
fn deterministic_edit_soak_10_mib() {
    run_edit_soak(SoakCase {
        bytes: 10 * MIB,
        quick_operations: 200,
        full_operations: 2_000,
    });
}
