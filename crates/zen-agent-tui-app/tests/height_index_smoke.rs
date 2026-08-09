use std::collections::HashSet;

use zen_agent_presentation::BlockId;
use zen_agent_tui_app::scrollback::{
    HeightCache, HeightCacheKey, LayoutKey, SegmentId, SegmentLayout,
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
