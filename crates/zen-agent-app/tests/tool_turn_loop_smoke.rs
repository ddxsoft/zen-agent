use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult,
    ContextPlanningRolloutOverride, ContextReductionPolicy, ContextReductionPolicyOverride,
    FrontierRuntimeMode, MemoryDepositionPolicy, MemoryImportanceSignal, MemoryScope,
    ModelCallStartedPayload, ModelMessage, ModelMessageRole, ModelToolCall,
    ProviderCalibrationMode, ToolCallCompletedPayload, ToolCallId, ToolCallLifecycleState,
    ToolCallRecord, ToolCallRequestedPayload, ToolCallStartedPayload,
};
use zen_agent_ports::{ChatModelPort, TaskStorePort, ToolCallStorePort};

#[test]
fn skill_discovery_routing_precedes_external_tool_executor_dispatch() {
    let dispatcher = include_str!("../src/app/services/tool/container_dispatcher/mod.rs");
    let special = include_str!("../src/app/services/tool/container_dispatcher/special_tools.rs");
    let recommend = dispatcher
        .find("tool_call.tool_name == \"skill.recommend\"")
        .expect("recommend route");
    let preview = dispatcher
        .find("tool_call.tool_name == \"skill.preview\"")
        .expect("preview route");
    let executor = dispatcher[recommend..]
        .find("self.deps.executor.execute_tool(request)")
        .map(|offset| recommend + offset)
        .expect("external executor fallback");
    assert!(recommend < executor);
    assert!(preview < executor);
    assert!(special.contains("#[serde(deny_unknown_fields)]"));
}

#[test]
fn tool_turn_recheck_uses_same_provider_usage_calibration_contract() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .expect("system clock should be after unix epoch")
        .as_secs();
    let trace = zen_agent_app::build_prompt_pressure_trace_for_messages_for_test(
        &[ModelMessage::system("tool-loop")],
        zen_agent_app::PromptPressureInputForTest {
            workspace_id: Some("workspace-a".to_owned()),
            session_id: Some("session-a".to_owned()),
            provider: Some("stream-test".to_owned()),
            model: Some("stream-model".to_owned()),
            policy_digest: Some("policy-1".to_owned()),
            section_schema_revision: 1,
            provider_calibration_mode: ProviderCalibrationMode::Calibrated,
            provider_max_context_units: Some(4_096),
            latest_usage_provider: Some("stream-test".to_owned()),
            latest_usage_model: Some("stream-model".to_owned()),
            latest_usage_policy_digest: Some("policy-1".to_owned()),
            latest_usage_section_schema_revision: Some(1),
            latest_usage_total_tokens: Some(1_800),
            latest_usage_recorded_at_unix_secs: Some(now),
            latest_usage_recorded_sequence_no: Some(42),
            projection_through_sequence_no: Some(41),
            workspace_override: None,
            unsafe_allow_exceed_provider_window: false,
        },
    );

    let expected_current_units =
        zen_agent_app::estimate_messages_units_for_test(&[ModelMessage::system("tool-loop")]);
    assert_eq!(trace.recovery_note, "tool_loop_recheck");
    assert_eq!(trace.used_context_units, expected_current_units);
    assert_eq!(trace.current_estimated_input_units, expected_current_units);
    assert_ne!(trace.used_context_units, 1_800);
    assert_eq!(trace.pressure_source, "provider_metadata_estimate");
    assert_eq!(
        trace.calibration_source,
        "latest_provider_usage_observation"
    );
    assert_eq!(
        trace.calibration_note.as_deref(),
        Some("pressure_source=current_request_estimate")
    );
    assert_eq!(trace.estimator_revision, 1);
}

#[tokio::test]
async fn repeated_tool_failure_proposes_workspace_tool_rule_candidate() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;

    let candidate = service
        .memory()
        .propose_memory_deposition_for_test(make_repeated_tool_failure_for_test(
            "workspace-1",
            "tool:native.fs.grep",
            3,
        ))
        .await?;

    assert_eq!(candidate.state.as_str(), "proposed");
    assert_eq!(candidate.scope, MemoryScope::Workspace);
    assert_eq!(candidate.kind.as_str(), "tool_rule");
    assert_eq!(
        candidate.rule_sub_key.as_deref(),
        Some("tool:native.fs.grep")
    );
    assert!(candidate.duplicate_key.starts_with("v2:"));
    assert_eq!(candidate.duplicate_key.len(), 67);
    assert!(candidate.duplicate_key[3..]
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit()));
    Ok(())
}

#[tokio::test]
async fn submit_prompt_executes_model_requested_tool_before_final_answer() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please use a tool to echo hello".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    assert_eq!(reply.assistant_text, "tool-finished: hello");
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native.echo");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    let event_types: Vec<_> = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(event_types.contains(&"UserPromptSubmitted"));
    assert!(event_types.contains(&"TaskStateChanged"));
    assert!(event_types.contains(&"ContextSignalEmitted"));
    assert!(event_types.contains(&"ModelCallStarted"));
    assert!(event_types.contains(&"ModelCallCompleted"));
    assert!(event_types.contains(&"PolicyDecisionRecorded"));
    assert!(event_types.contains(&"SandboxProfileSelected"));
    assert!(event_types.contains(&"ToolCallRequested"));
    assert!(event_types.contains(&"ToolCallStarted"));
    assert!(event_types.contains(&"ToolCallCompleted"));
    assert!(event_types.contains(&"BudgetCharged"));
    assert!(event_types.contains(&"AssistantTurnCompleted"));
    for event in [
        "UserPromptSubmitted",
        "ToolCallRequested",
        "ToolCallStarted",
        "ToolCallCompleted",
        "AssistantTurnCompleted",
    ] {
        assert_eq!(
            event_types.iter().filter(|kind| **kind == event).count(),
            1,
            "duplicate or missing {event}"
        );
    }
    assert_eq!(
        event_types
            .iter()
            .filter(|kind| **kind == "ModelCallStarted")
            .count(),
        2
    );
    assert_eq!(
        event_types
            .iter()
            .filter(|kind| **kind == "ModelCallCompleted")
            .count(),
        2
    );
    let tool_order = [
        "ToolCallRequested",
        "ToolCallStarted",
        "ToolCallCompleted",
        "AssistantTurnCompleted",
    ]
    .map(|event| event_types.iter().position(|kind| *kind == event).unwrap());
    assert!(tool_order.windows(2).all(|pair| pair[0] < pair[1]));
    let task = service
        .task()
        .get_task(reply.task_id.clone())
        .await?
        .expect("completed task must remain queryable");
    assert_eq!(task.task_id, reply.task_id);
    assert_eq!(task.session_id, started.session_id);
    assert_eq!(task.lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn memory_recall_tool_runs_after_approval_and_returns_no_raw_content() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .memory()
        .remember_user_memory(
            "raw-secret-title".to_owned(),
            "Prefer concise plans secret=raw-secret".to_owned(),
        )
        .await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id,
            r#"tool:memory.recall_on_demand {"query_text":"concise plans","scopes":["USER"],"limit":5,"min_score":1,"char_budget":2048}"#
                .to_owned(),
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");

    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "bounded recall approved".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(approved.task_id)
        .await?;
    let output = tool_calls[0].output_json.as_deref().expect("tool output");

    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "memory.recall_on_demand");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    assert!(output.contains(r#""state":"ok""#));
    assert!(output.contains(r#""reason":"matched""#));
    assert!(output.contains("memory_id"));
    assert!(!output.contains("raw-secret-title"));
    assert!(!output.contains("raw-secret"));
    assert!(!output.contains("Prefer concise plans"));
    Ok(())
}

#[tokio::test]
async fn tool_loop_rechecks_context_pressure_before_second_model_call() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            format!("please use a tool to echo hello {}", "context ".repeat(500)),
        )
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;
    let event_types = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect::<Vec<_>>();
    let model_call_indices = event_types
        .iter()
        .enumerate()
        .filter_map(|(index, kind)| (*kind == "ModelCallStarted").then_some(index))
        .collect::<Vec<_>>();
    assert!(model_call_indices.len() >= 2);
    let first_model_call_index = model_call_indices[0];
    let second_model_call_index = model_call_indices[1];
    let recheck_index = events
        .iter()
        .enumerate()
        .find(|(index, event)| {
            *index > first_model_call_index
                && *index < second_model_call_index
                && event.event_kind == "ContextSignalEmitted"
                && event.payload_json.contains("\"pressure_source\"")
                && event.payload_json.contains("\"calibration_source\"")
        })
        .expect("tool loop context re-check")
        .0;

    assert!(recheck_index < second_model_call_index);
    assert!(events[recheck_index]
        .payload_json
        .contains("\"pressure_source\":\"heuristic_estimate\""));
    assert!(events[recheck_index]
        .payload_json
        .contains("\"max_context_units\":8000"));
    Ok(())
}

#[tokio::test]
async fn tool_loop_reduction_runs_before_each_model_call() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please use a tool to echo hello".to_owned(),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;
    let event_types = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect::<Vec<_>>();
    let model_call_indices = event_types
        .iter()
        .enumerate()
        .filter_map(|(index, kind)| (*kind == "ModelCallStarted").then_some(index))
        .collect::<Vec<_>>();

    assert!(model_call_indices.len() >= 2);
    let second_model_call_index = model_call_indices[1];
    let recheck = events
        .iter()
        .enumerate()
        .find(|(index, event)| {
            *index < second_model_call_index
                && event.event_kind == "ContextSignalEmitted"
                && event
                    .payload_json
                    .contains(r#""reduction_outcome":"legacy_deterministic_preserved""#)
                && event.payload_json.contains("reduction_stage=production")
                && event
                    .payload_json
                    .contains("reduction_invocation=tool_loop_recheck")
        })
        .expect("tool-loop production reduction context signal");

    assert!(recheck.0 < second_model_call_index);
    Ok(())
}

#[tokio::test]
async fn tool_loop_runs_guard_linked_pipeline_when_new_stages_enabled() -> Result<()> {
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.microcompact_enabled = true;
    reduction.deterministic_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please use a tool to echo hello".to_owned(),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    let signal = events
        .iter()
        .find(|event| {
            event.event_kind == "ContextSignalEmitted"
                && event
                    .payload_json
                    .contains("reduction_invocation=tool_loop_recheck")
                && !event
                    .payload_json
                    .contains(r#""reduction_outcome":"legacy_deterministic_preserved""#)
        })
        .expect("tool loop guard-linked reduction signal");

    assert!(
        signal.payload_json.contains("reduction_stage=microcompact")
            || signal
                .payload_json
                .contains("reduction_stage=deterministic_autocompact")
            || signal
                .payload_json
                .contains("reduction_stage=replay_sequence_guard")
            || signal
                .payload_json
                .contains("reduction_stage=transcript_llm_autocompact")
            || (signal.payload_json.contains("reduction_stage=guard")
                && signal
                    .payload_json
                    .contains(r#""reduction_outcome":"noop""#)),
        "unexpected tool-loop reduction signal: {}",
        signal.payload_json
    );
    Ok(())
}

#[tokio::test]
async fn workspace_canary_override_applies_reduction_on_tool_loop_recheck() -> Result<()> {
    let chat_model = LongToolLoopCanaryModel::new(2, 900);
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(chat_model.clone())
        .await?;
    let started = service.session().start_session().await?;

    service
        .upsert_workspace_reduction_policy_override_for_test(
            started.workspace_id.clone(),
            zen_agent_domain::ContextReductionPolicyOverride {
                new_reduction_stages_enabled: Some(true),
                microcompact_enabled: Some(true),
                deterministic_autocompact_enabled: Some(true),
                compaction_trigger_percent: Some(1),
                hard_limit_percent: Some(90),
                max_consecutive_compaction_failures: Some(3),
                ..Default::default()
            },
        )
        .await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "run deterministic long tool loop canary".to_owned(),
        )
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;

    let signal = events
        .iter()
        .find(|event| {
            event.event_kind == "ContextSignalEmitted"
                && event
                    .payload_json
                    .contains("reduction_invocation=tool_loop_recheck")
                && !event
                    .payload_json
                    .contains(r#""reduction_outcome":"legacy_deterministic_preserved""#)
        })
        .expect("workspace canary tool-loop reduction signal");

    assert!(
        signal.payload_json.contains("reduction_stage=microcompact")
            || signal
                .payload_json
                .contains("reduction_stage=deterministic_autocompact")
            || signal
                .payload_json
                .contains("reduction_stage=replay_sequence_guard")
            || (signal
                .payload_json
                .contains("reduction_stage=transcript_llm_autocompact")
                && signal
                    .payload_json
                    .contains(r#""reduction_outcome":"noop""#))
            || (signal.payload_json.contains("reduction_stage=guard")
                && signal
                    .payload_json
                    .contains(r#""reduction_outcome":"noop""#)),
        "unexpected workspace canary tool-loop reduction signal: {}",
        signal.payload_json
    );
    assert!(!signal.payload_json.contains("output_json"));
    assert!(
        chat_model.captured_requests().len() >= 3,
        "tool loop must make multiple model calls"
    );
    Ok(())
}

#[test]
fn tool_loop_recheck_final_recheck_uses_applied_messages() -> Result<()> {
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.microcompact_enabled = true;
    reduction.deterministic_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 60;

    let large_tool_output = format!(
        "{{\"stdout\":\"{} repeated_tool_noise diagnostic diagnostic diagnostic\"}}",
        "noise ".repeat(400)
    );
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("before tool"),
        ModelMessage::tool(
            "tool-1",
            Some("shell".to_owned()),
            large_tool_output.clone(),
        ),
        ModelMessage::user("current prompt must remain"),
    ];

    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        messages,
        reduction,
        zen_agent_domain::ReductionInvocation::ToolLoopRecheck,
        None,
        vec![],
        Some(75),
        vec![
            (
                "ToolCallCompleted",
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: "tool-1".to_owned(),
                    task_id: "task-1".to_owned(),
                    turn_id: String::new(),
                    tool_name: "shell".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    output_json: large_tool_output,
                    output_projection_json: None,
                })?,
            ),
            (
                "ToolCallCompleted",
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: "tool-2".to_owned(),
                    task_id: "task-2".to_owned(),
                    turn_id: String::new(),
                    tool_name: "shell".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    output_json: serde_json::json!({
                        "stdout": "noise noise noise repeated_tool_noise"
                    })
                    .to_string(),
                    output_projection_json: None,
                })?,
            ),
        ],
    )?;

    assert_eq!(outcome.stage.as_deref(), Some("microcompact"));
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::InPlaceMutate
    );
    assert_eq!(
        outcome.apply_metadata.effective_units_after,
        zen_agent_app::final_pressure_recheck_for_test(&outcome.messages)
    );
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("MICROCOMPACT CHECKPOINT")));
    assert!(outcome.stats.bytes_freed > 0);
    Ok(())
}

#[test]
fn tool_loop_recheck_mutates_messages_when_stage_applies() -> Result<()> {
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.microcompact_enabled = true;
    reduction.deterministic_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 60;

    let large_tool_output = format!(
        "{{\"stdout\":\"{} repeated_tool_noise diagnostic diagnostic diagnostic\"}}",
        "tool_loop_mutation_noise ".repeat(500)
    );
    let original_messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("before tool"),
        ModelMessage::tool(
            "tool-loop-mutate-1",
            Some("shell".to_owned()),
            large_tool_output.clone(),
        ),
        ModelMessage::user("current prompt must remain"),
    ];
    let event_payloads = vec![
        (
            "ToolCallCompleted",
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: "tool-loop-mutate-1".to_owned(),
                task_id: "task-1".to_owned(),
                turn_id: String::new(),
                tool_name: "shell".to_owned(),
                outcome: "SUCCEEDED".to_owned(),
                output_json: large_tool_output,
                output_projection_json: None,
            })?,
        ),
        (
            "ToolCallCompleted",
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: "tool-loop-mutate-2".to_owned(),
                task_id: "task-2".to_owned(),
                turn_id: String::new(),
                tool_name: "shell".to_owned(),
                outcome: "SUCCEEDED".to_owned(),
                output_json: serde_json::json!({
                    "stdout": "noise noise noise repeated_tool_noise diagnostic diagnostic diagnostic"
                })
                .to_string(),
                output_projection_json: None,
            })?,
        ),
    ];
    let event_payloads_before = event_payloads.clone();

    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        original_messages.clone(),
        reduction,
        zen_agent_domain::ReductionInvocation::ToolLoopRecheck,
        None,
        vec![],
        Some(75),
        event_payloads.clone(),
    )?;

    assert_eq!(outcome.stage.as_deref(), Some("microcompact"));
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::InPlaceMutate
    );
    assert_ne!(original_messages, outcome.messages);
    assert!(
        outcome.apply_metadata.effective_units_after
            < outcome.apply_metadata.effective_units_before
    );
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("MICROCOMPACT CHECKPOINT")));
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("current prompt must remain")));
    assert_eq!(event_payloads_before, event_payloads);
    Ok(())
}

#[tokio::test]
async fn long_tool_loop_canary_fixture_utilization_bounded() -> Result<()> {
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.microcompact_enabled = true;
    reduction.deterministic_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;

    let chat_model = LongToolLoopCanaryModel::new(2, 900);
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_app_with_chat_model(chat_model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "run deterministic long tool loop canary".to_owned(),
        )
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let context_signals = events
        .iter()
        .filter(|event| event.event_kind == "ContextSignalEmitted")
        .map(|event| event.payload_json.clone())
        .collect::<Vec<_>>();
    let captured = chat_model.captured_requests();
    assert!(
        captured.len() >= 3,
        "tool loop must make multiple model calls"
    );

    let mut saw_checkpoint_after_first_call = false;
    for request in captured.iter().skip(1) {
        let units = zen_agent_app::final_pressure_recheck_for_test(&request.messages);
        assert!(
            units <= 32_000,
            "post-apply tool-loop pressure should stay within provider window"
        );
        saw_checkpoint_after_first_call |= request
            .messages
            .iter()
            .any(|message| message.content.contains("MICROCOMPACT CHECKPOINT"));
    }
    assert!(
        saw_checkpoint_after_first_call,
        "context signals: {:?}; captured request contents: {:?}",
        context_signals,
        captured
            .iter()
            .map(|request| request
                .messages
                .iter()
                .map(|message| message.content.clone())
                .collect::<Vec<_>>())
            .collect::<Vec<_>>()
    );
    let final_request = captured.last().expect("final model request");
    let final_units = zen_agent_app::final_pressure_recheck_for_test(&final_request.messages);
    let raw_first_tool = LongToolLoopCanaryModel::raw_tool_output_for_repeat(900);
    let mut unapplied_messages = final_request.messages.clone();
    for message in &mut unapplied_messages {
        if message.content.contains("MICROCOMPACT CHECKPOINT") {
            message.content = raw_first_tool.clone();
            break;
        }
    }
    assert!(
        final_units < zen_agent_app::final_pressure_recheck_for_test(&unapplied_messages),
        "final tool-loop prompt should be lighter than the same prompt without apply"
    );

    assert!(events
        .iter()
        .any(|event| event.event_kind == "ToolCallCompleted"));
    Ok(())
}

#[tokio::test]
async fn tool_loop_recheck_projection_reload_drops_effective_units_without_second_llm_call(
) -> Result<()> {
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.tool_llm_summarizer_enabled = true;
    reduction.tool_summarizer_threshold_tokens = 1;
    reduction.tool_summarizer_max_payload_tokens = 256;
    reduction.tool_summarizer_model = Some("cheap-test-model".to_owned());
    reduction.microcompact_enabled = true;
    reduction.deterministic_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;

    let raw_marker = "repeated_tool_noise diagnostic diagnostic diagnostic";
    let chat_model = LongToolLoopCanaryModel::new(1, 900);
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_app_with_chat_model(chat_model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "run deterministic long tool loop canary".to_owned(),
        )
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");

    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    assert_eq!(tool_calls.len(), 1);
    let projection = service
        .task()
        .get_tool_output_projection(tool_calls[0].tool_call_id.clone())
        .await?
        .expect("tool projection");
    assert!(projection
        .compacted_output_json
        .contains("LLM COMPACTION CHECKPOINT"));
    assert!(!projection.compacted_output_json.contains(raw_marker));

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let context_signals = events
        .iter()
        .filter(|event| event.event_kind == "ContextSignalEmitted")
        .map(|event| event.payload_json.clone())
        .collect::<Vec<_>>();
    let signal = events
        .iter()
        .find(|event| {
            event.event_kind == "ContextSignalEmitted"
                && event
                    .payload_json
                    .contains("reduction_invocation=tool_loop_recheck")
                && event
                    .payload_json
                    .contains("reduction_stage=tool_projection_reload")
                && event
                    .payload_json
                    .contains(r#""reduction_apply_mode":"projection_reload""#)
        })
        .unwrap_or_else(|| {
            panic!(
                "tool-loop projection reload context signal; saw context signals: {:?}",
                context_signals
            )
        });
    let signal_payload: serde_json::Value = serde_json::from_str(&signal.payload_json)?;
    let before = signal_payload["effective_units_before"]
        .as_u64()
        .expect("effective_units_before");
    let after = signal_payload["effective_units_after"]
        .as_u64()
        .expect("effective_units_after");
    assert!(after < before);

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 20)
        .await?;
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_layer.as_deref(),
        Some("tool_output_compaction")
    );
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_state.as_deref(),
        Some("succeeded")
    );
    let rollups = service
        .diagnostics()
        .inspect_workspace_reduction_metrics_for_test("default".to_owned(), 0, i64::MAX)
        .await?;
    assert!(
        rollups.iter().any(|rollup| rollup.llm_attempt_count > 0),
        "tool LLM summarizer attempts must contribute to LLM canary rollups: {rollups:?}"
    );
    Ok(())
}

#[tokio::test]
async fn tool_loop_recheck_records_single_llm_attempt_per_tool_call_across_rechecks() -> Result<()>
{
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.tool_llm_summarizer_enabled = true;
    reduction.tool_summarizer_threshold_tokens = 1;
    reduction.tool_summarizer_max_payload_tokens = 256;
    reduction.tool_summarizer_model = Some("cheap-test-model".to_owned());
    reduction.microcompact_enabled = true;
    reduction.deterministic_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;

    let chat_model = LongToolLoopCanaryModel::new(2, 900);
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_app_with_chat_model(chat_model.clone())
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "run deterministic long tool loop canary".to_owned(),
        )
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");

    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    assert_eq!(tool_calls.len(), 2);
    for tool_call in &tool_calls {
        let projection = service
            .task()
            .get_tool_output_projection(tool_call.tool_call_id.clone())
            .await?
            .expect("tool projection");
        assert!(projection
            .compacted_output_json
            .contains("LLM COMPACTION CHECKPOINT"));
    }

    let summarizer_request_count = chat_model
        .captured_requests()
        .iter()
        .filter(|request| {
            request.tools.is_empty()
                && request
                    .messages
                    .iter()
                    .any(|message| message.content.contains("COMPACTION SUMMARIZER REQUEST"))
        })
        .count();
    assert_eq!(
        summarizer_request_count,
        tool_calls.len(),
        "tool-loop rechecks must consume projections without another summarizer call"
    );

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let projection_reload_signals = events
        .iter()
        .filter(|event| {
            event.event_kind == "ContextSignalEmitted"
                && event
                    .payload_json
                    .contains("reduction_invocation=tool_loop_recheck")
                && event
                    .payload_json
                    .contains("reduction_stage=tool_projection_reload")
                && event
                    .payload_json
                    .contains(r#""reduction_apply_mode":"projection_reload""#)
        })
        .count();
    assert!(
        projection_reload_signals >= 1,
        "expected at least one post-tool projection reload"
    );

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 20)
        .await?;
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_layer.as_deref(),
        Some("tool_output_compaction")
    );
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_state.as_deref(),
        Some("succeeded")
    );
    Ok(())
}

fn transcript_tool_loop_policy() -> ContextReductionPolicy {
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.deterministic_autocompact_enabled = false;
    reduction.transcript_llm_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 90;
    reduction.hard_limit_percent = 100;
    reduction.transcript_summarizer_threshold_tokens = 1;
    reduction.transcript_summarizer_max_payload_tokens = 128;
    reduction.transcript_summarizer_model = Some("cheap-test-model".to_owned());
    reduction
}

#[tokio::test]
async fn tool_loop_recheck_rejects_an_oversized_live_exchange_without_summarizing() -> Result<()> {
    let mut chat_model = LongToolLoopCanaryModel::new(1, 9_000);
    chat_model.max_context_units = Some(24_000);
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(transcript_tool_loop_policy())
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_app_with_chat_model(chat_model.clone())
        .await?;
    let started = service.session().start_session().await?;
    let result = service
        .session()
        .submit_prompt(started.session_id.clone(), "tool canary".into())
        .await;
    assert!(!result.is_ok_and(|turn| turn.task_lifecycle_state == "COMPLETED"));
    assert_eq!(chat_model.captured_requests().len(), 1);
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert_eq!(
        events
            .iter()
            .filter(|e| e.event_kind == "ToolCallCompleted")
            .count(),
        1
    );
    let guard = events
        .iter()
        .rev()
        .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
        .unwrap();
    let payload: zen_agent_domain::ContextFinalGuardEvaluatedPayload =
        serde_json::from_str(&guard.payload_json)?;
    assert_eq!(payload.state, "context_exhausted");
    assert!(!payload.provider_call_allowed);
    Ok(())
}

#[tokio::test]
async fn tool_loop_recheck_transcript_llm_same_turn_utilization_drops_via_pipeline() -> Result<()> {
    let mut chat_model = LongToolLoopCanaryModel::new(1, 9_000);
    chat_model.warmup_turns = 1;
    chat_model.max_context_units = Some(40_000);
    // Shadow leaves the historical prefix eligible for tool-time reduction.
    // Legacy has already checkpointed that prefix during prompt assembly.
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(transcript_tool_loop_policy())
        .with_frontier_release_default(FrontierRuntimeMode::Shadow)
        .build_app_with_chat_model(chat_model.clone())
        .await?;
    let started = service.session().start_session().await?;
    let history = "prior transcript turn with bounded context ".repeat(40);
    service
        .session()
        .submit_prompt(started.session_id.clone(), history.clone())
        .await?;

    let current = "run deterministic long tool loop canary";
    let reply = service
        .session()
        .submit_prompt(started.session_id.clone(), current.to_owned())
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let signal = events
        .iter()
        .find(|event| {
            event.event_kind == "ContextSignalEmitted"
                && event
                    .payload_json
                    .contains("reduction_invocation=tool_loop_recheck")
                && event
                    .payload_json
                    .contains("reduction_stage=transcript_llm_autocompact")
                && event
                    .payload_json
                    .contains(r#""reduction_apply_mode":"in_place_mutate""#)
        })
        .expect("tool-loop transcript llm context signal");
    let signal_payload: serde_json::Value = serde_json::from_str(&signal.payload_json)?;
    let before = signal_payload["effective_units_before"]
        .as_u64()
        .expect("effective_units_before");
    let after = signal_payload["effective_units_after"]
        .as_u64()
        .expect("effective_units_after");
    assert!(after < before);

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 20)
        .await?;
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_layer.as_deref(),
        Some("prompt_replay")
    );
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_state.as_deref(),
        Some("succeeded")
    );
    let summarizer_request_count = chat_model
        .captured_requests()
        .iter()
        .filter(|request| {
            request.tools.is_empty()
                && request
                    .messages
                    .iter()
                    .any(|message| message.content.contains("COMPACTION SUMMARIZER REQUEST"))
        })
        .count();
    assert_eq!(summarizer_request_count, 1);
    let requests = chat_model.captured_requests();
    let messages = &requests.last().unwrap().messages;
    assert!(!messages
        .iter()
        .any(|message| message.content.contains(&history)));
    let live = messages
        .iter()
        .position(|message| message.role == ModelMessageRole::User && message.content == current)
        .unwrap();
    assert_eq!(messages.len() - live, 3);
    let call = &messages[live + 1].tool_calls[0];
    let result = &messages[live + 2];
    assert_eq!(result.role, ModelMessageRole::Tool);
    assert_eq!(result.tool_call_id.as_ref(), Some(&call.tool_call_id));
    assert!(result.content.contains("repeated_tool_noise"));
    Ok(())
}

#[test]
fn submit_prompt_and_tool_loop_share_reduction_stage_order() {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;
    policy.transcript_llm_autocompact_enabled = true;

    let submit = zen_agent_app::production_reduction_stage_order_for_test(
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        policy.clone(),
    );
    let tool_loop = zen_agent_app::production_reduction_stage_order_for_test(
        zen_agent_domain::ReductionInvocation::ToolLoopRecheck,
        policy,
    );

    assert_eq!(submit[1..], tool_loop[1..]);
    assert_eq!(submit[0], "submit_prompt");
    assert_eq!(tool_loop[0], "tool_loop_recheck");
    assert_eq!(
        &submit[1..],
        [
            "guard",
            "replay_sequence_guard",
            "tool_projection_reload",
            "microcompact",
            "deterministic_autocompact",
            "transcript_llm_autocompact",
        ]
    );
}

#[tokio::test]
async fn model_requested_approval_returns_waiting_approval() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;

    assert_eq!(reply.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(reply.approval_request_state.as_deref(), Some("PENDING"));
    assert!(service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn approved_model_requested_tool_resumes_model_and_completes_answer() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please request approval to echo hello".to_owned(),
        )
        .await?;
    let approval_id = waiting
        .approval_request_id
        .clone()
        .expect("approval id should exist");

    let approved = service
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await?;
    let task = service
        .task()
        .get_task(approved.task_id.clone())
        .await?
        .expect("task should exist");
    let transcript = service
        .session()
        .get_session_transcript(started.session_id.clone())
        .await?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(task.lifecycle_state, "COMPLETED");
    assert!(transcript
        .items
        .iter()
        .any(|item| item.text == "approved-tool-finished: hello"));
    Ok(())
}

#[tokio::test]
async fn invalid_model_tool_call_fails_task_and_records_failed_tool_call() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please request invalid tool call".to_owned(),
        )
        .await
        .expect_err("invalid model tool call should fail");

    assert!(err.to_string().contains("missing tool name"));
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .task()
        .get_task(session.latest_task_id.expect("task id"))
        .await?
        .expect("task should exist");
    let tool_calls = service
        .task()
        .list_task_tool_calls(task.task_id.clone())
        .await?;

    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].lifecycle_state, "FAILED");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap_or_default()
        .contains("missing tool name"));
    Ok(())
}

#[tokio::test]
async fn failing_model_requested_tool_records_failed_completion() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please call a failing tool".to_owned(),
        )
        .await
        .expect_err("failing model tool should fail");

    assert!(err.to_string().contains("missing field"));
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .task()
        .get_task(session.latest_task_id.expect("task id"))
        .await?
        .expect("task should exist");
    let tool_calls = service
        .task()
        .list_task_tool_calls(task.task_id.clone())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;

    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].lifecycle_state, "FAILED");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap_or_default()
        .contains("missing field"));
    let failed = events
        .iter()
        .find(|event| {
            event.event_kind == "ToolCallCompleted"
                && event.payload_json.contains("\"FAILED\"")
                && event.payload_json.contains("tool_failed")
        })
        .expect("failed model tool completion");
    let payload: serde_json::Value = serde_json::from_str(&failed.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;
    assert_eq!(output["contract_kind"], "tool_failed");
    assert_eq!(output["not_executed"], false);
    let follow_up = service
        .session()
        .submit_prompt(
            started.session_id,
            "continue after the failed tool turn".to_owned(),
        )
        .await?;
    assert_eq!(follow_up.task_lifecycle_state, "COMPLETED");
    Ok(())
}

#[tokio::test]
async fn model_tool_loop_exhaustion_fails_task_after_max_turns() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please loop on tools forever".to_owned(),
        )
        .await
        .expect_err("loop exhaustion should fail");

    assert!(err.to_string().contains("loop exhausted"));
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task = service
        .task()
        .get_task(session.latest_task_id.expect("task id"))
        .await?
        .expect("task should exist");
    let tool_calls = service
        .task()
        .list_task_tool_calls(task.task_id.clone())
        .await?;

    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(tool_calls.len(), 8);
    assert!(err.to_string().contains("after 8 iterations"));
    assert!(tool_calls
        .iter()
        .all(|call| call.lifecycle_state == "SUCCEEDED"));
    Ok(())
}

#[tokio::test]
async fn model_requested_fs_read_tool_returns_file_content_to_final_answer() -> Result<()> {
    let workspace = unique_workspace("model-fs-read")?;
    std::fs::write(workspace.join("note.txt"), "from file")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please read workspace note".to_owned(),
        )
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(reply.assistant_text.contains("from file"));
    Ok(())
}

#[tokio::test]
async fn direct_native_fs_list_tool_prompt_returns_bounded_listing() -> Result<()> {
    let workspace = unique_workspace("app-fs-list")?;
    std::fs::write(workspace.join("README.md"), "readme")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.list {\"path\":\".\",\"limit\":10}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "native.fs.list");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap_or_default()
        .contains("README.md"));
    Ok(())
}

#[tokio::test]
async fn direct_native_fs_glob_tool_prompt_returns_bounded_matches() -> Result<()> {
    let workspace = unique_workspace("app-fs-glob")?;
    std::fs::write(workspace.join("main.rs"), "fn main() {}")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.glob {\"pattern\":\"*.rs\"}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "native.fs.glob");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap_or_default()
        .contains("main.rs"));
    Ok(())
}

#[tokio::test]
async fn direct_native_fs_grep_tool_prompt_returns_bounded_matches() -> Result<()> {
    let workspace = unique_workspace("app-fs-grep")?;
    std::fs::write(workspace.join("main.rs"), "fn main() {}\n// needle\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.grep {\"query\":\"needle\",\"include\":\"*.rs\"}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "native.fs.grep");
    let output = tool_calls[0].output_json.as_deref().unwrap_or_default();
    assert!(output.contains("main.rs"));
    assert!(output.contains("\"summary_rule\":\"filesystem_grep_summary\""));
    assert!(output.contains("\"returned_bytes\""));
    Ok(())
}

#[tokio::test]
async fn direct_native_fs_edit_tool_prompt_requires_approval_then_updates_file() -> Result<()> {
    let workspace = unique_workspace("app-fs-edit")?;
    std::fs::write(workspace.join("note.txt"), "before\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service.session().submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.edit {\"path\":\"note.txt\",\"old_text\":\"before\\n\",\"new_text\":\"after\\n\"}"
                .to_owned(),
        )
        .await?;

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let output: serde_json::Value =
        serde_json::from_str(tool_calls[0].output_json.as_deref().unwrap_or_default())?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "native.fs.edit");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    assert_eq!(
        std::fs::read_to_string(workspace.join("note.txt"))?,
        "after\n"
    );
    assert_eq!(output["contract_kind"], "coder_mutation_outcome");
    assert_eq!(output["status"], "applied");
    Ok(())
}

#[tokio::test]
async fn direct_native_fs_patch_tool_prompt_requires_approval_then_updates_file() -> Result<()> {
    let workspace = unique_workspace("app-fs-patch")?;
    let file = workspace.join("src").join("lib.rs");
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, "before\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service.session().submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.patch {\"patch\":\"--- a/src/lib.rs\\n+++ b/src/lib.rs\\n@@ -1 +1 @@\\n-before\\n+after\\n\",\"expected_files\":[\"src/lib.rs\"],\"apply_mode\":\"strict\"}"
                .to_owned(),
        )
        .await?;

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approved = service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "ok".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let output: serde_json::Value =
        serde_json::from_str(tool_calls[0].output_json.as_deref().unwrap_or_default())?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "native.fs.patch");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    assert_eq!(std::fs::read_to_string(file)?, "after\n");
    assert_eq!(output["contract_kind"], "coder_mutation_outcome");
    assert_eq!(output["status"], "applied");
    Ok(())
}

#[tokio::test]
async fn direct_native_git_status_tool_prompt_returns_without_approval() -> Result<()> {
    let workspace = unique_workspace("app-git-status")?;
    init_git_workspace(&workspace)?;
    std::fs::write(workspace.join("note.txt"), "hello\n")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.git.status {}".to_owned(),
        )
        .await
        .expect_err("host git must not execute without sandbox backend");
    assert!(err.to_string().contains("sandbox.backend_unavailable"));
    Ok(())
}

#[tokio::test]
async fn direct_native_git_diff_tool_prompt_rejects_invalid_pathspec() -> Result<()> {
    let workspace = unique_workspace("app-git-diff-invalid")?;
    init_git_workspace(&workspace)?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.git.diff {\"scope\":\"working_tree\",\"pathspecs\":[\"../escape.txt\"]}"
                .to_owned(),
        )
        .await
        .expect_err("invalid pathspec should fail");

    assert!(
        err.to_string().contains("sandbox.backend_unavailable")
            || err.to_string().contains("coder.git.pathspec_invalid")
    );
    Ok(())
}

#[tokio::test]
async fn tool_activity_events_include_task_tool_and_lifecycle_context() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;

    let requested = events
        .iter()
        .find(|event| event.event_kind == "ToolCallRequested")
        .expect("requested event");
    let started_event = events
        .iter()
        .find(|event| event.event_kind == "ToolCallStarted")
        .expect("started event");
    let completed = events
        .iter()
        .find(|event| event.event_kind == "ToolCallCompleted")
        .expect("completed event");

    assert!(requested.payload_json.contains(&reply.task_id));
    assert!(requested
        .payload_json
        .contains("\"tool_name\":\"native.echo\""));
    assert!(started_event.payload_json.contains(&reply.task_id));
    assert!(started_event
        .payload_json
        .contains("\"tool_name\":\"native.echo\""));
    assert!(completed.payload_json.contains(&reply.task_id));
    assert!(completed
        .payload_json
        .contains("\"tool_name\":\"native.echo\""));
    let requested: ToolCallRequestedPayload = serde_json::from_str(&requested.payload_json)?;
    let started_event: ToolCallStartedPayload = serde_json::from_str(&started_event.payload_json)?;
    let completed: ToolCallCompletedPayload = serde_json::from_str(&completed.payload_json)?;

    assert!(!requested.turn_id.is_empty());
    assert_eq!(started_event.turn_id, requested.turn_id);
    assert_eq!(completed.turn_id, requested.turn_id);
    assert_eq!(started_event.tool_call_id, requested.tool_call_id);
    assert_eq!(completed.tool_call_id, requested.tool_call_id);
    assert!(completed.output_projection_json.is_some());
    Ok(())
}

#[tokio::test]
async fn partial_file_read_output_remains_successful_but_visible() -> Result<()> {
    let workspace = unique_workspace("partial-file-read")?;
    let large = "x".repeat(70_000);
    std::fs::write(workspace.join("large.txt"), large)?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.read {\"path\":\"large.txt\"}".to_owned(),
        )
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let completed = events
        .iter()
        .find(|event| event.event_kind == "ToolCallCompleted")
        .expect("partial successful completion");
    let payload: serde_json::Value = serde_json::from_str(&completed.payload_json)?;
    let output: serde_json::Value = serde_json::from_str(payload["output_json"].as_str().unwrap())?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(payload["outcome"], "SUCCEEDED");
    assert_eq!(payload["tool_name"], "native.fs.read");
    assert_eq!(output["truncated"], true);
    assert!(output["content"].as_str().unwrap().len() <= 65_536);

    Ok(())
}

// Expose a ready capability for admission and duplicate checks, without
// installing an executor. Even an approved request cannot start a process.
async fn shell_admission_fixture() -> Result<zen_agent_app::RuntimeBuilder> {
    let backend = zen_agent_adapters::current_host_native_backend();
    let attestation = zen_agent_domain::SandboxAttestation::new(
        backend,
        "native-local-v1/test".to_owned(),
        zen_agent_adapters::native_local_supported_controls(backend),
        None,
        zen_agent_domain::BackendGeneration::new(1)?,
        Vec::new(),
    )?;
    zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_sandbox_runtime_health_for_test(zen_agent_domain::BackendHealth::Ready(attestation))
        .await
}

fn shell_ingress() -> Result<zen_agent_app::TrustedIngressContext> {
    zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
        "127.0.0.1:50051".parse()?,
        Some("127.0.0.1:50052".parse()?),
    )
}

async fn submit_shell_prompt(
    app: &zen_agent_app::ZenAgentApp,
    session_id: &str,
    prompt: &str,
) -> Result<zen_agent_app::SubmitPromptResult> {
    app.session()
        .submit_prompt_from_ingress(
            zen_agent_app::SubmitPromptInput {
                session_id: session_id.to_owned(),
                turn_id: None,
                prompt_text: prompt.to_owned(),
                skill_names: Vec::new(),
            },
            shell_ingress()?,
        )
        .await
}

fn tool_reduction(enable_summary: bool) -> ContextReductionPolicy {
    ContextReductionPolicy {
        new_reduction_stages_enabled: true,
        tool_llm_summarizer_enabled: enable_summary,
        tool_summarizer_threshold_tokens: 1,
        tool_summarizer_max_payload_tokens: 256,
        tool_summarizer_model: Some("cheap-test-model".to_owned()),
        tool_result_budget_bytes: 2048,
        ..Default::default()
    }
}

const VERBOSE_SHELL: &str = "please request approval to run verbose shell output";

#[tokio::test]
async fn unconfigured_model_shell_never_starts_or_requests_approval() -> Result<()> {
    for reduction in [ContextReductionPolicy::default(), tool_reduction(true)] {
        let service = zen_agent_app::RuntimeTestBuilder::sqlite()
            .with_context_reduction_policy(reduction)
            .build_app()
            .await?;
        let session = service.session().start_session().await?;
        let reply = service
            .session()
            .submit_prompt(session.session_id.clone(), VERBOSE_SHELL.to_owned())
            .await?;
        assert!(reply.approval_request_id.is_none());
        let events = service
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        assert!(!events.iter().any(|event| matches!(
            event.event_kind.as_str(),
            "ApprovalRequired" | "ToolCallStarted"
        )));
        assert!(!service
            .task()
            .list_task_tool_calls(reply.task_id)
            .await?
            .iter()
            .any(|call| call.lifecycle_state == "SUCCEEDED"));
    }
    Ok(())
}

#[tokio::test]
async fn health_only_shell_cannot_execute_after_approval_with_or_without_summary() -> Result<()> {
    for reduction in [ContextReductionPolicy::default(), tool_reduction(true)] {
        let service = shell_admission_fixture()
            .await?
            .with_context_reduction_policy(reduction)
            .build()
            .await?;
        let session = service.session().start_session().await?;
        let waiting = submit_shell_prompt(&service, &session.session_id, VERBOSE_SHELL).await?;
        assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
        let err = service
            .task()
            .respond_approval_from_ingress(
                waiting.approval_request_id.expect("approval id"),
                "approve".into(),
                "once".into(),
                Default::default(),
                shell_ingress()?,
            )
            .await
            .expect_err("the health-only runtime must not execute a shell");
        assert_eq!(err.to_string(), "execution.runtime_failed");
        let calls = service.task().list_task_tool_calls(waiting.task_id).await?;
        assert!(!calls.iter().any(|call| call.lifecycle_state == "SUCCEEDED"));
    }
    Ok(())
}

async fn verify_tool_projection(enable_summary: bool, under_pressure: bool) -> Result<()> {
    let model = LongToolLoopCanaryModel::new(1, 900);
    let mut reduction = tool_reduction(enable_summary);
    if under_pressure {
        reduction.compaction_trigger_percent = 1;
    }
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_app_with_chat_model(model.clone())
        .await?;
    let session = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(session.session_id, "run verbose echo".to_owned())
        .await?;
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    let calls = service.task().list_task_tool_calls(reply.task_id).await?;
    assert_eq!(calls.len(), 1);
    let raw = calls[0].output_json.as_deref().expect("original output");
    let persisted: serde_json::Value = serde_json::from_str(raw)?;
    let expected: serde_json::Value =
        serde_json::from_str(&LongToolLoopCanaryModel::raw_tool_output_for_repeat(900))?;
    assert!(persisted["echoed_text"] == expected["echoed_text"]);
    let projection = service
        .task()
        .get_tool_output_projection(calls[0].tool_call_id.clone())
        .await?
        .expect("compacted projection");
    let compacted = &projection.compacted_output_json;
    assert!(!compacted.is_empty() && compacted.len() < raw.len());
    assert_eq!(
        compacted.contains("LLM COMPACTION CHECKPOINT"),
        enable_summary
    );
    let requests = model.captured_requests();
    let summaries = requests
        .iter()
        .filter(|request| {
            request.tools.is_empty()
                && request
                    .messages
                    .iter()
                    .any(|m| m.content.contains("COMPACTION SUMMARIZER REQUEST"))
        })
        .count();
    assert_eq!(summaries, usize::from(enable_summary));
    let followup = requests.last().expect("final tool turn");
    let expected_content = if under_pressure {
        compacted.as_str()
    } else {
        raw
    };
    let mut results = followup
        .messages
        .iter()
        .filter(|message| message.role == ModelMessageRole::Tool);
    let delivered = results.next().expect("one echo result");
    assert!(results.next().is_none());
    assert_eq!(
        delivered.tool_call_id.as_deref(),
        Some("long-tool-loop-canary-1")
    );
    assert!(delivered.content == expected_content);
    Ok(())
}

#[tokio::test]
async fn tool_output_compaction_stores_original_and_compacted_projection_separately() -> Result<()>
{
    verify_tool_projection(false, false).await?;
    verify_tool_projection(false, true).await
}

#[tokio::test]
async fn optional_llm_tool_summarizer_runs_in_tool_loop_projection() -> Result<()> {
    verify_tool_projection(true, false).await?;
    verify_tool_projection(true, true).await
}

#[tokio::test]
async fn local_skill_executable_tool_runs_after_policy_approval() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_enabled_skill_catalog()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:skill.safe-execution.echo {\"input_json\":\"{}\"}".to_owned(),
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approval_id = waiting
        .approval_request_id
        .clone()
        .expect("approval id should exist");

    let err = service
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await
        .expect_err("host skill executable must not execute");
    assert!(err
        .to_string()
        .contains("approval.execution_admission_denied"));
    Ok(())
}

#[tokio::test]
async fn local_skill_executable_denied_approval_does_not_execute() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_enabled_skill_catalog()
        .await?;
    let started = service.session().start_session().await?;

    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:skill.safe-execution.echo {\"input_json\":\"{}\"}".to_owned(),
        )
        .await?;
    let approval_id = waiting
        .approval_request_id
        .clone()
        .expect("approval id should exist");
    let denied = service
        .task()
        .respond_approval(approval_id, "deny".to_owned(), "no".to_owned())
        .await?;

    assert_eq!(denied.task_lifecycle_state, "CANCELED");
    let tool_calls = service
        .task()
        .list_task_tool_calls(denied.task_id.clone())
        .await?;
    assert!(tool_calls.is_empty());
    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    assert!(!events
        .iter()
        .any(|event| event.payload_json.contains("local_executable_tool_output")));
    Ok(())
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

fn init_git_workspace(workspace: &std::path::Path) -> Result<()> {
    run_git(workspace, &["init", "-q"])?;
    run_git(workspace, &["config", "user.email", "test@example.com"])?;
    run_git(workspace, &["config", "user.name", "Test User"])?;
    Ok(())
}

fn run_git(workspace: &std::path::Path, args: &[&str]) -> Result<()> {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(workspace)
        .status()?;
    if !status.success() {
        anyhow::bail!("git command failed: {:?}", args);
    }
    Ok(())
}

#[derive(Clone)]
struct LongToolLoopCanaryModel {
    max_tool_calls: usize,
    warmup_turns: usize,
    output_repeat: usize,
    max_context_units: Option<u32>,
    call_count: Arc<Mutex<usize>>,
    captured_requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
}

#[derive(Clone, Default)]
struct UnfinishedFinalModel {
    calls: Arc<Mutex<usize>>,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
}

#[derive(Clone)]
struct DuplicateShellModel {
    database_url: String,
    calls: Arc<Mutex<usize>>,
    repeat_reason: bool,
}

#[async_trait]
impl ChatModelPort for DuplicateShellModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let next_call = {
            let mut calls = self.calls.lock().expect("calls lock");
            *calls += 1;
            *calls
        };
        if next_call == 1 {
            let store =
                zen_agent_adapters::SqliteRuntimeStateStore::connect(&self.database_url).await?;
            let task = store.list_tasks().await?.pop().expect("executing task");
            let now = time::OffsetDateTime::now_utc();
            let stdout = (1..=30)
                .map(|line| {
                    if line == 15 {
                        "answer: 27".to_owned()
                    } else {
                        format!("guess {line}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            store
                .create_tool_call(ToolCallRecord {
                    tool_call_id: ToolCallId(uuid::Uuid::new_v4()),
                    task_id: task.task_id,
                    session_id: task.session_id,
                    tool_name: "native.shell.run".to_owned(),
                    input_json: r#"{"command":"seq 1 100 | python3 guess_number.py"}"#.to_owned(),
                    lifecycle_state: ToolCallLifecycleState::Succeeded,
                    output_json: Some(
                        serde_json::json!({
                            "exit_code": 0,
                            "timed_out": false,
                            "stdout_truncated": false,
                            "stderr_truncated": false,
                            "stdout": stdout,
                        })
                        .to_string(),
                    ),
                    created_at: now,
                    updated_at: now,
                })
                .await?;
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "repeat-shell-call".to_owned(),
                        tool_name: "native.shell.run".to_owned(),
                        arguments_json: if self.repeat_reason {
                            r#"{"command":"seq 1 100 | python3 guess_number.py","repeat_reason":"Verify random output on a fresh run"}"#.to_owned()
                        } else {
                            r#"{"command":"seq 1 100 | python3 guess_number.py"}"#.to_owned()
                        },
                    }],
                },
            });
        }
        assert!(request.messages.iter().any(|message| message
            .content
            .contains("shell.duplicate_successful_command")));
        assert!(request
            .messages
            .iter()
            .any(|message| message.content.contains("answer: 27")));
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("上次成功运行的答案是 27。"),
            },
        })
    }

    fn capability_metadata(&self) -> zen_agent_ports::ChatModelCapabilityMetadata {
        zen_agent_ports::ChatModelCapabilityMetadata {
            provider: "test".to_owned(),
            model: "duplicate-shell".to_owned(),
            max_context_units: Some(32_000),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test_model_non_streaming".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
        }
    }
}

#[tokio::test]
async fn repeated_successful_shell_call_is_skipped_before_approval() -> Result<()> {
    let path = std::env::temp_dir().join(format!(
        "zen-agent-duplicate-shell-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy());
    let model = DuplicateShellModel {
        database_url: database_url.clone(),
        calls: Arc::new(Mutex::new(0)),
        repeat_reason: false,
    };
    let workspace = tempfile::tempdir()?;
    let service = shell_admission_fixture()
        .await?
        .with_workspace_root(workspace.path().to_owned())
        .with_database_url(database_url)
        .build_with_chat_model(model.clone())
        .await?;
    let session = service.session().start_session().await?;
    let reply =
        submit_shell_prompt(&service, &session.session_id, "运行调试guess_number.py").await?;
    let tool_calls = service.task().list_task_tool_calls(reply.task_id).await?;
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(reply.assistant_text, "上次成功运行的答案是 27。");
    assert_eq!(*model.calls.lock().expect("calls lock"), 2);
    assert_eq!(tool_calls.len(), 2);
    let skipped = tool_calls
        .iter()
        .find(|call| call.lifecycle_state == "DENIED")
        .expect("duplicate shell call was skipped");
    assert!(skipped
        .output_json
        .as_deref()
        .unwrap_or_default()
        .contains("shell.duplicate_successful_command"));
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ApprovalRequired"));
    Ok(())
}

#[tokio::test]
async fn explicit_shell_rerun_reason_still_requires_fresh_approval() -> Result<()> {
    let path = std::env::temp_dir().join(format!(
        "zen-agent-explicit-shell-rerun-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", path.to_string_lossy());
    let model = DuplicateShellModel {
        database_url: database_url.clone(),
        calls: Arc::new(Mutex::new(0)),
        repeat_reason: true,
    };
    let workspace = tempfile::tempdir()?;
    let service = shell_admission_fixture()
        .await?
        .with_workspace_root(workspace.path().to_owned())
        .with_database_url(database_url)
        .build_with_chat_model(model.clone())
        .await?;
    let session = service.session().start_session().await?;

    let reply = submit_shell_prompt(&service, &session.session_id, "请重新运行调试").await?;
    let events = service
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;

    assert_eq!(reply.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(reply.approval_request_id.is_some());
    assert_eq!(*model.calls.lock().expect("calls lock"), 1);
    assert!(events
        .iter()
        .any(|event| event.event_kind == "ApprovalRequired"));
    Ok(())
}

#[async_trait]
impl ChatModelPort for UnfinishedFinalModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.requests.lock().expect("requests lock").push(request);
        let mut calls = self.calls.lock().expect("calls lock");
        *calls += 1;
        let text = if *calls == 1 {
            "The command completed. Let me write a clear explanation."
        } else {
            "命令已执行；请查看上方工具输出。"
        };
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(text),
            },
        })
    }

    fn capability_metadata(&self) -> zen_agent_ports::ChatModelCapabilityMetadata {
        zen_agent_ports::ChatModelCapabilityMetadata {
            provider: "test".to_owned(),
            model: "unfinished-final".to_owned(),
            max_context_units: Some(32_000),
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test_model_non_streaming".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
        }
    }
}

#[tokio::test]
async fn unfinished_self_directed_final_is_repaired_before_task_completion() -> Result<()> {
    let model = UnfinishedFinalModel::default();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(model.clone())
        .await?;
    let session = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(session.session_id, "请报告命令运行结果".to_owned())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(reply.assistant_text, "命令已执行；请查看上方工具输出。");
    assert_eq!(*model.calls.lock().expect("calls lock"), 2);
    let requests = model.requests.lock().expect("requests lock");
    assert!(requests[1].tools.is_empty());
    assert!(requests[1].messages.iter().any(|message| message
        .content
        .contains("Let me write a clear explanation.")));
    Ok(())
}

#[tokio::test]
async fn unfinished_final_gets_a_repair_call_even_with_one_tool_turn() -> Result<()> {
    let model = UnfinishedFinalModel::default();
    let database_url = format!(
        "sqlite://{}",
        std::env::temp_dir()
            .join(format!(
                "zen-agent-one-turn-{}.sqlite3",
                uuid::Uuid::new_v4()
            ))
            .to_string_lossy()
    );
    let service = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(database_url)
        .with_workspace_root(unique_workspace("one-turn-final-repair")?)
        .with_max_model_tool_turns(1)
        .build_with_chat_model(model.clone())
        .await?;
    let session = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(session.session_id, "请报告命令运行结果".to_owned())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(reply.assistant_text, "命令已执行；请查看上方工具输出。");
    assert_eq!(*model.calls.lock().expect("calls lock"), 2);
    Ok(())
}

impl LongToolLoopCanaryModel {
    fn new(max_tool_calls: usize, output_repeat: usize) -> Self {
        Self {
            max_tool_calls,
            warmup_turns: 0,
            output_repeat,
            max_context_units: Some(32_000),
            call_count: Arc::new(Mutex::new(0)),
            captured_requests: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn captured_requests(&self) -> Vec<ChatCompletionRequest> {
        self.captured_requests
            .lock()
            .expect("captured request lock")
            .clone()
    }

    fn raw_tool_output_for_repeat(output_repeat: usize) -> String {
        let payload = format!(
            "repeated_tool_noise diagnostic diagnostic diagnostic {}",
            "noise ".repeat(output_repeat)
        );
        serde_json::json!({ "echoed_text": payload }).to_string()
    }
}

#[async_trait]
impl ChatModelPort for LongToolLoopCanaryModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.captured_requests
            .lock()
            .expect("captured request lock")
            .push(request.clone());
        if request.tools.is_empty()
            && request
                .messages
                .iter()
                .any(|message| message.content.contains("COMPACTION SUMMARIZER REQUEST"))
        {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "LLM COMPACTION CHECKPOINT\n- bounded diagnostic summary",
                    ),
                },
            });
        }
        let next_call = {
            let mut call_count = self.call_count.lock().expect("call count lock");
            *call_count += 1;
            *call_count
        };

        if next_call > self.warmup_turns && next_call <= self.warmup_turns + self.max_tool_calls {
            let payload = serde_json::from_str::<serde_json::Value>(
                &Self::raw_tool_output_for_repeat(self.output_repeat),
            )?["echoed_text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: format!("long-tool-loop-canary-{next_call}"),
                        tool_name: "native.echo".to_owned(),
                        arguments_json: serde_json::json!({ "text": payload }).to_string(),
                    }],
                },
            });
        }

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("long tool loop canary complete"),
            },
        })
    }

    fn capability_metadata(&self) -> zen_agent_ports::ChatModelCapabilityMetadata {
        zen_agent_ports::ChatModelCapabilityMetadata {
            provider: "test".to_owned(),
            model: "long-tool-loop-canary".to_owned(),
            max_context_units: self.max_context_units,
            streaming_state: "unsupported".to_owned(),
            streaming_unsupported_reason: Some("test_model_non_streaming".to_owned()),
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
        }
    }
}

#[tokio::test]
async fn planned_tool_round_trip_replans_after_provider_visible_tool_result() -> Result<()> {
    let chat_model = LongToolLoopCanaryModel::new(1, 8);
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(chat_model.clone())
        .await?;
    let started = service.session().start_session().await?;
    service
        .upsert_workspace_reduction_policy_override_for_test(
            started.workspace_id.clone(),
            ContextReductionPolicyOverride {
                planning: Some(ContextPlanningRolloutOverride {
                    planner_enabled: Some(true),
                    shadow_enabled: Some(false),
                    pipeline_enabled: Some(true),
                }),
                ..Default::default()
            },
        )
        .await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "planned tool round trip".to_owned(),
        )
        .await?;
    let requests = chat_model.captured_requests();
    assert_eq!(requests.len(), 2);
    assert!(!requests[0]
        .messages
        .iter()
        .any(|message| message.role == ModelMessageRole::Tool));
    assert!(requests[1]
        .messages
        .iter()
        .any(|message| message.role == ModelMessageRole::Tool));

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 0)
        .await?;
    let started_attempts = events
        .iter()
        .filter(|event| event.event_kind == "ModelCallStarted")
        .map(|event| serde_json::from_str::<ModelCallStartedPayload>(&event.payload_json))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(started_attempts.len(), 2);
    assert_ne!(
        started_attempts[0].attempt_id,
        started_attempts[1].attempt_id
    );
    assert!(started_attempts
        .iter()
        .all(|payload| payload.global_planner_shadow_state.starts_with("planned_")));
    Ok(())
}

#[tokio::test]
async fn rollback_tool_loop_matches_legacy_requests_and_keeps_guard() -> Result<()> {
    let workspace_root = unique_workspace("m4-tool-loop-rollback")?;
    let legacy_model = LongToolLoopCanaryModel::new(1, 8);
    let legacy = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace_root.clone())
        .with_context_reduction_policy(ContextReductionPolicy {
            global_context_planner_enabled: false,
            global_context_planner_shadow_enabled: false,
            composable_reduction_pipeline_enabled: false,
            ..ContextReductionPolicy::default()
        })
        .build_app_with_chat_model(legacy_model.clone())
        .await?;
    let legacy_session = legacy.session().start_session().await?;
    legacy
        .session()
        .submit_prompt(
            legacy_session.session_id.clone(),
            "rollback tool loop".to_owned(),
        )
        .await?;
    let legacy_events_before_rollback = legacy
        .session()
        .list_runtime_events_after(legacy_session.session_id.clone(), 0)
        .await?;

    let rollback_model = LongToolLoopCanaryModel::new(1, 8);
    let rollback = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace_root)
        .build_app_with_chat_model(rollback_model.clone())
        .await?;
    let rollback_session = rollback.session().start_session().await?;
    rollback
        .upsert_workspace_reduction_policy_override_for_test(
            rollback_session.workspace_id.clone(),
            ContextReductionPolicyOverride {
                planning: Some(ContextPlanningRolloutOverride {
                    planner_enabled: Some(false),
                    shadow_enabled: Some(false),
                    pipeline_enabled: Some(false),
                }),
                ..Default::default()
            },
        )
        .await?;
    rollback
        .session()
        .submit_prompt(rollback_session.session_id, "rollback tool loop".to_owned())
        .await?;
    assert_eq!(
        rollback_model.captured_requests(),
        legacy_model.captured_requests()
    );
    assert_eq!(
        legacy
            .session()
            .list_runtime_events_after(legacy_session.session_id, 0)
            .await?,
        legacy_events_before_rollback
    );

    let mut oversized_model = LongToolLoopCanaryModel::new(1, 5_000);
    oversized_model.max_context_units = Some(8_000);
    let oversized_calls = oversized_model.call_count.clone();
    let oversized = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app_with_chat_model(oversized_model)
        .await?;
    let oversized_session = oversized.session().start_session().await?;
    oversized
        .upsert_workspace_reduction_policy_override_for_test(
            oversized_session.workspace_id.clone(),
            ContextReductionPolicyOverride {
                planning: Some(ContextPlanningRolloutOverride {
                    planner_enabled: Some(false),
                    shadow_enabled: Some(false),
                    pipeline_enabled: Some(false),
                }),
                ..Default::default()
            },
        )
        .await?;
    assert!(oversized
        .session()
        .submit_prompt(
            oversized_session.session_id,
            "oversized rollback".to_owned()
        )
        .await
        .is_err());
    assert_eq!(*oversized_calls.lock().expect("call count lock"), 1);
    Ok(())
}

#[derive(Clone, Default)]
struct NoToolSupportChatModel;

#[async_trait]
impl ChatModelPort for NoToolSupportChatModel {
    async fn complete(&self, _request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        panic!("model should not be called when visible tools require tool-call support")
    }

    fn provider_label(&self) -> String {
        "test".to_owned()
    }

    fn model_label(&self) -> String {
        "no-tools".to_owned()
    }

    fn supports_tools(&self) -> bool {
        false
    }
}

#[tokio::test]
async fn model_without_tool_support_preserves_provider_capability_error() -> Result<()> {
    let workspace = unique_workspace("no-tool-support")?;
    let mut db_path = std::env::temp_dir();
    db_path.push(format!(
        "zen-agent-no-tools-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let database_url = format!("sqlite://{}", db_path.to_string_lossy().replace('\\', "/"));
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .with_workspace_root(workspace)
        .build_with_chat_model(NoToolSupportChatModel)
        .await?
        .app;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(started.session_id.clone(), "hello".to_owned())
        .await
        .expect_err("unsupported tool-call model should fail before provider call");

    assert!(err.to_string().contains("tool calls unsupported"));
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;
    let provider_error = events
        .iter()
        .find(|event| event.event_kind == "ProviderErrorClassified")
        .expect("provider unsupported capability event");
    assert!(provider_error
        .payload_json
        .contains("\"category\":\"unsupported_capability\""));
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session");
    let task_id = session.latest_task_id.expect("failed task id");
    let task = service
        .task()
        .get_task(task_id.clone())
        .await?
        .expect("failed task");
    assert_eq!(task.lifecycle_state, "FAILED");
    let task_events = service.task().list_task_events(task_id.clone()).await?;
    assert!(
        task_events.iter().any(|event| {
            event.event_kind == "TaskTransitioned"
                && event.payload_json.contains("FAILED")
                && event.payload_json.contains("tool calls unsupported")
        }),
        "unsupported tool capability must persist failed task transition"
    );
    Ok(())
}

#[tokio::test]
async fn mcp_stdio_without_process_bridge_cannot_use_the_generic_executor() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-runtime")?)
        .build_fake_mcp_runtime()
        .await?;
    let started = service.session().start_session().await?;

    let error = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:mcp.docs.search_docs {\"query\":\"hello\"}".to_owned(),
        )
        .await
        .expect_err("stdio requires the sandbox process bridge");
    assert!(
        error.to_string().contains("sandbox.backend_unavailable"),
        "{error:#}"
    );
    Ok(())
}

#[tokio::test]
async fn mcp_tool_execution_uses_policy_sandbox_budget_and_executor() -> Result<()> {
    // HTTP still uses the generic MCP executor. Stdio uses a sandbox process session.
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-executor")?)
        .build_fake_http_mcp_runtime()
        .await?;
    let started = service.session().start_session().await?;
    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:mcp.docs_http.search_docs {\"query\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 0)
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "mcp.docs_http.search_docs");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap_or_default()
        .contains("\"contract_kind\":\"mcp_tool_output\""));
    let session = service
        .session()
        .inspect_session(started.session_id.clone(), 0, 50)
        .await?;
    let mcp = session
        .tool_diagnostics
        .and_then(|diagnostics| diagnostics.mcp_runtime)
        .expect("mcp runtime diagnostics");
    let invoke = mcp.latest_tool_invoke.expect("latest mcp invoke");
    assert_eq!(invoke.server_id, "docs_http");
    assert_eq!(invoke.normalized_tool_name, "mcp.docs_http.search_docs");
    assert_eq!(invoke.raw_tool_name, "search_docs");
    assert_eq!(invoke.reason_code, "mcp.tool.invoke_succeeded");
    assert!(invoke.returned_bytes > 0);
    assert!(invoke.original_bytes >= invoke.returned_bytes);
    assert_eq!(
        invoke.truncation_reason_code.as_deref(),
        if invoke.truncated {
            Some("mcp.output.truncated")
        } else {
            None
        }
    );
    let kinds = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect::<Vec<_>>();
    assert!(kinds.contains(&"PolicyDecisionRecorded"));
    assert!(kinds.contains(&"SandboxProfileSelected"));
    assert!(kinds.contains(&"ToolCallCompleted"));
    assert!(kinds.contains(&"BudgetCharged"));
    Ok(())
}

#[tokio::test]
async fn mcp_transport_tool_call_records_http_transport_evidence() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(unique_workspace("mcp-http-runtime")?)
        .build_fake_http_mcp_runtime()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:mcp.docs_http.search_docs {\"query\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    let output: serde_json::Value =
        serde_json::from_str(tool_calls[0].output_json.as_deref().unwrap_or_default())?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "mcp.docs_http.search_docs");
    assert_eq!(tool_calls[0].lifecycle_state, "SUCCEEDED");
    assert_eq!(output["contract_kind"], "mcp_tool_output");
    assert_eq!(output["backend"], "mcp");
    assert_eq!(output["transport"], "http");

    let session = service
        .session()
        .inspect_session(started.session_id.clone(), 0, 50)
        .await?;
    let invoke = session
        .tool_diagnostics
        .and_then(|diagnostics| diagnostics.mcp_runtime)
        .and_then(|mcp| mcp.latest_tool_invoke)
        .expect("latest mcp invoke");
    assert_eq!(invoke.normalized_tool_name, "mcp.docs_http.search_docs");
    assert_eq!(invoke.raw_tool_name, "search_docs");
    Ok(())
}

fn make_repeated_tool_failure_for_test(
    workspace_id: &str,
    rule_sub_key: &str,
    attempts: u32,
) -> zen_agent_app::MemoryDepositionProposalInput {
    zen_agent_app::MemoryDepositionProposalInput {
        workspace_id: workspace_id.to_owned(),
        scope: MemoryScope::Workspace,
        signal: MemoryImportanceSignal::RepeatedToolFailure,
        rule_sub_key: Some(rule_sub_key.to_owned()),
        title: "Repeated tool failure".to_owned(),
        content: format!("{rule_sub_key} failed {attempts} times; prefer a stable alternative."),
        confidence_label: "high".to_owned(),
        source_event_ids: Vec::new(),
        source_sequence_start: None,
        source_sequence_end: None,
    }
}
