use zen_agent_presentation::BlockId;
use zen_agent_tui_app::scrollback::{
    PrefixHeightIndex, SegmentAnchor, SegmentId, ViewportState, OVERSCAN_ROWS,
};

#[test]
fn follow_stops_on_upscroll_counts_new_blocks_and_jump_restores_bottom() {
    let mut index = PrefixHeightIndex::default();
    index.rebuild(std::iter::repeat(1_u32).take(100));
    let mut viewport = ViewportState::new(10);
    viewport.jump_to_bottom(&index);
    assert!(viewport.follow());
    assert_eq!(viewport.top_row(), 90);

    viewport.scroll_by_rows(5, &index);
    assert!(!viewport.follow());
    assert_eq!(viewport.top_row(), 85);
    viewport.note_appended_blocks(3, &index);
    assert_eq!(viewport.unseen_blocks(), 3);

    viewport.jump_to_bottom(&index);
    assert!(viewport.follow());
    assert_eq!(viewport.unseen_blocks(), 0);
}

#[test]
fn visible_range_is_bounded_by_viewport_plus_fixed_overscan() {
    let mut index = PrefixHeightIndex::default();
    index.rebuild(std::iter::repeat(1_u32).take(10_000));
    let mut viewport = ViewportState::new(20);
    viewport.jump_to_bottom(&index);
    let range = viewport.visible_range(&index);
    assert!(range.segments.len() <= 20 + (OVERSCAN_ROWS as usize * 2));
    assert_eq!(range.segments.end, 10_000);
    assert_eq!(range.paint_segments.len(), 20);
}

#[test]
fn zero_height_viewport_has_empty_visible_range() {
    let mut index = PrefixHeightIndex::default();
    index.rebuild([1_u32, 1, 1]);
    let mut viewport = ViewportState::new(0);
    viewport.jump_to_bottom(&index);
    let range = viewport.visible_range(&index);
    assert!(range.segments.is_empty());
    assert!(range.paint_segments.is_empty());
}

#[test]
fn anchor_uses_segment_and_source_offset_not_absolute_row() {
    let anchor = SegmentAnchor {
        segment_id: SegmentId {
            block_id: BlockId("assistant-1".to_owned()),
            sanitized_content_start_byte: 16_384,
        },
        source_byte_offset: 20_000,
        visual_row_bias: 0,
    };
    assert_eq!(anchor.segment_id.sanitized_content_start_byte, 16_384);
    assert!(anchor.source_byte_offset >= anchor.segment_id.sanitized_content_start_byte);

    let viewport = ViewportState::new(20);
    assert!(!viewport.is_folded(&BlockId("assistant-1".to_owned())));
}
