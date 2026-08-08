use zen_agent_presentation::{
    BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity, StreamKey,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ConversationBlock, ProjectedServiceBatch, RecoveryState,
    ServiceAction, SessionAction, CONVERSATION_BLOCK_CAPACITY,
};
use zen_agent_tui_app::effect::{EffectCompletion, EffectKind, EffectResult};

fn assistant_block(index: usize, revision: u64, text: &str) -> ConversationBlock {
    let id = format!("block-{index}");
    ConversationBlock::Assistant(MessageBlock {
        meta: BlockMeta {
            id: BlockId(id.clone()),
            revision,
            stream_key: Some(StreamKey(id)),
            sequence_no: Some(revision),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::NeverCollapse,
        },
        text: text.to_owned(),
    })
}

fn oversized_snapshot() -> Vec<ConversationBlock> {
    (0..=CONVERSATION_BLOCK_CAPACITY)
        .map(|index| assistant_block(index, index as u64, "safe"))
        .collect()
}

fn ids(state: &AppState) -> Vec<String> {
    state
        .conversation
        .blocks
        .iter()
        .map(|block| block.block_id().0.clone())
        .collect()
}

fn selected_state_and_load() -> (AppState, zen_agent_tui_app::effect::Effect) {
    let mut state = AppState::default();
    let selected = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selected
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .expect("selection emits load");
    (state, load)
}

#[test]
fn loaded_snapshot_keeps_notice_plus_newest_511_safe_blocks() {
    assert_eq!(CONVERSATION_BLOCK_CAPACITY, 512);
    let (mut state, load) = selected_state_and_load();

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: oversized_snapshot(),
                applied_sequence: 513,
            },
        }),
    );

    assert_eq!(state.conversation.blocks.len(), 512);
    let ConversationBlock::Notice(notice) = &state.conversation.blocks[0] else {
        panic!("first bounded block must be omission notice");
    };
    assert_eq!(notice.code, "older_preview_blocks_omitted");
    assert_eq!(
        notice.meta.id,
        BlockId("tui-preview:older-preview-blocks-omitted".to_owned())
    );
    assert_eq!(notice.meta.sensitivity, Sensitivity::OperatorSafe);
    assert_eq!(notice.meta.collapse, CollapsePosture::NeverCollapse);
    assert_eq!(notice.meta.stream_key, None);
    assert_eq!(notice.meta.sequence_no, None);
    assert_eq!(notice.meta.occurred_at, None);
    assert_eq!(
        state.conversation.blocks[1].block_id(),
        &BlockId("block-2".to_owned())
    );
    assert_eq!(
        state.conversation.blocks.last().unwrap().block_id(),
        &BlockId("block-512".to_owned())
    );
}

#[test]
fn resync_and_incremental_merge_rebuild_the_same_bounded_window() {
    let (mut state, load) = selected_state_and_load();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: oversized_snapshot(),
                applied_sequence: 513,
            },
        }),
    );
    let loaded_ids = ids(&state);
    let scope = state.effect_scope();
    let gap = reduce(
        &mut state,
        Action::Service(ServiceAction::SequenceGap {
            scope: scope.clone(),
            session_id: "session-1".to_owned(),
            expected: 514,
            observed: 515,
        }),
    );
    assert_eq!(state.session.recovery, RecoveryState::Resyncing);
    let resync = gap
        .effects
        .into_iter()
        .find(|effect| matches!(effect.kind, EffectKind::ResyncSession { .. }))
        .expect("gap emits resync");
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: resync.id,
            scope: resync.scope,
            result: EffectResult::SessionResynced {
                session_id: "session-1".to_owned(),
                blocks: oversized_snapshot(),
                applied_sequence: 600,
            },
        }),
    );
    assert_eq!(ids(&state), loaded_ids);

    let scope = state.effect_scope();
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(ProjectedServiceBatch {
            scope,
            session_id: "session-1".to_owned(),
            through_sequence: 601,
            conversation: vec![assistant_block(513, 601, "latest")],
            task: None,
            tool: None,
            approval: None,
        })),
    );
    assert_eq!(state.conversation.blocks.len(), 512);
    assert_eq!(state.conversation.applied_sequence, 601);
    assert_eq!(
        state.conversation.blocks.last().unwrap().block_id(),
        &BlockId("block-513".to_owned())
    );

    let scope = state.effect_scope();
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(ProjectedServiceBatch {
            scope,
            session_id: "session-1".to_owned(),
            through_sequence: 602,
            conversation: vec![assistant_block(513, 602, "updated")],
            task: None,
            tool: None,
            approval: None,
        })),
    );
    assert_eq!(state.conversation.blocks.len(), 512);
    assert_eq!(
        state
            .conversation
            .blocks
            .iter()
            .filter(|block| block.block_id().0 == "block-513")
            .count(),
        1
    );
    assert!(matches!(
        state.conversation.blocks.last(),
        Some(ConversationBlock::Assistant(block)) if block.text == "updated"
    ));
}
