//! Variable-height top-level block virtualization.
//!
//! The planner is renderer and executor neutral. It maintains a Fenwick height
//! index so visible-range, reveal, and measurement replacement remain
//! logarithmic in the number of top-level blocks.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;

use umark_render_model::RenderNodeId;

/// Default vertical overscan above and below the viewport.
pub const DEFAULT_OVERSCAN_PIXELS: f32 = 480.0;
/// Default upper bound for retained measured block heights.
pub const DEFAULT_MEASUREMENT_CACHE_CAPACITY: usize = 2_048;
/// Hard ceiling for top-level Preview blocks mounted by one frame plan.
pub const MAX_MOUNTED_BLOCKS: usize = 512;

const MIN_HEIGHT: f32 = 0.0;
const DEFAULT_VIEWPORT_WIDTH: f32 = 720.0;

/// Scroll geometry used by the pure preview layout planner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewViewport {
    /// Available content width in logical pixels.
    pub width: f32,
    /// Visible height in logical pixels.
    pub height: f32,
    /// Non-negative distance from the document top.
    pub scroll_y: f32,
}

impl PreviewViewport {
    /// Creates sanitized finite viewport geometry.
    #[must_use]
    pub fn new(width: f32, height: f32, scroll_y: f32) -> Self {
        Self {
            width: finite_non_negative(width).max(1.0),
            height: finite_non_negative(height),
            scroll_y: finite_non_negative(scroll_y),
        }
    }
}

impl Default for PreviewViewport {
    fn default() -> Self {
        Self::new(DEFAULT_VIEWPORT_WIDTH, 720.0, 0.0)
    }
}

/// Estimated height for one top-level semantic block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewBlockEstimate {
    /// Top-level render node.
    pub node_id: RenderNodeId,
    /// Estimated logical-pixel height including block spacing.
    pub height: f32,
}

impl PreviewBlockEstimate {
    /// Creates an estimate, converting non-finite or negative heights to zero.
    #[must_use]
    pub fn new(node_id: RenderNodeId, height: f32) -> Self {
        Self {
            node_id,
            height: finite_non_negative(height),
        }
    }
}

/// A measured block height tied to the width at which it was measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewBlockMeasurement {
    /// Top-level render node.
    pub node_id: RenderNodeId,
    /// Measurement width in logical pixels.
    pub width: f32,
    /// Measured height in logical pixels.
    pub height: f32,
}

impl PreviewBlockMeasurement {
    /// Creates a sanitized measurement.
    #[must_use]
    pub fn new(node_id: RenderNodeId, width: f32, height: f32) -> Self {
        Self {
            node_id,
            width: finite_non_negative(width).max(1.0),
            height: finite_non_negative(height),
        }
    }
}

/// A stable scroll position expressed relative to a semantic top-level block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewScrollAnchor {
    /// Anchored top-level node.
    pub node_id: RenderNodeId,
    /// Distance from the block top to the viewport top.
    pub offset_within_block: f32,
}

/// Scroll correction produced after a measured height replaces an estimate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewAnchorAdjustment {
    /// Scroll position before applying the measurement.
    pub previous_scroll_y: f32,
    /// Scroll position preserving the same semantic anchor.
    pub adjusted_scroll_y: f32,
}

/// Visible top-level block range plus spacer geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewVisibleRange {
    /// Overscanned half-open top-level block range.
    pub blocks: Range<usize>,
    /// Height represented by the leading spacer.
    pub top_spacer: f32,
    /// Height represented by the trailing spacer.
    pub bottom_spacer: f32,
    /// Estimated total document height.
    pub total_height: f32,
    /// First block actually intersecting the viewport, before overscan.
    pub first_viewport_block: Option<usize>,
}

/// Capacity-bounded cache of width-specific block measurements.
#[derive(Clone, Debug)]
pub struct PreviewLayoutCache {
    capacity: usize,
    entries: HashMap<RenderNodeId, PreviewBlockMeasurement>,
    recency: VecDeque<RenderNodeId>,
}

impl PreviewLayoutCache {
    /// Creates a cache retaining at most `capacity` measurements.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: HashMap::new(),
            recency: VecDeque::new(),
        }
    }

    /// Number of retained measurements.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no measurements are retained.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Maximum number of measurements retained.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Looks up a measurement without changing its width contract.
    #[must_use]
    pub fn get(&self, node_id: RenderNodeId) -> Option<PreviewBlockMeasurement> {
        self.entries.get(&node_id).copied()
    }

    /// Inserts or replaces one measurement and evicts the oldest entry.
    pub fn record(&mut self, measurement: PreviewBlockMeasurement) {
        if self.capacity == 0 {
            return;
        }
        self.recency
            .retain(|node_id| *node_id != measurement.node_id);
        self.recency.push_back(measurement.node_id);
        self.entries.insert(measurement.node_id, measurement);
        while self.entries.len() > self.capacity {
            let Some(oldest) = self.recency.pop_front() else {
                self.entries.clear();
                break;
            };
            self.entries.remove(&oldest);
        }
    }

    /// Removes every cached measurement.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.recency.clear();
    }
}

impl Default for PreviewLayoutCache {
    fn default() -> Self {
        Self::new(DEFAULT_MEASUREMENT_CACHE_CAPACITY)
    }
}

/// Pure variable-height layout planner for top-level render blocks.
#[derive(Clone, Debug)]
pub struct PreviewLayoutPlanner {
    node_ids: Vec<RenderNodeId>,
    base_heights: Vec<f32>,
    positions: HashMap<RenderNodeId, usize>,
    heights: HeightIndex,
    width: f32,
    overscan: f32,
    cache: PreviewLayoutCache,
}

impl PreviewLayoutPlanner {
    /// Creates a planner with the default overscan and cache bound.
    #[must_use]
    pub fn new(estimates: Vec<PreviewBlockEstimate>, width: f32) -> Self {
        Self::with_configuration(
            estimates,
            width,
            DEFAULT_OVERSCAN_PIXELS,
            DEFAULT_MEASUREMENT_CACHE_CAPACITY,
        )
    }

    /// Creates a planner with explicit resource bounds.
    #[must_use]
    pub fn with_configuration(
        estimates: Vec<PreviewBlockEstimate>,
        width: f32,
        overscan: f32,
        cache_capacity: usize,
    ) -> Self {
        let node_ids: Vec<_> = estimates.iter().map(|estimate| estimate.node_id).collect();
        let base_heights: Vec<_> = estimates
            .iter()
            .map(|estimate| finite_non_negative(estimate.height))
            .collect();
        let positions = node_ids
            .iter()
            .copied()
            .enumerate()
            .map(|(index, node_id)| (node_id, index))
            .collect();
        Self {
            node_ids,
            base_heights: base_heights.clone(),
            positions,
            heights: HeightIndex::new(&base_heights),
            width: finite_non_negative(width).max(1.0),
            overscan: finite_non_negative(overscan),
            cache: PreviewLayoutCache::new(cache_capacity),
        }
    }

    /// Number of top-level blocks indexed by the planner.
    #[must_use]
    pub fn len(&self) -> usize {
        self.node_ids.len()
    }

    /// Whether the document has no top-level blocks.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.node_ids.is_empty()
    }

    /// Width for which estimates and measurements are valid.
    #[must_use]
    pub const fn width(&self) -> f32 {
        self.width
    }

    /// Measurement cache for observability and testing.
    #[must_use]
    pub const fn layout_cache(&self) -> &PreviewLayoutCache {
        &self.cache
    }

    /// Estimated total height.
    #[must_use]
    pub fn total_height(&self) -> f32 {
        self.heights.total()
    }

    /// Returns the current estimated or measured height at an index.
    #[must_use]
    pub fn height_at(&self, index: usize) -> Option<f32> {
        (index < self.len()).then(|| self.heights.value(index))
    }

    /// Returns the indexed top-level position of a node.
    #[must_use]
    pub fn position_of(&self, node_id: RenderNodeId) -> Option<usize> {
        self.positions.get(&node_id).copied()
    }

    /// Returns the estimated top edge of a node.
    #[must_use]
    pub fn offset_of(&self, node_id: RenderNodeId) -> Option<f32> {
        self.position_of(node_id)
            .map(|position| self.heights.prefix(position))
    }

    /// Computes visible blocks with bounded vertical overscan.
    #[must_use]
    pub fn visible_range(&self, viewport: PreviewViewport) -> PreviewVisibleRange {
        let total_height = self.total_height();
        if self.is_empty() {
            return PreviewVisibleRange {
                blocks: 0..0,
                top_spacer: 0.0,
                bottom_spacer: 0.0,
                total_height,
                first_viewport_block: None,
            };
        }

        let maximum_scroll = (total_height - viewport.height).max(0.0);
        let scroll_y = viewport.scroll_y.clamp(0.0, maximum_scroll);
        let visible_start = self.heights.block_at(scroll_y);
        let overscanned_start = self.heights.block_at((scroll_y - self.overscan).max(0.0));
        let overscanned_bottom = (scroll_y + viewport.height + self.overscan).min(total_height);
        let overscanned_end = if overscanned_bottom >= total_height {
            self.len()
        } else {
            self.heights.block_at(overscanned_bottom).saturating_add(1)
        }
        .min(overscanned_start.saturating_add(MAX_MOUNTED_BLOCKS))
        .min(self.len());
        let top_spacer = self.heights.prefix(overscanned_start);
        let rendered_height = self.heights.range(overscanned_start..overscanned_end);

        PreviewVisibleRange {
            blocks: overscanned_start..overscanned_end,
            top_spacer,
            bottom_spacer: (total_height - top_spacer - rendered_height).max(0.0),
            total_height,
            first_viewport_block: Some(visible_start),
        }
    }

    /// Captures the semantic block currently at the viewport top.
    #[must_use]
    pub fn scroll_anchor(&self, scroll_y: f32) -> Option<PreviewScrollAnchor> {
        if self.is_empty() {
            return None;
        }
        let scroll_y = finite_non_negative(scroll_y).min(self.total_height());
        let index = self.heights.block_at(scroll_y);
        Some(PreviewScrollAnchor {
            node_id: self.node_ids[index],
            offset_within_block: (scroll_y - self.heights.prefix(index)).max(0.0),
        })
    }

    /// Resolves an anchor against the current indexed document.
    #[must_use]
    pub fn scroll_for_anchor(&self, anchor: PreviewScrollAnchor) -> Option<f32> {
        let position = self.position_of(anchor.node_id)?;
        let height = self.heights.value(position);
        Some(
            self.heights.prefix(position)
                + finite_non_negative(anchor.offset_within_block).min(height),
        )
    }

    /// Replaces one estimate with a measurement while preserving the scroll anchor.
    #[must_use]
    pub fn record_measurement(
        &mut self,
        measurement: PreviewBlockMeasurement,
        current_scroll_y: f32,
    ) -> PreviewAnchorAdjustment {
        let previous_scroll_y = finite_non_negative(current_scroll_y);
        let anchor = self.scroll_anchor(previous_scroll_y);
        if approximately_equal(measurement.width, self.width)
            && let Some(position) = self.position_of(measurement.node_id)
        {
            self.cache.record(measurement);
            self.heights
                .set(position, finite_non_negative(measurement.height));
        }
        let adjusted_scroll_y = anchor
            .and_then(|anchor| self.scroll_for_anchor(anchor))
            .unwrap_or(previous_scroll_y)
            .min(self.total_height());
        PreviewAnchorAdjustment {
            previous_scroll_y,
            adjusted_scroll_y,
        }
    }

    /// Invalidates width-specific measurements and installs new estimates.
    pub fn invalidate_width(&mut self, width: f32, estimates: Vec<PreviewBlockEstimate>) {
        self.replace_estimates(estimates, finite_non_negative(width).max(1.0));
    }

    /// Invalidates theme-sensitive measurements while retaining the width.
    pub fn invalidate_theme(&mut self, estimates: Vec<PreviewBlockEstimate>) {
        self.replace_estimates(estimates, self.width);
    }

    fn replace_estimates(&mut self, estimates: Vec<PreviewBlockEstimate>, width: f32) {
        self.node_ids = estimates.iter().map(|estimate| estimate.node_id).collect();
        self.base_heights = estimates
            .iter()
            .map(|estimate| finite_non_negative(estimate.height))
            .collect();
        self.positions = self
            .node_ids
            .iter()
            .copied()
            .enumerate()
            .map(|(index, node_id)| (node_id, index))
            .collect();
        self.heights = HeightIndex::new(&self.base_heights);
        self.width = width;
        self.cache.clear();
    }
}

#[derive(Clone, Debug)]
struct HeightIndex {
    values: Vec<f32>,
    fenwick: Vec<f32>,
}

impl HeightIndex {
    fn new(values: &[f32]) -> Self {
        let mut this = Self {
            values: vec![0.0; values.len()],
            fenwick: vec![0.0; values.len().saturating_add(1)],
        };
        for (index, value) in values.iter().copied().enumerate() {
            this.set(index, value);
        }
        this
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(previous) = self.values.get_mut(index) else {
            return;
        };
        let value = finite_non_negative(value).max(MIN_HEIGHT);
        let delta = value - *previous;
        *previous = value;
        let mut cursor = index.saturating_add(1);
        while cursor < self.fenwick.len() {
            self.fenwick[cursor] += delta;
            cursor += cursor & cursor.wrapping_neg();
        }
    }

    fn value(&self, index: usize) -> f32 {
        self.values.get(index).copied().unwrap_or_default()
    }

    fn prefix(&self, end: usize) -> f32 {
        let mut cursor = end.min(self.values.len());
        let mut sum = 0.0;
        while cursor > 0 {
            sum += self.fenwick[cursor];
            cursor &= cursor - 1;
        }
        sum
    }

    fn range(&self, range: Range<usize>) -> f32 {
        self.prefix(range.end) - self.prefix(range.start)
    }

    fn total(&self) -> f32 {
        self.prefix(self.values.len())
    }

    fn block_at(&self, offset: f32) -> usize {
        if self.values.is_empty() {
            return 0;
        }
        let target = finite_non_negative(offset).min(self.total());
        let mut index = 0usize;
        let mut accumulated = 0.0f32;
        let mut step = highest_power_of_two_at_most(self.values.len());
        while step != 0 {
            let next = index.saturating_add(step);
            if next <= self.values.len() && accumulated + self.fenwick[next] <= target {
                index = next;
                accumulated += self.fenwick[next];
            }
            step >>= 1;
        }
        index.min(self.values.len().saturating_sub(1))
    }
}

fn highest_power_of_two_at_most(value: usize) -> usize {
    if value == 0 {
        0
    } else {
        1usize << (usize::BITS - 1 - value.leading_zeros())
    }
}

fn finite_non_negative(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn approximately_equal(left: f32, right: f32) -> bool {
    (left - right).abs() <= 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: u64) -> RenderNodeId {
        match RenderNodeId::try_new(value) {
            Ok(node_id) => node_id,
            Err(error) => panic!("test node ID must be non-zero: {error}"),
        }
    }

    fn estimates(count: usize, height: f32) -> Vec<PreviewBlockEstimate> {
        (0..count)
            .map(|index| PreviewBlockEstimate::new(id(index as u64 + 1), height))
            .collect()
    }

    #[test]
    fn empty_first_middle_and_last_ranges_are_safe() {
        let empty = PreviewLayoutPlanner::new(Vec::new(), 700.0);
        assert_eq!(
            empty.visible_range(PreviewViewport::new(700.0, 300.0, 0.0)),
            PreviewVisibleRange {
                blocks: 0..0,
                top_spacer: 0.0,
                bottom_spacer: 0.0,
                total_height: 0.0,
                first_viewport_block: None,
            }
        );

        let planner = PreviewLayoutPlanner::with_configuration(estimates(100, 20.0), 700.0, 0.0, 8);
        assert_eq!(
            planner
                .visible_range(PreviewViewport::new(700.0, 100.0, 0.0))
                .blocks,
            0..6
        );
        assert_eq!(
            planner
                .visible_range(PreviewViewport::new(700.0, 100.0, 900.0))
                .blocks,
            45..51
        );
        assert_eq!(
            planner
                .visible_range(PreviewViewport::new(700.0, 100.0, 1_900.0))
                .blocks,
            95..100
        );
    }

    #[test]
    fn overscan_adds_only_nearby_blocks() {
        let planner =
            PreviewLayoutPlanner::with_configuration(estimates(100, 20.0), 700.0, 40.0, 8);
        let range = planner.visible_range(PreviewViewport::new(700.0, 100.0, 900.0));
        assert_eq!(range.blocks, 43..53);
        assert_eq!(range.top_spacer, 860.0);
        assert_eq!(range.bottom_spacer, 940.0);
    }

    #[test]
    fn variable_measurements_preserve_anchor() {
        let mut planner =
            PreviewLayoutPlanner::with_configuration(estimates(20, 20.0), 700.0, 0.0, 8);
        let anchor_before = planner.scroll_anchor(205.0);
        let adjustment =
            planner.record_measurement(PreviewBlockMeasurement::new(id(2), 700.0, 100.0), 205.0);
        assert_eq!(
            anchor_before,
            planner.scroll_anchor(adjustment.adjusted_scroll_y)
        );
        assert_eq!(adjustment.adjusted_scroll_y, 285.0);
    }

    #[test]
    fn width_and_theme_invalidation_clear_measurements() {
        let mut planner = PreviewLayoutPlanner::new(estimates(4, 20.0), 700.0);
        let _ = planner.record_measurement(PreviewBlockMeasurement::new(id(1), 700.0, 80.0), 0.0);
        assert_eq!(planner.layout_cache().len(), 1);
        planner.invalidate_width(500.0, estimates(4, 30.0));
        assert!(planner.layout_cache().is_empty());
        assert_eq!(planner.total_height(), 120.0);
        let _ = planner.record_measurement(PreviewBlockMeasurement::new(id(1), 500.0, 90.0), 0.0);
        planner.invalidate_theme(estimates(4, 35.0));
        assert!(planner.layout_cache().is_empty());
        assert_eq!(planner.total_height(), 140.0);
    }

    #[test]
    fn cache_never_exceeds_capacity_and_replacement_is_unique() {
        let mut planner =
            PreviewLayoutPlanner::with_configuration(estimates(20, 20.0), 700.0, 0.0, 3);
        for value in 1..=10 {
            let _ = planner.record_measurement(
                PreviewBlockMeasurement::new(id(value), 700.0, value as f32),
                0.0,
            );
        }
        assert_eq!(planner.layout_cache().len(), 3);
        assert!(planner.layout_cache().get(id(1)).is_none());
        assert!(planner.layout_cache().get(id(10)).is_some());
    }

    #[test]
    fn reveal_offsets_and_missing_nodes_are_explicit() {
        let planner = PreviewLayoutPlanner::new(estimates(5, 30.0), 700.0);
        assert_eq!(planner.offset_of(id(4)), Some(90.0));
        assert_eq!(planner.offset_of(id(99)), None);
    }

    #[test]
    fn ten_mib_equivalent_many_block_plan_remains_bounded() {
        let block_count = (10 * 1024 * 1024) / 512;
        let planner = PreviewLayoutPlanner::new(estimates(block_count, 24.0), 700.0);
        let range = planner.visible_range(PreviewViewport::new(
            700.0,
            800.0,
            planner.total_height() / 2.0,
        ));
        assert!(range.blocks.len() < 100);
        assert!(range.blocks.len() <= MAX_MOUNTED_BLOCKS);
        assert!(range.top_spacer > 0.0);
        assert!(range.bottom_spacer > 0.0);
    }

    #[test]
    fn tiny_blocks_cannot_exceed_the_per_frame_mount_ceiling() {
        let planner = PreviewLayoutPlanner::new(estimates(10_000, 0.001), 700.0);
        let range = planner.visible_range(PreviewViewport::new(700.0, 10_000.0, 0.0));
        assert_eq!(range.blocks.len(), MAX_MOUNTED_BLOCKS);
    }
}
