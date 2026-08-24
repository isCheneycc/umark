use std::fmt::Debug;
use std::sync::Arc;
use std::thread;

use umark_document::{
    AnchorBias, DocumentBuffer, EditKind, EditTransaction, Selection, SourceSpan, TextEdit,
    TransactionError, TransientEdit, Utf8Offset,
};

use super::{
    ParseAcceptance, ParseCompletion, ParseCoordinator, ParseCoordinatorError, ParseGeneration,
    ParseInvalidation, ParseJob, ParsePreparation,
};
use crate::options::MarkdownOptions;
use crate::parser::MarkdownError;

fn must_ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("expected success, got {error:?}"),
    }
}

fn must_err<T, E: Debug>(result: Result<T, E>) -> E {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(error) => error,
    }
}

fn ordered_span(start: usize, end: usize) -> SourceSpan {
    must_ok(SourceSpan::try_new(
        Utf8Offset::new(start),
        Utf8Offset::new(end),
    ))
}

fn collapsed(offset: usize) -> Selection {
    Selection::collapsed_at(Utf8Offset::new(offset), AnchorBias::After)
}

fn replace_all(document: &mut DocumentBuffer, replacement: &str) {
    let transaction = must_ok(EditTransaction::try_new(
        [TextEdit::new(
            ordered_span(0, document.len_bytes()),
            replacement,
        )],
        collapsed(0),
        collapsed(replacement.len()),
        EditKind::Replace,
        document.revision(),
    ));
    let outcome = must_ok(document.apply_transaction(transaction));
    assert!(outcome.is_changed());
}

fn scheduled(
    coordinator: &mut ParseCoordinator,
    document: &DocumentBuffer,
    options: MarkdownOptions,
) -> ParseJob {
    let snapshot = must_ok(document.committed_snapshot());
    match must_ok(coordinator.prepare(snapshot, options)) {
        ParsePreparation::Scheduled(job) => job,
        ParsePreparation::Coalesced(ticket) => {
            panic!("expected a new job, coalesced ticket {ticket:?}")
        }
    }
}

fn run_background(job: ParseJob) -> ParseCompletion {
    match thread::spawn(move || job.run()).join() {
        Ok(completion) => completion,
        Err(payload) => panic!("background parse panicked: {payload:?}"),
    }
}

fn title(coordinator: &ParseCoordinator) -> Option<&str> {
    coordinator
        .last_successful_document()
        .and_then(|document| document.render_document.metadata.title.as_deref())
}

fn assert_send_static<T: Send + 'static>() {}
fn assert_send_sync_static<T: Send + Sync + 'static>() {}

#[test]
fn jobs_and_completions_cross_executor_boundaries() {
    assert_send_static::<ParseJob>();
    assert_send_sync_static::<ParseCompletion>();
    assert_send_sync_static::<ParseCoordinator>();

    let document = DocumentBuffer::from_text("# 后台 😀\n");
    let mut coordinator = ParseCoordinator::new();
    let job = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    let revision = job.revision();
    let completion = run_background(job);

    assert_eq!(completion.revision(), revision);
    assert_eq!(coordinator.classify(&completion), ParseAcceptance::Accepted);
    assert_eq!(coordinator.accept(completion), ParseAcceptance::Accepted);
    assert_eq!(coordinator.last_accepted_revision(), Some(revision));
    assert_eq!(title(&coordinator), Some("后台 😀"));
}

#[test]
fn accepted_completion_and_render_tree_keep_shared_arc_identity() {
    let document = DocumentBuffer::from_text("# Shared render tree\n");
    let mut coordinator = ParseCoordinator::new();
    let completion = scheduled(&mut coordinator, &document, MarkdownOptions::default()).run();

    let completion_document = match completion.clone().into_shared_result() {
        Ok(document) => document,
        Err(error) => panic!("expected successful parse, got {error:?}"),
    };
    let completion_render_document = Arc::clone(&completion_document.render_document);

    assert_eq!(coordinator.accept(completion), ParseAcceptance::Accepted);
    let coordinator_document = match coordinator.last_successful_document_shared() {
        Some(document) => document,
        None => panic!("accepted parse must retain the shared document"),
    };

    assert!(Arc::ptr_eq(&completion_document, &coordinator_document));
    assert!(Arc::ptr_eq(
        &completion_render_document,
        &coordinator_document.render_document
    ));
}

#[test]
fn identical_latest_request_coalesces_but_options_and_revision_schedule() {
    let mut document = DocumentBuffer::from_text("# one\n");
    let mut coordinator = ParseCoordinator::new();
    let snapshot = must_ok(document.committed_snapshot());
    let first = must_ok(coordinator.prepare(snapshot, MarkdownOptions::default()));
    let first_ticket = first.ticket().clone();
    assert!(!first.is_coalesced());

    let duplicate = must_ok(coordinator.prepare(
        must_ok(document.committed_snapshot()),
        MarkdownOptions::default(),
    ));
    assert!(duplicate.is_coalesced());
    assert_eq!(duplicate.ticket(), &first_ticket);

    let changed_options = MarkdownOptions {
        smart_punctuation: true,
        ..MarkdownOptions::default()
    };
    let option_job = match must_ok(coordinator.prepare(
        must_ok(document.committed_snapshot()),
        changed_options.clone(),
    )) {
        ParsePreparation::Scheduled(job) => job,
        ParsePreparation::Coalesced(ticket) => {
            panic!("changed options unexpectedly coalesced: {ticket:?}")
        }
    };
    assert!(option_job.generation() > first_ticket.generation());
    assert_eq!(option_job.revision(), first_ticket.revision());

    replace_all(&mut document, "# two\n");
    let revision_job = scheduled(&mut coordinator, &document, changed_options);
    assert!(revision_job.generation() > option_job.generation());
    assert!(revision_job.revision() > option_job.revision());
}

#[test]
fn coordinator_rejects_foreign_document_atomically() {
    let first_document = DocumentBuffer::from_text("# first\n");
    let second_document = DocumentBuffer::from_text("# second\n");
    let mut coordinator = ParseCoordinator::new();
    let first_job = scheduled(
        &mut coordinator,
        &first_document,
        MarkdownOptions::default(),
    );
    let first_ticket = first_job.ticket().clone();
    let generation_before = coordinator.last_generation;
    let identity_before = coordinator.document_identity.clone();

    let error = must_err(coordinator.prepare(
        must_ok(second_document.committed_snapshot()),
        MarkdownOptions::default(),
    ));
    assert_eq!(error, ParseCoordinatorError::ForeignDocument);
    assert_eq!(coordinator.latest_ticket(), Some(&first_ticket));
    assert_eq!(coordinator.last_generation, generation_before);
    assert_eq!(coordinator.document_identity, identity_before);
    assert_eq!(
        coordinator.accept(first_job.run()),
        ParseAcceptance::Accepted
    );
    assert_eq!(title(&coordinator), Some("first"));
}

#[test]
fn retained_older_snapshot_cannot_regress_latest_revision() {
    let mut document = DocumentBuffer::from_text("# zero\n");
    replace_all(&mut document, "# one\n");
    let revision_one = must_ok(document.committed_snapshot());
    let revision_one_value = revision_one.revision();
    let mut coordinator = ParseCoordinator::new();
    let _one = match must_ok(coordinator.prepare(revision_one.clone(), MarkdownOptions::default()))
    {
        ParsePreparation::Scheduled(job) => job,
        ParsePreparation::Coalesced(ticket) => panic!("first revision coalesced: {ticket:?}"),
    };

    replace_all(&mut document, "# two\n");
    let two = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    let two_ticket = two.ticket().clone();
    let generation_before = coordinator.last_generation;
    let error = must_err(coordinator.prepare(revision_one, MarkdownOptions::default()));
    assert_eq!(
        error,
        ParseCoordinatorError::RevisionRegression {
            requested: revision_one_value,
            latest: two.revision(),
        }
    );
    assert_eq!(coordinator.latest_ticket(), Some(&two_ticket));
    assert_eq!(coordinator.last_generation, generation_before);
    assert_eq!(coordinator.accept(two.run()), ParseAcceptance::Accepted);
    assert_eq!(title(&coordinator), Some("two"));
}

#[test]
fn invalidation_is_ticket_guarded_and_forces_fresh_generation() {
    let mut document = DocumentBuffer::from_text("# request\n");
    let mut coordinator = ParseCoordinator::new();
    let first = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    let first_ticket = first.ticket().clone();

    let changed_options = MarkdownOptions {
        smart_punctuation: true,
        ..MarkdownOptions::default()
    };
    let latest = scheduled(&mut coordinator, &document, changed_options.clone());
    let latest_ticket = latest.ticket().clone();
    assert_eq!(
        coordinator.invalidate_latest(&first_ticket),
        ParseInvalidation::StaleGeneration
    );
    assert_eq!(
        coordinator.latest_ticket(),
        Some(&latest_ticket),
        "stale invalidation must not mutate latest"
    );

    replace_all(&mut document, "# newer revision\n");
    let newer = scheduled(&mut coordinator, &document, changed_options.clone());
    let newer_ticket = newer.ticket().clone();
    assert_eq!(
        coordinator.invalidate_latest(&latest_ticket),
        ParseInvalidation::StaleRevision
    );
    assert_eq!(coordinator.latest_ticket(), Some(&newer_ticket));

    let mut other = ParseCoordinator::new();
    let foreign = scheduled(&mut other, &document, MarkdownOptions::default());
    assert_eq!(
        coordinator.invalidate_latest(foreign.ticket()),
        ParseInvalidation::ForeignCoordinator
    );
    assert_eq!(coordinator.latest_ticket(), Some(&newer_ticket));

    assert_eq!(
        coordinator.invalidate_latest(&newer_ticket),
        ParseInvalidation::Invalidated
    );
    assert_eq!(
        coordinator.invalidate_latest(&newer_ticket),
        ParseInvalidation::AlreadyInvalid
    );
    assert_eq!(
        coordinator.classify(&newer.run()),
        ParseAcceptance::StaleGeneration
    );

    let replacement = scheduled(&mut coordinator, &document, changed_options);
    assert!(replacement.generation() > newer_ticket.generation());
}

#[test]
fn foreign_coordinator_cannot_accept_equal_generation_and_revision() {
    let document = DocumentBuffer::from_text("# same identity values\n");
    let mut first = ParseCoordinator::new();
    let mut second = ParseCoordinator::new();
    let first_job = scheduled(&mut first, &document, MarkdownOptions::default());
    let second_job = scheduled(&mut second, &document, MarkdownOptions::default());
    assert_eq!(first_job.generation(), second_job.generation());
    assert_eq!(first_job.revision(), second_job.revision());

    let foreign = first_job.run();
    assert_eq!(
        second.classify(&foreign),
        ParseAcceptance::ForeignCoordinator
    );
    assert_eq!(second.accept(foreign), ParseAcceptance::ForeignCoordinator);
    assert_eq!(second.last_accepted_revision(), None);

    assert_eq!(second.accept(second_job.run()), ParseAcceptance::Accepted);
}

#[test]
fn stale_revision_and_stale_generation_are_observably_distinct() {
    let mut document = DocumentBuffer::from_text("# revision zero\n");
    let mut coordinator = ParseCoordinator::new();
    let old_revision = scheduled(&mut coordinator, &document, MarkdownOptions::default());

    replace_all(&mut document, "# revision one\n");
    let current_revision = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    assert_eq!(
        coordinator.classify(&old_revision.run()),
        ParseAcceptance::StaleRevision
    );
    assert_eq!(
        coordinator.accept(current_revision.run()),
        ParseAcceptance::Accepted
    );

    let changed_options = MarkdownOptions {
        smart_punctuation: true,
        ..MarkdownOptions::default()
    };
    let same_revision_new_generation = scheduled(&mut coordinator, &document, changed_options);
    let prior_options_same_revision =
        scheduled(&mut coordinator, &document, MarkdownOptions::default());
    assert_eq!(
        coordinator.classify(&same_revision_new_generation.run()),
        ParseAcceptance::StaleGeneration
    );
    assert_eq!(
        coordinator.accept(prior_options_same_revision.run()),
        ParseAcceptance::Accepted
    );
}

#[test]
fn duplicate_latest_completion_is_rejected_without_cloning_parse_result() {
    let document = DocumentBuffer::from_text("# once\n");
    let mut coordinator = ParseCoordinator::new();
    let job = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    let completion = job.run();
    let duplicate = completion.clone();
    match (&completion.result, &duplicate.result) {
        (super::SharedParseResult::Success(first), super::SharedParseResult::Success(second)) => {
            assert!(std::sync::Arc::ptr_eq(first, second));
        }
        _ => panic!("valid Markdown should produce one shared successful result"),
    }

    assert_eq!(coordinator.accept(completion), ParseAcceptance::Accepted);
    assert_eq!(coordinator.classify(&duplicate), ParseAcceptance::Duplicate);
    assert_eq!(coordinator.accept(duplicate), ParseAcceptance::Duplicate);
    assert_eq!(title(&coordinator), Some("once"));
}

#[test]
fn out_of_order_two_one_three_only_accepts_three() {
    let mut document = DocumentBuffer::from_text("# zero\n");
    let mut coordinator = ParseCoordinator::new();
    replace_all(&mut document, "# one\n");
    let one = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    assert_eq!(one.revision().get(), 1);
    replace_all(&mut document, "# two\n");
    let two = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    assert_eq!(two.revision().get(), 2);
    replace_all(&mut document, "# three\n");
    let three = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    assert_eq!(three.revision().get(), 3);

    assert_eq!(
        coordinator.accept(two.run()),
        ParseAcceptance::StaleRevision
    );
    assert_eq!(
        coordinator.accept(one.run()),
        ParseAcceptance::StaleRevision
    );
    assert_eq!(coordinator.accept(three.run()), ParseAcceptance::Accepted);
    assert_eq!(
        coordinator.last_accepted_revision(),
        Some(document.revision())
    );
    assert_eq!(title(&coordinator), Some("three"));
}

#[test]
fn old_error_cannot_overwrite_newer_success() {
    let mut document = DocumentBuffer::from_text("# old\n");
    let mut coordinator = ParseCoordinator::new();
    let invalid_options = MarkdownOptions {
        sourcepos_chars: true,
        ..MarkdownOptions::default()
    };
    let old_error = scheduled(&mut coordinator, &document, invalid_options);

    replace_all(&mut document, "# current\n");
    let current = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    assert_eq!(coordinator.accept(current.run()), ParseAcceptance::Accepted);
    assert_eq!(title(&coordinator), Some("current"));

    let old_completion = old_error.run();
    assert!(old_completion.result().is_err());
    assert_eq!(
        coordinator.accept(old_completion),
        ParseAcceptance::StaleRevision
    );
    assert_eq!(title(&coordinator), Some("current"));
    assert_eq!(coordinator.last_accepted_error(), None);
}

#[test]
fn accepted_latest_error_advances_revision_without_erasing_success() {
    let mut document = DocumentBuffer::from_text("# good\n");
    let mut coordinator = ParseCoordinator::new();
    let good = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    let good_revision = good.revision();
    assert_eq!(coordinator.accept(good.run()), ParseAcceptance::Accepted);

    replace_all(&mut document, "# cannot parse with these options\n");
    let failed_revision = document.revision();
    let invalid_options = MarkdownOptions {
        sourcepos_chars: true,
        ..MarkdownOptions::default()
    };
    let failed = scheduled(&mut coordinator, &document, invalid_options);
    assert_eq!(coordinator.accept(failed.run()), ParseAcceptance::Accepted);

    assert_eq!(coordinator.last_accepted_revision(), Some(failed_revision));
    let successful = match coordinator.last_successful_document() {
        Some(document) => document,
        None => panic!("accepted error must retain prior success"),
    };
    assert_eq!(successful.revision, good_revision);
    assert_eq!(
        successful.render_document.metadata.title.as_deref(),
        Some("good")
    );
    let accepted_error = match coordinator.last_accepted_error() {
        Some(error) => error,
        None => panic!("latest accepted error must remain observable"),
    };
    assert_eq!(accepted_error.revision(), failed_revision);
    assert!(matches!(
        accepted_error.error(),
        MarkdownError::UnsupportedOption { .. }
    ));

    let recovered = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    assert_eq!(
        coordinator.accept(recovered.run()),
        ParseAcceptance::Accepted
    );
    assert_eq!(coordinator.last_accepted_error(), None);
    assert_eq!(title(&coordinator), Some("cannot parse with these options"));
}

#[test]
fn committed_snapshot_gate_and_transient_snapshot_rejection_create_no_job() {
    let mut document = DocumentBuffer::from_text("abc");
    let transient = TransientEdit::new(
        TextEdit::new(SourceSpan::empty_at(Utf8Offset::new(1)), "中"),
        collapsed(4),
        document.revision(),
    );
    let outcome = must_ok(document.begin_composition(transient, collapsed(1)));
    assert!(outcome.is_changed());
    assert!(matches!(
        document.committed_snapshot(),
        Err(TransactionError::CompositionInProgress { .. })
    ));

    let mut coordinator = ParseCoordinator::new();
    let transient_snapshot = document.snapshot();
    let transient_revision = transient_snapshot.revision();
    let error = must_err(coordinator.prepare(transient_snapshot, MarkdownOptions::default()));
    assert_eq!(
        error,
        ParseCoordinatorError::TransientSnapshot {
            revision: transient_revision,
        }
    );
    assert_eq!(coordinator.latest_ticket(), None);
    assert_eq!(coordinator.latest_requested_generation(), None);
    assert_eq!(coordinator.last_accepted_revision(), None);
    assert_eq!(coordinator.last_successful_document(), None);
}

#[test]
fn composition_transition_invalidates_in_flight_committed_job() {
    let mut document = DocumentBuffer::from_text("# committed\n");
    let mut coordinator = ParseCoordinator::new();
    let baseline = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    let baseline_revision = baseline.revision();
    assert_eq!(
        coordinator.accept(baseline.run()),
        ParseAcceptance::Accepted
    );

    let changed_options = MarkdownOptions {
        smart_punctuation: true,
        ..MarkdownOptions::default()
    };
    let in_flight = scheduled(&mut coordinator, &document, changed_options);
    let in_flight_ticket = in_flight.ticket().clone();
    let insertion = document.len_bytes();
    let transient = TransientEdit::new(
        TextEdit::new(SourceSpan::empty_at(Utf8Offset::new(insertion)), "中"),
        collapsed(insertion + "中".len()),
        document.revision(),
    );
    assert!(must_ok(document.begin_composition(transient, collapsed(insertion))).is_changed());
    assert!(matches!(
        document.committed_snapshot(),
        Err(TransactionError::CompositionInProgress { .. })
    ));

    assert_eq!(
        coordinator.invalidate_latest(&in_flight_ticket),
        ParseInvalidation::Invalidated
    );
    assert_eq!(
        coordinator.accept(in_flight.run()),
        ParseAcceptance::StaleGeneration
    );
    assert_eq!(
        coordinator.last_accepted_revision(),
        Some(baseline_revision)
    );
    assert_eq!(title(&coordinator), Some("committed"));

    let generation_before_rejection = coordinator.latest_requested_generation();
    let accepted_before_rejection = coordinator.last_accepted_revision();
    let transient_error =
        must_err(coordinator.prepare(document.snapshot(), MarkdownOptions::default()));
    assert!(matches!(
        transient_error,
        ParseCoordinatorError::TransientSnapshot { .. }
    ));
    assert_eq!(coordinator.latest_ticket(), Some(&in_flight_ticket));
    assert_eq!(
        coordinator.latest_requested_generation(),
        generation_before_rejection
    );
    assert_eq!(
        coordinator.last_accepted_revision(),
        accepted_before_rejection
    );
    assert_eq!(title(&coordinator), Some("committed"));
}

#[test]
fn twenty_rapid_edits_accept_only_latest_shuffled_completion() {
    let mut document = DocumentBuffer::from_text("# Heading 0\n");
    let mut coordinator = ParseCoordinator::new();
    let mut jobs: Vec<Option<ParseJob>> = Vec::new();
    for number in 1..=20 {
        replace_all(&mut document, &format!("# Heading {number}\n"));
        jobs.push(Some(scheduled(
            &mut coordinator,
            &document,
            MarkdownOptions::default(),
        )));
    }

    let order = [
        5_usize, 12, 19, 0, 18, 3, 9, 1, 16, 7, 14, 2, 10, 6, 17, 4, 13, 8, 11, 15,
    ];
    let mut accepted = 0_usize;
    for index in order {
        let job = match jobs.get_mut(index).and_then(Option::take) {
            Some(job) => job,
            None => panic!("shuffle index {index} must identify one pending job"),
        };
        if coordinator.accept(job.run()) == ParseAcceptance::Accepted {
            accepted += 1;
        }
    }

    assert_eq!(accepted, 1);
    assert_eq!(
        coordinator.last_accepted_revision(),
        Some(document.revision())
    );
    assert_eq!(
        coordinator
            .last_successful_document()
            .map(|document| document.revision),
        Some(document.revision())
    );
    assert_eq!(title(&coordinator), Some("Heading 20"));
    let outline = match coordinator.last_successful_document() {
        Some(document) => &document.outline,
        None => panic!("latest rapid-edit parse must be retained"),
    };
    let only_heading = match outline.items.as_slice() {
        [heading] => heading,
        other => panic!("expected one final outline heading, got {other:?}"),
    };
    assert_eq!(only_heading.title, "Heading 20");
    assert!(!only_heading.title.contains("Heading 19"));
}

#[test]
fn generation_exhaustion_is_atomic_but_exact_request_still_coalesces() {
    let document = DocumentBuffer::from_text("# max\n");
    let mut coordinator = ParseCoordinator::new();
    let first = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    let first_ticket = first.ticket().clone();
    coordinator.last_generation = ParseGeneration(u64::MAX);

    let exact = must_ok(coordinator.prepare(
        must_ok(document.committed_snapshot()),
        MarkdownOptions::default(),
    ));
    assert!(exact.is_coalesced());
    assert_eq!(exact.ticket(), &first_ticket);

    let changed_options = MarkdownOptions {
        smart_punctuation: true,
        ..MarkdownOptions::default()
    };
    let error =
        must_err(coordinator.prepare(must_ok(document.committed_snapshot()), changed_options));
    assert_eq!(
        error,
        ParseCoordinatorError::GenerationExhausted {
            current: ParseGeneration(u64::MAX),
        }
    );
    assert_eq!(coordinator.latest_ticket(), Some(&first_ticket));
    assert_eq!(coordinator.last_generation, ParseGeneration(u64::MAX));
}

#[test]
fn ten_mib_jobs_run_in_background_and_old_result_is_rejected() {
    let source = format!("# Large\n\n{}", "a".repeat(10 * 1024 * 1024));
    let mut document = DocumentBuffer::from_text(&source);
    drop(source);
    let mut coordinator = ParseCoordinator::new();
    let old = scheduled(&mut coordinator, &document, MarkdownOptions::default());

    let transaction = must_ok(EditTransaction::try_new(
        [TextEdit::new(ordered_span(0, 7), "# Latest")],
        collapsed(0),
        collapsed(8),
        EditKind::Replace,
        document.revision(),
    ));
    assert!(must_ok(document.apply_transaction(transaction)).is_changed());
    let latest = scheduled(&mut coordinator, &document, MarkdownOptions::default());
    let expected_revision = latest.revision();

    let old_handle = thread::spawn(move || old.run());
    let latest_handle = thread::spawn(move || latest.run());
    let latest_completion = match latest_handle.join() {
        Ok(completion) => completion,
        Err(payload) => panic!("latest 10 MiB parse panicked: {payload:?}"),
    };
    assert_eq!(
        coordinator.accept(latest_completion),
        ParseAcceptance::Accepted
    );
    let old_completion = match old_handle.join() {
        Ok(completion) => completion,
        Err(payload) => panic!("old 10 MiB parse panicked: {payload:?}"),
    };
    assert_eq!(
        coordinator.accept(old_completion),
        ParseAcceptance::StaleRevision
    );

    assert_eq!(
        coordinator.last_accepted_revision(),
        Some(expected_revision)
    );
    assert_eq!(title(&coordinator), Some("Latest"));
    assert!(!format!("{coordinator:?}").contains("aaaaaaaaaaaaaaaa"));
}
