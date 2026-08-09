use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, DiagnosticsBlock, ErrorBlock, MessageBlock,
    NoticeBlock, PresentationBlock, PresentationField, ReasoningBlock, Sensitivity, StatusBlock,
    TaskStatusBlock, ToolCallBlock, ToolResultBlock, UnknownBlock,
};
use zen_agent_tui_app::app::{ConversationBlock, FoldPolicy, WatchMode};
use zen_agent_tui_app::effect::{EffectId, EffectScope};
use zen_agent_tui_app::runtime::{ScopedServiceBatch, SequenceOutcome, SequenceProcessor};

fn meta(id: &str) -> BlockMeta {
    BlockMeta {
        id: BlockId(id.to_owned()),
        revision: 1,
        stream_key: None,
        sequence_no: Some(1),
        occurred_at: None,
        sensitivity: Sensitivity::OperatorSafe,
        collapse: CollapsePosture::Expanded,
    }
}

fn all_twelve_presentation_blocks() -> Vec<PresentationBlock> {
    vec![
        PresentationBlock::UserMessage(MessageBlock {
            meta: meta("user"),
            text: "u".to_owned(),
        }),
        PresentationBlock::AssistantMessage(MessageBlock {
            meta: meta("assistant"),
            text: "a".to_owned(),
        }),
        PresentationBlock::Reasoning(ReasoningBlock {
            meta: meta("reason"),
            text: "r".to_owned(),
        }),
        PresentationBlock::ToolCall(ToolCallBlock {
            meta: meta("tool"),
            tool_name: "shell".to_owned(),
            state: "RUNNING".to_owned(),
            summary: "safe summary".to_owned(),
        }),
        PresentationBlock::ToolResult(ToolResultBlock {
            meta: meta("result"),
            text: "safe result".to_owned(),
            truncated: false,
            original_bytes: 11,
        }),
        PresentationBlock::Approval(ApprovalBlock {
            meta: meta("approval"),
            request_digest: "00".repeat(16),
            state: "PENDING".to_owned(),
            summary: "safe approval".to_owned(),
            reason_code: Some("POLICY".to_owned()),
            fields: vec![PresentationField {
                key: "target_kind",
                value: "command".to_owned(),
            }],
        }),
        PresentationBlock::TaskStatus(TaskStatusBlock {
            meta: meta("task"),
            task_id: "task-1".to_owned(),
            state: "RUNNING".to_owned(),
            fields: vec![PresentationField {
                key: "from_state",
                value: "PENDING".to_owned(),
            }],
        }),
        PresentationBlock::Status(StatusBlock {
            meta: meta("status"),
            category: "readiness",
            state: "READY".to_owned(),
            summary: "safe status".to_owned(),
            fields: vec![],
            reason_codes: vec!["READY".to_owned()],
        }),
        PresentationBlock::Diagnostics(DiagnosticsBlock {
            meta: meta("diagnostics"),
            codes: vec!["SAFE_CODE".to_owned()],
            fields: vec![],
        }),
        PresentationBlock::Notice(NoticeBlock {
            meta: meta("notice"),
            code: "NOTICE".to_owned(),
        }),
        PresentationBlock::Error(ErrorBlock {
            meta: meta("error"),
            code: "ERROR".to_owned(),
        }),
        PresentationBlock::Unknown(UnknownBlock {
            meta: meta("unknown"),
            event_type: "raw-never-render".to_owned(),
            omission_marker: "[omitted]".to_owned(),
        }),
    ]
}

#[test]
fn every_presentation_block_has_a_safe_conversation_variant() {
    let converted = all_twelve_presentation_blocks()
        .into_iter()
        .map(ConversationBlock::from)
        .collect::<Vec<_>>();
    assert_eq!(converted.len(), 12);
    assert!(converted.iter().all(|block| !block.block_id().0.is_empty()));
    assert_eq!(converted[2].fold_policy(), FoldPolicy::DefaultCollapsed);
    assert_eq!(converted[3].fold_policy(), FoldPolicy::DefaultCollapsed);
    assert_eq!(converted[4].fold_policy(), FoldPolicy::DefaultCollapsed);
    assert_eq!(converted[5].fold_policy(), FoldPolicy::NeverCollapse);
    assert_eq!(converted[10].fold_policy(), FoldPolicy::NeverCollapse);
}

fn event(
    sequence_no: u64,
    payload: zen_agent_presentation::ChatEventPayload,
) -> zen_agent_presentation::ChatEventInput {
    zen_agent_presentation::ChatEventInput {
        session_id: "session-1".to_owned(),
        sequence_no,
        event_type: payload.event_type().to_owned(),
        recorded_at: format!("2026-08-09T00:00:{sequence_no:02}Z"),
        payload,
    }
}

#[test]
fn tool_task_and_approval_update_context_and_conversation_from_one_typed_batch() {
    let scope = EffectScope {
        generation: 1,
        session_id: Some("session-1".to_owned()),
    };
    let mut processor = SequenceProcessor::new(scope.clone(), 0);
    let outcome = processor.push(ScopedServiceBatch {
        effect_id: EffectId(1),
        scope,
        session_id: "session-1".to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events: vec![
            event(
                1,
                zen_agent_presentation::ChatEventPayload::ToolCall {
                    tool_call_id: "call-1".to_owned(),
                    tool_name: "shell".to_owned(),
                    state: "STARTED".to_owned(),
                    outcome: "safe".to_owned(),
                },
            ),
            event(
                2,
                zen_agent_presentation::ChatEventPayload::TaskStateChanged {
                    task_id: "task-1".to_owned(),
                    from_state: "PENDING".to_owned(),
                    to_state: "RUNNING".to_owned(),
                },
            ),
            event(
                3,
                zen_agent_presentation::ChatEventPayload::Approval {
                    request_id: "approval-1".to_owned(),
                    state: "PENDING".to_owned(),
                    summary: "safe approval".to_owned(),
                },
            ),
        ],
    });
    let SequenceOutcome::Applied(batch) = outcome else {
        panic!("expected applied typed batch");
    };
    assert!(batch
        .conversation
        .iter()
        .any(|block| matches!(block, ConversationBlock::ToolCall(_))));
    assert!(batch
        .conversation
        .iter()
        .any(|block| matches!(block, ConversationBlock::TaskStatus(_))));
    assert!(batch
        .conversation
        .iter()
        .any(|block| matches!(block, ConversationBlock::Approval(_))));
    assert!(batch.tool.is_some());
    assert!(batch.task.is_some());
    assert!(batch.approval.is_some());
}
