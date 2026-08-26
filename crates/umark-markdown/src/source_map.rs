//! Owned mappings between semantic node IDs and typed document positions.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use umark_document::{SourceSpan, Utf8Offset};
use umark_render_model::RenderNodeId;

/// One immutable source-map relationship.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceMapEntry {
    /// Snapshot-local semantic node ID.
    pub id: RenderNodeId,
    /// Complete source extent.
    pub span: SourceSpan,
    /// Immediate structural parent, if any.
    pub parent: Option<RenderNodeId>,
    /// Containing top-level block, including the block itself.
    pub top_level: RenderNodeId,
}

/// Fully owned, queryable source geometry for a parsed document.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SourceMap {
    entries: Vec<SourceMapEntry>,
    index_by_id: BTreeMap<RenderNodeId, usize>,
    children_by_id: BTreeMap<RenderNodeId, Vec<RenderNodeId>>,
    position_order: Vec<usize>,
    /// Maximum span end through each position-order slot. Point queries use
    /// this interval prefix to stop before unrelated earlier blocks.
    position_prefix_max_end: Vec<usize>,
}

impl SourceMap {
    /// Returns the number of mapped nodes.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether no nodes are mapped.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates entries in source order, with outer spans before nested spans.
    pub fn entries(&self) -> impl Iterator<Item = &SourceMapEntry> {
        self.position_order
            .iter()
            .filter_map(|index| self.entries.get(*index))
    }

    /// Returns the source span for `id`.
    #[must_use]
    pub fn span_for_node(&self, id: RenderNodeId) -> Option<SourceSpan> {
        self.entry_for_node(id).map(|entry| entry.span)
    }

    /// Returns the immediate parent for `id`.
    #[must_use]
    pub fn parent_of(&self, id: RenderNodeId) -> Option<RenderNodeId> {
        self.entry_for_node(id).and_then(|entry| entry.parent)
    }

    /// Returns the direct children of `id`, or `None` when `id` is unknown.
    #[must_use]
    pub fn children_of(&self, id: RenderNodeId) -> Option<&[RenderNodeId]> {
        self.entry_for_node(id)?;
        Some(self.children_by_id.get(&id).map_or(&[], Vec::as_slice))
    }

    /// Returns all nodes containing `offset`, outermost first.
    ///
    /// The query works only on typed spans and never materializes Markdown text.
    #[must_use]
    pub fn nodes_containing(&self, offset: Utf8Offset) -> Vec<RenderNodeId> {
        let upper = self.position_order.partition_point(|index| {
            self.entries
                .get(*index)
                .is_some_and(|entry| entry.span.start().get() <= offset.get())
        });
        let mut matches = Vec::new();
        for position in (0..upper).rev() {
            if self.position_prefix_max_end[position] < offset.get() {
                break;
            }
            let Some(entry) = self.entries.get(self.position_order[position]) else {
                continue;
            };
            if span_contains_position(entry.span, offset) {
                matches.push((entry.id, self.depth_of(entry.id), entry.span.len_bytes()));
            }
        }
        matches.sort_by_key(|(id, depth, length)| (*depth, core::cmp::Reverse(*length), *id));
        matches.into_iter().map(|(id, _, _)| id).collect()
    }

    /// Returns the deepest mapped node containing `offset`.
    #[must_use]
    pub fn deepest_node_at(&self, offset: Utf8Offset) -> Option<RenderNodeId> {
        let upper = self.position_order.partition_point(|index| {
            self.entries
                .get(*index)
                .is_some_and(|entry| entry.span.start().get() <= offset.get())
        });
        let mut deepest = None;
        for position in (0..upper).rev() {
            if self.position_prefix_max_end[position] < offset.get() {
                break;
            }
            let Some(entry) = self.entries.get(self.position_order[position]) else {
                continue;
            };
            if !span_contains_position(entry.span, offset) {
                continue;
            }
            let key = (
                self.depth_of(entry.id),
                core::cmp::Reverse(entry.span.len_bytes()),
                entry.id,
            );
            if deepest.is_none_or(|(_, current_key)| key > current_key) {
                deepest = Some((entry.id, key));
            }
        }
        deepest.map(|(id, _)| id)
    }

    /// Returns the containing top-level block at `offset`.
    #[must_use]
    pub fn top_level_block_at(&self, offset: Utf8Offset) -> Option<RenderNodeId> {
        self.deepest_node_at(offset)
            .and_then(|id| self.entry_for_node(id))
            .map(|entry| entry.top_level)
    }

    fn entry_for_node(&self, id: RenderNodeId) -> Option<&SourceMapEntry> {
        self.index_by_id
            .get(&id)
            .and_then(|index| self.entries.get(*index))
    }

    fn depth_of(&self, id: RenderNodeId) -> usize {
        let mut depth = 0_usize;
        let mut current = self.parent_of(id);
        while let Some(parent) = current {
            depth += 1;
            current = self.parent_of(parent);
        }
        depth
    }
}

/// Construction failure for an internally inconsistent source map.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SourceMapBuildError {
    /// An existing ID was assigned different source geometry.
    ConflictingMapping {
        /// Reused ID.
        id: RenderNodeId,
        /// Previously registered span.
        existing: SourceSpan,
        /// Conflicting span.
        replacement: SourceSpan,
    },
    /// A child references a parent that has not been registered.
    UnknownParent {
        /// Child being registered.
        child: RenderNodeId,
        /// Missing parent.
        parent: RenderNodeId,
    },
    /// A child span is not wholly contained by its parent span.
    ChildOutsideParent {
        /// Child being registered.
        child: RenderNodeId,
        /// Parent being referenced.
        parent: RenderNodeId,
        /// Child source extent.
        child_span: SourceSpan,
        /// Parent source extent.
        parent_span: SourceSpan,
    },
    /// A node references a top-level block that has not been registered.
    UnknownTopLevel {
        /// Node being registered.
        id: RenderNodeId,
        /// Missing top-level block.
        top_level: RenderNodeId,
    },
    /// A node lies outside its declared top-level block.
    OutsideTopLevel {
        /// Node being registered.
        id: RenderNodeId,
        /// Declared top-level block.
        top_level: RenderNodeId,
        /// Node source extent.
        span: SourceSpan,
        /// Top-level block source extent.
        top_level_span: SourceSpan,
    },
}

impl fmt::Display for SourceMapBuildError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConflictingMapping {
                id,
                existing,
                replacement,
            } => write!(
                formatter,
                "node {id} has conflicting source spans {existing:?} and {replacement:?}"
            ),
            Self::UnknownParent { child, parent } => {
                write!(formatter, "node {child} references unknown parent {parent}")
            }
            Self::ChildOutsideParent { child, parent, .. } => {
                write!(formatter, "node {child} lies outside parent {parent}")
            }
            Self::UnknownTopLevel { id, top_level } => write!(
                formatter,
                "node {id} references unknown top-level block {top_level}"
            ),
            Self::OutsideTopLevel { id, top_level, .. } => {
                write!(
                    formatter,
                    "node {id} lies outside top-level block {top_level}"
                )
            }
        }
    }
}

impl Error for SourceMapBuildError {}

/// Strict crate-internal source-map builder.
#[derive(Debug, Default)]
pub(crate) struct SourceMapBuilder {
    map: SourceMap,
}

impl SourceMapBuilder {
    /// Creates an empty builder.
    pub(crate) const fn new() -> Self {
        Self {
            map: SourceMap {
                entries: Vec::new(),
                index_by_id: BTreeMap::new(),
                children_by_id: BTreeMap::new(),
                position_order: Vec::new(),
                position_prefix_max_end: Vec::new(),
            },
        }
    }

    /// Registers one node after validating parent and top-level containment.
    pub(crate) fn add(
        &mut self,
        id: RenderNodeId,
        span: SourceSpan,
        parent: Option<RenderNodeId>,
        top_level: Option<RenderNodeId>,
    ) -> Result<(), SourceMapBuildError> {
        let resolved_top_level = match (top_level, parent) {
            (Some(top_level), _) => top_level,
            (None, Some(parent_id)) => self
                .map
                .entry_for_node(parent_id)
                .map(|entry| entry.top_level)
                .ok_or(SourceMapBuildError::UnknownParent {
                    child: id,
                    parent: parent_id,
                })?,
            (None, None) => id,
        };
        if let Some(existing) = self.map.entry_for_node(id) {
            if existing.span == span
                && existing.parent == parent
                && existing.top_level == resolved_top_level
            {
                return Ok(());
            }
            return Err(SourceMapBuildError::ConflictingMapping {
                id,
                existing: existing.span,
                replacement: span,
            });
        }

        if parent.is_some() && resolved_top_level == id {
            return Err(SourceMapBuildError::UnknownTopLevel {
                id,
                top_level: resolved_top_level,
            });
        }

        if let Some(parent_id) = parent {
            let parent_span =
                self.map
                    .span_for_node(parent_id)
                    .ok_or(SourceMapBuildError::UnknownParent {
                        child: id,
                        parent: parent_id,
                    })?;
            if !span_contains_span(parent_span, span) {
                return Err(SourceMapBuildError::ChildOutsideParent {
                    child: id,
                    parent: parent_id,
                    child_span: span,
                    parent_span,
                });
            }
        }

        if resolved_top_level != id {
            let top_level_span = self.map.span_for_node(resolved_top_level).ok_or(
                SourceMapBuildError::UnknownTopLevel {
                    id,
                    top_level: resolved_top_level,
                },
            )?;
            if !span_contains_span(top_level_span, span) {
                return Err(SourceMapBuildError::OutsideTopLevel {
                    id,
                    top_level: resolved_top_level,
                    span,
                    top_level_span,
                });
            }
        }

        let index = self.map.entries.len();
        self.map.entries.push(SourceMapEntry {
            id,
            span,
            parent,
            top_level: resolved_top_level,
        });
        self.map.index_by_id.insert(id, index);
        self.map.children_by_id.entry(id).or_default();
        if let Some(parent_id) = parent {
            self.map
                .children_by_id
                .entry(parent_id)
                .or_default()
                .push(id);
        }
        Ok(())
    }

    /// Finalizes the immutable map.
    pub(crate) fn finish(mut self) -> SourceMap {
        let mut ordered_entries: Vec<_> = self
            .map
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                (
                    entry.span.start(),
                    core::cmp::Reverse(entry.span.end()),
                    entry.id,
                    index,
                )
            })
            .collect();
        ordered_entries.sort_unstable();
        self.map.position_order = ordered_entries
            .into_iter()
            .map(|(_, _, _, index)| index)
            .collect();
        let mut max_end = 0usize;
        self.map.position_prefix_max_end = self
            .map
            .position_order
            .iter()
            .map(|index| {
                if let Some(entry) = self.map.entries.get(*index) {
                    max_end = max_end.max(entry.span.end().get());
                }
                max_end
            })
            .collect();
        self.map
    }
}

const fn span_contains_span(parent: SourceSpan, child: SourceSpan) -> bool {
    parent.start().get() <= child.start().get() && child.end().get() <= parent.end().get()
}

const fn span_contains_position(span: SourceSpan, offset: Utf8Offset) -> bool {
    span.contains(offset) || (span.is_empty() && span.start().get() == offset.get())
}

#[cfg(test)]
mod tests {
    use umark_document::{SourceSpan, Utf8Offset};
    use umark_render_model::RenderNodeId;

    use super::{SourceMapBuildError, SourceMapBuilder};

    fn node_id(value: u64) -> RenderNodeId {
        match RenderNodeId::try_new(value) {
            Ok(id) => id,
            Err(error) => panic!("test node ID must be valid: {error}"),
        }
    }

    fn span(start: usize, end: usize) -> SourceSpan {
        match SourceSpan::try_new(Utf8Offset::new(start), Utf8Offset::new(end)) {
            Ok(span) => span,
            Err(error) => panic!("test span must be ordered: {error}"),
        }
    }

    #[test]
    fn queries_preserve_tree_geometry() {
        let mut builder = SourceMapBuilder::new();
        assert_eq!(builder.add(node_id(1), span(0, 20), None, None), Ok(()));
        assert_eq!(
            builder.add(node_id(2), span(2, 18), Some(node_id(1)), None),
            Ok(())
        );
        assert_eq!(
            builder.add(node_id(3), span(5, 8), Some(node_id(2)), None),
            Ok(())
        );
        let map = builder.finish();

        assert_eq!(map.span_for_node(node_id(2)), Some(span(2, 18)));
        assert_eq!(map.parent_of(node_id(3)), Some(node_id(2)));
        assert_eq!(map.children_of(node_id(2)), Some(&[node_id(3)][..]));
        assert_eq!(
            map.nodes_containing(Utf8Offset::new(6)),
            vec![node_id(1), node_id(2), node_id(3)]
        );
        assert_eq!(map.deepest_node_at(Utf8Offset::new(6)), Some(node_id(3)));
        assert_eq!(map.top_level_block_at(Utf8Offset::new(6)), Some(node_id(1)));
    }

    #[test]
    fn child_outside_parent_is_rejected() {
        let mut builder = SourceMapBuilder::new();
        assert_eq!(builder.add(node_id(1), span(0, 5), None, None), Ok(()));
        assert_eq!(
            builder.add(node_id(2), span(4, 6), Some(node_id(1)), None),
            Err(SourceMapBuildError::ChildOutsideParent {
                child: node_id(2),
                parent: node_id(1),
                child_span: span(4, 6),
                parent_span: span(0, 5),
            })
        );
    }

    #[test]
    fn conflicting_mapping_is_rejected() {
        let mut builder = SourceMapBuilder::new();
        assert_eq!(builder.add(node_id(1), span(0, 5), None, None), Ok(()));
        assert!(matches!(
            builder.add(node_id(1), span(0, 4), None, None),
            Err(SourceMapBuildError::ConflictingMapping { .. })
        ));
    }
}
