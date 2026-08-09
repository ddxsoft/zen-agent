use std::collections::HashSet;

use zen_agent_presentation::BlockId;
use zen_agent_tui_app::scrollback::{
    HeightCache, HeightCacheKey, LayoutKey, PrefixHeightIndex, SegmentId, SegmentLayout,
};

fn segment(start: usize) -> SegmentId {
    SegmentId {
        block_id: BlockId("assistant-1".to_owned()),
        sanitized_content_start_byte: start,
    }
}

#[test]
fn height_cache_keys_revision_width_theme_color_and_segment_identity() {
    let mut cache = HeightCache::default();
    let layout = LayoutKey {
        width: 80,
        theme_id: 0,
        color_depth: 0,
    };
    let key = HeightCacheKey {
        segment_id: segment(0),
        revision: 3,
        layout,
    };
    cache.insert(key.clone(), SegmentLayout::new(vec![0, 7, 14]));
    assert_eq!(cache.get(&key).expect("cached").height, 3);

    for miss in [
        HeightCacheKey {
            revision: 4,
            ..key.clone()
        },
        HeightCacheKey {
            layout: LayoutKey {
                width: 79,
                ..layout
            },
            ..key.clone()
        },
        HeightCacheKey {
            layout: LayoutKey {
                theme_id: 1,
                ..layout
            },
            ..key.clone()
        },
        HeightCacheKey {
            layout: LayoutKey {
                color_depth: 1,
                ..layout
            },
            ..key.clone()
        },
        HeightCacheKey {
            segment_id: segment(16_384),
            ..key.clone()
        },
    ] {
        assert!(cache.get(&miss).is_none());
    }
}

#[test]
fn invalidation_removes_only_named_segments_or_non_current_layouts() {
    let mut cache = HeightCache::default();
    for (start, width) in [(0, 80), (16_384, 80), (0, 100)] {
        cache.insert(
            HeightCacheKey {
                segment_id: segment(start),
                revision: 1,
                layout: LayoutKey {
                    width,
                    theme_id: 0,
                    color_depth: 0,
                },
            },
            SegmentLayout::new(vec![0]),
        );
    }
    cache.invalidate_segments(&HashSet::from([segment(16_384)]));
    assert_eq!(cache.len(), 2);
    cache.retain_layout(LayoutKey {
        width: 80,
        theme_id: 0,
        color_depth: 0,
    });
    assert_eq!(cache.len(), 1);
}

#[test]
#[should_panic(expected = "segment height contract exceeded")]
fn segment_height_cannot_reach_signed_u16_boundary() {
    let mut cache = HeightCache::default();
    cache.insert(
        HeightCacheKey {
            segment_id: segment(0),
            revision: 1,
            layout: LayoutKey {
                width: 1,
                theme_id: 0,
                color_depth: 0,
            },
        },
        SegmentLayout::new(vec![0; 32_768]),
    );
}

#[test]
fn prefix_index_updates_and_locates_rows_without_linear_scan() {
    let mut index = PrefixHeightIndex::default();
    index.rebuild([2_u32, 3, 1, 4]);
    assert_eq!(index.total_height(), 10);
    assert_eq!(index.prefix_height(0), 0);
    assert_eq!(index.prefix_height(2), 5);
    assert_eq!(index.lower_bound(0).segment_index, 0);
    assert_eq!(index.lower_bound(2).segment_index, 1);
    assert_eq!(index.lower_bound(9).segment_index, 3);

    index.update(1, 6);
    assert_eq!(index.total_height(), 13);
    assert_eq!(index.lower_bound(7).segment_index, 1);
    assert_eq!(index.lower_bound(8).segment_index, 2);
}

#[test]
fn ten_thousand_segment_lookup_visits_logarithmic_nodes() {
    let mut index = PrefixHeightIndex::default();
    index.rebuild(std::iter::repeat(1_u32).take(10_000));
    for row in [0, 1, 4_999, 9_999] {
        let lookup = index.lower_bound(row);
        assert_eq!(lookup.segment_index, row as usize);
        assert!(lookup.visited_nodes <= 16, "{lookup:?}");
    }
}

#[test]
fn aggregate_height_exceeds_u16_without_overflow() {
    let mut index = PrefixHeightIndex::default();
    index.rebuild(std::iter::repeat(7_u32).take(10_000));
    assert_eq!(index.total_height(), 70_000);
    let lookup = index.lower_bound(69_999);
    assert_eq!(lookup.segment_index, 9_999);
    assert!(lookup.visited_nodes <= 16, "{lookup:?}");
}

#[test]
fn zero_height_folded_segments_are_skipped_by_lower_bound() {
    let mut index = PrefixHeightIndex::default();
    index.rebuild([1_u32, 0, 0, 1]);
    assert_eq!(index.lower_bound(0).segment_index, 0);
    assert_eq!(index.lower_bound(1).segment_index, 3);
}

#[test]
fn prefix_index_matches_linear_oracle_for_deterministic_height_sets() {
    for len in 1..=128 {
        let heights = (0..len)
            .map(|item| ((item * 17 + len * 13) % 7 + 1) as u32)
            .collect::<Vec<_>>();
        let mut index = PrefixHeightIndex::default();
        index.rebuild(heights.iter().copied());
        let total = heights.iter().map(|height| u64::from(*height)).sum::<u64>();
        for row in 0..total {
            let mut sum = 0_u64;
            let expected = heights
                .iter()
                .position(|height| {
                    sum += u64::from(*height);
                    row < sum
                })
                .expect("row belongs to one segment");
            assert_eq!(index.lower_bound(row).segment_index, expected);
        }
    }
}
