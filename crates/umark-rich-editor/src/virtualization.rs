//! Variable-height block virtualization for Rich Editor rendering.
//!
//! The planner stores one measured height per projected block plus a prefix
//! table. It never owns source text or GPUI views. The focused composition
//! block is forcibly mounted even when outside the ordinary overscan range so
//! candidate-window geometry remains available.

use core::fmt;
use std::collections::BTreeMap;
use std::ops::Range;

/// Default estimated paragraph height before first measurement.
pub const DEFAULT_BLOCK_HEIGHT: f32 = 28.0;
/// Extra viewport heights retained above and below the visible range.
pub const OVERSCAN_VIEWPORTS: f32 = 1.0;
/// Maximum source bytes shaped as one interactive block.
pub const MAX_INTERACTIVE_BLOCK_BYTES: usize = 256 * 1024;
/// Maximum blocks retained by one frame plan, excluding the required active
/// composition block.
pub const MAX_MOUNTED_BLOCKS: usize = 512;

/// Why one projected block must use a conservative fallback surface.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockFallbackReason {
    /// The block exceeds bounded interactive shaping limits.
    SourceTooLarge,
}

/// A bounded mounted-block plan for one frame.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MountedBlockPlan {
    ordinary: Range<usize>,
    forced: Option<usize>,
}

impl MountedBlockPlan {
    /// Ordinary contiguous visible-plus-overscan block range.
    #[must_use]
    pub const fn ordinary(&self) -> &Range<usize> {
        &self.ordinary
    }

    /// Offscreen composition block added to the plan, if needed.
    #[must_use]
    pub const fn forced(&self) -> Option<usize> {
        self.forced
    }

    /// Iterates mounted indices exactly once in ascending ordinary order,
    /// followed by an offscreen forced index when one exists.
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.ordinary.clone().chain(self.forced)
    }

    /// Returns whether a block is mounted by this plan.
    #[must_use]
    pub fn contains(&self, index: usize) -> bool {
        self.ordinary.contains(&index) || self.forced == Some(index)
    }
}

/// Invalid virtualization input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VirtualizationError {
    /// A height was non-finite or non-positive.
    InvalidHeight {
        /// Requested height.
        height: f32,
    },
    /// A measured index did not exist.
    InvalidBlockIndex {
        /// Requested block.
        index: usize,
        /// Current block count.
        block_count: usize,
    },
    /// Prefix arithmetic exceeded a finite `f32` value.
    HeightOverflow,
}

impl fmt::Display for VirtualizationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHeight { height } => write!(formatter, "invalid block height {height}"),
            Self::InvalidBlockIndex { index, block_count } => {
                write!(
                    formatter,
                    "block index {index} outside {block_count} blocks"
                )
            }
            Self::HeightOverflow => formatter.write_str("block height prefix overflow"),
        }
    }
}

impl std::error::Error for VirtualizationError {}

/// Measured block heights and an O(log n) position index.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockViewportIndex {
    heights: Vec<f32>,
    prefix: Vec<f32>,
    generation: u64,
}

impl BlockViewportIndex {
    /// Creates an empty position index without fallible geometry input.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            heights: Vec::new(),
            prefix: vec![0.0],
            generation: 0,
        }
    }

    /// Creates an index with the same estimate for every projected block.
    ///
    /// # Errors
    ///
    /// Returns [`VirtualizationError::InvalidHeight`] for an invalid estimate
    /// or [`VirtualizationError::HeightOverflow`] when the prefix is not
    /// representable.
    pub fn with_estimate(
        block_count: usize,
        estimated_height: f32,
    ) -> Result<Self, VirtualizationError> {
        validate_height(estimated_height)?;
        let heights = vec![estimated_height; block_count];
        let prefix = build_prefix(&heights)?;
        Ok(Self {
            heights,
            prefix,
            generation: 0,
        })
    }

    /// Number of indexed blocks.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.heights.len()
    }

    /// Monotonic generation of the current height prefix within this index.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether no projected blocks are indexed.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    /// Total estimated/measured content height.
    #[must_use]
    pub fn total_height(&self) -> f32 {
        self.prefix
            .last()
            .copied()
            .map_or(0.0, core::convert::identity)
    }

    /// Top y of one block.
    #[must_use]
    pub fn block_top(&self, index: usize) -> Option<f32> {
        self.prefix.get(index).copied()
    }

    /// Current height of one block.
    #[must_use]
    pub fn block_height(&self, index: usize) -> Option<f32> {
        self.heights.get(index).copied()
    }

    /// Replaces one estimate with a measured height.
    ///
    /// # Errors
    ///
    /// Invalid geometry leaves the index unchanged.
    pub fn set_measured_height(
        &mut self,
        index: usize,
        height: f32,
    ) -> Result<bool, VirtualizationError> {
        validate_height(height)?;
        let Some(current) = self.heights.get(index).copied() else {
            return Err(VirtualizationError::InvalidBlockIndex {
                index,
                block_count: self.heights.len(),
            });
        };
        if current == height {
            return Ok(false);
        }
        let delta = height - current;
        for prefix in &self.prefix[index.saturating_add(1)..] {
            if !(*prefix + delta).is_finite() {
                return Err(VirtualizationError::HeightOverflow);
            }
        }
        self.heights[index] = height;
        for prefix in &mut self.prefix[index.saturating_add(1)..] {
            *prefix += delta;
        }
        self.generation = self.generation.saturating_add(1);
        Ok(true)
    }

    /// Applies one frame's bounded measurements with a single prefix rebuild.
    ///
    /// Duplicate indices use the final supplied height. All inputs and the
    /// complete candidate prefix are validated before the live index changes.
    /// This avoids cloning and rebuilding all block heights once per mounted
    /// block during prepaint.
    pub fn set_measured_heights(
        &mut self,
        measurements: &[(usize, f32)],
    ) -> Result<bool, VirtualizationError> {
        let mut replacements = BTreeMap::new();
        for (index, height) in measurements {
            validate_height(*height)?;
            if *index >= self.heights.len() {
                return Err(VirtualizationError::InvalidBlockIndex {
                    index: *index,
                    block_count: self.heights.len(),
                });
            }
            replacements.insert(*index, *height);
        }
        let changed = replacements
            .iter()
            .any(|(index, height)| self.heights[*index] != *height);
        if !changed {
            return Ok(false);
        }

        let mut prefix = Vec::with_capacity(self.heights.len().saturating_add(1));
        prefix.push(0.0);
        let mut total = 0.0_f32;
        for (index, current) in self.heights.iter().copied().enumerate() {
            let height = replacements
                .get(&index)
                .copied()
                .map_or(current, |value| value);
            total += height;
            if !total.is_finite() {
                return Err(VirtualizationError::HeightOverflow);
            }
            prefix.push(total);
        }
        for (index, height) in replacements {
            self.heights[index] = height;
        }
        self.prefix = prefix;
        self.generation = self.generation.saturating_add(1);
        Ok(true)
    }

    /// Invalidates only one block measurement while preserving every other
    /// measured height and prefix contribution.
    pub fn invalidate_measurement(
        &mut self,
        index: usize,
        estimated_height: f32,
    ) -> Result<bool, VirtualizationError> {
        self.set_measured_height(index, estimated_height)
    }

    /// Finds the block containing `y`, clamping finite negative positions to
    /// the first block and values beyond content to the last block.
    #[must_use]
    pub fn block_at_y(&self, y: f32) -> Option<usize> {
        if self.is_empty() || !y.is_finite() {
            return None;
        }
        let y = y.max(0.0);
        let upper = self.prefix.partition_point(|value| *value <= y);
        Some(upper.saturating_sub(1).min(self.len() - 1))
    }

    /// Plans visible blocks plus bounded overscan and an optional active
    /// composition block.
    #[must_use]
    pub fn plan(
        &self,
        scroll_y: f32,
        viewport_height: f32,
        active_composition_block: Option<usize>,
    ) -> MountedBlockPlan {
        if self.is_empty() || !scroll_y.is_finite() || !viewport_height.is_finite() {
            return MountedBlockPlan {
                ordinary: 0..0,
                forced: active_composition_block.filter(|index| *index < self.len()),
            };
        }
        let viewport_height = viewport_height.max(0.0);
        let overscan = viewport_height * OVERSCAN_VIEWPORTS;
        let start_y = (scroll_y.max(0.0) - overscan).max(0.0);
        let end_y = scroll_y.max(0.0) + viewport_height + overscan;
        let start = self.block_at_y(start_y).map_or(0, core::convert::identity);
        let natural_end = self
            .block_at_y(end_y)
            .map_or(start, |last| last.saturating_add(1));
        let end = natural_end
            .max(start.saturating_add(1))
            .min(start.saturating_add(MAX_MOUNTED_BLOCKS))
            .min(self.len());
        let ordinary = start..end;
        let forced = active_composition_block
            .filter(|index| *index < self.len() && !ordinary.contains(index));
        MountedBlockPlan { ordinary, forced }
    }
}

impl Default for BlockViewportIndex {
    fn default() -> Self {
        Self::empty()
    }
}

/// Classifies whether one source block can use bounded interactive shaping.
#[must_use]
pub const fn fallback_for_source_len(source_len: usize) -> Option<BlockFallbackReason> {
    if source_len > MAX_INTERACTIVE_BLOCK_BYTES {
        Some(BlockFallbackReason::SourceTooLarge)
    } else {
        None
    }
}

fn validate_height(height: f32) -> Result<(), VirtualizationError> {
    if height.is_finite() && height > 0.0 {
        Ok(())
    } else {
        Err(VirtualizationError::InvalidHeight { height })
    }
}

fn build_prefix(heights: &[f32]) -> Result<Vec<f32>, VirtualizationError> {
    let mut prefix = Vec::with_capacity(heights.len().saturating_add(1));
    prefix.push(0.0);
    let mut total = 0.0_f32;
    for height in heights {
        validate_height(*height)?;
        total += *height;
        if !total.is_finite() {
            return Err(VirtualizationError::HeightOverflow);
        }
        prefix.push(total);
    }
    Ok(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn must<T, E: fmt::Display>(result: Result<T, E>) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("unexpected error: {error}"),
        }
    }

    #[test]
    fn variable_heights_locate_blocks() {
        let mut index = must(BlockViewportIndex::with_estimate(4, 20.0));
        assert_eq!(index.set_measured_height(1, 40.0), Ok(true));
        assert_eq!(index.block_at_y(0.0), Some(0));
        assert_eq!(index.block_at_y(20.0), Some(1));
        assert_eq!(index.block_at_y(59.0), Some(1));
        assert_eq!(index.block_at_y(60.0), Some(2));
        assert_eq!(index.total_height(), 100.0);
    }

    #[test]
    fn offscreen_composition_block_is_forced() {
        let index = must(BlockViewportIndex::with_estimate(1_000, 20.0));
        let plan = index.plan(0.0, 100.0, Some(900));
        assert!(plan.ordinary().end <= MAX_MOUNTED_BLOCKS);
        assert_eq!(plan.forced(), Some(900));
        assert!(plan.contains(900));
    }

    #[test]
    fn giant_blocks_fail_closed() {
        assert_eq!(fallback_for_source_len(32), None);
        assert_eq!(
            fallback_for_source_len(MAX_INTERACTIVE_BLOCK_BYTES + 1),
            Some(BlockFallbackReason::SourceTooLarge)
        );
    }

    #[test]
    fn batch_measurement_rebuilds_once_and_is_atomic_on_error() {
        let mut index = must(BlockViewportIndex::with_estimate(5, 20.0));
        assert_eq!(
            index.set_measured_heights(&[(1, 30.0), (3, 50.0), (1, 40.0)]),
            Ok(true)
        );
        assert_eq!(index.block_top(2), Some(60.0));
        assert_eq!(index.block_top(4), Some(130.0));
        let before = index.clone();
        assert!(matches!(
            index.set_measured_heights(&[(2, 24.0), (99, 30.0)]),
            Err(VirtualizationError::InvalidBlockIndex { .. })
        ));
        assert_eq!(index, before);
    }

    #[test]
    fn local_invalidation_preserves_other_measurements_and_advances_generation() {
        let mut index = must(BlockViewportIndex::with_estimate(4, DEFAULT_BLOCK_HEIGHT));
        assert_eq!(
            index.set_measured_heights(&[(0, 40.0), (1, 120.0), (2, 60.0), (3, 80.0)]),
            Ok(true)
        );
        let generation = index.generation();
        assert_eq!(
            index.invalidate_measurement(1, DEFAULT_BLOCK_HEIGHT),
            Ok(true)
        );
        assert_eq!(index.generation(), generation + 1);
        assert_eq!(index.block_height(0), Some(40.0));
        assert_eq!(index.block_height(1), Some(DEFAULT_BLOCK_HEIGHT));
        assert_eq!(index.block_height(2), Some(60.0));
        assert_eq!(index.block_height(3), Some(80.0));
        assert_eq!(index.block_top(2), Some(40.0 + DEFAULT_BLOCK_HEIGHT));
    }

    #[test]
    fn hundred_thousand_block_plan_and_measurement_remain_bounded() {
        let mut index = must(BlockViewportIndex::with_estimate(100_000, 20.0));
        let plan = index.plan(900_000.0, 760.0, Some(99_999));
        let mounted: Vec<_> = plan.indices().collect();
        assert!(mounted.len() <= MAX_MOUNTED_BLOCKS + 1);
        let measurements: Vec<_> = mounted.iter().copied().map(|block| (block, 24.0)).collect();
        assert_eq!(index.set_measured_heights(&measurements), Ok(true));
        assert_eq!(index.len(), 100_000);
        assert!(index.total_height().is_finite());
    }
}
