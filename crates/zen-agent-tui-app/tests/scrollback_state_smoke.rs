use zen_agent_presentation::{
    BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity, StreamKey,
};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::render::{StreamPosture, INTERRUPTED_VISIBLE_PREFIX};
use zen_agent_tui_app::scrollback::ScrollbackState;

fn assistant(id: &str, revision: u64, text: impl Into<String>) -> ConversationBlock {
    ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId(id.to_owned()),
            revision,
            stream_key: Some(StreamKey(id.to_owned())),
            sequence_no: Some(revision),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::NeverCollapse,
        },
        text: text.into(),
    })
}

#[test]
fn resize_preserves_segment_and_source_anchor_across_width_change() {
    let mut state = ScrollbackState::default();
    state.resize(80, 10);
    state.replace_all(vec![assistant("long", 1, "x".repeat(20_000))]);
    state.scroll_by_rows(50);
    let before = state.viewport.anchor().cloned().expect("upscroll anchor");

    assert!(state.resize(20, 10));
    let after = state.viewport.anchor().expect("restored anchor");
    assert_eq!(after.segment_id, before.segment_id);
    assert_eq!(after.source_byte_offset, before.source_byte_offset);
}

#[test]
fn revision_uses_nearest_same_block_segment_when_original_disappears() {
    let mut state = ScrollbackState::default();
    state.resize(80, 5);
    state.replace_all(vec![assistant("long", 1, "x".repeat(40_000))]);
    state.scroll_by_rows(1);
    let before = state
        .viewport
        .anchor()
        .cloned()
        .expect("third segment anchor");
    assert_eq!(before.segment_id.sanitized_content_start_byte, 32_768);

    state.upsert(assistant("long", 2, "x".repeat(20_000)));
    let after = state.viewport.anchor().expect("nearest surviving segment");
    assert_eq!(after.segment_id.block_id, BlockId("long".to_owned()));
    assert_eq!(after.segment_id.sanitized_content_start_byte, 16_384);
    assert_eq!(after.source_byte_offset, before.source_byte_offset);
}

#[test]
fn snapshot_removal_uses_surviving_successor_then_predecessor_by_block_id() {
    let mut state = ScrollbackState::default();
    state.resize(20, 1);
    state.replace_all(vec![
        assistant("a", 1, "a"),
        assistant("b", 1, "b"),
        assistant("c", 1, "c"),
        assistant("d", 1, "d"),
    ]);
    state.scroll_by_rows(2);
    assert_eq!(
        state.viewport.anchor().unwrap().segment_id.block_id,
        BlockId("b".to_owned())
    );

    state.replace_all(vec![assistant("a", 1, "a"), assistant("d", 1, "d")]);
    assert_eq!(
        state.viewport.anchor().unwrap().segment_id.block_id,
        BlockId("d".to_owned())
    );

    state.replace_all(vec![assistant("a", 1, "a")]);
    assert_eq!(
        state.viewport.anchor().unwrap().segment_id.block_id,
        BlockId("a".to_owned())
    );
}

#[test]
fn fold_posture_invalidates_named_block_and_unfold_restores_saved_source_anchor() {
    let mut state = ScrollbackState::default();
    state.resize(20, 5);
    state.replace_all(vec![assistant("long", 1, "x".repeat(200))]);
    state.scroll_by_rows(2);
    let before = state.viewport.anchor().cloned().expect("anchor");

    assert!(state.set_folded(BlockId("long".to_owned()), true));
    assert!(state.viewport.is_folded(&BlockId("long".to_owned())));
    assert!(state.set_folded(BlockId("long".to_owned()), false));
    assert!(!state.viewport.is_folded(&BlockId("long".to_owned())));
    assert_eq!(
        state.viewport.anchor().unwrap().source_byte_offset,
        before.source_byte_offset
    );
}

#[test]
fn zero_width_round_trip_preserves_anchor_and_does_not_panic() {
    let mut state = ScrollbackState::default();
    state.resize(20, 3);
    state.replace_all(vec![assistant("long", 1, "x".repeat(200))]);
    state.scroll_by_rows(2);
    let before = state.viewport.anchor().cloned().expect("anchor");

    state.resize(0, 3);
    assert_eq!(state.viewport.anchor(), Some(&before));
    state.resize(20, 3);
    assert_eq!(state.viewport.anchor(), Some(&before));
}

fn rich_segment_text(state: &ScrollbackState) -> String {
    state
        .store
        .segments()
        .iter()
        .filter_map(|segment| segment.rich.as_ref())
        .flat_map(|segment| &segment.lines)
        .flat_map(|line| &line.spans)
        .map(|span| span.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn final_and_interrupted_stream_postures_are_typed_and_idempotent() {
    let mut completed = ScrollbackState::default();
    completed.upsert(assistant("stream", 1, "first\n\n```rust\npartial"));
    assert!(completed.set_stream_posture(BlockId("stream".to_owned()), StreamPosture::Completed,));
    let completed_once = completed.clone();
    assert!(!completed.set_stream_posture(BlockId("stream".to_owned()), StreamPosture::Completed,));
    assert_eq!(completed, completed_once);

    let mut interrupted = ScrollbackState::default();
    interrupted.upsert(assistant("stream", 1, "first\n\n```rust\npartial"));
    assert!(
        interrupted.set_stream_posture(BlockId("stream".to_owned()), StreamPosture::Interrupted,)
    );
    assert!(rich_segment_text(&interrupted).contains(INTERRUPTED_VISIBLE_PREFIX));
}

#[test]
fn posture_update_preserves_segments_for_later_blocks() {
    let mut state = ScrollbackState::default();
    state.replace_all(vec![
        assistant("stream", 1, "first\n\n```rust\npartial"),
        assistant("later", 1, "later block"),
    ]);
    let later_before = state
        .store
        .segments()
        .iter()
        .filter(|segment| segment.id.block_id == BlockId("later".to_owned()))
        .cloned()
        .collect::<Vec<_>>();
    assert!(!later_before.is_empty());

    assert!(state.set_stream_posture(BlockId("stream".to_owned()), StreamPosture::Completed,));

    let later_after = state
        .store
        .segments()
        .iter()
        .filter(|segment| segment.id.block_id == BlockId("later".to_owned()))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(later_after, later_before);
}
