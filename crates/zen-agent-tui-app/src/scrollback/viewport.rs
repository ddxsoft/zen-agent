use std::collections::{HashMap, HashSet};
use std::ops::Range;

use zen_agent_presentation::BlockId;

use super::{PrefixHeightIndex, SegmentId};

pub const OVERSCAN_ROWS: u64 = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentAnchor {
    pub segment_id: SegmentId,
    pub source_byte_offset: usize,
    pub visual_row_bias: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleSegmentRange {
    pub segments: Range<usize>,
    pub paint_segments: Range<usize>,
    pub first_row_offset: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewportState {
    pub(crate) top_row: u64,
    pub(crate) height: u16,
    pub(crate) follow: bool,
    pub(crate) unseen_blocks: usize,
    pub(crate) anchor: Option<SegmentAnchor>,
    pub(crate) folded_blocks: HashSet<BlockId>,
    pub(crate) fold_restore_anchors: HashMap<BlockId, SegmentAnchor>,
}

impl ViewportState {
    pub fn new(height: u16) -> Self {
        Self {
            top_row: 0,
            height,
            follow: true,
            unseen_blocks: 0,
            anchor: None,
            folded_blocks: HashSet::new(),
            fold_restore_anchors: HashMap::new(),
        }
    }

    pub fn top_row(&self) -> u64 {
        self.top_row
    }

    pub fn follow(&self) -> bool {
        self.follow
    }

    pub fn unseen_blocks(&self) -> usize {
        self.unseen_blocks
    }

    pub fn anchor(&self) -> Option<&SegmentAnchor> {
        self.anchor.as_ref()
    }

    pub fn is_folded(&self, block_id: &BlockId) -> bool {
        self.folded_blocks.contains(block_id)
    }

    pub(crate) fn set_folded(&mut self, block_id: BlockId, folded: bool) -> bool {
        if folded {
            self.folded_blocks.insert(block_id)
        } else {
            self.folded_blocks.remove(&block_id)
        }
    }

    pub(crate) fn retain_folded_blocks(&mut self, existing: &HashSet<BlockId>) {
        self.folded_blocks
            .retain(|block_id| existing.contains(block_id));
        self.fold_restore_anchors
            .retain(|block_id, _| existing.contains(block_id));
    }

    pub(crate) fn remember_fold_anchor(&mut self, block_id: BlockId, anchor: SegmentAnchor) {
        self.fold_restore_anchors.insert(block_id, anchor);
    }

    pub(crate) fn take_fold_anchor(&mut self, block_id: &BlockId) -> Option<SegmentAnchor> {
        self.fold_restore_anchors.remove(block_id)
    }

    pub fn resize(&mut self, height: u16, index: &PrefixHeightIndex) {
        self.height = height;
        if self.follow {
            self.pin_bottom(index);
        } else {
            self.clamp(index);
        }
    }

    pub fn scroll_by_rows(&mut self, toward_older: i32, index: &PrefixHeightIndex) {
        if toward_older >= 0 {
            self.top_row = self.top_row.saturating_sub(toward_older as u64);
        } else {
            self.top_row = self
                .top_row
                .saturating_add(u64::from(toward_older.unsigned_abs()));
        }
        self.clamp(index);
        self.follow = self.top_row == self.maximum_top(index);
        if self.follow {
            self.unseen_blocks = 0;
        }
    }

    pub fn note_appended_blocks(&mut self, count: usize, index: &PrefixHeightIndex) {
        if self.follow {
            self.pin_bottom(index);
        } else {
            self.unseen_blocks = self.unseen_blocks.saturating_add(count);
        }
    }

    pub fn jump_to_bottom(&mut self, index: &PrefixHeightIndex) {
        self.follow = true;
        self.unseen_blocks = 0;
        self.pin_bottom(index);
    }

    pub fn visible_range(&self, index: &PrefixHeightIndex) -> VisibleSegmentRange {
        if index.total_height() == 0 || self.height == 0 {
            return VisibleSegmentRange {
                segments: 0..0,
                paint_segments: 0..0,
                first_row_offset: 0,
            };
        }
        let start_row = self.top_row.saturating_sub(OVERSCAN_ROWS);
        let end_row = self
            .top_row
            .saturating_add(u64::from(self.height))
            .saturating_add(OVERSCAN_ROWS)
            .min(index.total_height());
        let start = index.lower_bound(start_row).segment_index;
        let end = index.lower_bound(end_row.saturating_sub(1)).segment_index + 1;
        let paint_start = index.lower_bound(self.top_row).segment_index;
        let paint_end_row = self
            .top_row
            .saturating_add(u64::from(self.height))
            .min(index.total_height());
        let paint_end = index
            .lower_bound(paint_end_row.saturating_sub(1))
            .segment_index
            + 1;
        VisibleSegmentRange {
            segments: start..end,
            paint_segments: paint_start..paint_end,
            first_row_offset: (self.top_row - index.prefix_height(paint_start)) as u32,
        }
    }

    pub(crate) fn restore_position(
        &mut self,
        top_row: u64,
        anchor: Option<SegmentAnchor>,
        index: &PrefixHeightIndex,
    ) {
        self.top_row = top_row;
        self.anchor = anchor;
        self.clamp(index);
    }

    fn maximum_top(&self, index: &PrefixHeightIndex) -> u64 {
        index.total_height().saturating_sub(u64::from(self.height))
    }

    fn pin_bottom(&mut self, index: &PrefixHeightIndex) {
        self.top_row = self.maximum_top(index);
    }

    fn clamp(&mut self, index: &PrefixHeightIndex) {
        self.top_row = self.top_row.min(self.maximum_top(index));
    }
}
