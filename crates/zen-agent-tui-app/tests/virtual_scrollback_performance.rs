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
