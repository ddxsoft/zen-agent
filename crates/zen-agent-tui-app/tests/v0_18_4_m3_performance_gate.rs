include!("m6_performance_gate.rs");

fn estimated_scrollback_heap_bytes(state: &ScrollbackState) -> usize {
    let block_bytes = state
        .store
        .blocks()
        .iter()
        .map(|block| block.block_id().0.len() + block.safe_text().len())
        .sum::<usize>();
    let segment_bytes = state
        .store
        .segments()
        .iter()
        .map(|segment| {
            segment.id.block_id.0.len()
                + segment.source_range.len()
                + segment
                    .rich
                    .as_ref()
                    .map(|rich| {
                        rich.lines
                            .iter()
                            .flat_map(|line| &line.spans)
                            .map(|span| span.text.len())
                            .sum::<usize>()
                    })
                    .unwrap_or_default()
        })
        .sum::<usize>();
    std::mem::size_of_val(state) + block_bytes + segment_bytes
}

#[test]
fn resize_layout_property_remains_bounded_for_frozen_geometry_matrix() {
    let mut state = ten_thousand_blocks();
    state.scroll_by_rows(24);
    assert!(!state.viewport.follow());
    let anchor_block = state
        .viewport
        .anchor()
        .expect("upscrolled viewport anchor")
        .segment_id
        .block_id
        .clone();
    let mut samples = Vec::with_capacity(4);

    for (width, height) in [(80, 20), (100, 24), (100, 30), (101, 30)] {
        let started = Instant::now();
        state.resize(width, height);
        let visible = state.viewport.visible_range(&state.index);
        samples.push(started.elapsed().as_micros());
        assert!(visible.segments.start <= visible.segments.end);
        assert!(visible.paint_segments.start <= visible.paint_segments.end);
        assert!(visible.segments.end <= state.index.len());
        assert!(visible.paint_segments.end <= state.index.len());
        assert_eq!(
            state
                .viewport
                .anchor()
                .expect("restored viewport anchor")
                .segment_id
                .block_id,
            anchor_block
        );
    }

    let p95_us = percentile_us(&mut samples);
    assert!(p95_us <= P95_INTERACTION_US * 20);
    emit(
        "resize_layout_property",
        samples.len(),
        p95_us,
        P95_INTERACTION_US * 20,
    );
}

#[test]
fn repeated_render_keeps_segment_index_and_query_cost_bounded() {
    let state = ten_thousand_blocks();
    let segments_before = state.store.segments().len();
    let index_before = state.index.len();
    let heap_before = estimated_scrollback_heap_bytes(&state);
    let counters_before = state.render_work_counters();
    let mut samples = Vec::with_capacity(100);

    for _ in 0..100 {
        let started = Instant::now();
        std::hint::black_box(state.viewport.visible_range(&state.index));
        samples.push(started.elapsed().as_micros());
    }

    assert_eq!(state.store.segments().len(), segments_before);
    assert_eq!(state.index.len(), index_before);
    assert_eq!(estimated_scrollback_heap_bytes(&state), heap_before);
    assert_eq!(state.render_work_counters(), counters_before);
    let p95_us = percentile_us(&mut samples);
    assert!(p95_us <= P95_INTERACTION_US);
    emit(
        "repeated_render_memory_bound",
        samples.len(),
        p95_us,
        P95_INTERACTION_US,
    );
}
