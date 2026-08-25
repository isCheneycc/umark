//! Bounded renderer-owned image resource state for the Rich Editor.
//!
//! This module deliberately owns no filesystem or network capability. The
//! Rich Editor prepares exact, generation-checked requests; an application
//! integration layer resolves and decodes an allowed local resource, then
//! returns an opaque [`gpui::RenderImage`]. Encoded bytes are never retained by
//! this store.

use core::fmt;
use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::RenderImage;
use umark_render_model::RenderNodeId;

use crate::presentation::{
    ImagePresentationRequest, ImagePresentationState, ImageResourceGeneration, LoadedImageMetadata,
};
use crate::projection::RichProjection;
use crate::semantic_projection::{BoundedText, ImageResourceKind, RichSemanticRegionKind};

/// Maximum resource requests retained for one Rich Editor projection.
pub const MAX_TRACKED_IMAGE_REQUESTS: usize = 128;
/// Maximum local-image jobs that may be in flight for one Rich Editor.
pub const MAX_CONCURRENT_IMAGE_REQUESTS: usize = 2;
/// Maximum decoded images retained by one Rich Editor.
pub const MAX_CACHED_IMAGE_COUNT: usize = 32;
/// Maximum decoded pixels retained by one Rich Editor (128 MiB at BGRA8).
pub const MAX_CACHED_IMAGE_PIXELS: u64 = 32 * 1024 * 1024;
/// Maximum UTF-8 bytes retained for one resource failure.
pub const MAX_IMAGE_RESOURCE_ERROR_BYTES: usize = 512;

/// Validated resource limits for one Rich Editor image store.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ImageResourceLimits {
    max_tracked: usize,
    max_loading: usize,
    max_cached: usize,
    max_cached_pixels: u64,
}

impl ImageResourceLimits {
    /// Creates non-zero limits whose loading count fits within the exact
    /// tracked-request bound. The decoded-cache bound is independent because
    /// cache entries may outlive exact projection requests.
    pub fn try_new(
        max_tracked: usize,
        max_loading: usize,
        max_cached: usize,
        max_cached_pixels: u64,
    ) -> Result<Self, ImageResourceError> {
        if max_tracked == 0
            || max_loading == 0
            || max_cached == 0
            || max_cached_pixels == 0
            || max_loading > max_tracked
        {
            return Err(ImageResourceError::InvalidLimits {
                max_tracked,
                max_loading,
                max_cached,
                max_cached_pixels,
            });
        }
        Ok(Self {
            max_tracked,
            max_loading,
            max_cached,
            max_cached_pixels,
        })
    }

    /// Maximum number of tracked requests.
    #[must_use]
    pub const fn max_tracked(self) -> usize {
        self.max_tracked
    }

    /// Maximum number of simultaneous loading requests.
    #[must_use]
    pub const fn max_loading(self) -> usize {
        self.max_loading
    }

    /// Maximum number of decoded images.
    #[must_use]
    pub const fn max_cached(self) -> usize {
        self.max_cached
    }

    /// Maximum aggregate decoded pixel count.
    #[must_use]
    pub const fn max_cached_pixels(self) -> u64 {
        self.max_cached_pixels
    }
}

impl Default for ImageResourceLimits {
    fn default() -> Self {
        Self {
            max_tracked: MAX_TRACKED_IMAGE_REQUESTS,
            max_loading: MAX_CONCURRENT_IMAGE_REQUESTS,
            max_cached: MAX_CACHED_IMAGE_COUNT,
            max_cached_pixels: MAX_CACHED_IMAGE_PIXELS,
        }
    }
}

/// Current bounded resource use for one Rich Editor image store.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ImageResourceUsage {
    /// Exact requests retained for the current projection.
    pub tracked_count: usize,
    /// Requests awaiting an application-layer completion.
    pub loading_count: usize,
    /// Decoded renderer handles retained by this store.
    pub cached_count: usize,
    /// Aggregate decoded pixels retained by this store.
    pub cached_pixels: u64,
}

/// Exact application-layer ticket for one local image request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ImageResourceTicket {
    request: ImagePresentationRequest,
    generation: ImageResourceGeneration,
}

impl ImageResourceTicket {
    /// Exact accepted-projection identity for this request.
    #[must_use]
    pub fn request(&self) -> &ImagePresentationRequest {
        &self.request
    }

    /// Checked store generation used to reject stale results.
    #[must_use]
    pub const fn generation(&self) -> ImageResourceGeneration {
        self.generation
    }
}

/// Result of preparing an exact image request.
#[derive(Clone, Debug, Eq, PartialEq)]
#[must_use]
pub enum ImageRequestPreparation {
    /// The caller must dispatch this ticket to its bounded local-resource lane.
    Dispatch(ImageResourceTicket),
    /// An identical request is retained, or a new exact request was satisfied
    /// by the decoded resource cache without dispatching work.
    Coalesced {
        /// Existing request ticket.
        ticket: ImageResourceTicket,
        /// Existing presentation state.
        state: ImagePresentationState,
    },
}

impl ImageRequestPreparation {
    /// Returns the exact request ticket in either preparation outcome.
    #[must_use]
    pub fn ticket(&self) -> &ImageResourceTicket {
        match self {
            Self::Dispatch(ticket) | Self::Coalesced { ticket, .. } => ticket,
        }
    }

    /// Returns whether the application layer must start a new job.
    #[must_use]
    pub const fn should_dispatch(&self) -> bool {
        matches!(self, Self::Dispatch(_))
    }
}

/// Typed disposition of an application-layer completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub enum ImageCompletionDisposition {
    /// The exact loading request accepted this result.
    Accepted,
    /// The request no longer belongs to the current store projection.
    StaleRequest,
    /// The request exists, but a newer checked generation owns it.
    StaleGeneration,
    /// The exact request generation was already completed.
    Duplicate,
}

/// Observable result of pruning exact request state or explicitly clearing the
/// decoded cache.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ImagePruneReport {
    /// Loading, loaded, or failed request states removed.
    pub removed_count: usize,
    /// Decoded renderer handles released. Projection-only pruning reports zero
    /// because decoded resources are keyed independently of parse identity.
    pub removed_cached_count: usize,
    /// Decoded pixels released. Projection-only pruning reports zero.
    pub removed_cached_pixels: u64,
}

/// Errors from bounded image-resource coordination.
#[derive(Clone, Debug, Eq, PartialEq)]
#[must_use]
pub enum ImageResourceError {
    /// A custom limit set is zero or internally inconsistent.
    InvalidLimits {
        /// Total tracked-request limit.
        max_tracked: usize,
        /// Concurrent loading limit.
        max_loading: usize,
        /// Decoded handle count limit.
        max_cached: usize,
        /// Decoded pixel limit.
        max_cached_pixels: u64,
    },
    /// Only local relative or local absolute resources may enter this store.
    UnsupportedResource {
        /// Rejected resource classification.
        kind: ImageResourceKind,
    },
    /// A path was truncated before reaching the resource store, so it cannot
    /// be used as a collision-free decoded-cache identity.
    TruncatedResourceKey,
    /// A local resource request did not contain a path.
    EmptyResourceKey,
    /// The checked generation counter cannot advance without wrapping.
    GenerationExhausted,
    /// The projection already uses the tracked-request bound.
    TrackedRequestLimit {
        /// Configured bound.
        limit: usize,
    },
    /// The store already has the maximum number of jobs in flight.
    ConcurrentRequestLimit {
        /// Configured bound.
        limit: usize,
    },
    /// A decoded image did not contain exactly one frame.
    InvalidFrameCount {
        /// Actual decoded frame count.
        actual: usize,
    },
    /// The decoded frame had zero or unrepresentable dimensions.
    InvalidDimensions,
    /// Multiplying decoded width and height overflowed.
    PixelCountOverflow,
    /// Installing the decoded image would exceed the handle-count bound.
    CachedImageCountLimit {
        /// Configured bound.
        limit: usize,
    },
    /// Installing the decoded image would exceed the aggregate pixel bound.
    CachedPixelLimit {
        /// Configured bound.
        limit: u64,
        /// Aggregate pixel count that was rejected.
        proposed: u64,
    },
    /// Internal accounting could not be represented exactly.
    AccountingInvariant {
        /// Stable description suitable for diagnostics.
        invariant: &'static str,
    },
}

impl fmt::Display for ImageResourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLimits {
                max_tracked,
                max_loading,
                max_cached,
                max_cached_pixels,
            } => write!(
                formatter,
                "invalid image resource limits: tracked={max_tracked}, loading={max_loading}, cached={max_cached}, pixels={max_cached_pixels}"
            ),
            Self::UnsupportedResource { kind } => {
                write!(formatter, "image resource kind {kind:?} is not local")
            }
            Self::TruncatedResourceKey => formatter.write_str(
                "image resource destination was truncated before cache-key construction",
            ),
            Self::EmptyResourceKey => {
                formatter.write_str("local image resource destination must not be empty")
            }
            Self::GenerationExhausted => formatter.write_str("image resource generation exhausted"),
            Self::TrackedRequestLimit { limit } => {
                write!(
                    formatter,
                    "image request store reached its {limit}-request limit"
                )
            }
            Self::ConcurrentRequestLimit { limit } => write!(
                formatter,
                "image request store already has {limit} jobs in flight"
            ),
            Self::InvalidFrameCount { actual } => write!(
                formatter,
                "decoded image must contain exactly one frame, found {actual}"
            ),
            Self::InvalidDimensions => {
                formatter.write_str("decoded image dimensions must be nonzero and representable")
            }
            Self::PixelCountOverflow => formatter.write_str("decoded image pixel count overflowed"),
            Self::CachedImageCountLimit { limit } => write!(
                formatter,
                "image cache already contains its maximum of {limit} decoded images"
            ),
            Self::CachedPixelLimit { limit, proposed } => write!(
                formatter,
                "image would raise the cache to {proposed} pixels, above its {limit}-pixel limit"
            ),
            Self::AccountingInvariant { invariant } => {
                write!(
                    formatter,
                    "image resource accounting invariant failed: {invariant}"
                )
            }
        }
    }
}

impl std::error::Error for ImageResourceError {}

/// Typed failures from exact decoded-handle lookup.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub enum ImageHandleLookupError {
    /// No request with this snapshot-local node is retained.
    RequestNotTracked,
    /// The node now belongs to a different revision, span, or descriptor.
    StaleRequest,
    /// The request exists, but the supplied generation is stale.
    StaleGeneration,
    /// The exact request has not produced a decoded image.
    NotLoaded,
    /// Exact loaded request state referred to a decoded cache entry that was
    /// explicitly invalidated.
    CacheEntryMissing,
}

impl fmt::Display for ImageHandleLookupError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RequestNotTracked => formatter.write_str("image request is not tracked"),
            Self::StaleRequest => formatter.write_str("image request identity is stale"),
            Self::StaleGeneration => formatter.write_str("image request generation is stale"),
            Self::NotLoaded => formatter.write_str("image request has no decoded handle"),
            Self::CacheEntryMissing => {
                formatter.write_str("decoded image cache entry is no longer retained")
            }
        }
    }
}

impl std::error::Error for ImageHandleLookupError {}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct LocalImageResourceKey {
    kind: u8,
    destination: String,
}

impl LocalImageResourceKey {
    fn from_request(request: &ImagePresentationRequest) -> Result<Self, ImageResourceError> {
        let kind = match request.descriptor.resource {
            ImageResourceKind::LocalRelative => 0,
            ImageResourceKind::LocalAbsolute => 1,
            ImageResourceKind::Temporary => 2,
            kind => return Err(ImageResourceError::UnsupportedResource { kind }),
        };
        if request.descriptor.destination.is_truncated() {
            return Err(ImageResourceError::TruncatedResourceKey);
        }
        if request.descriptor.destination.as_str().is_empty() {
            return Err(ImageResourceError::EmptyResourceKey);
        }
        Ok(Self {
            kind,
            destination: request.descriptor.destination.as_str().to_owned(),
        })
    }
}

enum StoredImageState {
    Loading,
    Loaded { metadata: LoadedImageMetadata },
    Failed { message: BoundedText },
}

struct StoredImageRequest {
    request: ImagePresentationRequest,
    resource_key: LocalImageResourceKey,
    generation: ImageResourceGeneration,
    state: StoredImageState,
}

impl StoredImageRequest {
    fn ticket(&self) -> ImageResourceTicket {
        ImageResourceTicket {
            request: self.request.clone(),
            generation: self.generation,
        }
    }

    fn presentation_state(&self) -> ImagePresentationState {
        match &self.state {
            StoredImageState::Loading => ImagePresentationState::Loading {
                generation: self.generation,
            },
            StoredImageState::Loaded { metadata, .. } => ImagePresentationState::Loaded(*metadata),
            StoredImageState::Failed { message } => ImagePresentationState::Failed {
                generation: self.generation,
                message: message.clone(),
            },
        }
    }
}

struct CachedImage {
    handle: Arc<RenderImage>,
    pixel_width: u32,
    pixel_height: u32,
}

/// Renderer-owned, bounded image resource state for one Rich Editor.
///
/// Exact projection identities and generation state are kept separately from
/// opaque decoded GPUI handles. The decoded cache is keyed by the complete,
/// non-truncated `(local kind, destination)` pair, so an unrelated document
/// revision can reuse a resource without accepting a stale completion. The
/// store never resolves a path, performs I/O, starts a network request, or
/// stores encoded image bytes.
pub struct RichImageResourceStore {
    limits: ImageResourceLimits,
    last_generation: u64,
    requests: BTreeMap<RenderNodeId, StoredImageRequest>,
    decoded_cache: BTreeMap<LocalImageResourceKey, CachedImage>,
    usage: ImageResourceUsage,
}

impl Default for RichImageResourceStore {
    fn default() -> Self {
        Self::new(ImageResourceLimits::default())
    }
}

impl RichImageResourceStore {
    /// Creates an empty store with validated limits.
    #[must_use]
    pub fn new(limits: ImageResourceLimits) -> Self {
        Self {
            limits,
            last_generation: 0,
            requests: BTreeMap::new(),
            decoded_cache: BTreeMap::new(),
            usage: ImageResourceUsage::default(),
        }
    }

    /// Returns configured resource limits.
    #[must_use]
    pub const fn limits(&self) -> ImageResourceLimits {
        self.limits
    }

    /// Returns current exact resource use.
    #[must_use]
    pub const fn usage(&self) -> ImageResourceUsage {
        self.usage
    }

    /// Prepares a local resource request, coalesces an identical request, or
    /// binds a new exact request to an already-decoded local resource.
    ///
    /// A changed request that reuses a snapshot-local node replaces the old
    /// state atomically. Remote, data, empty, and unsupported destinations are
    /// rejected before a generation is allocated.
    pub fn prepare(
        &mut self,
        request: ImagePresentationRequest,
    ) -> Result<ImageRequestPreparation, ImageResourceError> {
        let resource_key = LocalImageResourceKey::from_request(&request)?;

        if let Some(existing) = self.requests.get(&request.node_id)
            && existing.request == request
        {
            return Ok(ImageRequestPreparation::Coalesced {
                ticket: existing.ticket(),
                state: existing.presentation_state(),
            });
        }

        let old = self.requests.get(&request.node_id);
        let mut proposed = self.usage_after_removing(old)?;
        if proposed.tracked_count >= self.limits.max_tracked {
            return Err(ImageResourceError::TrackedRequestLimit {
                limit: self.limits.max_tracked,
            });
        }
        let cached_dimensions = self
            .decoded_cache
            .get(&resource_key)
            .map(|cached| (cached.pixel_width, cached.pixel_height));
        if cached_dimensions.is_none() && proposed.loading_count >= self.limits.max_loading {
            return Err(ImageResourceError::ConcurrentRequestLimit {
                limit: self.limits.max_loading,
            });
        }
        proposed.tracked_count = proposed.tracked_count.checked_add(1).ok_or(
            ImageResourceError::AccountingInvariant {
                invariant: "tracked request count overflow",
            },
        )?;
        let generation = self.next_generation()?;
        let state = if let Some((pixel_width, pixel_height)) = cached_dimensions {
            StoredImageState::Loaded {
                metadata: LoadedImageMetadata::try_new(generation, pixel_width, pixel_height)
                    .map_err(|_| ImageResourceError::InvalidDimensions)?,
            }
        } else {
            proposed.loading_count = proposed.loading_count.checked_add(1).ok_or(
                ImageResourceError::AccountingInvariant {
                    invariant: "loading request count overflow",
                },
            )?;
            StoredImageState::Loading
        };
        let stored = StoredImageRequest {
            request,
            resource_key,
            generation,
            state,
        };
        let ticket = stored.ticket();
        let state = stored.presentation_state();
        let should_dispatch = matches!(stored.state, StoredImageState::Loading);
        self.requests.insert(ticket.request.node_id, stored);
        self.usage = proposed;
        if should_dispatch {
            Ok(ImageRequestPreparation::Dispatch(ticket))
        } else {
            Ok(ImageRequestPreparation::Coalesced { ticket, state })
        }
    }

    /// Accepts one decoded handle if its exact request and generation are
    /// still loading.
    ///
    /// Invalid frames, dimensions, or cache reservations become a bounded
    /// failed presentation state and are also returned as an observable error.
    pub fn accept_loaded(
        &mut self,
        ticket: &ImageResourceTicket,
        handle: Arc<RenderImage>,
    ) -> Result<ImageCompletionDisposition, ImageResourceError> {
        let disposition = self.completion_disposition(ticket);
        if disposition != ImageCompletionDisposition::Accepted {
            return Ok(disposition);
        }

        let (pixel_width, pixel_height, pixels) = match decoded_image_metadata(&handle) {
            Ok(metadata) => metadata,
            Err(error) => {
                self.fail_exact_loading(ticket, &error.to_string())?;
                return Err(error);
            }
        };
        let Some(resource_key) = self
            .requests
            .get(&ticket.request.node_id)
            .map(|stored| stored.resource_key.clone())
        else {
            return Ok(ImageCompletionDisposition::StaleRequest);
        };
        let (cached_width, cached_height) =
            if let Some(cached) = self.decoded_cache.get(&resource_key) {
                (cached.pixel_width, cached.pixel_height)
            } else {
                let proposed_cached_count = self.usage.cached_count.checked_add(1).ok_or(
                    ImageResourceError::AccountingInvariant {
                        invariant: "cached image count overflow",
                    },
                )?;
                if proposed_cached_count > self.limits.max_cached {
                    let error = ImageResourceError::CachedImageCountLimit {
                        limit: self.limits.max_cached,
                    };
                    self.fail_exact_loading(ticket, &error.to_string())?;
                    return Err(error);
                }
                let proposed_pixels = match self.usage.cached_pixels.checked_add(pixels) {
                    Some(value) => value,
                    None => {
                        let error = ImageResourceError::AccountingInvariant {
                            invariant: "cached pixel accounting overflow",
                        };
                        self.fail_exact_loading(ticket, &error.to_string())?;
                        return Err(error);
                    }
                };
                if proposed_pixels > self.limits.max_cached_pixels {
                    let error = ImageResourceError::CachedPixelLimit {
                        limit: self.limits.max_cached_pixels,
                        proposed: proposed_pixels,
                    };
                    self.fail_exact_loading(ticket, &error.to_string())?;
                    return Err(error);
                }
                self.decoded_cache.insert(
                    resource_key.clone(),
                    CachedImage {
                        handle,
                        pixel_width,
                        pixel_height,
                    },
                );
                self.usage.cached_count = proposed_cached_count;
                self.usage.cached_pixels = proposed_pixels;
                (pixel_width, pixel_height)
            };
        let metadata = LoadedImageMetadata::try_new(ticket.generation, cached_width, cached_height)
            .map_err(|_| ImageResourceError::InvalidDimensions)?;
        let Some(stored) = self.requests.get_mut(&ticket.request.node_id) else {
            return Ok(ImageCompletionDisposition::StaleRequest);
        };
        stored.state = StoredImageState::Loaded { metadata };
        self.usage.loading_count = self.usage.loading_count.checked_sub(1).ok_or(
            ImageResourceError::AccountingInvariant {
                invariant: "loaded completion without a loading reservation",
            },
        )?;
        Ok(ImageCompletionDisposition::Accepted)
    }

    /// Accepts a bounded application-layer failure for an exact loading ticket.
    pub fn accept_failed(
        &mut self,
        ticket: &ImageResourceTicket,
        message: &str,
    ) -> Result<ImageCompletionDisposition, ImageResourceError> {
        let disposition = self.completion_disposition(ticket);
        if disposition != ImageCompletionDisposition::Accepted {
            return Ok(disposition);
        }
        self.fail_exact_loading(ticket, message)?;
        Ok(ImageCompletionDisposition::Accepted)
    }

    /// Returns the paint state for an exact request.
    ///
    /// A missing or stale identity is represented as `NotRequested`; no state
    /// from a reused node leaks into the new projection.
    #[must_use]
    pub fn presentation_state(&self, request: &ImagePresentationRequest) -> ImagePresentationState {
        self.requests
            .get(&request.node_id)
            .filter(|stored| stored.request == *request)
            .map_or(ImagePresentationState::NotRequested, |stored| {
                stored.presentation_state()
            })
    }

    /// Returns the opaque decoded handle for one exact request generation.
    ///
    /// Lookup failures distinguish missing, stale, and not-yet-loaded state;
    /// callers never receive a handle belonging to another parse revision.
    pub fn loaded_handle(
        &self,
        request: &ImagePresentationRequest,
        generation: ImageResourceGeneration,
    ) -> Result<Arc<RenderImage>, ImageHandleLookupError> {
        let Some(stored) = self.requests.get(&request.node_id) else {
            return Err(ImageHandleLookupError::RequestNotTracked);
        };
        if stored.request != *request {
            return Err(ImageHandleLookupError::StaleRequest);
        }
        if stored.generation != generation {
            return Err(ImageHandleLookupError::StaleGeneration);
        }
        match &stored.state {
            StoredImageState::Loaded { .. } => self
                .decoded_cache
                .get(&stored.resource_key)
                .map(|cached| Arc::clone(&cached.handle))
                .ok_or(ImageHandleLookupError::CacheEntryMissing),
            StoredImageState::Loading | StoredImageState::Failed { .. } => {
                Err(ImageHandleLookupError::NotLoaded)
            }
        }
    }

    /// Precisely removes requests absent from an accepted Rich projection.
    ///
    /// Equality includes revision, node, source span, and the complete bounded
    /// descriptor. Reusing a node ID for changed syntax therefore cannot retain
    /// a stale decoded handle.
    pub fn prune_for_projection(
        &mut self,
        projection: &RichProjection,
    ) -> Result<ImagePruneReport, ImageResourceError> {
        self.prune_by(|request| request_belongs_to_projection(request, projection))
    }

    /// Precisely removes requests not present in an explicit current set.
    ///
    /// This is useful for integration tests and for callers that already own a
    /// bounded list of projected image requests.
    pub fn prune_to_requests(
        &mut self,
        current: &[ImagePresentationRequest],
    ) -> Result<ImagePruneReport, ImageResourceError> {
        self.prune_by(|request| current.iter().any(|candidate| candidate == request))
    }

    /// Explicitly releases every exact request and every path-sensitive decoded
    /// cache entry.
    ///
    /// Callers use this when the workspace root or image-path interpretation
    /// changes (for example after a rename or move). Projection pruning alone
    /// intentionally preserves decoded cache entries for unchanged resources.
    pub fn clear(&mut self) -> ImagePruneReport {
        let report = ImagePruneReport {
            removed_count: self.usage.tracked_count,
            removed_cached_count: self.usage.cached_count,
            removed_cached_pixels: self.usage.cached_pixels,
        };
        self.requests.clear();
        self.decoded_cache.clear();
        self.usage = ImageResourceUsage::default();
        report
    }

    fn next_generation(&mut self) -> Result<ImageResourceGeneration, ImageResourceError> {
        let next = self
            .last_generation
            .checked_add(1)
            .ok_or(ImageResourceError::GenerationExhausted)?;
        self.last_generation = next;
        Ok(ImageResourceGeneration::new(next))
    }

    fn completion_disposition(&self, ticket: &ImageResourceTicket) -> ImageCompletionDisposition {
        let Some(stored) = self.requests.get(&ticket.request.node_id) else {
            return ImageCompletionDisposition::StaleRequest;
        };
        if stored.request != ticket.request {
            return ImageCompletionDisposition::StaleRequest;
        }
        if stored.generation != ticket.generation {
            return ImageCompletionDisposition::StaleGeneration;
        }
        if !matches!(stored.state, StoredImageState::Loading) {
            return ImageCompletionDisposition::Duplicate;
        }
        ImageCompletionDisposition::Accepted
    }

    fn fail_exact_loading(
        &mut self,
        ticket: &ImageResourceTicket,
        message: &str,
    ) -> Result<(), ImageResourceError> {
        let loading_count = self.usage.loading_count.checked_sub(1).ok_or(
            ImageResourceError::AccountingInvariant {
                invariant: "failed completion without a loading reservation",
            },
        )?;
        let Some(stored) = self.requests.get_mut(&ticket.request.node_id) else {
            return Err(ImageResourceError::AccountingInvariant {
                invariant: "exact loading request disappeared before failure was recorded",
            });
        };
        stored.state = StoredImageState::Failed {
            message: BoundedText::new(message, MAX_IMAGE_RESOURCE_ERROR_BYTES),
        };
        self.usage.loading_count = loading_count;
        Ok(())
    }

    fn usage_after_removing(
        &self,
        old: Option<&StoredImageRequest>,
    ) -> Result<ImageResourceUsage, ImageResourceError> {
        let Some(old) = old else {
            return Ok(self.usage);
        };
        let mut proposed = self.usage;
        proposed.tracked_count = proposed.tracked_count.checked_sub(1).ok_or(
            ImageResourceError::AccountingInvariant {
                invariant: "tracked request accounting underflow",
            },
        )?;
        match &old.state {
            StoredImageState::Loading => {
                proposed.loading_count = proposed.loading_count.checked_sub(1).ok_or(
                    ImageResourceError::AccountingInvariant {
                        invariant: "loading request accounting underflow",
                    },
                )?;
            }
            StoredImageState::Loaded { .. } => {}
            StoredImageState::Failed { .. } => {}
        }
        Ok(proposed)
    }

    fn prune_by(
        &mut self,
        mut keep: impl FnMut(&ImagePresentationRequest) -> bool,
    ) -> Result<ImagePruneReport, ImageResourceError> {
        let mut retained_usage = ImageResourceUsage {
            cached_count: self.usage.cached_count,
            cached_pixels: self.usage.cached_pixels,
            ..ImageResourceUsage::default()
        };
        let mut report = ImagePruneReport::default();
        for stored in self.requests.values() {
            if keep(&stored.request) {
                retained_usage.tracked_count = retained_usage.tracked_count.checked_add(1).ok_or(
                    ImageResourceError::AccountingInvariant {
                        invariant: "retained request count overflow",
                    },
                )?;
                match &stored.state {
                    StoredImageState::Loading => {
                        retained_usage.loading_count = retained_usage
                            .loading_count
                            .checked_add(1)
                            .ok_or(ImageResourceError::AccountingInvariant {
                                invariant: "retained loading count overflow",
                            })?;
                    }
                    StoredImageState::Loaded { .. } => {}
                    StoredImageState::Failed { .. } => {}
                }
            } else {
                report.removed_count = report.removed_count.checked_add(1).ok_or(
                    ImageResourceError::AccountingInvariant {
                        invariant: "pruned request count overflow",
                    },
                )?;
            }
        }
        self.requests.retain(|_, stored| keep(&stored.request));
        self.usage = retained_usage;
        Ok(report)
    }
}

fn decoded_image_metadata(handle: &RenderImage) -> Result<(u32, u32, u64), ImageResourceError> {
    let frame_count = handle.frame_count();
    if frame_count != 1 {
        return Err(ImageResourceError::InvalidFrameCount {
            actual: frame_count,
        });
    }
    let size = handle.size(0);
    let width = u32::try_from(size.width.0).map_err(|_| ImageResourceError::InvalidDimensions)?;
    let height = u32::try_from(size.height.0).map_err(|_| ImageResourceError::InvalidDimensions)?;
    if width == 0 || height == 0 {
        return Err(ImageResourceError::InvalidDimensions);
    }
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .ok_or(ImageResourceError::PixelCountOverflow)?;
    Ok((width, height, pixels))
}

fn request_belongs_to_projection(
    request: &ImagePresentationRequest,
    projection: &RichProjection,
) -> bool {
    if projection.revision() != request.revision {
        return false;
    }
    projection.blocks().iter().enumerate().any(|(index, _)| {
        projection.semantic_regions(index).is_some_and(|regions| {
            regions.iter().any(|region| {
                region.node_id == request.node_id
                    && region.source_span == request.source_span
                    && matches!(
                        &region.kind,
                        RichSemanticRegionKind::Image(descriptor)
                            if descriptor == &request.descriptor
                    )
            })
        })
    })
}
