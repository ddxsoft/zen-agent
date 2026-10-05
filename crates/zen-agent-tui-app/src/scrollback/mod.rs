mod height_cache;
mod prefix_index;
mod store;
mod viewport;

use std::collections::HashSet;

use crate::app::FoldPolicy;
use crate::render::{layout_segment, BlockRenderContext};
use crate::theme::{ColorDepth, Theme};
pub use height_cache::{HeightCache, HeightCacheKey, LayoutKey, SegmentLayout};
pub use prefix_index::{HeightLookup, PrefixHeightIndex};
pub use store::{
    RenderSegment, RichStoreStats, ScrollbackStore, SegmentId, StoreChange, MAX_SEGMENT_BYTES,
};
pub use viewport::{SegmentAnchor, ViewportState, VisibleSegmentRange, OVERSCAN_ROWS};

pub const BASE_THEME_ID: u64 = 0;
pub const BASE_COLOR_DEPTH: u8 = 0;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RenderWorkCounters {
    pub projected_blocks: u64,
    pub laid_out_segments: u64,
    pub painted_rows: u64,
    pub height_entries_examined: u64,
    pub index_nodes_visited: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollbackState {
    pub store: ScrollbackStore,
    pub heights: HeightCache,
    pub index: PrefixHeightIndex,
    pub viewport: ViewportState,
    pub layout: LayoutKey,
    render_work: RenderWorkCounters,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CapturedAnchor {
    anchor: SegmentAnchor,
    fallback: Option<AnchorFallback>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AnchorFallback {
    block_id: zen_agent_presentation::BlockId,
    edge: AnchorEdge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnchorEdge {
    Start,
    End,
}

impl Default for ScrollbackState {
    fn default() -> Self {
        Self {
            store: ScrollbackStore::default(),
            heights: HeightCache::default(),
            index: PrefixHeightIndex::default(),
            viewport: ViewportState::new(0),
            layout: LayoutKey {
                width: 0,
                theme_id: BASE_THEME_ID,
                color_depth: BASE_COLOR_DEPTH,
            },
            render_work: RenderWorkCounters::default(),
        }
    }
}

impl ScrollbackState {
    pub const fn render_work_counters(&self) -> RenderWorkCounters {
        self.render_work
    }

    pub fn replace_all(&mut self, blocks: Vec<crate::app::ConversationBlock>) -> StoreChange {
        let old_ids = self
            .store
            .blocks()
            .iter()
            .map(|block| block.block_id().clone())
            .collect::<HashSet<_>>();
        let mut anchor = self.capture_anchor();
        if let Some(captured) = anchor.as_mut() {
            captured.fallback = self.snapshot_fallback(&captured.anchor, &blocks);
        }
        let was_following = self.viewport.follow();
        let change = self.store.replace_all(blocks);
        let existing = self
            .store
            .blocks()
            .iter()
            .map(|block| block.block_id().clone())
            .collect::<HashSet<_>>();
        self.viewport.retain_folded_blocks(&existing);
        let postures = self
            .store
            .blocks()
            .iter()
            .map(|block| (block.block_id().clone(), block.fold_policy()))
            .collect::<Vec<_>>();
        for (block_id, policy) in postures {
            if policy == FoldPolicy::NeverCollapse {
                self.viewport.set_folded(block_id, false);
            } else if !old_ids.contains(&block_id) && policy == FoldPolicy::DefaultCollapsed {
                self.viewport.set_folded(block_id, true);
            }
        }
        self.invalidate_change(&change);
        self.reflow_change(&change);
        if was_following {
            self.follow_latest();
        } else {
            self.restore_anchor(anchor);
        }
        self.render_work.projected_blocks = self
            .render_work
            .projected_blocks
            .saturating_add(self.store.blocks().len() as u64);
        change
    }

    pub fn upsert(&mut self, block: crate::app::ConversationBlock) -> StoreChange {
        let block_id = block.block_id().clone();
        let fold_policy = block.fold_policy();
        let anchor = self.capture_anchor();
        let was_following = self.viewport.follow();
        let change = self.store.upsert(block);
        if !change.changed {
            return change;
        }
        if fold_policy == FoldPolicy::NeverCollapse {
            self.viewport.set_folded(block_id, false);
        } else if change.inserted_blocks == 1 && fold_policy == FoldPolicy::DefaultCollapsed {
            self.viewport.set_folded(block_id, true);
        }
        self.invalidate_change(&change);
        self.reflow_change(&change);
        if was_following {
            self.follow_latest();
        } else {
            self.restore_anchor(anchor);
            self.viewport
                .note_appended_blocks(change.inserted_blocks, &self.index);
        }
        self.render_work.projected_blocks = self
            .render_work
            .projected_blocks
            .saturating_add(change.examined_blocks.max(1) as u64);
        change
    }

    pub fn set_stream_posture(
        &mut self,
        block_id: zen_agent_presentation::BlockId,
        posture: crate::render::StreamPosture,
    ) -> bool {
        let anchor = self.capture_anchor();
        let was_following = self.viewport.follow();
        let change = self.store.set_stream_posture(&block_id, posture);
        if !change.changed {
            return false;
        }
        self.invalidate_change(&change);
        self.reflow_change(&change);
        if was_following {
            self.follow_latest();
        } else {
            self.restore_anchor(anchor);
        }
        true
    }

    pub fn resize(&mut self, width: u16, height: u16) -> bool {
        let next = LayoutKey {
            width,
            theme_id: self.layout.theme_id,
            color_depth: self.layout.color_depth,
        };
        if self.layout == next && self.viewport.height == height {
            return false;
        }
        let anchor = self.capture_anchor();
        let was_following = self.viewport.follow();
        self.layout = next;
        self.heights.retain_layout(next);
        self.reflow_all();
        self.viewport.resize(height, &self.index);
        if was_following {
            self.follow_latest();
        } else {
            self.restore_anchor(anchor);
        }
        true
    }

    pub fn set_render_profile(
        &mut self,
        theme_id: crate::theme::ThemeId,
        color_depth: crate::theme::ColorDepth,
    ) -> bool {
        let next = LayoutKey {
            width: self.layout.width,
            theme_id: theme_id.0,
            color_depth: color_depth.cache_code(),
        };
        if self.layout == next {
            return false;
        }
        let anchor = self.capture_anchor();
        let was_following = self.viewport.follow();
        self.layout = next;
        self.heights.retain_layout(next);
        self.reflow_all();
        if was_following {
            self.follow_latest();
        } else {
            self.restore_anchor(anchor);
        }
        true
    }

    pub fn scroll_by_rows(&mut self, delta: i32) {
        self.viewport.scroll_by_rows(delta, &self.index);
        self.viewport.anchor = self.capture_anchor().map(|captured| captured.anchor);
    }

    pub fn follow_latest(&mut self) {
        self.viewport.jump_to_bottom(&self.index);
        self.viewport.anchor = self.capture_anchor().map(|captured| captured.anchor);
    }

    pub fn set_folded(&mut self, block_id: zen_agent_presentation::BlockId, folded: bool) -> bool {
        let Some(block) = self
            .store
            .blocks()
            .iter()
            .find(|block| block.block_id() == &block_id)
        else {
            return false;
        };
        if (folded && block.fold_policy() == FoldPolicy::NeverCollapse)
            || self.viewport.is_folded(&block_id) == folded
        {
            return false;
        }
        let current_anchor = self.capture_anchor();
        let was_following = self.viewport.follow();
        let restore_anchor = if folded {
            let remembered = current_anchor
                .as_ref()
                .filter(|captured| captured.anchor.segment_id.block_id == block_id)
                .map(|captured| captured.anchor.clone())
                .or_else(|| {
                    self.store
                        .segments()
                        .iter()
                        .find(|segment| segment.id.block_id == block_id)
                        .map(|segment| SegmentAnchor {
                            segment_id: segment.id.clone(),
                            source_byte_offset: segment.source_range.start,
                            visual_row_bias: 0,
                        })
                });
            if let Some(remembered) = remembered {
                self.viewport
                    .remember_fold_anchor(block_id.clone(), remembered);
            }
            current_anchor
        } else {
            self.viewport
                .take_fold_anchor(&block_id)
                .map(|anchor| CapturedAnchor {
                    anchor,
                    fallback: None,
                })
                .or(current_anchor)
        };
        if !self.viewport.set_folded(block_id.clone(), folded) {
            return false;
        }
        let affected = self
            .store
            .segments()
            .iter()
            .filter(|segment| segment.id.block_id == block_id)
            .map(|segment| segment.id.clone())
            .collect::<HashSet<_>>();
        self.heights.invalidate_segments(&affected);
        self.reflow_all();
        if was_following {
            self.follow_latest();
        } else {
            self.restore_anchor(restore_anchor);
        }
        true
    }

    pub fn toggle_fold(&mut self, block_id: zen_agent_presentation::BlockId) -> bool {
        let folded = !self.viewport.is_folded(&block_id);
        self.set_folded(block_id, folded)
    }

    fn invalidate_change(&mut self, change: &StoreChange) {
        self.heights.invalidate_segments(&change.removed_segments);
        self.heights.invalidate_segments(&change.changed_segments);
    }

    fn segment_height(&mut self, index: usize) -> u32 {
        self.render_work.height_entries_examined =
            self.render_work.height_entries_examined.saturating_add(1);
        let segment = &self.store.segments()[index];
        let key = HeightCacheKey {
            segment_id: segment.id.clone(),
            revision: segment.revision,
            layout: self.layout,
        };
        if self.heights.get(&key).is_none() {
            let block = self
                .store
                .block(segment.block_index)
                .expect("segment block index");
            let context = BlockRenderContext {
                width: self.layout.width,
                theme: Theme::default_dark(),
                color_depth: ColorDepth::from_cache_code(self.layout.color_depth)
                    .expect("validated color depth"),
                folded: self.viewport.is_folded(block.block_id()),
            };
            let layout = layout_segment(block, segment, &context);
            self.render_work.laid_out_segments =
                self.render_work.laid_out_segments.saturating_add(1);
            self.render_work.painted_rows = self
                .render_work
                .painted_rows
                .saturating_add(u64::from(layout.metrics.height));
            self.heights.insert(key.clone(), layout.metrics);
        }
        self.heights.get(&key).expect("layout inserted").height
    }

    fn reflow_all(&mut self) {
        let heights = (0..self.store.segments().len())
            .map(|index| self.segment_height(index))
            .collect::<Vec<_>>();
        self.render_work.index_nodes_visited += self.index.rebuild(heights) as u64;
    }

    fn reflow_change(&mut self, change: &StoreChange) {
        let Some(first) = change.height_from else {
            self.reflow_all();
            return;
        };
        let old_len = self.index.len();
        for index in first..self.store.segments().len() {
            let height = self.segment_height(index);
            let work = if index < old_len {
                self.index.update(index, height)
            } else {
                self.index.append(height)
            };
            self.render_work.index_nodes_visited += work as u64;
        }
        self.render_work.index_nodes_visited +=
            self.index.truncate(self.store.segments().len()) as u64;
    }

    fn snapshot_fallback(
        &self,
        anchor: &SegmentAnchor,
        incoming: &[crate::app::ConversationBlock],
    ) -> Option<AnchorFallback> {
        let incoming_ids = incoming
            .iter()
            .map(|block| block.block_id().clone())
            .collect::<HashSet<_>>();
        if incoming_ids.contains(&anchor.segment_id.block_id) {
            return None;
        }
        let old_index = self
            .store
            .blocks()
            .iter()
            .position(|block| block.block_id() == &anchor.segment_id.block_id)?;
        self.store.blocks()[old_index + 1..]
            .iter()
            .find(|block| incoming_ids.contains(block.block_id()))
            .map(|block| AnchorFallback {
                block_id: block.block_id().clone(),
                edge: AnchorEdge::Start,
            })
            .or_else(|| {
                self.store.blocks()[..old_index]
                    .iter()
                    .rev()
                    .find(|block| incoming_ids.contains(block.block_id()))
                    .map(|block| AnchorFallback {
                        block_id: block.block_id().clone(),
                        edge: AnchorEdge::End,
                    })
            })
    }

    fn capture_anchor(&self) -> Option<CapturedAnchor> {
        if self.index.total_height() == 0 {
            let anchor = self.viewport.anchor()?.clone();
            self.store.segment(&anchor.segment_id)?;
            return Some(CapturedAnchor {
                anchor,
                fallback: None,
            });
        }
        let segment_index = self.index.lower_bound(self.viewport.top_row).segment_index;
        let segment = self.store.segments().get(segment_index)?;
        let key = HeightCacheKey {
            segment_id: segment.id.clone(),
            revision: segment.revision,
            layout: self.layout,
        };
        let metrics = self.heights.get(&key)?;
        let local_row = self
            .viewport
            .top_row
            .saturating_sub(self.index.prefix_height(segment_index)) as u32;
        Some(CapturedAnchor {
            anchor: SegmentAnchor {
                segment_id: segment.id.clone(),
                source_byte_offset: metrics.source_offset_for_row(local_row),
                visual_row_bias: 0,
            },
            fallback: None,
        })
    }

    fn restore_anchor(&mut self, captured: Option<CapturedAnchor>) {
        let Some(captured) = captured else {
            self.viewport.restore_position(0, None, &self.index);
            return;
        };
        let anchor = &captured.anchor;
        let allow_zero_height = self.index.total_height() == 0;
        let has_height = |segment: &RenderSegment| {
            let key = HeightCacheKey {
                segment_id: segment.id.clone(),
                revision: segment.revision,
                layout: self.layout,
            };
            allow_zero_height
                || self
                    .heights
                    .get(&key)
                    .is_some_and(|metrics| metrics.height > 0)
        };
        let range = self
            .store
            .segment_range_for_block(&anchor.segment_id.block_id);
        let resolved = range
            .map(|index| (index, &self.store.segments()[index]))
            .filter(|(_, segment)| {
                segment.id.block_id == anchor.segment_id.block_id
                    && segment.id.sanitized_content_start_byte <= anchor.source_byte_offset
                    && has_height(segment)
            })
            .max_by_key(|(_, segment)| segment.id.sanitized_content_start_byte);
        let fallback = captured.fallback.as_ref().and_then(|fallback| {
            let range = self.store.segment_range_for_block(&fallback.block_id);
            match fallback.edge {
                AnchorEdge::Start => range
                    .map(|index| (index, &self.store.segments()[index]))
                    .find(|(_, segment)| {
                        segment.id.block_id == fallback.block_id && has_height(segment)
                    }),
                AnchorEdge::End => range
                    .rev()
                    .map(|index| (index, &self.store.segments()[index]))
                    .find(|(_, segment)| {
                        segment.id.block_id == fallback.block_id && has_height(segment)
                    }),
            }
        });
        let Some((segment_index, segment)) = resolved.or(fallback) else {
            self.viewport.restore_position(0, None, &self.index);
            return;
        };
        let same_block = segment.id.block_id == anchor.segment_id.block_id;
        let fallback_edge = captured.fallback.as_ref().map(|fallback| fallback.edge);
        let source_byte_offset = if same_block {
            anchor.source_byte_offset
        } else if fallback_edge == Some(AnchorEdge::End) {
            segment.source_range.end
        } else {
            segment.source_range.start
        };
        let visual_row_bias = if same_block {
            anchor.visual_row_bias
        } else {
            0
        };
        let key = HeightCacheKey {
            segment_id: segment.id.clone(),
            revision: segment.revision,
            layout: self.layout,
        };
        let row = self
            .heights
            .get(&key)
            .map(|metrics| metrics.row_for_source_offset(source_byte_offset))
            .unwrap_or(0);
        let top = if allow_zero_height {
            0
        } else {
            self.index
                .prefix_height(segment_index)
                .saturating_add(u64::from(row))
                .saturating_add(u64::from(visual_row_bias))
        };
        self.viewport.restore_position(
            top,
            Some(SegmentAnchor {
                segment_id: segment.id.clone(),
                source_byte_offset,
                visual_row_bias,
            }),
            &self.index,
        );
    }
}
