use std::time::Instant;

use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::scrollback::ScrollbackState;

fn assistant(id: usize, revision: u64, text: String) -> ConversationBlock {
    ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId(format!("message-{id}")),
            revision,
            stream_key: None,
            sequence_no: None,
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Expanded,
        },
        text,
    })
}

fn ten_thousand_blocks() -> ScrollbackState {
    let mut state = ScrollbackState::default();
    state.resize(80, 20);
    state.replace_all(
        (0..10_000)
            .map(|id| assistant(id, 1, format!("message-{id}")))
            .collect(),
    );
    state.follow_latest();
    state
}

#[test]
fn tail_updates_do_not_visit_historical_height_entries() {
    let mut state = ten_thousand_blocks();
    state.scroll_by_rows(100);
    let anchor = state.viewport.anchor().cloned();
    let before = state.render_work_counters();
    state.upsert(assistant(
        9_999,
        2,
        "updated tail with multiple lines\nsecond\nthird".into(),
    ));
    let updated = state.render_work_counters();
    assert!(updated.index_nodes_visited - before.index_nodes_visited <= 32);
    assert!(
        updated.height_entries_examined - before.height_entries_examined <= 4,
        "tail revision scanned history: {before:?} -> {updated:?}"
    );
    assert_eq!(state.viewport.anchor().cloned(), anchor);
    let before = state.render_work_counters();
    state.upsert(assistant(10_000, 1, "new tail".into()));
    assert!(
        state.render_work_counters().height_entries_examined - before.height_entries_examined <= 2
    );
    assert!(state.render_work_counters().index_nodes_visited - before.index_nodes_visited <= 32);
    assert_eq!(state.viewport.anchor().cloned(), anchor);
}

#[test]
fn tail_growth_and_shrink_match_full_layout_height_oracle() {
    let mut state = ten_thousand_blocks();
    for (revision, text) in [
        (2, "paragraph\n\n".repeat(40)),
        (3, "short tail".into()),
        (4, "".into()),
    ] {
        state.upsert(assistant(9_999, revision, text));
        let mut oracle = ScrollbackState::default();
        oracle.resize(80, 20);
        oracle.replace_all(state.store.blocks().to_vec());
        assert_eq!(state.index.len(), oracle.index.len());
        for index in 0..=state.index.len() {
            assert_eq!(
                state.index.prefix_height(index),
                oracle.index.prefix_height(index)
            );
        }
        assert_eq!(
            state.viewport.visible_range(&state.index),
            oracle.viewport.visible_range(&oracle.index)
        );
    }
}

#[test]
fn ten_thousand_blocks_query_only_logarithmic_index_plus_visible_segments() {
    let state = ten_thousand_blocks();
    let range = state.viewport.visible_range(&state.index);
    let lookup = state.index.lower_bound(state.viewport.top_row());
    eprintln!(
        "lower_bound_nodes={} visible_segments={} blocks={}",
        lookup.visited_nodes,
        range.segments.len(),
        state.store.blocks().len()
    );
    assert!(lookup.visited_nodes <= 16, "{lookup:?}");
    assert!(range.segments.len() <= 20 + 64, "{range:?}");
    assert_eq!(state.store.blocks().len(), 10_000);
}

#[test]
fn width_resize_preserves_anchor_identity_and_revision_updates_only_tail_segments() {
    let mut state = ten_thousand_blocks();
    state.scroll_by_rows(200);
    assert!(!state.viewport.follow());
    let before = state.viewport.anchor().cloned().expect("anchor");
    assert!(state.resize(20, 20));
    let after = state.viewport.anchor().cloned().expect("anchor");
    assert_eq!(before.segment_id, after.segment_id);
    assert_eq!(before.source_byte_offset, after.source_byte_offset);

    let change = state.upsert(assistant(9_999, 2, "revised tail".to_owned()));
    eprintln!(
        "resize_anchor_before={before:?} resize_anchor_after={after:?} tail_examined_blocks={}",
        change.examined_blocks
    );
    assert!(change.changed);
    assert!(change.examined_blocks <= 1, "{change:?}");
    assert!(
        state
            .index
            .lower_bound(state.viewport.top_row())
            .visited_nodes
            <= 16
    );
    state.follow_latest();
    assert!(state.viewport.follow());
    assert_eq!(state.viewport.unseen_blocks(), 0);
}

#[test]
fn appending_one_block_examines_only_that_block() {
    let mut state = ten_thousand_blocks();
    let change = state.upsert(assistant(10_000, 1, "message-10000".to_owned()));
    eprintln!("append_examined_blocks={}", change.examined_blocks);
    assert_eq!(change.inserted_blocks, 1);
    assert!(change.examined_blocks <= 1, "{change:?}");
    assert_eq!(state.store.blocks().len(), 10_001);
    assert!(state.viewport.follow());
}

#[test]
fn visible_query_p95_stays_within_m1_budget() {
    let state = ten_thousand_blocks();
    let mut samples = Vec::with_capacity(200);
    for _ in 0..200 {
        let started = Instant::now();
        std::hint::black_box(state.viewport.visible_range(&state.index));
        samples.push(started.elapsed().as_nanos());
    }
    samples.sort_unstable();
    let p95 = samples[(samples.len() * 95 / 100).saturating_sub(1)];
    eprintln!("visible_query_p95_ns={p95}");
    assert!(p95 <= 16_000_000, "visible query p95 {p95}ns exceeds 16ms");
}
