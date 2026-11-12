use anyhow::{Context, Result};
use async_trait::async_trait;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::{BuiltinToolOutputCompactor, SqliteRuntimeStateStore, StubChatModel};
use zen_agent_core::ContextCompressionPolicy;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ChatCompletionOutcome, ChatCompletionRequest,
    ChatCompletionResult, CompactionCheckpointRecord, CompressionLayer, FrontierRuntimeMode,
    LlmCompactionAttemptRecord, LlmCompactionAttemptState, LlmCompactionBreakerPolicy,
    LlmCompactionBreakerReason, LlmCompactionBreakerRecord, LlmCompactionBreakerState,
    LlmCompactionMode, LlmCompactionPolicy, MemoryDepositionCandidate, MemoryDepositionKind,
    MemoryDepositionPolicy, MemoryDepositionSource, MemoryDepositionState, MemoryId, MemoryScope,
    ModelMessage, NormalizedProviderError, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord,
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

#[test]
fn prompt_sections_keep_projection_and_recovery_evidence_order() {
    let rendered = zen_agent_app::compose_projection_sections_for_test(
        "COMPRESSED CONTEXT\nsummary",
        "checkpoint summary",
    );

    let compression = rendered
        .find("COMPRESSED CONTEXT")
        .expect("compression section");
    let checkpoint = rendered
        .find("COMPRESSION CHECKPOINT CONTEXT")
        .expect("checkpoint section");
    let policy = rendered
        .find("SELF-IMPROVEMENT POLICY")
        .expect("policy section");
    let recovery = rendered.find("RECOVERY INPUTS").expect("recovery section");
    assert!(compression < checkpoint && checkpoint < policy && policy < recovery);
}

#[test]
fn prompt_section_metadata_classifies_truth_projection_and_evidence() {
    let metadata = zen_agent_app::compose_prompt_section_metadata_for_test();
    let class_of = |kind: &str| {
        metadata
            .iter()
            .find(|item| item.kind == kind)
            .map(|item| item.evidence_class.as_str())
            .unwrap_or_else(|| panic!("missing section {kind}"))
    };

    assert_eq!(class_of("workspace"), "instruction");
    assert_eq!(class_of("memory"), "source_record");
    assert_eq!(class_of("compression"), "prompt_projection");
    assert_eq!(class_of("checkpoint"), "audit_evidence");
    assert_eq!(class_of("recovery"), "audit_evidence");
}

#[test]
fn projection_and_recovery_sections_redact_raw_secret_like_values() {
    let rendered = zen_agent_app::compose_projection_sections_for_test(
        "COMPRESSED CONTEXT sk-live-m3-secret token=m3-secret-value",
        "checkpoint api_key=m3-secret-value secret=m3-secret-value",
    );

    for value in [
        "sk-live-m3-secret",
        "api_key=m3-secret-value",
        "token=m3-secret-value",
        "secret=m3-secret-value",
    ] {
        assert!(!rendered.contains(value));
    }
    assert!(rendered.contains("[REDACTED]"));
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

#[test]
fn compaction_summarizer_request_validates_source_range_and_unit_budget() -> Result<()> {
    let request = zen_agent_app::CompactionSummarizerRequest {
        layer: zen_agent_domain::CompressionLayer::Microcompact,
        source_sequence_start: 2,
        source_sequence_end: 8,
        source_summaries: vec!["tool output was truncated".to_owned()],
        retention_policy: "retain_tool_outcomes_and_compaction_evidence".to_owned(),
        dropped_policy: "drop_repeated_tool_noise".to_owned(),
        max_input_units: 4096,
        max_output_units: 1024,
        provider_label: None,
        model_label: None,
    };
    request.validate().expect("valid request");

    let mut invalid_range = request.clone();
    invalid_range.source_sequence_end = 1;
    assert!(invalid_range
        .validate()
        .expect_err("range should fail")
        .to_string()
        .contains("source_sequence_end"));

    let mut invalid_units = request;
    invalid_units.max_output_units = invalid_units.max_input_units;
    assert!(invalid_units
        .validate()
        .expect_err("unit budget should fail")
        .to_string()
        .contains("max_output_units"));
    Ok(())
}

#[test]
fn compaction_summarizer_result_rejects_empty_oversize_secret_and_tool_call_outputs() {
    let valid = zen_agent_app::CompactionSummarizerResult {
        mode: zen_agent_domain::LlmCompactionMode::LlmAssisted,
        attempt_state: zen_agent_domain::LlmCompactionAttemptState::Succeeded,
        summary_text: "LLM COMPACTION CHECKPOINT\n- retained bounded facts".to_owned(),
        retained_fact_count: 2,
        dropped_noise_count: 3,
        input_units: 1000,
        output_units: 120,
        provider_label: Some("stub".to_owned()),
        model_label: Some("stub-model".to_owned()),
        fallback_reason: None,
        validation_failure: None,
        requested_tool_call: false,
    };
    valid.validate(200).expect("valid result");

    let mut empty = valid.clone();
    empty.summary_text.clear();
    assert_eq!(
        empty.validate(200).expect_err("empty summary").as_str(),
        "empty_summary"
    );

    let mut oversize = valid.clone();
    oversize.output_units = 201;
    assert_eq!(
        oversize.validate(200).expect_err("oversize").as_str(),
        "output_oversize"
    );

    let mut secret = valid.clone();
    secret.summary_text = "api_key=secret-value".to_owned();
    assert_eq!(
        secret.validate(200).expect_err("secret").as_str(),
        "unsafe_secret_like_output"
    );

    let mut tool = valid;
    tool.requested_tool_call = true;
    assert_eq!(
        tool.validate(200).expect_err("tool call").as_str(),
        "tool_call_requested"
    );
}

#[test]
fn deterministic_compaction_summarizer_returns_bounded_fallback_result() -> Result<()> {
    let request = summarizer_request_for_test();
    let result = zen_agent_app::deterministic_compaction_summary_for_test(&request)?;

    assert_eq!(result.mode.as_str(), "deterministic");
    assert_eq!(result.attempt_state.as_str(), "succeeded");
    assert!(result
        .summary_text
        .contains("DETERMINISTIC COMPACTION CHECKPOINT"));
    assert!(result.summary_text.contains("retention_policy="));
    assert!(result.output_units <= request.max_output_units);
    assert_eq!(result.provider_label, None);
    assert_eq!(result.model_label, None);
    result
        .validate(request.max_output_units)
        .expect("deterministic summary should validate");
    Ok(())
}

#[test]
fn tool_result_tiers_budget_rules_markdown_and_truncate_are_deterministic() -> Result<()> {
    let small = zen_agent_app::reduce_tool_output_projection_for_test(
        "native.echo",
        r#"{"text":"short"}"#,
        zen_agent_domain::ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 1024,
            ..zen_agent_domain::ContextReductionPolicy::default()
        },
    )?;
    assert_eq!(small.tier, "inline_budget");
    assert_eq!(small.bytes_freed, 0);
    assert!(small.projected_output_json.contains("short"));

    let rule = zen_agent_app::reduce_tool_output_projection_for_test(
        "native.shell.run",
        &serde_json::json!({
            "exit_code": 0,
            "stdout": "cargo test\nrunning 1 test\ntest result: ok. 1 passed; 0 failed",
            "stderr": "",
            "stdout_truncated": false,
            "stderr_truncated": false
        })
        .to_string(),
        zen_agent_domain::ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 16,
            deterministic_tool_rules_enabled: true,
            ..zen_agent_domain::ContextReductionPolicy::default()
        },
    )?;
    assert_eq!(rule.tier, "rule_compaction");
    assert!(rule.bytes_freed > 0);
    assert!(rule.projected_output_json.contains("cargo_test"));

    let markdown = zen_agent_app::reduce_tool_output_projection_for_test(
        "native.echo",
        r#"{"title":"Done","items":["alpha","beta"]}"#,
        zen_agent_domain::ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 16,
            prefer_markdown_tool_output: true,
            ..zen_agent_domain::ContextReductionPolicy::default()
        },
    )?;
    assert_eq!(markdown.tier, "markdown_projection");
    assert!(markdown
        .projected_output_json
        .contains("markdown_projection"));
    assert!(markdown.projected_output_json.contains("Done"));

    let truncated = zen_agent_app::reduce_tool_output_projection_for_test(
        "native.echo",
        &serde_json::json!({ "text": "x".repeat(512) }).to_string(),
        zen_agent_domain::ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 32,
            ..zen_agent_domain::ContextReductionPolicy::default()
        },
    )?;
    assert_eq!(truncated.tier, "hard_truncate");
    assert!(truncated.bytes_freed > 0);
    assert!(truncated
        .projected_output_json
        .contains("tool_result_hard_truncated"));
    Ok(())
}

#[test]
fn tool_result_hard_truncate_projection_redacts_secret_like_prefix() -> Result<()> {
    let outcome = zen_agent_app::reduce_tool_output_projection_for_test(
        "native.echo",
        &serde_json::json!({
            "text": "api_key=raw-m2-secret token=raw-m2-token ".repeat(20)
        })
        .to_string(),
        zen_agent_domain::ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 64,
            ..zen_agent_domain::ContextReductionPolicy::default()
        },
    )?;

    assert_eq!(outcome.tier, "hard_truncate");
    assert!(!outcome.projected_output_json.contains("raw-m2-secret"));
    assert!(!outcome.projected_output_json.contains("raw-m2-token"));
    assert!(!outcome.projected_output_json.contains("api_key="));
    assert!(!outcome.projected_output_json.contains("token="));
    assert!(outcome.projected_output_json.contains("[REDACTED]"));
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

#[test]
fn llm_tool_summarizer_is_not_executable_in_m2() -> Result<()> {
    let outcome = zen_agent_app::reduce_tool_output_projection_for_test(
        "native.echo",
        &serde_json::json!({ "text": "x".repeat(512) }).to_string(),
        zen_agent_domain::ContextReductionPolicy {
            new_reduction_stages_enabled: true,
            tool_result_budget_bytes: 32,
            tool_llm_summarizer_enabled: true,
            tool_summarizer_model: Some("stub-llm".to_owned()),
            ..zen_agent_domain::ContextReductionPolicy::default()
        },
    )?;

    assert_ne!(outcome.tier, "llm_tool_summarizer");
    assert!(matches!(
        outcome.tier.as_str(),
        "hard_truncate" | "rule_compaction" | "markdown_projection" | "inline_budget"
    ));
    assert!(!outcome.projected_output_json.contains("stub-llm"));
    Ok(())
}

#[test]
fn guard_disables_compaction_after_three_failures() -> Result<()> {
    let session_id = zen_agent_domain::SessionId(Uuid::from_u128(0x401));
    let policy = zen_agent_domain::ContextReductionPolicy {
        max_consecutive_compaction_failures: 3,
        hard_limit_percent: 90,
        ..zen_agent_domain::ContextReductionPolicy::default()
    };

    let outcome = zen_agent_app::apply_context_guard_failures_for_test(
        session_id.clone(),
        policy,
        [72_u8, 81, 93],
    )?;

    assert!(outcome.compaction_disabled);
    assert_eq!(outcome.consecutive_compaction_failures, 3);
    assert_eq!(outcome.last_utilization_pct, Some(93));
    assert_eq!(outcome.breaker_state, "open");
    assert_eq!(
        outcome.breaker_reason.as_deref(),
        Some("consecutive_failures")
    );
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

#[test]
fn stub_llm_compaction_summarizer_returns_provider_evidence_when_enabled() -> Result<()> {
    let request = summarizer_request_for_test();
    let result = zen_agent_app::stub_llm_compaction_summary_for_test(
        &request,
        "LLM COMPACTION CHECKPOINT\n- retained decision facts",
    )?;

    assert_eq!(result.mode.as_str(), "llm_assisted");
    assert_eq!(result.attempt_state.as_str(), "succeeded");
    assert_eq!(result.provider_label.as_deref(), Some("stub"));
    assert_eq!(result.model_label.as_deref(), Some("stub-llm-compactor"));
    assert!(result.summary_text.contains("LLM COMPACTION CHECKPOINT"));
    result
        .validate(request.max_output_units)
        .expect("stub LLM summary should validate");
    Ok(())
}

#[test]
fn stub_llm_compaction_summarizer_falls_back_to_deterministic_on_invalid_output() -> Result<()> {
    let request = summarizer_request_for_test();
    let result =
        zen_agent_app::stub_llm_compaction_summary_for_test(&request, "secret=raw-secret-value")?;

    assert_eq!(result.mode.as_str(), "fallback");
    assert_eq!(result.attempt_state.as_str(), "fell_back");
    assert_eq!(
        result
            .validation_failure
            .expect("validation failure")
            .as_str(),
        "unsafe_secret_like_output"
    );
    assert_eq!(
        result.fallback_reason.as_deref(),
        Some("unsafe_secret_like_output")
    );
    assert!(result
        .summary_text
        .contains("DETERMINISTIC COMPACTION CHECKPOINT"));
    Ok(())
}

#[test]
fn llm_compaction_breaker_skips_disabled_and_open_attempts() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    let disabled = zen_agent_app::plan_llm_compaction_attempt_for_test(
        &LlmCompactionPolicy::default(),
        &LlmCompactionBreakerPolicy::default(),
        None,
        session_id.clone(),
        now,
    )?;
    assert_eq!(disabled.disposition.as_str(), "skip_disabled");
    assert_eq!(
        disabled.breaker.state,
        LlmCompactionBreakerState::OperatorDisabled
    );

    let mut enabled_policy = LlmCompactionPolicy::default();
    enabled_policy.enabled = true;
    enabled_policy.mode = LlmCompactionMode::LlmAssisted;
    let mut open = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
    open.state = LlmCompactionBreakerState::Open;
    open.reason = Some(LlmCompactionBreakerReason::ConsecutiveFailures);
    open.opened_at = Some(now);
    open.consecutive_failures = 3;
    let plan = zen_agent_app::plan_llm_compaction_attempt_for_test(
        &enabled_policy,
        &LlmCompactionBreakerPolicy::default(),
        Some(&open),
        session_id,
        now + Duration::seconds(30),
    )?;
    assert_eq!(plan.disposition.as_str(), "skip_open");
    let calls = AtomicUsize::new(0);
    let result = zen_agent_app::run_planned_llm_compaction_attempt_for_test(&plan, || {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, anyhow::Error>("unexpected")
    })?;
    assert_eq!(result, None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[test]
fn llm_compaction_breaker_opens_after_consecutive_transient_failures() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    let policy = LlmCompactionBreakerPolicy {
        failure_threshold: 2,
        ..LlmCompactionBreakerPolicy::default()
    };
    let current = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
    let first = breaker_attempt(
        session_id.clone(),
        LlmCompactionAttemptState::FellBack,
        Some(LlmCompactionBreakerReason::ProviderTimeout),
    )?;
    let after_first =
        zen_agent_app::apply_llm_compaction_attempt_for_test(&policy, &current, &first, now)?;
    assert_eq!(after_first.state, LlmCompactionBreakerState::Closed);
    assert_eq!(after_first.consecutive_failures, 1);

    let second = breaker_attempt(
        session_id,
        LlmCompactionAttemptState::FellBack,
        Some(LlmCompactionBreakerReason::ProviderUnavailable),
    )?;
    let opened = zen_agent_app::apply_llm_compaction_attempt_for_test(
        &policy,
        &after_first,
        &second,
        now + Duration::seconds(1),
    )?;
    assert_eq!(opened.state, LlmCompactionBreakerState::Open);
    assert_eq!(
        opened.reason,
        Some(LlmCompactionBreakerReason::ConsecutiveFailures)
    );
    assert_eq!(opened.consecutive_failures, 2);
    Ok(())
}

#[test]
fn llm_compaction_breaker_half_open_probe_closes_on_success_and_reopens_on_failure() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    let mut enabled_policy = LlmCompactionPolicy::default();
    enabled_policy.enabled = true;
    enabled_policy.mode = LlmCompactionMode::LlmAssisted;
    let breaker_policy = LlmCompactionBreakerPolicy::default();
    let mut open = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
    open.state = LlmCompactionBreakerState::Open;
    open.reason = Some(LlmCompactionBreakerReason::ProviderUnavailable);
    open.opened_at = Some(now);
    open.consecutive_failures = 3;

    let probe = zen_agent_app::plan_llm_compaction_attempt_for_test(
        &enabled_policy,
        &breaker_policy,
        Some(&open),
        session_id.clone(),
        now + Duration::seconds(61),
    )?;
    assert_eq!(probe.disposition.as_str(), "probe_half_open");
    assert_eq!(probe.breaker.state, LlmCompactionBreakerState::HalfOpen);

    let success = breaker_attempt(
        session_id.clone(),
        LlmCompactionAttemptState::Succeeded,
        None,
    )?;
    let closed = zen_agent_app::apply_llm_compaction_attempt_for_test(
        &breaker_policy,
        &probe.breaker,
        &success,
        now + Duration::seconds(62),
    )?;
    assert_eq!(closed.state, LlmCompactionBreakerState::Closed);
    assert_eq!(closed.consecutive_failures, 0);

    let failure = breaker_attempt(
        session_id,
        LlmCompactionAttemptState::FellBack,
        Some(LlmCompactionBreakerReason::ProviderTimeout),
    )?;
    let reopened = zen_agent_app::apply_llm_compaction_attempt_for_test(
        &breaker_policy,
        &probe.breaker,
        &failure,
        now + Duration::seconds(63),
    )?;
    assert_eq!(reopened.state, LlmCompactionBreakerState::Open);
    assert_eq!(
        reopened.reason,
        Some(LlmCompactionBreakerReason::ProviderTimeout)
    );
    Ok(())
}

#[test]
fn llm_compaction_breaker_opens_immediately_for_unsafe_and_cost_failures() -> Result<()> {
    let session_id = SessionId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();
    let current = LlmCompactionBreakerRecord::new(session_id.clone(), true, now);
    for reason in [
        LlmCompactionBreakerReason::ProviderAuthFailed,
        LlmCompactionBreakerReason::ProviderPromptTooLong,
        LlmCompactionBreakerReason::UnsafeOutput,
        LlmCompactionBreakerReason::OutputOversize,
        LlmCompactionBreakerReason::CostOverrun,
    ] {
        let attempt = breaker_attempt(
            session_id.clone(),
            LlmCompactionAttemptState::FellBack,
            Some(reason),
        )?;
        let opened = zen_agent_app::apply_llm_compaction_attempt_for_test(
            &LlmCompactionBreakerPolicy::default(),
            &current,
            &attempt,
            now,
        )?;
        assert_eq!(opened.state, LlmCompactionBreakerState::Open);
        assert_eq!(opened.reason, Some(reason));
    }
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
async fn enabled_llm_compaction_uses_stub_summary_for_reactive_retry() -> Result<()> {
    let db_url = temp_sqlite_database_url("m3-reactive-retry-llm-compaction");
    let model = PromptTooLongThenSuccessChatModel::default();
    let mut policy = LlmCompactionPolicy::default();
    policy.enabled = true;
    policy.mode = LlmCompactionMode::LlmAssisted;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_database_url(&db_url)
        .with_workspace_root(unique_workspace("m3-reactive-retry-llm-compaction")?)
        .build_app_with_chat_model(model.clone())
        .await?
        .with_llm_compaction_policy_for_test(policy);
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(started.session_id.clone(), "trigger retry".to_owned())
        .await?;

    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    let retry_system = system_prompt(&requests[1].messages);
    assert!(retry_system.contains("LLM COMPACTION CHECKPOINT"));
    assert!(retry_system.contains("reactive_retry_compaction"));
    let diagnostics = service
        .session()
        .inspect_session(started.session_id.clone(), 0, 20)
        .await?;
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_layer.as_deref(),
        Some("reactive_retry_compaction")
    );
    assert_eq!(
        diagnostics.latest_llm_compaction_attempt_state.as_deref(),
        Some("succeeded")
    );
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

#[test]
fn microcompact_workflow_summarizes_repeated_tool_noise_with_source_range() -> Result<()> {
    let events = repeated_tool_noise_events_for_test()?;
    let decision = zen_agent_app::build_microcompact_decision_for_test(&events)?
        .expect("microcompact decision");

    assert_eq!(decision.layer.as_str(), "microcompact");
    assert_eq!(decision.source_sequence_start, 2);
    assert_eq!(decision.source_sequence_end, 7);
    assert!(decision.summary_text.contains("MICROCOMPACT CHECKPOINT"));
    assert!(decision.summary_text.contains("repeated_tool_noise"));
    assert!(decision.input_bytes > decision.output_bytes);
    assert!(decision.input_units > decision.output_units);
    assert!(decision.retained_fact_count >= 1);
    assert!(decision.dropped_noise_count >= 1);
    Ok(())
}

#[test]
fn session_checkpoint_workflow_extracts_task_facts_without_profile_write() -> Result<()> {
    let events = task_fact_events_for_test()?;
    let decision = zen_agent_app::build_session_memory_checkpoint_decision_for_test(&events)?
        .expect("session checkpoint decision");

    assert_eq!(decision.layer.as_str(), "session_memory_checkpoint");
    assert!(decision.summary_text.contains("SESSION MEMORY CHECKPOINT"));
    assert!(decision.summary_text.contains("current_task_goal"));
    assert!(decision.summary_text.contains("completed_steps"));
    assert_eq!(
        decision.retention_policy,
        "retain_task_facts_constraints_decisions"
    );
    assert_eq!(decision.dropped_policy, "drop_repeated_low_fact_context");
    Ok(())
}

#[test]
fn reactive_retry_decision_uses_latest_checkpoint_and_bounds_units() -> Result<()> {
    let checkpoint = zen_agent_app::checkpoint_record_from_decision_for_test(
        SessionId(Uuid::new_v4()),
        &reactive_retry_source_decision_for_test(),
        Some("projection-1".to_owned()),
    )?;

    let decision = zen_agent_app::build_reactive_retry_compaction_decision_for_test(
        "task-1",
        "maximum context length exceeded",
        Some(&checkpoint),
        9000,
        4200,
    )?;

    assert_eq!(decision.layer.as_str(), "reactive_retry_compaction");
    assert_eq!(decision.attempt_no, 1);
    assert_eq!(decision.result_state, "prepared");
    assert!(decision.input_units_before > decision.input_units_after);
    assert!(decision.summary_text.contains("REACTIVE RETRY COMPACTION"));
    assert!(!decision.summary_text.contains("raw transcript"));
    Ok(())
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

fn breaker_attempt(
    session_id: SessionId,
    result_state: LlmCompactionAttemptState,
    breaker_reason: Option<LlmCompactionBreakerReason>,
) -> Result<LlmCompactionAttemptRecord> {
    LlmCompactionAttemptRecord::new(
        session_id,
        CompressionLayer::Microcompact,
        if result_state == LlmCompactionAttemptState::Succeeded {
            LlmCompactionMode::LlmAssisted
        } else {
            LlmCompactionMode::Fallback
        },
        Some("stub".to_owned()),
        Some("stub-model".to_owned()),
        1000,
        100,
        result_state,
        breaker_reason.map(|reason| reason.as_str().to_owned()),
        None,
        breaker_reason,
        None,
        None,
    )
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
        if call_index == 0 {
            return Err(NormalizedProviderError::prompt_too_long(
                "maximum context length exceeded",
            )
            .into());
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("retry succeeded"),
            },
        })
    }

    fn provider_label(&self) -> String {
        "stub".to_owned()
    }

    fn model_label(&self) -> String {
        "stub-retry-model".to_owned()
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

fn repeated_tool_noise_events_for_test() -> Result<Vec<RuntimeEventRecord>> {
    let session_id = SessionId(Uuid::new_v4());
    let mut events = vec![runtime_event(
        &session_id,
        1,
        RuntimeEventKind::SessionStarted,
        "{}".to_owned(),
    )];

    for sequence_no in 2..=7 {
        events.push(runtime_event(
            &session_id,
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

fn task_fact_events_for_test() -> Result<Vec<RuntimeEventRecord>> {
    let session_id = SessionId(Uuid::new_v4());
    Ok(vec![
        runtime_event(
            &session_id,
            1,
            RuntimeEventKind::SessionStarted,
            "{}".to_owned(),
        ),
        runtime_event(
            &session_id,
            2,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: "current_task_goal: implement M2 checkpoint workflow; constraint: do not write profile memory".to_owned(),
            })?,
        ),
        runtime_event(
            &session_id,
            3,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text:
                    "completed_steps: wrote failing tests and kept checkpoint summaries bounded"
                        .to_owned(),
            })?,
        ),
        runtime_event(
            &session_id,
            4,
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::to_string(&UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text:
                    "decision: persist source-linked evidence only, no long-term memory/profile write"
                        .to_owned(),
            })?,
        ),
        runtime_event(
            &session_id,
            5,
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::to_string(&AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text:
                    "completed_steps: implementation remains in session workflow compression module"
                        .to_owned(),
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
        recorded_at: time::OffsetDateTime::now_utc(),
    }
}

fn reactive_retry_source_decision_for_test() -> zen_agent_app::CompressionWorkflowDecision {
    zen_agent_app::CompressionWorkflowDecision {
        layer: zen_agent_domain::CompressionLayer::Microcompact,
        trigger_reason: "truncated_tool_output".to_owned(),
        source_sequence_start: 2,
        source_sequence_end: 8,
        input_bytes: 4096,
        output_bytes: 1024,
        input_units: 1000,
        output_units: 250,
        retained_fact_count: 2,
        dropped_noise_count: 5,
        retention_policy: "retain_tool_outcomes_and_compaction_evidence".to_owned(),
        dropped_policy: "drop_repeated_tool_noise".to_owned(),
        summary_text: "MICROCOMPACT CHECKPOINT\n- retained bounded facts".to_owned(),
    }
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
fn replay_baseline_prevents_double_microcompact() {
    let outcome = zen_agent_app::replay_sequence_guard_for_test(vec![(10, 20)], 12, 18);

    assert_eq!(outcome.stage, "replay_sequence_guard");
    assert_eq!(outcome.reason, "replay_baseline_respected");
    assert!(!outcome.allowed);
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
fn reduction_apply_plan_maps_source_range_to_prompt_target() {
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("before"),
        ModelMessage::tool(
            "tool-call-1",
            Some("large_tool".to_owned()),
            "large output body",
        ),
        ModelMessage::user("current prompt"),
    ];

    let plan = zen_agent_app::build_reduction_apply_plan_for_test(
        &messages,
        10,
        20,
        Some("tool-call-1".to_owned()),
        &[],
    )
    .expect("apply plan should be eligible")
    .expect("tool target should map to apply target");

    assert_eq!(
        plan.apply_mode,
        zen_agent_domain::ReductionApplyMode::NoApply
    );
    assert_eq!(plan.applied_source_range, Some((10, 20)));
    assert_eq!(
        plan.apply_target,
        Some(zen_agent_domain::ReductionApplyTarget::ToolCallId(
            "tool-call-1".to_owned()
        ))
    );

    let replay_covered = zen_agent_app::build_reduction_apply_plan_for_test(
        &messages,
        10,
        20,
        Some("tool-call-1".to_owned()),
        &[(1, 30)],
    )
    .expect("covered range should not error");
    assert!(replay_covered.is_none());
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
fn production_pipeline_uses_pressure_percent_not_raw_used_units() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;
    policy.compaction_trigger_percent = 60;

    let outcome = zen_agent_app::reduce_messages_with_production_pressure_for_test(
        vec![zen_agent_domain::ModelMessage::user(
            "30 percent should not compact",
        )],
        policy,
        zen_agent_domain::ReductionInvocation::SubmitPrompt,
        300,
        1_000,
        vec![
            (
                "UserPromptSubmitted",
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: String::new(),
                    prompt_text: "current_task_goal: stay below threshold".to_owned(),
                })?,
            ),
            (
                "AssistantTurnCompleted",
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: String::new(),
                    turn_id: String::new(),
                    assistant_text: "completed_steps: enough evidence exists".to_owned(),
                })?,
            ),
        ],
    )?;

    assert_eq!(outcome.outcome, zen_agent_domain::ReductionOutcome::NoOp);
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
fn soft_threshold_triggers_microcompact_before_autocompact() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;
    policy.compaction_trigger_percent = 60;

    let event_payloads = vec![
        (
            "ToolCallCompleted",
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: "tool-1".to_owned(),
                task_id: "task-1".to_owned(),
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
        (
            "ToolCallCompleted",
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: "tool-2".to_owned(),
                task_id: "task-2".to_owned(),
                turn_id: String::new(),
                tool_name: "shell".to_owned(),
                outcome: "SUCCEEDED".to_owned(),
                output_json: serde_json::json!({
                    "stdout": "diagnostic diagnostic diagnostic repeated_tool_noise"
                })
                .to_string(),
                output_projection_json: None,
            })?,
        ),
    ];

    let outcome = zen_agent_app::run_guard_linked_pipeline_fixture_for_test(
        policy,
        75,
        vec![],
        event_payloads,
    )
    .expect("microcompact fixture should reduce");

    assert_eq!(
        outcome.outcome,
        zen_agent_domain::ReductionOutcome::MicrocompactProjectionUpdated {
            envelopes_cleared: 2,
            checkpoint_id: None,
        }
    );
    assert_eq!(outcome.stage, "microcompact");
    assert!(outcome.bytes_freed > 0);
    assert_eq!(outcome.guard_last_utilization_pct, Some(75));
    Ok(())
}

#[test]
fn deterministic_autocompact_runs_when_microcompact_has_no_eligible_tool_range() -> Result<()> {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.deterministic_autocompact_enabled = true;
    policy.compaction_trigger_percent = 60;

    let outcome = zen_agent_app::run_guard_linked_pipeline_fixture_for_test(
        policy,
        85,
        vec![],
        vec![
            (
                "UserPromptSubmitted",
                serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: String::new(),
                    prompt_text: "current_task_goal: finish m3".to_owned(),
                })?,
            ),
            (
                "AssistantTurnCompleted",
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: String::new(),
                    turn_id: String::new(),
                    assistant_text: "completed_steps: wired m2".to_owned(),
                })?,
            ),
        ],
    )
    .expect("autocompact fixture should reduce");

    assert_eq!(
        outcome.outcome.canonical_name(),
        "deterministic_compaction_applied"
    );
    assert_eq!(outcome.stage, "deterministic_autocompact");
    assert!(outcome.bytes_freed > 0);
    Ok(())
}

#[test]
fn guard_linked_pipeline_failure_fixture_disables_compaction_after_three_failures() {
    let mut policy = zen_agent_domain::ContextReductionPolicy::default();
    policy.new_reduction_stages_enabled = true;
    policy.microcompact_enabled = true;
    policy.max_consecutive_compaction_failures = 3;

    let outcome = zen_agent_app::guard_linked_pipeline_failure_fixture_for_test(
        policy,
        vec![70, 72, 75],
        "stage_failed",
    )
    .expect("guard failure fixture should run");

    assert!(outcome.compaction_disabled);
    assert_eq!(outcome.consecutive_compaction_failures, 3);
    assert_eq!(outcome.last_failure_reason.as_deref(), Some("stage_failed"));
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
