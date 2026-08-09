use std::collections::{HashMap, HashSet};
use std::ops::Range;

use zen_agent_presentation::BlockId;

use crate::app::ConversationBlock;

pub const MAX_SEGMENT_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SegmentId {
    pub block_id: BlockId,
    pub sanitized_content_start_byte: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderSegment {
    pub id: SegmentId,
    pub revision: u64,
    pub block_index: usize,
    pub source_range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoreChange {
    pub changed: bool,
    pub inserted_blocks: usize,
    pub removed_segments: HashSet<SegmentId>,
    pub changed_segments: HashSet<SegmentId>,
    pub examined_blocks: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScrollbackStore {
    blocks: Vec<ConversationBlock>,
    block_index: HashMap<BlockId, usize>,
    segments: Vec<RenderSegment>,
    segment_index: HashMap<SegmentId, usize>,
}

impl ScrollbackStore {
    pub fn blocks(&self) -> &[ConversationBlock] {
        &self.blocks
    }

    pub fn segments(&self) -> &[RenderSegment] {
        &self.segments
    }

    pub fn block(&self, index: usize) -> Option<&ConversationBlock> {
        self.blocks.get(index)
    }

    pub fn segment(&self, id: &SegmentId) -> Option<&RenderSegment> {
        self.segment_index
            .get(id)
            .and_then(|index| self.segments.get(*index))
    }

    pub fn upsert(&mut self, incoming: ConversationBlock) -> StoreChange {
        let id = incoming.block_id().clone();
        if let Some(index) = self.block_index.get(&id).copied() {
            if self.blocks[index].revision() >= incoming.revision() {
                return StoreChange::default();
            }
            if index + 1 == self.blocks.len() {
                return self.replace_tail(index, incoming);
            }
            self.blocks[index] = incoming;
            return self.rebuild_segments(false);
        }

        let index = self.blocks.len();
        self.block_index.insert(id, index);
        self.blocks.push(incoming);
        let changed_segments = self.append_block_segments(index);
        StoreChange {
            changed: true,
            inserted_blocks: 1,
            changed_segments,
            examined_blocks: 1,
            ..StoreChange::default()
        }
    }

    pub fn replace_all(&mut self, blocks: Vec<ConversationBlock>) -> StoreChange {
        self.blocks = blocks;
        self.block_index = self
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| (block.block_id().clone(), index))
            .collect();
        self.rebuild_segments(false)
    }

    fn replace_tail(&mut self, block_index: usize, incoming: ConversationBlock) -> StoreChange {
        let first = self
            .segments
            .partition_point(|segment| segment.block_index < block_index);
        let old = self.segments[first..]
            .iter()
            .map(|segment| segment.id.clone())
            .collect::<HashSet<_>>();
        for id in &old {
            self.segment_index.remove(id);
        }
        self.segments.truncate(first);
        self.blocks[block_index] = incoming;
        let changed_segments = self.append_block_segments(block_index);
        let removed_segments = old
            .difference(&changed_segments)
            .cloned()
            .collect::<HashSet<_>>();
        StoreChange {
            changed: true,
            inserted_blocks: 0,
            removed_segments,
            changed_segments,
            examined_blocks: 1,
        }
    }

    fn append_block_segments(&mut self, block_index: usize) -> HashSet<SegmentId> {
        let block = &self.blocks[block_index];
        let mut changed = HashSet::new();
        for source_range in segment_ranges(block.safe_text()) {
            let id = SegmentId {
                block_id: block.block_id().clone(),
                sanitized_content_start_byte: source_range.start,
            };
            let segment_index = self.segments.len();
            self.segment_index.insert(id.clone(), segment_index);
            changed.insert(id.clone());
            self.segments.push(RenderSegment {
                id,
                revision: block.revision(),
                block_index,
                source_range,
            });
        }
        changed
    }

    fn rebuild_segments(&mut self, inserted: bool) -> StoreChange {
        let old = self
            .segments
            .iter()
            .map(|segment| (segment.id.clone(), segment.revision))
            .collect::<HashMap<_, _>>();
        self.segments.clear();
        for (block_index, block) in self.blocks.iter().enumerate() {
            for source_range in segment_ranges(block.safe_text()) {
                self.segments.push(RenderSegment {
                    id: SegmentId {
                        block_id: block.block_id().clone(),
                        sanitized_content_start_byte: source_range.start,
                    },
                    revision: block.revision(),
                    block_index,
                    source_range,
                });
            }
        }
        self.segment_index = self
            .segments
            .iter()
            .enumerate()
            .map(|(index, segment)| (segment.id.clone(), index))
            .collect();
        let new = self.segment_index.keys().cloned().collect::<HashSet<_>>();
        StoreChange {
            changed: true,
            inserted_blocks: if inserted { 1 } else { 0 },
            removed_segments: old
                .keys()
                .filter(|id| !new.contains(*id))
                .cloned()
                .collect(),
            changed_segments: self
                .segments
                .iter()
                .filter(|segment| old.get(&segment.id) != Some(&segment.revision))
                .map(|segment| segment.id.clone())
                .collect(),
            examined_blocks: self.blocks.len(),
        }
    }
}

fn segment_ranges(text: &str) -> Vec<Range<usize>> {
    if text.is_empty() {
        return vec![0..0];
    }

    let mut ranges = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + MAX_SEGMENT_BYTES).min(text.len());
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        if end < text.len() {
            if let Some(newline) = text[start..end].rfind('\n') {
                let checkpoint = start + newline + 1;
                if checkpoint > start {
                    end = checkpoint;
                }
            }
        }
        assert!(end > start, "UTF-8 segmenter must make progress");
        ranges.push(start..end);
        start = end;
    }
    ranges
}
