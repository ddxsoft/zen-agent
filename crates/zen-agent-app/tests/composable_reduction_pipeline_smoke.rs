use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ModelMessage, ReductionApplyMetadata, ReductionApplyMode,
    ReductionStageId, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
    ToolCallCompletedPayload, UserPromptSubmittedPayload,
};

#[test]
fn tool_projection_reload_adapter_reports_continue_changed() {
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::tool("tool-1", Some("shell".to_owned()), "raw output ".repeat(80)),
        ModelMessage::user("current prompt"),
    ];
    let projections = vec![("tool-1".to_owned(), "bounded projection".to_owned())];
    let direct = zen_agent_app::run_tool_projection_reload_stage_for_test(
        messages.clone(),
        projections.clone(),
    );
    let adapted = zen_agent_app::adapt_tool_projection_reload_stage_for_test(messages, projections);

    assert_eq!(adapted.stage_id, "tool_projection_reload");
    assert_eq!(adapted.control, "continue_changed");
    assert_eq!(adapted.messages, direct.messages);
    assert_eq!(adapted.apply_metadata, direct.apply_metadata);
}

#[test]
fn microcompact_adapter_distinguishes_changed_from_no_eligible_input() -> Result<()> {
    let messages = tool_messages();
    let skipped = zen_agent_app::adapt_microcompact_stage_for_test(
        messages.clone(),
        SessionId(Uuid::new_v4()),
        Vec::new(),
        Vec::new(),
    )?;
    assert_eq!(skipped.control, "skip");
    assert_eq!(skipped.skip_reason.as_deref(), Some("no_eligible_input"));
    assert_eq!(skipped.messages, messages);

    let session_id = SessionId(Uuid::new_v4());
    let changed = zen_agent_app::adapt_microcompact_stage_for_test(
        tool_messages(),
        session_id.clone(),
        repeated_tool_noise_events(&session_id)?,
        Vec::new(),
    )?;
    assert_eq!(changed.control, "continue_changed");
    assert_eq!(
        changed.apply_metadata.apply_mode,
        ReductionApplyMode::InPlaceMutate
    );
    Ok(())
}

#[test]
fn deterministic_autocompact_adapter_preserves_checkpoint_and_source_range() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let adapted = zen_agent_app::adapt_deterministic_autocompact_stage_for_test(
        vec![
            ModelMessage::system("system"),
            ModelMessage::user("prior context ".repeat(160)),
            ModelMessage::assistant("completed prior work"),
            ModelMessage::user("current prompt"),
        ],
        session_id.clone(),
        task_fact_events(&session_id)?,
        Vec::new(),
    )?;

    assert_eq!(adapted.stage_id, "deterministic_autocompact");
    assert_eq!(adapted.control, "continue_changed");
    assert!(adapted.checkpoint_updated);
    assert_eq!(adapted.source_range, Some((2, 5)));
    assert!(matches!(
        adapted.apply_metadata.apply_mode,
        ReductionApplyMode::InPlaceMutate
    ));
    Ok(())
}

#[test]
fn transcript_llm_adapter_maps_open_breaker_to_skip() {
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("current"),
    ];
    let mut apply_metadata = ReductionApplyMetadata::no_apply(2);
    apply_metadata.degraded_reason = Some("breaker_open".to_owned());

    let adapted =
        zen_agent_app::adapt_transcript_stage_metadata_for_test(messages.clone(), apply_metadata);

    assert_eq!(adapted.stage_id, "transcript_llm_autocompact");
    assert_eq!(adapted.control, "skip");
    assert_eq!(adapted.skip_reason.as_deref(), Some("breaker_open"));
    assert_eq!(adapted.messages, messages);
}

#[test]
fn stage_failure_maps_to_degraded_continue_without_losing_last_messages() {
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("current"),
    ];
    let adapted = zen_agent_app::adapt_stage_error_for_test(
        ReductionStageId::Microcompact,
        messages.clone(),
        "fixture stage failure",
    );

    assert_eq!(adapted.control, "continue_unchanged");
    assert_eq!(
        adapted.degraded_reason.as_deref(),
        Some("stage_failed_continue")
    );
    assert_eq!(adapted.messages, messages);
}

fn tool_messages() -> Vec<ModelMessage> {
    vec![
        ModelMessage::system("system"),
        ModelMessage::user("prior context"),
        ModelMessage::tool(
            "tool-2",
            Some("native.echo".to_owned()),
            "repeated_tool_noise ".repeat(120),
        ),
        ModelMessage::tool(
            "tool-3",
            Some("native.echo".to_owned()),
            "repeated_tool_noise ".repeat(120),
        ),
        ModelMessage::user("current prompt"),
    ]
}

fn repeated_tool_noise_events(session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
    let mut events = Vec::new();
    for sequence_no in 2..=7 {
        events.push(runtime_event(
            session_id,
            sequence_no,
            RuntimeEventKind::ToolCallCompleted,
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: format!("tool-{sequence_no}"),
                task_id: format!("task-{sequence_no}"),
                turn_id: String::new(),
                tool_name: "native.echo".to_owned(),
                outcome: "SUCCEEDED".to_owned(),
                output_json: serde_json::json!({
                    "contract_kind": "tool_succeeded",
                    "truncated": true,
                    "stdout": "repeated_tool_noise repeated_tool_noise repeated_tool_noise repeated_tool_noise",
                    "summary": "repeated_tool_noise"
                })
                .to_string(),
                output_projection_json: None,
            })?,
        ));
    }
    Ok(events)
}

fn task_fact_events(session_id: &SessionId) -> Result<Vec<RuntimeEventRecord>> {
    Ok(vec![
        runtime_event(
            session_id,
            2,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: "current_task_goal: implement composable pipeline".to_owned(),
            })?,
        ),
        runtime_event(
            session_id,
            3,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text: "completed_steps: adapter contract frozen".to_owned(),
            })?,
        ),
        runtime_event(
            session_id,
            4,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: "decision: retain source-linked evidence".to_owned(),
            })?,
        ),
        runtime_event(
            session_id,
            5,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text: "completed_steps: checkpoint remains bounded".to_owned(),
            })?,
        ),
    ])
}

fn runtime_event(
    session_id: &SessionId,
    sequence_no: i64,
    event_kind: RuntimeEventKind,
    payload_json: String,
) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id: session_id.clone(),
        sequence_no,
        event_kind,
        payload_json,
        recorded_at: OffsetDateTime::now_utc(),
    }
}
