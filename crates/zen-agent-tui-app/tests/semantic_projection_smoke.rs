use zen_agent_client::RuntimeEventSnapshot;
use zen_agent_presentation::{
    ApprovalBlock, BlockId, BlockMeta, CollapsePosture, DiagnosticsBlock, ErrorBlock, MessageBlock,
    NoticeBlock, PresentationBlock, PresentationField, ReasoningBlock, Sensitivity, StatusBlock,
    TaskStatusBlock, ToolCallBlock, ToolResultBlock, UnknownBlock,
};
use zen_agent_tui_app::app::{ConversationBlock, FoldPolicy, WatchMode};
use zen_agent_tui_app::effect::{EffectId, EffectScope};
use zen_agent_tui_app::runtime::{
    classify_safe_runtime_event, session_status_blocks, ScopedServiceBatch, SequenceOutcome,
    SequenceProcessor,
};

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
fn tool_task_and_approval_update_context_without_entering_conversation() {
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
                    reason: String::new(),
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
    assert!(!batch.conversation.iter().any(|block| matches!(
        block,
        ConversationBlock::ToolCall(_)
            | ConversationBlock::TaskStatus(_)
            | ConversationBlock::Approval(_)
    )));
    assert!(batch.tool.is_some());
    assert!(batch.task.is_some());
    assert!(batch.approval.is_some());
}

fn runtime_event(sequence_no: u64, event_type: &str, payload_json: &str) -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
        sequence_no,
        event_type: event_type.to_owned(),
        payload_json: payload_json.to_owned(),
        recorded_at: format!("2026-08-09T00:00:{sequence_no:02}Z"),
        requested_after_sequence_no: 0,
        latest_sequence_no: sequence_no,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

fn apply_batch(events: Vec<RuntimeEventSnapshot>) -> zen_agent_tui_app::app::ProjectedServiceBatch {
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
        events: events.iter().map(classify_safe_runtime_event).collect(),
    });
    let SequenceOutcome::Applied(batch) = outcome else {
        panic!("expected applied batch");
    };
    batch
}

fn apply_events(events: Vec<RuntimeEventSnapshot>) -> Vec<ConversationBlock> {
    apply_batch(events).conversation
}

#[test]
fn user_prompt_and_assistant_delta_render_as_message_bodies() {
    let conversation = apply_events(vec![
        runtime_event(
            1,
            "UserPromptSubmitted",
            r#"{"turn_id":"turn-1","prompt_text":"你好"}"#,
        ),
        runtime_event(
            2,
            "AssistantDelta",
            r#"{"stream_id":"turn-1","delta_text":"我是 Zen Agent"}"#,
        ),
    ]);

    assert!(conversation.iter().any(|block| matches!(
        block,
        ConversationBlock::User(message) if message.text == "你好"
    )));
    assert!(conversation.iter().any(|block| matches!(
        block,
        ConversationBlock::Assistant(message) if message.text == "我是 Zen Agent"
    )));
}

#[test]
fn runtime_control_events_do_not_fill_the_conversation() {
    let conversation = apply_events(vec![
        runtime_event(1, "ModelCallStarted", "{}"),
        runtime_event(
            2,
            "TaskStateChanged",
            r#"{"task_id":"t","from_state":"PENDING","to_state":"RUNNING"}"#,
        ),
        runtime_event(3, "AssistantTurnCompleted", "{}"),
    ]);

    assert!(conversation.is_empty());
}

#[test]
fn completed_turn_replaces_unfinished_stream_text_with_final_answer() {
    let conversation = apply_events(vec![
        runtime_event(
            1,
            "AssistantDelta",
            r#"{"stream_id":"custom-stream","delta_text":"Let me write a clear explanation."}"#,
        ),
        runtime_event(
            2,
            "AssistantTurnCompleted",
            r#"{"task_id":"task-1","turn_id":"turn-1","assistant_text":"命令已执行。"}"#,
        ),
    ]);
    let answers = conversation
        .iter()
        .filter_map(|block| match block {
            ConversationBlock::Assistant(message) => Some(message.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(answers, vec!["命令已执行。"]);
}

#[test]
fn completed_turns_keep_separate_answers_in_one_session() {
    let conversation = apply_events(vec![
        runtime_event(
            1,
            "AssistantDelta",
            r#"{"task_id":"task-1","turn_id":"turn-1","delta_text":"old draft"}"#,
        ),
        runtime_event(
            2,
            "AssistantTurnCompleted",
            r#"{"task_id":"task-1","turn_id":"turn-1","assistant_text":"第一轮答案。"}"#,
        ),
        runtime_event(
            3,
            "AssistantDelta",
            r#"{"task_id":"task-2","turn_id":"turn-2","delta_text":"second draft"}"#,
        ),
        runtime_event(
            4,
            "AssistantTurnCompleted",
            r#"{"task_id":"task-2","turn_id":"turn-2","assistant_text":"第二轮答案。"}"#,
        ),
    ]);
    let answers = conversation
        .iter()
        .filter_map(|block| match block {
            ConversationBlock::Assistant(message) => Some(message.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(answers, vec!["第一轮答案。", "第二轮答案。"]);
}

#[test]
fn failed_tool_completion_is_available_in_the_context_snapshot() {
    let batch = apply_batch(vec![runtime_event(
        1,
        "ToolCallCompleted",
        r#"{"tool_call_id":"call-1","task_id":"task-1","turn_id":"turn-1","tool_name":"native.git.status","outcome":"FAILED","output_json":"{\"error\":\"RAW_TOOL_SECRET\"}","output_projection_json":"{\"error\":\"sandbox.backend_unavailable\"}"}"#,
    )]);

    let block = batch.tool.expect("tool state must be available in Context");
    assert_eq!(block.tool_name, "native.git.status");
    assert_eq!(block.state, "FAILED");
    assert!(
        block.summary.contains("sandbox.backend_unavailable"),
        "summary should name the failure reason, got {}",
        block.summary
    );
    assert!(!block.summary.contains("RAW_TOOL_SECRET"));
}

#[test]
fn failed_tool_never_uses_raw_output_as_context_reason() {
    let batch = apply_batch(vec![runtime_event(
        1,
        "ToolCallCompleted",
        r#"{"tool_call_id":"call-1","task_id":"task-1","tool_name":"native.git.status","outcome":"FAILED","output_json":"{\"error\":\"RAW_TOOL_SECRET\"}"}"#,
    )]);
    let tool = batch.tool.expect("tool status");
    assert!(!tool.summary.contains("RAW_TOOL_SECRET"));
    assert!(tool.summary.contains("tool execution failed"));
}

#[test]
fn loaded_tool_status_uses_generic_failure_reason() {
    let blocks = session_status_blocks(
        "session-1",
        "task-1",
        "EXECUTING",
        "native.git.status",
        "FAILED",
    );
    assert!(blocks.iter().any(|block| matches!(
        block,
        ConversationBlock::ToolCall(tool)
            if tool.summary == "native.git.status tool execution failed"
    )));
}

#[test]
fn failed_task_transition_keeps_the_budget_reason_in_context() {
    let batch = apply_batch(vec![runtime_event(
        1,
        "TaskStateChanged",
        r#"{"task_id":"task-1","from_state":"EXECUTING","to_state":"FAILED","reason":"tool budget exceeded"}"#,
    )]);

    let block = batch.task.expect("task state must be available in Context");
    assert_eq!(block.state, "FAILED");
    assert!(
        block
            .fields
            .iter()
            .any(|field| field.key == "reason" && field.value == "tool budget exceeded"),
        "Context should retain the task failure reason, got {:?}",
        block.fields
    );
}

#[test]
fn task_reason_decodes_json_escapes_and_rejects_incomplete_payload() {
    let valid = classify_safe_runtime_event(&runtime_event(
        1,
        "TaskStateChanged",
        r#"{"task_id":"task-1","from_state":"PENDING","to_state":"FAILED","reason":"line\n\u4e2d"}"#,
    ));
    assert!(matches!(
        valid.payload,
        zen_agent_presentation::ChatEventPayload::TaskStateChanged { reason, .. }
            if reason == "line\n中"
    ));

    let incomplete = classify_safe_runtime_event(&runtime_event(
        2,
        "TaskStateChanged",
        r#"{"task_id":"task-1","from_state":"PENDING","to_state":"FAILED""#,
    ));
    assert!(matches!(
        incomplete.payload,
        zen_agent_presentation::ChatEventPayload::Malformed { .. }
    ));
}

#[test]
fn task_and_tool_runtime_events_fill_the_context_snapshot() {
    let batch = apply_batch(vec![
        runtime_event(
            1,
            "TaskStateChanged",
            r#"{"task_id":"task-1","from_state":"PLANNED","to_state":"EXECUTING","reason":"starting inline execution"}"#,
        ),
        runtime_event(
            2,
            "ToolCallStarted",
            r#"{"tool_call_id":"call-1","task_id":"task-1","turn_id":"turn-1","tool_name":"native.git.status"}"#,
        ),
    ]);

    let task = batch
        .task
        .expect("context snapshot must keep the current task");
    assert_eq!(task.task_id, "task-1");
    assert_eq!(task.state, "EXECUTING");
    let tool = batch
        .tool
        .expect("context snapshot must keep the current tool");
    assert_eq!(tool.tool_name, "native.git.status");
    assert_eq!(tool.state, "STARTED");
}
