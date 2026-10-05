use std::collections::{HashMap, HashSet};
use std::ops::Range;

use zen_agent_presentation::BlockId;

use crate::app::ConversationBlock;
use crate::render::{
    CodeLanguage, IncrementalCodeHighlighter, MarkdownStreamState, RichKind, RichSegment,
    SemanticDocument, StreamPosture,
};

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
    pub rich: Option<RichSegment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RichStoreStats {
    pub parsed_bytes: usize,
    pub reused_frozen_segments: usize,
    pub rebuilt_all: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoreChange {
    pub changed: bool,
    pub inserted_blocks: usize,
    pub removed_segments: HashSet<SegmentId>,
    pub changed_segments: HashSet<SegmentId>,
    pub examined_blocks: usize,
    pub rich_stats: RichStoreStats,
    pub height_from: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct RichBlockState {
    parser: MarkdownStreamState,
    code_checkpoints: HashMap<usize, IncrementalCodeHighlighter>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct RichContentStore {
    by_block: HashMap<BlockId, RichBlockState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScrollbackStore {
    blocks: Vec<ConversationBlock>,
    block_index: HashMap<BlockId, usize>,
    segments: Vec<RenderSegment>,
    segment_index: HashMap<SegmentId, usize>,
    rich: RichContentStore,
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

    pub fn segment_range_for_block(&self, id: &BlockId) -> Range<usize> {
        let Some(index) = self.block_index.get(id).copied() else {
            return 0..0;
        };
        self.segments.partition_point(|s| s.block_index < index)
            ..self.segments.partition_point(|s| s.block_index <= index)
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
        let height_from = Some(self.segments.len());
        let changed_segments = self.append_block_segments(index);
        StoreChange {
            changed: true,
            inserted_blocks: 1,
            changed_segments,
            examined_blocks: 1,
            height_from,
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

    pub fn set_stream_posture(
        &mut self,
        block_id: &BlockId,
        posture: StreamPosture,
    ) -> StoreChange {
        let Some(block_index) = self.block_index.get(block_id).copied() else {
            return StoreChange::default();
        };
        if !uses_rich_markdown(&self.blocks[block_index]) {
            return StoreChange::default();
        }
        let Some(rich_state) = self.rich.by_block.get_mut(block_id) else {
            return StoreChange::default();
        };
        if rich_state.parser.semantic_document().posture == posture {
            return StoreChange::default();
        }
        let text = self.blocks[block_index].safe_text().to_owned();
        let update = rich_state.parser.update_next(&text, posture);
        refresh_code_checkpoints(rich_state);
        let document = rich_state.parser.semantic_document();
        self.replace_rich_projection(block_index, update, document, 0)
    }

    fn replace_tail(&mut self, block_index: usize, incoming: ConversationBlock) -> StoreChange {
        if uses_rich_markdown(&incoming)
            && !incoming.safe_text().is_empty()
            && self.rich.by_block.contains_key(incoming.block_id())
        {
            return self.replace_tail_rich(block_index, incoming);
        }
        self.rich.by_block.remove(incoming.block_id());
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
            rich_stats: RichStoreStats::default(),
            height_from: Some(first),
        }
    }

    fn replace_tail_rich(
        &mut self,
        block_index: usize,
        incoming: ConversationBlock,
    ) -> StoreChange {
        let block_id = incoming.block_id().clone();
        let revision = incoming.revision();
        let text = incoming.safe_text().to_owned();
        let rich_state = self
            .rich
            .by_block
            .get_mut(&block_id)
            .expect("rich block state exists");
        let update = rich_state
            .parser
            .update(revision, &text, StreamPosture::Streaming);
        refresh_code_checkpoints(rich_state);
        let document = rich_state.parser.semantic_document();
        self.blocks[block_index] = incoming;
        self.replace_rich_projection(block_index, update, document, 0)
    }

    fn replace_rich_projection(
        &mut self,
        block_index: usize,
        update: crate::render::MarkdownUpdate,
        document: SemanticDocument,
        inserted_blocks: usize,
    ) -> StoreChange {
        let block_id = self.blocks[block_index].block_id().clone();
        let incoming_revision = self.blocks[block_index].revision();
        let first = self
            .segments
            .partition_point(|segment| segment.block_index < block_index);
        let mut keep_end = first;
        while keep_end < self.segments.len()
            && self.segments[keep_end].block_index == block_index
            && self.segments[keep_end].source_range.end <= update.changed_from
        {
            keep_end += 1;
        }

        let block_end = self
            .segments
            .partition_point(|segment| segment.block_index <= block_index);
        let later_segments = self.segments[block_end..].to_vec();
        let height_from = later_segments.is_empty().then_some(keep_end);

        let old_suffix = self.segments[keep_end..block_end]
            .iter()
            .map(|segment| segment.id.clone())
            .collect::<HashSet<_>>();
        for id in &old_suffix {
            self.segment_index.remove(id);
        }
        self.segments.truncate(keep_end);

        let mut changed_segments = HashSet::new();
        for rich in document
            .segments
            .into_iter()
            .filter(|segment| segment.source_range.start >= update.changed_from)
        {
            let id = SegmentId {
                block_id: block_id.clone(),
                sanitized_content_start_byte: rich.source_range.start,
            };
            self.segment_index.insert(id.clone(), self.segments.len());
            changed_segments.insert(id.clone());
            self.segments.push(RenderSegment {
                id,
                revision: incoming_revision,
                block_index,
                source_range: rich.source_range.clone(),
                rich: Some(rich),
            });
        }
        for segment in later_segments {
            self.segment_index
                .insert(segment.id.clone(), self.segments.len());
            self.segments.push(segment);
        }
        let removed_segments = old_suffix.difference(&changed_segments).cloned().collect();
        StoreChange {
            changed: true,
            inserted_blocks,
            removed_segments,
            changed_segments,
            examined_blocks: 1,
            rich_stats: RichStoreStats {
                parsed_bytes: update.stats.parsed_bytes,
                reused_frozen_segments: keep_end.saturating_sub(first),
                rebuilt_all: update.stats.rebuilt_all,
            },
            height_from,
        }
    }

    fn append_block_segments(&mut self, block_index: usize) -> HashSet<SegmentId> {
        let block_id = self.blocks[block_index].block_id().clone();
        let revision = self.blocks[block_index].revision();
        let text = self.blocks[block_index].safe_text().to_owned();
        if uses_rich_markdown(&self.blocks[block_index]) {
            let parser = MarkdownStreamState::from_streaming(&text);
            let document = parser.semantic_document();
            let mut rich_state = RichBlockState {
                parser,
                code_checkpoints: HashMap::new(),
            };
            refresh_code_checkpoints(&mut rich_state);
            self.rich.by_block.insert(block_id.clone(), rich_state);
            let mut changed = HashSet::new();
            for rich in document.segments {
                let id = SegmentId {
                    block_id: block_id.clone(),
                    sanitized_content_start_byte: rich.source_range.start,
                };
                self.segment_index.insert(id.clone(), self.segments.len());
                changed.insert(id.clone());
                self.segments.push(RenderSegment {
                    id,
                    revision,
                    block_index,
                    source_range: rich.source_range.clone(),
                    rich: Some(rich),
                });
            }
            return changed;
        }

        let mut changed = HashSet::new();
        for source_range in segment_ranges(&text) {
            let id = SegmentId {
                block_id: block_id.clone(),
                sanitized_content_start_byte: source_range.start,
            };
            let segment_index = self.segments.len();
            self.segment_index.insert(id.clone(), segment_index);
            changed.insert(id.clone());
            self.segments.push(RenderSegment {
                id,
                revision,
                block_index,
                source_range,
                rich: None,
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
        self.segment_index.clear();
        self.rich.by_block.clear();
        for block_index in 0..self.blocks.len() {
            self.append_block_segments(block_index);
        }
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
            rich_stats: RichStoreStats {
                rebuilt_all: true,
                ..RichStoreStats::default()
            },
            height_from: None,
        }
    }
}

fn uses_rich_markdown(block: &ConversationBlock) -> bool {
    matches!(
        block,
        ConversationBlock::Assistant(_) | ConversationBlock::Reasoning(_)
    )
}

fn refresh_code_checkpoints(state: &mut RichBlockState) {
    state.code_checkpoints.clear();
    let document = state.parser.semantic_document();
    if document.posture != StreamPosture::Streaming {
        return;
    }
    for segment in document.segments {
        if segment.kind != RichKind::CodeFence || segment.continuation.fence_language.is_none() {
            continue;
        }
        let source = crate::render::markdown::rich_segment_source(&segment);
        let language = segment
            .continuation
            .fence_language
            .as_deref()
            .unwrap_or_default();
        let mut highlighter = IncrementalCodeHighlighter::new(CodeLanguage::from_fence(language));
        let mut source_offset = segment.source_range.start;
        let mut after_opening = false;
        for line in source.split('\n') {
            let trimmed = line.trim_start();
            if !after_opening && trimmed.starts_with("```") {
                after_opening = true;
            } else if after_opening && !trimmed.starts_with("```") {
                highlighter.set_source_offset(source_offset);
                highlighter.push_line(line);
            }
            source_offset = source_offset
                .saturating_add(line.len() + 1)
                .min(segment.source_range.end);
        }
        state
            .code_checkpoints
            .insert(segment.source_range.start, highlighter);
    }
}

fn segment_ranges(text: &str) -> Vec<Range<usize>> {
    if text.is_empty() {
        #[allow(clippy::single_range_in_vec_init)]
        // Empty text still needs one addressable segment.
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

#[cfg(test)]
mod tests {
    use zen_agent_presentation::{
        BlockMeta, CollapsePosture, MessageBlock, Sensitivity, StreamKey,
    };

    use super::*;

    fn assistant(text: &str) -> ConversationBlock {
        ConversationBlock::Assistant(MessageBlock {
            meta: BlockMeta {
                id: BlockId("code-stream".to_owned()),
                revision: 1,
                stream_key: Some(StreamKey("code-stream".to_owned())),
                sequence_no: Some(1),
                occurred_at: None,
                sensitivity: Sensitivity::OperatorSafe,
                collapse: CollapsePosture::NeverCollapse,
            },
            text: text.to_owned(),
        })
    }

    #[test]
    fn open_fence_keeps_only_mutable_code_checkpoint() {
        let mut store = ScrollbackStore::default();
        store.upsert(assistant("```rust\nfn main() {"));
        let state = store
            .rich
            .by_block
            .get(&BlockId("code-stream".to_owned()))
            .expect("rich state");
        assert_eq!(state.code_checkpoints.len(), 1);

        store.set_stream_posture(&BlockId("code-stream".to_owned()), StreamPosture::Completed);
        let state = store
            .rich
            .by_block
            .get(&BlockId("code-stream".to_owned()))
            .expect("rich state");
        assert!(state.code_checkpoints.is_empty());
    }
}
