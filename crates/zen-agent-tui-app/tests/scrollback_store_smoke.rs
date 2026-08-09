use zen_agent_presentation::{BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::scrollback::{ScrollbackStore, SegmentId, MAX_SEGMENT_BYTES};

fn assistant(id: &str, revision: u64, text: String) -> ConversationBlock {
    ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId(id.to_owned()),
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

#[test]
fn block_accessors_expose_only_stable_identity_revision_and_safe_text() {
    let block = assistant("assistant-1", 7, "safe text".to_owned());
    assert_eq!(block.block_id(), &BlockId("assistant-1".to_owned()));
    assert_eq!(block.revision(), 7);
    assert_eq!(block.safe_text(), "safe text");
}

#[test]
fn width_independent_segments_are_utf8_safe_bounded_and_collision_free() {
    let text = format!("{}\n{}", "你".repeat(6_000), "z".repeat(20_000));
    let mut store = ScrollbackStore::default();
    let change = store.upsert(assistant("assistant-1", 1, text.clone()));

    assert!(change.changed);
    assert_eq!(change.examined_blocks, 1);
    assert!(store.segments().len() >= 2);
    let mut previous_start = None;
    for segment in store.segments() {
        assert!(segment.source_range.len() <= MAX_SEGMENT_BYTES);
        assert!(text.is_char_boundary(segment.source_range.start));
        assert!(text.is_char_boundary(segment.source_range.end));
        assert_eq!(
            segment.id,
            SegmentId {
                block_id: BlockId("assistant-1".to_owned()),
                sanitized_content_start_byte: segment.source_range.start,
            }
        );
        assert_ne!(previous_start, Some(segment.source_range.start));
        previous_start = Some(segment.source_range.start);
    }
}

#[test]
fn revisions_are_monotonic_and_replace_all_preserves_service_order() {
    let mut store = ScrollbackStore::default();
    assert!(store.upsert(assistant("a", 2, "new".to_owned())).changed);
    assert!(!store.upsert(assistant("a", 1, "stale".to_owned())).changed);
    assert_eq!(store.blocks()[0].safe_text(), "new");

    let replacement = (0..10_000)
        .map(|index| assistant(&format!("b-{index}"), 1, format!("message-{index}")))
        .collect();
    store.replace_all(replacement);
    assert_eq!(store.blocks().len(), 10_000);
    assert_eq!(store.blocks()[0].block_id().0, "b-0");
    assert_eq!(store.blocks()[9_999].block_id().0, "b-9999");
    assert_eq!(store.segments().len(), 10_000);
}

#[test]
fn revision_change_reports_only_segments_for_the_changed_block() {
    let mut store = ScrollbackStore::default();
    store.upsert(assistant("a", 1, "alpha".to_owned()));
    store.upsert(assistant("b", 1, "beta".to_owned()));
    let change = store.upsert(assistant("a", 2, "alpha revised".to_owned()));
    assert!(change
        .changed_segments
        .iter()
        .all(|id| id.block_id.0 == "a"));
    assert!(!change.changed_segments.is_empty());
}

#[test]
fn one_character_delta_reuses_frozen_segments_and_invalidates_only_mutable_tail() {
    let mut store = ScrollbackStore::default();
    store.upsert(assistant(
        "stream",
        1,
        "first paragraph\n\n```rust\nlet x = 1;".to_owned(),
    ));
    assert!(store.segments().len() >= 2);
    let frozen = store.segments()[0].clone();
    assert!(frozen.rich.is_some());

    let change = store.upsert(assistant(
        "stream",
        2,
        "first paragraph\n\n```rust\nlet x = 1;x".to_owned(),
    ));

    assert_eq!(store.segments()[0].id, frozen.id);
    assert_eq!(store.segments()[0].revision, frozen.revision);
    assert_eq!(store.segments()[0].rich, frozen.rich);
    assert!(!change.changed_segments.contains(&frozen.id));
    assert!(!change.removed_segments.contains(&frozen.id));
    assert!(change.rich_stats.parsed_bytes <= MAX_SEGMENT_BYTES + 4);
    assert!(change.rich_stats.reused_frozen_segments >= 1);
    assert!(!change.rich_stats.rebuilt_all);
}
