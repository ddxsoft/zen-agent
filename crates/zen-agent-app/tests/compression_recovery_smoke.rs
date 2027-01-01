use anyhow::{Context, Result};
use async_trait::async_trait;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{BuiltinToolOutputCompactor, SqliteRuntimeStateStore, StubChatModel};
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, CompactionCheckpointRecord, CompressionLayer, FrontierRuntimeMode,
    LlmCompactionAttemptState, LlmCompactionBreakerPolicy, LlmCompactionBreakerReason,
    LlmCompactionBreakerRecord, LlmCompactionBreakerState, LlmCompactionMode, LlmCompactionPolicy,
    MemoryDepositionCandidate, MemoryDepositionKind, MemoryDepositionPolicy,
    MemoryDepositionSource, MemoryDepositionState, MemoryId, MemoryScope, ModelMessage,
    NormalizedProviderError, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
    SessionContextProjectionRecord, SessionId, SessionLifecycleState, SessionRecord,
    ToolCallCompletedPayload, ToolOutputContextProjectionRecord, UserPromptSubmittedPayload,
};
use zen_agent_ports::{
    ChatModelPort, ContextProjectionStorePort, SessionStorePort, ToolOutputCompactionRequest,
    ToolOutputCompactorPort,
};

#[derive(Debug, Clone, Copy)]
struct LargeContextStubChatModel;

#[async_trait]
impl ChatModelPort for LargeContextStubChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        StubChatModel.complete(request).await
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(1_000_000)
    }
}

fn system_prompt(messages: &[ModelMessage]) -> String {
    zen_agent_app::combined_system_message_content(messages)
}

#[tokio::test]
async fn app_service_can_be_built_with_enabled_llm_compaction_policy_for_tests() -> Result<()> {
    let mut policy = LlmCompactionPolicy::default();
    policy.enabled = true;
    policy.mode = LlmCompactionMode::LlmAssisted;

    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?
        .with_llm_compaction_policy_for_test(policy);
    let session = app.session().start_session().await?;

    let diagnostics = app
        .session()
        .inspect_session(session.session_id.clone(), 0, 20)
        .await?;

    assert_eq!(diagnostics.llm_compaction_policy_enabled, Some(true));
    assert_eq!(
        diagnostics.llm_compaction_configured_mode.as_deref(),
        Some("llm_assisted")
    );
    Ok(())
}

#[tokio::test]
async fn tool_output_compactor_invalid_json_uses_bounded_sanitized_fallback() -> Result<()> {
    let compactor = BuiltinToolOutputCompactor;
    let result = compactor
        .compact_tool_output(ToolOutputCompactionRequest {
            workspace_id: "workspace-1".to_owned(),
            session_id: Uuid::new_v4().to_string(),
            task_id: Uuid::new_v4().to_string(),
            tool_call_id: Uuid::new_v4().to_string(),
            tool_name: "native.shell.run".to_owned(),
            original_output_json: "api_key=raw-m2-secret token=raw-m2-token ".repeat(20),
            reduction_policy: zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 64,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        })
        .await?;

    assert_eq!(
        result.evidence.reduction_tier,
        Some(zen_agent_domain::ToolOutputReductionTier::HardTruncate)
    );
    assert_eq!(
        result.evidence.degraded_reason.as_deref(),
        Some("tool_result_compaction_failed")
    );
    assert!(!result.compacted_output_json.contains("raw-m2-secret"));
    assert!(!result.compacted_output_json.contains("raw-m2-token"));
    assert!(!result.compacted_output_json.contains("api_key="));
    assert!(!result.compacted_output_json.contains("token="));
    assert!(result.compacted_output_json.len() < 256);
    Ok(())
}

#[tokio::test]
async fn optional_llm_tool_summarizer_is_guarded_redacted_and_falls_back() -> Result<()> {
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.tool_llm_summarizer_enabled = true;
    reduction.tool_summarizer_threshold_tokens = 1;
    reduction.tool_summarizer_max_payload_tokens = 64;
    reduction.tool_summarizer_model = Some("cheap-test-model".to_owned());

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    let output = zen_agent_app::summarize_tool_output_with_optional_llm_for_test(
        &service,
        SessionId(Uuid::parse_str(&started.session_id)?),
        "native.shell",
        r#"{"stdout":"SECRET_TOKEN=abc123 very long tool output"}"#,
        "unsafe-output SECRET_TOKEN=abc123",
    )
    .await?;

    assert_eq!(output.mode, "fallback");
    assert_eq!(
        output.validation_failure.as_deref(),
        Some("unsafe_secret_like_output")
    );
    assert!(output.summary_text.contains("deterministic"));
    assert!(!output.public_diagnostics.contains("SECRET_TOKEN"));
    assert!(output
        .public_diagnostics
        .contains("redaction_status=redacted"));

    let guard = service
        .get_context_guard_state_for_test(SessionId(Uuid::parse_str(&started.session_id)?))
        .await?
        .expect("guard updated");
    assert_eq!(guard.consecutive_compaction_failures, 1);
    assert_eq!(
        guard.last_failure_reason.as_deref(),
        Some("unsafe_secret_like_output")
    );
    Ok(())
}

#[tokio::test]
async fn optional_llm_transcript_autocompact_uses_guarded_attempt_records() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "m3-transcript-guarded-attempt",
    ))
    .await?;
    let session_id = SessionId(Uuid::new_v4());
    create_session_for_compaction_test(&store, session_id.clone()).await?;
    let summarizer = zen_agent_app::StubLlmCompactionSummarizer::new(
        "LLM COMPACTION CHECKPOINT\n- guarded bounded summary",
    );
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.deterministic_autocompact_enabled = false;
    reduction.transcript_llm_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;
    reduction.transcript_summarizer_threshold_tokens = 1;
    reduction.transcript_summarizer_max_payload_tokens = 128;
    reduction.transcript_summarizer_model = Some("cheap-test-model".to_owned());
    let raw_payload = "guarded raw transcript payload ".repeat(180);
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user(raw_payload.clone()),
        ModelMessage::assistant(format!("assistant prior answer {raw_payload}")),
        ModelMessage::user("current prompt must remain"),
    ];
    let events = vec![
        (
            "UserPromptSubmitted",
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: raw_payload.clone(),
            })?,
        ),
        (
            "AssistantTurnCompleted",
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text: format!("assistant prior answer {raw_payload}"),
            })?,
        ),
    ];

    let outcome = zen_agent_app::reduce_messages_with_transcript_llm_pipeline_for_test(
        messages,
        session_id.clone(),
        reduction,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        95,
        100,
        events,
        &store,
        &summarizer,
        LlmCompactionBreakerPolicy::default(),
        Some("stub".to_owned()),
        Some("cheap-test-model".to_owned()),
    )
    .await?;

    assert_eq!(
        outcome.stage.as_deref(),
        Some(zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT)
    );
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::InPlaceMutate
    );
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("LLM COMPACTION CHECKPOINT")));
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("current prompt must remain")));
    assert!(!outcome.messages.iter().any(|message| {
        message.content.contains("COMPACTION SUMMARIZER REQUEST")
            || message.content.contains("guarded raw transcript payload")
    }));

    let latest = store
        .get_latest_llm_compaction_attempt(&session_id)
        .await?
        .expect("latest attempt");
    assert_eq!(latest.result_state, LlmCompactionAttemptState::Succeeded);
    assert_eq!(latest.layer, CompressionLayer::PromptReplay);
    Ok(())
}

#[tokio::test]
async fn optional_llm_transcript_autocompact_respects_threshold_tokens() -> Result<()> {
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.transcript_llm_autocompact_enabled = true;
    reduction.transcript_summarizer_threshold_tokens = 0;
    reduction.transcript_summarizer_max_payload_tokens = 128;
    reduction.transcript_summarizer_model = Some("cheap-test-model".to_owned());

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        service
            .session()
            .submit_prompt(
                started.session_id.clone(),
                format!("threshold-disabled turn {turn}"),
            )
            .await?;
    }

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;
    let system = system_prompt(&captured);
    assert!(!system.contains("LLM COMPACTION CHECKPOINT"));

    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 20)
        .await?;
    assert_eq!(diagnostics.latest_llm_compaction_attempt_state, None);
    Ok(())
}

#[tokio::test]
async fn optional_llm_transcript_failure_updates_context_guard_state() -> Result<()> {
    #[derive(Debug, Clone)]
    struct ToolRequestingSummarizer;

    #[async_trait]
    impl zen_agent_app::LlmCompactionSummarizer for ToolRequestingSummarizer {
        async fn summarize(
            &self,
            request: zen_agent_app::CompactionSummarizerRequest,
        ) -> Result<zen_agent_app::CompactionSummarizerResult> {
            Ok(zen_agent_app::CompactionSummarizerResult {
                mode: LlmCompactionMode::LlmAssisted,
                attempt_state: LlmCompactionAttemptState::Succeeded,
                summary_text: "LLM COMPACTION CHECKPOINT\n- invalid tool request".to_owned(),
                retained_fact_count: 1,
                dropped_noise_count: 1,
                input_units: request.max_input_units,
                output_units: 1,
                provider_label: request.provider_label.clone(),
                model_label: request.model_label.clone(),
                fallback_reason: None,
                validation_failure: None,
                requested_tool_call: true,
            })
        }
    }

    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("m3-transcript-guard-failure"))
            .await?;
    let session_id = SessionId(Uuid::new_v4());
    create_session_for_compaction_test(&store, session_id.clone()).await?;
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.deterministic_autocompact_enabled = false;
    reduction.transcript_llm_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;
    reduction.max_consecutive_compaction_failures = 1;
    reduction.transcript_summarizer_threshold_tokens = 1;
    reduction.transcript_summarizer_max_payload_tokens = 128;
    reduction.transcript_summarizer_model = Some("invalid-model".to_owned());
    let raw_payload = "blocked transcript context ".repeat(180);
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user(raw_payload.clone()),
        ModelMessage::assistant(format!("assistant prior answer {raw_payload}")),
        ModelMessage::user("current prompt must remain"),
    ];
    let events = vec![
        (
            "UserPromptSubmitted",
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: raw_payload.clone(),
            })?,
        ),
        (
            "AssistantTurnCompleted",
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text: format!("assistant prior answer {raw_payload}"),
            })?,
        ),
    ];

    let outcome = zen_agent_app::reduce_messages_with_transcript_llm_pipeline_for_test(
        messages,
        session_id,
        reduction,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        95,
        100,
        events,
        &store,
        &ToolRequestingSummarizer,
        LlmCompactionBreakerPolicy::default(),
        Some("stub".to_owned()),
        Some("invalid-model".to_owned()),
    )
    .await?;

    assert_eq!(
        outcome.stage.as_deref(),
        Some(zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT)
    );
    assert_eq!(
        outcome.apply_metadata.degraded_reason.as_deref(),
        Some("tool_call_requested")
    );
    let guard = outcome
        .guard_state_update
        .expect("guard state updated by transcript fallback");
    assert!(guard.consecutive_compaction_failures >= 1);
    assert!(guard.compaction_disabled);
    assert!(matches!(
        guard.last_failure_reason.as_deref(),
        Some("tool_call_requested")
    ));
    Ok(())
}

#[tokio::test]
async fn transcript_llm_autocompact_breaker_open_degrades_without_provider_call() -> Result<()> {
    #[derive(Debug)]
    struct CountingSummarizer<'a>(&'a AtomicUsize);

    #[async_trait]
    impl zen_agent_app::LlmCompactionSummarizer for CountingSummarizer<'_> {
        async fn summarize(
            &self,
            request: zen_agent_app::CompactionSummarizerRequest,
        ) -> Result<zen_agent_app::CompactionSummarizerResult> {
            self.0.fetch_add(1, Ordering::SeqCst);
            zen_agent_app::stub_llm_compaction_summary_for_test(
                &request,
                "LLM COMPACTION CHECKPOINT\n- should not be called",
            )
        }
    }

    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("m3-transcript-breaker-open"))
            .await?;
    let session_id = SessionId(Uuid::new_v4());
    create_session_for_compaction_test(&store, session_id.clone()).await?;
    let now = OffsetDateTime::now_utc();
    store
        .upsert_llm_compaction_breaker(LlmCompactionBreakerRecord {
            session_id: session_id.clone(),
            state: LlmCompactionBreakerState::Open,
            reason: Some(LlmCompactionBreakerReason::ProviderUnavailable),
            consecutive_failures: 3,
            opened_at: Some(now),
            half_open_probe_started_at: None,
            latest_attempt_id: None,
            updated_at: now,
        })
        .await?;

    let repeated_context = "breaker open transcript payload ".repeat(180);
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user(repeated_context.clone()),
        ModelMessage::assistant(format!("assistant prior answer {repeated_context}")),
        ModelMessage::user("current prompt must remain"),
    ];
    let events = vec![
        transcript_event(
            session_id.clone(),
            1,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: repeated_context.clone(),
            })?,
        )?,
        transcript_event(
            session_id.clone(),
            2,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text: format!("assistant prior answer {repeated_context}"),
            })?,
        )?,
    ];
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.transcript_llm_autocompact_enabled = true;
    policy.transcript_summarizer_threshold_tokens = 1;
    policy.transcript_summarizer_max_payload_tokens = 128;
    policy.transcript_summarizer_model = Some("cheap-test-model".to_owned());
    let calls = AtomicUsize::new(0);

    let outcome = zen_agent_app::run_transcript_llm_autocompact_stage_for_test(
        messages,
        session_id.clone(),
        events,
        &store,
        &CountingSummarizer(&calls),
        policy,
        LlmCompactionBreakerPolicy::default(),
        Some("stub".to_owned()),
        Some("cheap-test-model".to_owned()),
    )
    .await?;

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        outcome.stage.as_deref(),
        Some(zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT)
    );
    assert_eq!(
        outcome.apply_metadata.degraded_reason.as_deref(),
        Some("breaker_open")
    );
    assert!(store
        .get_latest_llm_compaction_attempt(&session_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn deterministic_tool_projection_preserves_raw_tool_truth() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.tool_result_budget_bytes = 32;

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(policy)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:native.echo {"text":"long reduction payload long reduction payload long reduction payload"}"#.to_owned(),
        )
        .await?;

    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;
    let tool_event = events
        .iter()
        .find(|event| event.event_kind == "ToolCallCompleted")
        .expect("tool completion event");

    assert!(tool_event.payload_json.contains("long reduction payload"));
    assert!(!tool_event
        .payload_json
        .contains("tool_result_hard_truncated"));

    let projections = service
        .list_tool_output_projections_for_test(started.session_id)
        .await?;
    assert!(projections.iter().any(|projection| {
        projection.evidence.reduction_tier
            == Some(zen_agent_domain::ToolOutputReductionTier::HardTruncate)
    }));
    Ok(())
}

#[tokio::test]
async fn runtime_exposes_persisted_context_guard_state_for_tests() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&started.session_id)?);
    let now = time::OffsetDateTime::from_unix_timestamp(1_700_000_000)?;
    let state = zen_agent_domain::ContextGuardState {
        session_id: session_id.clone(),
        compaction_disabled: true,
        consecutive_compaction_failures: 3,
        last_utilization_pct: Some(95),
        last_failure_reason: Some("consecutive_failures".to_owned()),
        updated_at: now,
    };

    service
        .upsert_context_guard_state_for_test(state.clone())
        .await?;
    let loaded = service
        .get_context_guard_state_for_test(session_id)
        .await?
        .expect("guard state");

    assert_eq!(loaded, state);
    Ok(())
}

#[tokio::test]
async fn hard_limit_with_disabled_compaction_returns_context_exhausted() -> Result<()> {
    let mut reduction_policy = zen_agent_domain::ContextReductionPolicy::default();
    reduction_policy.new_reduction_stages_enabled = true;
    reduction_policy.compaction_trigger_percent = 70;
    reduction_policy.hard_limit_percent = 90;
    reduction_policy.max_consecutive_compaction_failures = 3;
    let budget_policy = zen_agent_domain::ContextBudgetPolicy {
        max_context_units: Some(16),
        ..zen_agent_domain::ContextBudgetPolicy::legacy_default()
    };

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_budget_policy(budget_policy)
        .with_context_reduction_policy(reduction_policy)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&started.session_id)?);
    let now = time::OffsetDateTime::from_unix_timestamp(1_700_000_000)?;

    service
        .upsert_context_guard_state_for_test(zen_agent_domain::ContextGuardState {
            session_id: session_id.clone(),
            compaction_disabled: true,
            consecutive_compaction_failures: 3,
            last_utilization_pct: Some(95),
            last_failure_reason: Some("consecutive_failures".to_owned()),
            updated_at: now,
        })
        .await?;

    let raw_prompt = format!(
        "trigger hard limit context guard {}",
        "context pressure filler ".repeat(64)
    );
    let result = service
        .session()
        .submit_prompt(started.session_id.clone(), raw_prompt.clone())
        .await?;

    assert_eq!(result.task_lifecycle_state, "FAILED");

    let events = service
        .session()
        .list_runtime_events_after(started.session_id, 1)
        .await?;
    assert!(!events
        .iter()
        .any(|event| event.event_kind == "ModelCallStarted"));
    let context_signal = events
        .iter()
        .find(|event| {
            event.event_kind == "ContextSignalEmitted"
                && event
                    .payload_json
                    .contains(r#""reduction_outcome":"context_exhausted""#)
                && event.payload_json.contains("compaction_disabled=true")
        })
        .expect("context exhausted diagnostics");
    let task_failed = events
        .iter()
        .find(|event| {
            event.event_kind == "TaskStateChanged"
                && event.payload_json.contains("context_exhausted")
        })
        .expect("context exhausted task failure");

    assert!(!context_signal.payload_json.contains(&raw_prompt));
    assert!(!task_failed.payload_json.contains(&raw_prompt));
    Ok(())
}

#[tokio::test]
async fn llm_compaction_orchestrator_records_stub_success_attempt() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "m3-llm-compaction-orchestrator-success",
    ))
    .await?;
    let session_id = SessionId(Uuid::new_v4());
    create_session_for_compaction_test(&store, session_id.clone()).await?;
    let mut policy = LlmCompactionPolicy::default();
    policy.enabled = true;
    policy.mode = LlmCompactionMode::LlmAssisted;
    let breaker_policy = LlmCompactionBreakerPolicy::default();
    let summarizer =
        zen_agent_app::StubLlmCompactionSummarizer::new("LLM COMPACTION CHECKPOINT\n- ok");

    let output = zen_agent_app::apply_llm_compaction_summary_for_test(
        &store,
        &summarizer,
        zen_agent_app::ApplyLlmCompactionInput {
            session_id: session_id.clone(),
            decision_layer: CompressionLayer::Microcompact,
            checkpoint_id: None,
            deterministic_summary_text: "MICROCOMPACT CHECKPOINT".to_owned(),
            summarizer_request: llm_compaction_request(),
            policy: &policy,
            breaker_policy: &breaker_policy,
            provider_label: Some("stub".to_owned()),
            model_label: Some("stub-llm-compactor".to_owned()),
            now: OffsetDateTime::now_utc(),
        },
    )
    .await?;

    assert!(output.summary_text.contains("LLM COMPACTION CHECKPOINT"));
    assert_eq!(output.mode, LlmCompactionMode::LlmAssisted);
    assert!(output.attempt_id.is_some());
    let latest = store
        .get_latest_llm_compaction_attempt(&session_id)
        .await?
        .expect("latest attempt");
    assert_eq!(latest.result_state, LlmCompactionAttemptState::Succeeded);
    assert_eq!(latest.layer, CompressionLayer::Microcompact);
    let breaker = store
        .get_llm_compaction_breaker(&session_id)
        .await?
        .expect("breaker");
    assert_eq!(breaker.state, LlmCompactionBreakerState::Closed);
    Ok(())
}

#[tokio::test]
async fn llm_compaction_orchestrator_falls_back_and_updates_breaker_on_provider_error() -> Result<()>
{
    #[derive(Debug)]
    struct FailingSummarizer;

    #[async_trait]
    impl zen_agent_app::LlmCompactionSummarizer for FailingSummarizer {
        async fn summarize(
            &self,
            _request: zen_agent_app::CompactionSummarizerRequest,
        ) -> Result<zen_agent_app::CompactionSummarizerResult> {
            anyhow::bail!("provider unavailable")
        }
    }

    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "m3-llm-compaction-orchestrator-provider-error",
    ))
    .await?;
    let session_id = SessionId(Uuid::new_v4());
    create_session_for_compaction_test(&store, session_id.clone()).await?;
    let mut policy = LlmCompactionPolicy::default();
    policy.enabled = true;
    policy.mode = LlmCompactionMode::LlmAssisted;
    let breaker_policy = LlmCompactionBreakerPolicy::default();

    let output = zen_agent_app::apply_llm_compaction_summary_for_test(
        &store,
        &FailingSummarizer,
        zen_agent_app::ApplyLlmCompactionInput {
            session_id: session_id.clone(),
            decision_layer: CompressionLayer::Microcompact,
            checkpoint_id: None,
            deterministic_summary_text: "MICROCOMPACT CHECKPOINT".to_owned(),
            summarizer_request: llm_compaction_request(),
            policy: &policy,
            breaker_policy: &breaker_policy,
            provider_label: Some("stub".to_owned()),
            model_label: Some("stub-llm-compactor".to_owned()),
            now: OffsetDateTime::now_utc(),
        },
    )
    .await?;

    assert_eq!(output.summary_text, "MICROCOMPACT CHECKPOINT");
    assert_eq!(output.mode, LlmCompactionMode::Fallback);
    assert_eq!(
        output.fallback_reason.as_deref(),
        Some("provider_unavailable")
    );
    let latest = store
        .get_latest_llm_compaction_attempt(&session_id)
        .await?
        .expect("latest attempt");
    assert_eq!(latest.result_state, LlmCompactionAttemptState::FellBack);
    assert_eq!(
        latest.breaker_reason,
        Some(LlmCompactionBreakerReason::ProviderUnavailable)
    );
    Ok(())
}

#[tokio::test]
async fn llm_compaction_orchestrator_skips_summarizer_when_breaker_is_open() -> Result<()> {
    #[derive(Debug)]
    struct CountingSummarizer<'a>(&'a AtomicUsize);

    #[async_trait]
    impl zen_agent_app::LlmCompactionSummarizer for CountingSummarizer<'_> {
        async fn summarize(
            &self,
            request: zen_agent_app::CompactionSummarizerRequest,
        ) -> Result<zen_agent_app::CompactionSummarizerResult> {
            self.0.fetch_add(1, Ordering::SeqCst);
            zen_agent_app::stub_llm_compaction_summary_for_test(
                &request,
                "LLM COMPACTION CHECKPOINT",
            )
        }
    }

    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "m3-llm-compaction-orchestrator-open",
    ))
    .await?;
    let session_id = SessionId(Uuid::new_v4());
    create_session_for_compaction_test(&store, session_id.clone()).await?;
    let now = OffsetDateTime::now_utc();
    store
        .upsert_llm_compaction_breaker(LlmCompactionBreakerRecord {
            session_id: session_id.clone(),
            state: LlmCompactionBreakerState::Open,
            reason: Some(LlmCompactionBreakerReason::ProviderUnavailable),
            consecutive_failures: 3,
            opened_at: Some(now),
            half_open_probe_started_at: None,
            latest_attempt_id: None,
            updated_at: now,
        })
        .await?;
    let mut policy = LlmCompactionPolicy::default();
    policy.enabled = true;
    policy.mode = LlmCompactionMode::LlmAssisted;
    let breaker_policy = LlmCompactionBreakerPolicy::default();
    let calls = AtomicUsize::new(0);

    let output = zen_agent_app::apply_llm_compaction_summary_for_test(
        &store,
        &CountingSummarizer(&calls),
        zen_agent_app::ApplyLlmCompactionInput {
            session_id: session_id.clone(),
            decision_layer: CompressionLayer::Microcompact,
            checkpoint_id: None,
            deterministic_summary_text: "MICROCOMPACT CHECKPOINT".to_owned(),
            summarizer_request: llm_compaction_request(),
            policy: &policy,
            breaker_policy: &breaker_policy,
            provider_label: Some("stub".to_owned()),
            model_label: Some("stub-llm-compactor".to_owned()),
            now,
        },
    )
    .await?;

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(output.summary_text, "MICROCOMPACT CHECKPOINT");
    assert_eq!(output.fallback_reason.as_deref(), Some("breaker_open"));
    assert!(store
        .get_latest_llm_compaction_attempt(&session_id)
        .await?
        .is_none());
    Ok(())
}

#[derive(Debug, Clone, Default)]
struct EmptyProjectionStore;

#[derive(Debug, Clone, Default)]
struct FailingProjectionStore;

#[derive(Debug, Clone)]
struct RebuildOnlySqliteProjectionStore {
    inner: SqliteRuntimeStateStore,
}

impl RebuildOnlySqliteProjectionStore {
    fn new(inner: SqliteRuntimeStateStore) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl ContextProjectionStorePort for EmptyProjectionStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        Ok(projection)
    }

    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        Ok(projection)
    }

    async fn get_tool_output_projection(
        &self,
        _tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        Ok(checkpoint)
    }

    async fn get_latest_compaction_checkpoint(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        Ok(None)
    }
}

#[async_trait]
impl ContextProjectionStorePort for FailingProjectionStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        Ok(projection)
    }

    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        anyhow::bail!("projection store read fault injected");
    }

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        Ok(projection)
    }

    async fn get_tool_output_projection(
        &self,
        _tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        Ok(checkpoint)
    }

    async fn get_latest_compaction_checkpoint(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        Ok(None)
    }
}

#[tokio::test]
async fn context_service_reuses_projection_and_preserves_recovery_metadata() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }

    let snapshot = service
        .build_prompt_context_snapshot_for_test(started.session_id.clone(), "follow-up")
        .await?;

    assert!(snapshot.prompt_trace.used_compressed_projection);
    assert!(snapshot.recovery_note.contains("projection="));
    assert!(snapshot
        .session_prompt_context
        .through_sequence_no
        .is_some());
    Ok(())
}

#[tokio::test]
async fn default_llm_compaction_policy_does_not_change_prompt_compression_path() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = system_prompt(&captured);
    assert!(system.contains("COMPRESSED CONTEXT"));
    assert!(!system.contains("LLM COMPACTION CHECKPOINT"));
    assert!(!system.contains("provider=stub"));
    Ok(())
}

#[tokio::test]
async fn enabled_llm_compaction_uses_stub_summary_for_prompt_checkpoint() -> Result<()> {
    let mut policy = LlmCompactionPolicy::default();
    policy.enabled = true;
    policy.mode = LlmCompactionMode::LlmAssisted;
    policy.min_pressure_state = "OK".to_owned();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?
        .with_llm_compaction_policy_for_test(policy);
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = system_prompt(&captured);
    assert!(system.contains("LLM COMPACTION CHECKPOINT"));
    let diagnostics = service
        .session()
        .inspect_session(started.session_id.clone(), 0, 20)
        .await?;
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_state.as_deref(),
        Some("succeeded")
    );
    assert_eq!(
        diagnostics.llm_compaction_breaker_state.as_deref(),
        Some("closed")
    );
    Ok(())
}

#[tokio::test]
async fn enabled_llm_compaction_skips_prompt_checkpoint_below_pressure_threshold() -> Result<()> {
    let mut policy = LlmCompactionPolicy::default();
    policy.enabled = true;
    policy.mode = LlmCompactionMode::LlmAssisted;
    policy.min_pressure_state = "CRITICAL".to_owned();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?
        .with_llm_compaction_policy_for_test(policy);
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "single low-pressure turn".to_owned(),
        )
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = system_prompt(&captured);
    assert!(!system.contains("LLM COMPACTION CHECKPOINT"));
    let diagnostics = service
        .session()
        .inspect_session(started.session_id.clone(), 0, 20)
        .await?;
    assert_ne!(
        diagnostics.latest_llm_compaction_attempt_state.as_deref(),
        Some("succeeded")
    );
    Ok(())
}

#[tokio::test]
async fn enabled_llm_compaction_skips_when_pressure_below_warn_threshold() -> Result<()> {
    let mut policy = LlmCompactionPolicy::default();
    policy.enabled = true;
    policy.mode = LlmCompactionMode::LlmAssisted;
    policy.min_pressure_state = "WARN".to_owned();
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?
        .with_llm_compaction_policy_for_test(policy);
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(started.session_id.clone(), "low pressure".to_owned())
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = system_prompt(&captured);
    assert!(!system.contains("LLM COMPACTION CHECKPOINT"));
    Ok(())
}

#[tokio::test]
async fn retry_measures_rendered_request() -> Result<()> {
    let model = PromptTooLongThenSuccessChatModel {
        fail_at: 1,
        ..Default::default()
    };
    let runtime = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_with_chat_model(model.clone())
        .await?;
    let service = &runtime.app;
    let id = service.session().start_session().await?.session_id;
    service
        .session()
        .submit_prompt(id.clone(), "archive ".repeat(1250))
        .await?;
    service
        .session()
        .submit_prompt(id.clone(), "current input".to_owned())
        .await?;
    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    let before =
        zen_agent_app::estimate_request_units_for_test(&requests[1], 128).total_input_units;
    let after = zen_agent_app::estimate_request_units_for_test(&requests[2], 128).total_input_units;
    assert!(
        after < before && u64::from(after) * 5 <= u64::from(before) * 4,
        "before={before}, after={after}"
    );
    assert!(requests[2].tools == requests[1].tools);
    assert!(system_prompt(&requests[2].messages) == system_prompt(&requests[1].messages));
    assert!(requests[2].messages.last() == requests[1].messages.last());
    assert_eq!(model.summary_calls.load(Ordering::SeqCst), 0);
    let events = service
        .session()
        .list_runtime_events_after(id.clone(), 0)
        .await?;
    let measurements = events
        .iter()
        .filter(|event| event.event_kind == "ReactiveRetryAttemptRecorded")
        .map(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json))
        .collect::<serde_json::Result<Vec<_>>>()?;
    assert_eq!(measurements.len(), 2);
    let guard: serde_json::Value = serde_json::from_str(
        &events
            .iter()
            .rev()
            .find(|e| e.event_kind == "ContextFinalGuardEvaluated")
            .unwrap()
            .payload_json,
    )?;
    let metrics = &guard["context_attempt_metrics_v1"];
    assert_eq!(metrics["saved_units"], before - after);
    assert_eq!(
        metrics["source_units"]
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_u64().unwrap())
            .sum::<u64>(),
        u64::from(after)
    );
    assert_eq!(
        metrics["constraint_coverage"],
        serde_json::json!({"verified":0,"required":0})
    );
    assert_eq!(measurements[1]["model_call_id"], guard["model_call_id"]);
    assert_eq!(measurements[1]["retry_attempt_id"], guard["attempt_id"]);
    use zen_agent_ports::ReductionMetricsStorePort;
    let pool = sqlx::SqlitePool::connect(&runtime.database_url).await?;
    let store = SqliteRuntimeStateStore::connect(&runtime.database_url).await?;
    let workspace: String =
        sqlx::query_scalar("SELECT workspace_id FROM sessions WHERE session_id=?")
            .bind(&id)
            .fetch_one(&pool)
            .await?;
    let window = || zen_agent_domain::ReductionMetricsWindow {
        start_unix_secs: 0,
        end_unix_secs: 4_000_000_000,
    };
    let report = store.context_attempt_rollups(&workspace, window()).await?;
    assert_eq!(
        report.groups.iter().map(|g| g.overflow_calls).sum::<u64>(),
        1
    );
    assert_eq!(
        report.groups.iter().map(|g| g.recovered_calls).sum::<u64>(),
        1
    );
    assert_eq!(report.groups.iter().map(|g| g.preparations).sum::<u64>(), 3);
    assert!(report.groups.iter().all(|g| g.p95_micros >= g.p50_micros));
    assert!(store
        .context_attempt_rollups("another workspace", window())
        .await?
        .groups
        .is_empty());
    assert!(store
        .context_attempt_rollups(
            &workspace,
            zen_agent_domain::ReductionMetricsWindow {
                start_unix_secs: 0,
                end_unix_secs: 1
            }
        )
        .await?
        .groups
        .is_empty());
    let error = events
        .iter()
        .find(|event| event.event_kind == "ProviderErrorClassified")
        .context("missing provider classification")?;
    assert!(!error
        .payload_json
        .contains("maximum context length exceeded"));
    for (event, state) in measurements.iter().zip(["prepared", "succeeded"]) {
        assert_eq!(event["result_state"], state);
        assert_eq!(event["trigger_error"], "prompt_too_long");
        assert_eq!(event["input_units_before"], before);
        assert_eq!(event["input_units_after"], after);
        assert_eq!(
            event["input_bytes_after"],
            serde_json::to_vec(&(&requests[2].messages, &requests[2].tools))?.len()
        );
        assert!(event["before_checkpoint_id"].is_null() && event["after_checkpoint_id"].is_null());
    }
    let diagnostics = service.session().inspect_session(id.clone(), 0, 64).await?;
    assert_eq!(diagnostics.latest_retry_input_units_before, Some(before));
    assert_eq!(diagnostics.latest_retry_input_units_after, Some(after));
    assert_eq!(diagnostics.latest_retry_state.as_deref(), Some("succeeded"));
    assert_eq!(
        diagnostics.latest_checkpoint_layer.as_deref(),
        Some("session_memory_checkpoint")
    );
    assert_eq!(diagnostics.latest_checkpoint_source_sequence_start, Some(2));
    assert_eq!(diagnostics.latest_checkpoint_source_sequence_end, Some(11));
    let task = guard["task_id"].as_str().unwrap();
    let totals = |r: zen_agent_domain::AttemptRollupReport| {
        r.groups.iter().fold((0, 0, 0), |(n, ok, c), g| {
            (
                n + g.overflow_calls,
                ok + g.recovered_calls,
                c + g.cancelled_calls,
            )
        })
    };
    // An accepted retry is final for this call. A later tool step can
    // still fail or be cancelled without undoing its provider outcome.
    for outcome in ["FAILED", "CANCELLED"] {
        sqlx::query("UPDATE runtime_events SET payload_json=json_set(payload_json,'$.to_state',?) WHERE session_id=? AND event_kind='TaskStateChanged' AND json_extract(payload_json,'$.task_id')=? AND upper(json_extract(payload_json,'$.to_state')) IN ('COMPLETED','FAILED')")
            .bind(outcome).bind(&id).bind(task).execute(&pool).await?;
        assert_eq!(
            totals(store.context_attempt_rollups(&workspace, window()).await?),
            (1, 1, 0)
        );
    }
    sqlx::query("DELETE FROM runtime_events WHERE session_id=? AND event_kind='ReactiveRetryAttemptRecorded' AND json_extract(payload_json,'$.result_state')='succeeded'")
        .bind(&id).execute(&pool).await?;
    assert_eq!(
        totals(store.context_attempt_rollups(&workspace, window()).await?),
        (0, 0, 1)
    );
    sqlx::query("UPDATE runtime_events SET payload_json=json_set(payload_json,'$.recovery_disposition','Fail') WHERE session_id=? AND event_kind='ProviderErrorClassified'")
        .bind(&id).execute(&pool).await?;
    assert_eq!(
        totals(store.context_attempt_rollups(&workspace, window()).await?),
        (1, 0, 0)
    );
    sqlx::query("UPDATE runtime_events SET payload_json=zeroblob(131073) WHERE session_id=? AND event_kind='ProviderErrorClassified'")
        .bind(&id).execute(&pool).await?;
    assert!(store
        .context_attempt_rollups(&workspace, window())
        .await
        .is_err());

    Ok(())
}

#[tokio::test]
async fn retry_stops_when_required_or_insufficient_or_rejected_again() -> Result<()> {
    assert!(
        zen_agent_context::workflow::compression::reactive_retry_removals(&[
            ModelMessage::system("s".repeat(400)),
            ModelMessage::user("u".repeat(3600)),
        ])
        .is_empty()
    );

    for (history, reject_retry, expected_state) in [
        (None, false, None),
        (Some("must preserve ".repeat(800)), false, None),
        (Some("tiny".to_owned()), false, Some("exhausted")),
        (Some("archive ".repeat(1250)), true, Some("failed")),
    ] {
        let model = PromptTooLongThenSuccessChatModel {
            fail_at: usize::from(history.is_some()),
            reject_retry,
            ..Default::default()
        };
        let service = zen_agent_app::RuntimeTestBuilder::sqlite()
            .with_frontier_release_default(FrontierRuntimeMode::Legacy)
            .build_app_with_chat_model(model.clone())
            .await?;
        let id = service.session().start_session().await?.session_id;
        if let Some(old) = history {
            service.session().submit_prompt(id.clone(), old).await?;
        }
        assert!(service
            .session()
            .submit_prompt(id.clone(), "u".repeat(3600))
            .await
            .is_err());
        assert_eq!(
            model.requests().len() - model.fail_at,
            if reject_retry { 2 } else { 1 }
        );
        if expected_state == Some("exhausted") {
            let events = service
                .session()
                .list_runtime_events_after(id.clone(), 0)
                .await?;
            // The first reduction was insufficient before allocating a retry.
            // Preserve the guard of the dispatched overflow without inventing another.
            let guards: Vec<_> = events
                .iter()
                .filter(|e| e.event_kind == "ContextFinalGuardEvaluated")
                .collect();
            assert_eq!(guards.len(), model.requests().len());
            let guard: serde_json::Value = serde_json::from_str(
                &guards
                    .last()
                    .context("dispatched overflow guard")?
                    .payload_json,
            )?;
            assert_eq!(guard["provider_call_allowed"], true);
            assert_eq!(
                guard["context_attempt_metrics_v1"]["locally_blocked"],
                false
            );
        }
        let diagnostics = service.session().inspect_session(id, 0, 64).await?;
        assert_eq!(diagnostics.latest_retry_state.as_deref(), expected_state);
        assert_ne!(
            diagnostics.latest_checkpoint_layer.as_deref(),
            Some("reactive_retry_compaction")
        );
    }
    Ok(())
}

fn assert_blocked_metrics(guard: &serde_json::Value) {
    let metrics = &guard["context_attempt_metrics_v1"];
    assert_eq!(metrics["locally_blocked"], true);
    assert!(metrics["preparation_micros"].is_u64());
    for key in [
        "source_units",
        "saved_units",
        "before_units",
        "projection_reused",
        "constraint_coverage",
    ] {
        assert!(metrics[key].is_null(), "{key}");
    }
}

#[path = "support/retry_history.rs"]
mod retry_history;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetryFault {
    InvalidEnvelope,
    HardLimit,
    Revoked,
    TimeoutThenOverflow,
}

#[tokio::test]
async fn retry_diagnostic_failure_still_fails_and_quarantines_the_turn() -> Result<()> {
    let model = PromptTooLongThenSuccessChatModel {
        request_tools_first: true,
        fail_at: 1,
        retry_fault: Some(RetryFault::InvalidEnvelope),
        ..Default::default()
    };
    let (app, id, url) = retry_history::start_with_database(model.clone()).await?;
    let session = app.session();
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query(
        "CREATE TRIGGER fail_retry_evidence BEFORE INSERT ON runtime_events
         WHEN NEW.event_kind = 'ReactiveRetryAttemptRecorded'
         BEGIN SELECT RAISE(ABORT, 'fixture.retry_evidence'); END",
    )
    .execute(&pool)
    .await?;
    let error = session
        .submit_prompt(id.clone(), "current input".to_owned())
        .await
        .unwrap_err();
    assert!(
        format!("{error:#}").contains("fixture.retry_evidence"),
        "{error:#}"
    );
    let state: String = sqlx::query_scalar(
        "SELECT lifecycle_state FROM tasks WHERE session_id = ? AND lifecycle_state != 'COMPLETED'",
    )
    .bind(&id)
    .fetch_one(&pool)
    .await?;
    assert_eq!(state, "FAILED");
    let events = session.list_runtime_events_after(id.clone(), 0).await?;
    assert!(events.iter().any(|event| {
        event.event_kind == "TaskStateChanged"
            && event.payload_json.contains(r#""to_state":"FAILED""#)
    }));
    let next = session
        .submit_prompt(id, "next".to_owned())
        .await
        .unwrap_err();
    assert_eq!(next.to_string(), "prompt.session_quarantined");
    assert_eq!(model.requests().len(), 2);
    Ok(())
}

#[tokio::test]
async fn attempt_snapshot_survives_recovery() -> Result<()> {
    use RetryFault::*;
    for fault in [InvalidEnvelope, HardLimit, Revoked, TimeoutThenOverflow] {
        let model = PromptTooLongThenSuccessChatModel {
            request_tools_first: true,
            fail_at: 1,
            reject_retry: true,
            retry_fault: Some(fault),
            ..Default::default()
        };
        let (service, id) = retry_history::start(model.clone()).await?;
        let result = service
            .session()
            .submit_prompt(id.clone(), "current input".to_owned())
            .await;
        assert!(result.is_err(), "{fault:?}");
        let events = service.session().list_runtime_events_after(id, 0).await?;
        let payloads = |kind: &str| {
            events
                .iter()
                .filter(|event| event.event_kind == kind)
                .map(|event| serde_json::from_str::<serde_json::Value>(&event.payload_json))
                .collect::<serde_json::Result<Vec<_>>>()
        };
        let guards = payloads("ContextFinalGuardEvaluated")?;
        let retry = payloads("ReactiveRetryAttemptRecorded")?;
        let requests = model.requests();
        let rebuilt = fault == TimeoutThenOverflow;
        assert_eq!(requests.len(), if rebuilt { 4 } else { 2 }, "{fault:?}");
        assert_eq!(payloads("ToolCallCompleted")?.len(), 2);
        assert_eq!(
            payloads("ProviderClientRebuilt")?.len(),
            usize::from(rebuilt)
        );
        assert_eq!(
            retry.last().context("retry outcome")?["result_state"],
            if rebuilt { "failed" } else { "exhausted" },
            "{fault:?}"
        );
        assert_eq!(guards.len(), if rebuilt { 4 } else { 3 });
        assert!(retry
            .iter()
            .all(|r| r["retry_attempt_id"] == guards[2]["attempt_id"]));
        assert_eq!(
            payloads("ProviderErrorClassified")?.len(),
            requests.len() - 1
        );
        if rebuilt {
            assert!(requests[2] == requests[3]);
            let starts = payloads("ModelCallStarted")?;
            let removed = requests[1].messages.len() - requests[2].messages.len();
            assert!(removed > 0);
            assert_eq!(starts.len(), requests.len());
            let selected = starts[1]["global_planner_selected_candidate_count"]
                .as_u64()
                .context("selection before retry")?;
            for (event, guard) in starts[2..].iter().zip(&guards[2..]) {
                assert_eq!(event["attempt_id"], guard["attempt_id"]);
                assert_eq!(
                    event["global_planner_rendered_input_units"],
                    guard["estimated_input_units"]
                );
                assert_eq!(
                    event["global_planner_selected_candidate_count"],
                    selected - removed as u64
                );
                assert_eq!(
                    event["global_planner_candidate_count"],
                    starts[1]["global_planner_candidate_count"]
                );
            }
            assert_eq!(retry.len(), 2);
            assert_eq!(retry[0]["result_state"], "prepared");
            assert_ne!(guards[2]["attempt_id"], guards[3]["attempt_id"]);
        } else {
            assert!(payloads("AssistantTurnFailed")?.is_empty());
            assert_eq!(guards[2]["provider_call_allowed"], fault == Revoked);
            if fault != Revoked {
                assert_blocked_metrics(&guards[2]);
            }
            if fault == HardLimit {
                let estimate = guards[2]["estimated_input_units"]
                    .as_u64()
                    .context("units")?;
                let limit = guards[2]["hard_input_limit_units"]
                    .as_u64()
                    .context("limit")?;
                assert!(estimate > limit);
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn answer_repair_cannot_reclassify_the_live_turn_as_history() -> Result<()> {
    let model = PromptTooLongThenSuccessChatModel {
        request_tools_first: true,
        unfinished_at: Some(1),
        fail_at: 2,
        ..Default::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_app_with_chat_model(model.clone())
        .await?;
    let id = service.session().start_session().await?.session_id;
    let prompt = "Which of these items is the most useful? ".repeat(300);
    let result = service
        .session()
        .submit_prompt(id.clone(), prompt.clone())
        .await;
    let requests = model.requests();
    // An unfinished assistant reply triggers one synthetic user message.
    // With no older turns, overflow cannot safely be retried.
    assert_eq!(requests.len(), 3);
    assert!(result.is_err());
    let repair = &requests[2].messages;
    assert!(repair.iter().any(|message| message.content == prompt));
    assert_eq!(
        repair.iter().filter(|m| m.tool_call_id.is_some()).count(),
        2
    );
    let events = service.session().list_runtime_events_after(id, 0).await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "ToolCallCompleted")
            .count(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn retry_keeps_active_tool_batch_without_replaying_tools() -> Result<()> {
    let model = PromptTooLongThenSuccessChatModel {
        request_tools_first: true,
        fail_at: 1,
        ..Default::default()
    };
    let (service, id) = retry_history::start(model.clone()).await?;
    service
        .session()
        .submit_prompt(id.clone(), "current input".to_owned())
        .await?;
    let requests = model.requests();
    assert_eq!(requests.len(), 3);
    let active = |request: &ChatCompletionRequest| {
        request
            .messages
            .iter()
            .skip_while(|message| message.content != "current input")
            .cloned()
            .collect::<Vec<_>>()
    };
    let batch = active(&requests[1]);
    assert_eq!(
        batch
            .iter()
            .map(|message| message.tool_calls.len())
            .sum::<usize>(),
        2
    );
    assert_eq!(
        batch
            .iter()
            .filter(|message| message.tool_call_id.is_some())
            .count(),
        2
    );
    assert!(active(&requests[2]) == batch && requests[2].tools == requests[1].tools);
    let events = service.session().list_runtime_events_after(id, 0).await?;
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_kind == "ToolCallCompleted")
            .count(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn retry_uses_only_authorized_bounded_summaries_and_honors_cancellation() -> Result<()> {
    for case in [
        "allowed",
        "input_budget",
        "breaker",
        "timeout",
        "cancel",
        "denied",
    ] {
        let db_url = temp_sqlite_database_url("reactive-retry");
        let entered = Arc::new(tokio::sync::Notify::new());
        let model = PromptTooLongThenSuccessChatModel {
            fail_at: 1,
            block_summary: matches!(case, "timeout" | "cancel").then(|| entered.clone()),
            deny_summary: case == "denied",
            ..Default::default()
        };
        let policy = LlmCompactionPolicy {
            enabled: true,
            mode: LlmCompactionMode::LlmAssisted,
            max_input_units: if case == "input_budget" { 64 } else { 4096 },
            max_output_units: 32,
            timeout_ms: if case == "timeout" { 25 } else { 3000 },
            ..Default::default()
        };
        let service = zen_agent_app::RuntimeTestBuilder::sqlite()
            .with_database_url(&db_url)
            .with_frontier_release_default(FrontierRuntimeMode::Legacy)
            .build_app_with_chat_model(model.clone())
            .await?
            .with_llm_compaction_policy_for_test(policy);
        let id = service.session().start_session().await?.session_id;
        service
            .session()
            .submit_prompt(id.clone(), "archive ".repeat(1250))
            .await?;
        let store = SqliteRuntimeStateStore::connect(&db_url).await?;
        let session = SessionId(Uuid::parse_str(&id)?);
        let previous_breaker = if matches!(case, "breaker" | "denied" | "cancel") {
            let mut now = OffsetDateTime::now_utc();
            if case != "breaker" {
                now -= time::Duration::hours(1);
            }
            let mut breaker = LlmCompactionBreakerRecord::new(session.clone(), true, now);
            breaker.state = LlmCompactionBreakerState::Open;
            breaker.reason = Some(LlmCompactionBreakerReason::ProviderUnavailable);
            breaker.opened_at = Some(now);
            breaker.consecutive_failures = 3;
            store.upsert_llm_compaction_breaker(breaker).await?;
            store.get_llm_compaction_breaker(&session).await?
        } else {
            None
        };
        let api = service.session();
        let submit = api.submit_prompt(id.clone(), "current input".to_owned());
        if case == "cancel" {
            let cancel = async {
                tokio::time::timeout(std::time::Duration::from_secs(5), entered.notified()).await?;
                api.cancel_active_session_turn(
                    id.clone(),
                    "cancel".into(),
                    Uuid::new_v4().to_string(),
                )
                .await
            };
            let (result, cancelled) = tokio::join!(submit, cancel);
            assert!(cancelled?.is_some() && result.is_err());
            assert_eq!(model.requests().len(), 2);
            assert!(store
                .get_latest_llm_compaction_attempt(&session)
                .await?
                .is_none());
            assert_eq!(
                store.get_llm_compaction_breaker(&session).await?,
                previous_breaker
            );
            assert!(api
                .inspect_session(id, 0, 64)
                .await?
                .latest_retry_state
                .is_none());
            continue;
        }
        submit.await?;
        let requests = model.requests();
        assert_eq!(requests.len(), 3, "{case}");
        let attempt = store.get_latest_llm_compaction_attempt(&session).await?;
        let sent = matches!(case, "allowed" | "timeout");
        assert_eq!(
            model.summary_calls.load(Ordering::SeqCst),
            usize::from(sent),
            "{case}"
        );
        assert_eq!(attempt.is_some(), sent, "{case}");
        if case == "denied" {
            assert_eq!(
                store.get_llm_compaction_breaker(&session).await?,
                previous_breaker
            );
        }
        assert_eq!(
            requests[2]
                .messages
                .iter()
                .any(|message| message.content == "bounded historical summary"),
            case == "allowed",
            "{case}"
        );
        let diagnostics = api.inspect_session(id, 0, 64).await?;
        let after =
            zen_agent_app::estimate_request_units_for_test(&requests[2], 128).total_input_units;
        assert_eq!(
            diagnostics.latest_retry_input_units_after,
            Some(after),
            "{case}"
        );
        if case == "allowed" {
            assert_eq!(
                diagnostics.latest_llm_compaction_attempt_layer.as_deref(),
                Some("reactive_retry_compaction")
            );
            assert_eq!(
                diagnostics.latest_llm_compaction_attempt_state.as_deref(),
                Some("succeeded")
            );
        }
    }
    Ok(())
}

#[async_trait]
impl ContextProjectionStorePort for RebuildOnlySqliteProjectionStore {
    async fn upsert_latest_session_projection(
        &self,
        projection: SessionContextProjectionRecord,
    ) -> Result<SessionContextProjectionRecord> {
        self.inner
            .upsert_latest_session_projection(projection)
            .await
    }

    async fn get_latest_session_projection(
        &self,
        _session_id: &SessionId,
    ) -> Result<Option<SessionContextProjectionRecord>> {
        Ok(None)
    }

    async fn insert_tool_output_projection(
        &self,
        projection: ToolOutputContextProjectionRecord,
    ) -> Result<ToolOutputContextProjectionRecord> {
        self.inner.insert_tool_output_projection(projection).await
    }

    async fn get_tool_output_projection(
        &self,
        tool_call_id: &str,
    ) -> Result<Option<ToolOutputContextProjectionRecord>> {
        self.inner.get_tool_output_projection(tool_call_id).await
    }

    async fn insert_compaction_checkpoint(
        &self,
        checkpoint: CompactionCheckpointRecord,
    ) -> Result<CompactionCheckpointRecord> {
        self.inner.insert_compaction_checkpoint(checkpoint).await
    }

    async fn get_latest_compaction_checkpoint(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<CompactionCheckpointRecord>> {
        self.inner
            .get_latest_compaction_checkpoint(session_id)
            .await
    }
}

#[tokio::test]
async fn replay_rebuild_persists_microcompact_checkpoint_evidence() -> Result<()> {
    let db_url = temp_sqlite_database_url("v0615-m2-microcompact-checkpoint-evidence");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        service
            .session()
            .submit_prompt(
                started.session_id.clone(),
                format!("tool:native.echo {{\"text\":\"noise-{turn} noise-{turn} noise-{turn}\"}}"),
            )
            .await?;
    }

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let projection_store = RebuildOnlySqliteProjectionStore::new(store.clone());
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let prompt_context = zen_agent_app::load_or_rebuild_session_prompt_context(
        &session_id,
        &started.workspace_id,
        &store,
        &projection_store,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;
    let checkpoint = store
        .get_latest_compaction_checkpoint(&session_id)
        .await?
        .expect("checkpoint");

    assert!(prompt_context
        .checkpoint_block
        .as_deref()
        .unwrap_or("")
        .contains("MICROCOMPACT CHECKPOINT"));
    assert_eq!(checkpoint.evidence.layer.as_str(), "microcompact");
    assert!(checkpoint.evidence.source_sequence_end >= checkpoint.evidence.source_sequence_start);
    Ok(())
}

#[tokio::test]
async fn replay_rebuild_persists_session_memory_checkpoint_evidence() -> Result<()> {
    let db_url = temp_sqlite_database_url("v0615-m2-session-checkpoint-evidence");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "current_task_goal: finish M2 replay checkpoint evidence; constraint: no profile write"
                .to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "completed_steps: added deterministic session checkpoint test".to_owned(),
        )
        .await?;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let projection_store = RebuildOnlySqliteProjectionStore::new(store.clone());
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let prompt_context = zen_agent_app::load_or_rebuild_session_prompt_context(
        &session_id,
        &started.workspace_id,
        &store,
        &projection_store,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;
    let checkpoint = store
        .get_latest_compaction_checkpoint(&session_id)
        .await?
        .expect("checkpoint");

    assert!(prompt_context
        .checkpoint_block
        .as_deref()
        .unwrap_or("")
        .contains("SESSION MEMORY CHECKPOINT"));
    assert_eq!(
        checkpoint.evidence.layer.as_str(),
        "session_memory_checkpoint"
    );
    assert!(checkpoint.evidence.source_sequence_end >= checkpoint.evidence.source_sequence_start);
    Ok(())
}

#[tokio::test]
async fn recovery_rebuild_exposes_lifecycle_source_range_and_reason() -> Result<()> {
    let db_url = temp_sqlite_database_url("v031-m1-rebuilt-recovery");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }

    let event_store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let prompt_context = zen_agent_app::load_or_rebuild_session_prompt_context(
        &SessionId(Uuid::parse_str(&started.session_id)?),
        &started.workspace_id,
        &event_store,
        &EmptyProjectionStore,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;

    assert_eq!(prompt_context.projection_source, "rebuilt");
    assert!(prompt_context.through_sequence_no.is_some());
    assert_eq!(
        prompt_context.source_last_sequence_no,
        prompt_context.through_sequence_no
    );
    assert_eq!(prompt_context.source_first_sequence_no, Some(2));
    assert!(prompt_context.source_event_count > 0);
    assert_eq!(
        prompt_context.compression_reason.as_deref(),
        Some("threshold_exceeded")
    );
    Ok(())
}

#[tokio::test]
async fn reopened_submit_prefers_persisted_projection_and_replays_only_tail_turns() -> Result<()> {
    let db_url = temp_sqlite_database_url("compression-recovery");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }
    drop(service);

    let reopened = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = system_prompt(&captured);
    assert!(system.contains("COMPRESSED CONTEXT"));
    assert!(!captured.iter().any(|item| item.content == "turn-0"));
    assert!(captured.iter().any(|item| item.content == "turn-5"));
    Ok(())
}

#[tokio::test]
async fn tool_rule_truncation_remains_diagnostic() -> Result<()> {
    let db_url = temp_sqlite_database_url("tool-rule-truncation-diagnostic");
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for index in 0..17 {
        let rule = service
            .memory()
            .remember_workspace_memory(
                started.workspace_id.clone(),
                format!("tool rule {index:02}"),
                format!(
                    "tool-rule-truncation-{index:02}: keep diagnostics bounded {}",
                    "x".repeat(96)
                ),
            )
            .await?;
        service
            .memory()
            .propose_memory_deposition_candidate_for_test(accepted_tool_rule_candidate(
                &started.workspace_id,
                &rule.memory_id,
            ))
            .await?;
    }
    for turn in 0..6 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }
    drop(service);

    let reopened = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_memory_aware()
        .await?;
    reopened
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "follow-up after truncation".to_owned(),
        )
        .await?;
    let diagnostics = reopened
        .session()
        .inspect_session(started.session_id, 0, 96)
        .await?;
    let context = diagnostics
        .runtime_events
        .iter()
        .rev()
        .find(|event| event.event_kind == "ContextSignalEmitted")
        .expect("context signal");

    assert!(context
        .payload_json
        .contains("\"tool_rule_projection_truncated\":true"));
    assert!(context.payload_json.contains("tool_rule_projection=ok"));
    assert!(!context.payload_json.contains("tool-rule-truncation-"));
    Ok(())
}

#[tokio::test]
async fn reopened_submit_reuses_persisted_projection_after_tool_turn_without_full_event_replay(
) -> Result<()> {
    let db_url = temp_sqlite_database_url("p4-m3-tool-recovery");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..4 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }
    zen_agent_app::submit_prompt_and_wait_for_terminal(
        &service,
        started.session_id.clone(),
        "tool:native.echo {\"text\":\"hello\"}".to_owned(),
    )
    .await?;
    drop(service);

    let reopened = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = system_prompt(&captured);
    assert!(system.contains("COMPRESSED CONTEXT"));
    assert!(captured
        .iter()
        .any(|item| item.content.contains("tool:native.echo")));
    assert!(captured
        .iter()
        .any(|item| item.content.contains("stub-tool") || item.content.contains("echoed")));
    Ok(())
}

#[tokio::test]
async fn resumed_prompt_explains_recovery_inputs_after_projection_reuse() -> Result<()> {
    let db_url = temp_sqlite_database_url("m3-recovery-explanation");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    service
        .memory()
        .remember_session_memory(
            started.session_id.clone(),
            None,
            "focus".to_owned(),
            "M3 recovery hardening is active.".to_owned(),
        )
        .await?;
    for turn in 0..6 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }
    drop(service);

    let reopened = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(
            started.session_id,
            "M3 recovery hardening follow-up".to_owned(),
        )
        .await?;

    let system = system_prompt(&captured);
    assert!(system.contains("RECOVERY INPUTS"));
    assert!(system.contains("projection=persisted"));
    assert!(system.contains("memory_blocks=1"));
    assert!(system.contains("replay_events="));
    Ok(())
}

#[tokio::test]
async fn recovery_degrades_to_event_replay_when_projection_store_read_fails() -> Result<()> {
    let db_url = temp_sqlite_database_url("v031-m1-degraded-recovery");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..3 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }

    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let event_store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let prompt_context = zen_agent_app::load_or_rebuild_session_prompt_context(
        &session_id,
        &started.workspace_id,
        &event_store,
        &FailingProjectionStore,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;

    assert_eq!(prompt_context.projection_source, "degraded");
    assert!(prompt_context.compressed_block.is_none());
    assert_eq!(prompt_context.through_sequence_no, None);
    assert_eq!(prompt_context.source_first_sequence_no, None);
    assert_eq!(prompt_context.source_last_sequence_no, None);
    assert_eq!(prompt_context.source_event_count, 0);
    assert_eq!(prompt_context.compression_reason, None);
    assert!(!prompt_context.replay_events.is_empty());
    assert_eq!(
        prompt_context.latest_sequence_no,
        prompt_context
            .replay_events
            .last()
            .expect("replay events")
            .sequence_no
    );
    Ok(())
}

#[tokio::test]
async fn projection_rebuild_preserves_failed_and_partial_tool_semantics() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-tool-rebuild");
    let workspace = unique_workspace("m4-tool-rebuild-workspace")?;
    std::fs::write(workspace.join("large.txt"), "x".repeat(70_000))?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_workspace_root(workspace)
        .with_context_budget_policy(zen_agent_domain::ContextBudgetPolicy {
            max_context_units: Some(1_000_000),
            ..zen_agent_domain::ContextBudgetPolicy::legacy_default()
        })
        .build_app_with_chat_model(LargeContextStubChatModel)
        .await?;
    let started = service.session().start_session().await?;

    let _ = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please call a failing tool".to_owned(),
        )
        .await
        .expect_err("failing tool should fail");
    zen_agent_app::submit_prompt_and_wait_for_terminal(
        &service,
        started.session_id.clone(),
        "tool:native.fs.read {\"path\":\"large.txt\"}".to_owned(),
    )
    .await
    .context("large tool read turn")?;
    for turn in 0..5 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("tail-turn-{turn}"),
        )
        .await
        .with_context(|| format!("tail turn {turn}"))?;
    }

    let event_store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let prompt_context = zen_agent_app::load_or_rebuild_session_prompt_context(
        &SessionId(Uuid::parse_str(&started.session_id)?),
        &started.workspace_id,
        &event_store,
        &EmptyProjectionStore,
        &ContextCompressionPolicy::for_p4_m2(),
    )
    .await?;

    let rebuilt = prompt_context
        .compressed_block
        .as_deref()
        .unwrap_or_default();
    assert_eq!(prompt_context.projection_source, "rebuilt");
    assert!(rebuilt.contains("tool_failed"));
    assert!(rebuilt.contains("not_executed"));
    assert!(rebuilt.contains("truncated"));

    Ok(())
}

#[tokio::test]
async fn latest_projection_reuse_replays_tail_tool_failure_after_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("m4-tail-tool-failure");
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        zen_agent_app::submit_prompt_and_wait_for_terminal(
            &service,
            started.session_id.clone(),
            format!("turn-{turn}"),
        )
        .await?;
    }
    drop(service);

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_app()
        .await?;
    let _ = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "please call a failing tool".to_owned(),
        )
        .await
        .expect_err("tail tool failure should fail");
    drop(service);

    let reopened = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    let system = system_prompt(&captured);
    assert!(system.contains("COMPRESSED CONTEXT"));
    assert!(system.contains("projection=persisted"));
    assert!(captured
        .iter()
        .any(|item| item.content.contains("tool_failed")));
    assert!(captured
        .iter()
        .any(|item| item.content.contains("not_executed")));

    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn summarizer_request_for_test() -> zen_agent_app::CompactionSummarizerRequest {
    zen_agent_app::CompactionSummarizerRequest {
        layer: zen_agent_domain::CompressionLayer::Microcompact,
        source_sequence_start: 2,
        source_sequence_end: 8,
        source_summaries: vec![
            "tool native.echo produced repeated diagnostic noise".to_owned(),
            "operator decision: keep bounded facts".to_owned(),
        ],
        retention_policy: "retain_tool_outcomes_and_compaction_evidence".to_owned(),
        dropped_policy: "drop_repeated_tool_noise".to_owned(),
        max_input_units: 4096,
        max_output_units: 1024,
        provider_label: Some("stub".to_owned()),
        model_label: Some("stub-llm-compactor".to_owned()),
    }
}

fn llm_compaction_request() -> zen_agent_app::CompactionSummarizerRequest {
    summarizer_request_for_test()
}

fn transcript_event(
    session_id: SessionId,
    sequence_no: i64,
    event_kind: RuntimeEventKind,
    payload_json: String,
) -> Result<RuntimeEventRecord> {
    Ok(RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id,
        sequence_no,
        event_kind,
        payload_json,
        recorded_at: OffsetDateTime::from_unix_timestamp(1_700_000_000)?,
    })
}

async fn create_session_for_compaction_test(
    store: &SqliteRuntimeStateStore,
    session_id: SessionId,
) -> Result<()> {
    let now = OffsetDateTime::now_utc();
    store
        .create_session(SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id,
            workspace_id: "workspace-test".to_owned(),
            authorization_root: std::env::temp_dir(),
            working_directory: std::env::temp_dir(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        })
        .await?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
struct PromptTooLongThenSuccessChatModel {
    calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<ChatCompletionRequest>>>,
    fail_at: usize,
    unfinished_at: Option<usize>,
    reject_retry: bool,
    retry_fault: Option<RetryFault>,
    retry_limit_checks: Arc<AtomicUsize>,
    request_tools_first: bool,
    summary_calls: Arc<AtomicUsize>,
    block_summary: Option<Arc<tokio::sync::Notify>>,
    deny_summary: bool,
}

impl PromptTooLongThenSuccessChatModel {
    fn requests(&self) -> Vec<ChatCompletionRequest> {
        self.requests
            .lock()
            .expect("test model requests mutex poisoned")
            .clone()
    }
}

#[async_trait]
impl ChatModelPort for PromptTooLongThenSuccessChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.requests
            .lock()
            .expect("test model requests mutex poisoned")
            .push(request);
        let call_index = self.calls.fetch_add(1, Ordering::SeqCst);
        if call_index == 0 && self.request_tools_first {
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::ToolCalls {
                    tool_calls: (0..2)
                        .map(|index| zen_agent_domain::ModelToolCall {
                            tool_call_id: format!("retry-echo-{index}"),
                            tool_name: "native.echo".to_owned(),
                            arguments_json: serde_json::json!({"text":format!("echo-{index}")})
                                .to_string(),
                        })
                        .collect(),
                },
            });
        }
        if self.retry_fault == Some(RetryFault::TimeoutThenOverflow)
            && call_index == self.fail_at + 1
        {
            return Err(NormalizedProviderError::timeout("retry timeout").into());
        }
        if call_index == self.fail_at || self.reject_retry && call_index > self.fail_at {
            return Err(NormalizedProviderError::prompt_too_long(
                "maximum context length exceeded",
            )
            .into());
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(
                    if self.unfinished_at == Some(call_index) {
                        "I'll explain..."
                    } else {
                        "retry succeeded"
                    },
                ),
            },
        })
    }

    fn provider_label(&self) -> String {
        "stub".to_owned()
    }

    fn model_label(&self) -> String {
        "stub-retry-model".to_owned()
    }

    fn effective_output_limit(
        &self,
        _fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        if self.calls.load(Ordering::SeqCst) > self.fail_at {
            match self.retry_fault {
                Some(RetryFault::InvalidEnvelope) => return Ok(Some(0)),
                Some(RetryFault::HardLimit) => return Ok(Some(7_300)),
                Some(RetryFault::Revoked)
                    if self.retry_limit_checks.fetch_add(1, Ordering::SeqCst) > 0 =>
                {
                    anyhow::bail!("subagent.model_route_unavailable")
                }
                _ => {}
            }
        }
        Ok(requested)
    }

    fn cancellation_safety(&self) -> zen_agent_ports::ExecutionCancellationSafety {
        zen_agent_ports::ExecutionCancellationSafety::Cooperative
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    async fn complete_authorized_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &zen_agent_ports::ModelAttemptContext,
        cap: u32,
        authorize: zen_agent_ports::ModelDispatchAuthorization<'_>,
    ) -> Result<zen_agent_ports::ChatCompletionWithUsage> {
        anyhow::ensure!(!self.deny_summary, "team.tokens.invalid_output_cap");
        authorize.await?;
        self.complete_bounded_attempt(request, attempt, cap).await
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &zen_agent_ports::ModelAttemptContext,
        cap: u32,
    ) -> Result<zen_agent_ports::ChatCompletionWithUsage> {
        assert!(request.tools.is_empty() && cap > 0);
        assert_eq!(
            attempt.token_owner,
            Some(zen_agent_domain::UserId::local_single_user())
        );
        assert!(attempt.token_task_id.is_some());
        assert!(request
            .messages
            .iter()
            .any(|message| message.content.contains("reactive_retry_compaction")));
        assert!(request
            .messages
            .iter()
            .all(|message| !message.content.contains("current input")));
        self.summary_calls.fetch_add(1, Ordering::SeqCst);
        if let Some(entered) = &self.block_summary {
            entered.notify_one();
            std::future::pending::<()>().await;
        }
        Ok(zen_agent_ports::ChatCompletionWithUsage {
            completion: ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("bounded historical summary"),
                },
            },
            usage: None,
        })
    }

    fn max_context_units(&self) -> Option<u32> {
        Some(if self.retry_fault.is_some() {
            8_000
        } else {
            1_000_000
        })
    }
}

#[derive(Debug, Clone, Default)]
struct CountingTranscriptSummarizerChatModel {
    summarizer_requests: Arc<AtomicUsize>,
}

impl CountingTranscriptSummarizerChatModel {
    fn reset_summarizer_requests(&self) {
        self.summarizer_requests.store(0, Ordering::SeqCst);
    }

    fn summarizer_request_count(&self) -> usize {
        self.summarizer_requests.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl ChatModelPort for CountingTranscriptSummarizerChatModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        let is_summarizer_request = request.tools.is_empty()
            && request
                .messages
                .iter()
                .any(|message| message.content.contains("COMPACTION SUMMARIZER REQUEST"));
        if is_summarizer_request {
            self.summarizer_requests.fetch_add(1, Ordering::SeqCst);
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "LLM COMPACTION CHECKPOINT\n- counted transcript summary",
                    ),
                },
            });
        }

        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant(
                    "completed_steps: counted transcript pressure response",
                ),
            },
        })
    }

    fn provider_label(&self) -> String {
        "stub".to_owned()
    }

    fn model_label(&self) -> String {
        "counting-transcript-model".to_owned()
    }
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

fn accepted_tool_rule_candidate(workspace_id: &str, memory_id: &str) -> MemoryDepositionCandidate {
    let mut candidate = MemoryDepositionCandidate::new(
        workspace_id.to_owned(),
        MemoryScope::Workspace,
        MemoryDepositionKind::ToolRule,
        MemoryDepositionSource::ToolOutcome,
        format!("tool:native.diagnostics:{memory_id}"),
        format!("Prefer native diagnostics for {memory_id}."),
        format!("Repeated tool outcomes established this workspace rule for {memory_id}."),
        "high".to_owned(),
        time::OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid tool rule candidate");
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(MemoryId(
        Uuid::parse_str(memory_id).expect("memory id should be a uuid"),
    ));
    candidate
}

#[test]
fn tool_projection_reload_stage_order_is_after_replay_guard_before_microcompact() {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;

    let stages = zen_agent_app::production_reduction_stage_order_for_test(
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        policy,
    );

    let replay = stages
        .iter()
        .position(|stage| stage == "replay_sequence_guard")
        .expect("replay_sequence_guard stage must exist");
    let reload = stages
        .iter()
        .position(|stage| stage == "tool_projection_reload")
        .expect("tool_projection_reload stage must exist");
    let microcompact = stages
        .iter()
        .position(|stage| stage == "microcompact")
        .expect("microcompact stage must exist");

    assert!(replay < reload, "reload must run after replay guard");
    assert!(reload < microcompact, "reload must run before microcompact");
}

#[test]
fn tool_projection_reload_updates_messages_from_stub_projection() {
    let raw_tool_output = format!(
        "{{\"stdout\":\"{} raw diagnostic payload should not reach model\"}}",
        "raw-noise ".repeat(200)
    );
    let projection = "TOOL PROJECTION\n- bounded diagnostic summary".to_owned();
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("before tool"),
        ModelMessage::tool("tool-1", Some("shell".to_owned()), raw_tool_output.clone()),
        ModelMessage::user("current prompt must remain"),
    ];

    let outcome = zen_agent_app::run_tool_projection_reload_stage_for_test(
        messages.clone(),
        vec![("tool-1".to_owned(), projection.clone())],
    );

    assert_eq!(
        outcome.stage.as_deref(),
        Some(zen_agent_domain::CONTEXT_REDUCTION_STAGE_TOOL_PROJECTION_RELOAD)
    );
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::ProjectionReload
    );
    assert_eq!(
        outcome.apply_metadata.apply_target,
        Some(zen_agent_domain::ReductionApplyTarget::ToolCallId(
            "tool-1".to_owned()
        ))
    );
    assert!(outcome.apply_metadata.degraded_reason.is_none());
    assert!(
        outcome.apply_metadata.effective_units_after
            < outcome.apply_metadata.effective_units_before
    );
    assert_ne!(outcome.messages, messages);
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains(&projection)));
    assert!(!outcome
        .messages
        .iter()
        .any(|message| message.content.contains("raw diagnostic payload")));
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("current prompt must remain")));
}

#[tokio::test]
async fn transcript_llm_autocompact_pipeline_stage_mutates_messages() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("m3-transcript-stage-mutates"))
            .await?;
    let session_id = SessionId(Uuid::new_v4());
    create_session_for_compaction_test(&store, session_id.clone()).await?;
    let summarizer = zen_agent_app::StubLlmCompactionSummarizer::new(
        "LLM COMPACTION CHECKPOINT\n- bounded transcript summary",
    );
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.transcript_llm_autocompact_enabled = true;
    policy.transcript_summarizer_threshold_tokens = 1;
    policy.transcript_summarizer_max_payload_tokens = 128;
    policy.transcript_summarizer_model = Some("cheap-test-model".to_owned());
    let breaker_policy = LlmCompactionBreakerPolicy::default();
    let prior_context = "low value repeated transcript context ".repeat(160);
    let current_prompt = "current prompt must remain";
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user(prior_context.clone()),
        ModelMessage::assistant(format!("assistant prior answer {prior_context}")),
        ModelMessage::user(current_prompt),
    ];
    let events = vec![
        transcript_event(
            session_id.clone(),
            1,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: prior_context.clone(),
            })?,
        )?,
        transcript_event(
            session_id.clone(),
            2,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text: format!("assistant prior answer {prior_context}"),
            })?,
        )?,
        transcript_event(
            session_id.clone(),
            3,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: current_prompt.to_owned(),
            })?,
        )?,
    ];

    let outcome = zen_agent_app::run_transcript_llm_autocompact_stage_for_test(
        messages.clone(),
        session_id.clone(),
        events.clone(),
        &store,
        &summarizer,
        policy,
        breaker_policy,
        Some("stub".to_owned()),
        Some("cheap-test-model".to_owned()),
    )
    .await?;

    assert_eq!(
        outcome.stage.as_deref(),
        Some(zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT)
    );
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::InPlaceMutate
    );
    assert!(
        outcome.apply_metadata.effective_units_after
            < outcome.apply_metadata.effective_units_before
    );
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("LLM COMPACTION CHECKPOINT")));
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains(current_prompt)));
    assert!(events.iter().any(|event| event
        .payload_json
        .contains("low value repeated transcript context")));

    let latest = store
        .get_latest_llm_compaction_attempt(&session_id)
        .await?
        .expect("latest attempt");
    assert_eq!(latest.layer, CompressionLayer::PromptReplay);
    assert_eq!(latest.result_state, LlmCompactionAttemptState::Succeeded);
    Ok(())
}

#[tokio::test]
async fn transcript_llm_autocompact_pipeline_skips_range_already_covered_by_deterministic(
) -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url(
        "m3-transcript-pipeline-after-deterministic",
    ))
    .await?;
    let session_id = SessionId(Uuid::new_v4());
    create_session_for_compaction_test(&store, session_id.clone()).await?;
    let summarizer = zen_agent_app::StubLlmCompactionSummarizer::new(
        "LLM COMPACTION CHECKPOINT\n- pipeline transcript summary",
    );
    let prior_context = "pipeline repeated transcript context ".repeat(180);
    let current_prompt = "current prompt must remain";
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user(prior_context.clone()),
        ModelMessage::assistant(format!("assistant prior answer {prior_context}")),
        ModelMessage::user(current_prompt),
    ];
    let events = vec![
        (
            "UserPromptSubmitted",
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: prior_context.clone(),
            })?,
        ),
        (
            "AssistantTurnCompleted",
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text: format!("assistant prior answer {prior_context}"),
            })?,
        ),
        (
            "UserPromptSubmitted",
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: current_prompt.to_owned(),
            })?,
        ),
    ];
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = false;
    policy.deterministic_autocompact_enabled = true;
    policy.transcript_llm_autocompact_enabled = true;
    policy.compaction_trigger_percent = 1;
    policy.transcript_summarizer_threshold_tokens = 1;
    policy.transcript_summarizer_max_payload_tokens = 128;
    policy.transcript_summarizer_model = Some("cheap-test-model".to_owned());

    let outcome = zen_agent_app::reduce_messages_with_transcript_llm_pipeline_for_test(
        messages,
        session_id.clone(),
        policy,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        95,
        100,
        events,
        &store,
        &summarizer,
        LlmCompactionBreakerPolicy::default(),
        Some("stub".to_owned()),
        Some("cheap-test-model".to_owned()),
    )
    .await?;

    assert_eq!(outcome.stage.as_deref(), Some("deterministic_autocompact"));
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::InPlaceMutate
    );
    assert!(
        outcome.apply_metadata.effective_units_after
            < outcome.apply_metadata.effective_units_before
    );
    assert!(!outcome
        .messages
        .iter()
        .any(|message| message.content.contains("LLM COMPACTION CHECKPOINT")));
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains(current_prompt)));
    assert!(store
        .get_latest_llm_compaction_attempt(&session_id)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn transcript_llm_autocompact_does_not_execute_composition_hot_path_when_pipeline_enabled(
) -> Result<()> {
    let model = CountingTranscriptSummarizerChatModel::default();
    let mut reduction = zen_agent_domain::ContextReductionPolicy::default();
    reduction.new_reduction_stages_enabled = true;
    reduction.deterministic_autocompact_enabled = false;
    reduction.transcript_llm_autocompact_enabled = true;
    reduction.compaction_trigger_percent = 1;
    reduction.hard_limit_percent = 100;
    reduction.transcript_summarizer_threshold_tokens = 1;
    reduction.transcript_summarizer_max_payload_tokens = 128;
    reduction.transcript_summarizer_model = Some("cheap-test-model".to_owned());

    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_context_reduction_policy(reduction)
        .build_app_with_chat_model(model.clone())
        .await?;
    let started = service.session().start_session().await?;

    for turn in 0..6 {
        service
            .session()
            .submit_prompt(
                started.session_id.clone(),
                format!(
                    "transcript pressure turn {turn} {}",
                    "low value transcript payload ".repeat(80)
                ),
            )
            .await?;
    }
    model.reset_summarizer_requests();

    service
        .session()
        .submit_prompt(started.session_id.clone(), "follow-up".to_owned())
        .await?;
    let diagnostics = service
        .session()
        .inspect_session(started.session_id, 0, 50)
        .await?;
    let context_stats = diagnostics.context_stats.expect("context stats");

    assert_eq!(
        model.summarizer_request_count(),
        1,
        "new-stage invocation must not execute both composition and pipeline transcript LLM"
    );
    assert_eq!(
        context_stats.last_reduction_stage,
        zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT
    );
    assert_eq!(
        context_stats.reduction_apply_mode,
        zen_agent_domain::ReductionApplyMode::InPlaceMutate.canonical_name()
    );
    Ok(())
}

#[test]
fn tool_projection_reload_default_off_preserves_v0_10_4_parity() -> Result<()> {
    let policy = zen_agent_domain::ContextReductionPolicy::default();
    let raw_tool_output = format!(
        "{{\"stdout\":\"{} default policy keeps raw prompt view unchanged\"}}",
        "raw-noise ".repeat(160)
    );
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("before tool"),
        ModelMessage::tool("tool-1", Some("shell".to_owned()), raw_tool_output.clone()),
        ModelMessage::user("current prompt must remain"),
    ];

    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        messages.clone(),
        policy,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        None,
        vec![],
        Some(95),
        vec![(
            "ToolCallCompleted",
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: "tool-1".to_owned(),
                task_id: "task-1".to_owned(),
                turn_id: String::new(),
                tool_name: "shell".to_owned(),
                outcome: "SUCCEEDED".to_owned(),
                output_json: raw_tool_output,
                output_projection_json: None,
            })?,
        )],
    )?;

    assert_eq!(outcome.messages, messages);
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::NoApply
    );
    assert_eq!(outcome.apply_metadata.apply_target, None);
    assert_eq!(outcome.apply_metadata.degraded_reason, None);
    assert!(!outcome
        .messages
        .iter()
        .any(|message| message.content.contains("TOOL PROJECTION")));
    assert_eq!(
        outcome.apply_metadata.effective_units_before,
        outcome.apply_metadata.effective_units_after
    );

    Ok(())
}

#[test]
fn microcompact_stage_mutates_in_flight_tool_messages() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;
    policy.compaction_trigger_percent = 60;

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
        messages.clone(),
        policy,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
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

    assert_eq!(
        outcome.outcome.canonical_name(),
        "microcompact_projection_updated"
    );
    assert_eq!(outcome.stage.as_deref(), Some("microcompact"));
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::InPlaceMutate
    );
    assert_eq!(
        outcome.apply_metadata.apply_target,
        Some(zen_agent_domain::ReductionApplyTarget::ToolCallId(
            "tool-1".to_owned()
        ))
    );
    assert_eq!(outcome.apply_metadata.applied_source_range, Some((1, 2)));
    assert!(outcome.apply_metadata.degraded_reason.is_none());
    assert!(
        outcome.apply_metadata.effective_units_after
            < outcome.apply_metadata.effective_units_before
    );
    assert_eq!(
        outcome.apply_metadata.effective_units_after,
        zen_agent_app::final_pressure_recheck_for_test(&outcome.messages)
    );
    assert_ne!(outcome.messages, messages);
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("MICROCOMPACT CHECKPOINT")));
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("current prompt must remain")));
    assert!(!outcome
        .messages
        .iter()
        .any(|message| message.content.contains(&"noise ".repeat(80))));
    Ok(())
}

#[test]
fn no_apply_metadata_preserves_original_messages_on_units_mismatch() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.compaction_trigger_percent = 60;

    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::tool("tool-1", Some("shell".to_owned()), "tiny"),
        ModelMessage::user("current prompt must remain"),
    ];
    let original_messages = messages.clone();
    let large_event_output = format!(
        "{{\"stdout\":\"{} repeated_tool_noise diagnostic diagnostic diagnostic\"}}",
        "noise ".repeat(400)
    );

    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        messages,
        policy,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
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
                    output_json: large_event_output.clone(),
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
                    output_json: large_event_output,
                    output_projection_json: None,
                })?,
            ),
        ],
    )?;

    assert_eq!(
        outcome.stage.as_deref(),
        Some(zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT)
    );
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::NoApply
    );
    assert!(outcome
        .skipped_stages
        .iter()
        .any(|stage| stage == "microcompact"));
    assert_eq!(outcome.messages, original_messages);
    assert_eq!(outcome.stats.bytes_freed, 0);
    Ok(())
}

#[test]
fn microcompact_message_range_fallback_replaces_only_tool_messages() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.compaction_trigger_percent = 60;

    let large_tool_output = format!(
        "{{\"stdout\":\"{} repeated_tool_noise diagnostic diagnostic diagnostic\"}}",
        "fallback_noise ".repeat(500)
    );
    let important_context = "important prior user context must survive fallback";
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user(important_context),
        ModelMessage::tool(
            "runtime-generated-id",
            Some("shell".to_owned()),
            large_tool_output.clone(),
        ),
        ModelMessage::user("current prompt must remain"),
    ];

    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        messages,
        policy,
        zen_agent_domain::ReductionInvocation::ToolLoopRecheck,
        None,
        vec![],
        Some(75),
        vec![
            (
                "ToolCallCompleted",
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: "unmatched-event-id-1".to_owned(),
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
                    tool_call_id: "unmatched-event-id-2".to_owned(),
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
        outcome.apply_metadata.apply_target,
        Some(zen_agent_domain::ReductionApplyTarget::MessageIndexRange { start: 2, end: 3 })
    );
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains(important_context)));
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("current prompt must remain")));
    Ok(())
}

#[test]
fn deterministic_autocompact_stage_reduces_transcript_head() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;
    policy.compaction_trigger_percent = 60;

    let large_head = format!(
        "current_task_goal: finish m2. completed_steps: {}",
        "prior detail ".repeat(600)
    );
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user(large_head.clone()),
        ModelMessage::assistant("completed_steps: established prior facts"),
        ModelMessage::user("current prompt must remain"),
    ];

    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        messages.clone(),
        policy,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        None,
        vec![],
        Some(85),
        vec![
            (
                "UserPromptSubmitted",
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: String::new(),
                    prompt_text: large_head,
                })?,
            ),
            (
                "AssistantTurnCompleted",
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: String::new(),
                    turn_id: String::new(),
                    assistant_text: "completed_steps: established prior facts".to_owned(),
                })?,
            ),
        ],
    )?;

    assert_eq!(
        outcome.outcome.canonical_name(),
        "deterministic_compaction_applied"
    );
    assert_eq!(outcome.stage.as_deref(), Some("deterministic_autocompact"));
    assert_eq!(
        outcome.apply_metadata.apply_mode,
        zen_agent_domain::ReductionApplyMode::InPlaceMutate
    );
    assert_eq!(
        outcome.apply_metadata.apply_target,
        Some(zen_agent_domain::ReductionApplyTarget::MessageIndexRange { start: 1, end: 3 })
    );
    assert_eq!(outcome.apply_metadata.applied_source_range, Some((1, 2)));
    assert!(
        outcome.apply_metadata.effective_units_after
            < outcome.apply_metadata.effective_units_before
    );
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("SESSION MEMORY CHECKPOINT")));
    assert!(outcome
        .messages
        .iter()
        .any(|message| message.content.contains("current prompt must remain")));
    assert!(!outcome
        .messages
        .iter()
        .any(|message| message.content.contains(&"prior detail ".repeat(80))));
    Ok(())
}

#[test]
fn final_pressure_recheck_updates_trace_after_apply() -> Result<()> {
    let original_messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("large context ".repeat(200)),
    ];
    let applied_messages = vec![ModelMessage::system("system"), ModelMessage::user("small")];
    let mut trace = zen_agent_app::build_prompt_pressure_trace_for_messages_for_test(
        &original_messages,
        zen_agent_app::PromptPressureInputForTest::default(),
    );

    let after = zen_agent_app::final_pressure_recheck_trace_for_test(&mut trace, &applied_messages);

    assert_eq!(
        after,
        zen_agent_app::final_pressure_recheck_for_test(&applied_messages)
    );
    assert_eq!(trace.used_context_units, after);
    assert!(
        trace.used_context_units
            < zen_agent_app::final_pressure_recheck_for_test(&original_messages)
    );
    Ok(())
}

#[test]
fn production_pipeline_respects_replay_baseline_without_fallback_compaction() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;
    policy.compaction_trigger_percent = 60;

    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        vec![zen_agent_domain::ModelMessage::user(
            "call-time compaction candidate",
        )],
        policy,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        None,
        vec![(1, 2)],
        Some(85),
        vec![
            (
                "UserPromptSubmitted",
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: String::new(),
                    prompt_text: "current_task_goal: finish replay guard".to_owned(),
                })?,
            ),
            (
                "AssistantTurnCompleted",
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: String::new(),
                    turn_id: String::new(),
                    assistant_text: "completed_steps: compacted already".to_owned(),
                })?,
            ),
        ],
    )?;

    assert_eq!(outcome.outcome, zen_agent_domain::ReductionOutcome::NoOp);
    assert_eq!(
        outcome.stage.as_deref(),
        Some(zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT)
    );
    assert_eq!(outcome.stats.bytes_freed, 0);
    Ok(())
}

#[test]
fn production_context_hard_limit_with_disabled_compaction_returns_context_exhausted() {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.hard_limit_percent = 90;
    let session_id = zen_agent_domain::SessionId(uuid::Uuid::from_u128(0x103));
    let now = time::OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    let mut guard_state = zen_agent_domain::ContextGuardState::new(session_id, now);
    guard_state.compaction_disabled = true;

    let outcome = zen_agent_app::reduce_messages_with_production_context_for_test(
        vec![zen_agent_domain::ModelMessage::user("too much context")],
        policy,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        Some(guard_state),
        vec![],
        Some(95),
    )
    .expect("hard limit fixture should reduce");

    assert_eq!(
        outcome.outcome,
        zen_agent_domain::ReductionOutcome::ContextExhausted {
            utilization_pct: 95,
            reason: "compaction_disabled_hard_limit".to_owned(),
        }
    );
    assert_eq!(outcome.stats.bytes_freed, 0);
}

#[test]
fn reduction_recheck_compares_percent_to_percent() {
    assert_eq!(zen_agent_domain::utilization_percent(80, 1_000), 8);

    let source = include_str!("../src/session/reduction/pipeline.rs");
    let legacy_units_percent_comparison = [
        "if rechecked_units < u32::from(",
        "input.policy.compaction_trigger_percent)",
    ]
    .concat();
    assert!(!source.contains(&legacy_units_percent_comparison));
    assert!(source.contains("utilization_percent(state.current_estimated_input_units, max_units)"));
    assert!(source.contains("< input.policy.compaction_trigger_percent"));
}

mod provider_accounting {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use zen_agent_app::{
        ApplyLlmCompactionInput, CompactionSummarizerRequest, LlmCompactionSummarizer,
        OwnedChatModelLlmCompactionSummarizer,
    };
    use zen_agent_domain::{LlmCompactionValidationFailure, UserId};
    use zen_agent_ports::{ChatCompletionWithUsage, ModelAttemptContext, NormalizedProviderUsage};

    #[derive(Default)]
    struct Model {
        cap: AtomicU32,
        output_limit: Option<u32>,
        limit_queries: Mutex<Vec<Option<u32>>>,
        window: Option<u32>,
        model: Option<&'static str>,
        answer: Option<&'static str>,
    }

    #[async_trait]
    impl ChatModelPort for Model {
        fn effective_output_limit(
            &self,
            fallback: Option<usize>,
            requested: Option<u32>,
        ) -> Result<Option<u32>> {
            assert!(fallback.is_none());
            self.limit_queries.lock().unwrap().push(requested);
            Ok(requested.into_iter().chain(self.output_limit).min())
        }

        fn max_context_units(&self) -> Option<u32> {
            self.window
        }

        fn model_label(&self) -> String {
            self.model.unwrap_or("configured").into()
        }

        fn supports_bounded_attempts(&self) -> bool {
            true
        }

        async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
            anyhow::bail!("missing output limit")
        }

        async fn complete_bounded_attempt(
            &self,
            request: ChatCompletionRequest,
            attempt: &ModelAttemptContext,
            max_output_tokens: u32,
        ) -> Result<ChatCompletionWithUsage> {
            assert_eq!(attempt.token_owner, Some(UserId::local_single_user()));
            assert!(request.tools.is_empty());
            assert!(request
                .messages
                .last()
                .unwrap()
                .content
                .contains(&format!("max_output_units={max_output_tokens}\n")));
            assert_eq!(self.cap.swap(max_output_tokens, Ordering::SeqCst), 0);
            Ok(ChatCompletionWithUsage {
                completion: ChatCompletionResult {
                    outcome: ChatCompletionOutcome::FinalAssistantMessage {
                        assistant_message: ModelMessage::assistant(
                            self.answer.unwrap_or("retained"),
                        ),
                    },
                },
                usage: Some(NormalizedProviderUsage {
                    input_tokens: Some(243),
                    output_tokens: Some(3),
                    total_tokens: Some(246),
                }),
            })
        }
    }

    #[tokio::test]
    async fn auxiliary_summary_honors_limits_and_uses_provider_accounting() -> Result<()> {
        let model = Arc::new(Model {
            output_limit: Some(16),
            ..Default::default()
        });
        let summarizer = OwnedChatModelLlmCompactionSummarizer::for_owner(
            model.clone(),
            UserId::local_single_user(),
        );
        let mut request = CompactionSummarizerRequest {
            layer: CompressionLayer::ReactiveRetryCompaction,
            source_sequence_start: 1,
            source_sequence_end: 2,
            source_summaries: vec!["earlier event".into()],
            retention_policy: "keep task".into(),
            dropped_policy: "omit noise".into(),
            max_input_units: 64,
            max_output_units: 32,
            provider_label: None,
            model_label: None,
        };

        assert!(summarizer.summarize(request.clone()).await.is_err());
        assert_eq!(model.cap.load(Ordering::SeqCst), 0);
        request.max_input_units = 1024;
        let result = summarizer.summarize(request).await?;
        assert_eq!(model.cap.load(Ordering::SeqCst), 16);
        assert_eq!((result.input_units, result.output_units), (243, 3));
        assert_eq!(result.provider_label.as_deref(), Some("configured"));
        assert_eq!(result.summary_text, "retained");
        Ok(())
    }

    #[tokio::test]
    async fn auxiliary_preflight_and_rejection_account_for_sent_requests_only() -> Result<()> {
        let store = SqliteRuntimeStateStore::connect("sqlite::memory:").await?;
        let policy = LlmCompactionPolicy {
            enabled: true,
            mode: LlmCompactionMode::LlmAssisted,
            ..Default::default()
        };
        let mut evidence = Vec::new();
        for (window, retention, model, answer) in [
            (Some(128), "keep", "small", "unused"),
            (None, "password=fixture", "private", "unused"),
            (None, "keep", "bound", "api_key=fixture"),
            // The smaller provider cap fits this window. The policy's 32 would not.
            (Some(240), "keep", "task-runner", "retained"),
        ] {
            let id = SessionId(Uuid::new_v4());
            create_session_for_compaction_test(&store, id.clone()).await?;
            let provider = Arc::new(Model {
                window,
                output_limit: Some(16),
                model: Some(model),
                answer: Some(answer),
                ..Default::default()
            });
            let summarizer = OwnedChatModelLlmCompactionSummarizer::for_owner(
                provider.clone(),
                UserId::local_single_user(),
            );
            let mut request = summarizer_request_for_test();
            request.retention_policy = retention.into();
            request.model_label = None;
            request.max_output_units = 32;
            let output = zen_agent_app::apply_llm_compaction_summary_for_test(
                &store,
                &summarizer,
                ApplyLlmCompactionInput {
                    session_id: id.clone(),
                    decision_layer: request.layer,
                    checkpoint_id: None,
                    deterministic_summary_text: "local".into(),
                    summarizer_request: request,
                    policy: &policy,
                    breaker_policy: &LlmCompactionBreakerPolicy::default(),
                    provider_label: None,
                    model_label: None,
                    now: OffsetDateTime::now_utc(),
                },
            )
            .await;
            let attempt = store.get_latest_llm_compaction_attempt(&id).await?;
            // Only an admitted send confirms the frozen 16 after planning with 32.
            let expected: &[Option<u32>] = if provider.cap.load(Ordering::SeqCst) == 0 {
                &[Some(32)]
            } else {
                &[Some(32), Some(16)]
            };
            assert_eq!(*provider.limit_queries.lock().unwrap(), expected);
            evidence.push((
                output.is_ok(),
                provider.cap.load(Ordering::SeqCst),
                store.get_llm_compaction_breaker(&id).await?.is_some(),
                attempt.map(|a| {
                    (
                        a.input_units,
                        a.output_units,
                        a.model_label,
                        a.validation_failure,
                    )
                }),
            ));
        }
        assert_eq!(
            evidence,
            [
                (true, 0, false, None),
                (true, 0, false, None),
                (
                    true,
                    16,
                    true,
                    Some((
                        243,
                        3,
                        Some("bound".into()),
                        Some(LlmCompactionValidationFailure::UnsafeSecretLikeOutput)
                    ))
                ),
                (true, 16, true, Some((243, 3, None, None))),
            ]
        );
        Ok(())
    }
}
