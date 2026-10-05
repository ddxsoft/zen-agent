use std::collections::{HashMap, HashSet};

use super::SegmentId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutKey {
    pub width: u16,
    pub theme_id: u64,
    pub color_depth: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HeightCacheKey {
    pub segment_id: SegmentId,
    pub revision: u64,
    pub layout: LayoutKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentLayout {
    pub height: u32,
    pub row_source_offsets: Vec<usize>,
}

impl SegmentLayout {
    pub fn new(row_source_offsets: Vec<usize>) -> Self {
        Self {
            height: row_source_offsets.len() as u32,
            row_source_offsets,
        }
    }

    pub fn source_offset_for_row(&self, row: u32) -> usize {
        self.row_source_offsets
            .get(row as usize)
            .copied()
            .or_else(|| self.row_source_offsets.last().copied())
            .unwrap_or(0)
    }

    pub fn row_for_source_offset(&self, source_offset: usize) -> u32 {
        self.row_source_offsets
            .partition_point(|offset| *offset <= source_offset)
            .saturating_sub(1) as u32
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HeightCache {
    entries: HashMap<HeightCacheKey, SegmentLayout>,
    by_segment: HashMap<SegmentId, HashSet<HeightCacheKey>>,
}

impl HeightCache {
    pub fn get(&self, key: &HeightCacheKey) -> Option<&SegmentLayout> {
        self.entries.get(key)
    }

    pub fn insert(&mut self, key: HeightCacheKey, layout: SegmentLayout) {
        assert!(layout.height < 32_768, "segment height contract exceeded");
        self.by_segment
            .entry(key.segment_id.clone())
            .or_default()
            .insert(key.clone());
        self.entries.insert(key, layout);
    }

    pub fn invalidate_segments(&mut self, ids: &HashSet<SegmentId>) {
        for id in ids {
            if let Some(keys) = self.by_segment.remove(id) {
                for key in keys {
                    self.entries.remove(&key);
                }
            }
        }
    }

    pub fn retain_layout(&mut self, layout: LayoutKey) {
        self.entries.retain(|key, _| key.layout == layout);
        self.by_segment.clear();
        for key in self.entries.keys() {
            self.by_segment
                .entry(key.segment_id.clone())
                .or_default()
                .insert(key.clone());
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn all_heights_below(&self, limit: u32) -> bool {
        self.entries.values().all(|layout| layout.height < limit)
    }

    #[cfg(test)]
    pub(crate) fn insert_unchecked(&mut self, key: HeightCacheKey, layout: SegmentLayout) {
        self.by_segment
            .entry(key.segment_id.clone())
            .or_default()
            .insert(key.clone());
        self.entries.insert(key, layout);
    }
}
