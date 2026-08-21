use quickcheck::{Arbitrary, Gen, QuickCheck, TestResult};

use crate::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection, SourceSpan, TextAnchor,
    TextEdit, TransientEdit, Utf8Offset,
};

const PROPERTY_CASES: u64 = 256;
const PROPERTY_MAX_CASES: u64 = 2_048;
const PROPERTY_SIZE: usize = 24;

#[derive(Clone, Debug)]
struct PropertyInput {
    source_atoms: Vec<u8>,
    first_atoms: Vec<u8>,
    second_atoms: Vec<u8>,
    coordinates: [usize; 6],
    flags: u8,
}

impl Arbitrary for PropertyInput {
    fn arbitrary(generator: &mut Gen) -> Self {
        let mut source_atoms = Vec::<u8>::arbitrary(generator);
        let mut first_atoms = Vec::<u8>::arbitrary(generator);
        let mut second_atoms = Vec::<u8>::arbitrary(generator);
        source_atoms.truncate(18);
        first_atoms.truncate(8);
        second_atoms.truncate(8);

        Self {
            source_atoms,
            first_atoms,
            second_atoms,
            coordinates: [
                usize::arbitrary(generator),
                usize::arbitrary(generator),
                usize::arbitrary(generator),
                usize::arbitrary(generator),
                usize::arbitrary(generator),
                usize::arbitrary(generator),
            ],
            flags: u8::arbitrary(generator),
        }
    }

    fn shrink(&self) -> Box<dyn Iterator<Item = Self>> {
        let mut candidates = Vec::new();
        if !self.source_atoms.is_empty() {
            let mut shorter = self.clone();
            shorter.source_atoms.truncate(self.source_atoms.len() / 2);
            candidates.push(shorter);
        }
        if !self.first_atoms.is_empty() {
            let mut shorter = self.clone();
            shorter.first_atoms.truncate(self.first_atoms.len() / 2);
            candidates.push(shorter);
        }
        if !self.second_atoms.is_empty() {
            let mut shorter = self.clone();
            shorter.second_atoms.truncate(self.second_atoms.len() / 2);
            candidates.push(shorter);
        }
        if self.coordinates.iter().any(|coordinate| *coordinate != 0) {
            let mut smaller = self.clone();
            for coordinate in &mut smaller.coordinates {
                *coordinate /= 2;
            }
            candidates.push(smaller);
        }
        Box::new(candidates.into_iter())
    }
}

fn render(atoms: &[u8]) -> String {
    const ALPHABET: [&str; 12] = [
        "a", "b", "中", "文", "😀", "é", "e\u{301}", " ", "\n", "\r\n", "\r", "🇨🇳",
    ];

    let mut text = String::new();
    for atom in atoms {
        text.push_str(ALPHABET[usize::from(*atom) % ALPHABET.len()]);
    }
    text
}

fn boundaries(text: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(offset, _)| offset)
        .chain(core::iter::once(text.len()))
        .collect()
}

fn span(start: usize, end: usize) -> Option<SourceSpan> {
    SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)).ok()
}

fn anchor(offset: usize, after: bool) -> TextAnchor {
    let bias = if after {
        AnchorBias::After
    } else {
        AnchorBias::Before
    };
    TextAnchor::new(Utf8Offset::new(offset), bias)
}

fn transformed_selection(
    selection: Selection,
    replaced: SourceSpan,
    replacement_len: usize,
) -> Option<Selection> {
    let anchor = selection
        .anchor
        .transformed_by(replaced, replacement_len)
        .ok()?;
    let head = selection
        .head
        .transformed_by(replaced, replacement_len)
        .ok()?;
    Some(Selection::new(anchor, head))
}

fn single_transaction_roundtrips(input: PropertyInput) -> TestResult {
    let source = render(&input.source_atoms);
    let source_boundaries = boundaries(&source);
    let first = input.coordinates[0] % source_boundaries.len();
    let second = input.coordinates[1] % source_boundaries.len();
    let (start_index, end_index) = if first <= second {
        (first, second)
    } else {
        (second, first)
    };
    let start = source_boundaries[start_index];
    let end = source_boundaries[end_index];
    let Some(replaced) = span(start, end) else {
        return TestResult::failed();
    };
    let mut replacement = render(&input.first_atoms);
    if source.get(start..end) == Some(replacement.as_str()) {
        replacement.push('x');
    }

    let anchor_offset = source_boundaries[input.coordinates[2] % source_boundaries.len()];
    let head_offset = source_boundaries[input.coordinates[3] % source_boundaries.len()];
    let selection_before = Selection::new(
        anchor(anchor_offset, input.flags & 1 != 0),
        anchor(head_offset, input.flags & 2 != 0),
    );
    let Some(selection_after) =
        transformed_selection(selection_before, replaced, replacement.len())
    else {
        return TestResult::failed();
    };
    let external = anchor(
        source_boundaries[input.coordinates[4] % source_boundaries.len()],
        input.flags & 4 != 0,
    );

    let mut expected = source.clone();
    expected.replace_range(start..end, &replacement);
    let mut buffer = DocumentBuffer::from_text(&source);
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(replaced, replacement)],
        selection_before,
        selection_after,
        EditKind::Replace,
        buffer.revision(),
    ) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    let applied = match buffer.apply_transaction(transaction) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    let migrated = match applied.anchor_transform().transform_anchor(external) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    if buffer.materialize_text() != expected
        || migrated.offset.get() > expected.len()
        || !expected.is_char_boundary(migrated.offset.get())
        || !applied.should_parse()
        || !applied.should_autosave()
    {
        return TestResult::failed();
    }

    let undo = match buffer.undo() {
        Ok(Some(value)) => value,
        _ => return TestResult::failed(),
    };
    let undo_anchor = match undo.anchor_transform().transform_anchor(migrated) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    if buffer.materialize_text() != source
        || undo.selection_after() != selection_before
        || undo_anchor.offset.get() > source.len()
        || !source.is_char_boundary(undo_anchor.offset.get())
    {
        return TestResult::failed();
    }

    let redo = match buffer.redo() {
        Ok(Some(value)) => value,
        _ => return TestResult::failed(),
    };
    TestResult::from_bool(
        buffer.materialize_text() == expected && redo.selection_after() == selection_after,
    )
}

fn multi_edit_matches_flat_reference(input: PropertyInput) -> TestResult {
    let source = render(&input.source_atoms);
    let source_boundaries = boundaries(&source);
    if source_boundaries.len() < 4 {
        return TestResult::discard();
    }

    let mut indices = [
        input.coordinates[0] % source_boundaries.len(),
        input.coordinates[1] % source_boundaries.len(),
        input.coordinates[2] % source_boundaries.len(),
        input.coordinates[3] % source_boundaries.len(),
    ];
    indices.sort_unstable();
    if indices.windows(2).any(|pair| pair[0] == pair[1]) {
        return TestResult::discard();
    }

    let first_start = source_boundaries[indices[0]];
    let first_end = source_boundaries[indices[1]];
    let second_start = source_boundaries[indices[2]];
    let second_end = source_boundaries[indices[3]];
    let (Some(first_span), Some(second_span)) =
        (span(first_start, first_end), span(second_start, second_end))
    else {
        return TestResult::failed();
    };
    let mut first_replacement = render(&input.first_atoms);
    let mut second_replacement = render(&input.second_atoms);
    if source.get(first_start..first_end) == Some(first_replacement.as_str()) {
        first_replacement.push('x');
    }
    if source.get(second_start..second_end) == Some(second_replacement.as_str()) {
        second_replacement.push('y');
    }

    let mut expected = source.clone();
    expected.replace_range(second_start..second_end, &second_replacement);
    expected.replace_range(first_start..first_end, &first_replacement);
    let selection_before = Selection::new(anchor(source.len(), true), anchor(0, false));
    let selection_after = Selection::new(anchor(expected.len(), true), anchor(0, false));
    let mut buffer = DocumentBuffer::from_text(&source);
    let transaction = match EditTransaction::try_new(
        [
            TextEdit::new(second_span, second_replacement),
            TextEdit::new(first_span, first_replacement),
        ],
        selection_before,
        selection_after,
        EditKind::Replace,
        buffer.revision(),
    ) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    let outcome = match buffer.apply_transaction(transaction) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    let probe = anchor(
        source_boundaries[input.coordinates[4] % source_boundaries.len()],
        input.flags & 1 != 0,
    );
    let migrated = match outcome.anchor_transform().transform_anchor(probe) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    if buffer.materialize_text() != expected
        || outcome.changed_edit_count() != 2
        || migrated.offset.get() > expected.len()
        || !expected.is_char_boundary(migrated.offset.get())
    {
        return TestResult::failed();
    }
    if !matches!(buffer.undo(), Ok(Some(_))) || buffer.materialize_text() != source {
        return TestResult::failed();
    }
    TestResult::from_bool(
        matches!(buffer.redo(), Ok(Some(_))) && buffer.materialize_text() == expected,
    )
}

fn composition_commit_or_cancel_preserves_history_contract(input: PropertyInput) -> TestResult {
    let source = render(&input.source_atoms);
    let source_boundaries = boundaries(&source);
    let first = input.coordinates[0] % source_boundaries.len();
    let second = input.coordinates[1] % source_boundaries.len();
    let (start_index, end_index) = if first <= second {
        (first, second)
    } else {
        (second, first)
    };
    let start = source_boundaries[start_index];
    let end = source_boundaries[end_index];
    let Some(original_span) = span(start, end) else {
        return TestResult::failed();
    };
    let original_fragment = match source.get(start..end) {
        Some(value) => value,
        None => return TestResult::failed(),
    };
    let mut marked = render(&input.first_atoms);
    if marked.is_empty() {
        marked.push('m');
    }
    if marked == original_fragment {
        marked.push('m');
    }
    let final_text = render(&input.second_atoms);
    let selection_before = Selection::new(anchor(end, true), anchor(start, false));
    let marked_selection = Selection::collapsed(anchor(start + marked.len(), true));
    let mut buffer = DocumentBuffer::from_text(&source);
    let begin = TransientEdit::new(
        TextEdit::new(original_span, marked.clone()),
        marked_selection,
        buffer.revision(),
    );
    let begin_outcome = match buffer.begin_composition(begin, selection_before) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    if begin_outcome.should_parse()
        || begin_outcome.should_autosave()
        || buffer.is_dirty()
        || buffer.can_undo()
    {
        return TestResult::failed();
    }

    if input.flags & 1 == 0 {
        let cancelled = match buffer.cancel_composition(buffer.revision()) {
            Ok(value) => value,
            Err(_) => return TestResult::failed(),
        };
        return TestResult::from_bool(
            buffer.materialize_text() == source
                && cancelled.selection_after() == selection_before
                && !cancelled.should_parse()
                && !buffer.is_dirty()
                && !buffer.can_undo(),
        );
    }

    let current_span = match span(start, start + marked.len()) {
        Some(value) => value,
        None => return TestResult::failed(),
    };
    let mut expected = source.clone();
    expected.replace_range(start..end, &final_text);
    let final_selection = Selection::collapsed(anchor(start + final_text.len(), true));
    let commit = TransientEdit::new(
        TextEdit::new(current_span, final_text),
        final_selection,
        buffer.revision(),
    );
    let committed = match buffer.commit_composition(commit) {
        Ok(value) => value,
        Err(_) => return TestResult::failed(),
    };
    let net_changed = expected != source;
    if buffer.materialize_text() != expected
        || committed.is_committed_to_history() != net_changed
        || committed.should_parse() != net_changed
        || buffer.is_dirty() != net_changed
    {
        return TestResult::failed();
    }

    if !net_changed {
        return TestResult::from_bool(!buffer.can_undo());
    }
    if !matches!(buffer.undo(), Ok(Some(_))) || buffer.materialize_text() != source {
        return TestResult::failed();
    }
    TestResult::from_bool(
        matches!(buffer.redo(), Ok(Some(_))) && buffer.materialize_text() == expected,
    )
}

#[test]
fn property_transaction_undo_redo_is_byte_exact_and_caret_independent() {
    QuickCheck::new()
        .rng(Gen::from_size_and_seed(
            PROPERTY_SIZE,
            0x554d_4152_4b34_4331,
        ))
        .tests(PROPERTY_CASES)
        .max_tests(PROPERTY_MAX_CASES)
        .quickcheck(single_transaction_roundtrips as fn(PropertyInput) -> TestResult);
}

#[test]
fn property_multi_edit_matches_flat_string_reference() {
    QuickCheck::new()
        .rng(Gen::from_size_and_seed(
            PROPERTY_SIZE,
            0x554d_4152_4b34_4332,
        ))
        .tests(PROPERTY_CASES)
        .max_tests(PROPERTY_MAX_CASES)
        .quickcheck(multi_edit_matches_flat_reference as fn(PropertyInput) -> TestResult);
}

#[test]
fn property_composition_commit_and_cancel_preserve_history_contract() {
    QuickCheck::new()
        .rng(Gen::from_size_and_seed(
            PROPERTY_SIZE,
            0x554d_4152_4b34_4333,
        ))
        .tests(PROPERTY_CASES)
        .max_tests(PROPERTY_MAX_CASES)
        .quickcheck(
            composition_commit_or_cancel_preserves_history_contract
                as fn(PropertyInput) -> TestResult,
        );
}
