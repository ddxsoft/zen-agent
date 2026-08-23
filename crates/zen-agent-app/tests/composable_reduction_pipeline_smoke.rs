use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ChatCompletionRequest, ModelMessage, ReductionApplyMetadata,
    ReductionApplyMode, ReductionStageId, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SessionId, ToolCallCompletedPayload, ToolInputSchema, ToolSpec, UserPromptSubmittedPayload,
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

#[test]
fn pipeline_applies_projection_reload_then_microcompact_in_one_invocation() -> Result<()> {
    let first = run_multi_stage_pipeline(Vec::new())?;
    assert_eq!(
        first.applied_stages,
        vec!["tool_projection_reload", "microcompact"]
    );
    Ok(())
}

#[test]
fn pipeline_success_does_not_terminal_before_later_eligible_stage() -> Result<()> {
    let result = run_multi_stage_pipeline(Vec::new())?;
    assert!(result.messages.len() <= tool_messages_for_pipeline().len());
    assert_eq!(result.applied_stages.len(), 2);
    assert_ne!(result.outcome.canonical_name(), "context_exhausted");
    Ok(())
}

#[test]
fn replay_covered_range_skips_only_the_affected_stage() {
    let result = zen_agent_app::accumulate_stage_controls_for_test(vec![
        (
            "microcompact".to_owned(),
            "skip".to_owned(),
            Some("replay_range_covered".to_owned()),
            Some((2, 7)),
        ),
        (
            "tool_projection_reload".to_owned(),
            "continue_changed".to_owned(),
            None,
            None,
        ),
    ]);
    assert_eq!(result.skipped_stages, vec!["microcompact"]);
    assert_eq!(result.applied_stages, vec!["tool_projection_reload"]);
    assert_eq!(result.remaining_reducible_stage_count, 0);
}

#[test]
fn new_checkpoint_range_protects_later_stages_in_the_same_invocation() -> Result<()> {
    let result = run_multi_stage_pipeline(Vec::new())?;
    assert!(result
        .skipped_stages
        .iter()
        .any(|stage| stage == "deterministic_autocompact"));
    assert!(result
        .skipped_reasons
        .iter()
        .any(|reason| reason == "replay_range_covered"));
    Ok(())
}

#[test]
fn pipeline_trace_serializes_ordered_bounded_stage_evidence_summaries() -> Result<()> {
    let first = run_multi_stage_pipeline(Vec::new())?;
    let second = run_multi_stage_pipeline(Vec::new())?;
    assert_eq!(first.applied_stages, second.applied_stages);
    assert_eq!(first.skipped_stages, second.skipped_stages);
    assert_eq!(first.skipped_reasons, second.skipped_reasons);
    assert!(first.applied_stages.len() <= 4);
    assert!(first.skipped_stages.len() <= 4);
    assert!(first.degraded_stages.len() <= 4);
    assert!(first.stage_remeasure_count <= 4);
    assert!(first.final_estimated_input_units > 0);
    for stage in first
        .applied_stages
        .iter()
        .chain(first.skipped_stages.iter())
        .chain(first.degraded_stages.iter())
    {
        assert!([
            "tool_projection_reload",
            "microcompact",
            "deterministic_autocompact",
            "transcript_llm_autocompact",
        ]
        .contains(&stage.as_str()));
    }
    Ok(())
}

#[test]
fn changed_stage_is_remeasured_before_next_stage_gate() -> Result<()> {
    let result = run_multi_stage_pipeline(Vec::new())?;
    assert_eq!(result.stage_remeasure_count, 2);
    assert_eq!(
        result.final_estimated_input_units,
        zen_agent_app::estimate_request_units_for_test(
            &ChatCompletionRequest {
                messages: result.messages.clone(),
                tools: Vec::new(),
            },
            128,
        )
        .total_input_units
    );
    Ok(())
}

#[test]
fn unchanged_or_skipped_stage_does_not_create_fake_remeasurement() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    let result = zen_agent_app::run_composable_reduction_pipeline_for_test(
        vec![
            ModelMessage::system("system"),
            ModelMessage::user("current"),
        ],
        session_id,
        policy,
        90,
        100,
        Vec::new(),
        Vec::new(),
        Vec::new(),
    )?;
    assert_eq!(result.stage_remeasure_count, 0);
    Ok(())
}

#[test]
fn remeasure_counts_tool_schema_and_protocol_once() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let tools = vec![ToolSpec::native(
        "native.echo",
        "bounded echo tool",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    )];
    let result = zen_agent_app::run_composable_reduction_pipeline_with_request_view_for_test(
        tool_messages_for_pipeline(),
        session_id.clone(),
        multi_stage_policy(),
        90,
        100,
        repeated_tool_noise_events(&session_id)?,
        vec![("tool-7".to_owned(), "bounded projection".to_owned())],
        Vec::new(),
        tools.clone(),
        37,
        true,
    )?;
    let expected = zen_agent_app::estimate_request_units_for_test(
        &ChatCompletionRequest {
            messages: result.messages.clone(),
            tools,
        },
        37,
    );
    assert_eq!(
        result.final_estimated_input_units,
        expected.total_input_units
    );
    Ok(())
}

#[test]
fn soft_trigger_recheck_uses_percent_derived_from_current_units() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let result = zen_agent_app::run_composable_reduction_pipeline_with_request_view_for_test(
        vec![
            ModelMessage::system("system"),
            ModelMessage::tool(
                "tool-7",
                Some("native.echo".to_owned()),
                "projection_candidate ".repeat(180),
            ),
            ModelMessage::user("current"),
        ],
        session_id,
        multi_stage_policy(),
        9_000,
        10_000,
        Vec::new(),
        vec![("tool-7".to_owned(), "small".to_owned())],
        Vec::new(),
        Vec::new(),
        128,
        true,
    )?;
    assert_eq!(result.applied_stages, vec!["tool_projection_reload"]);
    assert!(result
        .skipped_reasons
        .iter()
        .any(|reason| reason == "below_soft_trigger"));
    Ok(())
}

#[test]
fn provisional_submit_view_is_traced_but_never_treated_as_final_guard() -> Result<()> {
    let result = run_multi_stage_pipeline(Vec::new())?;
    assert!(result.request_view_provisional);
    assert!(result.stage_remeasure_count > 0);
    Ok(())
}

fn run_multi_stage_pipeline(
    replay_baseline_ranges: Vec<(i64, i64)>,
) -> Result<zen_agent_app::ProductionReductionTestOutcome> {
    let session_id = SessionId(Uuid::new_v4());
    zen_agent_app::run_composable_reduction_pipeline_for_test(
        tool_messages_for_pipeline(),
        session_id.clone(),
        multi_stage_policy(),
        90,
        100,
        repeated_tool_noise_events(&session_id)?,
        vec![("tool-7".to_owned(), "bounded projection".to_owned())],
        replay_baseline_ranges,
    )
}

fn multi_stage_policy() -> zen_agent_domain::ContextReductionPolicy {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;
    policy.compaction_trigger_percent = 60;
    policy
}

fn tool_messages_for_pipeline() -> Vec<ModelMessage> {
    vec![
        ModelMessage::system("system"),
        ModelMessage::user("prior context"),
        ModelMessage::tool(
            "tool-2",
            Some("native.echo".to_owned()),
            "repeated_tool_noise ".repeat(180),
        ),
        ModelMessage::tool(
            "tool-7",
            Some("native.echo".to_owned()),
            "projection_candidate ".repeat(180),
        ),
        ModelMessage::user("current prompt"),
    ]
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
