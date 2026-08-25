use std::sync::Arc;

use gpui::{Image, ImageFormat, SvgRenderer};
use umark_document::{
    AnchorBias, DocumentBuffer, DocumentRevision, EditKind, EditTransaction, Selection, SourceSpan,
    TextEdit, Utf8Offset,
};
use umark_markdown::{MarkdownOptions, parse_snapshot};
use umark_render_model::RenderNodeId;

use crate::image_resource::{
    ImageCompletionDisposition, ImageHandleLookupError, ImageRequestPreparation,
    ImageResourceError, ImageResourceLimits, RichImageResourceStore,
};
use crate::presentation::{ImagePresentationRequest, ImagePresentationState};
use crate::projection::RichProjection;
use crate::semantic_projection::{BoundedText, ImageResourceKind, ImageSemanticDescriptor};

fn node(value: u64) -> RenderNodeId {
    match RenderNodeId::try_new(value) {
        Ok(node) => node,
        Err(error) => panic!("test node should be nonzero: {error}"),
    }
}

fn request(node_id: u64, destination: &str) -> ImagePresentationRequest {
    ImagePresentationRequest {
        revision: DocumentRevision::INITIAL,
        node_id: node(node_id),
        source_span: match SourceSpan::try_new(Utf8Offset::new(0), Utf8Offset::new(12)) {
            Ok(span) => span,
            Err(error) => panic!("test span should be ordered: {error}"),
        },
        descriptor: ImageSemanticDescriptor {
            resource: ImageResourceKind::LocalRelative,
            destination: BoundedText::new(destination, 512),
            title: BoundedText::new("", 512),
            alt: BoundedText::new("alt", 512),
        },
    }
}

fn decoded_image() -> Arc<gpui::RenderImage> {
    let encoded = Image::from_bytes(ImageFormat::Png, valid_png().to_vec());
    match encoded.to_image_data(SvgRenderer::new(Arc::new(()))) {
        Ok(image) => image,
        Err(error) => panic!("valid PNG fixture should decode: {error}"),
    }
}

fn projected_request(source: &str) -> (RichProjection, ImagePresentationRequest) {
    let document = DocumentBuffer::from_text(source);
    projected_request_for_document(&document)
}

fn projected_request_for_document(
    document: &DocumentBuffer,
) -> (RichProjection, ImagePresentationRequest) {
    let parsed = match parse_snapshot(&document.snapshot(), &MarkdownOptions::default()) {
        Ok(parsed) => parsed,
        Err(error) => panic!("test image Markdown should parse: {error}"),
    };
    let projection = match RichProjection::build(document, &parsed) {
        Ok(projection) => projection,
        Err(error) => panic!("test image projection should build: {error}"),
    };
    let projected_request = projection
        .semantic_regions(0)
        .unwrap_or_default()
        .iter()
        .find_map(|region| match &region.kind {
            crate::semantic_projection::RichSemanticRegionKind::Image(descriptor) => {
                Some(ImagePresentationRequest {
                    revision: projection.revision(),
                    node_id: region.node_id,
                    source_span: region.source_span,
                    descriptor: descriptor.clone(),
                })
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("test projection should contain one image"));
    (projection, projected_request)
}

fn dispatched(
    result: Result<ImageRequestPreparation, ImageResourceError>,
) -> crate::image_resource::ImageResourceTicket {
    match result {
        Ok(ImageRequestPreparation::Dispatch(ticket)) => ticket,
        Ok(ImageRequestPreparation::Coalesced { .. }) => {
            panic!("new request should dispatch")
        }
        Err(error) => panic!("new local request should prepare: {error}"),
    }
}

#[test]
fn identical_requests_coalesce_without_allocating_a_new_generation() {
    let mut store = RichImageResourceStore::default();
    let request = request(1, "image.png");
    let first = dispatched(store.prepare(request.clone()));

    let second = match store.prepare(request) {
        Ok(ImageRequestPreparation::Coalesced { ticket, state }) => {
            assert_eq!(
                state,
                ImagePresentationState::Loading {
                    generation: first.generation()
                }
            );
            ticket
        }
        Ok(ImageRequestPreparation::Dispatch(_)) => panic!("identical request must coalesce"),
        Err(error) => panic!("identical request should coalesce: {error}"),
    };
    assert_eq!(first, second);
    assert_eq!(store.usage().loading_count, 1);
}

#[test]
fn stale_and_duplicate_completions_are_typed_and_cannot_replace_state() {
    let limits = match ImageResourceLimits::try_new(4, 2, 4, 16) {
        Ok(limits) => limits,
        Err(error) => panic!("test limits should be valid: {error}"),
    };
    let mut store = RichImageResourceStore::new(limits);
    let old_request = request(1, "old.png");
    let old_ticket = dispatched(store.prepare(old_request));
    let new_request = request(1, "new.png");
    let new_ticket = dispatched(store.prepare(new_request.clone()));

    assert_eq!(
        store.accept_loaded(&old_ticket, decoded_image()),
        Ok(ImageCompletionDisposition::StaleRequest)
    );
    assert_eq!(
        store.accept_loaded(&new_ticket, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );
    assert_eq!(
        store.accept_failed(&new_ticket, "late failure"),
        Ok(ImageCompletionDisposition::Duplicate)
    );
    assert_eq!(
        store.loaded_handle(&new_request, old_ticket.generation()),
        Err(ImageHandleLookupError::StaleGeneration)
    );
}

#[test]
fn failures_are_utf8_safe_bounded_and_release_the_loading_slot() {
    let mut store = RichImageResourceStore::default();
    let request = request(1, "missing.png");
    let ticket = dispatched(store.prepare(request.clone()));
    let message = "失败😀".repeat(1_000);
    assert_eq!(
        store.accept_failed(&ticket, &message),
        Ok(ImageCompletionDisposition::Accepted)
    );

    match store.presentation_state(&request) {
        ImagePresentationState::Failed {
            generation,
            message,
        } => {
            assert_eq!(generation, ticket.generation());
            assert!(message.as_str().len() <= 512);
            assert!(message.as_str().is_char_boundary(message.as_str().len()));
            assert!(message.is_truncated());
        }
        state => panic!("expected bounded failed state, got {state:?}"),
    }
    assert_eq!(store.usage().loading_count, 0);
}

#[test]
fn loaded_handles_retain_only_decoded_renderer_state_and_metadata() {
    let mut store = RichImageResourceStore::default();
    let request = request(1, "image.png");
    let ticket = dispatched(store.prepare(request.clone()));
    let image = decoded_image();
    assert_eq!(
        store.accept_loaded(&ticket, Arc::clone(&image)),
        Ok(ImageCompletionDisposition::Accepted)
    );

    match store.presentation_state(&request) {
        ImagePresentationState::Loaded(metadata) => {
            assert_eq!(metadata.generation, ticket.generation());
            assert_eq!((metadata.pixel_width, metadata.pixel_height), (1, 1));
        }
        state => panic!("expected loaded state, got {state:?}"),
    }
    let installed = match store.loaded_handle(&request, ticket.generation()) {
        Ok(installed) => installed,
        Err(error) => panic!("exact loaded handle should resolve: {error}"),
    };
    assert!(Arc::ptr_eq(&installed, &image));
    assert_eq!(store.usage().cached_count, 1);
    assert_eq!(store.usage().cached_pixels, 1);
}

#[test]
fn exact_projection_prune_releases_only_absent_requests() {
    let limits = match ImageResourceLimits::try_new(4, 2, 4, 16) {
        Ok(limits) => limits,
        Err(error) => panic!("test limits should be valid: {error}"),
    };
    let mut store = RichImageResourceStore::new(limits);
    let keep = request(1, "keep.png");
    let remove = request(2, "remove.png");
    let keep_ticket = dispatched(store.prepare(keep.clone()));
    let remove_ticket = dispatched(store.prepare(remove.clone()));
    assert_eq!(
        store.accept_loaded(&keep_ticket, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );
    assert_eq!(
        store.accept_loaded(&remove_ticket, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );

    let report = match store.prune_to_requests(std::slice::from_ref(&keep)) {
        Ok(report) => report,
        Err(error) => panic!("precise prune should preserve accounting: {error}"),
    };
    assert_eq!(report.removed_count, 1);
    assert_eq!(report.removed_cached_count, 0);
    assert_eq!(report.removed_cached_pixels, 0);
    assert_eq!(store.usage().cached_count, 2);
    assert_eq!(store.usage().cached_pixels, 2);
    assert!(store.loaded_handle(&keep, keep_ticket.generation()).is_ok());
    assert_eq!(
        store.loaded_handle(&remove, remove_ticket.generation()),
        Err(ImageHandleLookupError::RequestNotTracked)
    );
}

#[test]
fn changed_projection_descriptor_precisely_prunes_a_reused_node_identity() {
    let mut store = RichImageResourceStore::default();
    let (_old_projection, old_request) = projected_request("![old](old.png)");
    let ticket = dispatched(store.prepare(old_request.clone()));
    assert_eq!(
        store.accept_loaded(&ticket, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );

    let (new_projection, new_request) = projected_request("![new](new.png)");
    assert_eq!(old_request.node_id, new_request.node_id);
    let report = match store.prune_for_projection(&new_projection) {
        Ok(report) => report,
        Err(error) => panic!("projection prune should preserve accounting: {error}"),
    };
    assert_eq!(report.removed_count, 1);
    assert_eq!(report.removed_cached_count, 0);
    assert_eq!(store.usage().tracked_count, 0);
    assert_eq!(store.usage().cached_count, 1);
    assert_eq!(
        store.loaded_handle(&old_request, ticket.generation()),
        Err(ImageHandleLookupError::RequestNotTracked)
    );
}

#[test]
fn unrelated_revision_reuses_decoded_cache_without_dispatching() {
    let mut document = DocumentBuffer::from_text("![alt](image.png)\n\nbody");
    let (_old_projection, old_request) = projected_request_for_document(&document);
    let mut store = RichImageResourceStore::default();
    let old_ticket = dispatched(store.prepare(old_request.clone()));
    let image = decoded_image();
    assert_eq!(
        store.accept_loaded(&old_ticket, Arc::clone(&image)),
        Ok(ImageCompletionDisposition::Accepted)
    );

    let end = Utf8Offset::new(document.len_bytes());
    let transaction = match EditTransaction::try_new(
        [TextEdit::new(SourceSpan::empty_at(end), "!")],
        Selection::collapsed_at(end, AnchorBias::After),
        Selection::collapsed_at(Utf8Offset::new(end.get() + 1), AnchorBias::After),
        EditKind::Rich,
        document.revision(),
    ) {
        Ok(transaction) => transaction,
        Err(error) => panic!("unrelated test edit should build: {error}"),
    };
    if let Err(error) = document.apply_transaction(transaction) {
        panic!("unrelated test edit should apply: {error}");
    }
    let (new_projection, new_request) = projected_request_for_document(&document);
    assert_ne!(old_request.revision, new_request.revision);
    let report = match store.prune_for_projection(&new_projection) {
        Ok(report) => report,
        Err(error) => panic!("new projection should prune exact request state: {error}"),
    };
    assert_eq!(report.removed_count, 1);
    assert_eq!(report.removed_cached_count, 0);

    let new_ticket = match store.prepare(new_request.clone()) {
        Ok(ImageRequestPreparation::Coalesced { ticket, state }) => {
            assert!(matches!(state, ImagePresentationState::Loaded(_)));
            ticket
        }
        Ok(ImageRequestPreparation::Dispatch(_)) => {
            panic!("unchanged destination must reuse the decoded cache")
        }
        Err(error) => panic!("cache-backed request should prepare: {error}"),
    };
    assert_ne!(old_ticket.generation(), new_ticket.generation());
    assert_eq!(
        store.accept_failed(&old_ticket, "late"),
        Ok(ImageCompletionDisposition::StaleRequest)
    );
    let installed = match store.loaded_handle(&new_request, new_ticket.generation()) {
        Ok(installed) => installed,
        Err(error) => panic!("new exact request should resolve cached handle: {error}"),
    };
    assert!(Arc::ptr_eq(&installed, &image));
    assert_eq!(store.usage().loading_count, 0);
    assert_eq!(store.usage().cached_count, 1);
}

#[test]
fn duplicate_destination_reuses_one_decoded_handle_safely() {
    let mut store = RichImageResourceStore::default();
    let first_request = request(1, "shared.png");
    let first_ticket = dispatched(store.prepare(first_request));
    let image = decoded_image();
    assert_eq!(
        store.accept_loaded(&first_ticket, Arc::clone(&image)),
        Ok(ImageCompletionDisposition::Accepted)
    );

    let second_request = request(2, "shared.png");
    let second_ticket = match store.prepare(second_request.clone()) {
        Ok(ImageRequestPreparation::Coalesced { ticket, state }) => {
            assert!(matches!(state, ImagePresentationState::Loaded(_)));
            ticket
        }
        Ok(ImageRequestPreparation::Dispatch(_)) => {
            panic!("duplicate destination should not dispatch another decode")
        }
        Err(error) => panic!("duplicate destination should reuse cache: {error}"),
    };
    let second_handle = match store.loaded_handle(&second_request, second_ticket.generation()) {
        Ok(handle) => handle,
        Err(error) => panic!("duplicate exact state should resolve shared handle: {error}"),
    };
    assert!(Arc::ptr_eq(&second_handle, &image));
    assert_eq!(store.usage().tracked_count, 2);
    assert_eq!(store.usage().cached_count, 1);
    assert_eq!(store.usage().cached_pixels, 1);
}

#[test]
fn concurrent_duplicate_decodes_converge_on_one_cache_entry() {
    let mut store = RichImageResourceStore::default();
    let first_request = request(1, "shared.png");
    let second_request = request(2, "shared.png");
    let first_ticket = dispatched(store.prepare(first_request.clone()));
    let second_ticket = dispatched(store.prepare(second_request.clone()));
    let first_image = decoded_image();
    assert_eq!(
        store.accept_loaded(&first_ticket, Arc::clone(&first_image)),
        Ok(ImageCompletionDisposition::Accepted)
    );
    assert_eq!(
        store.accept_loaded(&second_ticket, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );

    let first_handle = match store.loaded_handle(&first_request, first_ticket.generation()) {
        Ok(handle) => handle,
        Err(error) => panic!("first duplicate should resolve: {error}"),
    };
    let second_handle = match store.loaded_handle(&second_request, second_ticket.generation()) {
        Ok(handle) => handle,
        Err(error) => panic!("second duplicate should resolve: {error}"),
    };
    assert!(Arc::ptr_eq(&first_handle, &first_image));
    assert!(Arc::ptr_eq(&second_handle, &first_image));
    assert_eq!(store.usage().tracked_count, 2);
    assert_eq!(store.usage().loading_count, 0);
    assert_eq!(store.usage().cached_count, 1);
    assert_eq!(store.usage().cached_pixels, 1);
}

#[test]
fn explicit_clear_releases_path_sensitive_requests_and_cache() {
    let mut store = RichImageResourceStore::default();
    let first_request = request(1, "one.png");
    let first_ticket = dispatched(store.prepare(first_request.clone()));
    assert_eq!(
        store.accept_loaded(&first_ticket, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );
    let second_request = request(2, "two.png");
    let second_ticket = dispatched(store.prepare(second_request.clone()));
    assert_eq!(
        store.accept_loaded(&second_ticket, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );

    let report = store.clear();
    assert_eq!(report.removed_count, 2);
    assert_eq!(report.removed_cached_count, 2);
    assert_eq!(report.removed_cached_pixels, 2);
    assert_eq!(store.usage(), Default::default());
    assert_eq!(
        store.loaded_handle(&first_request, first_ticket.generation()),
        Err(ImageHandleLookupError::RequestNotTracked)
    );
    assert_eq!(store.clear(), Default::default());
}

#[test]
fn truncated_destination_is_rejected_before_cache_identity_is_created() {
    let mut store = RichImageResourceStore::default();
    let mut truncated = request(1, "image.png");
    truncated.descriptor.destination = BoundedText::new(&"x".repeat(513), 512);
    assert!(truncated.descriptor.destination.is_truncated());
    assert_eq!(
        store.prepare(truncated),
        Err(ImageResourceError::TruncatedResourceKey)
    );
    assert_eq!(store.usage(), Default::default());
}

#[test]
fn cache_key_distinguishes_local_resource_kind_and_rejects_empty_paths() {
    let mut store = RichImageResourceStore::default();
    let relative = request(1, "same.png");
    let relative_ticket = dispatched(store.prepare(relative));
    assert_eq!(
        store.accept_loaded(&relative_ticket, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );

    let mut absolute = request(2, "same.png");
    absolute.descriptor.resource = ImageResourceKind::LocalAbsolute;
    assert!(matches!(
        store.prepare(absolute),
        Ok(ImageRequestPreparation::Dispatch(_))
    ));

    let mut empty = request(3, "");
    empty.descriptor.resource = ImageResourceKind::LocalRelative;
    assert_eq!(
        store.prepare(empty),
        Err(ImageResourceError::EmptyResourceKey)
    );
}

#[test]
fn decoded_cache_limit_is_independent_from_current_request_limit() {
    let limits = match ImageResourceLimits::try_new(1, 1, 2, 16) {
        Ok(limits) => limits,
        Err(error) => panic!("independent cache limit should be valid: {error}"),
    };
    assert_eq!(limits.max_tracked(), 1);
    assert_eq!(limits.max_cached(), 2);
}

#[test]
fn cached_count_and_pixel_caps_fail_closed_into_observable_state() {
    let count_limits = match ImageResourceLimits::try_new(4, 2, 1, 16) {
        Ok(limits) => limits,
        Err(error) => panic!("test limits should be valid: {error}"),
    };
    let mut count_store = RichImageResourceStore::new(count_limits);
    let first_request = request(1, "one.png");
    let second_request = request(2, "two.png");
    let first = dispatched(count_store.prepare(first_request));
    assert_eq!(
        count_store.accept_loaded(&first, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );
    let second = dispatched(count_store.prepare(second_request.clone()));
    assert_eq!(
        count_store.accept_loaded(&second, decoded_image()),
        Err(ImageResourceError::CachedImageCountLimit { limit: 1 })
    );
    assert!(matches!(
        count_store.presentation_state(&second_request),
        ImagePresentationState::Failed { .. }
    ));

    let pixel_limits = match ImageResourceLimits::try_new(4, 2, 4, 1) {
        Ok(limits) => limits,
        Err(error) => panic!("test limits should be valid: {error}"),
    };
    let mut pixel_store = RichImageResourceStore::new(pixel_limits);
    let first = dispatched(pixel_store.prepare(request(1, "one.png")));
    assert_eq!(
        pixel_store.accept_loaded(&first, decoded_image()),
        Ok(ImageCompletionDisposition::Accepted)
    );
    let second_request = request(2, "two.png");
    let second = dispatched(pixel_store.prepare(second_request.clone()));
    assert_eq!(
        pixel_store.accept_loaded(&second, decoded_image()),
        Err(ImageResourceError::CachedPixelLimit {
            limit: 1,
            proposed: 2,
        })
    );
    assert!(matches!(
        pixel_store.presentation_state(&second_request),
        ImagePresentationState::Failed { .. }
    ));
}

#[test]
fn non_local_destinations_never_enter_the_dispatch_lane() {
    let mut store = RichImageResourceStore::default();
    let mut remote = request(1, "https://example.invalid/image.png");
    remote.descriptor.resource = ImageResourceKind::Remote;
    assert_eq!(
        store.prepare(remote.clone()),
        Err(ImageResourceError::UnsupportedResource {
            kind: ImageResourceKind::Remote,
        })
    );
    assert_eq!(
        store.presentation_state(&remote),
        ImagePresentationState::NotRequested
    );
    assert_eq!(store.usage(), Default::default());
}

fn valid_png() -> &'static [u8] {
    &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5,
        0x1c, 0x0c, 0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x64,
        0xf8, 0x0f, 0x00, 0x01, 0x05, 0x01, 0x01, 0x27, 0x18, 0xe3, 0x66, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ]
}
