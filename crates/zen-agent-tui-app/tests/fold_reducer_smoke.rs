use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, ErrorBlock, ReasoningBlock, Sensitivity,
    ToolCallBlock, ToolResultBlock,
};
use zen_agent_tui_app::app::ConversationBlock;
use zen_agent_tui_app::app::{reduce, Action, AppState, ChatAction, FocusTarget, NavigationAction};

fn meta(id: &str, revision: u64) -> BlockMeta {
    BlockMeta {
        id: BlockId(id.to_owned()),
        revision,
        stream_key: None,
        sequence_no: Some(revision),
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn reasoning(id: &str, revision: u64, text: &str) -> ConversationBlock {
    ConversationBlock::Reasoning(ReasoningBlock {
        meta: meta(id, revision),
        text: text.to_owned(),
    })
}

fn foldable_blocks() -> Vec<ConversationBlock> {
    vec![
        reasoning("reason", 1, "line one\nline two"),
        ConversationBlock::ToolCall(ToolCallBlock {
            meta: meta("tool", 1),
            tool_name: "shell".to_owned(),
            state: "RUNNING".to_owned(),
            summary: "safe".to_owned(),
        }),
        ConversationBlock::ToolResult(ToolResultBlock {
            meta: meta("result", 1),
            text: "safe result".to_owned(),
            truncated: false,
            original_bytes: 11,
        }),
    ]
}

#[test]
fn reasoning_tool_and_tool_result_start_collapsed_but_user_can_expand_them() {
    let mut state = AppState::default();
    state.conversation.scrollback.resize(40, 10);
    state.conversation.scrollback.replace_all(foldable_blocks());
    for id in ["reason", "tool", "result"] {
        let id = BlockId(id.to_owned());
        assert!(state.conversation.scrollback.viewport.is_folded(&id));
        let reduction = reduce(&mut state, Action::Chat(ChatAction::ToggleFold(id.clone())));
        assert!(reduction.state_changed);
        assert!(!state.conversation.scrollback.viewport.is_folded(&id));
    }
    assert!(state.conversation.scrollback.index.total_height() > 3);
}

#[test]
fn approval_and_error_reject_fold_without_changing_state() {
    let mut state = AppState::default();
    state.conversation.scrollback.resize(40, 10);
    state.conversation.scrollback.replace_all(vec![
        ConversationBlock::Approval(ApprovalBlock {
            meta: meta("approval", 1),
            request_digest: "00".repeat(16),
            state: "PENDING".to_owned(),
            summary: "safe approval".to_owned(),
            reason_code: None,
            fields: vec![],
        }),
        ConversationBlock::Error(ErrorBlock {
            meta: meta("error", 1),
            code: "SAFE_ERROR".to_owned(),
        }),
    ]);
    for id in ["approval", "error"] {
        let before = state.clone();
        let reduction = reduce(
            &mut state,
            Action::Chat(ChatAction::ToggleFold(BlockId(id.to_owned()))),
        );
        assert!(!reduction.state_changed);
        assert_eq!(state, before);
    }
}

#[test]
fn expanded_override_survives_revision_and_snapshot_reconcile() {
    let mut scrollback = zen_agent_tui_app::scrollback::ScrollbackState::default();
    scrollback.resize(40, 10);
    scrollback.replace_all(vec![reasoning("reason", 1, "original")]);
    assert!(scrollback.toggle_fold(BlockId("reason".to_owned())));
    assert!(!scrollback.viewport.is_folded(&BlockId("reason".to_owned())));
    scrollback.upsert(reasoning("reason", 2, "revised"));
    assert!(!scrollback.viewport.is_folded(&BlockId("reason".to_owned())));
    scrollback.replace_all(vec![reasoning("reason", 3, "snapshot")]);
    assert!(!scrollback.viewport.is_folded(&BlockId("reason".to_owned())));
}

#[test]
fn conversation_activate_toggles_the_anchor_block() {
    let mut state = AppState {
        focus: FocusTarget::Conversation,
        ..AppState::default()
    };
    state.conversation.scrollback.resize(40, 10);
    state
        .conversation
        .scrollback
        .replace_all(vec![reasoning("reason", 1, "one\ntwo")]);
    assert!(state
        .conversation
        .scrollback
        .viewport
        .is_folded(&BlockId("reason".to_owned())));
    let reduction = reduce(&mut state, Action::Navigation(NavigationAction::Activate));
    assert!(reduction.state_changed);
    assert!(!state
        .conversation
        .scrollback
        .viewport
        .is_folded(&BlockId("reason".to_owned())));
}
