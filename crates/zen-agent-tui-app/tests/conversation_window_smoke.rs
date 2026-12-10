use zen_agent_presentation::{
    BlockId, BlockMeta, CollapsePosture, MessageBlock, Sensitivity, StreamKey,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ConversationBlock, ProjectedServiceBatch, RecoveryState,
    ServiceAction, SessionAction,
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

fn long_snapshot() -> Vec<ConversationBlock> {
    (0..10_000)
        .map(|index| assistant_block(index, index as u64 + 1, "safe"))
        .collect()
}

fn ids(state: &AppState) -> Vec<String> {
    state
        .conversation
        .scrollback
        .store
        .blocks()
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
fn loaded_snapshot_retains_all_ten_thousand_safe_blocks() {
    let (mut state, load) = selected_state_and_load();

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: long_snapshot(),
                applied_sequence: 10_000,
                pending_approval: None,
            },
        }),
    );

    assert_eq!(state.conversation.scrollback.store.blocks().len(), 10_000);
    assert_eq!(
        state.conversation.scrollback.store.blocks()[0].block_id(),
        &BlockId("block-0".to_owned())
    );
    assert_eq!(
        state.conversation.scrollback.store.blocks()[9_999].block_id(),
        &BlockId("block-9999".to_owned())
    );
}

#[test]
fn resync_and_incremental_merge_keep_the_complete_store() {
    let (mut state, load) = selected_state_and_load();
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: load.id,
            scope: load.scope,
            result: EffectResult::SessionLoaded {
                session_id: "session-1".to_owned(),
                blocks: long_snapshot(),
                applied_sequence: 10_000,
                pending_approval: None,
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
            expected: 10_001,
            observed: 10_002,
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
                blocks: long_snapshot(),
                applied_sequence: 10_100,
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
            through_sequence: 10_101,
            conversation: vec![assistant_block(10_000, 10_101, "latest")],
            stream_postures: Vec::new(),
            task: None,
            tool: None,
            approval: None,
            error: None,
            execution_todo: None,
            approval_event: None,
        })),
    );
    assert_eq!(state.conversation.scrollback.store.blocks().len(), 10_001);
    assert_eq!(state.conversation.applied_sequence, 10_101);
    assert_eq!(
        state
            .conversation
            .scrollback
            .store
            .blocks()
            .last()
            .unwrap()
            .block_id(),
        &BlockId("block-10000".to_owned())
    );

    let scope = state.effect_scope();
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(ProjectedServiceBatch {
            scope,
            session_id: "session-1".to_owned(),
            through_sequence: 10_102,
            conversation: vec![assistant_block(10_000, 10_102, "updated")],
            stream_postures: Vec::new(),
            task: None,
            tool: None,
            approval: None,
            error: None,
            execution_todo: None,
            approval_event: None,
        })),
    );
    assert_eq!(state.conversation.scrollback.store.blocks().len(), 10_001);
    assert_eq!(
        state
            .conversation
            .scrollback
            .store
            .blocks()
            .iter()
            .filter(|block| block.block_id().0 == "block-10000")
            .count(),
        1
    );
    assert!(matches!(
        state.conversation.scrollback.store.blocks().last(),
        Some(ConversationBlock::Assistant(block)) if block.text == "updated"
    ));
}
